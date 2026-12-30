//! Windows Hello for the reviewer key and the one-click merge flow (plan 4a Task 28: QA-088,
//! QA-020, QA-036; P4a-R23, P4a-R38).
//!
//! No real Windows Hello: every test injects a fake `HelloPlatform` (the Windows Hello seam), a
//! fake `Unlocker` or a fake `Authenticator`, and uses a temp home. The three modules under test
//! need no GitHub and no git, so this file compiles them in directly, as `hook_patterns.rs`
//! does: `reviewer_key` (the key file and its age encryption), `reviewer_hello` (enrol, status,
//! remove, the unlock order and the authenticator) and `merge_flow` (the flow's order and the
//! merge gate). `lil dev approve`, `lil dev merge` and `lil dev merge-flow` call these same
//! functions; their wiring (the real flow steps and the authenticator's construction) has its
//! own unit tests in `src/dev/reviewer.rs` and `src/dev/merge.rs`.

#[allow(dead_code, reason = "only part of the key module is used here")]
#[path = "../src/dev/reviewer_key.rs"]
mod reviewer_key;

#[allow(dead_code, reason = "the CLI wiring isn't used here")]
#[path = "../src/dev/reviewer_hello.rs"]
mod reviewer_hello;

#[allow(dead_code, reason = "the CLI wiring isn't used here")]
#[path = "../src/dev/merge_flow.rs"]
mod merge_flow;

use std::cell::RefCell;
use std::io;
use std::path::{Path, PathBuf};
use std::rc::Rc;

use merge_flow::{
    BATCH_CHARS, BatchEnd, BatchPr, Facts, FilesError, GUARD_SETTINGS, MergeFlowSteps, MergeGate,
    NO_AUDIT, Outcome, Wait, batch_caps, flow_files, merge_alone, merge_batch, merge_flow,
};
use reviewer_hello::{
    Authenticator, CREDENTIAL, FaceSignIn, HelloFile, HelloPlatform, KeyAuthenticator, NoTerminal,
    PassphraseUnlocker, QUOTE, Route, Unlocker, discard_enrolment_beside, enroll, enrolled_hello,
    hello_age_path_in, hello_file_path_in, presentation, remove, status, unlock_reviewer_key,
};
use reviewer_key::{KeyError, ReviewerKeyFile, encrypt_key_with_work_factor, key_path_in};
use zeroize::Zeroizing;

const PEM: &[u8] =
    b"-----BEGIN PRIVATE KEY-----\nnot a real key, for tests\n-----END PRIVATE KEY-----\n";
const PASS: &str = "correct horse battery";
/// Cheap scrypt for tests; real files use `WORK_FACTOR`.
const LOG_N: u8 = 10;
const CHALLENGE: [u8; 32] = [0x5a; 32];
const KEK: [u8; 32] = [0x11; 32];

/// A shared, ordered record of what happened, across fakes.
type Log = Rc<RefCell<Vec<String>>>;

fn log() -> Log {
    Rc::new(RefCell::new(Vec::new()))
}

fn events(log: &Log) -> Vec<String> {
    log.borrow().clone()
}

// ---- a temp home with the passphrase key -------------------------------------------------------

struct Home {
    _tmp: tempfile::TempDir,
    profile: PathBuf,
}

impl Home {
    fn with_key() -> Self {
        let home = Self::empty();
        ReviewerKeyFile {
            app_id: 123,
            installation_id: 456,
            encrypted_pem: encrypt_key_with_work_factor(PEM, PASS, LOG_N).unwrap(),
        }
        .save(&key_path_in(&home.profile))
        .unwrap();
        home
    }

    fn empty() -> Self {
        let tmp = tempfile::tempdir().unwrap();
        let profile = tmp.path().join("profile");
        std::fs::create_dir_all(&profile).unwrap();
        Self { _tmp: tmp, profile }
    }

    fn key(&self) -> ReviewerKeyFile {
        ReviewerKeyFile::load(&key_path_in(&self.profile)).unwrap()
    }

    fn key_bytes(&self) -> Vec<u8> {
        std::fs::read(key_path_in(&self.profile)).unwrap()
    }

    fn hello_files(&self) -> Vec<PathBuf> {
        [
            hello_file_path_in(&self.profile),
            hello_age_path_in(&self.profile),
        ]
        .into_iter()
        .filter(|p| p.exists())
        .collect()
    }
}

// ---- the Windows Hello seam's fake -------------------------------------------------------------

/// What the fake Windows Hello does when asked to prompt.
#[derive(Clone, Copy, PartialEq)]
enum Answer {
    Ok,
    Cancel,
    Fail,
    /// Windows kept its window behind, and nobody brought it forward within the 120 s
    /// (`lil_platform::hello::front_or_wait`, `ask_then`; Phase B ruling).
    NeverBroughtForward,
    /// Nobody answered in time (`lil_platform::hello::wait_bounded`).
    TimedOut,
}

/// What the owner clicks in the LILITH window that asks before Windows Hello (fix round 2).
#[derive(Clone, Copy, PartialEq, Debug)]
enum Click {
    Accept,
    Deny,
    Close,
    /// Nothing within the 120 s.
    Nothing,
}

struct FakeHello {
    log: Log,
    supported: bool,
    tpm: bool,
    kek: [u8; 32],
    answer: Answer,
    click: Click,
    remove_fails: bool,
    /// Whether the key credential is there when `kek_remove` is asked (it reports that).
    credential_left: bool,
    face: RefCell<FaceSignIn>,
    /// Face sign-in from the click on: turned on while the window waited (Phase B review m2).
    face_after_click: Option<FaceSignIn>,
    /// What the window that owns each prompt showed.
    shown: RefCell<Vec<String>>,
}

impl FakeHello {
    fn new(log: &Log) -> Self {
        Self {
            log: log.clone(),
            supported: true,
            tpm: true,
            kek: KEK,
            answer: Answer::Ok,
            click: Click::Accept,
            remove_fails: false,
            credential_left: false,
            face: RefCell::new(FaceSignIn::Off),
            face_after_click: None,
            shown: RefCell::default(),
        }
    }

    fn with_face(log: &Log, face: FaceSignIn) -> Self {
        Self {
            face: RefCell::new(face),
            ..Self::new(log)
        }
    }

    fn answering(log: &Log, answer: Answer) -> Self {
        Self {
            answer,
            ..Self::new(log)
        }
    }

    fn clicking(log: &Log, click: Click) -> Self {
        Self {
            click,
            ..Self::new(log)
        }
    }

    fn note(&self, what: String) {
        self.log.borrow_mut().push(what);
    }

    /// The window, as `lil_platform::hello::run_in` runs it: with an accept label, the click
    /// (which can only come once the window is in front), and only after an accept click
    /// Windows Hello (logged as `hello:kek_derive`); without, the window in front first.
    fn window(&self, shown: &str, accept: Option<&str>) -> io::Result<()> {
        self.shown.borrow_mut().push(shown.to_string());
        let Some(label) = accept else {
            if self.answer == Answer::NeverBroughtForward {
                return Err(io::Error::new(
                    io::ErrorKind::TimedOut,
                    "the LILITH window wasn't brought forward within 120 s",
                ));
            }
            return Ok(());
        };
        self.note(format!("window:{label}"));
        if self.answer == Answer::NeverBroughtForward {
            self.note("window:never brought forward".into());
            return Err(io::Error::new(
                io::ErrorKind::PermissionDenied,
                "nothing was chosen in the LILITH window in time",
            ));
        }
        let why = match self.click {
            Click::Accept => return Ok(()),
            Click::Deny => "you chose Deny",
            Click::Close => "the LILITH window was closed",
            Click::Nothing => "nothing was chosen in the LILITH window in time",
        };
        self.note(format!("window:refused {:?}", self.click));
        Err(io::Error::new(io::ErrorKind::PermissionDenied, why))
    }

    fn prompt(&self) -> io::Result<()> {
        match self.answer {
            Answer::Ok => Ok(()),
            Answer::Cancel => Err(io::Error::new(io::ErrorKind::Interrupted, "UserCanceled")),
            Answer::Fail => Err(io::Error::other("SecurityDeviceLocked")),
            Answer::NeverBroughtForward => unreachable!("handled by `window`"),
            Answer::TimedOut => Err(io::Error::new(
                io::ErrorKind::TimedOut,
                "the Windows Hello prompt wasn't answered within 120 s, so it was cancelled",
            )),
        }
    }
}

impl HelloPlatform for FakeHello {
    fn supported(&self) -> bool {
        self.supported
    }
    fn hardware_held(&self) -> bool {
        self.tpm
    }
    fn face_sign_in(&self) -> FaceSignIn {
        self.face.borrow().clone()
    }
    fn kek_enroll(&self, credential: &str, shown: &str) -> io::Result<()> {
        self.note(format!("hello:kek_enroll {credential}"));
        self.window(shown, None)?;
        self.prompt()
    }
    fn kek_derive(
        &self,
        credential: &str,
        challenge: &[u8; 32],
        shown: &str,
        accept: Option<&str>,
        ready: &dyn Fn() -> io::Result<()>,
    ) -> io::Result<Zeroizing<[u8; 32]>> {
        self.window(shown, accept)?;
        if let Some(face) = &self.face_after_click {
            *self.face.borrow_mut() = face.clone();
        }
        ready()?;
        self.note(format!(
            "hello:kek_derive {credential} {:02x}",
            challenge[0]
        ));
        self.prompt()?;
        Ok(Zeroizing::new(self.kek))
    }
    fn kek_remove(&self, credential: &str) -> io::Result<bool> {
        self.note(format!("hello:kek_remove {credential}"));
        if self.remove_fails {
            return Err(io::Error::other("Windows Hello is switched off"));
        }
        Ok(self.credential_left)
    }
}

// ---- passphrase prompts --------------------------------------------------------------------------

/// A passphrase prompt that answers `answer` and logs that it was asked.
fn asks<'a>(log: &'a Log, answer: &'a str) -> impl Fn(&str) -> Zeroizing<String> + 'a {
    move |_label| {
        log.borrow_mut().push("passphrase:asked".into());
        Zeroizing::new(answer.to_string())
    }
}

fn never_asked(_label: &str) -> Zeroizing<String> {
    panic!("the passphrase was asked for")
}

fn quiet(_: &str) {}

fn as_is(text: &str) -> String {
    text.to_string()
}

fn enroll_kek(home: &Home, hello: &FakeHello) {
    let l = log();
    enroll(
        &home.profile,
        Route::Kek,
        hello,
        &asks(&l, PASS),
        CHALLENGE,
        LOG_N,
        &quiet,
    )
    .unwrap();
}

/// Unlocks as `lil dev approve` does: Hello first when enrolled, then the passphrase.
fn unlock_like_approve(
    home: &Home,
    hello: &FakeHello,
    ask: &dyn Fn(&str) -> Zeroizing<String>,
    said: &RefCell<Vec<String>>,
) -> Result<Zeroizing<Vec<u8>>, KeyError> {
    let say = |t: &str| said.borrow_mut().push(t.to_string());
    let key = home.key();
    let passphrase = PassphraseUnlocker::new(&key.encrypted_pem, ask);
    let enrolled = enrolled_hello(
        &home.profile,
        hello,
        "LILITH: approve PR #42",
        Some("Approve"),
        &say,
    );
    unlock_reviewer_key(
        enrolled.as_ref().map(|h| h as &dyn Unlocker),
        &passphrase,
        &say,
    )
}

// ---- the Step 1 tests ------------------------------------------------------------------------------

