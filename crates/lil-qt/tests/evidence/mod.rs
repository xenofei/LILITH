//! What a desktop test in the Windows Sandbox leaves to look at, as nobody can look into a
//! Sandbox that is gone: a failed test's logs and diagnostics files, and screenshots. They go to
//! a folder with the test's name in `LIL_KEEP_DIR`, which `tools/sandbox/run-inside.ps1` sets to
//! a folder of the mapped results; without it nothing is written. A screenshot is taken only
//! inside the Sandbox ([`InSandbox`]).

use std::path::{Path, PathBuf};
use std::sync::Once;
use std::sync::mpsc;
use std::time::Duration;

use windows::Win32::Graphics::Gdi::{
    BI_RGB, BITMAPINFO, BITMAPINFOHEADER, BitBlt, CAPTUREBLT, CreateCompatibleBitmap,
    CreateCompatibleDC, DIB_RGB_COLORS, DeleteDC, DeleteObject, GetDC, GetDIBits, ReleaseDC,
    SRCCOPY, SelectObject,
};
use windows::Win32::UI::HiDpi::{
    DPI_AWARENESS_CONTEXT_PER_MONITOR_AWARE_V2, SetThreadDpiAwarenessContext,
};
use windows::Win32::UI::WindowsAndMessaging::{
    GetSystemMetrics, SM_CXVIRTUALSCREEN, SM_CYVIRTUALSCREEN, SM_XVIRTUALSCREEN, SM_YVIRTUALSCREEN,
};

/// The most a test waits for a screenshot.
const SHOT_WITHIN: Duration = Duration::from_secs(5);

/// Keeps what tells of a test (module docs): when it panics, a screenshot at once, with its app
/// still up, and the files when this is dropped. Declared after the folder it reads and before
/// the core and all else the test starts: it then sees a core that doesn't start or that fails
/// its check at the test's end, and copies the files once the core has ended.
pub struct Evidence {
    root: PathBuf,
    keep: Option<PathBuf>,
}

impl Evidence {
    /// For the test `test`, whose files are under `root`.
    pub fn of(test: &str, root: &Path) -> Evidence {
        let keep = std::env::var_os("LIL_KEEP_DIR").map(|dir| PathBuf::from(dir).join(test));
        if let Some(keep) = keep.clone() {
            if let Err(e) = std::fs::create_dir_all(&keep) {
                eprintln!("not kept: {}: {e}", keep.display());
            }
            let first = Once::new();
            let previous = std::panic::take_hook();
            std::panic::set_hook(Box::new(move |info| {
                previous(info);
                first.call_once(|| shot(&keep, "failure"));
            }));
        }
        Evidence {
            root: root.to_path_buf(),
            keep,
        }
    }

    /// Keeps a screenshot as `<name>.png`.
    pub fn shot(&self, name: &str) {
        if let Some(keep) = &self.keep {
            shot(keep, name);
        }
    }
}

impl Drop for Evidence {
    fn drop(&mut self) {
        if let Some(keep) = &self.keep
            && std::thread::panicking()
        {
            keep_files(&self.root, keep);
        }
    }
}

/// Whether the file `name` tells what happened; `Copy-TestLeftovers` in
/// `tools/sandbox/run-inside.ps1` goes by the same names.
fn tells(name: &str) -> bool {
    name.ends_with(".log")
        || (name.starts_with("app-events-") && name.ends_with(".jsonl"))
        || name == "fake-image-args.jsonl"
        || name.starts_with("unsent-reports.json")
        || name.starts_with("diagnostics.db")
}

/// Copies the files below `from` that tell what happened to the same places below `to`. What
/// can't be copied is said, and stops nothing.
fn keep_files(from: &Path, to: &Path) {
    let entries = match std::fs::read_dir(from) {
        Ok(entries) => entries,
        Err(e) => return eprintln!("not kept: {}: {e}", from.display()),
    };
    for entry in entries.flatten() {
        let (path, target) = (entry.path(), to.join(entry.file_name()));
        if entry.file_type().is_ok_and(|t| t.is_dir()) {
            keep_files(&path, &target);
        } else if tells(&entry.file_name().to_string_lossy())
            && let Err(e) = std::fs::create_dir_all(to).and_then(|()| std::fs::copy(&path, &target))
        {
            eprintln!("not kept: {}: {e}", path.display());
        }
    }
}

/// The proof that this process runs inside Windows Sandbox. Only [`InSandbox::check`] makes one,
/// and [`screenshot`] takes one.
pub use sandbox::InSandbox;

mod sandbox {
    use windows::Win32::System::WindowsProgramming::GetUserNameW;
    use windows::core::PWSTR;

    pub struct InSandbox(());

