//! The `telemetry` module in process (CORE-004, CORE-059–067): sampling rates, `telemetry.db`
//! with exact energy downsampling and retention, counter resets, a lost GPU, process churn,
//! the CPU estimate, the whole-system sum, alerts, the hardware profile, a damaged database and
//! the shapes of Appendix F.
//!
//! Every test drives a manual-mode `Telemetry` over a fake hardware script and a `FakeClock`:
//! one `tick` is one nominal second of samples, and the clock moves only when the test moves
//! it. Nothing waits for the 1 Hz sampler except the one test of the real loop, which polls
//! for its samples against a deadline.

use std::collections::BTreeMap;
use std::io;
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::sync::atomic::{AtomicU64, Ordering};
use std::time::Duration;

use lil_core::diagnostics::{
    Diagnostics, DiagnosticsSources, STORE_FILE, State, Store as DiagnosticsStore,
};
use lil_core::events::{EventBus, PlaceComponent, Reporter};
use lil_core::state::StateRegistry;
use lil_core::store::FailPoints;
use lil_core::telemetry::{
    EngineState, Fit, HwSources, JobEnergy, JobEnergyQuery, JobStatsRow, Measured, PowerSettings,
    SPILL_MARGIN_MIB, SeriesQuery, Sizes, Snapshot, Telemetry, TickMode, format_ts, parse_ts,
    profile_check,
};
use lil_core::workspace::{WorkspaceHub, WorkspaceRef};
use lil_platform::fs::SystemProbe;
use lil_platform::hw::{
    GpuFeatures, GpuMemSource, GpuSample, GpuSource, ProcGpuMem, SysSample, SysSource,
    ThrottleReasons,
};
use lil_platform::{Clock, IdSource};
use lil_testkit::{FakeClock, FakeHwScript, SeqIds, TestEnv, sha256_file};
use serde_json::{Value, json};
use tokio::sync::mpsc;

// ---------------------------------------------------------------------------------------------
// Fixtures.
// ---------------------------------------------------------------------------------------------

/// One minute-aligned instant before the tests start (the `FakeClock`'s UTC origin).
const T0_MS: i64 = 1_800_000_000_000;

struct Rig {
    telemetry: Arc<Telemetry>,
    clock: Arc<FakeClock>,
    events: Arc<EventBus>,
    db: PathBuf,
    _dir: Option<tempfile::TempDir>,
}

impl Rig {
    fn new(script: &Value) -> Rig {
        Rig::with(script, PowerSettings::default())
    }

    fn with(script: &Value, power: PowerSettings) -> Rig {
        let dir = tempfile::tempdir().unwrap();
        let sources = HwSources::from_fake(FakeHwScript::new(script.clone()).sources());
        Rig::over(sources, power, dir)
    }

    fn over(sources: HwSources, power: PowerSettings, dir: tempfile::TempDir) -> Rig {
        let db = dir.path().join("telemetry.db");
        Rig::at(sources, power, db, Some(dir))
    }

    /// A telemetry on the database at `db` (which may be another rig's), with a clock of its own.
    fn at(
        sources: HwSources,
        power: PowerSettings,
        db: PathBuf,
        dir: Option<tempfile::TempDir>,
    ) -> Rig {
        let clock = FakeClock::new();
        let events = Arc::new(EventBus::new(clock.clone()));
        let telemetry = Telemetry::start(
            sources,
            db.clone(),
            clock.clone(),
            power,
            events.clone(),
            TickMode::Manual,
        );
        Rig {
            telemetry,
            clock,
            events,
            db,
            _dir: dir,
        }
    }

    /// `n` samples, a second of the clock after each.
    async fn run(&self, n: u32) -> Snapshot {
        let mut last = None;
        for _ in 0..n {
            last = Some(self.telemetry.tick(1).await);
            self.clock.advance(Duration::from_secs(1));
        }
        last.expect("at least one sample")
    }

    async fn series(&self, metric: &str, resolution: &str) -> Vec<(i64, f64, f64, f64)> {
        let q = SeriesQuery {
            metrics: vec![metric.to_string()],
            from: "1970-01-01T00:00:00Z".into(),
            to: "2100-01-01T00:00:00Z".into(),
            resolution: Some(resolution.into()),
        };
        let series = serde_json::to_value(self.telemetry.series(q).await.unwrap()).unwrap();
        series["series"][0]["points"]
            .as_array()
            .unwrap()
            .iter()
            .map(|p| {
                (
                    parse_ts(p[0].as_str().unwrap()).unwrap(),
                    p[1].as_f64().unwrap(),
                    p[2].as_f64().unwrap(),
                    p[3].as_f64().unwrap(),
                )
            })
            .collect()
    }

    /// The sum of a metric's average column.
    async fn total(&self, metric: &str, resolution: &str) -> f64 {
        self.series(metric, resolution)
            .await
            .iter()
            .map(|p| p.2)
            .sum()
    }

    /// The `data` of every event on the `telemetry` topic so far, oldest first.
    async fn events(&self) -> Vec<Value> {
        let (tx, mut rx) = mpsc::channel(4096);
        self.events.attach(77, tx);
        let since = BTreeMap::from([("telemetry".to_string(), 0)]);
        let states = self
            .events
            .subscribe(77, &["telemetry".to_string()], &since)
            .await;
        let current = states[0].seq;
        let (mut last, mut seen) = (0, Vec::new());
        while last < current {
            let line = tokio::time::timeout(Duration::from_secs(10), rx.recv())
                .await
                .expect("the replay arrives")
                .expect("the channel stays open");
            let message: Value = serde_json::from_str(&line).unwrap();
            let params = &message["params"];
            last = params["seq"].as_u64().unwrap();
            if params["kind"] == "event" {
                seen.push(params["data"].clone());
            }
        }
        self.events.drop_client(77);
        seen
    }

    /// The `est` bits of every stored sample, oldest first.
    fn est_bits(&self) -> Vec<i64> {
        let conn = rusqlite::Connection::open(&self.db).unwrap();
        let mut stmt = conn.prepare("SELECT est FROM s1 ORDER BY ts").unwrap();
        stmt.query_map([], |r| r.get(0))
            .unwrap()
            .collect::<Result<_, _>>()
            .unwrap()
    }
}

/// A GPU reading.
fn gpu(power_mw: u64, energy_mj: u64) -> Value {
    json!({"name": "Fake GPU", "driver": "999.99", "util_pct": 50, "power_mw": power_mw,
           "energy_mj": energy_mj, "temp_c": 60, "sm_clock_mhz": 1800, "mem_clock_mhz": 9000,
           "throttle": 0, "vram_total_mib": 16384, "vram_used_mib": 2048})
}

/// A system reading at `cpu_permille`, on two cores.
fn sys(cpu_permille: u64) -> Value {
    json!({"cpu_permille": cpu_permille, "per_core_permille": [cpu_permille, cpu_permille],
           "ram_total_mib": 32768, "ram_used_mib": 8192})
}

fn script(gpu: Vec<Value>, sys_entries: Vec<Value>) -> Value {
    json!({"gpu": gpu, "gpu_mem": [[]], "cpu_energy": null, "sys": sys_entries})
}

fn part<'a>(snap: &'a Snapshot, name: &str) -> &'a lil_core::telemetry::SystemPart {
    let want = match name {
        "gpu" => lil_core::telemetry::Part::Gpu,
        "cpu" => lil_core::telemetry::Part::Cpu,
        _ => lil_core::telemetry::Part::Rest,
    };
    snap.system_parts.iter().find(|p| p.part == want).unwrap()
}

fn basis(snap: &Snapshot, name: &str) -> String {
    serde_json::to_value(part(snap, name).measured)
        .unwrap()
        .as_str()
        .unwrap()
        .to_string()
}

// ---------------------------------------------------------------------------------------------
// Rates (CORE-061).
// ---------------------------------------------------------------------------------------------

struct CountingGpu(Arc<AtomicU64>);

impl GpuSource for CountingGpu {
    fn sample(&mut self) -> io::Result<GpuSample> {
        self.0.fetch_add(1, Ordering::SeqCst);
        Ok(GpuSample {
            name: "Counting GPU".into(),
            driver: "1".into(),
            util_pct: 0,
            power_mw: Some(30_000),
            power_instant_mw: None,
            energy_mj: None,
            temp_c: 40,
            sm_clock_mhz: 0,
            mem_clock_mhz: 0,
            fan_pct: None,
            throttle: ThrottleReasons(0),
            vram_total_mib: 100,
            vram_used_mib: 10,
            sm_by_pid: Vec::new(),
        })
    }

    fn features(&self) -> GpuFeatures {
        GpuFeatures::default()
    }
}

struct CountingMem(Arc<AtomicU64>);

impl GpuMemSource for CountingMem {
    fn sample(&mut self) -> io::Result<Vec<ProcGpuMem>> {
        self.0.fetch_add(1, Ordering::SeqCst);
        Ok(Vec::new())
    }
}

struct CountingSys(Arc<AtomicU64>, Arc<AtomicU64>);

impl SysSource for CountingSys {
    fn sample(&mut self, _tracked: &[u32], disks: bool) -> SysSample {
        self.0.fetch_add(1, Ordering::SeqCst);
        if disks {
            self.1.fetch_add(1, Ordering::SeqCst);
        }
        SysSample {
            ram_total_mib: 100,
            disks: if disks {
                vec![("C:\\".into(), 500)]
            } else {
                Vec::new()
            },
            ..SysSample::default()
        }
    }
}

/// NVML and `sysinfo` are read every sample; per-process VRAM every 5th while idle and every
/// one while jobs run; the folder sizes every 300th (CORE-061).
#[tokio::test] // spec: CORE-061
async fn rates_follow_core_061() {
    let (gpu, mem, sys_reads, disk_reads) = (
        Arc::new(AtomicU64::new(0)),
        Arc::new(AtomicU64::new(0)),
        Arc::new(AtomicU64::new(0)),
        Arc::new(AtomicU64::new(0)),
    );
    let sources = HwSources {
        gpu: Some(Box::new(CountingGpu(gpu.clone()))),
        gpu_mem: Some(Box::new(CountingMem(mem.clone()))),
        cpu_energy: None,
        sys: Box::new(CountingSys(sys_reads.clone(), disk_reads.clone())),
        gpu_counters: None,
    };
    let rig = Rig::over(
        sources,
        PowerSettings::default(),
        tempfile::tempdir().unwrap(),
    );
    let probes = Arc::new(AtomicU64::new(0));
    let counted = probes.clone();
    rig.telemetry.set_sizes_probe(Box::new(move || Sizes {
        workspace_mib: Some(counted.fetch_add(1, Ordering::SeqCst) + 1),
        models_mib: None,
    }));
    let reads = || {
        (
            gpu.load(Ordering::SeqCst),
            sys_reads.load(Ordering::SeqCst),
            mem.load(Ordering::SeqCst),
            probes.load(Ordering::SeqCst),
        )
    };

    // 301 idle seconds (0 to 300): per-process memory at 0, 5, … 300; sizes at 0 and 300.
    let first = rig.telemetry.tick(1).await;
    assert_eq!(reads(), (1, 1, 1, 1), "the first sample reads everything");
    assert_eq!(
        disk_reads.load(Ordering::SeqCst),
        1,
        "disks are read at the first sample"
    );
    assert_eq!(first.sizes.workspace_mib, Some(1));
    assert_eq!(first.disks.len(), 1);
    rig.telemetry.tick(299).await;
    assert_eq!(reads(), (300, 300, 60, 1));
    assert_eq!(
        disk_reads.load(Ordering::SeqCst),
        1,
        "not every second (Task 9 review M4)"
    );
    assert_eq!(rig.telemetry.snapshot().sizes.workspace_mib, Some(1));
    let at_300 = rig.telemetry.tick(1).await;
    assert_eq!(reads(), (301, 301, 61, 2));
    assert_eq!(
        disk_reads.load(Ordering::SeqCst),
        2,
        "again after 5 minutes"
    );
    assert_eq!(at_300.sizes.workspace_mib, Some(2));

    // Busy: per-process memory at every sample.
    rig.telemetry.set_busy(true);
    rig.telemetry.tick(10).await;
    assert_eq!(reads(), (311, 311, 71, 2));

    // Idle again: the next read is 5 s after the last one.
    rig.telemetry.set_busy(false);
    rig.telemetry.tick(4).await;
    assert_eq!(reads().2, 71);
    rig.telemetry.tick(1).await;
    assert_eq!(reads().2, 72);
    assert_eq!(disk_reads.load(Ordering::SeqCst), 2);
}

// ---------------------------------------------------------------------------------------------
// Storage (CORE-062).
// ---------------------------------------------------------------------------------------------

/// Three minutes of samples: the 1-minute and hourly rows have the true min, average and max
/// of each minute and the hour, and their energy is the exact sum of the counter's deltas.
#[tokio::test] // spec: CORE-062
async fn downsampling_keeps_min_avg_max_and_exact_energy() {
    // Power cycles 100, 300, 200 W (so each minute averages 200 W); the counter climbs by an
    // irregular 7i + 13 mJ per second.
    let mut counter = 5_000;
    let readings: Vec<Value> = (0..180)
        .map(|i| {
            if i > 0 {
                counter += 7 * i + 13;
            }
            gpu([100_000, 300_000, 200_000][i as usize % 3], counter)
        })
        .collect();
    let expected = counter - 5_000;
    let rig = Rig::new(&script(readings, vec![sys(100)]));
    rig.run(180).await;

    let seconds = rig.series("gpu.energy", "1s").await;
    assert_eq!(seconds.len(), 180);
    assert_eq!(seconds.iter().map(|p| p.2).sum::<f64>(), expected as f64);

    let minutes = rig.series("gpu.energy", "1m").await;
    assert_eq!(minutes.len(), 3);
    assert_eq!(minutes.iter().map(|p| p.2).sum::<f64>(), expected as f64);
    for p in &minutes {
        assert_eq!(
            (p.1, p.2),
            (p.2, p.3),
            "an energy point's min, avg and max are its sum"
        );
    }
    assert_eq!(rig.total("gpu.energy", "1h").await, expected as f64);

    let power = rig.series("gpu.power", "1m").await;
    assert_eq!(power.len(), 3);
    for (i, p) in power.iter().enumerate() {
        assert_eq!(
            p.0,
            T0_MS + i as i64 * 60_000,
            "a minute row is stamped with its minute"
        );
        assert_eq!((p.1, p.2, p.3), (100_000.0, 200_000.0, 300_000.0));
    }
    let hour = rig.series("gpu.power", "1h").await;
    assert_eq!(hour.len(), 1);
    assert_eq!(
        (hour[0].1, hour[0].2, hour[0].3),
        (100_000.0, 200_000.0, 300_000.0)
    );
}

/// 1-second samples live 24 h, 1-minute rows 30 days, hourly rows forever.
#[tokio::test] // spec: CORE-062
async fn retention_prunes_24h_30d_keeps_hourly() {
    let rig = Rig::new(&script(vec![gpu(100_000, 1000)], vec![sys(100)]));
    rig.telemetry.tick(1).await;
    for res in ["1s", "1m", "1h"] {
        assert_eq!(rig.series("ram.used", res).await.len(), 1, "{res}");
    }

    // 25 hours later the first second is gone, its minute and hour are not.
    rig.clock.advance(Duration::from_secs(25 * 3600));
    rig.telemetry.tick(1).await;
    assert_eq!(
        rig.series("ram.used", "1s").await.len(),
        1,
        "only the new sample"
    );
    assert_eq!(rig.series("ram.used", "1m").await.len(), 2);
    assert_eq!(rig.series("ram.used", "1h").await.len(), 2);

    // 31 days after the start the first minute is gone too; both hours are still there.
    rig.clock.advance(Duration::from_secs(30 * 24 * 3600));
    rig.telemetry.tick(1).await;
    let minutes = rig.series("ram.used", "1m").await;
    assert_eq!(
        minutes.len(),
        2,
        "the first minute (past 30 days) is pruned: {minutes:?}"
    );
    assert!(minutes.iter().all(|p| p.0 > T0_MS + 60_000));
    let hours = rig.series("ram.used", "1h").await;
    assert_eq!(hours.len(), 3, "hourly rows are kept forever");
    assert_eq!(hours[0].0, T0_MS);
    assert_eq!(hours[0].2, 8192.0);
}

// ---------------------------------------------------------------------------------------------
// Energy from counters (CORE-063).
// ---------------------------------------------------------------------------------------------

/// A GPU counter that goes down was reset: that interval's delta is the new value, so the
/// ticks' energy adds up to 1000 + 100 + 200, never negative.
#[tokio::test] // spec: CORE-063
async fn counter_reset_rebaselines_without_negative_energy() {
    let counters = [1000, 2000, 100, 300];
    let rig = Rig::new(&script(
        counters.iter().map(|e| gpu(100_000, *e)).collect(),
        vec![sys(100)],
    ));
    rig.run(4).await;
    let energy = rig.series("gpu.energy", "1s").await;
    assert_eq!(
        energy.iter().map(|p| p.2).collect::<Vec<_>>(),
        [0.0, 1000.0, 100.0, 200.0]
    );
    assert!(
        rig.est_bits().iter().all(|bits| bits & 2 == 0),
        "all measured"
    );

    // The Energy Meter resets the same way: 5e6 → 1e6 is a reset (delta 1e6), then +2e6.
    let raws = [5_000_000_u64, 1_000_000, 3_000_000]
        .map(|raw| json!({"package_energy_pwh": raw, "package_power_mw": 30_000}));
    let meter = json!({"gpu": null, "gpu_mem": null, "sys": [sys(100)], "cpu_energy": raws});
    let rig = Rig::new(&meter);
    rig.run(3).await;
    // 3e6 pWh in all is 10.8 mJ, 10 whole.
    assert_eq!(rig.total("cpu.energy", "1s").await, 10.0);
}