#[test] // spec: QA-088
fn enroll_needs_the_existing_passphrase_key() {
    // No passphrase key: nothing to enrol, and Windows Hello is never asked.
    let home = Home::empty();
    let l = log();
    let hello = FakeHello::new(&l);
    let e = enroll(
        &home.profile,
        Route::Kek,
        &hello,
        &never_asked,
        CHALLENGE,
        LOG_N,
        &quiet,
    )
    .unwrap_err();
    let e = format!("{e:#}");
    assert!(e.contains("reviewer-setup"), "{e}");
    assert!(home.hello_files().is_empty());
    assert!(events(&l).is_empty(), "{:?}", events(&l));

    // A wrong passphrase: nothing is written and Windows Hello is never asked.
    let home = Home::with_key();
    let before = home.key_bytes();
    let l = log();
    let hello = FakeHello::new(&l);
    let e = enroll(
        &home.profile,
        Route::Kek,
        &hello,
        &asks(&l, "not the passphrase"),
        CHALLENGE,
        LOG_N,
        &quiet,
    )
    .unwrap_err();
    assert!(format!("{e:#}").contains("wrong passphrase"), "{e:#}");
    assert!(home.hello_files().is_empty());
    assert_eq!(events(&l), ["passphrase:asked"]);

    // The right one: the passphrase first, then Windows Hello; the Hello files are written and
    // the passphrase file is untouched.
    let l = log();
    let hello = FakeHello::new(&l);
    enroll(
        &home.profile,
        Route::Kek,
        &hello,
        &asks(&l, PASS),
        CHALLENGE,
        LOG_N,
        &quiet,
    )
    .unwrap();
    assert_eq!(
        events(&l),
        [
            "passphrase:asked",
            &format!("hello:kek_enroll {CREDENTIAL}"),
            &format!("hello:kek_derive {CREDENTIAL} 5a"),
        ]
    );
    assert_eq!(home.key_bytes(), before, "the passphrase file changed");
    let file = HelloFile::load(&hello_file_path_in(&home.profile)).unwrap();
    assert_eq!(file.route, Route::Kek);
    assert_eq!(file.credential, CREDENTIAL);
    assert_eq!(file.challenge, CHALLENGE);
    let text = std::fs::read_to_string(hello_file_path_in(&home.profile)).unwrap();
    assert!(text.contains(r#"route = "kek""#), "{text}");
    assert!(text.contains(&"5a".repeat(32)), "{text}");
    // P4a-R23: the PEM under age's scrypt, the passphrase the KEK's lowercase hex.
    let sealed = std::fs::read(hello_age_path_in(&home.profile)).unwrap();
    let kek_hex: String = KEK.iter().map(|b| format!("{b:02x}")).collect();
    assert_eq!(reviewer_key::decrypt_key(&sealed, &kek_hex).unwrap(), PEM);
    // The window that owned both prompts said what they were for.
    assert!(
        hello
            .shown
            .borrow()
            .iter()
            .all(|s| s.contains("set up Windows Hello"))
    );

    // Enrolling again over an enrolment is refused until it is removed.
    let l = log();
    let hello = FakeHello::new(&l);
    assert!(
        enroll(
            &home.profile,
            Route::Kek,
            &hello,
            &asks(&l, PASS),
            CHALLENGE,
            LOG_N,
            &quiet
        )
        .is_err()
    );
}

#[test]
fn a_failed_or_cancelled_enrolment_leaves_nothing_behind() {
    for answer in [
        Answer::Cancel,
        Answer::Fail,
        Answer::NeverBroughtForward,
        Answer::TimedOut,
    ] {
        let home = Home::with_key();
        let before = home.key_bytes();
        let l = log();
        let hello = FakeHello::answering(&l, answer);
        assert!(
            enroll(
                &home.profile,
                Route::Kek,
                &hello,
                &asks(&l, PASS),
                CHALLENGE,
                LOG_N,
                &quiet
            )
            .is_err()
        );
        assert!(home.hello_files().is_empty());
        assert_eq!(home.key_bytes(), before);
        // A credential that may have been created is removed again.
        assert!(events(&l).contains(&format!("hello:kek_remove {CREDENTIAL}")));
    }
    // Not supported: refused before any prompt.
    let home = Home::with_key();
    let l = log();
    let hello = FakeHello {
        supported: false,
        ..FakeHello::new(&l)
    };
    let e = enroll(
        &home.profile,
        Route::Kek,
        &hello,
        &asks(&l, PASS),
        CHALLENGE,
        LOG_N,
        &quiet,
    )
    .unwrap_err();
    assert!(format!("{e:#}").contains("Windows Hello"), "{e:#}");
    assert!(!events(&l).iter().any(|e| e.starts_with("hello:")));
    assert!(home.hello_files().is_empty());
}

#[test] // spec: QA-088
fn approve_uses_hello_when_enrolled() {
    // One Windows Hello signature unlocks the key; the passphrase is never asked.
    let home = Home::with_key();
    enroll_kek(&home, &FakeHello::new(&log()));
    let l = log();
    let hello = FakeHello::new(&l);
    let said = RefCell::new(Vec::new());
    let pem = unlock_like_approve(&home, &hello, &never_asked, &said).unwrap();
    assert_eq!(&pem[..], PEM);
    assert_eq!(
        events(&l),
        [
            "window:Approve".to_string(),
            format!("hello:kek_derive {CREDENTIAL} 5a")
        ]
    );

    // Not enrolled: the passphrase, and Windows Hello is never asked.
    let home = Home::with_key();
    let l = log();
    let hello = FakeHello::new(&l);
    let pem = unlock_like_approve(&home, &hello, &asks(&l, PASS), &said).unwrap();
    assert_eq!(&pem[..], PEM);
    assert_eq!(events(&l), ["passphrase:asked"]);
}

#[test] // spec: QA-088
fn approve_falls_back_to_the_passphrase_when_hello_is_cancelled_or_fails() {
    for answer in [Answer::Cancel, Answer::Fail, Answer::TimedOut] {
        let home = Home::with_key();
        enroll_kek(&home, &FakeHello::new(&log()));
        let l = log();
        let hello = FakeHello::answering(&l, answer);
        let said = RefCell::new(Vec::new());
        let pem = unlock_like_approve(&home, &hello, &asks(&l, PASS), &said).unwrap();
        assert_eq!(&pem[..], PEM);
        let e = events(&l);
        assert_eq!(
            e.last().map(String::as_str),
            Some("passphrase:asked"),
            "{e:?}"
        );
        let said = said.borrow().join("\n");
        assert!(said.contains("passphrase"), "{said}");
        // A wrong passphrase after a failed Hello is still just a wrong passphrase.
        let l = log();
        let hello = FakeHello::answering(&l, answer);
        let r = unlock_like_approve(&home, &hello, &asks(&l, "wrong"), &RefCell::default());
        assert_eq!(r.unwrap_err(), KeyError::WrongPassphrase);
    }
    // A KEK that no longer opens the Hello file (a different credential answered): fallback.
    let home = Home::with_key();
    enroll_kek(&home, &FakeHello::new(&log()));
    let l = log();
    let hello = FakeHello {
        kek: [0x22; 32],
        ..FakeHello::new(&l)
    };
    let pem = unlock_like_approve(&home, &hello, &asks(&l, PASS), &RefCell::default()).unwrap();
    assert_eq!(&pem[..], PEM);
    assert_eq!(events(&l).last().unwrap(), "passphrase:asked");
}

/// QA-088 (I1, Phase B ruling): a Merge window Windows keeps behind flashes and waits; never
/// brought forward in time, it is a refusal, and the passphrase is not asked instead.
#[test] // spec: QA-088
fn a_window_that_cannot_take_the_front_waits_and_then_refuses_without_the_passphrase() {
    let home = Home::with_key();
    enroll_kek(&home, &FakeHello::new(&log()));
    let key = home.key();
    let l = log();
    let hello = FakeHello::answering(&l, Answer::NeverBroughtForward);
    let said = RefCell::new(Vec::new());
    let say = |t: &str| said.borrow_mut().push(t.to_string());
    let enrolled = enrolled_hello(&home.profile, &hello, "m", Some("Merge"), &say).unwrap();
    let ask = asks(&l, PASS);
    let passphrase = PassphraseUnlocker::new(&key.encrypted_pem, &ask);
    let auth = KeyAuthenticator::new(&quiet, &as_is, Some(&enrolled), &passphrase, &say);
    assert_eq!(auth.authenticate("s", "a").unwrap_err(), KeyError::Denied);
    assert_eq!(
        events(&l),
        ["window:Merge", "window:never brought forward"],
        "Windows Hello or the passphrase was asked"
    );
    let said = said.borrow().join("\n");
    assert!(said.contains("nothing was approved or merged"), "{said}");
}

/// QA-088 (I1): a prompt nobody answers in time makes Windows Hello unavailable: the
/// passphrase prompt is used instead; with no terminal, nothing is unlocked.
#[test] // spec: QA-088
fn an_unanswered_prompt_falls_back_or_refuses() {
    {
        let answer = Answer::TimedOut;
        let home = Home::with_key();
        enroll_kek(&home, &FakeHello::new(&log()));
        let key = home.key();

        // At a terminal: the passphrase.
        let l = log();
        let hello = FakeHello::answering(&l, answer);
        let enrolled = enrolled_hello(&home.profile, &hello, "m", Some("Merge"), &quiet).unwrap();
        let ask = asks(&l, PASS);
        let passphrase = PassphraseUnlocker::new(&key.encrypted_pem, &ask);
        let auth = KeyAuthenticator::new(&quiet, &as_is, Some(&enrolled), &passphrase, &quiet);
        assert_eq!(&auth.authenticate("s", "a").unwrap()[..], PEM);
        assert_eq!(events(&l).last().unwrap(), "passphrase:asked");

        // No terminal: refused; the passphrase is never asked.
        let l = log();
        let hello = FakeHello::answering(&l, answer);
        let said = RefCell::new(Vec::new());
        let say = |t: &str| said.borrow_mut().push(t.to_string());
        let enrolled = enrolled_hello(&home.profile, &hello, "m", Some("Merge"), &say).unwrap();
        let no_terminal = NoTerminal { say: &say };
        let auth = KeyAuthenticator::new(&quiet, &as_is, Some(&enrolled), &no_terminal, &say);
        assert_eq!(
            auth.authenticate("s", "a").unwrap_err(),
            KeyError::Unavailable
        );
        assert!(!events(&l).contains(&"passphrase:asked".to_string()));
        let said = said.borrow().join("\n");
        assert!(said.contains("Windows Hello isn't used"), "{said}");
        assert!(said.contains("no terminal"), "{said}");
    }
}

/// P4a-R38 (I2): the window that owns the Windows Hello prompt shows the summary and the audit,
/// as the authenticator's renderer made them, the agent's lines quoted.
#[test] // spec: QA-036, QA-088
fn the_window_that_owns_the_prompt_shows_the_summary_and_the_audit() {
    let home = Home::with_key();
    enroll_kek(&home, &FakeHello::new(&log()));
    let key = home.key();
    let l = log();
    let hello = FakeHello::new(&l);
    let enrolled = enrolled_hello(
        &home.profile,
        &hello,
        "LILITH: merge PR #42",
        Some("Merge"),
        &quiet,
    )
    .unwrap();
    let passphrase = PassphraseUnlocker::new(&key.encrypted_pem, &never_asked);
    let render = |t: &str| t.replace('\u{1b}', "\\u{1b}");
    let shown_in_terminal = RefCell::new(Vec::new());
    let show = |t: &str| shown_in_terminal.borrow_mut().push(t.to_string());
    let auth = KeyAuthenticator::new(&show, &render, Some(&enrolled), &passphrase, &quiet);
    auth.authenticate("SUMMARY TEXT\u{1b}[2J", "AUDIT LINE 1\nAUDIT LINE 2")
        .unwrap();
    let windows = hello.shown.borrow();
    assert_eq!(windows.len(), 1);
    let window = &windows[0];
    assert!(window.contains("SUMMARY TEXT\\u{1b}[2J"), "{window}");
    assert!(!window.contains('\u{1b}'), "{window}");
    assert!(window.contains(&format!("{QUOTE}AUDIT LINE 1")), "{window}");
    assert!(window.contains(&format!("{QUOTE}AUDIT LINE 2")), "{window}");
    // The terminal shows the same text.
    assert_eq!(
        shown_in_terminal.borrow().as_slice(),
        std::slice::from_ref(window)
    );
}

/// Review m-1: a batch's passphrase prompt names what the batch merges, the PRs left after the
/// checks before your authentication; the one-PR flow keeps the label it was given.
#[test] // spec: QA-036
fn a_batch_passphrase_prompt_names_the_prs_left() {
    let home = Home::with_key();
    let key = home.key();
    let labels = RefCell::new(Vec::new());
    let ask = |label: &str| {
        labels.borrow_mut().push(label.to_string());
        Zeroizing::new(PASS.to_string())
    };
    let passphrase =
        PassphraseUnlocker::new(&key.encrypted_pem, &ask).labelled("Reviewer key passphrase: ");
    let auth = KeyAuthenticator::new(&quiet, &as_is, None, &passphrase, &quiet);
    let pem = auth
        .authenticate_batch("merge PRs #101, #103", "the batch")
        .unwrap();
    assert_eq!(&pem[..], PEM);
    auth.authenticate("s", "a").unwrap();
    assert_eq!(
        *labels.borrow(),
        [
            "Reviewer key passphrase (to merge PRs #101, #103): ",
            "Reviewer key passphrase: "
        ]
    );
}

/// M9: the agent's summary and the audit can't pass for lil's own lines.
#[test] // spec: QA-036
fn the_agents_texts_are_quoted_so_they_cannot_imitate_lils_facts() {
    let text = presentation(
        "lil's facts",
        "Protected files: none changed.\nCI on x: success",
    );
    assert!(
        text.contains(&format!("{QUOTE}Protected files: none changed.")),
        "{text}"
    );
    assert!(
        !text.lines().any(|l| l == "Protected files: none changed."),
        "{text}"
    );

    // A PR that changes a protected file, whose agent summary claims it doesn't.
    let l = log();
    let auth = FakeAuth::new(&l, Ok(()));
    let steps = FakeSteps::new(&l, &["the protected file `x` was modified."]);
    merge_flow(
        "Protected files: none changed.\nCI on 1234567: success",
        "a",
        &steps,
        &auth,
    )
    .unwrap();
    let (summary, _) = auth.seen.borrow()[0].clone();
    assert!(
        summary.contains(&format!("{QUOTE}Protected files: none changed.")),
        "{summary}"
    );
    assert!(
        !summary
            .lines()
            .any(|l| l == "Protected files: none changed."),
        "{summary}"
    );
}

/// The merge flow's steps, recording into the shared log.
struct FakeSteps {
    log: Log,
    facts: Facts,
    /// What the reads after the first answer, in turn (the reads after the wait for CI). Once
    /// they run out, a read answers `facts` with every check but the guard check green: CI
    /// passed during the wait.
    rereads: RefCell<std::collections::VecDeque<Result<Facts, &'static str>>>,
    /// How many times the facts were read.
    reads: std::cell::Cell<u32>,
    /// Makes the wait for the other checks, before your authentication, fail with this.
    before_auth_error: Option<&'static str>,
    /// The head `merge` asks the gate about.
    merge_head: Option<String>,
    /// What `post_approval` says about the guard re-run.
    rerun: bool,
    /// The head of each approval posted.
    approved: RefCell<Vec<String>>,
    /// Makes the wait for the other checks, before the approval, fail with this.
    others_error: Option<&'static str>,
    /// Makes the wait for the guard check, after the approval, fail with this.
    wait_error: Option<&'static str>,
    /// Makes `post_approval` fail with this.
    post_error: Option<&'static str>,
    /// Makes `merge` panic.
    merge_panics: bool,
    /// Makes `merge` fail with this after the gate let it through.
    merge_error: Option<&'static str>,
    /// Makes `withdraw_approval` fail.
    withdraw_fails: bool,
    /// Makes `withdraw_approval` panic.
    withdraw_panics: bool,
    /// Ctrl+C comes during the second read of the facts.
    ctrl_c_on_reread: bool,
    /// Whether Ctrl+C came.
    ctrl_c: std::cell::Cell<bool>,
    /// A batch's PR ([`FakeSteps::numbered`]): the events that don't name the PR end with
    /// ` #<PR>`, and the merge commit starts with it.
    tagged: bool,
    /// The PR `merge` asks the gate about, when not its own.
    merge_pr: Option<u64>,
    /// Ctrl+C comes during the wait before your authentication, which then stops.
    ctrl_c_in_before_auth_wait: bool,
    /// Ctrl+C comes during the merge, after GitHub merged.
    ctrl_c_on_merge: bool,
}

impl FakeSteps {
    fn new(log: &Log, protected: &[&str]) -> Self {
        Self {
            log: log.clone(),
            facts: Facts {
                pr: 42,
                title: "Add the thing".into(),
                author: "an-agent".into(),
                base_ref: "main".into(),
                head_ref: "p4a-t28-hello".into(),
                head: "1234567890abcdef1234567890abcdef12345678".into(),
                files: vec!["crates/lil-cli/src/dev/merge.rs".into(), "README.md".into()],
                protected: protected.iter().map(|s| s.to_string()).collect(),
                checks: vec![("every-push".into(), "success".into())],
                already_approved: false,
                bug_fixes: Vec::new(),
            },
            rereads: RefCell::default(),
            reads: std::cell::Cell::new(0),
            before_auth_error: None,
            merge_head: None,
            rerun: true,
            approved: RefCell::default(),
            others_error: None,
            wait_error: None,
            post_error: None,
            merge_panics: false,
            merge_error: None,
            withdraw_fails: false,
            withdraw_panics: false,
            ctrl_c_on_reread: false,
            ctrl_c: std::cell::Cell::new(false),
            tagged: false,
            merge_pr: None,
            ctrl_c_in_before_auth_wait: false,
            ctrl_c_on_merge: false,
        }
    }

    /// PR `pr` of a batch, with its own head (starting with the PR, padded to 7 digits) and two
    /// files of its own.
    fn numbered(log: &Log, pr: u64) -> Self {
        let mut steps = Self::new(log, &[]);
        steps.facts.pr = pr;
        steps.facts.title = format!("PR {pr}'s change");
        steps.facts.head = head_of(pr);
        steps.facts.files = vec![format!("src/pr{pr}.rs"), format!("docs/pr{pr}.md")];
        steps.tagged = true;
        steps
    }

    /// `event`, with ` #<PR>` for a batch's PR.
    fn event(&self, event: &str) -> String {
        if self.tagged {
            format!("{event} #{}", self.facts.pr)
        } else {
            event.to_string()
        }
    }
}

/// A batch PR's head commit.
fn head_of(pr: u64) -> String {
    format!("{pr:07}890abcdef1234567890abcdef12345678")
}

impl MergeFlowSteps for FakeSteps {
    fn facts(&self) -> anyhow::Result<Facts> {
        self.log.borrow_mut().push(self.event("steps:facts"));
        let reads = self.reads.get();
        self.reads.set(reads + 1);
        if reads > 0 && self.ctrl_c_on_reread {
            self.ctrl_c.set(true);
        }
        if reads == 0 {
            return Ok(self.facts.clone());
        }
        match self.rereads.borrow_mut().pop_front() {
            Some(Ok(facts)) => Ok(facts),
            Some(Err(e)) => Err(anyhow::anyhow!("{e}")),
            None => {
                let mut green = self.facts.clone();
                for (name, state) in &mut green.checks {
                    if name != "protected-test-check" {
                        *state = "success".into();
                    }
                }
                Ok(green)
            }
        }
    }
    fn post_approval(&self, pem: &[u8], facts: &Facts) -> anyhow::Result<bool> {
        assert_eq!(pem, PEM);
        self.log
            .borrow_mut()
            .push(format!("steps:post_approval {}", facts.pr));
        if let Some(e) = self.post_error {
            return Err(anyhow::anyhow!("{e}"));
        }
        self.approved.borrow_mut().push(facts.head.clone());
        Ok(self.rerun)
    }
    fn wait_for_checks(&self, _facts: &Facts, wait: Wait) -> anyhow::Result<()> {
        let (event, error) = match wait {
            Wait::BeforeAuth => ("steps:wait before-auth".to_string(), self.before_auth_error),
            Wait::Others => ("steps:wait others".to_string(), self.others_error),
            Wait::Guard { rerun } => (format!("steps:wait guard rerun={rerun}"), self.wait_error),
        };
        self.log.borrow_mut().push(self.event(&event));
        if wait == Wait::BeforeAuth && self.ctrl_c_in_before_auth_wait {
            self.ctrl_c.set(true);
            anyhow::bail!(
                "stopped by Ctrl+C while waiting for CI; nothing was asked, approved or merged"
            );
        }
        match error {
            Some(e) => Err(anyhow::anyhow!("{e}")),
            None => Ok(()),
        }
    }
    fn merge(&self, gate: &dyn MergeGate) -> anyhow::Result<String> {
        let head = self.merge_head.as_deref().unwrap_or(&self.facts.head);
        let pr = self.merge_pr.unwrap_or(self.facts.pr);
        gate.authorize(&subject(pr, head))
            .map_err(|e| anyhow::anyhow!("{e}"))?;
        if let Some(e) = self.merge_error {
            return Err(anyhow::anyhow!("{e}"));
        }
        assert!(!self.merge_panics, "a bug in the merge step");
        self.log.borrow_mut().push(self.event("steps:merge"));
        if self.ctrl_c_on_merge {
            self.ctrl_c.set(true);
        }
        if self.tagged {
            return Ok(format!("{:07}feedface", self.facts.pr));
        }
        Ok("feedface".into())
    }
    fn interrupted(&self) -> bool {
        self.ctrl_c.get()
    }
    fn waits_before_auth_over(&self) {
        self.log
            .borrow_mut()
            .push(self.event("steps:waits-before-auth-over"));
    }
    fn withdraw_approval(&self, pem: &[u8], facts: &Facts) -> anyhow::Result<String> {
        assert_eq!(pem, PEM);
        self.log
            .borrow_mut()
            .push(format!("steps:withdraw {}", &facts.head[..7]));
        assert!(!self.withdraw_panics, "a bug in the withdrawal");
        if self.withdraw_fails {
            anyhow::bail!("HTTP 403 from GitHub");
        }
        Ok(format!(
            "the reviewer App's approval of {} was withdrawn and protected-test-check now reports failure",
            &facts.head[..7]
        ))
    }
}

/// An authenticator that records what it was shown and answers `answer`.
struct FakeAuth {
    log: Log,
    seen: RefCell<Vec<(String, String)>>,
    /// What each batch authentication showed.
    batch_seen: RefCell<Vec<String>>,
    /// What each batch authentication was for ("merge PRs #101, #103").
    batch_what: RefCell<Vec<String>>,
    answer: Result<(), KeyError>,
}

impl FakeAuth {
    fn new(log: &Log, answer: Result<(), KeyError>) -> Self {
        Self {
            log: log.clone(),
            seen: RefCell::default(),
            batch_seen: RefCell::default(),
            batch_what: RefCell::default(),
            answer,
        }
    }
}

impl Authenticator for FakeAuth {
    fn authenticate(&self, summary: &str, audit: &str) -> Result<Zeroizing<Vec<u8>>, KeyError> {
        self.log.borrow_mut().push("auth".into());
        self.seen
            .borrow_mut()
            .push((summary.to_string(), audit.to_string()));
        self.answer.map(|()| Zeroizing::new(PEM.to_vec()))
    }
    fn authenticate_batch(&self, what: &str, shown: &str) -> Result<Zeroizing<Vec<u8>>, KeyError> {
        self.log.borrow_mut().push("auth".into());
        self.batch_seen.borrow_mut().push(shown.to_string());
        self.batch_what.borrow_mut().push(what.to_string());
        self.answer.map(|()| Zeroizing::new(PEM.to_vec()))
    }
}

#[test] // spec: QA-088, QA-020
fn no_network_call_before_the_key_is_unlocked() {
    // Through Windows Hello: nothing that uses the key or changes anything on GitHub happens
    // before the key is unlocked; only the read-only facts come first.
    let home = Home::with_key();
    enroll_kek(&home, &FakeHello::new(&log()));
    let l = log();
    let hello = FakeHello::new(&l);
    let key = home.key();
    let passphrase = PassphraseUnlocker::new(&key.encrypted_pem, &never_asked);
    let enrolled = enrolled_hello(
        &home.profile,
        &hello,
        "LILITH: merge PR #42",
        Some("Merge"),
        &quiet,
    )
    .unwrap();
    let auth = KeyAuthenticator::new(&quiet, &as_is, Some(&enrolled), &passphrase, &quiet);
    let steps = FakeSteps::new(&l, &["the protected file `x` was modified."]);
    merge_flow("the change", "the audit", &steps, &auth).unwrap();
    assert_eq!(
        events(&l),
        [
            "steps:facts".to_string(),
            "steps:wait before-auth".into(),
            "steps:facts".into(),
            "window:Merge".into(),
            format!("hello:kek_derive {CREDENTIAL} 5a"),
            "steps:wait others".into(),
            "steps:post_approval 42".into(),
            "steps:wait guard rerun=true".into(),
            "steps:merge".into(),
        ]
    );

    // Hello fails and the passphrase is wrong: nothing after the facts.
    let l = log();
    let hello = FakeHello::answering(&l, Answer::Fail);
    let wrong = asks(&l, "not it");
    let passphrase = PassphraseUnlocker::new(&key.encrypted_pem, &wrong);
    let enrolled = enrolled_hello(
        &home.profile,
        &hello,
        "LILITH: merge PR #42",
        Some("Merge"),
        &quiet,
    )
    .unwrap();
    let auth = KeyAuthenticator::new(&quiet, &as_is, Some(&enrolled), &passphrase, &quiet);
    let steps = FakeSteps::new(&l, &["the protected file `x` was modified."]);
    assert!(merge_flow("the change", "the audit", &steps, &auth).is_err());
    assert_eq!(
        events(&l),
        [
            "steps:facts".to_string(),
            "steps:wait before-auth".into(),
            "steps:facts".into(),
            "window:Merge".into(),
            format!("hello:kek_derive {CREDENTIAL} 5a"),
            "passphrase:asked".into(),
        ]
    );
}

#[test] // spec: QA-088
fn status_names_the_route_and_whether_the_key_is_hardware_held() {
    let l = log();
    let text = |home: &Home, hello: &FakeHello| status(&home.profile, hello).join("\n");

    let home = Home::with_key();
    let none = text(&home, &FakeHello::new(&l));
    assert!(none.contains("not enrolled"), "{none}");
    assert!(
        none.contains(&key_path_in(&home.profile).display().to_string()),
        "{none}"
    );

    enroll_kek(&home, &FakeHello::new(&log()));
    let with_tpm = text(&home, &FakeHello::new(&l));
    assert!(with_tpm.contains("KEK"), "{with_tpm}");
    // A TPM's presence doesn't prove this key is in it (Task 28 review, M1).
    assert!(with_tpm.contains("hardware-held: probably"), "{with_tpm}");
    assert!(with_tpm.contains("TPM"), "{with_tpm}");
    let no_tpm = text(
        &home,
        &FakeHello {
            tpm: false,
            ..FakeHello::new(&l)
        },
    );
    assert!(no_tpm.contains("KEK"), "{no_tpm}");
    assert!(no_tpm.contains("hardware-held: no"), "{no_tpm}");

    for t in [&none, &with_tpm, &no_tpm] {
        assert!(!t.contains("hardware-bound"), "{t}");
        assert!(!t.contains("hardware-held: yes"), "{t}");
    }
    // Status never prompts.
    assert!(!events(&l).iter().any(|e| e.contains("derive")));
}

/// Owner decision 2026-10-24: Windows Hello unlocks the reviewer key only while face sign-in is
/// off. On (Phase B review I1): at approve or merge time LILITH removes its enrolment (both
/// files and the credential; the passphrase file stays), uses the passphrase and says how to
/// re-enrol. Unknown: nothing is removed, the passphrase is used with a warning. `enroll`
/// refuses before asking anything, and `status` shows it.
#[test] // spec: QA-088
fn windows_hello_is_used_only_while_face_sign_in_is_off() {
    for face in [FaceSignIn::On, FaceSignIn::Unknown("WinBio said no".into())] {
        // Enrolled while face was off; now it is on (or can't be told).
        let home = Home::with_key();
        let key_before = home.key_bytes();
        enroll_kek(&home, &FakeHello::new(&log()));
        let l = log();
        let hello = FakeHello::with_face(&l, face.clone());
        let said = RefCell::new(Vec::new());
        let pem = unlock_like_approve(&home, &hello, &asks(&l, PASS), &said).unwrap();
        assert_eq!(&pem[..], PEM);
        let said = said.borrow().join("\n");
        assert!(said.contains("face sign-in"), "{said}");
        assert_eq!(home.key_bytes(), key_before, "the passphrase file changed");
        if face == FaceSignIn::On {
            // All three removed, then the passphrase; Windows Hello never raised.
            assert_eq!(
                events(&l),
                [
                    format!("hello:kek_remove {CREDENTIAL}"),
                    "passphrase:asked".to_string()
                ]
            );
            assert!(home.hello_files().is_empty(), "{:?}", home.hello_files());
            assert!(
                said.contains("Settings > Accounts > Sign-in options"),
                "{said}"
            );
            assert!(said.contains("lil dev reviewer-hello enroll"), "{said}");
        } else {
            // Unknown: nothing removed.
            assert_eq!(events(&l), ["passphrase:asked"], "{face:?}");
            assert_eq!(home.hello_files().len(), 2);
        }

        let text = status(&home.profile, &hello).join("\n");
        assert!(text.contains("Face sign-in: "), "{text}");
        assert!(!text.contains("Face sign-in: off"), "{text}");

        // `enroll` refuses before the passphrase or Windows Hello is asked.
        let home = Home::with_key();
        let l = log();
        let e = enroll(
            &home.profile,
            Route::Kek,
            &FakeHello::with_face(&l, face.clone()),
            &never_asked,
            CHALLENGE,
            LOG_N,
            &quiet,
        )
        .unwrap_err();
        assert!(format!("{e:#}").contains("face sign-in"), "{e:#}");
        assert!(events(&l).is_empty(), "{:?}", events(&l));
        assert!(home.hello_files().is_empty());
    }
    // Off: status says Windows Hello can unlock the key.
    let home = Home::with_key();
    let text = status(&home.profile, &FakeHello::new(&log())).join("\n");
    assert!(text.contains("Face sign-in: off"), "{text}");

    // `status` with face sign-in on removes the enrolment too.
    let home = Home::with_key();
    enroll_kek(&home, &FakeHello::new(&log()));
    let l = log();
    let text = status(&home.profile, &FakeHello::with_face(&l, FaceSignIn::On)).join("\n");
    assert!(text.contains("Face sign-in: on"), "{text}");
    assert!(text.contains("not enrolled"), "{text}");
    assert!(home.hello_files().is_empty());
    assert_eq!(events(&l), [format!("hello:kek_remove {CREDENTIAL}")]);
}

/// Phase B re-review N1: face sign-in on, but removing the credential fails. The passphrase is
/// still used and the advice is to run `remove`; that `remove` then removes the credential left
/// behind although both files are already gone.
#[test] // spec: QA-088
fn a_credential_left_behind_by_a_failed_removal_is_removed_by_remove() {
    let home = Home::with_key();
    enroll_kek(&home, &FakeHello::new(&log()));
    let l = log();
    let hello = FakeHello {
        remove_fails: true,
        ..FakeHello::with_face(&l, FaceSignIn::On)
    };
    let said = RefCell::new(Vec::new());
    let pem = unlock_like_approve(&home, &hello, &asks(&l, PASS), &said).unwrap();
    assert_eq!(&pem[..], PEM);
    assert_eq!(events(&l).last().unwrap(), "passphrase:asked");
    let said = said.borrow().join("\n");
    assert!(said.contains("lil dev reviewer-hello remove"), "{said}");
    assert!(home.hello_files().is_empty());

    // The advice works: no files, but the credential is still there and goes.
    let l = log();
    let hello = FakeHello {
        credential_left: true,
        ..FakeHello::new(&l)
    };
    let removed = remove(&home.profile, &hello).unwrap();
    assert_eq!(events(&l), [format!("hello:kek_remove {CREDENTIAL}")]);
    assert_eq!(
        removed,
        [format!("the Windows Hello key credential {CREDENTIAL}")]
    );
    // Nothing enrolled and no credential: still asked, nothing reported, no error even if
    // Windows Hello is off.
    let l = log();
    let hello = FakeHello {
        remove_fails: true,
        ..FakeHello::new(&l)
    };
    assert!(remove(&home.profile, &hello).unwrap().is_empty());
    assert_eq!(events(&l), [format!("hello:kek_remove {CREDENTIAL}")]);
}

/// Phase B review m2: the face check runs again right before Windows Hello is raised. Face
/// sign-in turned on while the window waited: the enrolment is removed, Windows Hello isn't
/// raised, and the passphrase is asked.
#[test] // spec: QA-088
fn face_sign_in_is_checked_again_right_before_the_prompt() {
    let home = Home::with_key();
    enroll_kek(&home, &FakeHello::new(&log()));
    let l = log();
    let hello = FakeHello {
        face_after_click: Some(FaceSignIn::On),
        ..FakeHello::new(&l)
    };
    let said = RefCell::new(Vec::new());
    let pem = unlock_like_approve(&home, &hello, &asks(&l, PASS), &said).unwrap();
    assert_eq!(&pem[..], PEM);
    assert_eq!(
        events(&l),
        [
            "window:Approve".to_string(),
            format!("hello:kek_remove {CREDENTIAL}"),
            "passphrase:asked".to_string()
        ]
    );
    assert!(home.hello_files().is_empty());
    let said = said.borrow().join("\n");
    assert!(said.contains("face sign-in is on"), "{said}");
}

#[test] // spec: QA-088
fn remove_deletes_the_hello_files_and_the_credential_and_keeps_the_passphrase_file() {
    let home = Home::with_key();
    let before = home.key_bytes();
    enroll_kek(&home, &FakeHello::new(&log()));
    assert_eq!(home.hello_files().len(), 2);
    let l = log();
    remove(&home.profile, &FakeHello::new(&l)).unwrap();
    assert!(home.hello_files().is_empty());
    assert_eq!(events(&l), [format!("hello:kek_remove {CREDENTIAL}")]);
    assert_eq!(home.key_bytes(), before);
    // Removing again is fine: the credential is still asked for (re-review N1), finds none,
    // and nothing is reported.
    let l = log();
    assert!(
        remove(&home.profile, &FakeHello::new(&l))
            .unwrap()
            .is_empty()
    );
    assert_eq!(events(&l), [format!("hello:kek_remove {CREDENTIAL}")]);

    // M5: a credential that can't be removed doesn't keep the files.
    let home = Home::with_key();
    let before = home.key_bytes();
    enroll_kek(&home, &FakeHello::new(&log()));
    let hello = FakeHello {
        remove_fails: true,
        ..FakeHello::new(&log())
    };
    let e = format!("{:#}", remove(&home.profile, &hello).unwrap_err());
    assert!(e.contains("files are removed"), "{e}");
    assert!(home.hello_files().is_empty());
    assert_eq!(home.key_bytes(), before);
}

/// M3: a new key from `reviewer-setup` takes the old enrolment's files with it.
#[test] // spec: QA-088
fn a_new_reviewer_key_discards_the_old_enrolment() {
    let home = Home::with_key();
    enroll_kek(&home, &FakeHello::new(&log()));
    let removed = discard_enrolment_beside(&key_path_in(&home.profile)).unwrap();
    assert_eq!(removed.len(), 2);
    assert!(home.hello_files().is_empty());
    assert!(key_path_in(&home.profile).exists());
    assert!(
        discard_enrolment_beside(&key_path_in(&home.profile))
            .unwrap()
            .is_empty()
    );
}

#[test] // spec: QA-088
fn a_damaged_hello_file_never_blocks_the_passphrase_path() {
    type Damage = fn(&Path);
    let damages: &[(&str, Damage)] = &[
        ("not TOML", |p| {
            std::fs::write(hello_file_path_in(p), "{{{").unwrap()
        }),
        ("an unknown key", |p| {
            let mut t = std::fs::read_to_string(hello_file_path_in(p)).unwrap();
            t.push_str("extra = 1\n");
            std::fs::write(hello_file_path_in(p), t).unwrap();
        }),
        ("an unknown route", |p| {
            let t = std::fs::read_to_string(hello_file_path_in(p)).unwrap();
            std::fs::write(hello_file_path_in(p), t.replace("\"kek\"", "\"tpm\"")).unwrap();
        }),
        ("the DPAPI route, which isn't built", |p| {
            let t = std::fs::read_to_string(hello_file_path_in(p)).unwrap();
            std::fs::write(hello_file_path_in(p), t.replace("\"kek\"", "\"dpapi\"")).unwrap();
        }),
        ("a short challenge", |p| {
            let t = std::fs::read_to_string(hello_file_path_in(p)).unwrap();
            std::fs::write(hello_file_path_in(p), t.replace(&"5a".repeat(32), "5a5a")).unwrap();
        }),
        ("another credential", |p| {
            let t = std::fs::read_to_string(hello_file_path_in(p)).unwrap();
            std::fs::write(hello_file_path_in(p), t.replace(CREDENTIAL, "someone-else")).unwrap();
        }),
        ("no sealed key", |p| {
            std::fs::remove_file(hello_age_path_in(p)).unwrap()
        }),
        ("a damaged sealed key", |p| {
            std::fs::write(hello_age_path_in(p), b"garbage").unwrap()
        }),
        ("a folder in place of the file", |p| {
            std::fs::remove_file(hello_file_path_in(p)).unwrap();
            std::fs::create_dir(hello_file_path_in(p)).unwrap();
        }),
    ];
    for (what, damage) in damages {
        let home = Home::with_key();
        enroll_kek(&home, &FakeHello::new(&log()));
        damage(&home.profile);
        let l = log();
        let hello = FakeHello::new(&l);
        let said = RefCell::new(Vec::new());
        let pem = unlock_like_approve(&home, &hello, &asks(&l, PASS), &said)
            .unwrap_or_else(|e| panic!("{what}: {e}"));
        assert_eq!(&pem[..], PEM, "{what}");
        assert_eq!(events(&l).last().unwrap(), "passphrase:asked", "{what}");
        // Status says so instead of failing, and remove cleans it up.
        let s = status(&home.profile, &hello).join("\n");
        assert!(s.contains("damaged"), "{what}: {s}");
        remove(&home.profile, &hello).unwrap_or_else(|e| panic!("{what}: {e:#}"));
        assert!(home.hello_files().is_empty(), "{what}");
    }
}

#[test] // spec: QA-036, QA-088
fn merge_flow_shows_the_summary_and_the_audit_before_authenticating() {
    for protected in [&["the protected file `x` was modified."][..], &[]] {
        let l = log();
        let auth = FakeAuth::new(&l, Ok(()));
        let steps = FakeSteps::new(&l, protected);
        merge_flow("Adds the thing.", "Reviewed: looks right.", &steps, &auth).unwrap();
        let seen = auth.seen.borrow();
        assert_eq!(seen.len(), 1, "authenticated once");
        let (summary, audit) = &seen[0];
        assert!(summary.contains("Adds the thing."), "{summary}");
        assert!(summary.contains("PR #42"), "{summary}");
        assert!(summary.contains("1234567"), "{summary}");
        assert!(summary.contains("README.md"), "{summary}");
        assert!(summary.contains("every-push"), "{summary}");
        // Fix round 2: the title, author, base and head branch, as GitHub reports them.
        for detail in ["Add the thing", "an-agent", "main", "p4a-t28-hello"] {
            assert!(summary.contains(detail), "{detail}: {summary}");
        }
        for p in protected {
            assert!(summary.contains(p), "{summary}");
        }
        assert_eq!(audit, "Reviewed: looks right.");
        let e = events(&l);
        let auth_at = e.iter().position(|x| x == "auth").unwrap();
        assert_eq!(
            &e[..auth_at],
            ["steps:facts", "steps:wait before-auth", "steps:facts"],
            "{e:?}"
        );
        assert_eq!(e.last().unwrap(), "steps:merge");
        // The approval is posted on every merge, protected files or not (owner decision
        // 2026-10-26), and a failed guard check is waited on after its re-run was asked for (M8).
        assert!(e.contains(&"steps:post_approval 42".to_string()), "{e:?}");
        assert!(
            e.contains(&"steps:wait guard rerun=true".to_string()),
            "{e:?}"
        );
    }
    // The real authenticator shows both texts before it unlocks anything.
    let home = Home::with_key();
    enroll_kek(&home, &FakeHello::new(&log()));
    let l = log();
    let hello = FakeHello::new(&l);
    let key = home.key();
    let passphrase = PassphraseUnlocker::new(&key.encrypted_pem, &never_asked);
    let enrolled = enrolled_hello(&home.profile, &hello, "m", Some("Merge"), &quiet).unwrap();
    let shown = |t: &str| l.borrow_mut().push(format!("shown:{t}"));
    let auth = KeyAuthenticator::new(&shown, &as_is, Some(&enrolled), &passphrase, &quiet);
    auth.authenticate("SUMMARY TEXT", "AUDIT TEXT").unwrap();
    let e = events(&l);
    assert!(e[0].starts_with("shown:"), "{e:?}");
    assert!(
        e[0].contains("SUMMARY TEXT") && e[0].contains("AUDIT TEXT"),
        "{e:?}"
    );
    assert_eq!(e[1], "window:Merge", "{e:?}");
    assert!(e[2].starts_with("hello:kek_derive"), "{e:?}");
}

#[test] // spec: QA-036
fn merge_flow_merges_nothing_without_authentication() {
    // Neither the flow nor `lil dev merge` on its own approves or merges anything without your
    // authentication, protected files or not.
    for protected in [&["the protected file `x` was modified."][..], &[]] {
        for alone in [false, true] {
            for answer in [
                KeyError::Cancelled,
                KeyError::WrongPassphrase,
                KeyError::Unavailable,
                KeyError::Damaged,
            ] {
                let l = log();
                let auth = FakeAuth::new(&l, Err(answer));
                let steps = FakeSteps::new(&l, protected);
                let e = if alone {
                    merge_alone(&steps, &auth)
                } else {
                    merge_flow("s", "a", &steps, &auth)
                }
                .unwrap_err();
                let e = format!("{e:#}");
                assert!(e.contains("nothing was approved or merged"), "{e}");
                assert_eq!(
                    events(&l),
                    [
                        "steps:facts",
                        "steps:wait before-auth",
                        "steps:facts",
                        "auth"
                    ],
                    "{answer:?}"
                );
                assert!(steps.approved.borrow().is_empty());
                assert!(!e.contains("withdrawn"), "{e}");
            }
        }
    }
    // The flow's authentication covers only the head it showed: a merge of another head is
    // refused by the gate.
    let l = log();
    let auth = FakeAuth::new(&l, Ok(()));
    let mut steps = FakeSteps::new(&l, &[]);
    steps.merge_head = Some("0000000000000000000000000000000000000abc".into());
    assert!(merge_flow("s", "a", &steps, &auth).is_err());
    assert!(!events(&l).contains(&"steps:merge".to_string()));
}

/// Owner decision 2026-10-26 (enforce on GitHub): every merge, protected files or not and
/// whether or not the App approved the head before, posts the reviewer App's approval of exactly
/// the head you authenticated, after your authentication and before the CI wait and the merge.
/// The merge itself is let through only for that head. Owner decision 2026-10-27: before your
/// authentication the flow waits for CI with nothing unlocked and reads the facts again.
#[test] // spec: QA-036, QA-021, QA-033
fn every_merge_posts_the_approval_of_the_head_you_authenticated() {
    const HEAD: &str = "1234567890abcdef1234567890abcdef12345678";
    for protected in [&["the protected file `x` was modified."][..], &[]] {
        for already_approved in [false, true] {
            for alone in [false, true] {
                let l = log();
                let auth = FakeAuth::new(&l, Ok(()));
                let mut steps = FakeSteps::new(&l, protected);
                steps.facts.already_approved = already_approved;
                let merged = if alone {
                    merge_alone(&steps, &auth)
                } else {
                    merge_flow("s", "a", &steps, &auth)
                };
                assert_eq!(merged.unwrap(), "feedface");
                assert_eq!(
                    events(&l),
                    [
                        "steps:facts",
                        "steps:wait before-auth",
                        "steps:facts",
                        "auth",
                        "steps:wait others",
                        "steps:post_approval 42",
                        "steps:wait guard rerun=true",
                        "steps:merge",
                    ],
                    "protected {protected:?}, approved {already_approved}, alone {alone}"
                );
                assert_eq!(steps.approved.borrow().as_slice(), [HEAD]);
            }
        }
    }
    // The head is pinned: after the approval, a merge of another head is refused.
    for alone in [false, true] {
        let l = log();
        let auth = FakeAuth::new(&l, Ok(()));
        let mut steps = FakeSteps::new(&l, &[]);
        steps.merge_head = Some("0000000000000000000000000000000000000abc".into());
        let e = if alone {
            merge_alone(&steps, &auth)
        } else {
            merge_flow("s", "a", &steps, &auth)
        }
        .unwrap_err();
        assert!(format!("{e:#}").contains("nothing was merged"), "{e:#}");
        assert_eq!(steps.approved.borrow().as_slice(), [HEAD]);
        assert!(!events(&l).contains(&"steps:merge".to_string()));
        assert_eq!(events(&l).last().unwrap(), "steps:withdraw 1234567");
    }
}

/// Review round 1, I-3: an approval is a standing grant for its commit, so the flow asks for
/// nothing while another required check has already failed. A failed guard check alone, and
/// checks still running or not yet reported, don't stop it.
#[test] // spec: QA-033, QA-036
fn a_failed_check_stops_the_flow_before_anything_is_asked() {
    for alone in [false, true] {
        for failed in ["failure", "cancelled", "skipped"] {
            let l = log();
            let auth = FakeAuth::new(&l, Ok(()));
            let mut steps = FakeSteps::new(&l, &[]);
            steps.facts.checks = vec![
                ("protected-test-check".into(), "failure".into()),
                ("every-push".into(), "success".into()),
                ("pr-ready".into(), failed.into()),
            ];
            let e = if alone {
                merge_alone(&steps, &auth)
            } else {
                merge_flow("s", "a", &steps, &auth)
            }
            .unwrap_err();
            let e = format!("{e:#}");
            assert!(e.contains("pr-ready") && e.contains(failed), "{e}");
            assert!(e.contains("nothing was asked, approved or merged"), "{e}");
            assert_eq!(events(&l), ["steps:facts"], "{failed}");
        }
        let l = log();
        let auth = FakeAuth::new(&l, Ok(()));
        let mut steps = FakeSteps::new(&l, &[]);
        steps.facts.checks = vec![
            ("protected-test-check".into(), "failure".into()),
            ("every-push".into(), "pending".into()),
            ("pr-ready".into(), "missing".into()),
        ];
        if alone {
            merge_alone(&steps, &auth)
        } else {
            merge_flow("s", "a", &steps, &auth)
        }
        .unwrap();
        assert_eq!(events(&l).last().unwrap(), "steps:merge");
    }
}

/// Plan DF's bug-fix check (PDF-R2): a bug fix in the PR that lacks its regression test or
/// detector stops `lil dev merge` and `lil dev merge-flow` before anything is asked.
#[test] // spec: QA-122
fn a_bug_fix_lacking_its_trailers_stops_the_flow_before_anything_is_asked() {
    for alone in [false, true] {
        let l = log();
        let auth = FakeAuth::new(&l, Ok(()));
        let mut steps = FakeSteps::new(&l, &[]);
        steps.facts.bug_fixes = vec![
            "abcdef0 Fix the stall: no line `Regression-test: <test name>`".into(),
            "1234567 Fix the cap: `No-detector:` gives no reason".into(),
        ];
        let e = if alone {
            merge_alone(&steps, &auth)
        } else {
            merge_flow("s", "a", &steps, &auth)
        }
        .unwrap_err();
        let e = format!("{e:#}");
        assert!(
            e.starts_with("a bug fix in PR #42 lacks its regression test or detector; nothing was asked, approved or merged. Add to each commit message a line `Regression-test: <test name>`"),
            "{e}"
        );
        // One failure per line.
        let lines: Vec<&str> = e.lines().skip(1).collect();
        assert_eq!(
            lines,
            [
                "abcdef0 Fix the stall: no line `Regression-test: <test name>`",
                "1234567 Fix the cap: `No-detector:` gives no reason"
            ],
            "{e}"
        );
        assert_eq!(events(&l), ["steps:facts"]);
    }
}

/// Review round 2, I-2: the approval comes at the last moment. Every other required check is
/// waited on first, after your authentication; only once they are green is the approval posted
/// and the guard check waited on. A failure or the wait running out before that posts nothing
/// and withdraws nothing.
#[test] // spec: QA-033, QA-036
fn the_approval_is_posted_only_after_the_other_checks_are_green() {
    for alone in [false, true] {
        // Pending, then green: the approval follows the wait.
        let l = log();
        let auth = FakeAuth::new(&l, Ok(()));
        let mut steps = FakeSteps::new(&l, &[]);
        steps.facts.checks = vec![("pr-ready".into(), "pending".into())];
        if alone {
            merge_alone(&steps, &auth)
        } else {
            merge_flow("s", "a", &steps, &auth)
        }
        .unwrap();
        assert_eq!(
            events(&l),
            [
                "steps:facts",
                "steps:wait before-auth",
                "steps:facts",
                "auth",
                "steps:wait others",
                "steps:post_approval 42",
                "steps:wait guard rerun=true",
                "steps:merge",
            ]
        );

        // Pending, then failed (or the wait ran out): nothing posted, nothing to withdraw.
        for error in [
            "CI check pr-ready finished as failure on 1234567; nothing was approved or merged",
            "CI isn't green on 1234567 after 20 minutes; nothing was approved or merged",
        ] {
            let l = log();
            let auth = FakeAuth::new(&l, Ok(()));
            let mut steps = FakeSteps::new(&l, &[]);
            steps.facts.checks = vec![("pr-ready".into(), "pending".into())];
            steps.others_error = Some(error);
            let e = if alone {
                merge_alone(&steps, &auth)
            } else {
                merge_flow("s", "a", &steps, &auth)
            }
            .unwrap_err();
            assert_eq!(format!("{e:#}"), error);
            assert_eq!(
                events(&l),
                [
                    "steps:facts",
                    "steps:wait before-auth",
                    "steps:facts",
                    "auth",
                    "steps:wait others"
                ]
            );
            assert!(steps.approved.borrow().is_empty());
        }
    }
}

/// Owner decision 2026-10-27: a check that fails during the wait before your authentication,
/// the wait running out and Ctrl+C during it ask nothing and post nothing.
#[test] // spec: QA-033
fn a_stop_during_the_wait_before_authentication_asks_nothing() {
    for alone in [false, true] {
        for error in [
            "CI check pr-ready finished as failure on 1234567; nothing was asked, approved or merged",
            "CI isn't green on 1234567 after 100 minutes (pr-ready: pending); nothing was asked, approved or merged",
            "stopped by Ctrl+C while waiting for CI; nothing was asked, approved or merged",
        ] {
            let l = log();
            let auth = FakeAuth::new(&l, Ok(()));
            let mut steps = FakeSteps::new(&l, &[]);
            steps.facts.checks = vec![("pr-ready".into(), "pending".into())];
            steps.before_auth_error = Some(error);
            let e = if alone {
                merge_alone(&steps, &auth)
            } else {
                merge_flow("s", "a", &steps, &auth)
            }
            .unwrap_err();
            assert_eq!(format!("{e:#}"), error);
            assert_eq!(events(&l), ["steps:facts", "steps:wait before-auth"]);
            assert!(auth.seen.borrow().is_empty(), "asked: {error}");
            assert!(steps.approved.borrow().is_empty());
        }
    }
}

/// Review I-1: a Ctrl+C that comes during the second read, after the wait for CI, stops the flow
/// before you are asked; the authenticator is never called.
#[test] // spec: QA-033
fn a_ctrl_c_during_the_second_read_never_asks() {
    for alone in [false, true] {
        let l = log();
        let auth = FakeAuth::new(&l, Ok(()));
        let mut steps = FakeSteps::new(&l, &[]);
        steps.ctrl_c_on_reread = true;
        let e = if alone {
            merge_alone(&steps, &auth)
        } else {
            merge_flow("s", "a", &steps, &auth)
        }
        .unwrap_err();
        assert_eq!(
            format!("{e:#}"),
            "stopped by Ctrl+C before your authentication; nothing was asked, approved or merged"
        );
        assert!(auth.seen.borrow().is_empty(), "asked after Ctrl+C");
        assert_eq!(
            events(&l),
            ["steps:facts", "steps:wait before-auth", "steps:facts"]
        );
        assert!(steps.approved.borrow().is_empty());
    }
}

/// Owner decision 2026-10-27: the facts are read again after the wait for CI. A head that
/// moved, a PR that is no longer open or a check that failed by then asks nothing.
#[test] // spec: QA-033
fn a_change_seen_after_the_wait_for_ci_asks_nothing() {
    const MOVED: &str = "0000000000000000000000000000000000000abc";
    for alone in [false, true] {
        let run = |steps: &FakeSteps, auth: &FakeAuth| {
            if alone {
                merge_alone(steps, auth)
            } else {
                merge_flow("s", "a", steps, auth)
            }
        };

        // The head moved.
        let l = log();
        let auth = FakeAuth::new(&l, Ok(()));
        let steps = FakeSteps::new(&l, &[]);
        let mut moved = steps.facts.clone();
        moved.head = MOVED.into();
        steps.rereads.borrow_mut().push_back(Ok(moved));
        let e = format!("{:#}", run(&steps, &auth).unwrap_err());
        assert!(
            e.contains("PR #42 moved from 1234567 to 0000000 while waiting for CI"),
            "{e}"
        );
        assert_eq!(
            e.contains("the summary and audit were for 1234567"),
            !alone,
            "{e}"
        );
        assert!(e.contains("nothing was asked, approved or merged"), "{e}");
        assert_eq!(
            events(&l),
            ["steps:facts", "steps:wait before-auth", "steps:facts"]
        );
        assert!(auth.seen.borrow().is_empty());

        // The PR was closed (the read refuses it).
        let l = log();
        let auth = FakeAuth::new(&l, Ok(()));
        let steps = FakeSteps::new(&l, &[]);
        steps.rereads.borrow_mut().push_back(Err(
            "PR #42 is closed, not open; nothing was approved or merged",
        ));
        let e = format!("{:#}", run(&steps, &auth).unwrap_err());
        assert!(e.contains("PR #42 is closed, not open"), "{e}");
        assert!(e.contains("nothing was asked"), "{e}");
        assert_eq!(
            events(&l),
            ["steps:facts", "steps:wait before-auth", "steps:facts"]
        );
        assert!(auth.seen.borrow().is_empty());

        // A check failed by the second read.
        let l = log();
        let auth = FakeAuth::new(&l, Ok(()));
        let steps = FakeSteps::new(&l, &[]);
        let mut failed = steps.facts.clone();
        failed.checks = vec![("every-push".into(), "failure".into())];
        steps.rereads.borrow_mut().push_back(Ok(failed));
        let e = format!("{:#}", run(&steps, &auth).unwrap_err());
        assert!(e.contains("CI check every-push finished as failure"), "{e}");
        assert!(e.contains("nothing was asked, approved or merged"), "{e}");
        assert!(auth.seen.borrow().is_empty());
        assert!(steps.approved.borrow().is_empty());
    }
}

/// Review M-5: you are asked only when the second read shows every other required check green.
/// A check pending or unreported again sends the flow back to the wait (within what is left of
/// its 100 minutes); a failure by then still stops it, asking nothing.
#[test] // spec: QA-033
fn a_check_that_is_not_green_again_sends_the_flow_back_to_the_wait() {
    for alone in [false, true] {
        let run = |steps: &FakeSteps, auth: &FakeAuth| {
            if alone {
                merge_alone(steps, auth)
            } else {
                merge_flow("s", "a", steps, auth)
            }
        };
        for again in ["pending", "missing", "pending (a newer run is in progress)"] {
            let l = log();
            let auth = FakeAuth::new(&l, Ok(()));
            let steps = FakeSteps::new(&l, &[]);
            let mut not_green = steps.facts.clone();
            not_green.checks = vec![
                ("every-push".into(), "success".into()),
                ("pr-ready".into(), again.into()),
                ("protected-test-check".into(), "failure".into()),
            ];
            steps.rereads.borrow_mut().push_back(Ok(not_green.clone()));
            run(&steps, &auth).unwrap();
            assert_eq!(
                events(&l),
                [
                    "steps:facts",
                    "steps:wait before-auth",
                    "steps:facts",
                    "steps:wait before-auth",
                    "steps:facts",
                    "auth",
                    "steps:wait others",
                    "steps:post_approval 42",
                    "steps:wait guard rerun=true",
                    "steps:merge",
                ],
                "{again}"
            );
            let seen = auth.seen.borrow();
            assert!(!seen[0].0.contains(again), "asked while {again}");

            // Not green, then failed: nothing asked.
            let l = log();
            let auth = FakeAuth::new(&l, Ok(()));
            let steps = FakeSteps::new(&l, &[]);
            let mut failed = not_green.clone();
            failed.checks[1].1 = "failure".into();
            steps.rereads.borrow_mut().push_back(Ok(not_green));
            steps.rereads.borrow_mut().push_back(Ok(failed));
            let e = format!("{:#}", run(&steps, &auth).unwrap_err());
            assert!(e.contains("CI check pr-ready finished as failure"), "{e}");
            assert!(e.contains("nothing was asked, approved or merged"), "{e}");
            assert!(auth.seen.borrow().is_empty());
            assert!(!events(&l).contains(&"auth".to_string()));
        }
    }
}

/// Owner decision 2026-10-27: what you authenticate is what lil read after the wait for CI, and
/// a failed check whose workflow runs again reads as pending, so it doesn't stop the flow.
#[test] // spec: QA-033
fn the_authentication_shows_the_facts_read_after_the_wait() {
    let l = log();
    let auth = FakeAuth::new(&l, Ok(()));
    let mut steps = FakeSteps::new(&l, &[]);
    steps.facts.checks = vec![
        ("every-push".into(), "success".into()),
        (
            "pr-ready".into(),
            "pending (a newer run is in progress)".into(),
        ),
    ];
    let mut green = steps.facts.clone();
    green.title = "Add the thing, read again".into();
    green.checks = vec![
        ("every-push".into(), "success".into()),
        ("pr-ready".into(), "success".into()),
    ];
    steps.rereads.borrow_mut().push_back(Ok(green));
    merge_flow("s", "a", &steps, &auth).unwrap();
    let seen = auth.seen.borrow();
    let (shown, _) = &seen[0];
    assert!(shown.contains("Add the thing, read again"), "{shown}");
    assert!(shown.contains("  pr-ready: success"), "{shown}");
    assert!(!shown.contains("pending"), "{shown}");
}

/// Review round 2, M-1: a failed post (GitHub may have created the review and lost the answer)
/// and a panic after the post both withdraw too; the panic still ends the flow.
#[test] // spec: QA-033, QA-036
fn a_failed_post_or_a_panic_withdraws_the_approval_too() {
    let l = log();
    let auth = FakeAuth::new(&l, Ok(()));
    let mut steps = FakeSteps::new(&l, &[]);
    steps.post_error = Some("posting the approval on PR #42 failed");
    let e = format!("{:#}", merge_alone(&steps, &auth).unwrap_err());
    assert!(e.contains("was withdrawn"), "{e}");
    assert_eq!(events(&l).last().unwrap(), "steps:withdraw 1234567");

    let l = log();
    let auth = FakeAuth::new(&l, Ok(()));
    let mut steps = FakeSteps::new(&l, &[]);
    steps.merge_panics = true;
    let panicked =
        std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| merge_alone(&steps, &auth)));
    assert!(panicked.is_err(), "the panic was swallowed");
    assert_eq!(events(&l).last().unwrap(), "steps:withdraw 1234567");
}

