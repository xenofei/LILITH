//! The core's thumbnail service (APP-038; Appendix H "Thumbnails"; P4b-R6, P4b-R12, P4b-R36):
//! the fixed tiers, the renderer registry (`image@2`, `icon@1`), the content-keyed PNG cache in
//! the per-workspace local data folder, the guards an untrusted file passes before any decode
//! (the size, the magic bytes, the header's dimensions, a JPEG's integrity), the decode
//! deadline and the bounded concurrency, the clean-up, and `app/thumbs.request`'s parameter
//! checks. Driven through `ThumbService` over a `WorkspaceHub` on a copy of the fixture
//! workspace (the fake clock and ids, QA-031), and through an in-process core for the
//! router. Images are made in the tests with the `image` crate's encoders.

use std::alloc::{GlobalAlloc, Layout, System};
use std::cell::Cell;
use std::collections::{BTreeMap, HashSet};
use std::io::Cursor;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};
use std::sync::{Arc, Condvar, Mutex};
use std::time::{Duration, Instant};

use image::{DynamicImage, ImageFormat, RgbImage, RgbaImage};
use lil_core::events::EventBus;
use lil_core::index::Index;
use lil_core::interchange::thumbs::{
    DECODED_EXTENSIONS, ICON, ImageRenderer, KEEP_UNTOUCHED, LiveSource, MAX_SIDE, RenderError,
    Renderer, ThumbOptions, ThumbService, default_permits, default_renderers, entry_name,
    jpeg_complete, png_original, render_image, sniff, tier_px,
};
use lil_core::state::StateRegistry;
use lil_core::store::{WsPath, fsops};
use lil_core::tools::{ThumbState, Thumbnails, thumbs_request_px};
use lil_core::workspace::{OpenWorkspace, WorkspaceHub, WorkspaceRef};
use lil_core::{CoreConfig, start_in_thread};
use lil_platform::fs::{FileIdentity, Probe, SystemProbe, VolumeInfo};
use lil_platform::{Clock, IdSource};
use lil_protocol::app::{ThumbItem, ThumbsRequestParams};
use lil_schema::MediaKind;
use lil_schema::display::{media_kind_of, renderable};
use lil_testkit::files::write_file;
use lil_testkit::{FakeClock, SeqIds, TestApp, TestEnv, png, sha256_bytes};
use serde_json::{Value, json};
use tokio::sync::mpsc;

/// A failure deadline only, never a measurement (QA-031).
const DEADLINE: Duration = Duration::from_secs(30);
const DAY: Duration = Duration::from_secs(24 * 60 * 60);
const WORK: &str = "projects/sketchbook/assets/chr_paper_crane/work";
const SEALED: &str = "projects/sketchbook/assets/chr_paper_crane/v1.0.0/crane_b.png";

// ---------------------------------------------------------------------------------------------
// The allocation probe (ruling 5): the largest single allocation the probing thread makes.
// ---------------------------------------------------------------------------------------------

struct Probing;

static LARGEST: AtomicUsize = AtomicUsize::new(0);
/// Notes every thread's allocations, not just the probing one's.
static TRACK_ALL: AtomicBool = AtomicBool::new(false);

thread_local! {
    static TRACK: Cell<bool> = const { Cell::new(false) };
}

fn note(size: usize) {
    if TRACK_ALL.load(Ordering::Relaxed) || TRACK.try_with(Cell::get).unwrap_or(false) {
        LARGEST.fetch_max(size, Ordering::Relaxed);
    }
}

// SAFETY: every call is passed on to `System` unchanged; only the size is noted.
unsafe impl GlobalAlloc for Probing {
    unsafe fn alloc(&self, layout: Layout) -> *mut u8 {
        note(layout.size());
        // SAFETY: the caller's layout, as `GlobalAlloc::alloc` requires.
        unsafe { System.alloc(layout) }
    }

    unsafe fn alloc_zeroed(&self, layout: Layout) -> *mut u8 {
        note(layout.size());
        // SAFETY: as above.
        unsafe { System.alloc_zeroed(layout) }
    }

    unsafe fn realloc(&self, ptr: *mut u8, layout: Layout, new_size: usize) -> *mut u8 {
        note(new_size);
        // SAFETY: `ptr` came from this allocator (that is, `System`) with `layout`.
        unsafe { System.realloc(ptr, layout, new_size) }
    }

    unsafe fn dealloc(&self, ptr: *mut u8, layout: Layout) {
        // SAFETY: `ptr` came from this allocator (that is, `System`) with `layout`.
        unsafe { System.dealloc(ptr, layout) }
    }
}

#[global_allocator]
static ALLOCATOR: Probing = Probing;

/// `f`'s result and the largest single allocation this thread made while it ran.
fn largest_allocation<T>(f: impl FnOnce() -> T) -> (T, usize) {
    LARGEST.store(0, Ordering::Relaxed);
    TRACK.with(|t| t.set(true));
    let out = f();
    TRACK.with(|t| t.set(false));
    (out, LARGEST.load(Ordering::Relaxed))
}

/// `f`'s result and the largest single allocation any thread made while it ran.
async fn largest_allocation_anywhere<T>(f: impl std::future::Future<Output = T>) -> (T, usize) {
    LARGEST.store(0, Ordering::Relaxed);
    TRACK_ALL.store(true, Ordering::Relaxed);
    let out = f.await;
    TRACK_ALL.store(false, Ordering::Relaxed);
    (out, LARGEST.load(Ordering::Relaxed))
}

// ---------------------------------------------------------------------------------------------
// Images, made here (never committed).
// ---------------------------------------------------------------------------------------------

fn encode(image: DynamicImage, format: ImageFormat) -> Vec<u8> {
    let mut out = Vec::new();
    image
        .write_to(&mut Cursor::new(&mut out), format)
        .expect("the test image encodes");
    out
}

/// A `w` × `h` PNG with a pattern seeded by `seed`.
fn picture_seeded(w: u32, h: u32, seed: u8) -> Vec<u8> {
    let img = RgbaImage::from_fn(w, h, |x, y| {
        image::Rgba([(x % 251) as u8, (y % 241) as u8, seed, 255])
    });
    encode(DynamicImage::ImageRgba8(img), ImageFormat::Png)
}

fn picture(w: u32, h: u32) -> Vec<u8> {
    picture_seeded(w, h, 7)
}

fn jpeg(w: u32, h: u32) -> Vec<u8> {
    let img = RgbImage::from_fn(w, h, |x, y| {
        image::Rgb([(x % 256) as u8, (y % 256) as u8, 90])
    });
    encode(DynamicImage::ImageRgb8(img), ImageFormat::Jpeg)
}

fn webp(w: u32, h: u32) -> Vec<u8> {
    let img = RgbaImage::from_fn(w, h, |x, y| {
        image::Rgba([(x % 256) as u8, 40, (y % 256) as u8, 255])
    });
    encode(DynamicImage::ImageRgba8(img), ImageFormat::WebP)
}

/// A PNG chunk with its CRC.
fn chunk(kind: &[u8; 4], data: &[u8]) -> Vec<u8> {
    let mut out = (data.len() as u32).to_be_bytes().to_vec();
    let mut body = kind.to_vec();
    body.extend_from_slice(data);
    out.extend_from_slice(&body);
    out.extend_from_slice(&png::crc32(&body).to_be_bytes());
    out
}

/// A well-formed PNG whose header claims `w` × `h` RGBA px, with a small IDAT (a zlib stream
/// of a few zero bytes), so a decoder would go on to allocate for the claimed size.
fn png_bomb(w: u32, h: u32) -> Vec<u8> {
    let mut ihdr = w.to_be_bytes().to_vec();
    ihdr.extend_from_slice(&h.to_be_bytes());
    ihdr.extend_from_slice(&[8, 6, 0, 0, 0]);
    let raw = [0u8; 64];
    let mut zlib = vec![0x78, 0x01, 0x01];
    zlib.extend_from_slice(&(raw.len() as u16).to_le_bytes());
    zlib.extend_from_slice(&(!(raw.len() as u16)).to_le_bytes());
    zlib.extend_from_slice(&raw);
    zlib.extend_from_slice(&png::adler32(&raw).to_be_bytes());
    let mut out = b"\x89PNG\r\n\x1a\n".to_vec();
    out.extend(chunk(b"IHDR", &ihdr));
    out.extend(chunk(b"IDAT", &zlib));
    out.extend(chunk(b"IEND", &[]));
    out
}

/// A JPEG whose frame header claims `w` × `h` px, with a scan of a few bytes.
fn jpeg_bomb(w: u16, h: u16) -> Vec<u8> {
    let mut out = vec![0xFF, 0xD8];
    // SOF0: length 17, precision 8, height, width, 3 components.
    out.extend_from_slice(&[0xFF, 0xC0, 0x00, 0x11, 0x08]);
    out.extend_from_slice(&h.to_be_bytes());
    out.extend_from_slice(&w.to_be_bytes());
    out.extend_from_slice(&[3, 1, 0x11, 0, 2, 0x11, 1, 3, 0x11, 1]);
    // SOS: length 12, 3 components.
    out.extend_from_slice(&[
        0xFF, 0xDA, 0x00, 0x0C, 3, 1, 0, 2, 0x11, 3, 0x11, 0, 0x3F, 0,
    ]);
    out.extend_from_slice(&[0x12, 0x34, 0x56, 0xFF, 0xD9]);
    out
}

/// A WebP (`VP8X`) whose canvas claims `w` × `h` px.
fn webp_bomb(w: u32, h: u32) -> Vec<u8> {
    let mut data = vec![0u8; 4];
    data.extend_from_slice(&(w - 1).to_le_bytes()[..3]);
    data.extend_from_slice(&(h - 1).to_le_bytes()[..3]);
    let mut body = b"WEBP".to_vec();
    body.extend_from_slice(b"VP8X");
    body.extend_from_slice(&(data.len() as u32).to_le_bytes());
    body.extend_from_slice(&data);
    let mut out = b"RIFF".to_vec();
    out.extend_from_slice(&(body.len() as u32).to_le_bytes());
    out.extend_from_slice(&body);
    out
}

/// A WebP (`VP8X`) whose canvas is 1 x 1 but whose `VP8 ` key frame claims 16,383² px, with a
/// short first partition: a decoder sizes its planes from the frame before it compares it with
/// the canvas.
fn webp_frame_bomb() -> Vec<u8> {
    let mut vp8x = vec![0u8; 4];
    vp8x.extend_from_slice(&0u32.to_le_bytes()[..3]);
    vp8x.extend_from_slice(&0u32.to_le_bytes()[..3]);
    // A key frame (bit 0 clear), version 0, shown, first partition 10 bytes; the start code;
    // 14-bit width and height of 16,383 with no scaling.
    let mut frame = vec![0x50, 0x01, 0x00, 0x9d, 0x01, 0x2a, 0xff, 0x3f, 0xff, 0x3f];
    frame.resize(74, 0);
    let mut body = b"WEBP".to_vec();
    body.extend_from_slice(b"VP8X");
    body.extend_from_slice(&(vp8x.len() as u32).to_le_bytes());
    body.extend_from_slice(&vp8x);
    body.extend_from_slice(b"VP8 ");
    body.extend_from_slice(&(frame.len() as u32).to_le_bytes());
    body.extend_from_slice(&frame);
    let mut out = b"RIFF".to_vec();
    out.extend_from_slice(&(body.len() as u32).to_le_bytes());
    out.extend_from_slice(&body);
    out
}

/// A `VP8 ` key frame's chunk data claiming `w` x `h` px, padded with zeros to `len` bytes.
fn vp8_frame(w: u16, h: u16, len: usize) -> Vec<u8> {
    let mut frame = vec![0x50, 0x01, 0x00, 0x9d, 0x01, 0x2a];
    frame.extend_from_slice(&w.to_le_bytes());
    frame.extend_from_slice(&h.to_le_bytes());
    frame.resize(len, 0);
    frame
}

/// A RIFF chunk: `fourcc`, its size, its data, padded to an even length.
fn riff_chunk(fourcc: &[u8; 4], data: &[u8]) -> Vec<u8> {
    let mut out = fourcc.to_vec();
    out.extend_from_slice(&(data.len() as u32).to_le_bytes());
    out.extend_from_slice(data);
    if data.len() % 2 == 1 {
        out.push(0);
    }
    out
}

/// An animated WebP (`VP8X` with the animation flag) whose canvas is 64 x 64: a small decoy
/// `VP8 ` frame first, then an `ANIM` chunk and an `ANMF` frame claiming 16,383² px (its own
/// size fields and its `VP8 ` frame header both).
fn webp_animated_decoy() -> Vec<u8> {
    let mut vp8x = vec![0x02, 0, 0, 0];
    vp8x.extend_from_slice(&63u32.to_le_bytes()[..3]);
    vp8x.extend_from_slice(&63u32.to_le_bytes()[..3]);
    let mut anmf = vec![0u8; 6];
    anmf.extend_from_slice(&16_382u32.to_le_bytes()[..3]);
    anmf.extend_from_slice(&16_382u32.to_le_bytes()[..3]);
    anmf.extend_from_slice(&[100, 0, 0, 0]);
    anmf.extend(riff_chunk(b"VP8 ", &vp8_frame(16_383, 16_383, 64)));
    let mut body = b"WEBP".to_vec();
    body.extend(riff_chunk(b"VP8X", &vp8x));
    body.extend(riff_chunk(b"VP8 ", &vp8_frame(16, 16, 32)));
    body.extend(riff_chunk(b"ANIM", &[0u8; 6]));
    body.extend(riff_chunk(b"ANMF", &anmf));
    let mut out = b"RIFF".to_vec();
    out.extend_from_slice(&(body.len() as u32).to_le_bytes());
    out.extend_from_slice(&body);
    out
}

/// A `VP8X` WebP whose canvas is 1 x 1, then 10,001 empty padding chunks, then a frame
/// claiming 16,383² px: a still `VP8 ` chunk, or (`animated`) an `ANIM` chunk and an `ANMF`
/// whose own size fields and `VP8 ` frame header both claim it.
fn webp_padded(animated: bool) -> Vec<u8> {
    let mut vp8x = vec![if animated { 0x02 } else { 0 }, 0, 0, 0];
    vp8x.extend_from_slice(&0u32.to_le_bytes()[..3]);
    vp8x.extend_from_slice(&0u32.to_le_bytes()[..3]);
    let mut body = b"WEBP".to_vec();
    body.extend(riff_chunk(b"VP8X", &vp8x));
    for _ in 0..10_001 {
        body.extend(riff_chunk(b"XPAD", &[]));
    }
    let frame = riff_chunk(b"VP8 ", &vp8_frame(16_383, 16_383, 74));
    if animated {
        let mut anmf = vec![0u8; 6];
        anmf.extend_from_slice(&16_382u32.to_le_bytes()[..3]);
        anmf.extend_from_slice(&16_382u32.to_le_bytes()[..3]);
        anmf.extend_from_slice(&[100, 0, 0, 0]);
        anmf.extend(frame);
        body.extend(riff_chunk(b"ANIM", &[0u8; 6]));
        body.extend(riff_chunk(b"ANMF", &anmf));
    } else {
        body.extend(frame);
    }
    let mut out = b"RIFF".to_vec();
    out.extend_from_slice(&(body.len() as u32).to_le_bytes());
    out.extend_from_slice(&body);
    out
}

/// `main` (a JPEG) with an APP1 EXIF segment right after its SOI, carrying a whole small
/// JPEG as its thumbnail: that thumbnail's `FF DA` and `FF D9` come before the main scan.
fn with_exif_thumbnail(main: &[u8]) -> Vec<u8> {
    let thumb = jpeg(16, 16);
    let mut payload = b"Exif\0\0".to_vec();
    payload.extend_from_slice(&thumb);
    let mut out = vec![0xFF, 0xD8, 0xFF, 0xE1];
    out.extend_from_slice(&((payload.len() + 2) as u16).to_be_bytes());
    out.extend_from_slice(&payload);
    out.extend_from_slice(&main[2..]);
    out
}

// ---------------------------------------------------------------------------------------------
// The rig: a hub over a copy of the fixture workspace, registered as the default.
// ---------------------------------------------------------------------------------------------