    impl InSandbox {
        /// Goes by the two signs the guard of `tools/sandbox/run-inside.ps1` goes by: the
        /// Sandbox's account, here as Windows names it, and the marker file the runner maps in.
        pub fn check() -> Option<InSandbox> {
            let mut name = [0u16; 257];
            let mut len = 257;
            // SAFETY: `len` is the size of `name`; both live through the call.
            let read = unsafe { GetUserNameW(Some(PWSTR(name.as_mut_ptr())), &mut len) };
            let account = read
                .ok()
                .map(|()| String::from_utf16_lossy(&name[..len.saturating_sub(1) as usize]));
            let marker = std::path::Path::new(r"C:\lil\in\in-sandbox.marker").is_file();
            is_sandbox(account.as_deref(), marker).then_some(InSandbox(()))
        }
    }

    /// Whether the account and the marker file are the Sandbox's.
    fn is_sandbox(account: Option<&str>, marker: bool) -> bool {
        account.is_some_and(|a| a.eq_ignore_ascii_case("WDAGUtilityAccount")) && marker
    }

    /// Never calls the capture: were the check broken, that would take the picture.
    #[test] // spec: QA-042
    fn only_both_signs_are_the_sandbox() {
        let sandbox = Some("WDAGUtilityAccount");
        assert!(is_sandbox(sandbox, true));
        assert!(!is_sandbox(sandbox, false), "no marker file");
        assert!(!is_sandbox(Some("Sample Name"), true), "another account");
        assert!(!is_sandbox(None, true), "an account that can't be read");
        assert!(InSandbox::check().is_none(), "this PC");
    }
}

/// A screenshot in `keep`, on a thread of its own: one that fails or hangs is said, and holds
/// the test up no longer than [`SHOT_WITHIN`].
fn shot(keep: &Path, name: &str) {
    let Some(sandbox) = InSandbox::check() else {
        return eprintln!("no screenshot {name}: this isn't Windows Sandbox");
    };
    let to = keep.join(format!("{name}.png"));
    let (tx, rx) = mpsc::channel();
    std::thread::spawn(move || tx.send(screenshot(sandbox, &to)));
    match rx.recv_timeout(SHOT_WITHIN) {
        Ok(Ok(())) => {}
        Ok(Err(e)) => eprintln!("no screenshot {name}: {e}"),
        Err(e) => eprintln!("no screenshot {name}: {e}"),
    }
}

/// The whole screen, every monitor of it, as a PNG file at `to`.
// Nothing may capture the screen outside the Sandbox: a PC's screen shows its user's own things.
fn screenshot(_: InSandbox, to: &Path) -> Result<(), String> {
    // SAFETY: plain calls; the sizes are then the screen's own, whatever the process says.
    let (x, y, w, h) = unsafe {
        SetThreadDpiAwarenessContext(DPI_AWARENESS_CONTEXT_PER_MONITOR_AWARE_V2);
        (
            GetSystemMetrics(SM_XVIRTUALSCREEN),
            GetSystemMetrics(SM_YVIRTUALSCREEN),
            GetSystemMetrics(SM_CXVIRTUALSCREEN),
            GetSystemMetrics(SM_CYVIRTUALSCREEN),
        )
    };
    let (Ok(wide), Ok(high)) = (u32::try_from(w), u32::try_from(h)) else {
        return Err(format!("a screen of {w} x {h}"));
    };
    let mut bgra = vec![0u8; wide as usize * high as usize * 4];
    let mut info = BITMAPINFO {
        bmiHeader: BITMAPINFOHEADER {
            biSize: u32::try_from(size_of::<BITMAPINFOHEADER>()).unwrap(),
            biWidth: w,
            // Negative: the first line is the top one.
            biHeight: -h,
            biPlanes: 1,
            biBitCount: 32,
            biCompression: BI_RGB.0,
            ..Default::default()
        },
        ..Default::default()
    };
    // SAFETY: each object made here is used only here and released once; `bgra` holds the `high`
    // lines of 4 bytes a pixel that `info` asks for.
    let (copied, lines) = unsafe {
        let screen = GetDC(None);
        let memory = CreateCompatibleDC(Some(screen));
        let bitmap = CreateCompatibleBitmap(screen, w, h);
        let before = SelectObject(memory, bitmap.into());
        let copied = BitBlt(memory, 0, 0, w, h, Some(screen), x, y, SRCCOPY | CAPTUREBLT);
        SelectObject(memory, before);
        let pixels = Some(bgra.as_mut_ptr().cast());
        let lines = GetDIBits(memory, bitmap, 0, high, pixels, &mut info, DIB_RGB_COLORS);
        let _ = DeleteObject(bitmap.into());
        let _ = DeleteDC(memory);
        ReleaseDC(None, screen);
        (copied, lines)
    };
    copied.map_err(|e| format!("BitBlt: {e}"))?;
    if lines != h {
        return Err(format!("{lines} of {h} lines"));
    }
    let rgb: Vec<u8> = bgra
        .as_chunks::<4>()
        .0
        .iter()
        .flat_map(|p| [p[2], p[1], p[0]])
        .collect();
    image::save_buffer(to, &rgb, wide, high, image::ColorType::Rgb8).map_err(|e| e.to_string())
}