/// Review round 1, I-3: every exit that doesn't merge, once the approval is posted, withdraws
/// it and says so: a CI failure or the wait running out, a gate refusal (a moved head), a failed
/// merge call. A failed withdrawal says the approval still stands. A merge withdraws nothing.
#[test] // spec: QA-033, QA-036
fn every_exit_without_a_merge_after_the_approval_withdraws_it() {
    type Setup = fn(&mut FakeSteps);
    let paths: [(&str, Setup); 4] = [
        ("a CI failure", |s| {
            s.wait_error = Some("CI check every-push finished as failure; nothing was merged")
        }),
        ("the wait running out", |s| {
            s.wait_error = Some("CI isn't green after 20 minutes; nothing was merged")
        }),
        ("a moved head", |s| {
            s.merge_head = Some("0000000000000000000000000000000000000abc".into())
        }),
        ("a refused merge", |s| {
            s.merge_error = Some("GitHub won't merge the PR: not mergeable")
        }),
    ];
    for alone in [false, true] {
        for (what, setup) in paths {
            for withdraw_fails in [false, true] {
                let l = log();
                let auth = FakeAuth::new(&l, Ok(()));
                let mut steps = FakeSteps::new(&l, &[]);
                setup(&mut steps);
                steps.withdraw_fails = withdraw_fails;
                let e = if alone {
                    merge_alone(&steps, &auth)
                } else {
                    merge_flow("s", "a", &steps, &auth)
                }
                .unwrap_err();
                let e = format!("{e:#}");
                let ev = events(&l);
                assert_eq!(
                    ev.last().unwrap(),
                    "steps:withdraw 1234567",
                    "{what}: {ev:?}"
                );
                assert_eq!(
                    ev.iter()
                        .filter(|x| x.starts_with("steps:withdraw"))
                        .count(),
                    1,
                    "{what}"
                );
                assert!(!ev.contains(&"steps:merge".to_string()), "{what}");
                if withdraw_fails {
                    assert!(e.contains("could NOT be withdrawn"), "{what}: {e}");
                    assert!(e.contains("may still stand"), "{what}: {e}");
                    assert!(e.contains("re-run protected-test-check"), "{what}: {e}");
                } else {
                    assert!(e.contains("was withdrawn"), "{what}: {e}");
                }
            }
        }
    }
    // A merge withdraws nothing.
    let l = log();
    let steps = FakeSteps::new(&l, &[]);
    merge_alone(&steps, &FakeAuth::new(&l, Ok(()))).unwrap();
    assert!(!events(&l).iter().any(|x| x.starts_with("steps:withdraw")));
}