/// The Energy Meter's raw picowatt-hours are accumulated and converted once: 0 → 1e6 → 2e6
/// → 3e6 pWh is 10 mJ, where converting each 3.6 mJ step on its own would give 9.
#[tokio::test] // spec: CORE-059, CORE-063
async fn energy_meter_pwh_accumulates_raw_then_converts() {
    let raws = [0_u64, 1_000_000, 2_000_000, 3_000_000]
        .map(|raw| json!({"package_energy_pwh": raw, "package_power_mw": 30_000}));
    let rig =
        Rig::new(&json!({"gpu": null, "gpu_mem": null, "sys": [sys(100)], "cpu_energy": raws}));
    let snap = rig.run(4).await;
    assert_eq!(rig.total("cpu.energy", "1s").await, 10.0);
    assert!(snap.cpu.measured);
    assert_eq!(snap.cpu.package_power_mw, 30_000);
    assert!(
        rig.est_bits().iter().all(|bits| bits & 8 == 0),
        "measured, not estimated"
    );
}

// ---------------------------------------------------------------------------------------------
// A lost GPU (Review Focus 5).
// ---------------------------------------------------------------------------------------------

/// NVML errors for 3 samples and is then opened again: the gap's rows are estimated from the
/// last power, the first reading after it is a new baseline (its interval estimated too), and
/// then the counter is followed again. The source is opened again only after the third failure.
#[tokio::test] // spec: CORE-059, CORE-063
async fn nvml_lost_mid_run_reopens_and_labels_the_gap() {
    let lost = json!({"error": "NVML: the driver was unloaded"});
    let first = script(
        vec![gpu(100_000, 1000), lost.clone(), lost.clone(), lost],
        vec![sys(100)],
    );
    let rig = Rig::new(&first);
    let reopened = Arc::new(AtomicU64::new(0));
    let opened = reopened.clone();
    rig.telemetry.set_gpu_opener(Box::new(move || {
        opened.fetch_add(1, Ordering::SeqCst);
        // The driver is back: its counter starts again at 5000.
        FakeHwScript::new(script(
            vec![gpu(120_000, 5000), gpu(120_000, 5200)],
            vec![sys(100)],
        ))
        .sources()
        .0
    }));

    let before = rig.run(1).await;
    assert!(before.gpu.as_ref().unwrap().measured);
    assert_eq!(basis(&before, "gpu"), "measured");

    for n in 1..=3 {
        let gap = rig.run(1).await;
        let held = gap.gpu.as_ref().expect("the last reading is kept");
        assert!(
            !held.measured,
            "gap sample {n}: not a reading of the device"
        );
        assert_eq!(basis(&gap, "gpu"), "estimated", "gap sample {n}");
        assert_eq!(part(&gap, "gpu").mw, 100_000, "held at the last power");
        // The whole-system figure keeps the estimate in.
        assert_eq!(gap.system_power_mw, 111_111);
        assert!(
            rig.telemetry.vram().is_none(),
            "no VRAM check while the GPU is lost"
        );
        assert_eq!(
            reopened.load(Ordering::SeqCst),
            0,
            "not reopened within the 3 failures"
        );
    }

    let back = rig.run(1).await;
    assert_eq!(
        reopened.load(Ordering::SeqCst),
        1,
        "reopened once, after the third failure"
    );
    assert!(back.gpu.as_ref().unwrap().measured);
    assert_eq!(basis(&back, "gpu"), "measured");
    assert!(rig.telemetry.vram().is_some());
    let steady = rig.run(1).await;
    assert!(steady.gpu.as_ref().unwrap().measured);
    assert_eq!(reopened.load(Ordering::SeqCst), 1);

    // 1: GPU power and energy measured; 2 to 4: both estimated; 5: power measured, the
    // interval since the gap estimated; 6: counted again.
    assert_eq!(rig.est_bits(), [0, 3, 3, 3, 2, 0]);
    // Energy: 0 (baseline), three held seconds of 100 W, one estimated second at 120 W, +200.
    assert_eq!(
        rig.series("gpu.energy", "1s")
            .await
            .iter()
            .map(|p| p.2)
            .collect::<Vec<_>>(),
        [0.0, 100_000.0, 100_000.0, 100_000.0, 120_000.0, 200.0]
    );
}

/// A GPU that never read at all is unknown, not estimated.
#[tokio::test] // spec: CORE-059
async fn a_gpu_that_never_reads_is_unknown_not_estimated() {
    let rig = Rig::new(&script(
        vec![json!({"error": "NVML: no device"})],
        vec![sys(100)],
    ));
    let snap = rig.run(2).await;
    assert!(snap.gpu.is_none());
    assert_eq!(basis(&snap, "gpu"), "unknown");
    assert_eq!(snap.system_power_mw, 0);
    assert!(rig.telemetry.vram().is_none());
    assert!(rig.series("gpu.power", "1s").await.is_empty());
    assert!(rig.series("gpu.energy", "1s").await.is_empty());
}

/// One GPU field that returns NotSupported (the power reading on some GPUs) must not fail the
/// whole sample: the other fields stay measured, and power is the instantaneous reading, else
/// the energy counter's rate (estimated), else unknown (Task 5 review M4).
#[tokio::test] // spec: CORE-059
async fn a_gpu_without_a_power_reading_still_samples() {
    let no_power = |energy: Option<u64>| {
        let mut g = gpu(0, 0);
        g.as_object_mut().unwrap().shift_remove("power_mw");
        match energy {
            Some(e) => g["energy_mj"] = json!(e),
            None => {
                g.as_object_mut().unwrap().shift_remove("energy_mj");
            }
        }
        g
    };

    // With the energy counter: power is its rate over the second, estimated.
    let rig = Rig::new(&script(
        vec![no_power(Some(1000)), no_power(Some(4000))],
        vec![sys(100)],
    ));
    let first = rig.run(1).await;
    let g = first.gpu.as_ref().expect("the sample stands");
    assert_eq!((g.temp_c, g.util_pct, g.vram_used_mib), (60, 50, 2048));
    assert!(g.measured, "the other fields are measured");
    assert_eq!(
        basis(&first, "gpu"),
        "unknown",
        "no earlier reading to take a rate from"
    );
    let second = rig.run(1).await;
    assert_eq!(part(&second, "gpu").mw, 3000);
    assert_eq!(basis(&second, "gpu"), "estimated");
    assert_eq!(second.system_power_mw, 3333);
    assert_eq!(
        rig.total("gpu.energy", "1s").await,
        3000.0,
        "energy is still counted"
    );
    assert_eq!(rig.est_bits(), [0, 1], "only the power is estimated");

    // The instantaneous field stands in when the averaged one is missing.
    let mut instant = no_power(Some(1000));
    instant["power_instant_mw"] = json!(90_000);
    let rig = Rig::new(&script(vec![instant], vec![sys(100)]));
    let snap = rig.run(1).await;
    assert_eq!(part(&snap, "gpu").mw, 90_000);
    assert_eq!(basis(&snap, "gpu"), "measured");

    // Neither a power nor a counter: the GPU part is unknown, the rest of the sample is not.
    let rig = Rig::new(&script(vec![no_power(None)], vec![sys(100)]));
    let snap = rig.run(2).await;
    assert!(snap.gpu.as_ref().unwrap().measured);
    assert_eq!(snap.gpu.as_ref().unwrap().temp_c, 60);
    assert_eq!(basis(&snap, "gpu"), "unknown");
    assert!(rig.series("gpu.power", "1s").await.is_empty());
    assert_eq!(rig.series("gpu.temp", "1s").await.len(), 2);
}

// ---------------------------------------------------------------------------------------------
// Processes (Review Focus 5).
// ---------------------------------------------------------------------------------------------

/// PDH instances come and go with processes: a process that is no longer listed drops out of
/// the snapshot and the scheduler's view, and its CPU baseline is forgotten, so a new process
/// under the same pid starts from zero.
#[tokio::test] // spec: CORE-059, ARCH-071
async fn pdh_instance_churn_drops_dead_processes() {
    let mem = |procs: &[(u32, u64)]| {
        Value::Array(
            procs
                .iter()
                .map(|(pid, local)| json!({"pid": pid, "local_mib": local, "committed_mib": local * 2}))
                .collect(),
        )
    };
    let procs = |rows: &[(u32, u64, u64)]| {
        let mut s = sys(500);
        s["procs"] = Value::Array(
            rows.iter()
                .map(|(p, cpu, ram)| json!([p, cpu, ram]))
                .collect(),
        );
        s
    };
    let rig = Rig::new(&json!({
        "gpu": [gpu(100_000, 1000)],
        "gpu_mem": [mem(&[(10, 100), (11, 200), (900, 5)]), mem(&[(10, 100)]), mem(&[(10, 100)]),
                    mem(&[(10, 100), (11, 50)])],
        "cpu_energy": null,
        "sys": [procs(&[(10, 1000, 50), (11, 500, 40)]), procs(&[(10, 2000, 50)]),
                procs(&[(10, 3000, 50)]), procs(&[(10, 3000, 50), (11, 100, 10)])],
    }));
    rig.telemetry.track(10, "comfyui");
    rig.telemetry.track(11, "helper");
    rig.telemetry.set_busy(true);

    let pids = |snap: &Snapshot| snap.processes.iter().map(|p| p.pid).collect::<Vec<_>>();
    let one = rig.run(1).await;
    assert_eq!(pids(&one), [10, 11, 900]);
    assert_eq!(
        rig.telemetry.vram().unwrap().local_by_pid,
        Some(BTreeMap::from([(10, 100), (11, 200), (900, 5)]))
    );
    let roles: Vec<Option<&str>> = one.processes.iter().map(|p| p.role.as_deref()).collect();
    assert_eq!(roles, [Some("comfyui"), Some("helper"), None]);

    let two = rig.run(1).await;
    assert_eq!(pids(&two), [10], "11 and 900 are gone");
    assert_eq!(
        rig.telemetry.vram().unwrap().local_by_pid,
        Some(BTreeMap::from([(10, 100)]))
    );
    let engine = &two.processes[0];
    // 1000 ms of CPU in one second on two cores is 500 permille of the machine.
    assert_eq!(engine.cpu_permille, Some(500));
    assert_eq!(
        (engine.ram_mib, engine.vram_local_mib),
        (Some(50), Some(100))
    );

    rig.run(1).await;
    let four = rig.run(1).await;
    assert_eq!(pids(&four), [10, 11]);
    let returned = four.processes.iter().find(|p| p.pid == 11).unwrap();
    assert_eq!(
        returned.cpu_permille,
        Some(0),
        "a new process under an old pid starts from a baseline, not a huge or negative delta"
    );

    rig.telemetry.untrack(11);
    assert_eq!(
        pids(&rig.run(1).await),
        [10, 11],
        "still using the GPU, so still listed"
    );
}

// ---------------------------------------------------------------------------------------------
// Power (CORE-059, CORE-064).
// ---------------------------------------------------------------------------------------------

/// Without the Energy Meter the CPU is utilisation × `cpu_tdp_w`, estimated; with no TDP it is
/// unknown and left out of the whole-system figure.
#[tokio::test] // spec: CORE-059, CORE-064
async fn cpu_power_without_the_meter_uses_cpu_tdp_w_or_is_unknown() {
    let hw = script(vec![gpu(100_000, 1000)], vec![sys(500)]);
    let tdp = PowerSettings {
        cpu_tdp_mw: Some(65_000),
        ..PowerSettings::default()
    };
    let rig = Rig::with(&hw, tdp);
    let snap = rig.run(3).await;
    assert_eq!(part(&snap, "cpu").mw, 32_500);
    assert_eq!(basis(&snap, "cpu"), "estimated");
    assert!(!snap.cpu.measured);
    assert_eq!(snap.cpu.package_power_mw, 32_500);
    assert_eq!(snap.system_power_mw, 147_222, "(100000 + 32500) / 0.9");
    assert_eq!(
        rig.total("cpu.energy", "1s").await,
        65_000.0,
        "two seconds at 32.5 W"
    );
    assert!(
        rig.est_bits().iter().all(|bits| bits & 12 == 12),
        "CPU power and energy are estimated"
    );

    let rig = Rig::new(&hw);
    let snap = rig.run(3).await;
    assert_eq!(basis(&snap, "cpu"), "unknown");
    assert_eq!(part(&snap, "cpu").mw, 0);
    assert_eq!(
        snap.system_power_mw, 111_111,
        "100000 / 0.9: the CPU is left out"
    );
    assert!(
        rig.series("cpu.power", "1s").await.is_empty(),
        "never guessed"
    );
    assert!(rig.series("cpu.energy", "1s").await.is_empty());
    assert_eq!(
        rig.series("cpu.util", "1s").await.len(),
        3,
        "utilisation is still known"
    );
}

/// Whole system = (GPU + CPU package + rest) / PSU efficiency, rounded down.
#[tokio::test] // spec: CORE-064
async fn whole_system_divides_by_psu_efficiency() {
    let hw = json!({"gpu": [gpu(200_000, 1000)], "gpu_mem": null, "sys": [sys(100)],
        "cpu_energy": [{"package_energy_pwh": 0, "package_power_mw": 60_000}]});
    let rig = Rig::new(&hw);
    let snap = rig.run(1).await;
    assert_eq!(snap.system_power_mw, 288_888);
    assert_eq!(
        basis(&snap, "rest"),
        "unknown",
        "0 means not set, and is shown so"
    );
    assert_eq!(rig.series("system.power", "1s").await[0].2, 288_888.0);

    let power = PowerSettings {
        rest_of_system_mw: 40_000,
        psu_efficiency_permille: 800,
        ..PowerSettings::default()
    };
    let snap = Rig::with(&hw, power).run(1).await;
    assert_eq!(
        snap.system_power_mw, 375_000,
        "(200000 + 60000 + 40000) / 0.8"
    );
    assert_eq!(part(&snap, "rest").mw, 40_000);
    assert_eq!(basis(&snap, "rest"), "estimated");
}

/// `[power]` of `suite.toml`: decimal strings, integers or floats; a value that doesn't read
/// keeps its default.
#[test] // spec: CORE-064
fn power_settings_read_the_suite_toml_table() {
    let read = |text: &str| {
        PowerSettings::from_toml(
            &lil_schema::SuiteToml::parse(text).unwrap().power(),
            &lil_core::events::DiagnosticsSink::unrouted(),
        )
    };
    let set = read(
        "[power]\npsu_efficiency = \"0.85\"\nrest_of_system_w = 40\ncpu_tdp_w = \"65.5\"\n\
         electricity = {rate = \"0.25\", currency = \"EUR\"}\n",
    );
    assert_eq!(set.psu_efficiency_permille, 850);
    assert_eq!(set.rest_of_system_mw, 40_000);
    assert_eq!(set.cpu_tdp_mw, Some(65_500));
    let (rate, currency) = set.electricity.unwrap();
    assert_eq!(
        (rate.to_decimal_string(), currency.as_str()),
        ("0.25".into(), "EUR")
    );

    assert_eq!(read(""), PowerSettings::default());
    assert_eq!(PowerSettings::default().psu_efficiency_permille, 900);
    let bad =
        read("[power]\npsu_efficiency = \"1.5\"\ncpu_tdp_w = \"0\"\nrest_of_system_w = \"x\"\n");
    assert_eq!(bad, PowerSettings::default());
}

// ---------------------------------------------------------------------------------------------
// Alerts (CORE-066).
// ---------------------------------------------------------------------------------------------

fn kinds(events: &[Value]) -> Vec<&str> {
    events.iter().map(|e| e["kind"].as_str().unwrap()).collect()
}

/// 84, 85, 90, then 82 °C: one `alert` at the second sample, one `alert_cleared` once it has
/// been 30 s at 82 °C (LT-04).
#[tokio::test] // spec: CORE-066
async fn alerts_raise_once_and_clear_once() {
    let hot = |temp: u64| {
        let mut g = gpu(100_000, 1000);
        g["temp_c"] = json!(temp);
        g
    };
    let rig = Rig::new(&script([84, 85, 90, 82].map(hot).to_vec(), vec![sys(100)]));
    let one = rig.run(1).await;
    assert!(one.alerts.is_empty());
    let two = rig.run(1).await;
    assert_eq!(two.alerts.len(), 1);
    let alert = &two.alerts[0];
    assert_eq!(
        (alert.id.as_str(), alert.kind.as_str(), alert.value),
        ("gpu_temperature", "temperature", 85)
    );
    assert!(lil_core::telemetry::parse_ts(&alert.since).is_some());
    let three = rig.run(1).await;
    assert_eq!(three.alerts.len(), 1);
    assert_eq!(three.alerts[0].value, 90, "the value follows");
    assert_eq!(
        three.alerts[0].since, alert.since,
        "since is when it was raised"
    );
    let four = rig.run(30).await;
    assert_eq!(four.alerts.len(), 1, "not yet 30 s at 82");
    let five = rig.run(1).await;
    assert!(five.alerts.is_empty());

    let events = rig.events().await;
    assert_eq!(
        kinds(&events[..3]),
        ["sample", "alert", "sample"],
        "the alert comes just before the sample that raised it"
    );
    assert_eq!(
        kinds(&events[events.len() - 2..]),
        ["alert_cleared", "sample"]
    );
    assert_eq!(kinds(&events).iter().filter(|k| **k != "sample").count(), 2);
    assert_eq!(events[1]["alert"]["id"], "gpu_temperature");
    assert_eq!(events[1]["alert"]["value"], 85);
    assert_eq!(events[events.len() - 2]["id"], "gpu_temperature");
    assert_eq!(events[2]["snapshot"]["alerts"][0]["id"], "gpu_temperature");
}