fn ws_ref(ws: &Path) -> WorkspaceRef {
    let canonical = std::fs::canonicalize(ws).expect("canonicalize");
    let text = canonical.to_string_lossy().into_owned();
    WorkspaceRef {
        id: lil_platform::Env::workspace_hash(&canonical),
        path: PathBuf::from(text.strip_prefix(r"\\?\").unwrap_or(&text)),
    }
}

struct Rig {
    env: TestEnv,
    ws: PathBuf,
    states: Arc<StateRegistry>,
    hub: Arc<WorkspaceHub>,
    events: Arc<EventBus>,
    clock: Arc<FakeClock>,
    thumbs: Arc<ThumbService>,
}

impl Rig {
    fn new(options: ThumbOptions) -> Rig {
        Rig::with(options, true)
    }

    /// A rig whose workspace becomes the default only when `default` (else later, with
    /// [`Rig::make_default`]).
    fn with(options: ThumbOptions, default: bool) -> Rig {
        Rig::with_probe(options, default, Arc::new(SystemProbe))
    }

    /// [`Rig::with`], the store (and the service) seeing the disk through `probe`.
    fn with_probe(options: ThumbOptions, default: bool, probe: Arc<dyn Probe>) -> Rig {
        let env = TestEnv::new();
        let ws = env.copy_fixture_workspace("thumbs");
        if default {
            env.register_workspace(&ws, true);
        }
        let states = Arc::new(
            StateRegistry::open(
                &env.env,
                Arc::new(|what: &str| panic!("unexpected fatal report: {what}")),
            )
            .expect("the suite state.db"),
        );
        let clock = FakeClock::new();
        let dyn_clock: Arc<dyn Clock> = clock.clone();
        let events = Arc::new(EventBus::new(dyn_clock.clone()));
        let ids: Arc<dyn IdSource> = Arc::new(SeqIds::new());
        let hub = WorkspaceHub::new(
            env.env.clone(),
            states.clone(),
            events.clone(),
            dyn_clock,
            ids,
            lil_core::store::FailPoints::none(),
            probe,
            lil_core::watch::WatchConfig::default(),
        );
        let thumbs = ThumbService::new(hub.clone(), events.clone(), options);
        Rig {
            env,
            ws,
            states,
            hub,
            events,
            clock,
            thumbs,
        }
    }

    /// Registers the rig's workspace as the default, as a switch does.
    fn make_default(&self) {
        self.env.register_workspace(&self.ws, true);
        self.hub.refresh_default();
    }

    /// Another service over the same hub.
    fn service(&self, options: ThumbOptions) -> Arc<ThumbService> {
        ThumbService::new(self.hub.clone(), self.events.clone(), options)
    }

    /// Writes `rel` in the workspace, as an outside program would.
    fn put(&self, rel: &str, bytes: &[u8]) {
        write_file(
            &rel.split('/').fold(self.ws.clone(), |p, c| p.join(c)),
            bytes,
        );
    }

    /// The default workspace, opened, once its index has finished its first reconcile.
    async fn open(&self) -> Arc<OpenWorkspace> {
        let open = self
            .hub
            .open(&ws_ref(&self.ws))
            .await
            .expect("the workspace opens");
        tokio::time::timeout(DEADLINE, open.index.ready())
            .await
            .expect("the first reconcile within the deadline");
        open
    }

    fn local(&self) -> PathBuf {
        self.env.workspace_local_dir(&self.ws)
    }

    /// The cache files of `sha256` in the workspace's local folder, by name.
    fn entries_of(&self, sha256: &str) -> Vec<String> {
        cache_files(&self.local(), sha256)
    }

    async fn shutdown(self) {
        let Rig {
            env, states, hub, ..
        } = self;
        hub.close_all().await;
        states.close();
        drop((hub, states));
        if let Err(left) = env.close() {
            panic!("the test's folder was left behind: {left:?}");
        }
    }
}

fn cache_files(local: &Path, sha256: &str) -> Vec<String> {
    let shard = local.join("thumbs").join(&sha256[..2]);
    let mut names: Vec<String> = std::fs::read_dir(&shard)
        .map(|d| {
            d.flatten()
                .map(|e| e.file_name().to_string_lossy().into_owned())
                .filter(|n| n.starts_with(sha256))
                .collect()
        })
        .unwrap_or_default();
    names.sort();
    names
}

fn item(path: &str) -> ThumbItem {
    ThumbItem {
        path: path.to_string(),
    }
}

fn ws_path(rel: &str) -> WsPath {
    WsPath::parse(rel).expect("a workspace path")
}

fn work(name: &str) -> String {
    format!("{WORK}/{name}")
}

/// Subscribes to topic `thumbs` on `events`.
async fn listen(events: &EventBus) -> mpsc::Receiver<String> {
    let (tx, rx) = mpsc::channel(256);
    events.attach(7, tx);
    events
        .subscribe(7, &["thumbs".to_string()], &BTreeMap::new())
        .await;
    rx
}

/// The next `thumbs` event of `kind` for `sha256`; others are skipped.
async fn next_event(rx: &mut mpsc::Receiver<String>, kind: &str, sha256: &str) -> Value {
    let until = Instant::now() + DEADLINE;
    loop {
        let left = until.saturating_duration_since(Instant::now());
        let line = tokio::time::timeout(left, rx.recv())
            .await
            .unwrap_or_else(|_| panic!("no {kind} event for {sha256} within {DEADLINE:?}"))
            .expect("the bus is open");
        let message: Value = serde_json::from_str(&line).unwrap();
        let data = &message["params"]["data"];
        if data["kind"] == kind && data["sha256"] == sha256 {
            return data.clone();
        }
    }
}

/// Sets `path`'s last write to `age` before `clock`'s now.
#[allow(clippy::disallowed_methods)] // opens the planted file to age it
fn age(path: &Path, clock: &FakeClock, age: Duration) {
    let file = std::fs::OpenOptions::new()
        .write(true)
        .open(path)
        .unwrap_or_else(|e| panic!("{}: {e}", path.display()));
    file.set_modified(clock.utc_now() - age).unwrap();
}

/// Plants a cache entry of `sha256` (as the current `image` renderer would have filed it), `old`
/// before now.
fn plant(local: &Path, clock: &FakeClock, sha256: &str, old: Duration) -> PathBuf {
    plant_as(
        local,
        clock,
        sha256,
        ("image", ImageRenderer.version(), 96),
        old,
    )
}

/// Plants a cache entry of `sha256` drawn by `renderer@version` at `px`, `old` before now.
fn plant_as(
    local: &Path,
    clock: &FakeClock,
    sha256: &str,
    (renderer, version, px): (&str, u32, u32),
    old: Duration,
) -> PathBuf {
    let path = local
        .join("thumbs")
        .join(&sha256[..2])
        .join(entry_name(sha256, renderer, version, px));
    write_file(&path, &picture(4, 4));
    age(&path, clock, old);
    path
}

fn fast() -> ThumbOptions {
    ThumbOptions {
        inline_wait: Duration::ZERO,
        ..ThumbOptions::default()
    }
}

/// The current `image` renderer's label (`image@2`).
fn image_label() -> String {
    format!("image@{}", ImageRenderer.version())
}

/// `state` is `ready` from the entry of `sha256` at `px` drawn by the `image` renderer its label
/// names.
fn assert_ready_at(local: &Path, state: &ThumbState, sha256: &str, px: u32) -> PathBuf {
    assert_eq!(state.state, "ready", "{state:?}");
    assert_eq!(state.sha256.as_deref(), Some(sha256), "{state:?}");
    let version: u32 = state
        .renderer
        .strip_prefix("image@")
        .and_then(|v| v.parse().ok())
        .unwrap_or_else(|| panic!("an image renderer: {state:?}"));
    let file = state.file.clone().expect("a ready thumb names its file");
    assert_eq!(
        file,
        local
            .join("thumbs")
            .join(&sha256[..2])
            .join(entry_name(sha256, "image", version, px)),
        "{state:?}"
    );
    file
}

fn assert_icon(state: &ThumbState) {
    assert_eq!(state.state, "icon", "{state:?}");
    assert_eq!(state.renderer, "icon@1", "{state:?}");
    assert!(state.file.is_none(), "an icon has no file: {state:?}");
}

// ---------------------------------------------------------------------------------------------
// Test renderers.
// ---------------------------------------------------------------------------------------------

/// `image@<version>`: `image@1`'s render under another version number.
struct Versioned(u32);

impl Renderer for Versioned {
    fn id(&self) -> &'static str {
        "image"
    }
    fn version(&self) -> u32 {
        self.0
    }
    fn renders(&self, kind: MediaKind) -> bool {
        kind == MediaKind::Image
    }
    fn render(&self, bytes: &[u8], px: u32) -> Result<Vec<u8>, RenderError> {
        ImageRenderer.render(bytes, px)
    }
}

/// A renderer that panics on every image.
struct Panicking;

impl Renderer for Panicking {
    fn id(&self) -> &'static str {
        "image"
    }
    fn version(&self) -> u32 {
        1
    }
    fn renders(&self, kind: MediaKind) -> bool {
        kind == MediaKind::Image
    }
    fn render(&self, _bytes: &[u8], _px: u32) -> Result<Vec<u8>, RenderError> {
        panic!("a decoder bug");
    }
}

/// `image@1`, counting how many of its renders run at once.
#[derive(Default)]
struct Counting {
    now: AtomicUsize,
    most: AtomicUsize,
}

impl Renderer for Counting {
    fn id(&self) -> &'static str {
        "image"
    }
    fn version(&self) -> u32 {
        1
    }
    fn renders(&self, kind: MediaKind) -> bool {
        kind == MediaKind::Image
    }
    fn render(&self, bytes: &[u8], px: u32) -> Result<Vec<u8>, RenderError> {
        let running = self.now.fetch_add(1, Ordering::SeqCst) + 1;
        self.most.fetch_max(running, Ordering::SeqCst);
        std::thread::sleep(Duration::from_millis(80));
        let out = ImageRenderer.render(bytes, px);
        self.now.fetch_sub(1, Ordering::SeqCst);
        out
    }
}

/// `image@1`, but its first render hangs until [`Gated::release`]; counts its renders.
#[derive(Default)]
struct Gated {
    first: AtomicBool,
    open: Mutex<bool>,
    opened: Condvar,
    hung_done: AtomicBool,
    renders: AtomicUsize,
}

impl Gated {
    fn release(&self) {
        *self.open.lock().unwrap() = true;
        self.opened.notify_all();
    }
}

impl Renderer for Gated {
    fn id(&self) -> &'static str {
        "image"
    }
    fn version(&self) -> u32 {
        1
    }
    fn renders(&self, kind: MediaKind) -> bool {
        kind == MediaKind::Image
    }
    fn render(&self, bytes: &[u8], px: u32) -> Result<Vec<u8>, RenderError> {
        self.renders.fetch_add(1, Ordering::SeqCst);
        if !self.first.swap(true, Ordering::SeqCst) {
            let mut open = self.open.lock().unwrap();
            while !*open {
                open = self.opened.wait(open).unwrap();
            }
            drop(open);
            let out = ImageRenderer.render(bytes, px);
            self.hung_done.store(true, Ordering::SeqCst);
            return out;
        }
        ImageRenderer.render(bytes, px)
    }
}

/// `image@1`, but every render hangs until [`HangAll::release`]; counts how many started and
/// how many ran at once.
#[derive(Default)]
struct HangAll {
    open: Mutex<bool>,
    opened: Condvar,
    started: AtomicUsize,
    now: AtomicUsize,
    most: AtomicUsize,
}

impl HangAll {
    fn release(&self) {
        *self.open.lock().unwrap() = true;
        self.opened.notify_all();
    }
}

impl Renderer for HangAll {
    fn id(&self) -> &'static str {
        "image"
    }
    fn version(&self) -> u32 {
        1
    }
    fn renders(&self, kind: MediaKind) -> bool {
        kind == MediaKind::Image
    }
    fn render(&self, bytes: &[u8], px: u32) -> Result<Vec<u8>, RenderError> {
        self.started.fetch_add(1, Ordering::SeqCst);
        let running = self.now.fetch_add(1, Ordering::SeqCst) + 1;
        self.most.fetch_max(running, Ordering::SeqCst);
        let mut open = self.open.lock().unwrap();
        while !*open {
            open = self.opened.wait(open).unwrap();
        }
        drop(open);
        self.now.fetch_sub(1, Ordering::SeqCst);
        ImageRenderer.render(bytes, px)
    }
}

fn with_renderer(renderer: Arc<dyn Renderer>) -> Vec<Arc<dyn Renderer>> {
    let mut all: Vec<Arc<dyn Renderer>> = vec![renderer];
    all.extend(default_renderers().into_iter().filter(|r| r.id() == ICON));
    all
}

// ---------------------------------------------------------------------------------------------
// Tests.
// ---------------------------------------------------------------------------------------------

#[test] // spec: APP-038
fn tier_px_rounds_and_caps() {
    assert_eq!(tier_px(96, 1.0), Ok(96));
    assert_eq!(tier_px(256, 1.5), Ok(384));
    assert_eq!(tier_px(160, 1.33), Ok(213), "212.8 rounds to 213");
    assert_eq!(tier_px(96, 1.25), Ok(120));
    assert_eq!(tier_px(384, 2.5), Ok(960));
    assert_eq!(tier_px(512, 4.0), Ok(2048), "the largest is 2048");
    for tier in [0, 95, 100, 513, 1024] {
        assert!(tier_px(tier, 1.0).is_err(), "{tier}");
    }
    for scale in [0.0, 0.99, 4.01, f64::NAN, f64::INFINITY, -1.0] {
        assert!(tier_px(256, scale).is_err(), "{scale}");
    }
    // The request's rules: a tier, or a large_px instead; 1 to 500 items.
    let params =
        |n: usize, tier: Option<u32>, scale: Option<f64>, large: Option<u32>| ThumbsRequestParams {
            items: (0..n).map(|i| item(&format!("work/{i}.png"))).collect(),
            tier,
            scale,
            large_px: large,
        };
    assert_eq!(
        thumbs_request_px(&params(1, Some(256), None, None)),
        Ok(256)
    );
    assert_eq!(
        thumbs_request_px(&params(500, Some(256), Some(2.0), None)),
        Ok(512)
    );
    assert_eq!(
        thumbs_request_px(&params(1, None, None, Some(513))),
        Ok(513)
    );
    assert_eq!(
        thumbs_request_px(&params(1, None, None, Some(4096))),
        Ok(4096)
    );
    for bad in [
        params(0, Some(96), None, None),
        params(501, Some(96), None, None),
        params(1, None, None, None),
        params(1, Some(96), None, Some(600)),
        params(1, None, None, Some(512)),
        params(1, None, None, Some(4097)),
        params(1, Some(97), None, None),
        params(1, Some(96), Some(5.0), None),
    ] {
        assert!(thumbs_request_px(&bad).is_err(), "{bad:?}");
    }
}

#[tokio::test(flavor = "multi_thread")] // spec: APP-038
async fn thumbs_request_returns_ready_or_pending_then_ready() {
    // Each render waits first (the test override), and the request doesn't wait at all: the
    // first answer is `pending`.
    let r = Rig::new(ThumbOptions {
        slow: Some(Duration::from_millis(300)),
        ..fast()
    });
    let bytes = picture(1024, 512);
    let sha = sha256_bytes(&bytes);
    let path = work("big.png");
    r.put(&path, &bytes);
    let _open = r.open().await;
    let mut rx = listen(&r.events).await;
    let px = tier_px(256, 1.5).unwrap();

    let first = r.thumbs.request(&[item(&path)], px).await;
    assert_eq!(first.len(), 1);
    let thumb = &first[0];
    assert_eq!(thumb.state, "pending", "{thumb:?}");
    assert_eq!(thumb.path, path);
    assert_eq!(
        thumb.sha256.as_deref(),
        Some(sha.as_str()),
        "the index's hash"
    );
    assert_eq!(thumb.media_kind, "image");
    assert_eq!(thumb.renderer, image_label());
    assert_eq!(thumb.px, 384);
    assert!(thumb.file.is_none());

    // Announced on `thumbs` as {kind: "ready", sha256, renderer, px, file}.
    let ready = next_event(&mut rx, "ready", &sha).await;
    assert_eq!(ready["renderer"], image_label(), "{ready}");
    assert_eq!(ready["px"], 384, "{ready}");
    let file = PathBuf::from(ready["file"].as_str().expect("a file"));
    let want = r
        .local()
        .join("thumbs")
        .join(&sha[..2])
        .join(entry_name(&sha, "image", 2, 384));
    assert_eq!(file, want);
    let cached = std::fs::read(&file).unwrap();
    assert_eq!(
        png::long_side(&cached),
        384,
        "the long side is the tier's px"
    );
    assert_eq!(png::size(&cached), (384, 192), "the aspect ratio is kept");

    // Asked again, it is ready at once, from the same entry; with time to wait, a new size is
    // ready in the same request.
    let again = r.thumbs.request(&[item(&path)], px).await;
    assert_ready_at(&r.local(), &again[0], &sha, 384);
    let waiting = r.service(ThumbOptions {
        inline_wait: DEADLINE,
        ..ThumbOptions::default()
    });
    let small = waiting.request(&[item(&path)], 96).await;
    assert_ready_at(&r.local(), &small[0], &sha, 96);
    // A smaller image is never scaled up.
    let tiny = picture(40, 20);
    r.put(&work("tiny.png"), &tiny);
    let state = waiting.ensure(&ws_path(&work("tiny.png")), None, 512).await;
    let file = assert_ready_at(&r.local(), &state, &sha256_bytes(&tiny), 512);
    assert_eq!(png::size(&std::fs::read(file).unwrap()), (40, 20));
    drop(_open);
    r.shutdown().await;
}