/// `lil dev merge` on its own is the flow without an agent's summary or audit: it shows lil's
/// facts, says there is no audit, and asks for your authentication once per merge.
#[test] // spec: QA-036
fn dev_merge_asks_for_authentication_on_every_merge() {
    for protected in [&["the protected file `x` was modified."][..], &[]] {
        let l = log();
        let auth = FakeAuth::new(&l, Ok(()));
        let steps = FakeSteps::new(&l, protected);
        for _ in 0..3 {
            merge_alone(&steps, &auth).unwrap();
        }
        let seen = auth.seen.borrow();
        assert_eq!(seen.len(), 3, "once per merge");
        let (summary, audit) = &seen[0];
        for detail in [
            "PR #42",
            "1234567",
            "Add the thing",
            "an-agent",
            "Into main",
            "README.md",
        ] {
            assert!(summary.contains(detail), "{detail}: {summary}");
        }
        assert!(summary.contains("lil dev merge"), "{summary}");
        assert_eq!(audit, NO_AUDIT);
    }
}

/// Fix round 2: Windows Hello Face can complete a prompt with no deliberate act, so the LILITH
/// window asks first ("Merge" / "Approve", or "Deny"). "Deny", closing the window or no choice in
/// time refuses outright: Windows Hello is never raised, the passphrase is never asked, and
/// nothing is approved or merged.
#[test] // spec: QA-036, QA-088
fn deny_close_or_no_choice_refuses_and_never_raises_windows_hello() {
    for click in [Click::Deny, Click::Close, Click::Nothing] {
        let home = Home::with_key();
        enroll_kek(&home, &FakeHello::new(&log()));
        let key = home.key();

        // The merge flow: only the read-only facts happen.
        let l = log();
        let hello = FakeHello::clicking(&l, click);
        let enrolled = enrolled_hello(&home.profile, &hello, "m", Some("Merge"), &quiet).unwrap();
        // A terminal is there, but a refusal is not a reason to ask for the passphrase.
        let ask = asks(&l, PASS);
        let passphrase = PassphraseUnlocker::new(&key.encrypted_pem, &ask);
        let auth = KeyAuthenticator::new(&quiet, &as_is, Some(&enrolled), &passphrase, &quiet);
        let steps = FakeSteps::new(&l, &["the protected file `x` was modified."]);
        let e = format!("{:#}", merge_flow("s", "a", &steps, &auth).unwrap_err());
        assert!(
            e.contains("nothing was approved or merged"),
            "{click:?}: {e}"
        );
        assert_eq!(
            events(&l),
            [
                "steps:facts".to_string(),
                "steps:wait before-auth".into(),
                "steps:facts".into(),
                "window:Merge".into(),
                format!("window:refused {click:?}"),
            ],
            "{click:?}"
        );

        // `lil dev approve`'s unlock: the same refusal.
        let l = log();
        let hello = FakeHello::clicking(&l, click);
        let r = unlock_like_approve(&home, &hello, &asks(&l, PASS), &RefCell::default());
        assert_eq!(r.unwrap_err(), KeyError::Denied, "{click:?}");
        assert!(
            !events(&l).iter().any(|e| e.starts_with("hello:")),
            "{click:?}"
        );
        assert!(!events(&l).contains(&"passphrase:asked".to_string()));
    }

    // "Merge": the window first, then Windows Hello.
    let home = Home::with_key();
    enroll_kek(&home, &FakeHello::new(&log()));
    let l = log();
    let hello = FakeHello::clicking(&l, Click::Accept);
    let said = RefCell::new(Vec::new());
    unlock_like_approve(&home, &hello, &never_asked, &said).unwrap();
    assert_eq!(
        events(&l),
        [
            "window:Approve".to_string(),
            format!("hello:kek_derive {CREDENTIAL} 5a")
        ]
    );
}

