//! `lil-test-keys [--remove]`: the tests' registry roots that no sweep finds any more
//! ([`lil_testkit::env`]): `HKCU\Software\LILITH-test-<8 lowercase hex>` keys whose folders
//! something outside the tests removed. Without `--remove` it only counts them.
//!
//! Run it by hand, while no tests run: it lists `HKCU\Software`, which can hold tests up for
//! seconds. It does nothing while a test process sweeps (exit 1).

use std::time::SystemTime;

use lil_platform::named_mutex::{Taken, try_lock};
use lil_testkit::env::{SWEEP_LOCK, leftover_dirs, orphaned_keys};

fn main() -> std::io::Result<()> {
    let remove = match std::env::args().skip(1).collect::<Vec<_>>().as_slice() {
        [] => false,
        [arg] if arg == "--remove" => true,
        _ => {
            eprintln!("usage: lil-test-keys [--remove]");
            std::process::exit(2);
        }
    };
    let (Taken::Acquired(_lock) | Taken::Abandoned(_lock)) = try_lock(SWEEP_LOCK)? else {
        eprintln!("lil-test-keys: a test process is sweeping; nothing was done");
        std::process::exit(1);
    };
    let found = orphaned_keys("Software", &leftover_dirs(), SystemTime::now(), remove)?;
    println!("test keys: {}", found.readable);
    println!("without a folder: {}", found.without_folder);
    println!("old, with no living owner either: {}", found.orphans.len());
    println!(
        "test keys that can't be read, never removed: {}",
        found.unreadable
    );
    if !remove {
        println!("nothing was removed; --remove removes the old ones with no folder and no owner");
        return Ok(());
    }
    for (id, e) in &found.failed {
        eprintln!("lil-test-keys: LILITH-test-{id} could not be removed: {e}");
    }
    println!("removed: {}", found.orphans.len() - found.failed.len());
    std::process::exit(i32::from(!found.failed.is_empty()));
}