#[tokio::test(flavor = "multi_thread")] // spec: APP-038
async fn same_bytes_share_one_cache_entry() {
    let r = Rig::new(fast());
    let bytes = picture(300, 200);
    let sha = sha256_bytes(&bytes);
    let paths = [
        work("a.png"),
        "projects/sketchbook/assets/chr_paper_crane/b.png".to_string(),
    ];
    for p in &paths {
        r.put(p, &bytes);
    }
    let _open = r.open().await;
    let mut rx = listen(&r.events).await;
    let items: Vec<ThumbItem> = paths.iter().map(|p| item(p)).collect();

    let first = r.thumbs.request(&items, 96).await;
    for t in &first {
        assert_eq!(t.state, "pending", "{t:?}");
        assert_eq!(t.sha256.as_deref(), Some(sha.as_str()));
    }
    next_event(&mut rx, "ready", &sha).await;
    let waiting = r.service(ThumbOptions {
        inline_wait: DEADLINE,
        ..ThumbOptions::default()
    });
    let again = waiting.request(&items, 96).await;
    let a = assert_ready_at(&r.local(), &again[0], &sha, 96);
    let b = assert_ready_at(&r.local(), &again[1], &sha, 96);
    assert_eq!(a, b, "same bytes, one cache entry");
    assert_eq!(r.entries_of(&sha), [entry_name(&sha, "image", 2, 96)]);
    drop(_open);
    r.shutdown().await;
}

#[tokio::test(flavor = "multi_thread")] // spec: APP-038
async fn cache_key_includes_renderer_version() {
    let r = Rig::new(fast());
    let bytes = picture(64, 64);
    let sha = sha256_bytes(&bytes);
    let path = ws_path(&work("v.png"));
    r.put(path.as_str(), &bytes);
    let _open = r.open().await;

    let v2 = r.thumbs.ensure(&path, None, 96).await;
    assert_ready_at(&r.local(), &v2, &sha, 96);
    let v3 = r.service(ThumbOptions {
        renderers: with_renderer(Arc::new(Versioned(3))),
        ..fast()
    });
    let state = v3.ensure(&path, None, 96).await;
    assert_eq!(state.state, "ready", "{state:?}");
    assert_eq!(state.renderer, "image@3");
    let file = state.file.unwrap();
    assert_eq!(
        file.file_name().unwrap().to_string_lossy(),
        entry_name(&sha, "image", 3, 96),
        "a new version renders anew, beside the old entry"
    );
    assert_eq!(
        r.entries_of(&sha),
        [
            entry_name(&sha, "image", 2, 96),
            entry_name(&sha, "image", 3, 96)
        ]
    );
    drop(_open);
    r.shutdown().await;
}

#[tokio::test(flavor = "multi_thread")] // spec: APP-038
async fn non_images_get_the_icon_state() {
    // Time to hash what the index doesn't hold yet: every answer is final.
    let r = Rig::new(ThumbOptions {
        inline_wait: DEADLINE,
        ..ThumbOptions::default()
    });
    let files: [(&str, &[u8], &str); 4] = [
        ("notes.txt", b"plain text notes", "text"),
        ("model.glb", b"glTF\x02\0\0\0", "model_3d"),
        // An image kind `image@1` doesn't decode: still the icon, never read for a decode.
        ("anim.gif", b"GIF89a\x01\0\x01\0\0\0\0;", "image"),
        ("clip.mp4", b"\0\0\0\x18ftypmp42", "video"),
    ];
    for (name, bytes, _) in &files {
        r.put(&work(name), bytes);
    }
    let _open = r.open().await;
    let items: Vec<ThumbItem> = files.iter().map(|(n, _, _)| item(&work(n))).collect();
    let states = r.thumbs.request(&items, tier_px(160, 1.0).unwrap()).await;
    for ((name, bytes, kind), state) in files.iter().zip(&states) {
        assert_icon(state);
        assert_eq!(state.media_kind, *kind, "{name}");
        assert_eq!(state.px, 160);
        assert_eq!(
            state.sha256.as_deref(),
            Some(sha256_bytes(bytes).as_str()),
            "{name}: the index's hash"
        );
    }
    // One without a known hash isn't read: nothing is drawn from it (`sha256: null`, "not
    // read or not hashed").
    r.put("inbox/in_0123456789abcdef/late.txt", b"later");
    let state = r
        .thumbs
        .ensure(&ws_path("inbox/in_0123456789abcdef/late.txt"), None, 96)
        .await;
    assert_icon(&state);
    assert_eq!(state.sha256, None);
    assert!(!r.local().join("thumbs").exists(), "nothing was cached");
    drop(_open);
    r.shutdown().await;
}

/// Ruling 5: the size and the header are checked before any decoder exists, so a header
/// claiming 60,000 × 60,000 px is refused while the largest allocation the render makes stays
/// tiny. The probe is a counting global allocator on the rendering thread; the control shows
/// it sees a real decode's buffers.
#[tokio::test(flavor = "multi_thread")] // spec: APP-038
async fn bomb_header_is_refused_before_allocating() {
    const SMALL: usize = 64 * 1024;
    let bombs = [
        ("png", png_bomb(60_000, 60_000)),
        ("png side", png_bomb(16_385, 16)),
        ("jpeg", jpeg_bomb(60_000, 60_000)),
        ("webp", webp_bomb(60_000, 60_000)),
    ];
    for (what, bytes) in &bombs {
        assert!(sniff(bytes).is_some(), "{what}: a real signature");
        let (result, largest) = largest_allocation(|| ImageRenderer.render(bytes, 256));
        assert!(
            matches!(result, Err(RenderError::TooLarge(_))),
            "{what}: {result:?}"
        );
        assert!(
            largest < SMALL,
            "{what}: refused only after allocating {largest} bytes"
        );
    }
    // Audit fix round 1, L-1: a WebP canvas of 1 x 1 whose frame claims 16,383² is refused by
    // its frame's header too, before a decoder sizes its planes.
    let frame_bomb = webp_frame_bomb();
    assert_eq!(frame_bomb.len(), 112);
    let (result, largest) = largest_allocation(|| ImageRenderer.render(&frame_bomb, 256));
    assert!(
        matches!(
            result,
            Err(RenderError::TooLarge(_) | RenderError::Damaged(_))
        ),
        "webp frame: {result:?}"
    );
    assert!(
        largest < SMALL,
        "webp frame: refused only after allocating {largest} bytes"
    );
    // Audit fix round 2, N-2: an animated WebP whose first (top-level) frame is a small decoy
    // and whose ANMF frame claims 16,383² is refused too: every frame header the walk sees is
    // checked against the canvas.
    let decoy = webp_animated_decoy();
    let (result, largest) = largest_allocation(|| ImageRenderer.render(&decoy, 256));
    assert!(
        matches!(
            result,
            Err(RenderError::TooLarge(_) | RenderError::Damaged(_))
        ),
        "webp decoy: {result:?}"
    );
    assert!(
        largest < SMALL,
        "webp decoy: refused only after allocating {largest} bytes"
    );
    // Audit fix round 3, P-1: a frame behind more chunks than the walk looks at is refused too
    // (a used-up budget doesn't fit), still and animated. The allocation is checked first.
    for animated in [false, true] {
        let padded = webp_padded(animated);
        let (result, largest) = largest_allocation(|| ImageRenderer.render(&padded, 256));
        assert!(
            largest < SMALL,
            "webp padded (animated {animated}): {largest} bytes allocated; {result:?}"
        );
        assert!(
            matches!(
                result,
                Err(RenderError::TooLarge(_) | RenderError::Damaged(_))
            ),
            "webp padded (animated {animated}): {result:?}"
        );
    }
    // The control: a real 1024 × 1024 decode allocates its pixels, and the probe sees it.
    let real = picture(1024, 1024);
    let (result, largest) = largest_allocation(|| ImageRenderer.render(&real, 256));
    assert!(result.is_ok(), "{result:?}");
    assert!(largest >= 1024 * 1024 * 3, "the probe sees {largest} bytes");

    // Through the service: the icon, and nothing cached.
    let r = Rig::new(fast());
    let bomb = png_bomb(60_000, 60_000);
    r.put(&work("bomb.png"), &bomb);
    let _open = r.open().await;
    let state = r
        .thumbs
        .ensure(&ws_path(&work("bomb.png")), None, 256)
        .await;
    assert_icon(&state);
    assert_eq!(state.sha256.as_deref(), Some(sha256_bytes(&bomb).as_str()));
    assert!(r.entries_of(&sha256_bytes(&bomb)).is_empty());
    drop(_open);
    r.shutdown().await;
}

#[tokio::test(flavor = "multi_thread")] // spec: APP-038
async fn truncated_and_empty_files_give_the_icon() {
    let r = Rig::new(fast());
    let whole = picture(200, 200);
    let main = jpeg(200, 100);
    let files: Vec<(&str, Vec<u8>)> = vec![
        ("empty.png", Vec::new()),
        ("half.png", whole[..whole.len() / 2].to_vec()),
        ("header.png", png::header_only(64, 64)),
        ("signature.png", b"\x89PNG\r\n\x1a\n".to_vec()),
        ("cut.jpg", main[..main.len() * 7 / 10].to_vec()),
        ("noscan.jpg", main[..20].to_vec()),
        ("half.webp", {
            let w = webp(64, 64);
            w[..w.len() / 2].to_vec()
        }),
    ];
    for (name, bytes) in &files {
        r.put(&work(name), bytes);
        assert!(ImageRenderer.render(bytes, 96).is_err(), "{name}");
    }
    let _open = r.open().await;
    for (name, bytes) in &files {
        let state = r.thumbs.ensure(&ws_path(&work(name)), None, 96).await;
        assert_icon(&state);
        let sha = sha256_bytes(bytes);
        assert_eq!(state.sha256.as_deref(), Some(sha.as_str()), "{name}");
        assert!(r.entries_of(&sha).is_empty(), "{name}");
    }
    // A missing file: the icon, no hash.
    let state = r.thumbs.ensure(&ws_path(&work("gone.png")), None, 96).await;
    assert_icon(&state);
    assert_eq!(state.sha256, None);
    drop(_open);
    r.shutdown().await;
}

/// Ruling 4 (PF-24, PF-27): a JPEG cut inside its scan gets the icon even though its EXIF
/// thumbnail's `FF D9` is there; one with an EXIF thumbnail and valid trailing bytes is ready.
#[tokio::test(flavor = "multi_thread")] // spec: APP-038
async fn a_jpeg_cut_in_its_scan_is_the_icon_and_one_with_an_exif_thumbnail_is_ready() {
    let main = jpeg(200, 100);
    let exif = with_exif_thumbnail(&main);
    let mut trailing = exif.clone();
    trailing.extend_from_slice(b"\0\0trailing bytes after the image");
    let cut = exif[..exif.len() - main.len() / 3].to_vec();
    assert!(jpeg_complete(&main));
    assert!(
        jpeg_complete(&trailing),
        "the last FF D9 is after the last FF DA"
    );
    assert!(
        !jpeg_complete(&cut),
        "the only FF D9 left is the thumbnail's"
    );
    assert!(!jpeg_complete(&main[..main.len() - 2]), "no end-of-image");

    let r = Rig::new(fast());
    r.put(&work("exif.jpg"), &trailing);
    r.put(&work("cut.jpg"), &cut);
    r.put(&work("plain.webp"), &webp(120, 60));
    let _open = r.open().await;
    let ready = r.thumbs.ensure(&ws_path(&work("exif.jpg")), None, 96).await;
    let file = assert_ready_at(&r.local(), &ready, &sha256_bytes(&trailing), 96);
    assert_eq!(png::size(&std::fs::read(file).unwrap()), (96, 48));
    let icon = r.thumbs.ensure(&ws_path(&work("cut.jpg")), None, 96).await;
    assert_icon(&icon);
    // WebP is decoded too.
    let webp_state = r
        .thumbs
        .ensure(&ws_path(&work("plain.webp")), None, 96)
        .await;
    assert_eq!(webp_state.state, "ready", "{webp_state:?}");
    drop(_open);
    r.shutdown().await;
}

#[tokio::test(flavor = "multi_thread")] // spec: APP-038
async fn an_exe_named_png_gives_the_icon() {
    let mut exe = b"MZ\x90\0\x03\0\0\0\x04\0\0\0\xff\xff\0\0".to_vec();
    exe.extend_from_slice(&[0u8; 200]);
    assert_eq!(sniff(&exe), None);
    assert_eq!(ImageRenderer.render(&exe, 96), Err(RenderError::NotAnImage));
    let r = Rig::new(fast());
    r.put(&work("setup.png"), &exe);
    // A real JPEG named .png is still an image: its magic bytes say so.
    let jpg = jpeg(50, 50);
    r.put(&work("photo.png"), &jpg);
    let _open = r.open().await;
    let state = r
        .thumbs
        .ensure(&ws_path(&work("setup.png")), None, 96)
        .await;
    assert_icon(&state);
    assert_eq!(state.media_kind, "image");
    assert!(r.entries_of(&sha256_bytes(&exe)).is_empty());
    let state = r
        .thumbs
        .ensure(&ws_path(&work("photo.png")), None, 96)
        .await;
    assert_ready_at(&r.local(), &state, &sha256_bytes(&jpg), 96);
    drop(_open);
    r.shutdown().await;
}

#[tokio::test(flavor = "multi_thread")] // spec: APP-038
async fn a_panicking_decode_gives_the_icon() {
    let r = Rig::new(ThumbOptions {
        renderers: with_renderer(Arc::new(Panicking)),
        permits: 1,
        ..fast()
    });
    let a = picture(32, 32);
    let b = picture_seeded(32, 32, 9);
    r.put(&work("a.png"), &a);
    r.put(&work("b.png"), &b);
    let _open = r.open().await;
    for (name, bytes) in [("a.png", &a), ("b.png", &b)] {
        // The second one runs too: the panic released the only permit.
        let state =
            tokio::time::timeout(DEADLINE, r.thumbs.ensure(&ws_path(&work(name)), None, 96))
                .await
                .expect("answered");
        assert_icon(&state);
        assert_eq!(state.sha256.as_deref(), Some(sha256_bytes(bytes).as_str()));
    }
    drop(_open);
    r.shutdown().await;
}

#[tokio::test(flavor = "multi_thread")] // spec: APP-038
async fn concurrency_is_bounded() {
    let cores = std::thread::available_parallelism().map_or(1, |n| n.get());
    assert_eq!(
        default_permits(),
        (cores / 2).clamp(1, 4),
        "min(4, cores / 2)"
    );
    assert_eq!(ThumbOptions::default().permits, default_permits());

    let counting = Arc::new(Counting::default());
    let r = Rig::new(ThumbOptions {
        renderers: with_renderer(counting.clone()),
        permits: 2,
        ..fast()
    });
    assert_eq!(
        r.service(ThumbOptions::default()).permits(),
        default_permits()
    );
    let names: Vec<String> = (0..8u8)
        .map(|i| {
            let name = work(&format!("c{i}.png"));
            r.put(&name, &picture_seeded(48, 48, i));
            name
        })
        .collect();
    let _open = r.open().await;
    let paths: Vec<WsPath> = names.iter().map(|n| ws_path(n)).collect();
    let all = futures_util::future::join_all(paths.iter().map(|p| r.thumbs.ensure(p, None, 96)));
    let states = tokio::time::timeout(DEADLINE, all).await.expect("answered");
    for s in &states {
        assert_eq!(s.state, "ready", "{s:?}");
    }
    let most = counting.most.load(Ordering::SeqCst);
    assert!(most <= 2, "{most} renders ran at once with 2 permits");
    assert!(most >= 1);
    drop(_open);
    r.shutdown().await;
}