/// A merge to ask a gate about.
fn subject(pr: u64, head: &str) -> merge_flow::MergeSubject<'_> {
    merge_flow::MergeSubject {
        pr,
        head,
        title: "Add the thing",
        author: "an-agent",
        base_branch: "main",
    }
}

/// Re-review m3 and n1: a long agent summary is cut, by lines and by characters, so it can't
/// bury the audit; the cut is said in lil's own words, outside the agent's quote.
#[test] // spec: QA-036
fn a_long_summary_is_cut_before_the_audit() {
    let shown = |summary: &str| {
        let l = log();
        let auth = FakeAuth::new(&l, Ok(()));
        let steps = FakeSteps::new(&l, &[]);
        merge_flow(summary, "the audit", &steps, &auth).unwrap();
        auth.seen.borrow()[0].0.clone()
    };
    let quoted_chars = |text: &str| -> usize {
        text.lines()
            .filter_map(|l| l.strip_prefix(QUOTE))
            .map(|l| l.chars().count())
            .sum()
    };
    let cut_line = |text: &str| -> String {
        let cut: Vec<&str> = text.lines().filter(|l| l.contains("not shown")).collect();
        assert_eq!(cut.len(), 1, "{text}");
        assert!(!cut[0].starts_with(QUOTE), "the cut is lil's line: {text}");
        // After the agent's text.
        assert!(!text.lines().last().unwrap().starts_with(QUOTE), "{text}");
        cut[0].to_string()
    };

    // Many short lines.
    let long: String = (1..=200).map(|i| format!("line {i}\n")).collect();
    let summary = shown(&long);
    assert!(summary.contains(&format!("{QUOTE}line 60\n")), "{summary}");
    assert!(!summary.contains("line 61\n"), "{summary}");
    let rest: usize = (61..=200).map(|i| format!("line {i}").len()).sum();
    assert!(
        cut_line(&summary).contains(&format!("{rest} more characters")),
        "{summary}"
    );

    // One 64 KiB line, with no newline.
    let one_line = "x".repeat(64 * 1024);
    let summary = shown(&one_line);
    assert_eq!(
        quoted_chars(&summary),
        merge_flow::SUMMARY_CHARS,
        "{summary}"
    );
    let rest = 64 * 1024 - merge_flow::SUMMARY_CHARS;
    assert!(
        cut_line(&summary).contains(&format!("{rest} more characters")),
        "{summary}"
    );

    // Short text is shown whole, with no cut.
    assert_eq!(
        merge_flow::capped("a\nb\n", 60, 4_000),
        ("a\nb".to_string(), None)
    );
    // A cut inside a multi-byte character is never made.
    let (kept, cut) = merge_flow::capped("ééé", 60, 2);
    assert_eq!(kept, "éé");
    assert!(cut.unwrap().contains("1 more character "));
}