/// A Hardware alert opens a `hardware.alert` finding at `hardware:<alert id>`, and its
/// `alert_cleared` verifies it (QA-098, QA-114).
#[tokio::test] // spec: QA-098, QA-114
async fn hardware_alert_cleared_verifies_its_finding() {
    let hot = |temp: u64| {
        let mut g = gpu(100_000, 1000);
        g["temp_c"] = json!(temp);
        g
    };
    let rig = Rig::new(&script([84, 85, 82].map(hot).to_vec(), vec![sys(100)]));
    let env = TestEnv::new();
    let diagnostics = Diagnostics::new(
        env.env.clone(),
        rig.clock.clone(),
        rig.events.clone(),
        DiagnosticsSources::default(),
        DiagnosticsStore::open(&env.env.local_dir().join(STORE_FILE), rig.clock.clone()),
    );
    rig.events
        .set_reporter(&(diagnostics.clone() as Arc<dyn Reporter>));
    let finding = || {
        let listed = diagnostics.findings(None, None).findings;
        assert!(listed.len() <= 1, "{listed:?}");
        listed.into_iter().next()
    };

    rig.run(2).await;
    let raised = finding().expect("the alert opened a finding");
    assert_eq!(
        (raised.code.as_str(), raised.place.as_str(), raised.state),
        ("hardware.alert", "hardware:gpu_temperature", State::New)
    );
    rig.run(30).await;
    assert_eq!(finding().unwrap().state, State::New, "not yet 30 s at 82");
    rig.run(1).await;
    let cleared = finding().unwrap();
    assert_eq!(cleared.id, raised.id);
    assert_eq!(cleared.state, State::VerifiedFixed);
}

/// A rig whose Diagnostics holds the `hardware.alert` findings an earlier run left open (their
/// alerts never cleared there) at each of `ids`.
fn rig_after_a_run_with_alerts(hw: &Value, ids: &[&str]) -> (Rig, TestEnv, Arc<Diagnostics>) {
    let rig = Rig::new(hw);
    let env = TestEnv::new();
    let diagnostics = Diagnostics::new(
        env.env.clone(),
        rig.clock.clone(),
        rig.events.clone(),
        DiagnosticsSources::default(),
        DiagnosticsStore::open(&env.env.local_dir().join(STORE_FILE), rig.clock.clone()),
    );
    rig.events
        .set_reporter(&(diagnostics.clone() as Arc<dyn Reporter>));
    for id in ids {
        rig.events.diagnostics_sink().report(
            &lil_protocol::codes::HARDWARE_ALERT,
            PlaceComponent::Hardware,
            id,
            lil_core::events::Op::of("test.op"),
            "A Hardware alert is raised",
            json!({}),
        );
    }
    (rig, env, diagnostics)
}

/// The state of the `hardware.alert` finding at `hardware:<id>`.
fn hardware_state(diagnostics: &Diagnostics, id: &str) -> State {
    let place = format!("hardware:{id}");
    let listed = diagnostics.findings(None, None).findings;
    listed
        .iter()
        .find(|f| f.place == place)
        .unwrap_or_else(|| panic!("no finding at {place}: {listed:?}"))
        .state
}

/// A `hardware.alert` finding left open by an earlier run is verified at the first sample of
/// this run that could have raised its alert and didn't: for the temperature, the first live
/// GPU reading. Samples without one can't raise it, so they leave it open; `gpu_spill`, which
/// only a running job can raise, stays open while none runs.
#[tokio::test] // spec: QA-098, QA-114
async fn a_hardware_finding_of_an_earlier_run_is_verified_once_its_alert_could_raise() {
    let lost = json!({"error": "NVML: no reading yet"});
    let hw = script(vec![lost.clone(), lost, gpu(100_000, 1000)], vec![sys(100)]);
    let (rig, _env, diagnostics) =
        rig_after_a_run_with_alerts(&hw, &["gpu_temperature", "gpu_spill"]);
    rig.run(2).await;
    assert_eq!(
        hardware_state(&diagnostics, "gpu_temperature"),
        State::New,
        "no live reading yet: the alert couldn't raise"
    );
    let live = rig.run(1).await;
    assert!(live.alerts.is_empty(), "{:?}", live.alerts);
    assert_eq!(
        hardware_state(&diagnostics, "gpu_temperature"),
        State::VerifiedFixed
    );
    rig.run(30).await;
    assert_eq!(
        hardware_state(&diagnostics, "gpu_spill"),
        State::New,
        "no job ran: the spill alert couldn't raise"
    );
}

/// A `hardware.alert` finding left open by an earlier run whose condition still holds is never
/// verified: the alert raises again on the open finding, which doesn't come back.
#[tokio::test] // spec: QA-098, QA-114
async fn a_hardware_finding_of_an_earlier_run_whose_alert_still_holds_stays_open() {
    let mut hot = gpu(100_000, 1000);
    hot["temp_c"] = json!(90);
    let hw = script(
        vec![json!({"error": "NVML: no reading yet"}), hot],
        vec![sys(100)],
    );
    let (rig, _env, diagnostics) = rig_after_a_run_with_alerts(&hw, &["gpu_temperature"]);
    rig.run(1).await;
    assert_eq!(hardware_state(&diagnostics, "gpu_temperature"), State::New);
    let raised = rig.run(1).await;
    assert_eq!(raised.alerts.len(), 1, "{:?}", raised.alerts);
    rig.run(60).await;
    let listed = diagnostics.findings(None, None).findings;
    assert_eq!(listed.len(), 1, "{listed:?}");
    assert_eq!(
        (listed[0].state, listed[0].occurrences),
        (State::New, 2),
        "raised again on the open finding: {listed:?}"
    );
}

/// Thermal and power-brake throttling raise their own alerts, each once.
#[tokio::test] // spec: CORE-066
async fn throttle_reasons_raise_their_own_alerts() {
    let with = |bits: u64| {
        let mut g = gpu(100_000, 1000);
        g["throttle"] = json!(bits);
        g
    };
    // 0x40 hardware thermal slowdown, 0x80 hardware power brake, 0x4 a software power cap
    // (neither of the two).
    let rig = Rig::new(&script(
        [0x4, 0x40 | 0x80 | 0x4, 0x80, 0].map(with).to_vec(),
        vec![sys(100)],
    ));
    let one = rig.run(1).await;
    assert!(
        one.alerts.is_empty(),
        "a software power cap alone is not an alert"
    );
    assert_eq!(one.gpu.as_ref().unwrap().throttle, ["sw_power_cap"]);
    let two = rig.run(1).await;
    let ids: Vec<&str> = two.alerts.iter().map(|a| a.id.as_str()).collect();
    assert_eq!(ids, ["gpu_throttle_power_brake", "gpu_throttle_thermal"]);
    assert_eq!(
        two.gpu.as_ref().unwrap().throttle,
        [
            "sw_power_cap",
            "hw_thermal_slowdown",
            "hw_power_brake_slowdown"
        ]
    );
    let three = rig.run(1).await;
    assert_eq!(
        three.alerts.len(),
        2,
        "a throttle alert clears after 30 s without its bit"
    );
    rig.run(31).await;
    let events = rig.events().await;
    let alerts: Vec<(&str, &str)> = events
        .iter()
        .filter(|e| e["kind"] != "sample")
        .map(|e| {
            (
                e["kind"].as_str().unwrap(),
                e["alert"]["id"].as_str().or(e["id"].as_str()).unwrap(),
            )
        })
        .collect();
    assert_eq!(
        alerts,
        [
            ("alert", "gpu_throttle_thermal"),
            ("alert", "gpu_throttle_power_brake"),
            ("alert_cleared", "gpu_throttle_thermal"),
            ("alert_cleared", "gpu_throttle_power_brake"),
        ]
    );
}

// ---------------------------------------------------------------------------------------------
// The snapshot (Appendix F, CORE-060).
// ---------------------------------------------------------------------------------------------

fn keys_with_temp(v: &Value, path: &str, out: &mut Vec<String>) {
    match v {
        Value::Object(map) => {
            for (k, child) in map {
                let here = format!("{path}.{k}");
                if k.to_ascii_lowercase().contains("temp") {
                    out.push(here.clone());
                }
                keys_with_temp(child, &here, out);
            }
        }
        Value::Array(items) => {
            for (i, child) in items.iter().enumerate() {
                keys_with_temp(child, &format!("{path}[{i}]"), out);
            }
        }
        _ => {}
    }
}

/// The snapshot has the pinned shape, and no CPU temperature anywhere (CORE-060).
#[tokio::test] // spec: CORE-059, CORE-060
async fn no_cpu_temperature_field() {
    let mut full = gpu(120_000, 1000);
    full["fan_pct"] = json!(35);
    let rig = Rig::new(&json!({
        "gpu": [full], "gpu_mem": [[{"pid": 5, "local_mib": 10}]],
        "cpu_energy": [{"package_energy_pwh": 0, "package_power_mw": 25_000}],
        "sys": [{"cpu_permille": 100, "per_core_permille": [100, 100], "ram_total_mib": 32768,
                 "ram_used_mib": 4096, "net": [["Ethernet", 1000, 2000]],
                 "disks": [["C:\\", 123456]]}]}));
    let snap = rig.run(1).await;
    let value = serde_json::to_value(&snap).unwrap();
    let mut temps = Vec::new();
    keys_with_temp(&value, "", &mut temps);
    assert_eq!(temps, [".gpu.temp_c"], "only the GPU has a temperature");

    assert!(
        value["ts"]
            .as_str()
            .is_some_and(|ts| ts.len() == 24 && ts.ends_with('Z'))
    );
    assert_eq!(value["ts"], format_ts(T0_MS));
    let shown = &value["gpu"];
    assert_eq!(shown["name"], "Fake GPU");
    assert_eq!(shown["measured"], true, "a boolean");
    assert_eq!(shown["fan_pct"], 35);
    assert_eq!(shown["vram_total_mib"], 16384);
    assert_eq!(shown["energy_mj"], 1000);
    assert_eq!(value["cpu"]["measured"], true);
    assert_eq!(value["cpu"]["package_power_mw"], 25_000);
    assert_eq!(value["cpu"]["per_core_permille"], json!([100, 100]));
    assert_eq!(value["ram"], json!({"total_mib": 32768, "used_mib": 4096}));
    assert_eq!(
        value["disks"],
        json!([{"volume": "C:\\", "free_mib": 123456}])
    );
    assert_eq!(value["sizes"], json!({}));
    assert_eq!(
        value["net"],
        json!([{"adapter": "Ethernet", "rx_bps": 0, "tx_bps": 0}])
    );
    let parts: Vec<(&str, &str)> = value["system_parts"]
        .as_array()
        .unwrap()
        .iter()
        .map(|p| (p["part"].as_str().unwrap(), p["measured"].as_str().unwrap()))
        .collect();
    assert_eq!(
        parts,
        [
            ("gpu", "measured"),
            ("cpu", "measured"),
            ("rest", "unknown")
        ]
    );
    assert_eq!(value["alerts"], json!([]));
    // Before any sample the snapshot is empty but whole.
    let fresh = Rig::new(&script(vec![gpu(1, 1)], vec![sys(0)]));
    let empty = serde_json::to_value(fresh.telemetry.snapshot()).unwrap();
    assert!(empty.get("gpu").is_none() && empty["processes"] == json!([]));
}

/// Network rates are the adapters' running totals over the second.
#[tokio::test] // spec: CORE-059
async fn network_rates_come_from_the_running_totals() {
    let net = |rx: u64, tx: u64| {
        let mut s = sys(0);
        s["net"] = json!([["Ethernet", rx, tx], ["Wi-Fi", 10, 10]]);
        s
    };
    let rig = Rig::new(&json!({"gpu": null, "gpu_mem": null, "cpu_energy": null,
        "sys": [net(1_000, 500), net(4_000, 900), net(100, 100)]}));
    rig.run(1).await;
    let two = rig.run(1).await;
    assert_eq!(two.net[0].rx_bps, 3_000);
    assert_eq!(two.net[0].tx_bps, 400);
    assert_eq!(two.net[1].rx_bps, 0);
    let three = rig.run(1).await;
    assert_eq!(
        three.net[0].rx_bps, 0,
        "a total that went down was reset: no negative rate"
    );
    assert_eq!(
        rig.series("net.rx", "1s")
            .await
            .iter()
            .map(|p| p.2)
            .collect::<Vec<_>>(),
        [0.0, 3000.0, 0.0]
    );
    assert_eq!(
        rig.series("net.tx", "1s")
            .await
            .iter()
            .map(|p| p.2)
            .collect::<Vec<_>>(),
        [0.0, 400.0, 0.0]
    );
}

// ---------------------------------------------------------------------------------------------
// The series tool's rules (Appendix F).
// ---------------------------------------------------------------------------------------------

#[tokio::test] // spec: CORE-062, CORE-146
async fn series_rejects_what_it_cannot_answer() {
    let rig = Rig::new(&script(vec![gpu(1, 1)], vec![sys(0)]));
    rig.run(2).await;
    let query = |metrics: &[&str], from: &str, to: &str, res: Option<&str>| SeriesQuery {
        metrics: metrics.iter().map(|m| (*m).to_string()).collect(),
        from: from.into(),
        to: to.into(),
        resolution: res.map(str::to_string),
    };
    let (a, b) = ("2027-01-15T08:00:00Z", "2027-01-15T09:00:00Z");
    for bad in [
        query(&[], a, b, None),
        query(&["cpu.temp"], a, b, None),
        query(&["gpu.util"], "yesterday", b, None),
        query(&["gpu.util"], b, a, None),
        query(&["gpu.util"], a, "2027-01-15T09:00:00+02:00", None),
        query(&["gpu.util"], a, b, Some("5s")),
    ] {
        let err = rig.telemetry.series(bad).await.unwrap_err();
        assert_eq!(err.code, "params.invalid", "{}", err.message);
    }
    // Both bounds are included: a range of exactly the first sample's millisecond has it.
    let first = format_ts(T0_MS);
    let got = rig
        .telemetry
        .series(query(&["gpu.util"], &first, &first, Some("1s")))
        .await
        .unwrap();
    assert_eq!(got.series[0].points.len(), 1);
    let none = rig
        .telemetry
        .series(query(
            &["gpu.util"],
            &format_ts(T0_MS + 1),
            &format_ts(T0_MS + 1),
            Some("1s"),
        ))
        .await
        .unwrap();
    assert!(none.series[0].points.is_empty());
    // More than 3,600 points of one metric is params.invalid.
    let long = Rig::new(&script(vec![gpu(1, 1)], vec![sys(0)]));
    long.telemetry.tick(3601).await;
    let err = long
        .telemetry
        .series(query(
            &["gpu.util"],
            "1970-01-01T00:00:00Z",
            "2100-01-01T00:00:00Z",
            Some("1s"),
        ))
        .await
        .unwrap_err();
    assert_eq!(err.code, "params.invalid");
    let ok = long
        .telemetry
        .series(query(
            &["gpu.util"],
            "1970-01-01T00:00:00Z",
            "2100-01-01T00:00:00Z",
            Some("1m"),
        ))
        .await
        .unwrap();
    assert_eq!(ok.series[0].points.len(), 1);
}

#[test] // spec: CORE-146
fn timestamps_are_rfc_3339_utc_with_milliseconds() {
    assert_eq!(format_ts(T0_MS), "2027-01-15T08:00:00.000Z");
    assert_eq!(format_ts(T0_MS + 123), "2027-01-15T08:00:00.123Z");
    assert_eq!(format_ts(-1), "1969-12-31T23:59:59.999Z");
    for ms in [0, 1, 999, T0_MS, T0_MS + 86_399_123, 4_107_542_400_000] {
        assert_eq!(parse_ts(&format_ts(ms)), Some(ms), "{ms}");
    }
    assert_eq!(parse_ts("2027-01-15T08:00:00Z"), Some(T0_MS));
    assert_eq!(parse_ts("2027-01-15T08:00:00.5Z"), Some(T0_MS + 500));
    assert_eq!(parse_ts("2027-01-15T08:00:00.123456Z"), Some(T0_MS + 123));
    for bad in [
        "2027-01-15T08:00:00",
        "2027-01-15 08:00:00Z",
        "2027-01-15T08:00:00+00:00",
        "2027-13-15T08:00:00Z",
        "2027-02-30T08:00:00Z",
        "2027-01-15T24:00:00Z",
        "2027-01-15T08:00:00.Z",
        "",
    ] {
        assert_eq!(parse_ts(bad), None, "{bad:?}");
    }
}

// ---------------------------------------------------------------------------------------------
// A damaged telemetry.db (CORE-004).
// ---------------------------------------------------------------------------------------------

/// A clock that runs 1000 times faster than real time, so the real milliseconds the start
/// spends opening `telemetry.db` are seconds of it.
#[derive(Debug)]
struct FastClock {
    start: std::time::Instant,
    utc0: std::time::SystemTime,
}

impl Clock for FastClock {
    fn monotonic(&self) -> Duration {
        self.start.elapsed() * 1000
    }

    fn utc_now(&self) -> std::time::SystemTime {
        self.utc0 + self.start.elapsed() * 1000
    }

    fn local_offset_secs(&self, _utc: std::time::SystemTime) -> i32 {
        0
    }
}