#[tokio::test(flavor = "multi_thread")] // spec: APP-038
async fn a_changed_file_is_filed_under_the_hash_it_was_read_with() {
    let r = Rig::new(fast());
    let old = picture(64, 64);
    let new = picture_seeded(64, 64, 200);
    let (old_sha, new_sha) = (sha256_bytes(&old), sha256_bytes(&new));
    let path = work("changed.png");
    r.put(&path, &old);
    let _open = r.open().await;
    let mut rx = listen(&r.events).await;
    // The file changes after the index read it: the caller still expects the old hash.
    r.put(&path, &new);

    let state = r.thumbs.ensure(&ws_path(&path), Some(&old_sha), 96).await;
    assert_eq!(
        state.state, "pending",
        "a differing hash answers pending: {state:?}"
    );
    assert_eq!(
        state.sha256.as_deref(),
        Some(new_sha.as_str()),
        "the hash read"
    );
    assert!(state.file.is_none());
    assert!(
        r.entries_of(&old_sha).is_empty(),
        "nothing is filed under the old hash"
    );
    assert_eq!(
        r.entries_of(&new_sha),
        [entry_name(&new_sha, "image", 2, 96)]
    );
    // The result is announced under the hash read.
    let ready = next_event(&mut rx, "ready", &new_sha).await;
    assert_eq!(ready["px"], 96, "{ready}");
    drop(_open);
    r.shutdown().await;
}

/// What [`answered_then_changed`] leaves: the rig, its renderer, the open workspace, the
/// `thumbs` events, the item's path and the hash its `pending` answer carried.
type Changed = (
    Rig,
    Arc<Gated>,
    Arc<OpenWorkspace>,
    mpsc::Receiver<String>,
    String,
    String,
);

/// An indexed item answered `pending` at 96 px with the index's hash before its job read the
/// file, whose bytes then become `new`: one decode permit, held by another file's first render
/// (which hangs until [`Gated::release`]), keeps the item's job from reading meanwhile.
async fn answered_then_changed(new: &[u8]) -> Changed {
    answered_then_changed_at("changed_late.png", new).await
}

/// [`answered_then_changed`] for the work file `name`; one the index doesn't hold is answered
/// with the hash step 1 read (its hash comes before the decode permit).
async fn answered_then_changed_at(name: &str, new: &[u8]) -> Changed {
    let gated = Arc::new(Gated::default());
    let r = Rig::new(ThumbOptions {
        renderers: with_renderer(gated.clone()),
        permits: 1,
        ..fast()
    });
    let old = picture_seeded(48, 48, 31);
    let old_sha = sha256_bytes(&old);
    let (path, blocker) = (work(name), work("blocker.png"));
    r.put(&path, &old);
    r.put(&blocker, &picture_seeded(48, 48, 32));
    let open = r.open().await;
    let rx = listen(&r.events).await;
    let held = r.thumbs.request(&[item(&blocker)], 96).await;
    assert_eq!(held[0].state, "pending", "{:?}", held[0]);
    let until = Instant::now() + DEADLINE;
    while !gated.first.load(Ordering::SeqCst) {
        assert!(Instant::now() < until, "the blocker's render never started");
        tokio::time::sleep(Duration::from_millis(5)).await;
    }
    let states = r.thumbs.request(&[item(&path)], 96).await;
    assert_eq!(states[0].state, "pending", "{:?}", states[0]);
    assert_eq!(
        states[0].sha256.as_deref(),
        Some(old_sha.as_str()),
        "the hash expected"
    );
    r.put(&path, new);
    (r, gated, open, rx, path, old_sha)
}

/// Task 11b: an item answered `pending` before its job read the file is waiting under the hash
/// it was given; the file changed meanwhile, so the event, under the hash read, also names the
/// hash that answer carried.
#[tokio::test(flavor = "multi_thread")] // spec: APP-038
async fn a_mismatch_event_names_the_hash_that_was_expected() {
    let new = picture_seeded(48, 48, 33);
    let new_sha = sha256_bytes(&new);
    let (r, gated, open, mut rx, _path, old_sha) = answered_then_changed(&new).await;
    gated.release();
    let ready = next_event(&mut rx, "ready", &new_sha).await;
    assert_eq!(ready["expected_sha256"], old_sha.as_str(), "{ready}");
    assert_eq!(ready["px"], 96, "{ready}");
    assert_eq!(
        r.entries_of(&new_sha),
        [entry_name(&new_sha, "image", 1, 96)]
    );
    assert!(r.entries_of(&old_sha).is_empty());
    drop(open);
    r.shutdown().await;
}

/// Review L-2: for a path the index doesn't hold, the waiters are given the hash step 1 read;
/// the file changes between step 1 and the decode, so the event names that hash as expected.
/// (`.git` is a folder the index never enters.)
#[tokio::test(flavor = "multi_thread")] // spec: APP-038
async fn a_mismatch_after_step_1_names_the_hash_step_1_read() {
    let new = picture_seeded(48, 48, 36);
    let new_sha = sha256_bytes(&new);
    let (r, gated, open, mut rx, path, old_sha) =
        answered_then_changed_at(".git/changed_late.png", &new).await;
    assert_eq!(
        open.index.files_of_path(&ws_path(&path)).await.unwrap(),
        None,
        "the index doesn't hold it"
    );
    gated.release();
    let ready = next_event(&mut rx, "ready", &new_sha).await;
    assert_eq!(ready["expected_sha256"], old_sha.as_str(), "{ready}");
    drop(open);
    r.shutdown().await;
}

/// Task 11b: as `a_mismatch_event_names_the_hash_that_was_expected`, for an `icon` outcome: the
/// file's new bytes aren't an image.
#[tokio::test(flavor = "multi_thread")] // spec: APP-038
async fn a_mismatch_icon_event_names_the_hash_that_was_expected() {
    let mut exe = b"MZ\x90\0\x03\0\0\0\x04\0\0\0\xff\xff\0\0".to_vec();
    exe.extend_from_slice(&[0u8; 200]);
    let new_sha = sha256_bytes(&exe);
    let (r, gated, open, mut rx, _path, old_sha) = answered_then_changed(&exe).await;
    gated.release();
    let icon = next_event(&mut rx, "icon", &new_sha).await;
    assert_eq!(icon["expected_sha256"], old_sha.as_str(), "{icon}");
    assert_eq!(icon["media_kind"], "image", "{icon}");
    drop(open);
    r.shutdown().await;
}

/// Task 11b: an ordinary `pending` → `ready` event carries no `expected_sha256` at all.
#[tokio::test(flavor = "multi_thread")] // spec: APP-038
async fn an_event_without_a_mismatch_has_no_expected_hash() {
    let r = Rig::new(ThumbOptions {
        slow: Some(Duration::from_millis(300)),
        ..fast()
    });
    let bytes = picture(64, 32);
    let sha = sha256_bytes(&bytes);
    let path = work("plain.png");
    r.put(&path, &bytes);
    let open = r.open().await;
    let mut rx = listen(&r.events).await;
    let states = r.thumbs.request(&[item(&path)], 96).await;
    assert_eq!(states[0].state, "pending", "{:?}", states[0]);
    let ready = next_event(&mut rx, "ready", &sha).await;
    assert!(ready.get("expected_sha256").is_none(), "{ready}");
    drop(open);
    r.shutdown().await;
}

/// Task 11b: what a client asking again after a mismatch event gets, without a new render.
/// Before the index's re-check (the stale hash still expected), the job finds the cache entry
/// of the hash read: `pending` under that hash, and a matching event. After the re-check,
/// `ready` at once.
#[tokio::test(flavor = "multi_thread")] // spec: APP-038
async fn asking_again_after_a_mismatch_answers_the_new_hash() {
    let new = picture_seeded(48, 48, 35);
    let new_sha = sha256_bytes(&new);
    let (r, gated, open, mut rx, path, old_sha) = answered_then_changed(&new).await;
    gated.release();
    let first = next_event(&mut rx, "ready", &new_sha).await;
    assert_eq!(first["expected_sha256"], old_sha.as_str(), "{first}");
    let renders = gated.renders.load(Ordering::SeqCst);

    // Before the re-check: the old hash is still the one expected.
    let state = r.thumbs.ensure(&ws_path(&path), Some(&old_sha), 96).await;
    assert_eq!(state.state, "pending", "{state:?}");
    assert_eq!(state.sha256.as_deref(), Some(new_sha.as_str()), "{state:?}");
    let again = next_event(&mut rx, "ready", &new_sha).await;
    assert_eq!(again["expected_sha256"], old_sha.as_str(), "{again}");
    assert_eq!(again["file"], first["file"], "{again}");

    // After the re-check: the index holds the hash read, and the entry is a hit.
    let until = Instant::now() + DEADLINE;
    loop {
        let row = open.index.files_of_path(&ws_path(&path)).await.unwrap();
        if row.and_then(|row| row.sha256).as_deref() == Some(new_sha.as_str()) {
            break;
        }
        assert!(
            Instant::now() < until,
            "the index never re-checked the file"
        );
        tokio::time::sleep(Duration::from_millis(20)).await;
    }
    let states = r.thumbs.request(&[item(&path)], 96).await;
    assert_ready_at(&r.local(), &states[0], &new_sha, 96);
    assert_eq!(
        gated.renders.load(Ordering::SeqCst),
        renders,
        "no new render"
    );
    drop(open);
    r.shutdown().await;
}

/// An expected hash comes from a manifest, a workspace file anyone can edit: one that isn't 64
/// hex digits never becomes part of a cache path (no traversal out of `thumbs\`, no panic on a
/// multi-byte first character); the file is hashed on demand instead. An upper-case one is
/// the same hash.
#[tokio::test(flavor = "multi_thread")] // spec: APP-038
async fn a_malformed_expected_hash_is_hashed_on_demand() {
    let r = Rig::new(fast());
    let bytes = picture(32, 32);
    let sha = sha256_bytes(&bytes);
    let path = ws_path(&work("m.png"));
    r.put(path.as_str(), &bytes);
    let _open = r.open().await;
    for bad in [r"..\..\x", "../x", "€€", "", "zz", &"g".repeat(64)] {
        let state = r.thumbs.ensure(&path, Some(bad), 96).await;
        assert_ready_at(&r.local(), &state, &sha, 96);
    }
    let upper = r.thumbs.ensure(&path, Some(&sha.to_uppercase()), 96).await;
    assert_ready_at(&r.local(), &upper, &sha, 96);
    drop(_open);
    r.shutdown().await;
}

/// Fix round 1, I1: each item is answered with its own path, never with the path of an item
/// whose render it shares; two paths with the same bytes in one request.
#[tokio::test(flavor = "multi_thread")] // spec: APP-038, CORE-168
async fn duplicate_bytes_in_one_request_answer_each_item_with_its_own_path() {
    let r = Rig::new(ThumbOptions {
        inline_wait: DEADLINE,
        ..ThumbOptions::default()
    });
    let bytes = picture(64, 48);
    let sha = sha256_bytes(&bytes);
    let paths = [work("dup_a.png"), work("dup_b.png")];
    for p in &paths {
        r.put(p, &bytes);
    }
    let _open = r.open().await;
    let items: Vec<ThumbItem> = paths.iter().map(|p| item(p)).collect();
    let states = r.thumbs.request(&items, 256).await;
    for (path, state) in paths.iter().zip(&states) {
        assert_eq!(
            &state.path, path,
            "each item echoes its own path: {state:?}"
        );
        assert_ready_at(&r.local(), state, &sha, 256);
    }
    drop(_open);
    r.shutdown().await;
}

/// Fix round 1, I1: `a` was changed (its caller still expects `x`); `b` really holds `x`. Asked
/// together, `a` answers `pending` with its new hash and `b` is `ready` under `x`, each under
/// its own path.
#[tokio::test(flavor = "multi_thread")] // spec: APP-038
async fn a_stale_hash_equal_to_another_files_bytes_does_not_leak_between_items() {
    let r = Rig::new(ThumbOptions {
        slow: Some(Duration::from_millis(300)),
        ..fast()
    });
    let x = picture_seeded(40, 40, 11);
    let y = picture_seeded(40, 40, 12);
    let (sha_x, sha_y) = (sha256_bytes(&x), sha256_bytes(&y));
    let (a, b) = (ws_path(&work("stale_a.png")), ws_path(&work("holds_x.png")));
    r.put(a.as_str(), &x);
    r.put(b.as_str(), &x);
    let _open = r.open().await;
    r.put(a.as_str(), &y);
    let (sa, sb) = tokio::join!(
        r.thumbs.ensure(&a, Some(&sha_x), 96),
        r.thumbs.ensure(&b, Some(&sha_x), 96)
    );
    assert_eq!(sa.path, a.as_str(), "{sa:?}");
    assert_eq!(sa.state, "pending", "{sa:?}");
    assert_eq!(sa.sha256.as_deref(), Some(sha_y.as_str()), "{sa:?}");
    assert_eq!(sb.path, b.as_str(), "{sb:?}");
    assert_ready_at(&r.local(), &sb, &sha_x, 96);
    drop(_open);
    r.shutdown().await;
}

/// Fix round 1, I1 and ruling 2: the default workspace switches while a render of the same
/// path in the old one runs; the new workspace's item is answered from its own bytes and
/// cache.
#[tokio::test(flavor = "multi_thread")] // spec: APP-038, ARCH-097
async fn a_default_switch_during_a_render_answers_from_the_new_workspace() {
    let r = Rig::new(ThumbOptions {
        slow: Some(Duration::from_millis(500)),
        ..fast()
    });
    let first = picture_seeded(50, 50, 21);
    let second = picture_seeded(50, 50, 22);
    let path = work("switch.png");
    r.put(&path, &first);
    let _open = r.open().await;
    let other = r.env.copy_fixture_workspace("other");
    write_file(
        &path.split('/').fold(other.clone(), |p, c| p.join(c)),
        &second,
    );
    let thumbs = r.thumbs.clone();
    let wp = ws_path(&path);
    let old = tokio::spawn(async move { thumbs.ensure(&wp, None, 96).await });
    tokio::time::sleep(Duration::from_millis(100)).await;
    r.env.register_workspace(&other, true);
    r.hub.refresh_default();
    let other_local = r.env.workspace_local_dir(&other);
    let state = r.thumbs.ensure(&ws_path(&path), None, 96).await;
    assert_ready_at(&other_local, &state, &sha256_bytes(&second), 96);
    let old = old.await.unwrap();
    assert_ready_at(&r.local(), &old, &sha256_bytes(&first), 96);
    drop(_open);
    r.shutdown().await;
}

/// Fix round 1, I2: a file the index doesn't hold is hashed before its decode waits, so its
/// `pending` answer carries the hash its `thumbs` event names. (`.git` is a folder the index
/// never enters.)
#[tokio::test(flavor = "multi_thread")] // spec: APP-038
async fn an_unindexed_pending_item_carries_the_hash_its_event_names() {
    let r = Rig::new(ThumbOptions {
        slow: Some(Duration::from_millis(400)),
        ..fast()
    });
    let bytes = picture(60, 30);
    let sha = sha256_bytes(&bytes);
    let path = work(".git/fresh.png");
    r.put(&path, &bytes);
    let open = r.open().await;
    assert_eq!(
        open.index.files_of_path(&ws_path(&path)).await.unwrap(),
        None
    );
    let mut rx = listen(&r.events).await;
    let states = r.thumbs.request(&[item(&path)], 96).await;
    assert_eq!(states[0].state, "pending", "{:?}", states[0]);
    assert_eq!(
        states[0].sha256.as_deref(),
        Some(sha.as_str()),
        "{:?}",
        states[0]
    );
    let ready = next_event(&mut rx, "ready", &sha).await;
    assert_eq!(ready["sha256"], sha.as_str());
    drop(open);
    r.shutdown().await;
}

/// Fix round 1, I3: the size guard comes before any buffer. A file over 256 MiB is only
/// hashed, in fixed chunks; one of exactly 256 MiB is read into one buffer of its size plus
/// one byte, never a doubled one. The probe watches every thread while `ensure` runs. The
/// files are made with `set_len` (no data written) and go with the test's folder.
#[tokio::test(flavor = "multi_thread")] // spec: APP-038
#[allow(clippy::disallowed_methods)] // makes the large files
async fn the_size_guard_comes_before_any_buffer() {
    const MIB: u64 = 1024 * 1024;
    let r = Rig::new(fast());
    for (name, len) in [("over.png", 300 * MIB), ("at.png", 256 * MIB)] {
        let file = work(name).split('/').fold(r.ws.clone(), |p, c| p.join(c));
        std::fs::create_dir_all(file.parent().unwrap()).unwrap();
        let f = std::fs::File::create(&file).unwrap();
        // A PNG signature, then zeros: no header to read, so nothing is decoded.
        use std::io::Write as _;
        (&f).write_all(b"\x89PNG\r\n\x1a\n").unwrap();
        f.set_len(len).unwrap();
    }
    let _open = r.open().await;
    let (over, largest) =
        largest_allocation_anywhere(r.thumbs.ensure(&ws_path(&work("over.png")), None, 96)).await;
    assert_icon(&over);
    assert_eq!(over.sha256, None, "never hashed: {over:?}");
    assert!(
        largest < MIB as usize,
        "{largest} bytes for a file over the limit"
    );
    let (at, largest) =
        largest_allocation_anywhere(r.thumbs.ensure(&ws_path(&work("at.png")), None, 96)).await;
    assert_icon(&at);
    assert!(
        largest <= (256 * MIB + 1) as usize,
        "{largest} bytes for a file of exactly 256 MiB"
    );
    drop(_open);
    r.shutdown().await;
}