// ---------------------------------------------------------------------------------------------
// The batch (owner decision 2026-11-29: one authentication per batch).
// ---------------------------------------------------------------------------------------------

/// PRs 101, 102 and 103 of a batch, recording into `l`.
fn three(l: &Log) -> Vec<FakeSteps> {
    [101, 102, 103]
        .into_iter()
        .map(|pr| FakeSteps::numbered(l, pr))
        .collect()
}

/// Each PR's summary and audit.
fn texts_of(steps: &[FakeSteps]) -> Vec<(String, String)> {
    steps
        .iter()
        .map(|s| {
            (
                format!("Summary of PR {}.", s.facts.pr),
                format!("Audit of PR {}.", s.facts.pr),
            )
        })
        .collect()
}

/// The batch flow over `steps`, with `texts`; a panic that stopped it goes on.
fn run_batch_with(
    steps: &[FakeSteps],
    texts: &[(String, String)],
    auth: &FakeAuth,
) -> Vec<(u64, Outcome)> {
    let end = batch_end(steps, texts, auth);
    if let Some(panic) = end.panic {
        std::panic::resume_unwind(panic);
    }
    end.outcomes
}

/// The batch flow over `steps`, with `texts`, as it ends.
fn batch_end(steps: &[FakeSteps], texts: &[(String, String)], auth: &FakeAuth) -> BatchEnd {
    let prs: Vec<BatchPr> = steps
        .iter()
        .zip(texts)
        .map(|(s, (summary, audit))| BatchPr {
            pr: s.facts.pr,
            summary,
            audit,
            steps: s,
        })
        .collect();
    merge_batch(&prs, auth)
}

/// The batch flow over `steps`, with each PR's own summary and audit.
fn run_batch(steps: &[FakeSteps], auth: &FakeAuth) -> Vec<(u64, Outcome)> {
    run_batch_with(steps, &texts_of(steps), auth)
}

/// The merge commit the fake reports for a batch's PR.
fn merged(pr: u64) -> Outcome {
    Outcome::Merged(format!("{pr:07}feedface"))
}

/// At most one approval stands at any moment: an approval is posted only while none stands, and
/// the PR's merge or the withdrawal of its approval ends it before the next one is posted.
fn assert_one_approval_at_a_time(events: &[String]) {
    let mut standing: Option<u64> = None;
    for e in events {
        if let Some(pr) = e.strip_prefix("steps:post_approval ") {
            assert_eq!(standing, None, "posted while one stood: {events:?}");
            standing = Some(pr.parse().unwrap());
        } else if let Some(pr) = e.strip_prefix("steps:merge #") {
            assert_eq!(standing, Some(pr.parse().unwrap()), "{events:?}");
            standing = None;
        } else if let Some(head) = e.strip_prefix("steps:withdraw ") {
            assert_eq!(standing, Some(head.parse().unwrap()), "{events:?}");
            standing = None;
        }
    }
    assert_eq!(standing, None, "an approval was left standing: {events:?}");
}

/// What the PR's events are, in the order they came.
fn events_of(l: &Log, pr: u64) -> Vec<String> {
    let tag = format!(" #{pr}");
    events(l)
        .into_iter()
        .filter(|e| {
            e.ends_with(&tag)
                || *e == format!("steps:post_approval {pr}")
                || *e == format!("steps:withdraw {pr:07}")
        })
        .collect()
}

/// Owner decision 2026-11-29: a batch of three is read, waited on and read again with nothing
/// unlocked, then shown in one authentication, every PR's facts, summary and audit in order, and
/// merged one PR at a time, in order.
#[test] // spec: QA-036, QA-033
fn a_batch_of_three_merges_all_three_in_order_after_one_authentication() {
    let l = log();
    let auth = FakeAuth::new(&l, Ok(()));
    let steps = three(&l);
    let outcomes = run_batch(&steps, &auth);
    assert_eq!(
        outcomes,
        [(101, merged(101)), (102, merged(102)), (103, merged(103))]
    );
    let mut expected: Vec<String> = Vec::new();
    for step in ["steps:facts", "steps:wait before-auth", "steps:facts"] {
        expected.extend([101, 102, 103].map(|pr| format!("{step} #{pr}")));
    }
    expected.push("steps:waits-before-auth-over #101".into());
    expected.push("auth".into());
    for pr in [101, 102, 103] {
        expected.extend([
            format!("steps:wait others #{pr}"),
            format!("steps:post_approval {pr}"),
            format!("steps:wait guard rerun=true #{pr}"),
            format!("steps:merge #{pr}"),
        ]);
    }
    assert_eq!(events(&l), expected);
    assert_one_approval_at_a_time(&events(&l));
    // Exactly one authentication, which showed all three PRs, each in order: its facts, then the
    // agent's summary, then the audit.
    assert!(auth.seen.borrow().is_empty());
    assert_eq!(*auth.batch_what.borrow(), ["merge PRs #101, #102, #103"]);
    let shown = auth.batch_seen.borrow();
    assert_eq!(shown.len(), 1);
    let shown = &shown[0];
    assert!(
        shown.starts_with(
            "One authentication merges 3 PRs, one at a time, in this order: #101, #102, #103."
        ),
        "{shown}"
    );
    let mut at = 0;
    for pr in [101, 102, 103] {
        for part in [
            format!("=== PR #{pr} ({} of 3) ===", pr - 100),
            format!("PR #{pr}: PR {pr}'s change"),
            format!("(head commit {})", head_of(pr)),
            format!("  src/pr{pr}.rs"),
            "  every-push: success".to_string(),
            "Summary of the change (written by the agent that ran the flow):".into(),
            format!("{QUOTE}Summary of PR {pr}."),
            "Independent audit:".into(),
            format!("{QUOTE}Audit of PR {pr}."),
        ] {
            let found = shown[at..]
                .find(&part)
                .unwrap_or_else(|| panic!("{part:?} not after {at}: {shown}"));
            at += found + part.len();
        }
    }
    assert!(!shown.contains("lil cut"), "{shown}");
}

