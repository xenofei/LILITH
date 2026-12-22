//! `lil dev fetch-tools`: puts the pinned restic in the developer cache (OPS-049, Appendix L).
//!
//! The pin is `tools\pins\restic.toml` in the checkout this `lil` was built from: the version,
//! the release asset's name and SHA-256 (`sha256`), the SHA-256 of the `restic.exe` inside it
//! (`exe_sha256`) and the release signing key's fingerprint. The command downloads the asset
//! from the official release to a temporary name, refuses it unless [`verify`] passes, extracts
//! the exe to a temporary name, refuses it unless its SHA-256 is `exe_sha256`, and only then
//! renames it to [`lil_platform::dev_tool_path`]. A file that doesn't match is deleted and never
//! run. A cached copy that already matches is kept without a download.

use std::fmt;
use std::fs::File;
use std::io::{self, Read as _};
use std::path::{Path, PathBuf};
use std::time::Duration;

use serde::Deserialize;
use sha2::{Digest, Sha256};

use super::root;

/// The tool this command fetches.
const TOOL: &str = "restic";
/// Where restic's official releases are downloaded from: `<base>/v<version>/<asset>`.
const RELEASES: &str = "https://github.com/restic/restic/releases/download";
/// How long the download may take in all.
const DOWNLOAD_TIMEOUT: Duration = Duration::from_secs(600);

/// A pin file, `tools\pins\<tool>.toml`.
#[derive(Debug, Clone, PartialEq, Eq, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Pin {
    /// The release version, as `0.20.0`.
    pub version: String,
    /// The file name of the release's `windows_amd64` asset (a `.zip`).
    pub asset: String,
    /// The asset's SHA-256, 64 lowercase hex characters.
    pub sha256: String,
    /// The SHA-256 of the exe inside the asset.
    pub exe_sha256: String,
    /// The fingerprint of the key that signs the release.
    pub signing_key: String,
}

/// Why a pin file or a file checked against it was refused.
#[derive(Debug)]
pub enum PinError {
    /// The pin file doesn't parse, or a field is missing or malformed.
    Invalid(String),
    /// A file couldn't be read.
    Io { path: PathBuf, source: io::Error },
    /// The file's SHA-256 isn't the pinned one.
    Mismatch {
        path: PathBuf,
        expected: String,
        actual: String,
    },
}

impl fmt::Display for PinError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            PinError::Invalid(why) => write!(f, "the pin file is invalid: {why}"),
            PinError::Io { path, source } => write!(f, "{}: {source}", path.display()),
            PinError::Mismatch {
                path,
                expected,
                actual,
            } => write!(
                f,
                "{} doesn't match its pin (SHA-256 {actual}, pinned {expected})",
                path.display()
            ),
        }
    }
}

impl std::error::Error for PinError {}

impl Pin {
    /// Parses a pin file's text and checks every field's form.
    pub fn parse(text: &str) -> Result<Pin, PinError> {
        let pin: Pin = toml::from_str(text).map_err(|e| PinError::Invalid(e.to_string()))?;
        let invalid = |why: String| Err(PinError::Invalid(why));
        if pin.version.is_empty()
            || !pin
                .version
                .chars()
                .all(|c| c.is_ascii_alphanumeric() || c == '.' || c == '-')
        {
            return invalid(format!("version `{}` isn't a version", pin.version));
        }
        let plain_name = pin
            .asset
            .chars()
            .all(|c| c.is_ascii_alphanumeric() || "._-".contains(c));
        if !plain_name || pin.asset.starts_with('.') || !pin.asset.ends_with(".zip") {
            return invalid(format!("asset `{}` isn't a .zip file name", pin.asset));
        }
        for (field, value) in [("sha256", &pin.sha256), ("exe_sha256", &pin.exe_sha256)] {
            if !is_sha256_hex(value) {
                return invalid(format!(
                    "{field} isn't a SHA-256 (64 lowercase hex characters)"
                ));
            }
        }
        if pin.signing_key.len() != 40
            || !pin
                .signing_key
                .chars()
                .all(|c| c.is_ascii_digit() || c.is_ascii_uppercase() && c.is_ascii_hexdigit())
        {
            return invalid(
                "signing_key isn't a key fingerprint (40 uppercase hex characters)".into(),
            );
        }
        Ok(pin)
    }