/// Fix round 1, M1: decodes that passed their deadline still hold their memory until their
/// thread ends, so new decodes wait while running plus abandoned ones reach twice the
/// permits. Audit fix round 1, M-1: they wait only up to their own deadline, then answer
/// `icon`; once capacity returns, the next ask renders.
#[tokio::test(flavor = "multi_thread")] // spec: APP-038
async fn abandoned_decodes_are_capped_at_twice_the_permits() {
    let hang = Arc::new(HangAll::default());
    let r = Rig::new(ThumbOptions {
        renderers: with_renderer(hang.clone()),
        permits: 1,
        deadline: Duration::from_millis(300),
        ..fast()
    });
    // Released however the test ends, so no thread stays hung.
    struct Release(Arc<HangAll>);
    impl Drop for Release {
        fn drop(&mut self) {
            self.0.release();
        }
    }
    let _release = Release(hang.clone());
    // Known hashes, so no item waits on a hash: each goes straight to its decode slots.
    let files: Vec<(WsPath, String)> = (0..4u8)
        .map(|i| {
            let name = work(&format!("h{i}.png"));
            let bytes = picture_seeded(24, 24, 100 + i);
            r.put(&name, &bytes);
            (ws_path(&name), sha256_bytes(&bytes))
        })
        .collect();
    let _open = r.open().await;
    // One after another: the first two take the 2 x 1 capacity slots and hang past their
    // deadline; the third finds no slot within its deadline. Each answers `icon` in time.
    for (path, sha) in &files[..3] {
        let state =
            tokio::time::timeout(Duration::from_secs(5), r.thumbs.ensure(path, Some(sha), 96))
                .await
                .expect("answered within its deadline");
        assert_icon(&state);
        assert_eq!(state.sha256.as_deref(), Some(sha.as_str()));
    }
    assert_eq!(hang.started.load(Ordering::SeqCst), 2, "2 x 1 permit");
    hang.release();
    // Once the hung threads end, capacity is back: the next ask renders.
    let until = Instant::now() + DEADLINE;
    while hang.now.load(Ordering::SeqCst) > 0 {
        assert!(Instant::now() < until, "the hung renders never ended");
        tokio::time::sleep(Duration::from_millis(10)).await;
    }
    tokio::time::sleep(Duration::from_millis(200)).await;
    let (path, sha) = &files[3];
    let state = tokio::time::timeout(DEADLINE, r.thumbs.ensure(path, Some(sha), 96))
        .await
        .unwrap();
    assert_eq!(state.state, "ready", "{state:?}");
    assert!(hang.most.load(Ordering::SeqCst) <= 2);
    drop(_open);
    r.shutdown().await;
}

/// Fix round 1, M2: a cache name that isn't a plain file (a junction planted there) is a miss:
/// never served, never written through; the write is refused and the item gets the icon.
#[tokio::test(flavor = "multi_thread")] // spec: APP-038, ARCH-112
#[allow(clippy::disallowed_methods)] // makes the junction and its target
async fn a_junction_at_a_cache_entry_is_a_miss() {
    let r = Rig::new(fast());
    let bytes = picture(32, 32);
    let sha = sha256_bytes(&bytes);
    let path = ws_path(&work("j.png"));
    r.put(path.as_str(), &bytes);
    let outside = r.env.root().join("outside");
    std::fs::create_dir_all(&outside).unwrap();
    let entry = r
        .local()
        .join("thumbs")
        .join(&sha[..2])
        .join(entry_name(&sha, "image", 2, 96));
    std::fs::create_dir_all(entry.parent().unwrap()).unwrap();
    lil_platform::fs::create_junction(&entry, &outside).unwrap();
    let _open = r.open().await;
    for expected in [Some(sha.as_str()), None] {
        let state = r.thumbs.ensure(&path, expected, 96).await;
        assert_icon(&state);
        assert_eq!(state.sha256.as_deref(), Some(sha.as_str()));
    }
    assert_eq!(
        std::fs::read_dir(&outside).unwrap().count(),
        0,
        "nothing written through"
    );
    std::fs::remove_dir(&entry).unwrap();
    drop(_open);
    r.shutdown().await;
}

/// Fix round 1, M3: a cache hit counts as a touch, so an entry written 8 days ago and used
/// today survives clean-up even when nothing live holds its hash.
#[tokio::test(flavor = "multi_thread")] // spec: APP-038
async fn a_cache_hit_counts_as_a_touch() {
    let r = Rig::new(fast());
    let bytes = picture(36, 36);
    let sha = sha256_bytes(&bytes);
    let path = ws_path(&work("touched.png"));
    r.put(path.as_str(), &bytes);
    let _open = r.open().await;
    let made = r.thumbs.ensure(&path, None, 96).await;
    let file = assert_ready_at(&r.local(), &made, &sha, 96);
    age(&file, &r.clock, 8 * DAY);
    let hit = r.thumbs.ensure(&path, Some(&sha), 96).await;
    assert_ready_at(&r.local(), &hit, &sha, 96);
    assert_eq!(r.thumbs.clean_up(&|_| false, true).await, 0);
    assert!(file.exists(), "used today");
    drop(_open);
    r.shutdown().await;
}

/// Fix round 1, M4: with no default workspace at start, clean-up's first pass runs once one
/// becomes the default and its index has finished its first reconcile; the next pass waits 24 h
/// on the core's clock (the fake one here), not on tokio's.
#[tokio::test(flavor = "multi_thread")] // spec: APP-038
async fn clean_up_runs_after_the_default_appears_and_daily_on_the_core_clock() {
    let r = Rig::with(fast(), false);
    let stop = tokio_util::sync::CancellationToken::new();
    r.thumbs.spawn_clean_up(stop.clone());
    let local = r.local();
    let first = plant(&local, &r.clock, &sha256_bytes(b"first"), 8 * DAY);
    tokio::time::sleep(Duration::from_millis(300)).await;
    assert!(first.exists(), "no default workspace: no pass");
    r.make_default();
    let until = Instant::now() + DEADLINE;
    while first.exists() {
        assert!(
            Instant::now() < until,
            "no first pass after the default appeared"
        );
        tokio::time::sleep(Duration::from_millis(50)).await;
    }
    let second = plant(&local, &r.clock, &sha256_bytes(b"second"), 8 * DAY);
    tokio::time::sleep(Duration::from_millis(1500)).await;
    assert!(
        second.exists(),
        "the next pass waits 24 h on the core's clock"
    );
    r.clock.advance(DAY);
    let until = Instant::now() + DEADLINE;
    while second.exists() {
        assert!(
            Instant::now() < until,
            "no pass 24 h later on the core's clock"
        );
        tokio::time::sleep(Duration::from_millis(50)).await;
    }
    stop.cancel();
    r.shutdown().await;
}

/// The real probe, but it counts each file's opens to read, and an open of a file whose name
/// is held ([`TestProbe::hold`]) blocks until [`TestProbe::release`]: a read that stalls (a
/// dying disk, a network volume) or a file that goes away while its open waits.
#[derive(Debug, Default)]
struct TestProbe {
    held: Mutex<HashSet<String>>,
    released: Condvar,
    opens: Mutex<BTreeMap<String, usize>>,
}

impl TestProbe {
    fn hold(&self, name: &str) {
        self.held.lock().unwrap().insert(name.to_string());
    }

    fn release(&self) {
        self.held.lock().unwrap().clear();
        self.released.notify_all();
    }

    /// How many times a file named `name` was opened to read.
    fn opens_of(&self, name: &str) -> usize {
        self.opens.lock().unwrap().get(name).copied().unwrap_or(0)
    }
}

impl Probe for TestProbe {
    fn identity(&self, path: &Path) -> std::io::Result<FileIdentity> {
        SystemProbe.identity(path)
    }
    fn volume_info(&self, path: &Path) -> std::io::Result<VolumeInfo> {
        SystemProbe.volume_info(path)
    }
    fn open_read(&self, path: &Path) -> std::io::Result<std::fs::File> {
        let name = path
            .file_name()
            .map(|n| n.to_string_lossy().into_owned())
            .unwrap_or_default();
        *self.opens.lock().unwrap().entry(name.clone()).or_default() += 1;
        let mut held = self.held.lock().unwrap();
        while held.contains(&name) {
            held = self.released.wait(held).unwrap();
        }
        drop(held);
        SystemProbe.open_read(path)
    }
}

/// Releases `probe` however the test ends, so no thread stays blocked.
struct ReleaseProbe(Arc<TestProbe>);

impl Drop for ReleaseProbe {
    fn drop(&mut self) {
        self.0.release();
    }
}

/// Fix round 2, N1 part 1: without a known hash, only what can become a thumbnail is hashed. An
/// icon-only kind (a big video) and an image over 256 MiB answer `icon` at once with
/// `sha256: null`, never `pending` on a hash. (`.git` is a folder the index never enters; the
/// large files are made with `set_len` and removed at the end.)
#[tokio::test(flavor = "multi_thread")] // spec: APP-038
#[allow(clippy::disallowed_methods)] // makes and removes the large files
async fn unindexed_icon_kinds_and_oversized_images_answer_icon_without_hashing() {
    const MIB: u64 = 1024 * 1024;
    let r = Rig::new(fast());
    let big = [
        (work(".git/clip.mp4"), 300 * MIB),
        (work(".git/huge.png"), 300 * MIB),
    ];
    for (rel, len) in &big {
        let file = rel.split('/').fold(r.ws.clone(), |p, c| p.join(c));
        std::fs::create_dir_all(file.parent().unwrap()).unwrap();
        let f = std::fs::File::create(&file).unwrap();
        use std::io::Write as _;
        (&f).write_all(b"\x89PNG\r\n\x1a\n").unwrap();
        f.set_len(*len).unwrap();
    }
    r.put(&work(".git/notes.txt"), b"notes");
    let _open = r.open().await;
    let paths = [big[0].0.clone(), big[1].0.clone(), work(".git/notes.txt")];
    let items: Vec<ThumbItem> = paths.iter().map(|p| item(p)).collect();
    let states = r.thumbs.request(&items, 96).await;
    for state in &states {
        assert_icon(state);
        assert_eq!(state.sha256, None, "not hashed: {state:?}");
    }
    assert_eq!(states[0].media_kind, "video");
    assert_eq!(states[1].media_kind, "image");
    for (rel, _) in &big {
        std::fs::remove_file(rel.split('/').fold(r.ws.clone(), |p, c| p.join(c))).unwrap();
    }
    drop(_open);
    r.shutdown().await;
}

/// Fix round 2, N1 part 3: hashing has the decode deadline too. A hash whose read stalls
/// answers `icon` with `sha256: null` after the deadline, and the request is free; the next
/// request is answered meanwhile.
#[tokio::test(flavor = "multi_thread")] // spec: APP-038
async fn a_hung_hash_answers_icon_after_its_deadline_and_frees_the_request() {
    let probe = Arc::new(TestProbe::default());
    probe.hold("hung.png");
    let _release = ReleaseProbe(probe.clone());
    let r = Rig::with_probe(
        ThumbOptions {
            deadline: Duration::from_millis(300),
            ..fast()
        },
        true,
        probe.clone(),
    );
    let ok = picture(20, 20);
    r.put(&work(".git/hung.png"), &picture(20, 20));
    r.put(&work(".git/ok.png"), &ok);
    let _open = r.open().await;
    let states = tokio::time::timeout(
        Duration::from_secs(10),
        r.thumbs.request(&[item(&work(".git/hung.png"))], 96),
    )
    .await
    .expect("the hash's deadline frees the request");
    assert_icon(&states[0]);
    assert_eq!(states[0].sha256, None, "couldn't be hashed");
    let state = tokio::time::timeout(
        Duration::from_secs(10),
        r.thumbs.ensure(&ws_path(&work(".git/ok.png")), None, 96),
    )
    .await
    .expect("another item is answered meanwhile");
    assert_ready_at(&r.local(), &state, &sha256_bytes(&ok), 96);
    probe.release();
    drop(_open);
    r.shutdown().await;
}

/// Audit fix round 1, M-1: reads that never end fill every hash slot (2 x 1 permit here);
/// a later request still answers within its own deadline instead of waiting for a slot.
#[tokio::test(flavor = "multi_thread")] // spec: APP-038
async fn stuck_reads_filling_every_slot_never_hold_a_later_request() {
    let probe = Arc::new(TestProbe::default());
    probe.hold("hung_a.png");
    probe.hold("hung_b.png");
    let _release = ReleaseProbe(probe.clone());
    let r = Rig::with_probe(
        ThumbOptions {
            permits: 1,
            deadline: Duration::from_millis(300),
            ..fast()
        },
        true,
        probe.clone(),
    );
    for name in ["hung_a.png", "hung_b.png", "ok.png"] {
        r.put(&work(&format!(".git/{name}")), &picture(20, 20));
    }
    let _open = r.open().await;
    for name in ["hung_a.png", "hung_b.png", "ok.png"] {
        let states = tokio::time::timeout(
            Duration::from_secs(3),
            r.thumbs
                .request(&[item(&work(&format!(".git/{name}")))], 96),
        )
        .await
        .unwrap_or_else(|_| panic!("{name}: no answer within its deadline"));
        assert_icon(&states[0]);
        assert_eq!(states[0].sha256, None, "{name}: not hashed");
    }
    probe.release();
    drop(_open);
    r.shutdown().await;
}

/// Audit fix round 1, M-2: an indexed image over 256 MiB answers `icon` at once with the index's
/// hash, by its metadata: it is never opened to read, however often it is asked for.
#[tokio::test(flavor = "multi_thread")] // spec: APP-038
#[allow(clippy::disallowed_methods)] // makes and removes the large file
async fn an_indexed_image_over_256_mib_is_never_opened() {
    let probe = Arc::new(TestProbe::default());
    let r = Rig::with_probe(fast(), true, probe.clone());
    let file = work("big.png")
        .split('/')
        .fold(r.ws.clone(), |p, c| p.join(c));
    std::fs::create_dir_all(file.parent().unwrap()).unwrap();
    {
        let f = std::fs::File::create(&file).unwrap();
        use std::io::Write as _;
        (&f).write_all(b"\x89PNG\r\n\x1a\n").unwrap();
        f.set_len(300 * 1024 * 1024).unwrap();
    }
    let open = r.open().await;
    let indexed = open
        .index
        .files_of_path(&ws_path(&work("big.png")))
        .await
        .unwrap()
        .and_then(|row| row.sha256)
        .expect("the index holds it");
    let before = probe.opens_of("big.png");
    for _ in 0..2 {
        let states = r.thumbs.request(&[item(&work("big.png"))], 96).await;
        assert_icon(&states[0]);
        assert_eq!(states[0].sha256.as_deref(), Some(indexed.as_str()));
        let state = r
            .thumbs
            .ensure(&ws_path(&work("big.png")), Some(&indexed), 96)
            .await;
        assert_icon(&state);
    }
    assert_eq!(probe.opens_of("big.png"), before, "never opened to read");
    drop(open);
    std::fs::remove_file(&file).unwrap();
    r.shutdown().await;
}