/// Owner decision 2026-11-29: before your authentication, a PR whose check already failed, that
/// failed or ran out during the wait, whose head moved or that is no longer open is left out
/// with its reason, alone; the other two merge after one authentication.
#[test] // spec: QA-036, QA-033
fn a_pr_that_fails_before_authentication_is_left_out_and_the_rest_merge() {
    type Setup = fn(&mut FakeSteps);
    let cases: [(&str, Setup, &str); 5] = [
        (
            "a check that already failed",
            |s| s.facts.checks = vec![("pr-ready".into(), "failure".into())],
            "CI check pr-ready finished as failure on 0000102; nothing was asked, approved or merged",
        ),
        (
            "a bug fix lacking its trailers",
            |s| {
                s.facts.bug_fixes = vec![
                    "abcdef0 Fix the stall: no line `Detector: <id>` or `No-detector: <reason>`"
                        .into(),
                ]
            },
            "a bug fix in PR #102 lacks its regression test or detector; nothing was asked, approved or merged",
        ),
        (
            "a check that failed during the wait",
            |s| {
                s.before_auth_error = Some(
                    "CI check pr-ready finished as failure on 0000102; nothing was asked, approved or merged",
                )
            },
            "CI check pr-ready finished as failure on 0000102",
        ),
        (
            "a moved head",
            |s| {
                let mut moved = s.facts.clone();
                moved.head = "0000000000000000000000000000000000000abc".into();
                s.rereads.borrow_mut().push_back(Ok(moved));
            },
            "PR #102 moved from 0000102 to 0000000 while waiting for CI; the summary and audit were for 0000102; nothing was asked, approved or merged",
        ),
        (
            "a closed PR",
            |s| {
                s.rereads.borrow_mut().push_back(Err(
                    "PR #102 is closed, not open; nothing was approved or merged",
                ))
            },
            "PR #102 is closed, not open",
        ),
    ];
    for (what, setup, why) in cases {
        let l = log();
        let auth = FakeAuth::new(&l, Ok(()));
        let mut steps = three(&l);
        setup(&mut steps[1]);
        let outcomes = run_batch(&steps, &auth);
        assert_eq!(outcomes[0], (101, merged(101)), "{what}");
        assert_eq!(outcomes[2], (103, merged(103)), "{what}");
        match &outcomes[1] {
            (102, Outcome::Dropped(reason)) => assert!(reason.contains(why), "{what}: {reason}"),
            other => panic!("{what}: {other:?}"),
        }
        let e = events(&l);
        assert_eq!(e.iter().filter(|x| *x == "auth").count(), 1, "{what}");
        assert!(
            !e.contains(&"steps:post_approval 102".to_string()),
            "{what}"
        );
        assert!(!events_of(&l, 102).iter().any(|x| x.contains("others")));
        assert_one_approval_at_a_time(&e);
        // Nothing of PR 102 comes after the authentication, and the window says why it is out.
        let auth_at = e.iter().position(|x| x == "auth").unwrap();
        assert!(!e[auth_at..].iter().any(|x| x.ends_with("#102")), "{what}");
        let shown = &auth.batch_seen.borrow()[0];
        assert!(
            shown.contains("in this order: #101, #103."),
            "{what}: {shown}"
        );
        assert!(
            shown.contains("PR #102: left out of the batch:"),
            "{what}: {shown}"
        );
        assert!(!shown.contains("=== PR #102"), "{what}: {shown}");
        // Review m-1: the passphrase prompt names only the PRs left.
        assert_eq!(
            *auth.batch_what.borrow(),
            ["merge PRs #101, #103"],
            "{what}"
        );
    }
}

/// Owner decision 2026-11-29: a PR that changes a file an earlier PR of the batch changes is
/// left out (its CI ran on a main without the earlier PR), and the rest merge. A PR already
/// left out claims no files.
#[test] // spec: QA-036
fn a_pr_that_changes_a_file_an_earlier_pr_changes_is_left_out() {
    let l = log();
    let auth = FakeAuth::new(&l, Ok(()));
    let mut steps = three(&l);
    steps[2].facts.files.push("src/pr101.rs".into());
    let outcomes = run_batch(&steps, &auth);
    assert_eq!(outcomes[0], (101, merged(101)));
    assert_eq!(outcomes[1], (102, merged(102)));
    match &outcomes[2] {
        (103, Outcome::Dropped(reason)) => {
            assert!(
                reason.contains(
                    "it changes src/pr101.rs, which PR #101 earlier in this batch changes too"
                ),
                "{reason}"
            );
            assert!(
                reason.contains("merge it in a later batch, after rebasing"),
                "{reason}"
            );
        }
        other => panic!("{other:?}"),
    }
    assert!(!events(&l).contains(&"steps:post_approval 103".to_string()));
    assert_one_approval_at_a_time(&events(&l));

    // Review I-1: PR 101 renames src/a.rs to src/b.rs, and the listing names both paths
    // (`--no-renames`, tested in reviewer.rs); PR 102 edits src/a.rs, so it is left out.
    let l = log();
    let auth = FakeAuth::new(&l, Ok(()));
    let mut steps = three(&l);
    steps[0].facts.files = vec!["src/a.rs".into(), "src/b.rs".into()];
    steps[1].facts.files = vec!["src/a.rs".into()];
    let outcomes = run_batch(&steps, &auth);
    assert_eq!(outcomes[0], (101, merged(101)));
    match &outcomes[1] {
        (102, Outcome::Dropped(reason)) => {
            assert!(
                reason.contains(
                    "it changes src/a.rs, which PR #101 earlier in this batch changes too"
                ),
                "{reason}"
            );
            assert!(
                reason.contains("merge it in a later batch, after rebasing"),
                "{reason}"
            );
        }
        other => panic!("{other:?}"),
    }
    assert_eq!(outcomes[2], (103, merged(103)));

    // Audit L-1: paths that differ only in letter case are one file on Windows, so PR 102,
    // which adds Crates/x/A.rs after PR 101 added crates/x/a.rs, is left out.
    let l = log();
    let auth = FakeAuth::new(&l, Ok(()));
    let mut steps = three(&l);
    steps[0].facts.files = vec!["crates/x/a.rs".into()];
    steps[1].facts.files = vec!["Crates/x/A.rs".into()];
    let outcomes = run_batch(&steps, &auth);
    assert_eq!(outcomes[0], (101, merged(101)));
    match &outcomes[1] {
        (102, Outcome::Dropped(reason)) => {
            assert!(
                reason.contains(
                    "it changes Crates/x/A.rs, which PR #101 earlier in this batch changes too (as crates/x/a.rs: paths that differ only in letter case are one file on Windows)"
                ),
                "{reason}"
            );
            assert!(
                reason.contains("merge it in a later batch, after rebasing"),
                "{reason}"
            );
        }
        other => panic!("{other:?}"),
    }
    assert_eq!(outcomes[2], (103, merged(103)));

    // Review I-2: a PR left out, however it was, claims no files: PR 103 changes a file of PR
    // 101 (left out at the first read, during the wait or by a moved head) or of PR 102 (left
    // out for its overlap with PR 101), and merges.
    type Setup = fn(&mut [FakeSteps]);
    let cases: [(&str, Setup); 4] = [
        ("a check that already failed", |s| {
            s[0].facts.checks = vec![("pr-ready".into(), "failure".into())];
            s[2].facts.files.push("src/pr101.rs".into());
        }),
        ("a failure during the wait", |s| {
            s[0].before_auth_error = Some("CI check pr-ready finished as failure on 0000101");
            s[2].facts.files.push("src/pr101.rs".into());
        }),
        ("a moved head", |s| {
            let mut moved = s[0].facts.clone();
            moved.head = "0000000000000000000000000000000000000abc".into();
            s[0].rereads.borrow_mut().push_back(Ok(moved));
            s[2].facts.files.push("src/pr101.rs".into());
        }),
        ("an overlap", |s| {
            s[0].facts.files.push("src/shared.rs".into());
            s[1].facts.files.push("src/shared.rs".into());
            s[2].facts.files.push("src/pr102.rs".into());
        }),
    ];
    for (what, setup) in cases {
        let l = log();
        let auth = FakeAuth::new(&l, Ok(()));
        let mut steps = three(&l);
        setup(&mut steps);
        let outcomes = run_batch(&steps, &auth);
        let out = if what == "an overlap" { 1 } else { 0 };
        assert!(
            matches!(outcomes[out], (_, Outcome::Dropped(_))),
            "{what}: {outcomes:?}"
        );
        assert_eq!(outcomes[2], (103, merged(103)), "{what}");
        assert_one_approval_at_a_time(&events(&l));
    }
}

/// Audit L-4: before any PR's section, the header says, for each PR left, how many protected
/// files it changes, from the lines its facts show, so a protected change deep in a long batch
/// is named at the top. These lines are never cut.
#[test] // spec: QA-036
fn the_batch_header_says_which_prs_change_protected_files() {
    let l = log();
    let auth = FakeAuth::new(&l, Ok(()));
    let mut steps = three(&l);
    steps[0].facts.checks = vec![("pr-ready".into(), "failure".into())];
    steps[2].facts.protected = vec![
        "the protected file `crates/lil-cli/src/dev/merge.rs` was modified.".into(),
        "the protected file `dev/merge-guard.toml` was modified.".into(),
    ];
    // Long texts, so the agents' texts are cut and the header still says it all.
    let long = "x".repeat(10_000);
    let texts = vec![(long.clone(), long.clone()); 3];
    let outcomes = run_batch_with(&steps, &texts, &auth);
    assert_eq!(outcomes[1], (102, merged(102)));
    let shown = &auth.batch_seen.borrow()[0];
    let header = "PR #102: no protected files changed\nPR #103: 2 protected files changed\n";
    let at = shown.find(header).unwrap_or_else(|| panic!("{shown}"));
    assert!(at < shown.find("=== PR #102").unwrap(), "{shown}");
    assert!(!shown.contains("PR #101: no protected"), "{shown}");
    assert!(shown.contains("lil cut 4 of the agents' texts"), "{shown}");

    let l = log();
    let auth = FakeAuth::new(&l, Ok(()));
    let mut steps = three(&l);
    steps[2].facts.protected = vec!["the protected file `x` was modified.".into()];
    run_batch(&steps, &auth);
    let shown = &auth.batch_seen.borrow()[0];
    let header = "PR #101: no protected files changed\nPR #102: no protected files changed\nPR #103: 1 protected file changed\n";
    let at = shown.find(header).unwrap_or_else(|| panic!("{shown}"));
    assert!(at < shown.find("=== PR #101").unwrap(), "{shown}");
}

/// Review m-2: a PR that changes which files are protected, or the merge guard's settings, is
/// the last PR of its batch: once it merges, a later PR's protected changes may be more than you
/// were shown, so every later PR is left out, to merge in a later batch, after rebasing. A PR
/// that changes them but is left out itself ends nothing.
#[test] // spec: QA-036
fn a_pr_that_changes_the_guard_settings_is_the_last_of_its_batch() {
    for file in GUARD_SETTINGS {
        let l = log();
        let auth = FakeAuth::new(&l, Ok(()));
        let mut steps = three(&l);
        steps[1].facts.files.push(file.into());
        let outcomes = run_batch(&steps, &auth);
        assert_eq!(outcomes[0], (101, merged(101)), "{file}");
        assert_eq!(outcomes[1], (102, merged(102)), "{file}");
        match &outcomes[2] {
            (103, Outcome::Dropped(reason)) => {
                assert!(
                    reason.contains(&format!("PR #102 earlier in this batch changes {file}")),
                    "{reason}"
                );
                assert!(
                    reason.contains("merge it in a later batch, after rebasing"),
                    "{reason}"
                );
            }
            other => panic!("{file}: {other:?}"),
        }
        let shown = &auth.batch_seen.borrow()[0];
        assert!(shown.contains("in this order: #101, #102."), "{shown}");
        assert!(!events(&l).contains(&"steps:post_approval 103".to_string()));
        assert_eq!(*auth.batch_what.borrow(), ["merge PRs #101, #102"]);

        // PR 102 left out for its failed check: PR 103 merges.
        let l = log();
        let auth = FakeAuth::new(&l, Ok(()));
        let mut steps = three(&l);
        steps[1].facts.files.push(file.into());
        steps[1].facts.checks = vec![("pr-ready".into(), "failure".into())];
        let outcomes = run_batch(&steps, &auth);
        assert_eq!(outcomes[0], (101, merged(101)), "{file}");
        assert!(matches!(outcomes[1], (102, Outcome::Dropped(_))), "{file}");
        assert_eq!(outcomes[2], (103, merged(103)), "{file}");
    }
}

/// Owner decision 2026-11-29: the first failure after your authentication withdraws that PR's
/// approval exactly as the single flow does and stops the batch. The PR before it stays merged,
/// and the next PR's approval is never posted. A failure before its approval was posted
/// withdraws nothing.
#[test] // spec: QA-036, QA-033
fn a_failure_after_authentication_withdraws_that_approval_and_stops_the_batch() {
    type Setup = fn(&mut FakeSteps);
    let cases: [(&str, Setup, bool); 5] = [
        (
            "a CI failure",
            |s| s.wait_error = Some("CI check every-push finished as failure; nothing was merged"),
            true,
        ),
        (
            "GitHub reports it not mergeable",
            |s| s.merge_error = Some("GitHub won't merge PR #102: it is not mergeable"),
            true,
        ),
        (
            "a failed post",
            |s| s.post_error = Some("posting the approval on PR #102 failed"),
            true,
        ),
        (
            "a moved head at the merge",
            |s| s.merge_head = Some("0000000000000000000000000000000000000abc".into()),
            true,
        ),
        (
            "the other checks failing before the approval",
            |s| {
                s.others_error =
                    Some("CI check pr-ready finished as failure; nothing was approved or merged")
            },
            false,
        ),
    ];
    for (what, setup, posted) in cases {
        let l = log();
        let auth = FakeAuth::new(&l, Ok(()));
        let mut steps = three(&l);
        setup(&mut steps[1]);
        let outcomes = run_batch(&steps, &auth);
        assert_eq!(outcomes[0], (101, merged(101)), "{what}");
        match &outcomes[1] {
            (102, Outcome::Failed(why)) => {
                assert_eq!(why.contains("was withdrawn"), posted, "{what}: {why}")
            }
            other => panic!("{what}: {other:?}"),
        }
        assert_eq!(
            outcomes[2],
            (
                103,
                Outcome::NotApproved("the batch stopped at PR #102".into())
            ),
            "{what}"
        );
        let e = events(&l);
        let withdrawals: Vec<&String> = e
            .iter()
            .filter(|x| x.starts_with("steps:withdraw"))
            .collect();
        if posted {
            assert_eq!(withdrawals, ["steps:withdraw 0000102"], "{what}");
            assert_eq!(e.last().unwrap(), "steps:withdraw 0000102", "{what}");
        } else {
            assert!(withdrawals.is_empty(), "{what}");
            assert_eq!(e.last().unwrap(), "steps:wait others #102", "{what}");
        }
        assert!(
            events_of(&l, 103).iter().all(|x| !x.contains("others")),
            "{what}"
        );
        assert!(
            !e.contains(&"steps:post_approval 103".to_string()),
            "{what}"
        );
        assert_one_approval_at_a_time(&e);
    }
}

/// A panic after an approval was posted withdraws it, stops the batch and goes on as a panic.
#[test] // spec: QA-036, QA-033
fn a_panic_in_a_batch_withdraws_that_approval_and_stops() {
    let l = log();
    let auth = FakeAuth::new(&l, Ok(()));
    let mut steps = three(&l);
    steps[1].merge_panics = true;
    let panicked =
        std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| run_batch(&steps, &auth)));
    assert!(panicked.is_err(), "the panic was swallowed");
    let e = events(&l);
    assert_eq!(e.last().unwrap(), "steps:withdraw 0000102");
    assert!(e.contains(&"steps:merge #101".to_string()));
    assert!(!e.contains(&"steps:post_approval 103".to_string()));
    assert_one_approval_at_a_time(&e);
}