    /// The release asset's download address.
    pub fn url(&self) -> String {
        format!("{RELEASES}/v{}/{}", self.version, self.asset)
    }

    /// The exe's name inside the asset: the asset's name with `.exe` for `.zip`.
    pub fn exe_name(&self) -> String {
        format!("{}.exe", self.asset.trim_end_matches(".zip"))
    }
}

/// Checks that `path`'s SHA-256 is the pinned asset's (`pin.sha256`).
pub fn verify(path: &Path, pin: &Pin) -> Result<(), PinError> {
    check_sha256(path, &pin.sha256)
}

/// Checks that `path`'s SHA-256 is the pinned exe's (`pin.exe_sha256`).
pub fn verify_exe(path: &Path, pin: &Pin) -> Result<(), PinError> {
    check_sha256(path, &pin.exe_sha256)
}

fn is_sha256_hex(s: &str) -> bool {
    s.len() == 64
        && s.bytes()
            .all(|b| b.is_ascii_digit() || (b'a'..=b'f').contains(&b))
}

fn check_sha256(path: &Path, expected: &str) -> Result<(), PinError> {
    let io_err = |source| PinError::Io {
        path: path.to_path_buf(),
        source,
    };
    let mut file = File::open(path).map_err(io_err)?;
    let mut hasher = Sha256::new();
    let mut buf = vec![0u8; 1 << 16];
    loop {
        let n = file.read(&mut buf).map_err(io_err)?;
        if n == 0 {
            break;
        }
        hasher.update(&buf[..n]);
    }
    let actual: String = hasher
        .finalize()
        .iter()
        .map(|b| format!("{b:02x}"))
        .collect();
    if actual == expected {
        Ok(())
    } else {
        Err(PinError::Mismatch {
            path: path.to_path_buf(),
            expected: expected.to_string(),
            actual,
        })
    }
}

/// Puts the exe from the downloaded asset `zip` at `dest`: refuses `zip` unless [`verify`]
/// passes, extracts the exe to `<dest>.part`, refuses that unless [`verify_exe`] passes (and
/// deletes it), then renames it to `dest`. On any refusal `dest` is left as it was.
pub fn install(zip: &Path, pin: &Pin, dest: &Path) -> Result<(), PinError> {
    verify(zip, pin)?;
    let part = dest.with_extension("exe.part");
    let io_err = |path: &Path, source| PinError::Io {
        path: path.to_path_buf(),
        source,
    };
    let placed = extract(zip, &pin.exe_name(), &part)
        .map_err(|e| io_err(zip, e))
        .and_then(|()| verify_exe(&part, pin))
        .and_then(|()| std::fs::rename(&part, dest).map_err(|e| io_err(dest, e)));
    if placed.is_err() {
        let _ = std::fs::remove_file(&part);
    }
    placed
}

/// Writes the zip entry `name` to `to`.
fn extract(zip: &Path, name: &str, to: &Path) -> io::Result<()> {
    let mut archive = zip::ZipArchive::new(File::open(zip)?).map_err(io::Error::other)?;
    let mut entry = archive.by_name(name).map_err(io::Error::other)?;
    let mut out = File::create(to)?;
    io::copy(&mut entry, &mut out)?;
    out.sync_all()
}

/// Downloads `url` to `to`, returning the number of bytes written.
fn download(url: &str, to: &Path) -> Result<u64, String> {
    let client = reqwest::blocking::Client::builder()
        .user_agent("lil-dev")
        .timeout(DOWNLOAD_TIMEOUT)
        .build()
        .map_err(|e| format!("couldn't make the HTTP client: {e}"))?;
    let mut response = client
        .get(url)
        .send()
        .and_then(reqwest::blocking::Response::error_for_status)
        .map_err(|e| format!("couldn't download {url}: {e}"))?;
    let mut out = File::create(to).map_err(|e| format!("{}: {e}", to.display()))?;
    let size = response
        .copy_to(&mut out)
        .map_err(|e| format!("couldn't download {url}: {e}"))?;
    out.sync_all()
        .map_err(|e| format!("{}: {e}", to.display()))?;
    Ok(size)
}