/// Audit fix round 1, M-3: an item answered `pending` with its hash whose file then can't be
/// read (deleted while its open waited) is announced under that hash, so the app can match it.
#[tokio::test(flavor = "multi_thread")] // spec: APP-038
#[allow(clippy::disallowed_methods)] // deletes the file as an outside program would
async fn a_pending_items_unreadable_file_is_announced_under_its_hash() {
    let probe = Arc::new(TestProbe::default());
    let _release = ReleaseProbe(probe.clone());
    let r = Rig::with_probe(fast(), true, probe.clone());
    let bytes = picture(30, 30);
    let sha = sha256_bytes(&bytes);
    r.put(&work("gone.png"), &bytes);
    let open = r.open().await;
    let mut rx = listen(&r.events).await;
    let before = probe.opens_of("gone.png");
    probe.hold("gone.png");
    let states = r.thumbs.request(&[item(&work("gone.png"))], 96).await;
    assert_eq!(states[0].state, "pending", "{:?}", states[0]);
    assert_eq!(states[0].sha256.as_deref(), Some(sha.as_str()));
    let until = Instant::now() + DEADLINE;
    while probe.opens_of("gone.png") == before {
        assert!(Instant::now() < until, "the render never opened the file");
        tokio::time::sleep(Duration::from_millis(10)).await;
    }
    std::fs::remove_file(
        work("gone.png")
            .split('/')
            .fold(r.ws.clone(), |p, c| p.join(c)),
    )
    .unwrap();
    probe.release();
    let event = next_event(&mut rx, "icon", &sha).await;
    assert_eq!(event["media_kind"], "image", "{event}");
    drop(open);
    r.shutdown().await;
}

/// Audit fix round 1, M-4: a render abandoned at its deadline stops at its next check (here
/// its slow wait), so dropping the runtime, as the core's `main` does at shutdown, doesn't wait
/// for it.
#[test] // spec: APP-038, ARCH-021
fn shutdown_does_not_wait_for_an_abandoned_render() {
    let rt = tokio::runtime::Builder::new_multi_thread()
        .enable_all()
        .build()
        .unwrap();
    let r = Rig::new(ThumbOptions {
        slow: Some(Duration::from_secs(8)),
        deadline: Duration::from_millis(100),
        ..fast()
    });
    let path = work("slow.png");
    r.put(&path, &picture(24, 24));
    let Rig {
        env,
        states,
        hub,
        thumbs,
        ..
    } = rt.block_on(async {
        let _open = r.open().await;
        let state = r.thumbs.ensure(&ws_path(&path), None, 96).await;
        assert_icon(&state);
        drop(_open);
        r.hub.close_all().await;
        r
    });
    drop(thumbs);
    let start = Instant::now();
    drop(rt);
    let took = start.elapsed();
    states.close();
    drop((hub, states));
    assert!(
        took < Duration::from_secs(3),
        "the runtime's drop waited {took:?}"
    );
    if let Err(left) = env.close() {
        panic!("the test's folder was left behind: {left:?}");
    }
}

/// Audit fix round 1, L-4: the first clean-up pass waits for the first reconcile without
/// holding the workspace open (a switch could not close it meanwhile).
#[tokio::test(flavor = "multi_thread")] // spec: APP-038
async fn the_first_clean_up_pass_does_not_hold_the_workspace_open() {
    let probe = Arc::new(TestProbe::default());
    // The first reconcile hashes this file, and its open waits: the reconcile doesn't finish.
    probe.hold("slow_index.png");
    let _release = ReleaseProbe(probe.clone());
    let r = Rig::with_probe(fast(), true, probe.clone());
    r.put(&work("slow_index.png"), &picture(8, 8));
    let open = r.hub.open(&ws_ref(&r.ws)).await.unwrap();
    let baseline = Arc::strong_count(&open);
    let thumbs = r.thumbs.clone();
    let pass = tokio::spawn(async move { thumbs.clean_up_pass().await });
    tokio::time::sleep(Duration::from_millis(500)).await;
    assert!(
        !pass.is_finished(),
        "the pass waits for the first reconcile"
    );
    assert_eq!(
        Arc::strong_count(&open),
        baseline,
        "the waiting pass holds no reference to the workspace"
    );
    probe.release();
    tokio::time::timeout(DEADLINE, pass).await.unwrap().unwrap();
    drop(open);
    r.shutdown().await;
}

/// `image@1`, each render taking 80 ms first: a healthy but slow decoder.
struct Slow80;

impl Renderer for Slow80 {
    fn id(&self) -> &'static str {
        "image"
    }
    fn version(&self) -> u32 {
        1
    }
    fn renders(&self, kind: MediaKind) -> bool {
        kind == MediaKind::Image
    }
    fn render(&self, bytes: &[u8], px: u32) -> Result<Vec<u8>, RenderError> {
        std::thread::sleep(Duration::from_millis(80));
        ImageRenderer.render(bytes, px)
    }
}

/// Ten valid images asked at once queue for one permit, with 80 ms renders, and every one comes
/// back `ready`: no slot is held by a stuck thread. That an item waits as long as slots keep
/// coming back, also past its deadline, is shown on a paused clock by the slots' own test in
/// `service.rs`; the deadline here is one no healthy machine reaches.
#[tokio::test(flavor = "multi_thread")] // spec: APP-038
async fn slots_held_by_healthy_renders_never_turn_an_item_into_an_icon() {
    let r = Rig::new(ThumbOptions {
        renderers: with_renderer(Arc::new(Slow80)),
        permits: 1,
        deadline: DEADLINE,
        ..fast()
    });
    let files: Vec<(WsPath, String)> = (0..10u8)
        .map(|i| {
            let name = work(&format!("q{i}.png"));
            let bytes = picture_seeded(40, 40, 50 + i);
            r.put(&name, &bytes);
            (ws_path(&name), sha256_bytes(&bytes))
        })
        .collect();
    let _open = r.open().await;
    let all =
        futures_util::future::join_all(files.iter().map(|(p, _)| r.thumbs.ensure(p, None, 96)));
    let states = tokio::time::timeout(DEADLINE, all).await.expect("answered");
    for ((_, sha), state) in files.iter().zip(&states) {
        assert_ready_at(&r.local(), state, sha, 96);
    }
    drop(_open);
    r.shutdown().await;
}

#[tokio::test(flavor = "multi_thread")] // spec: APP-038
async fn a_hung_decode_answers_icon_after_its_deadline_and_frees_its_permit() {
    let gated = Arc::new(Gated::default());
    let r = Rig::new(ThumbOptions {
        renderers: with_renderer(gated.clone()),
        permits: 1,
        // The healthy item has to be done within it too, on a busy machine as well.
        deadline: Duration::from_secs(2),
        ..fast()
    });
    let hung = picture(40, 40);
    let next = picture_seeded(40, 40, 3);
    r.put(&work("hung.png"), &hung);
    r.put(&work("next.png"), &next);
    let _open = r.open().await;

    let state = tokio::time::timeout(
        DEADLINE,
        r.thumbs.ensure(&ws_path(&work("hung.png")), None, 96),
    )
    .await
    .expect("the deadline answers");
    assert_icon(&state);
    // The only permit is free again while the hung thread still runs.
    let state = tokio::time::timeout(
        DEADLINE,
        r.thumbs.ensure(&ws_path(&work("next.png")), None, 96),
    )
    .await
    .expect("the permit was released");
    assert_ready_at(&r.local(), &state, &sha256_bytes(&next), 96);
    // Once the hung render finishes, its result is discarded: nothing is filed for it.
    gated.release();
    let until = Instant::now() + DEADLINE;
    while !gated.hung_done.load(Ordering::SeqCst) {
        assert!(Instant::now() < until, "the hung render never finished");
        tokio::time::sleep(Duration::from_millis(20)).await;
    }
    tokio::time::sleep(Duration::from_millis(200)).await;
    assert!(r.entries_of(&sha256_bytes(&hung)).is_empty());
    drop(_open);
    r.shutdown().await;
}

#[tokio::test(flavor = "multi_thread")] // spec: APP-038
async fn inbox_and_unindexed_paths_get_their_hash() {
    let r = Rig::new(ThumbOptions {
        inline_wait: DEADLINE,
        ..ThumbOptions::default()
    });
    let _open = r.open().await;
    let inbox = picture(80, 40);
    let late = picture_seeded(80, 40, 1);
    let fresh = picture_seeded(80, 40, 2);
    let inbox_path = "inbox/in_0123456789abcdef/out.png";
    r.put(inbox_path, &inbox);
    r.put(&work("late.png"), &late);
    r.put(&work("fresh.png"), &fresh);

    // The inbox passes the hash from its inbox.json.
    let state = r
        .thumbs
        .ensure(&ws_path(inbox_path), Some(&sha256_bytes(&inbox)), 96)
        .await;
    assert_ready_at(&r.local(), &state, &sha256_bytes(&inbox), 96);
    // A path the caller knows no hash for is hashed on demand.
    let state = r.thumbs.ensure(&ws_path(&work("late.png")), None, 96).await;
    assert_ready_at(&r.local(), &state, &sha256_bytes(&late), 96);
    // So is one a request names before the index holds it.
    let states = r.thumbs.request(&[item(&work("fresh.png"))], 96).await;
    assert_ready_at(&r.local(), &states[0], &sha256_bytes(&fresh), 96);
    drop(_open);
    r.shutdown().await;
}

#[tokio::test(flavor = "multi_thread")] // spec: APP-038
async fn clean_up_removes_hashes_the_index_no_longer_holds_and_keeps_inbox_ones() {
    let r = Rig::new(fast());
    let indexed = picture(30, 30);
    r.put(&work("kept.png"), &indexed);
    let open = r.open().await;
    let live = sha256_bytes(&indexed);
    assert!(open.index.file_hashes().await.unwrap().contains(&live));
    let gone = sha256_bytes(b"a file the index no longer holds");
    let inboxed = sha256_bytes(b"an inbox entry's file");
    let local = r.local();
    let old = KEEP_UNTOUCHED + DAY;
    let kept = plant(&local, &r.clock, &live, old);
    let removed = plant(&local, &r.clock, &gone, old);
    let inbox = plant(&local, &r.clock, &inboxed, old);
    // Something that isn't an entry is never touched.
    let other = local.join("thumbs").join(&gone[..2]).join("notes.txt");
    write_file(&other, b"not an entry");
    age(&other, &r.clock, old);
    let hashes = inboxed.clone();
    let source: LiveSource = Arc::new(move |_open| {
        let hashes = hashes.clone();
        Box::pin(async move { HashSet::from([hashes]) })
    });
    r.thumbs.add_live_source(source);
    drop(open);

    assert_eq!(r.thumbs.clean_up_pass().await, Some(1));
    assert!(kept.exists(), "the index holds its hash");
    assert!(inbox.exists(), "an inbox entry holds its hash");
    assert!(!removed.exists(), "nothing holds its hash");
    assert!(other.exists());
    r.shutdown().await;
}

#[tokio::test(flavor = "multi_thread")] // spec: APP-038, CORE-179
async fn the_inbox_entries_hashes_keep_their_cache_entries() {
    // The inbox's own live source: an entry's recorded hash keeps its cache entry, even with
    // the entry's file gone.
    let r = Rig::new(fast());
    let inboxed = sha256_bytes(b"an inbox entry's file, since removed");
    let record = serde_json::json!({
        "import_id": "in_00000000000000b1", "source": "comfyui_output", "name": "a.png",
        "original": "C:\\comfy\\output\\a.png", "untrusted": true, "sha256": inboxed,
        "size": 36, "detected_utc": "2027-01-15T08:00:00Z", "media_kind": "image",
        "metadata_state": "none", "state": "new", "state_utc": "2027-01-15T08:00:00Z",
    });
    r.put(
        "inbox/in_00000000000000b1/inbox.json",
        serde_json::to_string_pretty(&record).unwrap().as_bytes(),
    );
    let local = r.local();
    let old = KEEP_UNTOUCHED + DAY;
    let inbox = plant(&local, &r.clock, &inboxed, old);
    let removed = plant(&local, &r.clock, &sha256_bytes(b"nothing holds this"), old);
    r.thumbs.add_live_source(Arc::new(|open| {
        Box::pin(lil_core::inbox::live_hashes(open))
    }));
    drop(r.open().await);

    assert_eq!(r.thumbs.clean_up_pass().await, Some(1));
    assert!(inbox.exists(), "the inbox entry holds its hash");
    assert!(!removed.exists());
    r.shutdown().await;
}

#[tokio::test(flavor = "multi_thread")] // spec: APP-038
async fn clean_up_skips_while_the_index_rebuilds_and_keeps_unverified_rows_hashes() {
    let r = Rig::new(fast());
    let local = r.local();
    let dead = plant(
        &local,
        &r.clock,
        &sha256_bytes(b"nothing holds this"),
        KEEP_UNTOUCHED + DAY,
    );
    // While the index rebuilds, nothing is removed.
    assert_eq!(r.thumbs.clean_up(&|_| false, false).await, 0);
    assert!(dead.exists());

    // A cold rebuild trusts the manifests' hashes: those rows stay unverified until checked,
    // and their hashes are live.
    let index =
        Arc::new(Index::open_in_memory(&ws_ref(&r.ws).path, Arc::new(SystemProbe)).unwrap());
    index.rebuild().await.unwrap();
    assert!(!index.rebuilding());
    let sealed = ws_path(SEALED);
    assert_eq!(index.is_verified(&sealed).await.unwrap(), Some(false));
    let recorded = index
        .files_of_path(&sealed)
        .await
        .unwrap()
        .and_then(|row| row.sha256)
        .expect("the manifest's hash");
    let hashes = index.file_hashes().await.unwrap();
    assert!(hashes.contains(&recorded));
    let unverified = plant(&local, &r.clock, &recorded, KEEP_UNTOUCHED + DAY);
    assert_eq!(
        r.thumbs.clean_up(&|sha| hashes.contains(sha), true).await,
        1
    );
    assert!(unverified.exists(), "an unverified row's hash is live");
    assert!(!dead.exists());
    index.close();
    r.shutdown().await;
}

#[tokio::test(flavor = "multi_thread")] // spec: APP-038
async fn clean_up_keeps_entries_touched_within_7_days() {
    let r = Rig::new(fast());
    let local = r.local();
    let eight = plant(&local, &r.clock, &sha256_bytes(b"8"), 8 * DAY);
    let one = plant(&local, &r.clock, &sha256_bytes(b"1"), DAY);
    let almost = plant(
        &local,
        &r.clock,
        &sha256_bytes(b"7-"),
        KEEP_UNTOUCHED - Duration::from_secs(3600),
    );
    assert_eq!(r.thumbs.clean_up(&|_| false, true).await, 1);
    assert!(!eight.exists());
    assert!(one.exists());
    assert!(almost.exists());
    // The core's clock decides: a week later, both go.
    r.clock.advance(KEEP_UNTOUCHED);
    assert_eq!(r.thumbs.clean_up(&|_| false, true).await, 2);
    assert!(!one.exists() && !almost.exists());
    r.shutdown().await;
}

/// The size cap (APP-038): over it, a clean-up pass removes the least recently used entries
/// first, large renders (over 512 px) before tiers, until the rest fits.
#[tokio::test(flavor = "multi_thread")] // spec: APP-038
async fn over_its_cap_the_cache_drops_large_renders_then_tiers_least_recently_used_first() {
    let r = Rig::new(fast());
    let local = r.local();
    let v = ImageRenderer.version();
    let hour = Duration::from_secs(3600);
    let at = |name: &[u8], px, old| {
        plant_as(&local, &r.clock, &sha256_bytes(name), ("image", v, px), old)
    };
    let tier_old = at(b"t1", 96, 5 * hour);
    let tier_new = at(b"t2", 256, hour);
    let large_old = at(b"l1", 4096, 4 * hour);
    let large_new = at(b"l2", 1024, 2 * hour);
    let one = std::fs::metadata(&tier_old).unwrap().len();
    let all_live = |_: &str| true;
    let capped = |entries: u64| {
        r.service(ThumbOptions {
            cap_bytes: entries * one,
            ..fast()
        })
    };

    // Within the cap nothing goes, and every entry is live and recent.
    assert_eq!(capped(4).clean_up(&all_live, true).await, 0);
    // One entry too many: the least recently used large render goes, though a tier is older.
    assert_eq!(capped(3).clean_up(&all_live, true).await, 1);
    assert!(!large_old.exists() && large_new.exists() && tier_old.exists());
    // The other large render goes before any tier.
    assert_eq!(capped(2).clean_up(&all_live, true).await, 1);
    assert!(!large_new.exists() && tier_old.exists() && tier_new.exists());
    // Then the tiers, the least recently used first.
    assert_eq!(capped(1).clean_up(&all_live, true).await, 1);
    assert!(!tier_old.exists() && tier_new.exists());
    r.shutdown().await;
}

/// A write that takes the cache over its cap trims it in the background (APP-038).
#[tokio::test(flavor = "multi_thread")] // spec: APP-038
async fn a_write_over_the_cap_trims_the_cache() {
    let r = Rig::new(ThumbOptions {
        cap_bytes: 1,
        ..fast()
    });
    let local = r.local();
    let old = plant(&local, &r.clock, &sha256_bytes(b"old"), DAY);
    let bytes = picture(64, 64);
    r.put(&work("fresh.png"), &bytes);
    let _open = r.open().await;
    let state = r
        .thumbs
        .ensure(&ws_path(&work("fresh.png")), None, 96)
        .await;
    assert_eq!(state.state, "ready", "{state:?}");
    let until = Instant::now() + DEADLINE;
    while old.exists() {
        assert!(Instant::now() < until, "the trim never came");
        tokio::time::sleep(Duration::from_millis(20)).await;
    }
    drop(_open);
    r.shutdown().await;
}