/// The start reads the wall and monotonic clocks at one instant, so a monotonic time maps to
/// the wall time it was (`Telemetry::wall_ms`, a job's `from` and `to`), however long the
/// database took to open: reading them on either side of the open shifted every mapped time by
/// the open's length.
#[tokio::test] // spec: CORE-065
async fn monotonic_times_map_to_their_wall_times() {
    let dir = tempfile::tempdir().unwrap();
    let clock = Arc::new(FastClock {
        start: std::time::Instant::now(),
        utc0: std::time::UNIX_EPOCH + Duration::from_secs(1_800_000_000),
    });
    let events = Arc::new(EventBus::new(clock.clone()));
    let before = clock.monotonic();
    let telemetry = Telemetry::start(
        HwSources::none(),
        dir.path().join("telemetry.db"),
        clock.clone(),
        PowerSettings::default(),
        events,
        TickMode::Manual,
    );
    let took = i64::try_from((clock.monotonic() - before).as_millis()).unwrap();
    let (utc, mono) = (clock.utc_now(), clock.monotonic());
    let utc_ms = i64::try_from(
        utc.duration_since(std::time::UNIX_EPOCH)
            .unwrap()
            .as_millis(),
    )
    .unwrap();
    let off = (telemetry.wall_ms(mono) - utc_ms).abs();
    assert!(
        off < took / 4,
        "a monotonic time maps {off} ms away from its wall time (the start took {took} ms)"
    );
}

/// 4 KiB of 0xAB is not a database: it is renamed to `telemetry.db.damaged-<utc>` with its
/// bytes intact, and a new database answers. Nothing is deleted.
#[tokio::test] // spec: CORE-004, QA-055
async fn damaged_db_is_set_aside_and_recreated() {
    let dir = tempfile::tempdir().unwrap();
    let db = dir.path().join("telemetry.db");
    lil_testkit::files::write_file(&db, &[0xAB_u8; 4096]);
    let damaged = sha256_file(&db);
    let rig = Rig::over(
        HwSources::from_fake(
            FakeHwScript::new(script(vec![gpu(100_000, 1000)], vec![sys(100)])).sources(),
        ),
        PowerSettings::default(),
        dir,
    );
    rig.run(2).await;
    assert_eq!(
        rig.series("gpu.power", "1s").await.len(),
        2,
        "the new database answers"
    );

    let aside = rig
        .db
        .with_file_name("telemetry.db.damaged-20270115T080000Z");
    assert_eq!(sha256_file(&aside), damaged, "the old bytes are kept");
    let names: Vec<String> = std::fs::read_dir(rig.db.parent().unwrap())
        .unwrap()
        .map(|e| e.unwrap().file_name().to_string_lossy().into_owned())
        .collect();
    assert_eq!(
        names
            .iter()
            .filter(|n| n.starts_with("telemetry.db.damaged-"))
            .count(),
        1,
        "{names:?}"
    );
}

// ---------------------------------------------------------------------------------------------
// Jobs' energy (Appendix F, CORE-065).
// ---------------------------------------------------------------------------------------------

fn job(id: &str, from: i64, to: i64, idle_unknown: bool) -> JobEnergy {
    JobEnergy {
        job_id: id.into(),
        workspace: "loose".into(),
        from: format_ts(from),
        to: format_ts(to),
        gpu_mj_gross: 1_500_000,
        gpu_mj_above_idle: 1_200_000,
        cpu_mj_gross: 75_000,
        cpu_mj_above_idle: 50_000,
        system_mj: 1_900_000,
        gpu_seconds_milli: 7_500,
        measured: Measured {
            gpu: true,
            cpu: false,
        },
        idle_unknown,
        fit: None,
    }
}

/// `put_job_energy` and `job_energy` round-trip the Appendix F shape; `idle_unknown` is there
/// only when true; a second write for a job replaces the first.
#[tokio::test] // spec: CORE-065, CORE-146
async fn job_energy_round_trips_the_appendix_f_shape() {
    let rig = Rig::new(&script(vec![gpu(1, 1)], vec![sys(0)]));
    let t = rig.telemetry.clone();
    t.put_job_energy(&job("j_aaaaaaaaaaaaaaaa", T0_MS, T0_MS + 10_000, false))
        .await
        .unwrap();
    t.put_job_energy(&job(
        "j_bbbbbbbbbbbbbbbb",
        T0_MS + 20_000,
        T0_MS + 30_500,
        true,
    ))
    .await
    .unwrap();

    let all = t.job_energy(JobEnergyQuery::default()).await.unwrap();
    assert_eq!(
        all.iter().map(|j| j.job_id.as_str()).collect::<Vec<_>>(),
        ["j_bbbbbbbbbbbbbbbb", "j_aaaaaaaaaaaaaaaa"],
        "newest first"
    );
    let a = serde_json::to_value(&all[1]).unwrap();
    assert_eq!(
        a,
        json!({"job_id": "j_aaaaaaaaaaaaaaaa", "workspace": "loose",
               "from": "2027-01-15T08:00:00.000Z", "to": "2027-01-15T08:00:10.000Z",
               "gpu_mj_gross": 1_500_000, "gpu_mj_above_idle": 1_200_000,
               "cpu_mj_gross": 75_000, "cpu_mj_above_idle": 50_000, "system_mj": 1_900_000,
               "gpu_seconds_milli": 7_500, "measured": {"gpu": true, "cpu": false},
               "fit": null}),
        "no idle_unknown key when it is false; fit is null without a fit signal"
    );
    let b = serde_json::to_value(&all[0]).unwrap();
    assert_eq!(b["idle_unknown"], true);
    assert_eq!(b["to"], "2027-01-15T08:00:30.500Z");

    let by_id = t
        .job_energy(JobEnergyQuery {
            job_ids: Some(vec!["j_aaaaaaaaaaaaaaaa".into()]),
            ..JobEnergyQuery::default()
        })
        .await
        .unwrap();
    assert_eq!(by_id.len(), 1);
    // Jobs that overlap a range.
    let in_range = t
        .job_energy(JobEnergyQuery {
            from: Some(format_ts(T0_MS + 15_000)),
            to: Some(format_ts(T0_MS + 25_000)),
            ..JobEnergyQuery::default()
        })
        .await
        .unwrap();
    assert_eq!(in_range.len(), 1);
    assert_eq!(in_range[0].job_id, "j_bbbbbbbbbbbbbbbb");
    let limited = t
        .job_energy(JobEnergyQuery {
            limit: Some(1),
            ..JobEnergyQuery::default()
        })
        .await
        .unwrap();
    assert_eq!(limited.len(), 1);

    // A second write replaces.
    let mut again = job("j_aaaaaaaaaaaaaaaa", T0_MS, T0_MS + 10_000, true);
    again.gpu_mj_gross = 7;
    t.put_job_energy(&again).await.unwrap();
    let replaced = t
        .job_energy(JobEnergyQuery {
            job_ids: Some(vec!["j_aaaaaaaaaaaaaaaa".into()]),
            ..JobEnergyQuery::default()
        })
        .await
        .unwrap();
    assert_eq!(
        (
            replaced.len(),
            replaced[0].gpu_mj_gross,
            replaced[0].idle_unknown
        ),
        (1, 7, true)
    );

    for bad in [
        JobEnergyQuery {
            from: Some("soon".into()),
            ..JobEnergyQuery::default()
        },
        JobEnergyQuery {
            limit: Some(0),
            ..JobEnergyQuery::default()
        },
        JobEnergyQuery {
            limit: Some(501),
            ..JobEnergyQuery::default()
        },
    ] {
        assert_eq!(t.job_energy(bad).await.unwrap_err().code, "params.invalid");
    }
    let mut broken = job("j_cccccccccccccccc", T0_MS, T0_MS, false);
    broken.from = "never".into();
    assert_eq!(
        t.put_job_energy(&broken).await.unwrap_err().code,
        "params.invalid"
    );
}

/// A GPU script with a start at `lead` seconds of idle samples (`quiet` of them at the given
/// idle powers, the rest at 150 W and 50 % utilisation), then 10 window seconds at 200 W.
fn window_script(lead: usize, quiet: &[(usize, u64)]) -> Value {
    let mut counter = 0;
    let mut readings = Vec::new();
    for i in 0..lead + 10 {
        let in_window = i >= lead;
        let idle = quiet.iter().find(|(at, _)| *at == i);
        let (util, power) = match (in_window, idle) {
            (true, _) => (50, 200_000),
            (false, Some((_, mw))) => (2, *mw),
            (false, None) => (50, 150_000),
        };
        counter += power; // mW for one second is mJ
        let mut g = gpu(power, counter);
        g["util_pct"] = json!(util);
        g["sm_by_pid"] = json!([[200, 750], [100, 250]]);
        readings.push(g);
    }
    let mut busy = sys(500);
    busy["procs"] = json!([[200, 0, 70]]);
    json!({"gpu": readings, "gpu_mem": [[]], "cpu_energy": null, "sys": [busy]})
}

/// `energy_between` over a 10-second window: the GPU energy of its samples, each process's SM
/// share (permille-seconds), the tracked process's CPU time with every other process together
/// under pid 0, and the idle baseline (CORE-065 clarification).
#[tokio::test] // spec: CORE-065
async fn energy_between_reports_totals_shares_and_idle_baselines() {
    // (a) three samples under 5 % in the 60 s before the window, at 40, 42 and 44 W: 42 W.
    let rig = Rig::new(&window_script(
        70,
        &[(10, 40_000), (30, 42_000), (50, 44_000), (5, 90_000)],
    ));
    // The last quiet one is 65 s before the window: it doesn't count.
    rig.telemetry.track(200, "comfyui");
    rig.run(80).await;
    let (from, to) = (Duration::from_secs(69), Duration::from_secs(79));
    let slice = rig.telemetry.energy_between(from, to).await;
    assert_eq!(slice.idle_gpu_mw, Some(42_000));
    assert_eq!(slice.gpu_mj, 2_000_000, "ten seconds at 200 W");
    assert!(slice.gpu_measured);
    assert!(!slice.cpu_measured, "no Energy Meter and no TDP");
    assert_eq!(slice.cpu_mj, 0);
    assert_eq!(slice.sm_by_pid, BTreeMap::from([(100, 2500), (200, 7500)]));
    // 500 ‰ of two cores for 10 s is 10 000 ms; the engine used 0 here, the rest is pid 0's.
    assert_eq!(slice.cpu_ms_by_pid.get(&0), Some(&10_000));
}

#[tokio::test] // spec: CORE-065
async fn idle_baseline_falls_back_to_the_lowest_minute_then_to_unknown() {
    // (b) No sample under 5 % utilisation in the 60 s before the window; 1-minute averages of
    // 80, 55 and 70 W over the hour before it: 55 W.
    let mut readings = Vec::new();
    let mut counter = 0;
    for minute_power in [80_000_u64, 55_000, 70_000] {
        for _ in 0..60 {
            counter += minute_power;
            readings.push(gpu(minute_power, counter));
        }
    }
    for _ in 0..11 {
        counter += 200_000;
        readings.push(gpu(200_000, counter));
    }
    let rig = Rig::new(&script(readings, vec![sys(0)]));
    rig.run(191).await;
    let slice = rig
        .telemetry
        .energy_between(Duration::from_secs(180), Duration::from_secs(190))
        .await;
    assert_eq!(slice.idle_gpu_mw, Some(55_000));
    assert_eq!(slice.gpu_mj, 2_000_000);

    // (c) A fresh database: no baseline at all.
    let fresh = Rig::new(&script(vec![gpu(200_000, 1000)], vec![sys(0)]));
    fresh.run(10).await;
    let none = fresh
        .telemetry
        .energy_between(Duration::from_secs(0), Duration::from_secs(9))
        .await;
    assert_eq!((none.idle_gpu_mw, none.idle_cpu_mw), (None, None));
}

// ---------------------------------------------------------------------------------------------
// The scheduler's hooks.
// ---------------------------------------------------------------------------------------------

/// `on_sample` runs after every sample, `vram` shows the latest GPU reading and the processes'
/// local usage, and with no GPU there is no VRAM view (the scheduler then does no VRAM check).
#[tokio::test] // spec: ARCH-071
async fn vram_and_the_sample_hook_serve_the_scheduler() {
    let hw = json!({"gpu": [gpu(100_000, 1000)], "cpu_energy": null, "sys": [sys(0)],
        "gpu_mem": [[{"pid": 4, "local_mib": 300}, {"pid": 9, "local_mib": 1000}]]});
    let rig = Rig::new(&hw);
    assert!(rig.telemetry.vram().is_none(), "nothing has been read");
    let samples = Arc::new(AtomicU64::new(0));
    let counted = samples.clone();
    rig.telemetry.on_sample(Box::new(move || {
        counted.fetch_add(1, Ordering::SeqCst);
    }));
    rig.run(3).await;
    assert_eq!(samples.load(Ordering::SeqCst), 3);
    assert_eq!(rig.telemetry.sample_count(), 3);
    let vram = rig.telemetry.vram().unwrap();
    assert_eq!((vram.total_mib, vram.nvml_free_mib), (16384, 16384 - 2048));
    assert_eq!(
        vram.local_by_pid,
        Some(BTreeMap::from([(4, 300), (9, 1000)]))
    );

    let no_gpu =
        Rig::new(&json!({"gpu": null, "gpu_mem": null, "cpu_energy": null, "sys": [sys(0)]}));
    no_gpu.run(2).await;
    assert!(no_gpu.telemetry.vram().is_none());
    assert!(!no_gpu.telemetry.has_gpu());
}

/// A real-mode telemetry samples on its own, once a second, and stops when told to. The test
/// runs on tokio's paused clock and the `FakeClock`: the sampler's timer jumps ahead while the
/// test waits, so it takes no wall time (Task 9 review M8).
#[tokio::test(start_paused = true)] // spec: CORE-061
async fn the_real_sampler_runs_on_its_own_and_stops() {
    let dir = tempfile::tempdir().unwrap();
    let clock = FakeClock::new();
    let events = Arc::new(EventBus::new(clock.clone()));
    let sources = HwSources::from_fake(
        FakeHwScript::new(script(vec![gpu(100_000, 1000)], vec![sys(100)])).sources(),
    );
    let telemetry = Telemetry::start(
        sources,
        dir.path().join("telemetry.db"),
        clock,
        PowerSettings::default(),
        events,
        TickMode::Real,
    );
    let snap = telemetry.wait_for_samples(2).await;
    assert!(snap.gpu.is_some());
    // `tick` belongs to the manual mode: the real sampler takes no extra samples for it.
    let before = telemetry.sample_count();
    telemetry.tick(50).await;
    assert!(telemetry.sample_count() <= before + 1);
    // `shutdown` returns once the sampler task has ended, so the count can't move again.
    telemetry.shutdown().await.expect("telemetry.db closes");
    let after = telemetry.sample_count();
    for _ in 0..5 {
        tokio::task::yield_now().await;
    }
    assert_eq!(
        telemetry.sample_count(),
        after,
        "no samples after the shutdown"
    );
}

// ---------------------------------------------------------------------------------------------
// The hardware profile (CORE-067).
// ---------------------------------------------------------------------------------------------