/// Review m-3: a batch stopped by a panic tells every PR's outcome before the panic goes on.
/// When the withdrawal itself didn't finish, it says the approval may still stand, and how to
/// dismiss it, as the single flow does.
#[test] // spec: QA-036
fn a_panic_in_a_batch_reports_what_holds_of_the_approval() {
    let stopped = Outcome::NotApproved("lil stopped on an internal error at PR #102".into());
    type Setup = fn(&mut FakeSteps);
    let cases: [(&str, Setup, &str); 3] = [
        (
            "a panic in the merge, withdrawn",
            |s| s.merge_panics = true,
            "after this PR's approval was posted; the line above says what holds of it",
        ),
        (
            "a panic in the merge, then in the withdrawal",
            |s| {
                s.merge_panics = true;
                s.withdraw_panics = true;
            },
            "could NOT be withdrawn",
        ),
        (
            "a CI failure, then a panic in the withdrawal",
            |s| {
                s.wait_error = Some("CI check every-push finished as failure; nothing was merged");
                s.withdraw_panics = true;
            },
            "could NOT be withdrawn",
        ),
    ];
    for (what, setup, says) in cases {
        let l = log();
        let auth = FakeAuth::new(&l, Ok(()));
        let mut steps = three(&l);
        setup(&mut steps[1]);
        let end = batch_end(&steps, &texts_of(&steps), &auth);
        assert!(end.panic.is_some(), "{what}: the panic was swallowed");
        assert_eq!(end.outcomes[0], (101, merged(101)), "{what}");
        match &end.outcomes[1] {
            (102, Outcome::Failed(why)) => {
                assert!(why.contains(says), "{what}: {why}");
                if says == "could NOT be withdrawn" {
                    assert!(
                        why.contains("Dismiss the approval on the PR's page, then re-run protected-test-check"),
                        "{what}: {why}"
                    );
                }
            }
            other => panic!("{what}: {other:?}"),
        }
        assert_eq!(end.outcomes[2], (103, stopped.clone()), "{what}");
        assert!(!events(&l).contains(&"steps:post_approval 103".to_string()));
    }
}

/// Owner decision 2026-11-29: the gate holds exactly the `(PR, head)` pairs you were shown. A PR
/// outside them, a head outside them, another shown PR's head, and a PR left out before your
/// authentication are refused, and that PR's approval is withdrawn.
#[test] // spec: QA-036
fn the_batch_gate_refuses_a_pr_or_a_head_outside_what_you_authenticated() {
    type Setup = fn(&mut [FakeSteps]);
    let out_103 =
        "you authenticated PR #101 at 0000101, PR #102 at 0000102, not PR #103 at 0000103";
    let cases: [(&str, Setup, &str); 8] = [
        (
            "another head",
            |s| s[1].merge_head = Some("0000000000000000000000000000000000000abc".into()),
            "you authenticated PR #101 at 0000101, PR #102 at 0000102, PR #103 at 0000103, not PR #102 at 0000000; nothing was merged",
        ),
        (
            // Audit L-5 (MU-I): the whole head counts, not its first 7 digits.
            "a head sharing the shown head's first 7 digits",
            |s| s[1].merge_head = Some(format!("{}{}", &head_of(102)[..7], "f".repeat(33))),
            "not PR #102 at 0000102; nothing was merged",
        ),
        (
            "a PR outside the batch",
            |s| s[1].merge_pr = Some(999),
            "not PR #999 at 0000102",
        ),
        (
            "an earlier PR's head",
            |s| s[1].merge_head = Some(head_of(101)),
            "not PR #102 at 0000101",
        ),
        (
            "a PR left out before the authentication",
            |s| {
                s[2].facts.checks = vec![("pr-ready".into(), "failure".into())];
                s[1].merge_pr = Some(103);
                s[1].merge_head = Some(head_of(103));
            },
            out_103,
        ),
        (
            "a PR left out during the wait",
            |s| {
                s[2].before_auth_error = Some("CI check pr-ready finished as failure on 0000103");
                s[1].merge_pr = Some(103);
                s[1].merge_head = Some(head_of(103));
            },
            out_103,
        ),
        (
            "a PR left out because its head moved",
            |s| {
                let mut moved = s[2].facts.clone();
                moved.head = "0000000000000000000000000000000000000abc".into();
                s[2].rereads.borrow_mut().push_back(Ok(moved));
                s[1].merge_pr = Some(103);
                s[1].merge_head = Some(head_of(103));
            },
            out_103,
        ),
        (
            "a PR left out for an overlap",
            |s| {
                s[2].facts.files.push("src/pr101.rs".into());
                s[1].merge_pr = Some(103);
                s[1].merge_head = Some(head_of(103));
            },
            out_103,
        ),
    ];
    for (what, setup, refusal) in cases {
        let l = log();
        let auth = FakeAuth::new(&l, Ok(()));
        let mut steps = three(&l);
        setup(&mut steps);
        let outcomes = run_batch(&steps, &auth);
        assert_eq!(outcomes[0], (101, merged(101)), "{what}");
        match &outcomes[1] {
            (102, Outcome::Failed(why)) => {
                assert!(why.contains(refusal), "{what}: {why}");
                assert!(why.contains("was withdrawn"), "{what}: {why}");
            }
            other => panic!("{what}: {other:?}"),
        }
        assert!(
            !events(&l).contains(&"steps:merge #102".to_string()),
            "{what}"
        );
        assert!(!events(&l).contains(&"steps:post_approval 103".to_string()));
        assert_one_approval_at_a_time(&events(&l));
    }
}

/// Owner decision 2026-11-29: Ctrl+C before your authentication asks nothing, as in the single
/// flow; Ctrl+C after it stops the batch before the next approval.
#[test] // spec: QA-036, QA-033
fn ctrl_c_before_authentication_asks_nothing_and_after_it_stops_the_batch() {
    let stop =
        "stopped by Ctrl+C before your authentication; nothing was asked, approved or merged";
    type Setup = fn(&mut [FakeSteps]);
    let before: [(&str, Setup); 2] = [
        ("during the wait", |s| {
            s[1].ctrl_c_in_before_auth_wait = true
        }),
        ("during the second read", |s| s[0].ctrl_c_on_reread = true),
    ];
    for (what, setup) in before {
        let l = log();
        let auth = FakeAuth::new(&l, Ok(()));
        let mut steps = three(&l);
        setup(&mut steps);
        let outcomes = run_batch(&steps, &auth);
        for (pr, outcome) in &outcomes {
            assert_eq!(
                *outcome,
                Outcome::NotApproved(stop.into()),
                "{what}: PR #{pr}"
            );
        }
        assert!(!events(&l).contains(&"auth".to_string()), "{what}");
        assert!(auth.batch_seen.borrow().is_empty(), "{what}");
        assert!(
            !events(&l).iter().any(|e| e.starts_with("steps:post")),
            "{what}"
        );
    }

    // After your authentication: PR 101 merged, then Ctrl+C. PR 102's approval is never posted.
    let l = log();
    let auth = FakeAuth::new(&l, Ok(()));
    let mut steps = three(&l);
    steps[0].ctrl_c_on_merge = true;
    let outcomes = run_batch(&steps, &auth);
    assert_eq!(outcomes[0], (101, merged(101)));
    for (pr, outcome) in &outcomes[1..] {
        assert_eq!(
            *outcome,
            Outcome::NotApproved(
                "stopped by Ctrl+C after your authentication, before PR #102's approval was posted; nothing more was approved or merged".into()
            ),
            "PR #{pr}"
        );
    }
    assert_eq!(events(&l).last().unwrap(), "steps:merge #101");
}

/// Owner decision 2026-11-29: with every PR left out, or your authentication refused, nothing is
/// approved or merged; with none left, nothing is asked at all.
#[test] // spec: QA-036
fn a_batch_with_nothing_left_or_no_authentication_approves_nothing() {
    let l = log();
    let auth = FakeAuth::new(&l, Ok(()));
    let mut steps = three(&l);
    for s in &mut steps {
        s.facts.checks = vec![("pr-ready".into(), "failure".into())];
    }
    let outcomes = run_batch(&steps, &auth);
    assert!(
        outcomes
            .iter()
            .all(|(_, o)| matches!(o, Outcome::Dropped(_))),
        "{outcomes:?}"
    );
    assert!(!events(&l).contains(&"auth".to_string()));

    // One PR left: the passphrase prompt names it alone (review m-1).
    let l = log();
    let auth = FakeAuth::new(&l, Ok(()));
    let mut steps = three(&l);
    for i in [0, 2] {
        steps[i].facts.checks = vec![("pr-ready".into(), "failure".into())];
    }
    let outcomes = run_batch(&steps, &auth);
    assert_eq!(outcomes[1], (102, merged(102)));
    assert_eq!(*auth.batch_what.borrow(), ["merge PR #102"]);

    for answer in [
        KeyError::Cancelled,
        KeyError::Denied,
        KeyError::WrongPassphrase,
    ] {
        let l = log();
        let auth = FakeAuth::new(&l, Err(answer));
        let steps = three(&l);
        let outcomes = run_batch(&steps, &auth);
        for (pr, outcome) in &outcomes {
            match outcome {
                Outcome::NotApproved(why) => {
                    assert!(why.ends_with("nothing was approved or merged"), "{why}")
                }
                other => panic!("{answer:?}: PR #{pr}: {other:?}"),
            }
        }
        assert_eq!(events(&l).last().unwrap(), "auth", "{answer:?}");
    }
}

/// Owner decision 2026-11-29: each PR keeps the single flow's cut for each text, and the batch
/// has a cap of its own, so eight long summaries and audits can't bury a later PR's facts. lil's
/// facts are never cut, and every cut is said in lil's own words.
#[test] // spec: QA-036
fn a_batch_caps_the_agents_texts_and_says_what_was_cut() {
    let l = log();
    let auth = FakeAuth::new(&l, Ok(()));
    let steps: Vec<FakeSteps> = (101..=108).map(|pr| FakeSteps::numbered(&l, pr)).collect();
    let long = "x".repeat(64 * 1024);
    let texts: Vec<(String, String)> = steps.iter().map(|_| (long.clone(), long.clone())).collect();
    let outcomes = run_batch_with(&steps, &texts, &auth);
    assert!(
        outcomes
            .iter()
            .all(|(_, o)| matches!(o, Outcome::Merged(_)))
    );
    let shown = &auth.batch_seen.borrow()[0];
    let (lines, chars) = batch_caps(8);
    assert_eq!((lines, chars), (30, 1_500));
    let quoted: Vec<usize> = shown
        .lines()
        .filter_map(|l| l.strip_prefix(QUOTE))
        .map(|l| l.chars().count())
        .collect();
    assert_eq!(quoted, vec![chars; 16], "each text cut to its share");
    assert!(quoted.iter().sum::<usize>() <= BATCH_CHARS);
    for pr in 101..=108 {
        assert!(shown.contains(&format!("=== PR #{pr} (")), "{pr}");
        assert!(
            shown.contains(&format!("(head commit {})", head_of(pr))),
            "{pr}"
        );
        for file in [
            format!("pr-{pr}-summary.txt in the --dir folder"),
            format!("pr-{pr}-audit.txt in the --dir folder"),
        ] {
            let cut: Vec<&str> = shown.lines().filter(|l| l.contains(&file)).collect();
            assert_eq!(cut.len(), 1, "{file}");
            assert!(!cut[0].starts_with(QUOTE), "the cut is lil's line");
            assert!(cut[0].contains(&format!("{} more characters not shown", 64 * 1024 - chars)));
        }
    }
    assert!(
        shown.contains("lil cut 16 of the agents' texts below: in a batch of 8, each summary and each audit shows at most 30 lines and 1500 characters (24000 characters in all)."),
        "{shown}"
    );
    // A batch of one or two keeps the single flow's caps.
    assert_eq!(batch_caps(1), (60, 4_000));
    assert_eq!(batch_caps(2), (60, 4_000));
}

/// Owner decision 2026-11-29: `merge-flow <PR> --summary <f> --audit <f>` is unchanged, `--dir`
/// takes one to eight different PRs, and the other combinations are usage errors. A missing file
/// in the folder refuses before anything is read from GitHub.
#[test] // spec: QA-036
fn merge_flow_arguments_and_missing_files_refuse_before_github() {
    let (s, a) = (Path::new("s.txt"), Path::new("a.txt"));
    let usage = |r: Result<merge_flow::FlowFiles, FilesError>, says: &str| match r {
        Err(FilesError::Usage(e)) => assert!(e.contains(says), "{says}: {e}"),
        other => panic!("{says}: {other:?}"),
    };
    // The single form, unchanged.
    let one = flow_files(&[5], Some(s), Some(a), None).unwrap();
    assert!(!one.batch);
    assert_eq!(one.prs, [(5, s.to_path_buf(), a.to_path_buf())]);
    usage(flow_files(&[5], Some(s), None, None), "give both --summary");
    usage(flow_files(&[5], None, None, None), "or --dir <folder>");
    usage(
        flow_files(&[], Some(s), Some(a), None),
        "give the PR number",
    );
    // Two or more PRs need --dir.
    usage(
        flow_files(&[5, 6], Some(s), Some(a), None),
        "2 PRs need --dir",
    );
    usage(flow_files(&[5, 6], None, None, None), "2 PRs need --dir");
    // --summary or --audit with --dir.
    let tmp = tempfile::tempdir().unwrap();
    let dir = tmp.path();
    for (summary, audit) in [(Some(s), None), (None, Some(a)), (Some(s), Some(a))] {
        usage(
            flow_files(&[5], summary, audit, Some(dir)),
            "--summary and --audit don't go with --dir",
        );
    }
    // At most eight, each once.
    let nine: Vec<u64> = (1..=9).collect();
    usage(
        flow_files(&nine, None, None, Some(dir)),
        "9 PRs given; one batch merges at most 8",
    );
    usage(
        flow_files(&[5, 6, 5], None, None, Some(dir)),
        "PR #5 is given twice",
    );
    // Every file must be there.
    for pr in [101, 102] {
        std::fs::write(dir.join(format!("pr-{pr}-summary.txt")), "s").unwrap();
    }
    std::fs::write(dir.join("pr-101-audit.txt"), "a").unwrap();
    match flow_files(&[101, 102], None, None, Some(dir)) {
        Err(FilesError::Missing(e)) => {
            assert!(e.contains("PR #102's audit file"), "{e}");
            assert!(e.contains("pr-102-audit.txt isn't there"), "{e}");
            assert!(!e.contains("PR #101"), "{e}");
            assert!(e.ends_with("nothing was read from GitHub"), "{e}");
        }
        other => panic!("{other:?}"),
    }
    std::fs::write(dir.join("pr-102-audit.txt"), "a").unwrap();
    let batch = flow_files(&[102, 101], None, None, Some(dir)).unwrap();
    assert!(batch.batch);
    assert_eq!(
        batch.prs,
        [
            (
                102,
                dir.join("pr-102-summary.txt"),
                dir.join("pr-102-audit.txt")
            ),
            (
                101,
                dir.join("pr-101-summary.txt"),
                dir.join("pr-101-audit.txt")
            ),
        ]
    );
    // --dir also takes one PR.
    assert!(flow_files(&[101], None, None, Some(dir)).unwrap().batch);
}