/// Diagnostics' size and "Clear" (APP-038): the cache's bytes and entries, and a clear that
/// removes every entry.
#[tokio::test(flavor = "multi_thread")] // spec: APP-038
async fn the_cache_size_is_read_and_clear_removes_every_entry() {
    let r = Rig::new(fast());
    let local = r.local();
    let a = plant(&local, &r.clock, &sha256_bytes(b"a"), DAY);
    let b = plant_as(
        &local,
        &r.clock,
        &sha256_bytes(b"b"),
        ("image", ImageRenderer.version(), 2048),
        Duration::ZERO,
    );
    // Not an entry: never counted, never removed.
    let other = local.join("thumbs").join("notes.txt");
    write_file(&other, b"x");
    let bytes = std::fs::metadata(&a).unwrap().len() + std::fs::metadata(&b).unwrap().len();
    let size = r.thumbs.cache_size().await.expect("a default workspace");
    assert_eq!((size.bytes, size.entries), (bytes, 2));
    let (removed, after) = r.thumbs.clear().await.expect("a default workspace");
    assert_eq!(removed, 2);
    assert_eq!((after.bytes, after.entries), (0, 0));
    assert!(!a.exists() && !b.exists() && other.exists());
    r.shutdown().await;
}

#[test] // spec: APP-038, APP-043
fn paths_outside_the_workspace_are_params_invalid() {
    let env = TestEnv::new();
    let ws = env.copy_fixture_workspace("router");
    env.register_workspace(&ws, true);
    let base = CoreConfig::for_env(env.env.clone()).expect("core config");
    let _core = start_in_thread(CoreConfig {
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
    let mut app =
        TestApp::start_with_capabilities(&env, Some(&ws), &[], lil_protocol::CAPABILITIES);
    let call = |app: &mut TestApp, params: Value| -> Value {
        let response = app.call("app/thumbs.request", params);
        assert!(response.get("error").is_none(), "{response}");
        response["result"].clone()
    };
    for bad in [
        r"..\outside.png",
        "../outside.png",
        "projects/../../outside.png",
        r"C:\outside.png",
        "/outside.png",
        r"\\server.invalid\share\x.png",
        "",
    ] {
        let result = call(&mut app, json!({"items": [{"path": bad}], "tier": 96}));
        assert_eq!(result["status"], "error", "{bad:?}: {result}");
        assert_eq!(
            result["error"]["code"], "params.invalid",
            "{bad:?}: {result}"
        );
    }
    for params in [
        json!({"items": [{"path": SEALED}], "tier": 100}),
        json!({"items": [], "tier": 96}),
        json!({"items": [{"path": SEALED}], "tier": 96, "scale": 8.0}),
        json!({"items": [{"path": SEALED}], "large_px": 9000}),
    ] {
        let result = call(&mut app, params.clone());
        assert_eq!(
            result["error"]["code"], "params.invalid",
            "{params}: {result}"
        );
    }
    // An item inside the workspace is answered.
    let result = call(&mut app, json!({"items": [{"path": SEALED}], "tier": 96}));
    assert_eq!(result["status"], "ok", "{result}");
    let thumb = &result["thumbs"][0];
    assert_eq!(thumb["path"], SEALED, "{result}");
    assert_eq!(thumb["media_kind"], "image", "{result}");
    assert!(
        matches!(thumb["state"].as_str(), Some("ready" | "pending" | "icon")),
        "{result}"
    );
}

/// Diagnostics' tools through the core (APP-038): `diagnostics.thumbs` reads the cache with the
/// cap `suite.toml` sets (a test's own file), `diagnostics.clear_thumbs` empties it.
#[test] // spec: APP-038
fn the_core_serves_the_cache_size_with_its_cap_and_clears_it() {
    let env = TestEnv::new();
    let ws = env.copy_fixture_workspace("router");
    env.register_workspace(&ws, true);
    env.suite_toml_set("[thumbnails]\ncache_cap_mib = 3\n");
    let clock = FakeClock::new();
    let planted = plant(
        &env.workspace_local_dir(&ws),
        &clock,
        &sha256_bytes(b"x"),
        Duration::ZERO,
    );
    let bytes = std::fs::metadata(&planted).unwrap().len();
    let base = CoreConfig::for_env(env.env.clone()).expect("core config");
    let _core = start_in_thread(CoreConfig {
        clock,
        ids: Arc::new(SeqIds::new()),
        test_parent_pid: None,
        trusted: lil_core::identity::TrustedDirs {
            app_dirs: vec![lil_testkit::ensure_built().dir.clone()],
            test_app: true,
            ..base.trusted.clone()
        },
        ..base
    });
    let mut app =
        TestApp::start_with_capabilities(&env, Some(&ws), &[], lil_protocol::CAPABILITIES);
    let read = app.tool("diagnostics.thumbs", json!({}), None);
    assert_eq!(read["status"], "ok", "{read}");
    assert_eq!(
        read["structured"],
        json!({"bytes": bytes, "entries": 1, "cap_bytes": 3 * 1024 * 1024}),
        "{read}"
    );
    let cleared = app.tool("diagnostics.clear_thumbs", json!({}), Some("ik_clear"));
    assert_eq!(cleared["status"], "ok", "{cleared}");
    assert_eq!(
        cleared["structured"],
        json!({"removed": 1, "bytes": 0, "entries": 0, "cap_bytes": 3 * 1024 * 1024}),
        "{cleared}"
    );
    assert!(!planted.exists());
}

#[test] // spec: APP-038, ARCH-112, ARCH-097
#[allow(clippy::disallowed_methods)] // makes the junction and the folders the test needs
fn writes_go_only_under_the_thumbs_folder() {
    let env = TestEnv::new();
    let local = env.root().join("local");
    let outside = env.root().join("outside");
    std::fs::create_dir_all(&outside).unwrap();
    let denied = |r: std::io::Result<()>, what: &str| {
        let e = r.expect_err(what);
        assert_eq!(
            e.kind(),
            std::io::ErrorKind::PermissionDenied,
            "{what}: {e}"
        );
    };
    // Allowed: below thumbs\ and picks\thumbs\, compared without regard to case.
    for ok in [
        local.join(r"thumbs\ab\x.png"),
        local.join(r"picks\thumbs\x.png"),
        local.join(r"THUMBS\cd\y.png"),
    ] {
        fsops::write_workspace_local_file(&local, &ok, b"png").unwrap();
        assert_eq!(std::fs::read(&ok).unwrap(), b"png");
    }
    // Content-keyed: a file already there is kept.
    fsops::write_workspace_local_file(&local, &local.join(r"thumbs\ab\x.png"), b"other").unwrap();
    assert_eq!(
        std::fs::read(local.join(r"thumbs\ab\x.png")).unwrap(),
        b"png"
    );
    // Refused before anything is written.
    for bad in [
        PathBuf::from(format!(r"{}\thumbs\..\x.png", local.display())),
        PathBuf::from(format!(r"{}\thumbs\ab\..\..\x.png", local.display())),
        PathBuf::from(format!(r"{}\thumbs\.\x.png", local.display())),
        local.join(r"other\x.png"),
        local.join(r"picks\x.png"),
        local.join("thumbs"),
        local.join("x.png"),
        outside.join(r"thumbs\x.png"),
        PathBuf::from(r"thumbs\ab\x.png"),
        local.join(r"thumbs\ab\x.png:stream"),
        local.join(r"thumbs\ab\CON.png"),
    ] {
        denied(
            fsops::write_workspace_local_file(&local, &bad, b"png"),
            &bad.display().to_string(),
        );
    }
    assert!(!local.join("x.png").exists() && !local.join("other").exists());
    assert!(!env.root().join("x.png").exists());
    // A link on the way is refused: nothing lands outside.
    lil_platform::fs::create_junction(&local.join(r"thumbs\ln"), &outside).unwrap();
    denied(
        fsops::write_workspace_local_file(&local, &local.join(r"thumbs\ln\x.png"), b"png"),
        "through a junction",
    );
    assert!(!outside.join("x.png").exists());
    // Removal: only below thumbs\, only files.
    denied(
        fsops::remove_workspace_local_file(&local, &local.join(r"picks\thumbs\x.png")),
        "a pick log thumbnail",
    );
    assert!(local.join(r"picks\thumbs\x.png").exists());
    denied(
        fsops::remove_workspace_local_file(&local, &local.join(r"thumbs\ab")),
        "a folder",
    );
    denied(
        fsops::remove_workspace_local_file(
            &local,
            &PathBuf::from(format!(r"{}\thumbs\..\picks\thumbs\x.png", local.display())),
        ),
        "a dot-dot path",
    );
    // A hard link planted in thumbs\ to a file outside: never touched (fix round 2, N2).
    let victim = outside.join("victim.bin");
    write_file(&victim, b"outside");
    let victim_time = std::fs::metadata(&victim).unwrap().modified().unwrap();
    std::fs::hard_link(&victim, local.join(r"thumbs\ab\h.png")).unwrap();
    // A touch (a cache hit): only below thumbs\, only a plain file.
    let when = std::time::UNIX_EPOCH + Duration::from_secs(1_800_000_000);
    fsops::touch_workspace_local_file(&local, &local.join(r"thumbs\ab\x.png"), when).unwrap();
    assert_eq!(
        std::fs::metadata(local.join(r"thumbs\ab\x.png"))
            .unwrap()
            .modified()
            .unwrap(),
        when
    );
    assert_eq!(
        std::fs::read(local.join(r"thumbs\ab\x.png")).unwrap(),
        b"png"
    );
    for (bad, what) in [
        (local.join(r"picks\thumbs\x.png"), "a pick log thumbnail"),
        (local.join(r"thumbs\ab"), "a folder"),
        (local.join(r"thumbs\ln"), "a junction"),
        (outside.join(r"thumbs\x.png"), "another folder"),
        (local.join(r"thumbs\ab\h.png"), "a hard link"),
    ] {
        denied(fsops::touch_workspace_local_file(&local, &bad, when), what);
    }
    assert_eq!(
        std::fs::metadata(&victim).unwrap().modified().unwrap(),
        victim_time,
        "the outside file's time is untouched"
    );
    std::fs::remove_file(local.join(r"thumbs\ab\h.png")).unwrap();
    // Audit fix round 1, L-2: clean-up never removes (or clears the read-only flag through) a
    // cache name that is a hard link: a sealed file outside stays read-only and unchanged.
    let sealed = outside.join("sealed.bin");
    write_file(&sealed, b"sealed bytes");
    let mut perms = std::fs::metadata(&sealed).unwrap().permissions();
    perms.set_readonly(true);
    std::fs::set_permissions(&sealed, perms).unwrap();
    let linked = local
        .join("thumbs")
        .join("ab")
        .join(entry_name(&"ab".repeat(32), "image", 1, 96));
    std::fs::hard_link(&sealed, &linked).unwrap();
    denied(
        fsops::remove_workspace_local_file(&local, &linked),
        "a hard-linked cache name",
    );
    assert!(linked.exists(), "the name stays");
    assert!(
        std::fs::metadata(&sealed).unwrap().permissions().readonly(),
        "the sealed file stays read-only"
    );
    assert_eq!(std::fs::read(&sealed).unwrap(), b"sealed bytes");
    let mut perms = std::fs::metadata(&sealed).unwrap().permissions();
    #[allow(clippy::permissions_set_readonly_false)] // the test's own clean-up
    perms.set_readonly(false);
    std::fs::set_permissions(&sealed, perms).unwrap();
    std::fs::remove_file(&linked).unwrap();
    fsops::remove_workspace_local_file(&local, &local.join(r"thumbs\ab\x.png")).unwrap();
    assert!(!local.join(r"thumbs\ab\x.png").exists());
    std::fs::remove_dir(local.join(r"thumbs\ln")).unwrap();
}

#[test] // spec: APP-038
fn has_renderer_agrees_with_the_registry() {
    fn every_kind() -> [MediaKind; 9] {
        // An exhaustive match: a new kind fails to compile here until it is listed.
        let listed = |k: MediaKind| match k {
            MediaKind::Image
            | MediaKind::Video
            | MediaKind::Audio
            | MediaKind::Model3d
            | MediaKind::Document
            | MediaKind::Text
            | MediaKind::Archive
            | MediaKind::Font
            | MediaKind::Other => k,
        };
        [
            listed(MediaKind::Image),
            MediaKind::Video,
            MediaKind::Audio,
            MediaKind::Model3d,
            MediaKind::Document,
            MediaKind::Text,
            MediaKind::Archive,
            MediaKind::Font,
            MediaKind::Other,
        ]
    }
    let registry = default_renderers();
    let labels: Vec<String> = registry
        .iter()
        .map(|r| format!("{}@{}", r.id(), r.version()))
        .collect();
    assert_eq!(labels, ["image@2", "icon@1"]);
    for kind in every_kind() {
        let own: Vec<&str> = registry
            .iter()
            .filter(|r| r.id() != ICON && r.renders(kind))
            .map(|r| r.id())
            .collect();
        let icon = registry.iter().any(|r| r.id() == ICON && r.renders(kind));
        assert_eq!(!own.is_empty(), kind.has_renderer(), "{kind}: {own:?}");
        assert_eq!(icon, !kind.has_renderer(), "{kind}");
    }
    // `renderable` is true exactly for the extensions `image@1` decodes.
    let known = [
        "png", "jpg", "jpeg", "webp", "gif", "bmp", "tif", "tiff", "psd", "exr", "hdr", "tga",
        "dds", "ktx2", "avif", "glb", "gltf", "fbx", "obj", "blend", "usd", "usdc", "usdz", "abc",
        "wav", "flac", "ogg", "mp3", "m4a", "aif", "aiff", "mp4", "mov", "webm", "mkv", "avi",
        "ttf", "otf", "woff", "woff2", "zip", "7z", "rar", "tar", "gz", "pdf", "doc", "docx",
        "odt", "rtf", "xls", "xlsx", "ods", "ppt", "pptx", "odp", "txt", "md", "json", "yaml",
        "yml", "toml", "csv", "xml", "ini", "log", "exe", "bin",
    ];
    for ext in known {
        for name in [format!("a.{ext}"), format!("dir/A.{}", ext.to_uppercase())] {
            let decoded = DECODED_EXTENSIONS.contains(&ext);
            assert_eq!(renderable(&name), decoded, "{name}");
            if decoded {
                assert_eq!(media_kind_of(&name), MediaKind::Image, "{name}");
            }
        }
    }
}

/// Ruling 2 (pre-flight A67): the service resolves the default workspace on every call, so
/// after a switch the thumbnail comes from the new default workspace's cache.
#[tokio::test(flavor = "multi_thread")] // spec: APP-038, ARCH-097
async fn the_default_workspace_is_resolved_per_call() {
    let r = Rig::new(fast());
    let first = picture(50, 50);
    let path = work("same-name.png");
    r.put(&path, &first);
    let _open = r.open().await;
    let state = r.thumbs.ensure(&ws_path(&path), None, 96).await;
    assert_ready_at(&r.local(), &state, &sha256_bytes(&first), 96);

    let other = r.env.copy_fixture_workspace("other");
    let second = picture_seeded(50, 50, 77);
    write_file(
        &path.split('/').fold(other.clone(), |p, c| p.join(c)),
        &second,
    );
    r.env.register_workspace(&other, true);
    r.hub.refresh_default();
    let other_local = r.env.workspace_local_dir(&other);
    assert_ne!(other_local, r.local());
    let state = r.thumbs.ensure(&ws_path(&path), None, 96).await;
    assert_ready_at(&other_local, &state, &sha256_bytes(&second), 96);
    assert!(cache_files(&r.local(), &sha256_bytes(&second)).is_empty());
    drop(_open);
    r.shutdown().await;
}

// ---------------------------------------------------------------------------------------------
// Task 32: a large answer names the original's size, recorded in the cache entry.
// ---------------------------------------------------------------------------------------------

/// The next `thumbs` `ready` event for `sha256` at `px`; others are skipped.
async fn next_ready_at(rx: &mut mpsc::Receiver<String>, sha256: &str, px: u32) -> Value {
    loop {
        let ready = next_event(rx, "ready", sha256).await;
        if ready["px"] == px {
            return ready;
        }
    }
}

/// Task 32: a `ready` answer above 512 px names the original's pixel size, read from the cache
/// entry, for an original smaller than its box, exactly its box and larger: on the miss, on the
/// hit that follows (after step 1's hash, and at plan time with a known hash), for a twin path, in
/// the event of a job that finds its entry already written, and in the event of a `pending` item.
/// A tier of the same file names none, miss and hit, answer and event.
#[tokio::test(flavor = "multi_thread")] // spec: APP-038
async fn a_large_answer_names_the_originals_size() {
    let r = Rig::new(fast());
    let _open = r.open().await;
    let mut rx = listen(&r.events).await;
    let waiting = r.service(ThumbOptions {
        inline_wait: DEADLINE,
        ..ThumbOptions::default()
    });
    // Every render waits first, and the request doesn't wait at all: `pending`.
    let slowly = r.service(ThumbOptions {
        slow: Some(Duration::from_millis(300)),
        ..fast()
    });
    let originals = [(600u32, 300u32), (1024, 512), (3000, 1500)];
    for (i, (w, h)) in originals.into_iter().enumerate() {
        let seed = 60 + i as u8;
        let size = json!({"w": w, "h": h});
        // The miss, answered within the wait, then the hits.
        let shown = work(&format!("shown{i}.png"));
        let bytes = picture_seeded(w, h, seed);
        let sha = sha256_bytes(&bytes);
        r.put(&shown, &bytes);
        let miss = waiting.request(&[item(&shown)], 1024).await;
        assert_ready_at(&r.local(), &miss[0], &sha, 1024);
        assert_eq!(miss[0].original, Some((w, h)), "the miss: {:?}", miss[0]);
        let hit = waiting.request(&[item(&shown)], 1024).await;
        assert_ready_at(&r.local(), &hit[0], &sha, 1024);
        assert_eq!(hit[0].original, Some((w, h)), "the hit: {:?}", hit[0]);
        let planned = waiting.ensure(&ws_path(&shown), Some(&sha), 1024).await;
        assert_ready_at(&r.local(), &planned, &sha, 1024);
        assert_eq!(planned.original, Some((w, h)), "the plan-time hit");
        // A second unindexed path of the same bytes: the hit after step 1's hash.
        let twin = work(&format!("twin{i}.png"));
        r.put(&twin, &bytes);
        let twin_hit = waiting.request(&[item(&twin)], 1024).await;
        assert_ready_at(&r.local(), &twin_hit[0], &sha, 1024);
        assert_eq!(
            twin_hit[0].original,
            Some((w, h)),
            "the twin: {:?}",
            twin_hit[0]
        );
        // The job that finds the entry its bytes already have (the hash it was given is stale,
        // so no hit came first): its event names the size.
        let stale = "e".repeat(64);
        let found = waiting.ensure(&ws_path(&shown), Some(&stale), 1024).await;
        assert_eq!(found.state, "pending", "a stale hash: {found:?}");
        let ready = loop {
            let ready = next_ready_at(&mut rx, &sha, 1024).await;
            if ready["expected_sha256"] == stale.as_str() {
                break ready;
            }
        };
        assert_eq!(ready["original"], size, "the entry found: {ready}");
        // A tier of the same file names none, miss and hit.
        for _ in 0..2 {
            let tier = waiting.request(&[item(&shown)], 512).await;
            assert_ready_at(&r.local(), &tier[0], &sha, 512);
            assert_eq!(tier[0].original, None, "a tier: {:?}", tier[0]);
        }

        // A pending item's event names it; its `pending` answer doesn't.
        let later = work(&format!("later{i}.png"));
        let other = picture_seeded(w, h, seed + 100);
        let other_sha = sha256_bytes(&other);
        r.put(&later, &other);
        let pending = slowly.request(&[item(&later)], 1024).await;
        assert_eq!(pending[0].state, "pending", "{:?}", pending[0]);
        assert_eq!(pending[0].original, None, "{:?}", pending[0]);
        let ready = next_ready_at(&mut rx, &other_sha, 1024).await;
        assert_eq!(ready["original"], size, "the event: {ready}");
        // A pending tier item's event names none.
        let pending = slowly.request(&[item(&later)], 256).await;
        assert_eq!(pending[0].state, "pending", "{:?}", pending[0]);
        let ready = next_ready_at(&mut rx, &other_sha, 256).await;
        assert!(ready.get("original").is_none(), "a tier's event: {ready}");
    }
    drop(_open);
    r.shutdown().await;
}

/// Task 32: a hit names the size of the cached content, never the source's: with the file
/// replaced by a picture of another size while the caller still names the old hash, the hit
/// names the old size and the source is not opened.
#[tokio::test(flavor = "multi_thread")] // spec: APP-038
async fn a_hit_names_the_size_its_entry_records_without_opening_the_source() {
    let probe = Arc::new(TestProbe::default());
    let r = Rig::with_probe(
        ThumbOptions {
            inline_wait: DEADLINE,
            ..ThumbOptions::default()
        },
        true,
        probe.clone(),
    );
    let old = picture(1024, 512);
    let old_sha = sha256_bytes(&old);
    let path = ws_path(&work("swapped.png"));
    r.put(path.as_str(), &old);
    let _open = r.open().await;
    let first = r.thumbs.ensure(&path, Some(&old_sha), 1024).await;
    assert_ready_at(&r.local(), &first, &old_sha, 1024);
    assert_eq!(first.original, Some((1024, 512)), "{first:?}");

    r.put(path.as_str(), &picture(200, 800));
    let before = probe.opens_of("swapped.png");
    let hit = r.thumbs.ensure(&path, Some(&old_sha), 1024).await;
    assert_ready_at(&r.local(), &hit, &old_sha, 1024);
    assert_eq!(
        hit.original,
        Some((1024, 512)),
        "the cached content's: {hit:?}"
    );
    assert_eq!(
        probe.opens_of("swapped.png"),
        before,
        "the source is never opened"
    );
    drop(_open);
    r.shutdown().await;
}

/// Task 32: an `image@1` entry is a miss for `image@2` (new names). Clean-up removes an entry
/// of a registered renderer at a lower version once it is older than 7 days, even of a live
/// hash; it keeps a younger one, a higher version and an unknown renderer's entry of a live
/// hash.
#[tokio::test(flavor = "multi_thread")] // spec: APP-038
async fn an_image_1_entry_is_a_miss_and_stale_versions_leave_after_7_days() {
    let r = Rig::new(ThumbOptions {
        inline_wait: DEADLINE,
        ..ThumbOptions::default()
    });
    let bytes = picture(64, 32);
    let sha = sha256_bytes(&bytes);
    let path = ws_path(&work("old.png"));
    r.put(path.as_str(), &bytes);
    let _open = r.open().await;
    let local = r.local();
    let v1 = plant_as(&local, &r.clock, &sha, ("image", 1, 1024), Duration::ZERO);
    let state = r.thumbs.ensure(&path, Some(&sha), 1024).await;
    assert_ready_at(&local, &state, &sha, 1024);
    assert_eq!(state.renderer, "image@2", "{state:?}");
    assert_eq!(state.original, Some((64, 32)), "rendered anew: {state:?}");
    assert_eq!(
        r.entries_of(&sha),
        [
            entry_name(&sha, "image", 1, 1024),
            entry_name(&sha, "image", 2, 1024)
        ]
    );

    let old = KEEP_UNTOUCHED + DAY;
    let stale = plant_as(&local, &r.clock, &sha, ("image", 1, 96), old);
    let young = plant_as(&local, &r.clock, &sha, ("image", 1, 256), DAY);
    let higher = plant_as(&local, &r.clock, &sha, ("image", 3, 96), old);
    let unknown = plant_as(&local, &r.clock, &sha, ("other", 1, 96), old);
    let current = plant(&local, &r.clock, &sha, old);
    assert_eq!(r.thumbs.clean_up(&|_| true, true).await, 1);
    assert!(!stale.exists(), "a lower version older than 7 days goes");
    for kept in [&v1, &young, &higher, &unknown, &current] {
        assert!(kept.exists(), "{} is kept", kept.display());
    }
    drop(_open);
    r.shutdown().await;
}

/// A PNG of 4 x 4 px: its signature, `IHDR`, `chunks`, `IEND`.
fn png_with(chunks: &[Vec<u8>]) -> Vec<u8> {
    let mut ihdr = 4u32.to_be_bytes().to_vec();
    ihdr.extend_from_slice(&4u32.to_be_bytes());
    ihdr.extend_from_slice(&[8, 6, 0, 0, 0]);
    let mut out = b"\x89PNG\r\n\x1a\n".to_vec();
    out.extend(chunk(b"IHDR", &ihdr));
    for c in chunks {
        out.extend_from_slice(c);
    }
    out.extend(chunk(b"IEND", &[]));
    out
}

/// The `tEXt` chunk `lilith:original` with `text`.
fn original_text(text: &str) -> Vec<u8> {
    chunk(
        b"tEXt",
        &[b"lilith:original\0".as_slice(), text.as_bytes()].concat(),
    )
}

/// Task 32: the reader takes only one well-formed `lilith:original` chunk before the first
/// `IDAT`, both numbers 1 to 16,384 and nothing but ASCII digits around one `x`; it never
/// allocates from a length the file claims.
#[test] // spec: APP-038
fn the_original_reader_takes_only_a_well_formed_chunk() {
    let idat = chunk(b"IDAT", &[0u8; 8]);
    let good = png_with(&[original_text("1024x512"), idat.clone()]);
    let mut bad_crc = good.clone();
    let crc_at = 33 + 12 + "lilith:original\08x512".len() + 1;
    bad_crc[crc_at] ^= 0xFF;
    let mut claims_2_gib = png_with(&[]);
    claims_2_gib.truncate(33);
    claims_2_gib.extend_from_slice(&0x8000_0000u32.to_be_bytes());
    claims_2_gib.extend_from_slice(b"tEXtlilith:original\x0010x10");
    claims_2_gib.extend_from_slice(&[0u8; 64]);
    let other_text = chunk(b"tEXt", b"Software\0a picture tool");
    // The bounds: the first 1024 bytes and 8 chunks (counting `IHDR`). The text chunk is 36
    // bytes; after the signature and `IHDR` (33 bytes), a filler of `n` data bytes takes 12 + n.
    let filler = |n: usize| chunk(b"flLr", &vec![0u8; n]);
    let after_filler = |n: usize| png_with(&[filler(n), original_text("1024x512"), idat.clone()]);
    let nth = |fillers: usize| {
        let mut chunks = vec![chunk(b"flLr", &[]); fillers];
        chunks.push(original_text("1024x512"));
        png_with(&chunks)
    };
    let max = format!("{MAX_SIDE}x1");
    let over = format!("{}x1", MAX_SIDE + 1);
    // (what, the bytes, what the reader says)
    type Case = (&'static str, Vec<u8>, Option<(u32, u32)>);
    let cases: Vec<Case> = vec![
        ("the chunk", good.clone(), Some((1024, 512))),
        (
            "after another text chunk",
            png_with(&[other_text, original_text("10x20"), idat.clone()]),
            Some((10, 20)),
        ),
        (
            "16,384 a side",
            png_with(&[original_text(&max)]),
            Some((MAX_SIDE, 1)),
        ),
        ("no chunk", png_with(std::slice::from_ref(&idat)), None),
        (
            "after IDAT",
            png_with(&[idat.clone(), original_text("1024x512")]),
            None,
        ),
        ("0x5", png_with(&[original_text("0x5")]), None),
        ("5x0", png_with(&[original_text("5x0")]), None),
        ("99999x1", png_with(&[original_text("99999x1")]), None),
        ("over 16,384", png_with(&[original_text(&over)]), None),
        ("12x", png_with(&[original_text("12x")]), None),
        ("x12", png_with(&[original_text("x12")]), None),
        ("1 2x3", png_with(&[original_text("1 2x3")]), None),
        ("+1x2", png_with(&[original_text("+1x2")]), None),
        ("1x2x3", png_with(&[original_text("1x2x3")]), None),
        ("a bad CRC", bad_crc, None),
        ("a length of 2 GiB", claims_2_gib, None),
        ("cut inside the chunk", good[..33 + 20].to_vec(), None),
        (
            "two chunks: the first wins",
            png_with(&[original_text("10x20"), original_text("30x40"), idat.clone()]),
            Some((10, 20)),
        ),
        ("not a PNG", b"GIF89a".to_vec(), None),
        (
            "inside the first 1024 bytes",
            after_filler(900),
            Some((1024, 512)),
        ),
        ("ending at byte 1024", after_filler(943), Some((1024, 512))),
        ("straddling byte 1024", after_filler(960), None),
        ("past byte 1024", after_filler(1000), None),
        ("the 8th chunk", nth(6), Some((1024, 512))),
        ("the 9th chunk", nth(7), None),
    ];
    for (name, bytes, want) in cases {
        let (got, largest) = largest_allocation(|| png_original(&bytes));
        assert_eq!(got, want, "{name}");
        assert!(largest < 64 * 1024, "{name}: allocated {largest} bytes");
    }
}

/// Task 32: `image@2` writes one `tEXt` chunk `lilith:original` = `<width>x<height>` of the
/// original's header right after `IHDR` (before the first `IDAT`); the pixels are those of the
/// same PNG without it.
#[test] // spec: APP-038
fn the_original_chunk_changes_no_pixel() {
    for ((w, h), px, shown) in [
        ((300u32, 200u32), 1024, (300, 200)),
        ((3000, 1500), 1024, (1024, 512)),
    ] {
        let png = render_image(&picture(w, h), px).expect("it renders");
        let text = format!("{w}x{h}");
        let expected = original_text(&text);
        assert_eq!(&png[12..16], b"IHDR");
        assert_eq!(&png[33..33 + expected.len()], expected.as_slice(), "{text}");
        assert_eq!(png_original(&png), Some((w, h)));
        let mut without = png[..33].to_vec();
        without.extend_from_slice(&png[33 + expected.len()..]);
        assert_eq!(png_original(&without), None);
        let with_chunk = image::load_from_memory(&png)
            .expect("it decodes")
            .to_rgba8();
        let plain = image::load_from_memory(&without)
            .expect("it decodes")
            .to_rgba8();
        assert_eq!(with_chunk.dimensions(), shown, "{text}");
        assert!(with_chunk == plain, "{text}: the same pixels");
    }
}

/// Ruling R8 (R2-2): an open workspace keeps its thumbnails in the local folder of the id it
/// was opened with, so an `id` edited by hand meanwhile doesn't split the cache; after the next
/// open the cache follows the new id.
#[tokio::test(flavor = "multi_thread")] // spec: QA-038, APP-038
async fn the_thumb_cache_follows_the_id_the_workspace_was_opened_with() {
    let r = Rig::new(fast());
    let waiting = r.service(ThumbOptions {
        inline_wait: DEADLINE,
        ..ThumbOptions::default()
    });
    let first = picture_seeded(64, 32, 1);
    r.put(&work("first.png"), &first);
    let opened_with = r.env.workspace_id(&r.ws);
    let open = r.open().await;
    let yaml = r.ws.join("lilith.yaml");
    let text = std::fs::read_to_string(&yaml).unwrap();
    let line = lil_testkit::workspace::workspace_id_line(&opened_with);
    assert!(text.contains(&line), "the open wrote the id: {text}");

    // The id edited by hand while the workspace is open.
    let edited = "0123456789abcdef";
    write_file(
        &yaml,
        text.replace(&line, &lil_testkit::workspace::workspace_id_line(edited))
            .as_bytes(),
    );
    let folder = open.ws.path.clone();
    let local_of = |id: &str| r.env.env.workspace_local_dir_for(&folder, id).unwrap();
    let state = waiting.request(&[item(&work("first.png"))], 96).await;
    assert_ready_at(
        &local_of(&opened_with),
        &state[0],
        &sha256_bytes(&first),
        96,
    );
    assert!(
        !local_of(edited).exists(),
        "nothing under the edited id yet"
    );

    // The next open takes the edited id, and the cache follows it.
    drop(open);
    r.hub.close(&opened_with).await;
    r.hub.refresh_default();
    let second = picture_seeded(64, 32, 2);
    r.put(&work("second.png"), &second);
    let open = r
        .hub
        .open(&r.hub.default_ref().expect("the default"))
        .await
        .unwrap();
    assert_eq!(open.ws.id, edited);
    tokio::time::timeout(DEADLINE, open.index.ready())
        .await
        .expect("the first reconcile within the deadline");
    let state = waiting.request(&[item(&work("second.png"))], 96).await;
    assert_ready_at(&local_of(edited), &state[0], &sha256_bytes(&second), 96);
    drop((open, waiting));
    r.shutdown().await;
}
