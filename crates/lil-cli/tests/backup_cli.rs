//! `lil backup password-command` against the real `lil` and `lil-core` (OPS-050; Appendix L
//! "The password"), run the way a script or an agent would run it, with stdout piped: with no
//! core it starts none, and with a core it is refused, since its parent is this test and not a
//! restic the core started. Either way it prints nothing, on either stream, and exits 2.

use lil_testkit::{CoreFixture, TestEnv};

const DST: &str = "dst_0123abcd";

#[test] // spec: OPS-050
fn with_no_core_it_starts_none_and_prints_nothing() {
    let env = TestEnv::new();
    let out = env.lil(&["backup", "password-command", DST]);
    assert_eq!(out.code, 2, "{out:?}");
    assert!(out.stdout.is_empty(), "{out:?}");
    assert!(out.stderr.is_empty(), "{out:?}");
    let status = env.lil(&["status", "--no-start"]);
    assert_eq!(status.code, 3, "no core was started: {status:?}");
}

#[test] // spec: OPS-050
fn a_script_running_it_is_refused_and_it_prints_nothing() {
    let env = TestEnv::new();
    let _core = CoreFixture::start(&env);
    let out = env.lil(&["backup", "password-command", DST]);
    assert_eq!(out.code, 2, "{out:?}");
    assert!(out.stdout.is_empty(), "{out:?}");
    assert!(out.stderr.is_empty(), "{out:?}");
}