fn ws_ref(ws: &Path) -> WorkspaceRef {
    let canonical = std::fs::canonicalize(ws).expect("canonicalize");
    let text = canonical.to_string_lossy().into_owned();
    WorkspaceRef {
        id: lil_platform::Env::workspace_hash(&canonical),
        path: PathBuf::from(text.strip_prefix(r"\\?\").unwrap_or(&text)),
    }
}

async fn open_workspace(
    env: &TestEnv,
    ws: &Path,
) -> (Arc<WorkspaceHub>, Arc<lil_core::workspace::OpenWorkspace>) {
    let states = Arc::new(
        StateRegistry::open(&env.env, Arc::new(|what: &str| panic!("fatal: {what}"))).unwrap(),
    );
    let clock: Arc<dyn Clock> = FakeClock::new();
    let events = Arc::new(EventBus::new(clock.clone()));
    let ids: Arc<dyn IdSource> = Arc::new(SeqIds::new());
    let hub = WorkspaceHub::new(
        env.env.clone(),
        states,
        events,
        clock,
        ids,
        FailPoints::none(),
        Arc::new(SystemProbe),
        lil_core::watch::WatchConfig::default(),
    );
    let open = hub.open(&ws_ref(ws)).await.expect("the workspace opens");
    (hub, open)
}

async fn snapshot_of(gpu_name: &str, vram_mib: u64, ram_mib: u64) -> Snapshot {
    let mut g = gpu(100_000, 1000);
    g["name"] = json!(gpu_name);
    g["vram_total_mib"] = json!(vram_mib);
    let mut s = sys(100);
    s["ram_total_mib"] = json!(ram_mib);
    Rig::new(&script(vec![g], vec![s])).telemetry.tick(1).await
}

/// `text` with the line ending of `like`.
fn eol_of(like: &str, text: &str) -> String {
    if like.contains("\r\n") {
        text.replace('\n', "\r\n")
    } else {
        text.to_string()
    }
}

/// The workspace file of `ws` with its workspace id added (QA-038), so the open, which adds
/// it to a file without one, leaves the file as it is; not written yet.
fn with_id(env: &TestEnv, ws: &Path) -> String {
    let text = std::fs::read_to_string(ws.join("lilith.yaml")).unwrap();
    let line = lil_testkit::workspace::workspace_id_line(&env.workspace_id(ws));
    format!("{text}{}", eol_of(&text, &line))
}

/// The workspace file's `hardware` key is rewritten, in place and leaving the rest of the file
/// as it was, only when `gpu`, `vram_gb` or `ram_gb` differs (CORE-067).
#[tokio::test(flavor = "multi_thread")] // spec: CORE-067
async fn profile_written_only_on_change_through_a_targeted_yaml_edit() {
    let env = TestEnv::new();
    let ws = env.copy_fixture_workspace("hardware");
    env.register_workspace(&ws, true);
    let file = ws.join("lilith.yaml");
    let original = with_id(&env, &ws);
    let with_old = format!(
        "{original}{}",
        eol_of(
            &original,
            "\nhardware:\n  gpu: Old GPU\n  vram_gb: 8\n  ram_gb: 16\n  detected: 2026-01-01\n"
        )
    );
    lil_testkit::files::write_file(&file, with_old.as_bytes());
    let (_hub, open) = open_workspace(&env, &ws).await;

    let snap = snapshot_of("Fake RTX 9090", 16_384, 32_768).await;
    assert!(
        profile_check(&open, &snap).await.unwrap(),
        "the profile differs"
    );
    let updated = std::fs::read_to_string(&file).unwrap();
    assert_eq!(
        updated,
        format!(
            "{original}{}",
            eol_of(
                &original,
                "\nhardware:\n  gpu: Fake RTX 9090\n  vram_gb: 16\n  ram_gb: 32\n  detected: 2027-01-15\n"
            )
        ),
        "only the hardware block changed"
    );

    let before = sha256_file(&file);
    assert!(
        !profile_check(&open, &snap).await.unwrap(),
        "nothing changed"
    );
    assert_eq!(sha256_file(&file), before, "the file is not rewritten");
    // Sizes within the same gigabyte are not a change.
    let near = snapshot_of("Fake RTX 9090", 16_376, 32_616).await;
    assert!(!profile_check(&open, &near).await.unwrap());

    // Another GPU is a change; so is a RAM upgrade.
    assert!(
        profile_check(&open, &snapshot_of("Other GPU", 16_384, 32_768).await)
            .await
            .unwrap()
    );
    assert!(
        profile_check(&open, &snapshot_of("Other GPU", 16_384, 65_536).await)
            .await
            .unwrap()
    );
    let text = std::fs::read_to_string(&file).unwrap();
    assert!(
        text.contains("gpu: Other GPU") && text.contains("ram_gb: 64"),
        "{text}"
    );

    // Before anything is read there is nothing to write.
    let empty = Rig::new(&script(vec![gpu(1, 1)], vec![sys(0)]))
        .telemetry
        .snapshot();
    assert!(!profile_check(&open, &empty).await.unwrap());
}

/// A workspace file with no `hardware` key gets the block appended; a machine without a GPU
/// is written as `none`.
#[tokio::test(flavor = "multi_thread")] // spec: CORE-067
async fn profile_appends_a_missing_hardware_block() {
    let env = TestEnv::new();
    let ws = env.copy_fixture_workspace("hardware-new");
    env.register_workspace(&ws, true);
    let file = ws.join("lilith.yaml");
    let original = with_id(&env, &ws);
    lil_testkit::files::write_file(&file, original.as_bytes());
    let (_hub, open) = open_workspace(&env, &ws).await;

    let no_gpu =
        Rig::new(&json!({"gpu": null, "gpu_mem": null, "cpu_energy": null, "sys": [sys(0)]}));
    let snap = no_gpu.run(1).await;
    assert!(profile_check(&open, &snap).await.unwrap());
    assert_eq!(
        std::fs::read_to_string(&file).unwrap(),
        format!(
            "{original}{}",
            eol_of(
                &original,
                "hardware:\n  gpu: none\n  vram_gb: 0\n  ram_gb: 32\n  detected: 2027-01-15\n"
            )
        )
    );
    assert!(!profile_check(&open, &snap).await.unwrap());
}

/// Subscribing to the `telemetry` topic with a cursor the history can't serve gets the current
/// `Snapshot` (ARCH-044; the topic's snapshot provider).
#[tokio::test] // spec: CORE-068
async fn the_topic_snapshot_is_the_snapshot() {
    let rig = Rig::new(&script(vec![gpu(100_000, 1000)], vec![sys(100)]));
    lil_core::telemetry::register_snapshot(&rig.events, &rig.telemetry);
    rig.run(2).await;
    let (tx, mut rx) = mpsc::channel(64);
    rig.events.attach(5, tx);
    // A cursor from an earlier core is beyond the topic's sequence number.
    let since = BTreeMap::from([("telemetry".to_string(), 999)]);
    rig.events
        .subscribe(5, &["telemetry".to_string()], &since)
        .await;
    let line = tokio::time::timeout(Duration::from_secs(10), rx.recv())
        .await
        .expect("the snapshot arrives")
        .unwrap();
    let message: Value = serde_json::from_str(&line).unwrap();
    assert_eq!(message["params"]["kind"], "snapshot");
    assert_eq!(
        message["params"]["data"],
        serde_json::to_value(rig.telemetry.snapshot()).unwrap()
    );
}

/// A window is open at its start: two windows that meet at a sample count it once, and the
/// sample at exactly the start belongs to the window before (Task 9 review M5).
#[tokio::test] // spec: CORE-065
async fn windows_that_meet_count_their_shared_sample_once() {
    let rig = Rig::new(&script(
        (0..30).map(|i| gpu(100_000, i * 100_000)).collect(),
        vec![sys(0)],
    ));
    rig.run(30).await;
    let at = Duration::from_secs;
    let first = rig.telemetry.energy_between(at(0), at(10)).await;
    let second = rig.telemetry.energy_between(at(10), at(20)).await;
    let whole = rig.telemetry.energy_between(at(0), at(20)).await;
    assert_eq!(
        (first.gpu_mj, second.gpu_mj, whole.gpu_mj),
        (1_000_000, 1_000_000, 2_000_000),
        "ten one-second samples each; the one at 10 s is in the first window only"
    );
}

// ---------------------------------------------------------------------------------------------
// Fixes of Task 9's review.
// ---------------------------------------------------------------------------------------------

/// A GPU that answers NotSupported for one field (the NVML source turns that into an unknown
/// field: power `None`, temperature, clocks and throttle reasons 0, no per-process shares) is not
/// a lost GPU: the sample stays the device's own, the VRAM view stays, and no alert follows from
/// a 0 (I1). The same GPU with each field missing in turn.
#[tokio::test] // spec: CORE-059, ARCH-071
async fn a_gpu_missing_any_one_optional_field_is_never_read_as_lost() {
    for missing in [
        "power_mw",
        "temp_c",
        "sm_clock_mhz",
        "mem_clock_mhz",
        "throttle",
        "sm_by_pid",
    ] {
        let mut entry = gpu(100_000, 1000);
        entry["sm_by_pid"] = json!([[7, 500]]);
        entry.as_object_mut().unwrap().shift_remove(missing);
        let rig = Rig::new(&script(vec![entry], vec![sys(100)]));
        let snap = rig.run(3).await;
        let shown = snap
            .gpu
            .as_ref()
            .unwrap_or_else(|| panic!("{missing}: no GPU"));
        assert!(shown.measured, "{missing}: the sample is the device's own");
        assert_eq!(shown.vram_total_mib, 16384, "{missing}");
        assert!(
            rig.telemetry.vram().is_some(),
            "{missing}: the VRAM check stays"
        );
        assert!(snap.alerts.is_empty(), "{missing}: nothing to alert on");
        assert_eq!(rig.series("gpu.util", "1s").await.len(), 3, "{missing}");
        assert_eq!(rig.series("gpu.energy", "1s").await.len(), 3, "{missing}");
    }
}

/// A damaged database's side files are set aside with their bytes: the check reads the file
/// read-only, so the old `-wal` is not checkpointed into it and deleted (I2).
#[tokio::test] // spec: CORE-004
async fn a_damaged_databases_wal_is_set_aside_with_its_bytes() {
    let source = tempfile::tempdir().unwrap();
    let dir = tempfile::tempdir().unwrap();
    let (db, wal) = (
        dir.path().join("telemetry.db"),
        dir.path().join("telemetry.db-wal"),
    );
    {
        // A database of another version whose newest pages are still in the WAL, as after a
        // crash: copied while its connection is open, with no checkpoint.
        let conn = rusqlite::Connection::open(source.path().join("telemetry.db")).unwrap();
        conn.execute_batch(
            "PRAGMA journal_mode=WAL; PRAGMA wal_autocheckpoint=0; \
             CREATE TABLE t (x); INSERT INTO t VALUES (1), (2), (3); PRAGMA user_version=7;",
        )
        .unwrap();
        let copy = |from: &str, to: &Path| {
            lil_testkit::files::write_file(
                to,
                &std::fs::read(source.path().join(from)).expect("the source file is there"),
            );
        };
        copy("telemetry.db", &db);
        copy("telemetry.db-wal", &wal);
    }
    let (db_sha, wal_sha) = (sha256_file(&db), sha256_file(&wal));
    assert!(std::fs::metadata(&wal).unwrap().len() > 0);

    let rig = Rig::over(
        HwSources::from_fake(FakeHwScript::new(script(vec![gpu(1, 1)], vec![sys(0)])).sources()),
        PowerSettings::default(),
        dir,
    );
    rig.run(2).await;
    assert_eq!(
        rig.series("ram.used", "1s").await.len(),
        2,
        "a new database answers"
    );
    let folder = rig.db.parent().unwrap();
    let kept = |name: &str| folder.join(format!("{name}.damaged-20270115T080000Z"));
    assert_eq!(
        sha256_file(&kept("telemetry.db")),
        db_sha,
        "the old file is as it was"
    );
    assert_eq!(
        sha256_file(&kept("telemetry.db-wal")),
        wal_sha,
        "the old write-ahead log was renamed aside, not consumed"
    );
}

/// A sample that misses the energy counter between two that have it does not count its
/// interval twice: the next delta carries the whole interval, measured (I3).
#[tokio::test] // spec: CORE-063
async fn a_missed_counter_reading_does_not_count_its_interval_twice() {
    let mut missed = gpu(100_000, 0);
    missed.as_object_mut().unwrap().shift_remove("energy_mj");
    let rig = Rig::new(&script(
        vec![gpu(100_000, 0), missed, gpu(100_000, 200_000)],
        vec![sys(0)],
    ));
    rig.run(3).await;
    assert_eq!(rig.total("gpu.energy", "1s").await, 200_000.0);
    assert_eq!(
        rig.series("gpu.energy", "1s").await.len(),
        2,
        "no energy for the missed row"
    );
    assert!(
        rig.est_bits().iter().all(|bits| bits & 2 == 0),
        "nothing was estimated"
    );
}

/// The default resolution never promises more than the point limit, and does not pick a
/// resolution whose rows are gone (M1).
#[tokio::test] // spec: CORE-062
async fn the_default_resolution_fits_the_limit_and_the_retention() {
    let rig = Rig::new(&script(vec![gpu(1, 1)], vec![sys(0)]));
    rig.run(3601).await;
    let range = |from: i64, to: i64| SeriesQuery {
        metrics: vec!["gpu.util".into()],
        from: format_ts(from),
        to: format_ts(to),
        resolution: None,
    };
    // One hour of 1 Hz samples, both ends included, is 3,601 of them: it must not be asked of
    // the 1-second rows.
    let got = rig
        .telemetry
        .series(range(T0_MS, T0_MS + 3_600_000))
        .await
        .expect("the default resolution fits");
    assert_eq!(got.series[0].points.len(), 61, "minute rows");
    let short = rig
        .telemetry
        .series(range(T0_MS, T0_MS + 3_599_000))
        .await
        .unwrap();
    assert_eq!(short.series[0].points.len(), 3600, "one second apart");

    // Two days on, a half-hour range from the first day has no 1-second rows left: minute rows.
    rig.clock.advance(Duration::from_secs(2 * 86_400));
    rig.telemetry.tick(1).await;
    let old = rig
        .telemetry
        .series(range(T0_MS, T0_MS + 1_800_000))
        .await
        .unwrap();
    assert_eq!(
        old.series[0].points.len(),
        31,
        "minute rows, not an empty answer"
    );
}

/// Samples taken at once are stored and published in the order they were taken (M2).
#[tokio::test(flavor = "multi_thread", worker_threads = 4)] // spec: CORE-066
async fn concurrent_samples_are_published_in_order() {
    let rig = Rig::new(&script(vec![gpu(100_000, 1000)], vec![sys(100)]));
    let ticks: Vec<_> = (0..12)
        .map(|_| {
            let t = rig.telemetry.clone();
            tokio::spawn(async move { t.tick(1).await })
        })
        .collect();
    for t in ticks {
        t.await.unwrap();
    }
    let times: Vec<String> = rig
        .events()
        .await
        .iter()
        .filter(|e| e["kind"] == "sample")
        .map(|e| e["snapshot"]["ts"].as_str().unwrap().to_string())
        .collect();
    assert_eq!(times.len(), 12);
    assert!(times.windows(2).all(|w| w[0] < w[1]), "{times:?}");
    assert_eq!(rig.telemetry.snapshot().ts, *times.last().unwrap());
}

/// A lost GPU that stays lost is not opened again every second: the attempts back off, 3, 6, 12,
/// 24 … steps apart (M6).
#[tokio::test] // spec: CORE-059
async fn reopening_a_lost_gpu_backs_off() {
    let lost = json!({"error": "NVML: the driver was unloaded"});
    let rig = Rig::new(&script(vec![gpu(100_000, 1000), lost], vec![sys(100)]));
    let attempts = Arc::new(AtomicU64::new(0));
    let counted = attempts.clone();
    rig.telemetry.set_gpu_opener(Box::new(move || {
        counted.fetch_add(1, Ordering::SeqCst);
        None
    }));
    rig.run(61).await;
    // At the starts of steps 5, 9, 16, 29 and 54 (3, 7, 14, 27 and 52 failures in).
    assert_eq!(attempts.load(Ordering::SeqCst), 5);
}

/// A database that already holds samples from a run whose clock was ahead does not make this
/// run's samples collide with them (M7).
#[tokio::test] // spec: CORE-062
async fn a_clock_set_back_between_runs_does_not_lose_samples() {
    let hw = script(vec![gpu(100_000, 1000)], vec![sys(100)]);
    let first = Rig::new(&hw);
    first.run(3).await;
    // The second run's clock starts at the same instant as the first run's did.
    let second = Rig::at(
        HwSources::from_fake(FakeHwScript::new(hw).sources()),
        PowerSettings::default(),
        first.db.clone(),
        None,
    );
    second.run(3).await;
    assert_eq!(first.series("ram.used", "1s").await.len(), 6);
}

/// The folder-size probe never blocks the sampler: it answers nothing at first, walks on a
/// thread of its own, and then answers with the size (M9); and the sampler asks again at every
/// step until the first answer, then every 5 minutes.
#[tokio::test] // spec: CORE-059
async fn folder_sizes_are_measured_off_the_sampler_thread() {
    let dir = tempfile::tempdir().unwrap();
    let mib = vec![1_u8; 1024 * 1024];
    lil_testkit::files::write_file(
        &dir.path().join("a.bin"),
        &[mib.clone(), mib.clone()].concat(),
    );
    lil_testkit::files::write_file(&dir.path().join("sub").join("b.bin"), &mib);
    lil_testkit::files::write_file(&dir.path().join("sub").join("small.txt"), b"x");
    let mut probe = lil_core::telemetry::folder_size_probe(dir.path().to_path_buf());
    let deadline = std::time::Instant::now() + Duration::from_secs(30);
    let sizes = loop {
        let sizes = probe();
        if sizes.workspace_mib.is_some() {
            break sizes;
        }
        assert!(
            std::time::Instant::now() < deadline,
            "the walk never finished"
        );
        std::thread::sleep(Duration::from_millis(10));
    };
    assert_eq!((sizes.workspace_mib, sizes.models_mib), (Some(3), None));

    let rig = Rig::new(&script(vec![gpu(1, 1)], vec![sys(0)]));
    let calls = Arc::new(AtomicU64::new(0));
    let counted = calls.clone();
    rig.telemetry.set_sizes_probe(Box::new(move || {
        match counted.fetch_add(1, Ordering::SeqCst) {
            0 | 1 => Sizes::default(),
            _ => Sizes {
                workspace_mib: Some(7),
                models_mib: None,
            },
        }
    }));
    let snap = rig.run(10).await;
    assert_eq!(
        calls.load(Ordering::SeqCst),
        3,
        "asked until it answered, then left alone"
    );
    assert_eq!(snap.sizes.workspace_mib, Some(7));
}

/// A source that opens again but whose reads keep failing is backed off too, not reopened every
/// second (re-review N1): the same 5 attempts in 61 steps as one that cannot be opened.
#[tokio::test] // spec: CORE-059
async fn a_source_that_opens_but_cannot_be_read_is_backed_off() {
    let lost = json!({"error": "NVML: the driver was unloaded"});
    let rig = Rig::new(&script(
        vec![gpu(100_000, 1000), lost.clone()],
        vec![sys(100)],
    ));
    let attempts = Arc::new(AtomicU64::new(0));
    let counted = attempts.clone();
    rig.telemetry.set_gpu_opener(Box::new(move || {
        counted.fetch_add(1, Ordering::SeqCst);
        FakeHwScript::new(script(vec![lost.clone()], vec![sys(100)]))
            .sources()
            .0
    }));
    rig.run(61).await;
    assert_eq!(attempts.load(Ordering::SeqCst), 5);
}

/// A run that stored sample times far in the future (a wrong clock that was corrected) is not
/// followed: the next run stamps its samples with the clock (re-review N2). A clock only a little
/// behind is still followed (see the test above).
#[tokio::test] // spec: CORE-062
async fn a_forward_clock_jump_does_not_stick_across_restarts() {
    let hw = script(vec![gpu(100_000, 1000)], vec![sys(100)]);
    let first = Rig::new(&hw);
    first.clock.advance(Duration::from_secs(10 * 86_400));
    first.run(1).await;
    let second = Rig::at(
        HwSources::from_fake(FakeHwScript::new(hw).sources()),
        PowerSettings::default(),
        first.db.clone(),
        None,
    );
    let snap = second.run(1).await;
    assert_eq!(
        snap.ts,
        format_ts(T0_MS),
        "the new run is back in real time"
    );
}

// ---------------------------------------------------------------------------------------------
// Plan 4a: job history, energy over a range, GPU users, apps (CORE-161, APP-127, APP-131;
// Appendix G "Estimates").
// ---------------------------------------------------------------------------------------------

/// A `job_stats` row of kind `k.job`.
fn stats(job_id: &str, key: &str, finished_ms: i64, wall_ms: u64) -> JobStatsRow {
    JobStatsRow {
        job_id: job_id.into(),
        kind: "k.job".into(),
        estimate_key: key.into(),
        finished_ms,
        wall_ms,
        gpu_seconds_milli: wall_ms / 2,
        system_mj: wall_ms * 3,
    }
}

/// A version-1 file (no `job_stats`) is migrated forward in place: its samples stay, and the
/// history table is there afterwards (Appendix G, CORE-004).
#[tokio::test] // spec: CORE-004, CORE-161
async fn version_1_migrates_to_2_keeping_rows() {
    let hw = script(vec![gpu(100_000, 1000), gpu(100_000, 3000)], vec![sys(100)]);
    let first = Rig::new(&hw);
    first.run(2).await;
    let energy = first.total("gpu.energy", "1s").await;
    assert_eq!(energy, 2000.0);
    first
        .telemetry
        .shutdown()
        .await
        .expect("telemetry.db closes");
    // What a plan-3 core left: version 1, without the history table (nor version 3's
    // columns and quarter-hour rows).
    {
        let conn = rusqlite::Connection::open(&first.db).unwrap();
        conn.execute_batch(
            "DROP TABLE job_stats; DROP TABLE e15;
             ALTER TABLE s1 DROP COLUMN gpu_mem_dedicated;
             ALTER TABLE s1 DROP COLUMN gpu_mem_shared;
             ALTER TABLE s1 DROP COLUMN gpu_engine_busiest;
             ALTER TABLE proc_s1 DROP COLUMN vram_shared;
             ALTER TABLE job_energy DROP COLUMN shared_idle_mib;
             ALTER TABLE job_energy DROP COLUMN shared_above_idle_max_mib;
             PRAGMA user_version = 1;",
        )
        .unwrap();
    }
    let second = Rig::at(
        HwSources::from_fake(FakeHwScript::new(hw).sources()),
        PowerSettings::default(),
        first.db.clone(),
        None,
    );
    assert_eq!(second.total("gpu.energy", "1s").await, energy, "rows kept");
    let version: i64 = rusqlite::Connection::open(&first.db)
        .unwrap()
        .pragma_query_value(None, "user_version", |r| r.get(0))
        .unwrap();
    assert_eq!(version, 3, "through version 2 to the current one");
    second
        .telemetry
        .put_job_stats(&stats("j_0000000000000001", "k", T0_MS, 1000))
        .await
        .unwrap();
    assert_eq!(
        second
            .telemetry
            .history("k.job", "k", 20)
            .await
            .unwrap()
            .len(),
        1
    );
    let names: Vec<String> = std::fs::read_dir(first.db.parent().unwrap())
        .unwrap()
        .map(|e| e.unwrap().file_name().to_string_lossy().into_owned())
        .collect();
    assert!(
        !names.iter().any(|n| n.contains("damaged")),
        "migrated, not set aside: {names:?}"
    );
}

/// `put_job_stats` and `history` round-trip a row; history is the newest first, by kind and
/// key, at most `newest`; a job's row is written once, and a second write for it changes
/// nothing (plan 4a ruling, 2026-10-24).
#[tokio::test] // spec: CORE-161
async fn job_stats_rows_round_trip() {
    let rig = Rig::new(&script(vec![gpu(1, 1)], vec![sys(0)]));
    let t = rig.telemetry.clone();
    for (id, key, at) in [
        ("j_000000000000000a", "k", T0_MS),
        ("j_000000000000000b", "k", T0_MS + 2000),
        ("j_000000000000000c", "other", T0_MS + 1000),
        ("j_000000000000000d", "k", T0_MS + 1000),
    ] {
        t.put_job_stats(&stats(id, key, at, 4000)).await.unwrap();
    }
    let mut other_kind = stats("j_000000000000000e", "k", T0_MS + 5000, 1);
    other_kind.kind = "other.job".into();
    t.put_job_stats(&other_kind).await.unwrap();

    let history = t.history("k.job", "k", 20).await.unwrap();
    let ids: Vec<&str> = history.iter().map(|r| r.job_id.as_str()).collect();
    assert_eq!(
        ids,
        [
            "j_000000000000000b",
            "j_000000000000000d",
            "j_000000000000000a"
        ],
        "newest first, this kind and key only"
    );
    assert_eq!(
        history[0],
        stats("j_000000000000000b", "k", T0_MS + 2000, 4000)
    );
    assert_eq!(t.history("k.job", "k", 2).await.unwrap().len(), 2);

    let mut again = stats("j_000000000000000a", "k", T0_MS + 9000, 7000);
    again.system_mj = 5;
    t.put_job_stats(&again).await.unwrap();
    let history = t.history("k.job", "k", 20).await.unwrap();
    assert_eq!(history.len(), 3, "not added");
    assert_eq!(
        history[2],
        stats("j_000000000000000a", "k", T0_MS, 4000),
        "not changed"
    );
}

/// `job_stats` keeps the newest 20 rows of each kind and key, the ones the estimator reads,
/// deleting older ones as a row is added; other keys keep theirs (plan 4a ruling, 2026-10-24).
#[tokio::test] // spec: CORE-161
async fn job_stats_keeps_the_newest_20_per_kind_and_key() {
    let rig = Rig::new(&script(vec![gpu(1, 1)], vec![sys(0)]));
    let t = rig.telemetry.clone();
    for i in 1..=25_i64 {
        t.put_job_stats(&stats(&format!("j_{i:016x}"), "k", T0_MS + i * 1000, 1000))
            .await
            .unwrap();
    }
    for i in 1..=3_i64 {
        t.put_job_stats(&stats(&format!("j_{:016x}", 100 + i), "other", T0_MS, 1000))
            .await
            .unwrap();
    }
    let count = |key: &str| -> i64 {
        rusqlite::Connection::open(&rig.db)
            .unwrap()
            .query_row(
                "SELECT COUNT(*) FROM job_stats WHERE estimate_key = ?1",
                [key],
                |r| r.get(0),
            )
            .unwrap()
    };
    assert_eq!((count("k"), count("other")), (20, 3));
    let kept = t.history("k.job", "k", 100).await.unwrap();
    assert_eq!(kept.len(), 20);
    assert_eq!(
        kept[19].job_id,
        format!("j_{:016x}", 6),
        "the newest 20 stay"
    );
}

/// A GPU at 100 W (its counter rising 100 000 mJ a sample) and a CPU package metered at 30 W,
/// for 40 samples.
fn metered() -> Value {
    let readings: Vec<Value> = (1..=40).map(|n| gpu(100_000, n * 100_000)).collect();
    let cpu: Vec<Value> = (0..=40_u64)
        .map(|n| json!({"package_energy_pwh": n * 8_333_333_333_u64, "package_power_mw": 30_000}))
        .collect();
    json!({"gpu": readings, "gpu_mem": [[]], "cpu_energy": cpu, "sys": [sys(100)]})
}

/// `telemetry.energy` over ticked samples: the samples' GPU and CPU energy, and the whole
/// system by `JobEnergy`'s formula, (GPU + CPU + rest × the samples' time) / PSU efficiency;
/// with an electricity rate, its cost (APP-131, CORE-064).
#[tokio::test] // spec: APP-131, CORE-064, CORE-161
async fn energy_over_a_range_matches_the_job_energy_formula() {
    let power = PowerSettings {
        rest_of_system_mw: 45_000,
        electricity: Some((
            lil_schema::Money::parse_decimal("0.30").unwrap(),
            lil_schema::Currency::parse("EUR").unwrap(),
        )),
        ..PowerSettings::default()
    };
    let rig = Rig::with(&metered(), power);
    rig.run(6).await;
    let gpu_mj = rig.total("gpu.energy", "1s").await as u64;
    let cpu_mj = rig.total("cpu.energy", "1s").await as u64;
    assert!(gpu_mj > 0 && cpu_mj > 0, "{gpu_mj} {cpu_mj}");

    // Six samples from T0: the first stands for no time, each later one for a second.
    let totals = rig.telemetry.energy(T0_MS, T0_MS + 5000).await.unwrap();
    let v = serde_json::to_value(&totals).unwrap();
    assert_eq!(v["from"], "2027-01-15T08:00:00.000Z", "{v}");
    assert_eq!(v["to"], "2027-01-15T08:00:05.000Z", "{v}");
    assert_eq!((totals.gpu_mj, totals.cpu_mj), (gpu_mj, cpu_mj), "{v}");
    let whole = gpu_mj + cpu_mj + 45_000 * 5;
    assert_ne!((whole * 1000) % 900, 450, "no tie to round");
    let expected = (whole * 1000 + 450) / 900;
    assert_eq!(totals.system_mj, expected, "{v}");
    assert_eq!(v["measured"], json!({"gpu": true, "cpu": true}), "{v}");
    // 0.30 a kWh; a kWh is 3.6e9 mJ.
    let cost: f64 = v["energy_cost"]["amount"]
        .as_str()
        .unwrap()
        .parse()
        .unwrap();
    assert!((cost - 0.30 * expected as f64 / 3.6e9).abs() < 1e-6, "{v}");
    assert_eq!(v["energy_cost"]["currency"], "EUR", "{v}");

    // Both bounds are included: a range of one instant holds the sample taken then.
    let one = rig
        .telemetry
        .energy(T0_MS + 2000, T0_MS + 2000)
        .await
        .unwrap();
    assert_eq!(one.gpu_mj, 100_000);
    // A range backwards is refused.
    assert_eq!(
        rig.telemetry
            .energy(T0_MS + 1, T0_MS)
            .await
            .unwrap_err()
            .code,
        "params.invalid"
    );
    // Without a rate there is no cost.
    let plain = Rig::new(&metered());
    plain.run(2).await;
    let v =
        serde_json::to_value(plain.telemetry.energy(T0_MS, T0_MS + 1000).await.unwrap()).unwrap();
    assert!(v.get("energy_cost").is_none(), "{v}");
}

/// A range the 1-second samples no longer hold is read from the minute rows, and one the
/// minute rows no longer hold from the hourly rows (CORE-062). Samples in two minutes of one
/// hour tell the tables apart: over the first minute, `m1` gives that minute's energy and
/// `h1` the whole hour's.
#[tokio::test] // spec: APP-131, CORE-062
async fn energy_picks_the_finest_table_that_holds_the_range() {
    let rig = Rig::new(&metered());
    rig.run(3).await;
    // Two more samples a minute later, in the same hour.
    rig.clock.advance(Duration::from_secs(60));
    rig.run(2).await;
    let range = (T0_MS, T0_MS + 2000);
    let fresh = rig.telemetry.energy(range.0, range.1).await.unwrap();
    assert_eq!(fresh.gpu_mj, 200_000);
    assert!(fresh.measured.gpu);

    // Two days later the samples are gone; the minute rows answer.
    rig.clock.advance(Duration::from_secs(2 * 86_400));
    rig.run(1).await;
    assert!(
        rig.series("gpu.energy", "1s")
            .await
            .iter()
            .all(|p| p.0 > range.1),
        "the old samples were pruned"
    );
    let minutes = rig.telemetry.energy(range.0, range.1).await.unwrap();
    assert_eq!(minutes.gpu_mj, 200_000, "from m1");
    assert_eq!(minutes.cpu_mj, fresh.cpu_mj);
    assert!(minutes.measured.gpu);

    // Past 30 days only the quarter-hour rows hold it: their bucket is the quarter hour,
    // both minutes.
    rig.clock.advance(Duration::from_secs(31 * 86_400));
    rig.run(1).await;
    let hours = rig.telemetry.energy(range.0, range.1).await.unwrap();
    assert_eq!(hours.gpu_mj, 400_000, "from e15");
}

/// An estimate stays an estimate when its samples are gone: without the Energy Meter the CPU's
/// energy comes from `cpu_tdp_w`, and the minute and the hourly rows say so as the samples did,
/// while the GPU's counter stays measured (APP-131).
#[tokio::test] // spec: APP-131, CORE-062
async fn energy_keeps_an_estimate_marked_in_the_minute_and_hourly_rows() {
    let hw = script(vec![gpu(100_000, 1000)], vec![sys(500)]);
    let tdp = PowerSettings {
        cpu_tdp_mw: Some(65_000),
        ..PowerSettings::default()
    };
    let rig = Rig::with(&hw, tdp);
    rig.run(3).await;
    let range = (T0_MS, T0_MS + 2000);
    let fresh = rig.telemetry.energy(range.0, range.1).await.unwrap();
    assert!(fresh.cpu_mj > 0);
    assert!(fresh.measured.gpu && !fresh.measured.cpu, "from s1");

    rig.clock.advance(Duration::from_secs(2 * 86_400));
    rig.run(1).await;
    let minutes = rig.telemetry.energy(range.0, range.1).await.unwrap();
    assert_eq!(minutes.cpu_mj, fresh.cpu_mj);
    assert!(minutes.measured.gpu && !minutes.measured.cpu, "from m1");

    rig.clock.advance(Duration::from_secs(31 * 86_400));
    rig.run(1).await;
    let hours = rig.telemetry.energy(range.0, range.1).await.unwrap();
    assert_eq!(hours.cpu_mj, fresh.cpu_mj);
    assert!(hours.measured.gpu && !hours.measured.cpu, "from h1");
}

/// An app's close untracks its pid only while the pid is still tracked as the app: an engine
/// process that took the pid over stays tracked (M6).
#[tokio::test] // spec: APP-127
async fn untracking_an_app_never_untracks_an_engine() {
    let rig = Rig::new(&script(vec![gpu(1, 1)], vec![sys(0)]));
    rig.telemetry.track(7, "comfyui");
    rig.telemetry.untrack_if(7, "app");
    assert_eq!(rig.telemetry.tracked(), [(7, "comfyui")]);
    rig.telemetry.track(8, "app");
    rig.telemetry.untrack_if(8, "app");
    assert_eq!(rig.telemetry.tracked(), [(7, "comfyui")]);
}

/// `gpu_users` lists the 8 processes with the most dedicated GPU memory, tracked or not, the
/// most first, with their role and SM share when known (Appendix G, APP-127).
#[tokio::test] // spec: APP-127
async fn gpu_users_lists_the_top_8_by_vram_tracked_or_not() {
    let mem: Vec<Value> = (1..=10_u64)
        .map(|pid| json!({"pid": pid, "local_mib": pid * 100, "committed_mib": 0}))
        .collect();
    let mut reading = gpu(100_000, 1000);
    reading["sm_by_pid"] = json!([[10, 500]]);
    let rig = Rig::new(&json!({
        "gpu": [reading], "gpu_mem": [mem], "cpu_energy": null, "sys": [sys(100)],
    }));
    rig.telemetry.track(3, "comfyui");
    let snap = rig.run(1).await;
    let pids: Vec<u32> = snap.gpu_users.iter().map(|u| u.pid).collect();
    assert_eq!(pids, [10, 9, 8, 7, 6, 5, 4, 3]);
    let v = serde_json::to_value(&snap).unwrap();
    assert_eq!(
        v["gpu_users"][0],
        json!({"pid": 10, "name": "pid 10", "vram_local_mib": 1000, "sm_permille": 500})
    );
    assert_eq!(
        v["gpu_users"][7],
        json!({"pid": 3, "name": "comfyui", "vram_local_mib": 300, "role": "comfyui"})
    );
    // Before any sample, and without per-process GPU memory, the list is empty.
    let empty = Rig::new(&script(vec![gpu(1, 1)], vec![sys(0)]));
    assert!(empty.telemetry.snapshot().gpu_users.is_empty());
    assert!(empty.run(1).await.gpu_users.is_empty());
}

/// A verified `ui:*` connection's process is tracked with role `app` while it is connected,
/// and listed in the snapshot; no longer once it closed (P4a-R27). A `cli` connection is not.
#[test] // spec: APP-127
fn a_ui_connection_is_tracked_as_app_until_it_closes() {
    // The core runs on its own runtime; this one only takes the manual samples.
    let rt = tokio::runtime::Runtime::new().unwrap();
    let env = TestEnv::new();
    let base = lil_core::CoreConfig::for_env(env.env.clone()).unwrap();
    let core = lil_core::start_in_thread(lil_core::CoreConfig {
        clock: FakeClock::new(),
        ids: Arc::new(SeqIds::new()),
        test_parent_pid: None,
        trusted: lil_core::identity::TrustedDirs {
            app_dirs: vec![lil_testkit::ensure_built().dir.clone()],
            test_app: true,
            ..base.trusted.clone()
        },
        ..base
    });
    let telemetry = core.core().telemetry().clone();
    let mut pipe = lil_testkit::RawPipe::connect(&env);
    assert_eq!(pipe.hello(json!({}))["result"]["status"], "ok");
    assert!(telemetry.tracked().is_empty(), "{:?}", telemetry.tracked());

    let app = lil_testkit::TestApp::start(&env, None, &[]);
    assert_eq!(app.hello()["caller_kind"], "ui:test");
    let pid = app.pid();
    assert_eq!(telemetry.tracked(), [(pid, "app")]);
    let snap = rt.block_on(telemetry.tick(1));
    assert!(
        snap.processes
            .iter()
            .any(|p| p.pid == pid && p.role.as_deref() == Some("app")),
        "{:?}",
        snap.processes
    );

    drop(app);
    let deadline = std::time::Instant::now() + Duration::from_secs(30);
    while !telemetry.tracked().is_empty() {
        assert!(
            std::time::Instant::now() < deadline,
            "still tracked after the app closed"
        );
        std::thread::sleep(Duration::from_millis(20));
    }
    let snap = rt.block_on(telemetry.tick(1));
    assert!(
        !snap.processes.iter().any(|p| p.pid == pid),
        "{:?}",
        snap.processes
    );
}

// ---------------------------------------------------------------------------------------------
// Plan 4b: the adapter counters, the fit signal, the spill alert, LT-04 (CORE-059, ARCH-071,
// APP-127, APP-131, APP-132; P4b-R19, P4b-R20, P4b-R37 as Appendix H states it).
// ---------------------------------------------------------------------------------------------

/// The engine's process in the fit tests (another program is pid 99).
const ENGINE_PID: u32 = 4242;

/// A per-process GPU memory reading: the engine at `engine_shared` MiB of `Shared Usage`,
/// another program at 50.
fn engine_mem(engine_shared: u64) -> Value {
    json!([{"pid": ENGINE_PID, "local_mib": 4000, "committed_mib": 4100,
            "shared_mib": engine_shared},
           {"pid": 99, "local_mib": 100, "committed_mib": 100, "shared_mib": 50}])
}

/// A GPU whose engine's `Shared Usage` follows `shared` (the last value repeated), with the
/// adapter counters readable.
fn spill_script(shared: &[u64]) -> Value {
    json!({"gpu": [gpu(100_000, 1000)],
           "gpu_mem": shared.iter().map(|s| engine_mem(*s)).collect::<Vec<_>>(),
           "cpu_energy": null,
           "gpu_adapter": [{"dedicated_mib": 4500, "shared_mib": 300}],
           "gpu_engines": [[{"engtype": "3D", "util_permille": 900}]],
           "sys": [sys(100)]})
}

/// A rig whose per-process memory is read every second (a job runs), with the engine ready.
fn engine_rig(script: &Value) -> Rig {
    let rig = Rig::new(script);
    rig.telemetry.set_busy(true);
    ready(&rig);
    rig
}

/// The engine becomes ready now (a start or a restart).
fn ready(rig: &Rig) {
    let now = rig
        .clock
        .utc_now()
        .duration_since(std::time::UNIX_EPOCH)
        .unwrap()
        .as_millis();
    rig.telemetry.set_engine_state(EngineState {
        engine: "comfyui".into(),
        pids: vec![ENGINE_PID],
        ready_at_ms: Some(i64::try_from(now).unwrap()),
        outside_busy: false,
    });
}

fn spill_alert(snap: &Snapshot) -> Option<&lil_core::telemetry::AlertView> {
    snap.alerts.iter().find(|a| a.id == "gpu_spill")
}

/// The `alert` and `alert_cleared` events of `id`, in order.
fn alert_events(events: &[Value], id: &str) -> Vec<Value> {
    events
        .iter()
        .filter(|e| e["kind"] != "sample")
        .filter(|e| e["alert"]["id"] == id || e["id"] == id)
        .cloned()
        .collect()
}

/// `Snapshot.gpu` carries the adapter's dedicated and shared memory and each engine type's
/// busiest engine, and the new series store them (CORE-059, APP-127, Appendix H).
#[tokio::test] // spec: CORE-059, APP-127
async fn snapshot_carries_adapter_memory_and_engines() {
    let rig = Rig::new(&json!({
        "gpu": [gpu(100_000, 1000)], "gpu_mem": [[]], "cpu_energy": null,
        "gpu_adapter": [{"dedicated_mib": 3000, "shared_mib": 200},
                        {"dedicated_mib": 3100, "shared_mib": 260}],
        "gpu_engines": [[{"engtype": "3D", "util_permille": 655},
                         {"engtype": "Copy", "util_permille": 20}],
                        [{"engtype": "3D", "util_permille": 400},
                         {"engtype": "Compute 0", "util_permille": 710}]],
        "sys": [sys(100)]}));
    let one = rig.run(1).await;
    let shown = serde_json::to_value(one.gpu.as_ref().unwrap()).unwrap();
    assert_eq!(
        shown["memory"],
        json!({"dedicated_used_mib": 3000, "shared_used_mib": 200})
    );
    assert_eq!(
        shown["engines"],
        json!([{"engtype": "3D", "util_permille": 655},
               {"engtype": "Copy", "util_permille": 20}])
    );
    assert_eq!(
        shown["headline_util"],
        json!({"permille": 655, "source": "engines"})
    );
    rig.run(1).await;
    let points = |series: Vec<(i64, f64, f64, f64)>| series.iter().map(|p| p.2).collect::<Vec<_>>();
    assert_eq!(
        points(rig.series("gpu.mem.dedicated_mib", "1s").await),
        [3000.0, 3100.0]
    );
    assert_eq!(
        points(rig.series("gpu.mem.shared_mib", "1s").await),
        [200.0, 260.0]
    );
    assert_eq!(
        points(rig.series("gpu.engine.busiest_permille", "1s").await),
        [655.0, 710.0]
    );
    // Rolled up like every other series.
    let minute = rig.series("gpu.engine.busiest_permille", "1m").await;
    assert_eq!((minute[0].1, minute[0].3), (655.0, 710.0));
}

/// The headline load is the busiest engine type's; when the engine counters can't be read it
/// is NVML's utilisation, labelled so (APP-127).
#[tokio::test] // spec: APP-127, CORE-059
async fn headline_is_the_busiest_engine_else_nvml() {
    let rig = Rig::new(&json!({
        "gpu": [gpu(100_000, 1000)], "gpu_mem": [[]], "cpu_energy": null,
        "gpu_adapter": [{"dedicated_mib": 3000, "shared_mib": 200}],
        "gpu_engines": [[{"engtype": "3D", "util_permille": 300},
                         {"engtype": "Compute 0", "util_permille": 700}],
                        null, []],
        "sys": [sys(100)]}));
    let headline =
        |snap: &Snapshot| serde_json::to_value(snap.gpu.as_ref().unwrap().headline_util).unwrap();
    let one = rig.run(1).await;
    assert_eq!(
        headline(&one),
        json!({"permille": 700, "source": "engines"})
    );
    // Unreadable: NVML's 50 %.
    let two = rig.run(1).await;
    assert_eq!(headline(&two), json!({"permille": 500, "source": "nvml"}));
    assert_eq!(two.gpu.as_ref().unwrap().engines, None);
    // Readable, but no engine: NVML's too.
    let three = rig.run(1).await;
    assert_eq!(headline(&three), json!({"permille": 500, "source": "nvml"}));
    // No adapter counters at all (no source): NVML's.
    let plain = Rig::new(&script(vec![gpu(100_000, 1000)], vec![sys(100)]));
    let snap = plain.run(1).await;
    assert_eq!(headline(&snap), json!({"permille": 500, "source": "nvml"}));
}

/// Counters that can't be read are `null` in the snapshot, store no series point, and keep the
/// spill alert off however far the engine rises (CORE-059's "not shown" path).
#[tokio::test] // spec: CORE-059, APP-132
async fn unreadable_counters_send_null_and_no_spill_alert() {
    let mut hw = spill_script(&[200, 5000]);
    hw["gpu_adapter"] = Value::Null;
    hw["gpu_engines"] = Value::Null;
    let rig = engine_rig(&hw);
    rig.run(1).await;
    rig.telemetry.job_started("j_unreadable", "comfyui");
    let snap = rig.run(30).await;
    let shown = serde_json::to_value(snap.gpu.as_ref().unwrap()).unwrap();
    assert_eq!(shown["memory"], Value::Null, "present and null: {shown}");
    assert_eq!(shown["engines"], Value::Null, "present and null: {shown}");
    assert_eq!(shown["headline_util"]["source"], "nvml");
    assert!(spill_alert(&snap).is_none(), "{:?}", snap.alerts);
    assert!(alert_events(&rig.events().await, "gpu_spill").is_empty());
    assert!(rig.series("gpu.mem.shared_mib", "1s").await.is_empty());
    assert!(
        rig.series("gpu.engine.busiest_permille", "1s")
            .await
            .is_empty()
    );

    // A raised alert is held while the counters can't be read, and clears after 30 s of it
    // (audit L1; the per-process path is review N1's).
    let mut hw = spill_script(&[200, 5000]);
    let mut adapter = vec![json!({"dedicated_mib": 1, "shared_mib": 1}); 12];
    adapter.push(Value::Null);
    hw["gpu_adapter"] = json!(adapter);
    let rig = engine_rig(&hw);
    rig.run(1).await;
    rig.telemetry.job_started("j_lost", "comfyui");
    let raised = rig.run(11).await;
    assert!(spill_alert(&raised).is_some(), "{:?}", raised.alerts);
    let lost = rig.run(30).await;
    assert!(spill_alert(&lost).is_some(), "{:?}", lost.alerts);
    let cleared = rig.run(1).await;
    assert!(spill_alert(&cleared).is_none(), "{:?}", cleared.alerts);
}

/// An engine started for the job has a single reading before the job starts: that first
/// reading after it became ready is the idle level (P4b-R37 as Appendix H states it).
#[tokio::test] // spec: ARCH-071, APP-132
async fn idle_falls_back_to_the_first_ready_sample() {
    let rig = engine_rig(&spill_script(&[300, 450, 800, 600]));
    rig.run(1).await;
    rig.telemetry.job_started("j_fresh", "comfyui");
    rig.run(3).await;
    rig.telemetry.job_ended("j_fresh");
    assert_eq!(
        rig.telemetry.job_fit("j_fresh"),
        Some(Fit {
            shared_idle_mib: 300,
            shared_above_idle_max_mib: 500
        })
    );
    assert_eq!(rig.telemetry.job_fit("j_fresh"), None, "taken once");
}

/// A job that starts before any reading since the engine became ready (or on an engine that
/// isn't ready) has no idle level: no fit and no spill alert, however high it goes.
#[tokio::test] // spec: ARCH-071, APP-132
async fn no_idle_level_means_no_fit_and_no_alert() {
    let rig = engine_rig(&spill_script(&[5000]));
    // Ready, but no reading kept yet.
    rig.telemetry.job_started("j_early", "comfyui");
    let snap = rig.run(20).await;
    assert!(spill_alert(&snap).is_none(), "{:?}", snap.alerts);
    rig.telemetry.job_ended("j_early");
    assert_eq!(rig.telemetry.job_fit("j_early"), None);

    // An engine that isn't ready keeps no reading.
    rig.telemetry.set_engine_state(EngineState {
        engine: "comfyui".into(),
        pids: vec![ENGINE_PID],
        ready_at_ms: None,
        outside_busy: false,
    });
    rig.run(2).await;
    rig.telemetry.job_started("j_stopped", "comfyui");
    let snap = rig.run(15).await;
    assert!(spill_alert(&snap).is_none(), "{:?}", snap.alerts);
    rig.telemetry.job_ended("j_stopped");
    assert_eq!(rig.telemetry.job_fit("j_stopped"), None);
    assert!(alert_events(&rig.events().await, "gpu_spill").is_empty());
}

/// The adapter's shared total and other programs' shared memory may rise by gigabytes: only the
/// engine's own processes count, so the job fits and nothing is raised (P4b-R37).
#[tokio::test] // spec: ARCH-071, APP-132
async fn the_adapter_total_never_feeds_the_fit_signal() {
    let other = |other_shared: u64| {
        json!([{"pid": ENGINE_PID, "local_mib": 4000, "shared_mib": 300},
               {"pid": 99, "local_mib": 100, "shared_mib": other_shared}])
    };
    let rig = engine_rig(&json!({
        "gpu": [gpu(100_000, 1000)], "gpu_mem": [other(50), other(6000)],
        "cpu_energy": null,
        "gpu_adapter": [{"dedicated_mib": 4500, "shared_mib": 300},
                        {"dedicated_mib": 4500, "shared_mib": 9000}],
        "gpu_engines": [[{"engtype": "3D", "util_permille": 900}]],
        "sys": [sys(100)]}));
    rig.run(1).await;
    rig.telemetry.job_started("j_fits", "comfyui");
    let snap = rig.run(20).await;
    assert_eq!(
        snap.gpu.as_ref().unwrap().memory.unwrap().shared_used_mib,
        9000,
        "the adapter's total is shown"
    );
    assert!(spill_alert(&snap).is_none(), "{:?}", snap.alerts);
    rig.telemetry.job_ended("j_fits");
    assert_eq!(
        rig.telemetry.job_fit("j_fits"),
        Some(Fit {
            shared_idle_mib: 300,
            shared_above_idle_max_mib: 0
        })
    );
}

/// `gpu_spill` raises once the job's engine has been above its idle level by more than the
/// margin for 10 s in a row, follows the figure, and clears after 30 s at or below half the
/// margin; between the two thresholds it stays (APP-132, P4b-R19).
#[tokio::test] // spec: APP-132
async fn spill_alert_raises_after_10_s_above_the_margin_and_clears_after_30_s_at_half() {
    assert_eq!(SPILL_MARGIN_MIB, 512);
    // Second 0: idle 200. Seconds 1-11: 800 (600 above). Seconds 12-16: 600 (400 above).
    // From second 17: 450 (250 above, under half the margin).
    let mut shared = vec![200];
    shared.extend([800; 11]);
    shared.extend([600; 5]);
    shared.push(450);
    let rig = engine_rig(&spill_script(&shared));
    rig.run(1).await;
    rig.telemetry.job_started("j_spill", "comfyui");
    let before = rig.run(10).await;
    assert!(
        spill_alert(&before).is_none(),
        "not yet 10 s: {:?}",
        before.alerts
    );
    let raised = rig.run(1).await;
    let alert = spill_alert(&raised).expect("raised after 10 s above the margin");
    assert_eq!(
        (
            alert.kind.as_str(),
            alert.job_id.as_deref(),
            alert.pid,
            alert.above_idle_mib,
            alert.margin_mib
        ),
        (
            "spill",
            Some("j_spill"),
            Some(ENGINE_PID),
            Some(600),
            Some(512)
        )
    );
    let between = rig.run(5).await;
    assert_eq!(spill_alert(&between).unwrap().above_idle_mib, Some(400));
    let calm = rig.run(30).await;
    assert_eq!(
        spill_alert(&calm).map(|a| a.above_idle_mib),
        Some(Some(250)),
        "not yet 30 s at half the margin"
    );
    let cleared = rig.run(1).await;
    assert!(spill_alert(&cleared).is_none(), "{:?}", cleared.alerts);

    let events = alert_events(&rig.events().await, "gpu_spill");
    assert_eq!(events.len(), 2, "{events:?}");
    assert_eq!(events[0]["kind"], "alert");
    assert_eq!(
        (
            &events[0]["alert"]["job_id"],
            &events[0]["alert"]["pid"],
            &events[0]["alert"]["above_idle_mib"],
            &events[0]["alert"]["margin_mib"]
        ),
        (
            &json!("j_spill"),
            &json!(ENGINE_PID),
            &json!(600),
            &json!(512)
        )
    );
    assert_eq!(
        events[1],
        json!({"kind": "alert_cleared", "id": "gpu_spill"})
    );
    rig.telemetry.job_ended("j_spill");
    assert_eq!(
        rig.telemetry.job_fit("j_spill"),
        Some(Fit {
            shared_idle_mib: 200,
            shared_above_idle_max_mib: 600
        })
    );
}

/// A raised spill alert clears at the first sample after its job ends, the figure unchanged.
#[tokio::test] // spec: APP-132
async fn spill_alert_clears_when_the_job_ends() {
    let rig = engine_rig(&spill_script(&[200, 1000]));
    rig.run(1).await;
    rig.telemetry.job_started("j_end", "comfyui");
    let raised = rig.run(11).await;
    assert!(spill_alert(&raised).is_some(), "{:?}", raised.alerts);
    rig.telemetry.job_ended("j_end");
    let after = rig.run(1).await;
    assert!(spill_alert(&after).is_none(), "{:?}", after.alerts);
    let events = alert_events(&rig.events().await, "gpu_spill");
    assert_eq!(
        events.iter().map(|e| e["kind"].clone()).collect::<Vec<_>>(),
        [json!("alert"), json!("alert_cleared")]
    );
}

/// ComfyUI keeps a spill's shared memory after the job (S0.4): the idle level is the lowest
/// since the engine became ready, so a second job in that engine session still raises
/// `gpu_spill` (Appendix H's known limit); a restart resets the level (P4b-R37 as Appendix H
/// states it).
#[tokio::test] // spec: APP-132, ARCH-071
async fn a_second_spill_in_one_engine_session_is_still_seen() {
    let rig = engine_rig(&spill_script(&[200, 5000]));
    rig.run(1).await;
    rig.telemetry.job_started("j_first", "comfyui");
    let first = rig.run(11).await;
    assert_eq!(
        spill_alert(&first)
            .and_then(|a| a.job_id.clone())
            .as_deref(),
        Some("j_first")
    );
    rig.telemetry.job_ended("j_first");
    // The shared memory stays at 5000 MiB between the jobs.
    let gap = rig.run(5).await;
    assert!(spill_alert(&gap).is_none(), "cleared with its job");

    rig.telemetry.job_started("j_second", "comfyui");
    let second = rig.run(11).await;
    let alert = spill_alert(&second).expect("the second job's spill is seen");
    assert_eq!(
        (alert.job_id.as_deref(), alert.above_idle_mib),
        (Some("j_second"), Some(4800))
    );
    rig.telemetry.job_ended("j_second");
    assert_eq!(
        rig.telemetry.job_fit("j_second"),
        Some(Fit {
            shared_idle_mib: 200,
            shared_above_idle_max_mib: 4800
        })
    );

    // The engine restarts: its level starts again from its first reading.
    rig.run(1).await;
    rig.clock.advance(Duration::from_secs(1));
    ready(&rig);
    rig.run(1).await;
    rig.telemetry.job_started("j_third", "comfyui");
    let third = rig.run(15).await;
    assert!(spill_alert(&third).is_none(), "{:?}", third.alerts);
    rig.telemetry.job_ended("j_third");
    assert_eq!(
        rig.telemetry.job_fit("j_third"),
        Some(Fit {
            shared_idle_mib: 5000,
            shared_above_idle_max_mib: 0
        })
    );
}

/// LT-04: the temperature alert raises at 85 °C, stays through 84 °C, clears only after 30 s at
/// or below 82 °C, and doesn't raise again within 60 s of clearing.
#[tokio::test] // spec: APP-132, CORE-066
async fn temperature_alert_has_hysteresis() {
    let at = |temp: u64| {
        let mut g = gpu(100_000, 1000);
        g["temp_c"] = json!(temp);
        g
    };
    // Second 0: 85. Seconds 1-60: 84. Seconds 61-91: 82. From second 92: 90.
    let mut temps = vec![85];
    temps.extend([84; 60]);
    temps.extend([82; 31]);
    temps.push(90);
    let rig = Rig::new(&script(temps.into_iter().map(at).collect(), vec![sys(100)]));
    let temperature = |snap: &Snapshot| {
        snap.alerts
            .iter()
            .find(|a| a.id == "gpu_temperature")
            .map(|a| a.value)
    };
    assert_eq!(temperature(&rig.run(1).await), Some(85), "raised at 85");
    assert_eq!(
        temperature(&rig.run(60).await),
        Some(84),
        "84 for 60 s keeps it"
    );
    assert_eq!(
        temperature(&rig.run(30).await),
        Some(82),
        "not yet 30 s at 82"
    );
    assert_eq!(temperature(&rig.run(1).await), None, "30 s at 82 clears it");
    assert_eq!(
        temperature(&rig.run(59).await),
        None,
        "90 within 60 s of clearing doesn't raise it"
    );
    assert_eq!(
        temperature(&rig.run(1).await),
        Some(90),
        "60 s later it does"
    );
    let kinds: Vec<Value> = alert_events(&rig.events().await, "gpu_temperature")
        .iter()
        .map(|e| e["kind"].clone())
        .collect();
    assert_eq!(
        kinds,
        [json!("alert"), json!("alert_cleared"), json!("alert")]
    );
}

/// A throttle alert clears after 30 s without its bit (LT-04).
#[tokio::test] // spec: APP-132, CORE-066
async fn throttle_alert_clears_after_30_s() {
    let with = |bits: u64| {
        let mut g = gpu(100_000, 1000);
        g["throttle"] = json!(bits);
        g
    };
    // Second 0: thermal slowdown; then no bit; at second 20, the bit for one sample.
    let mut bits = vec![0x40];
    bits.extend([0; 19]);
    bits.push(0x40);
    bits.push(0);
    let rig = Rig::new(&script(
        bits.into_iter().map(with).collect(),
        vec![sys(100)],
    ));
    let thermal = |snap: &Snapshot| snap.alerts.iter().any(|a| a.id == "gpu_throttle_thermal");
    assert!(thermal(&rig.run(1).await), "raised");
    assert!(thermal(&rig.run(19).await), "19 s without the bit");
    // The bit again: the 30 s start over from the next sample without it.
    assert!(thermal(&rig.run(1).await));
    assert!(thermal(&rig.run(30).await), "not yet 30 s since the bit");
    assert!(
        !thermal(&rig.run(1).await),
        "30 s without the bit clears it"
    );
}

/// `telemetry.energy` says how many 1-second samples the range held (`null` from a roll-up) and
/// whether a part was measured for some samples but not all (APP-131, Appendix H).
#[tokio::test] // spec: APP-131
async fn energy_reports_samples_and_partly_measured() {
    let lost = json!({"error": "NVML: the driver was unloaded"});
    // Seconds 0-1 measured; 2 lost (estimated from the last power); 3 a new baseline after
    // the gap (estimated); 4-5 measured.
    let rig = Rig::new(&json!({
        "gpu": [gpu(100_000, 1000), gpu(100_000, 1100), lost, gpu(100_000, 5000),
                gpu(100_000, 5100), gpu(100_000, 5200)],
        "gpu_mem": [[]],
        "cpu_energy": [{"package_energy_pwh": 0, "package_power_mw": 30_000}],
        "sys": [sys(100)]}));
    rig.run(6).await;
    let whole = rig.telemetry.energy(T0_MS, T0_MS + 5000).await.unwrap();
    let v = serde_json::to_value(&whole).unwrap();
    assert_eq!(v["samples"], 6, "{v}");
    assert_eq!(v["partly_measured"], true, "{v}");
    assert_eq!(v["measured"], json!({"gpu": false, "cpu": true}), "{v}");
    let measured = rig.telemetry.energy(T0_MS, T0_MS + 1000).await.unwrap();
    assert_eq!(
        (measured.samples, measured.partly_measured),
        (Some(2), false)
    );
    assert!(measured.measured.gpu);

    // Two days on, the range comes from the minute rows: no sample count, the mix kept.
    rig.clock.advance(Duration::from_secs(2 * 86_400));
    rig.run(1).await;
    let rolled = rig.telemetry.energy(T0_MS, T0_MS + 5000).await.unwrap();
    let v = serde_json::to_value(&rolled).unwrap();
    assert_eq!(v["samples"], Value::Null, "present and null: {v}");
    assert_eq!(v["partly_measured"], true, "{v}");
    assert_eq!(rolled.gpu_mj, whole.gpu_mj);
}

// ---------------------------------------------------------------------------------------------
// Task 19 fix round 1 (review M1, M2, M3, M5).
// ---------------------------------------------------------------------------------------------

/// Per-process memory that stops reading leaves the engine's figure unknown: a single high
/// reading never becomes a spill alert (review M1).
#[tokio::test] // spec: APP-132, CORE-059
async fn a_lost_process_reading_leaves_the_spill_figure_unknown() {
    let lost = json!({"error": "PDH: the counter set went away"});
    let mut hw = spill_script(&[200, 900]);
    hw["gpu_mem"] = json!([engine_mem(200), engine_mem(900), lost.clone()]);
    let rig = engine_rig(&hw);
    rig.run(1).await;
    rig.telemetry.job_started("j_stale", "comfyui");
    let snap = rig.run(40).await;
    assert!(spill_alert(&snap).is_none(), "{:?}", snap.alerts);
    rig.telemetry.job_ended("j_stale");
    // A raised alert across a lost reading is held: see
    // `a_raised_spill_survives_one_unknown_reading_and_clears_after_30_s` (review N1).
}

/// A retry after the engine restarted takes the new session's idle level, not its first
/// attempt's (review M2); a retry in the same session keeps the first attempt's.
#[tokio::test] // spec: ARCH-071, APP-132
async fn a_retry_after_an_engine_restart_takes_the_new_sessions_level() {
    // Session 1 at 1000 MiB; after the restart 100 MiB, then the retry rises to 1000.
    let rig = engine_rig(&spill_script(&[1000, 1000, 100, 1000]));
    rig.run(1).await;
    rig.telemetry.job_started("j_retry", "comfyui");
    rig.run(1).await;
    rig.telemetry.job_ended("j_retry");
    ready(&rig);
    rig.run(1).await;
    rig.telemetry.job_started("j_retry", "comfyui");
    let snap = rig.run(11).await;
    assert_eq!(
        spill_alert(&snap).and_then(|a| a.above_idle_mib),
        Some(900),
        "{:?}",
        snap.alerts
    );
    rig.telemetry.job_ended("j_retry");
    assert_eq!(
        rig.telemetry.job_fit("j_retry"),
        Some(Fit {
            shared_idle_mib: 100,
            shared_above_idle_max_mib: 900
        })
    );

    // In one session a retry keeps the level its first attempt fixed.
    let rig = engine_rig(&spill_script(&[300, 800, 200, 900]));
    rig.run(1).await;
    rig.telemetry.job_started("j_same", "comfyui");
    rig.run(1).await;
    rig.telemetry.job_ended("j_same");
    rig.run(1).await;
    rig.telemetry.job_started("j_same", "comfyui");
    rig.run(1).await;
    rig.telemetry.job_ended("j_same");
    assert_eq!(
        rig.telemetry.job_fit("j_same"),
        Some(Fit {
            shared_idle_mib: 300,
            shared_above_idle_max_mib: 600
        })
    );
}

/// The spill alert's 10 s belong to one job: job B, started right after job A was 8 s above
/// the margin, raises only after its own 10 s (review M3).
#[tokio::test] // spec: APP-132
async fn the_spill_timers_start_again_for_each_job() {
    let rig = engine_rig(&spill_script(&[200, 800]));
    rig.run(1).await;
    rig.telemetry.job_started("j_a", "comfyui");
    let a = rig.run(8).await;
    assert!(spill_alert(&a).is_none());
    rig.telemetry.job_ended("j_a");
    rig.telemetry.job_started("j_b", "comfyui");
    let b = rig.run(10).await;
    assert!(
        spill_alert(&b).is_none(),
        "not 10 s of j_b yet: {:?}",
        b.alerts
    );
    let raised = rig.run(1).await;
    assert_eq!(
        spill_alert(&raised)
            .and_then(|a| a.job_id.clone())
            .as_deref(),
        Some("j_b")
    );
}

/// A range old enough to come from the quarter-hour rows gives the whole system's energy those
/// rows stored, as it was measured with that day's `[power]` settings, not recomputed with
/// today's (Appendix H; review M5).
#[tokio::test] // spec: APP-131, CORE-062, CORE-064
async fn energy_reads_the_stored_system_energy_of_old_ranges() {
    let then = PowerSettings {
        psu_efficiency_permille: 500,
        ..PowerSettings::default()
    };
    let first = Rig::with(&metered(), then);
    first.run(6).await;
    let measured = first.telemetry.energy(T0_MS, T0_MS + 5000).await.unwrap();
    assert_eq!(
        measured.system_mj,
        (measured.gpu_mj + measured.cpu_mj) * 2,
        "at 500 permille"
    );
    first
        .telemetry
        .shutdown()
        .await
        .expect("telemetry.db closes");

    // Today's settings differ; 40 days on, the range comes from e15.
    let later = Rig::at(
        HwSources::none(),
        PowerSettings::default(),
        first.db.clone(),
        None,
    );
    later.clock.advance(Duration::from_secs(40 * 86_400));
    let old = later.telemetry.energy(T0_MS, T0_MS + 5000).await.unwrap();
    assert_eq!(old.samples, None, "from a roll-up");
    assert_eq!(
        (old.gpu_mj, old.cpu_mj, old.system_mj),
        (measured.gpu_mj, measured.cpu_mj, measured.system_mj)
    );
}

/// A raised `gpu_spill` is held while one per-process reading fails, so a spill that never
/// stopped doesn't flap; it clears only after 30 s with the figure unknown, as when the
/// counters can't be read (Appendix H; review N1).
#[tokio::test] // spec: APP-132
async fn a_raised_spill_survives_one_unknown_reading_and_clears_after_30_s() {
    let lost = json!({"error": "PDH: the counter set went away"});
    // Second 0: idle 200. Seconds 1-11: 900, raised at 11. Second 12: unknown. Seconds 13-17:
    // 900 again. From second 18: unknown for good.
    let mut readings = vec![engine_mem(200)];
    readings.extend(std::iter::repeat_n(engine_mem(900), 11));
    readings.push(lost.clone());
    readings.extend(std::iter::repeat_n(engine_mem(900), 5));
    readings.push(lost);
    let mut hw = spill_script(&[200]);
    hw["gpu_mem"] = json!(readings);
    let rig = engine_rig(&hw);
    rig.run(1).await;
    rig.telemetry.job_started("j_held", "comfyui");
    let raised = rig.run(11).await;
    assert!(spill_alert(&raised).is_some(), "{:?}", raised.alerts);
    let gap = rig.run(1).await;
    assert!(
        spill_alert(&gap).is_some(),
        "one unknown reading holds it: {:?}",
        gap.alerts
    );
    let back = rig.run(5).await;
    assert_eq!(spill_alert(&back).and_then(|a| a.above_idle_mib), Some(700));
    let unknown = rig.run(30).await;
    assert!(
        spill_alert(&unknown).is_some(),
        "not yet 30 s unknown: {:?}",
        unknown.alerts
    );
    let cleared = rig.run(1).await;
    assert!(spill_alert(&cleared).is_none(), "{:?}", cleared.alerts);
    let kinds: Vec<Value> = alert_events(&rig.events().await, "gpu_spill")
        .iter()
        .map(|e| e["kind"].clone())
        .collect();
    assert_eq!(kinds, [json!("alert"), json!("alert_cleared")], "no flap");
}

// ---------------------------------------------------------------------------------------------
// Task 19 audit fix round 1 (L1, L4).
// ---------------------------------------------------------------------------------------------

/// One adapter-counter reading that fails holds a raised `gpu_spill` like an unknown
/// per-process reading: no flap; 30 s unreadable clears it (audit L1).
#[tokio::test] // spec: APP-132, CORE-059
async fn a_raised_spill_survives_one_unreadable_adapter_reading() {
    // Seconds 1-11 at 900 raise it; second 12 the adapter can't be read; 13-17 it can;
    // from 18 it can't.
    let mut adapter = vec![json!({"dedicated_mib": 4500, "shared_mib": 300}); 12];
    adapter.push(Value::Null);
    adapter.extend(std::iter::repeat_n(
        json!({"dedicated_mib": 4500, "shared_mib": 300}),
        5,
    ));
    adapter.push(Value::Null);
    let mut hw = spill_script(&[200, 900]);
    hw["gpu_adapter"] = json!(adapter);
    let rig = engine_rig(&hw);
    rig.run(1).await;
    rig.telemetry.job_started("j_adapter", "comfyui");
    let raised = rig.run(11).await;
    assert!(spill_alert(&raised).is_some(), "{:?}", raised.alerts);
    let gap = rig.run(1).await;
    assert!(
        spill_alert(&gap).is_some(),
        "one unreadable reading holds it: {:?}",
        gap.alerts
    );
    rig.run(5).await;
    let unreadable = rig.run(30).await;
    assert!(
        spill_alert(&unreadable).is_some(),
        "not yet 30 s: {:?}",
        unreadable.alerts
    );
    let cleared = rig.run(1).await;
    assert!(spill_alert(&cleared).is_none(), "{:?}", cleared.alerts);
    let kinds: Vec<Value> = alert_events(&rig.events().await, "gpu_spill")
        .iter()
        .map(|e| e["kind"].clone())
        .collect();
    assert_eq!(kinds, [json!("alert"), json!("alert_cleared")], "no flap");

    // A job that ends while the adapter can't be read still clears it at once.
    let mut adapter = vec![json!({"dedicated_mib": 4500, "shared_mib": 300}); 12];
    adapter.push(Value::Null);
    let mut hw = spill_script(&[200, 900]);
    hw["gpu_adapter"] = json!(adapter);
    let rig = engine_rig(&hw);
    rig.run(1).await;
    rig.telemetry.job_started("j_ends", "comfyui");
    assert!(spill_alert(&rig.run(11).await).is_some());
    rig.telemetry.job_ended("j_ends");
    assert!(spill_alert(&rig.run(1).await).is_none());
}

/// LT-04's 30 s at <= 82 °C count only time the GPU was read: after 40 s without a reading,
/// one calm reading doesn't clear the temperature alert; 30 s of them do (audit L4).
#[tokio::test] // spec: APP-132, CORE-066
async fn lt04_clears_count_only_time_with_a_reading() {
    let at = |temp: u64| {
        let mut g = gpu(100_000, 1000);
        g["temp_c"] = json!(temp);
        g
    };
    let lost = json!({"error": "NVML: the driver was unloaded"});
    // Second 0: 85. Second 1: 82. Seconds 2-41: no reading. From second 42: 82.
    let mut readings = vec![at(85), at(82)];
    readings.extend(std::iter::repeat_n(lost, 40));
    readings.push(at(82));
    let rig = Rig::new(&script(readings, vec![sys(100)]));
    let temperature = |snap: &Snapshot| snap.alerts.iter().any(|a| a.id == "gpu_temperature");
    assert!(temperature(&rig.run(2).await), "raised");
    assert!(temperature(&rig.run(40).await), "held through the gap");
    assert!(
        temperature(&rig.run(1).await),
        "one calm reading after the gap doesn't clear it"
    );
    assert!(temperature(&rig.run(29).await), "29 s of readings at 82");
    assert!(
        !temperature(&rig.run(1).await),
        "30 s of readings at 82 clear it"
    );
}