/// `lil dev fetch-tools`. Exits 0 when the developer cache holds the pinned restic, 1 when a
/// download didn't match its pin, and 2 when it couldn't run.
pub fn run() -> i32 {
    let fail = |why: String| {
        eprintln!("lil dev fetch-tools: {why}");
        2
    };
    let root = match root::source_root() {
        Ok(root) => root,
        Err(why) => return fail(why),
    };
    let pin_path = root.join("tools").join("pins").join(format!("{TOOL}.toml"));
    let pin = match std::fs::read_to_string(&pin_path)
        .map_err(|e| format!("{}: {e}", pin_path.display()))
        .and_then(|text| Pin::parse(&text).map_err(|e| format!("{}: {e}", pin_path.display())))
    {
        Ok(pin) => pin,
        Err(why) => return fail(why),
    };
    let Some(dest) = lil_platform::dev_tool_path(TOOL) else {
        return fail(format!("{TOOL} has no place in the developer cache"));
    };
    if verify_exe(&dest, &pin).is_ok() {
        println!(
            "{TOOL} {}: {} is already there, matching its pin",
            pin.version,
            dest.display()
        );
        return 0;
    }
    let Some(dir) = dest.parent() else {
        return fail(format!("{} has no folder", dest.display()));
    };
    if let Err(e) = std::fs::create_dir_all(dir) {
        return fail(format!("couldn't make {}: {e}", dir.display()));
    }
    let url = pin.url();
    let zip = dir.join(format!("{}.part", pin.asset));
    println!("Downloading {} from {url}", pin.asset);
    let size = match download(&url, &zip) {
        Ok(size) => size,
        Err(why) => {
            let _ = std::fs::remove_file(&zip);
            return fail(why);
        }
    };
    println!("Downloaded {size} bytes");
    let installed = install(&zip, &pin, &dest);
    let _ = std::fs::remove_file(&zip);
    match installed {
        Ok(()) => {
            println!(
                "{TOOL} {}: {} matches its pin (asset SHA-256 {}, exe SHA-256 {})",
                pin.version,
                dest.display(),
                pin.sha256,
                pin.exe_sha256
            );
            0
        }
        Err(e) => {
            // The rename onto the old exe fails while something runs it.
            let hint = match &e {
                PinError::Io { path, .. } if *path == dest => {
                    "; close LILITH and anything else running restic, then run it again"
                }
                _ => "",
            };
            eprintln!(
                "lil dev fetch-tools: {e}; it was deleted and nothing was put in place{hint}"
            );
            if matches!(e, PinError::Mismatch { .. }) {
                1
            } else {
                2
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::io::Write as _;

    fn sha256_hex(bytes: &[u8]) -> String {
        Sha256::digest(bytes)
            .iter()
            .map(|b| format!("{b:02x}"))
            .collect()
    }

    fn pin_text(sha256: &str, exe_sha256: &str) -> String {
        format!(
            "version = \"0.20.0\"\n\
             asset = \"restic_0.20.0_windows_amd64.zip\"\n\
             sha256 = \"{sha256}\"\n\
             exe_sha256 = \"{exe_sha256}\"\n\
             signing_key = \"CF8F18F2844575973F79D4E191A6868BD3F7A907\"\n"
        )
    }

    /// A zip holding one entry `name` with `content`.
    fn zip_with(path: &Path, name: &str, content: &[u8]) {
        let mut w = zip::ZipWriter::new(File::create(path).unwrap());
        let options = zip::write::SimpleFileOptions::default()
            .compression_method(zip::CompressionMethod::Stored);
        w.start_file(name, options).unwrap();
        w.write_all(content).unwrap();
        w.finish().unwrap();
    }

    #[test] // spec: OPS-049
    fn a_file_with_the_pinned_hash_passes_and_one_changed_byte_fails() {
        let dir = tempfile::tempdir().unwrap();
        let file = dir.path().join("asset.zip");
        let mut bytes = b"the release asset".to_vec();
        std::fs::write(&file, &bytes).unwrap();
        let pin = Pin::parse(&pin_text(&sha256_hex(&bytes), &sha256_hex(b"exe"))).unwrap();
        verify(&file, &pin).unwrap();

        bytes[3] ^= 1;
        std::fs::write(&file, &bytes).unwrap();
        match verify(&file, &pin) {
            Err(PinError::Mismatch {
                expected, actual, ..
            }) => {
                assert_eq!(expected, pin.sha256);
                assert_eq!(actual, sha256_hex(&bytes));
            }
            other => panic!("expected a mismatch, got {other:?}"),
        }
    }

    #[test] // spec: OPS-049
    fn a_pin_file_without_a_hash_or_with_a_malformed_one_fails() {
        let good = sha256_hex(b"x");
        let without: String = pin_text(&good, &good)
            .lines()
            .filter(|l| !l.starts_with("sha256"))
            .map(|l| format!("{l}\n"))
            .collect();
        assert!(matches!(Pin::parse(&without), Err(PinError::Invalid(_))));
        let short = pin_text(&good[..63], &good);
        assert!(matches!(Pin::parse(&short), Err(PinError::Invalid(_))));
        let upper = pin_text(&good.to_uppercase(), &good);
        assert!(matches!(Pin::parse(&upper), Err(PinError::Invalid(_))));
        let no_exe_hash = pin_text(&good, "");
        assert!(matches!(
            Pin::parse(&no_exe_hash),
            Err(PinError::Invalid(_))
        ));
        let unknown = format!("{}extra = 1\n", pin_text(&good, &good));
        assert!(matches!(Pin::parse(&unknown), Err(PinError::Invalid(_))));
        let path_asset = pin_text(&good, &good).replace(
            "\"restic_0.20.0_windows_amd64.zip\"",
            "\"..\\\\restic.zip\"",
        );
        assert!(matches!(Pin::parse(&path_asset), Err(PinError::Invalid(_))));
    }

    #[test] // spec: OPS-049
    fn the_checked_in_pin_parses_and_names_the_windows_asset() {
        let text = std::fs::read_to_string(
            Path::new(env!("CARGO_MANIFEST_DIR")).join("../../tools/pins/restic.toml"),
        )
        .unwrap();
        let pin = Pin::parse(&text).unwrap();
        assert_eq!(pin.version, "0.20.0");
        assert_eq!(pin.asset, "restic_0.20.0_windows_amd64.zip");
        assert_eq!(pin.exe_name(), "restic_0.20.0_windows_amd64.exe");
        assert_eq!(
            pin.url(),
            "https://github.com/restic/restic/releases/download/v0.20.0/restic_0.20.0_windows_amd64.zip"
        );
    }

    #[test] // spec: OPS-049
    fn install_renames_only_an_exe_that_matches_its_pin() {
        let dir = tempfile::tempdir().unwrap();
        let zip = dir.path().join("restic_0.20.0_windows_amd64.zip");
        let dest = dir.path().join("cache").join("restic.exe");
        std::fs::create_dir_all(dest.parent().unwrap()).unwrap();
        let exe = b"MZ the real exe";
        zip_with(&zip, "restic_0.20.0_windows_amd64.exe", exe);
        let zip_hash = sha256_hex(&std::fs::read(&zip).unwrap());

        // The zip matches, the exe inside doesn't: nothing is put in place.
        let wrong = Pin::parse(&pin_text(&zip_hash, &sha256_hex(b"another exe"))).unwrap();
        let err = install(&zip, &wrong, &dest).unwrap_err();
        assert!(matches!(err, PinError::Mismatch { .. }), "{err}");
        assert!(!dest.exists());
        assert!(!dest.with_extension("exe.part").exists());

        // A zip that doesn't match is refused before anything is extracted.
        let other = Pin::parse(&pin_text(&sha256_hex(b"zz"), &sha256_hex(exe))).unwrap();
        assert!(matches!(
            install(&zip, &other, &dest),
            Err(PinError::Mismatch { .. })
        ));
        assert!(!dest.exists());
        assert!(!dest.with_extension("exe.part").exists());

        // Both match: the exe is in place, and an older copy is replaced.
        std::fs::write(&dest, b"old").unwrap();
        let right = Pin::parse(&pin_text(&zip_hash, &sha256_hex(exe))).unwrap();
        install(&zip, &right, &dest).unwrap();
        assert_eq!(std::fs::read(&dest).unwrap(), exe);
        assert!(!dest.with_extension("exe.part").exists());
    }
}
