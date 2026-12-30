//! The recovery sheet's acknowledgement (`backup/sheet_shown`) and `backup/add_state`: when an add
//! that made the password stands, when it is undone, and what others may do meanwhile.

use super::*;

/// An add whose sheet isn't acknowledged within the wait is undone, its key first; an
/// acknowledgement that comes after is refused with `state.unavailable`, in words that say
/// nothing was added. The key then adds the drive again.
#[test] // spec: OPS-050
fn a_late_acknowledgement_is_refused_and_the_add_undone() {
    let mut fx = Fx::new();
    fx.stop();
    fx.sheet_ack_within = Some(Duration::from_millis(300));
    fx.start();
    let mut app = fx.app();
    let args = json!({"kind": "drive", "volume_guid": GUID});
    let key = next_key();
    let added = add_approved(&mut app, &args, &key);
    assert!(added["structured"]["recovery_sheet"].is_object(), "{added}");
    wait_until("the add is undone", || undone(&fx));
    let late = sheet_shown(&mut app, &added);
    assert_eq!(
        late["result"]["error"]["code"], "state.unavailable",
        "{late}"
    );
    assert_eq!(
        late["result"]["error"]["message"], "Nothing was added. Add BLUE as a backup drive again.",
        "{late}"
    );
    assert!(undone(&fx));
    let again = asked_once_undone(&mut app, &args, &key);
    assert_eq!(again["status"], "pending_confirmation", "{again}");
    drop(app);
    fx.stop();
}

/// An acknowledgement that comes while the add is being undone (the fail point makes it count
/// as late): refused with `backup.busy` and the words that say the add is being undone; the
/// add is undone, and the same acknowledgement is then refused with `state.unavailable`.
#[test] // spec: OPS-050
fn an_acknowledgement_while_the_add_is_undone_is_refused() {
    let mut fx = Fx::new();
    fx.fp.on(
        "backup.sheet_late",
        Box::new(|| Err(std::io::Error::other("late"))),
    );
    let mut app = fx.app();
    let args = json!({"kind": "drive", "volume_guid": GUID});
    let added = add_approved(&mut app, &args, &next_key());
    let late = sheet_shown(&mut app, &added);
    assert_eq!(late["result"]["error"]["code"], "backup.busy", "{late}");
    assert_eq!(late["result"]["error"]["message"], ADD_UNDOING, "{late}");
    wait_until("the add is undone", || undone(&fx));
    wait_until("the refusal says nothing was added", || {
        sheet_shown(&mut app, &added)["result"]["error"]["code"] == "state.unavailable"
    });
    drop(app);
    fx.stop();
}

/// An acknowledgement in time whose add's mark can't be cleared (`backup.unseen_clear` errs)
/// isn't `ok`: the add would stand with its mark, and the next start would undo a drive its
/// owner was told stands. It is refused with `state.unavailable`, in words that say nothing was
/// added, and the add is undone as an unacknowledged one is.
#[test] // spec: OPS-050
fn an_acknowledgement_whose_mark_cant_be_cleared_undoes_the_add() {
    let mut fx = Fx::new();
    let fails = Arc::new(AtomicBool::new(true));
    erring_while(&fx, "backup.unseen_clear", &fails);
    let mut app = fx.app();
    let args = json!({"kind": "drive", "volume_guid": GUID});
    let added = add_approved(&mut app, &args, &next_key());
    assert!(added["structured"]["recovery_sheet"].is_object(), "{added}");
    let refused = sheet_shown(&mut app, &added);
    let words = "Nothing was added. Add BLUE as a backup drive again.";
    assert_eq!(
        refused["result"]["error"]["code"], "state.unavailable",
        "{refused}"
    );
    assert_eq!(refused["result"]["error"]["message"], words, "{refused}");
    assert_owner_words("the refused acknowledgement", words);
    fails.store(false, Ordering::SeqCst);
    wait_until("the add is undone", || undone(&fx));
    let again = sheet_shown(&mut app, &added);
    assert_eq!(
        again["result"]["error"]["code"], "state.unavailable",
        "{again}"
    );
    drop(app);
    fx.stop();
}

/// Holds `backup/sheet_shown` before it is weighed (`backup.before_sheet_decision`) while the
/// returned flag is set; the second flag says an acknowledgement reached the hold.
fn hold_decisions(fx: &mut Fx) -> (Arc<AtomicBool>, Arc<AtomicBool>) {
    let (hold, reached) = (
        Arc::new(AtomicBool::new(true)),
        Arc::new(AtomicBool::new(false)),
    );
    {
        let (hold, reached) = (hold.clone(), reached.clone());
        fx.fp.on(
            "backup.before_sheet_decision",
            Box::new(move || {
                reached.store(true, Ordering::SeqCst);
                if hold.load(Ordering::SeqCst) {
                    Err(std::io::Error::other("the test holds the decision"))
                } else {
                    Ok(())
                }
            }),
        );
    }
    (hold, reached)
}

/// The core is slow to settle: the acknowledgement is held before it is weighed, and
/// `backup/add_state`, read by another session, says `waiting`. Weighed and answered `ok`, the
/// add still says `waiting` while its entry is there (held at `backup.before_unseen_clear`),
/// and `stood` once it is gone. Reading it changes nothing: the add waits on, and stands only
/// through its acknowledgement.
#[test] // spec: OPS-050
fn an_add_slow_to_settle_reads_waiting_then_stood() {
    let mut fx = Fx::new();
    let (hold, reached) = hold_decisions(&mut fx);
    let clearing = Arc::new(AtomicBool::new(true));
    {
        let clearing = clearing.clone();
        fx.fp.on(
            "backup.before_unseen_clear",
            Box::new(move || {
                if clearing.load(Ordering::SeqCst) {
                    Err(std::io::Error::other("the test holds the entry"))
                } else {
                    Ok(())
                }
            }),
        );
    }
    let mut app = fx.app();
    let mut cli = fx.panel();
    let args = json!({"kind": "drive", "volume_guid": GUID});
    let key = next_key();
    approve_from(&mut app, &mut cli, &args, &key);
    let added = cli.tool("backup.destination_add", args, Some(&key));
    let id = added["structured"]["destination"]["id"]
        .as_str()
        .unwrap()
        .to_string();
    for _ in 0..3 {
        assert_eq!(add_state(&mut app, &id), "waiting");
    }
    assert_eq!(destination_ids(&mut app), Vec::<String>::new(), "unchanged");
    let ok = std::thread::scope(|scope| {
        let ack = scope.spawn(|| sheet_shown(&mut cli, &added));
        wait_until("the acknowledgement is held", || {
            reached.load(Ordering::SeqCst)
        });
        assert_eq!(add_state(&mut app, &id), "waiting");
        hold.store(false, Ordering::SeqCst);
        ack.join().unwrap()
    });
    assert_eq!(ok["result"]["status"], "ok", "{ok}");
    // Its mark is cleared before the `ok`; its entry is still there.
    assert!(unseen_marks(&fx.env).is_empty());
    for _ in 0..3 {
        assert_eq!(add_state(&mut app, &id), "waiting");
    }
    clearing.store(false, Ordering::SeqCst);
    wait_until("the add reads stood", || {
        add_state(&mut app, &id) == "stood"
    });
    assert_eq!(add_state(&mut cli, &id), "stood");
    assert_eq!(destination_ids(&mut app), vec![id]);
    drop((app, cli));
    fx.stop();
}

/// The same, but the caller's connection closes while its acknowledgement is held: the add's
/// wait ends first, so it is undone, and `backup/add_state` goes from `waiting` (through
/// `undoing`) to `undone`; the held acknowledgement is then refused.
#[test] // spec: OPS-050
fn an_add_slow_to_settle_whose_caller_left_reads_undone() {
    let mut fx = Fx::new();
    let (hold, reached) = hold_decisions(&mut fx);
    let mut app = fx.app();
    let mut cli = fx.panel();
    let args = json!({"kind": "drive", "volume_guid": GUID});
    let key = next_key();
    approve_from(&mut app, &mut cli, &args, &key);
    let added = cli.tool("backup.destination_add", args, Some(&key));
    let id = added["structured"]["destination"]["id"]
        .as_str()
        .unwrap()
        .to_string();
    let request = json!({"jsonrpc": "2.0", "id": 901, "method": "backup/sheet_shown",
                         "params": {"destination": id}});
    cli.send_line(&request.to_string());
    wait_until("the acknowledgement is held", || {
        reached.load(Ordering::SeqCst)
    });
    assert_eq!(add_state(&mut app, &id), "waiting");
    drop(cli);
    let mut seen = Vec::new();
    wait_until("the add is undone", || {
        let now = add_state(&mut app, &id);
        if seen.last() != Some(&now) {
            seen.push(now.clone());
        }
        now == "undone"
    });
    assert!(
        seen.iter()
            .all(|s| ["waiting", "undoing", "undone"].contains(&s.as_str())),
        "{seen:?}"
    );
    hold.store(false, Ordering::SeqCst);
    wait_until("the add is undone", || undone(&fx));
    assert_eq!(add_state(&mut app, &id), "undone");
    drop(app);
    fx.stop();
}

/// A core that stops before it decides (its undo skipped, as by a stop): at the next start the
/// drive's add is `undoing` while the start's pass hasn't reached it, which isn't decided at
/// serve, and `undone` once the pass undid it.
#[test] // spec: OPS-050
fn after_a_restart_an_unsettled_add_reads_undoing_then_undone() {
    let mut fx = Fx::new();
    let (id, _) = leave_unseen(&mut fx);
    let pass = Arc::new(AtomicBool::new(true));
    {
        let pass = pass.clone();
        fx.fp.on(
            "backup.before_unseen_pass",
            Box::new(move || {
                if pass.load(Ordering::SeqCst) {
                    Err(std::io::Error::other("the test holds the pass"))
                } else {
                    Ok(())
                }
            }),
        );
    }
    fx.start();
    let mut app = fx.app();
    assert_eq!(add_state(&mut app, &id), "undoing");
    pass.store(false, Ordering::SeqCst);
    wait_unmarked(&fx.env);
    assert_eq!(add_state(&mut app, &id), "undone");
    drop(app);
    fx.stop();
}

/// An id no add ever had is `undone`: after a restart the core can't tell it from an add it
/// undid, and either way nothing stands. One that isn't a destination id is `params.invalid`,
/// and a session that doesn't share `backups.v1` is refused, both in plain words.
#[test] // spec: OPS-050, OPS-103
fn add_state_of_an_id_never_added_is_undone() {
    let mut fx = Fx::new();
    let mut app = fx.app();
    let mut cli = fx.cli();
    assert_eq!(add_state(&mut app, "dst_0000abcd"), "undone");
    assert_eq!(add_state(&mut cli, "dst_0000abcd"), "undone");
    let bad = app.call("backup/add_state", json!({"destination": "x"}));
    assert_eq!(bad["result"]["error"]["code"], "params.invalid", "{bad}");
    assert_eq!(bad["result"]["error"]["message"], SHEET_UNKNOWN, "{bad}");
    let mut plain = TestApp::start_with_capabilities(
        &fx.env,
        Some(&fx.ws),
        &[],
        lil_testkit::TEST_APP_CAPABILITIES,
    );
    let refused = plain.call("backup/add_state", json!({"destination": "dst_0000abcd"}));
    assert_eq!(
        refused["result"]["error"]["code"], "caller.not_allowed",
        "{refused}"
    );
    assert_eq!(
        refused["result"]["error"]["message"], ADD_STATE_NOT_ALLOWED,
        "{refused}"
    );
    assert_owner_words("backup/add_state's refusal", ADD_STATE_NOT_ALLOWED);
    drop((app, cli, plain));
    fx.stop();
}

/// `backup/add_state` reads which drives are hidden before the records: a left add the
/// start's pass undoes between the two reads (run at `backup.before_add_state_records`) reads
/// `undone`, never `stood`. The pass is let finish there, its drive shown again, before the
/// second read: its change for the drive, announced once the drive is shown, is the barrier.
#[test] // spec: OPS-050
fn add_state_reads_the_hidden_drives_before_the_records() {
    let mut fx = Fx::new();
    let (id, _) = leave_unseen(&mut fx);
    let pass = Arc::new(AtomicBool::new(true));
    {
        let pass = pass.clone();
        fx.fp.on(
            "backup.before_unseen_pass",
            Box::new(move || {
                if pass.load(Ordering::SeqCst) {
                    Err(std::io::Error::other("the test holds the pass"))
                } else {
                    Ok(())
                }
            }),
        );
    }
    let between = Arc::new(AtomicBool::new(false));
    // Connected before the pass goes on, so it hears the pass's change for the drive.
    let watcher: Arc<Mutex<Option<TestApp>>> = Arc::new(Mutex::new(None));
    {
        let (between, pass, watcher) = (between.clone(), pass.clone(), watcher.clone());
        let id = id.clone();
        fx.fp.on(
            "backup.before_add_state_records",
            Box::new(move || {
                if between.swap(false, Ordering::SeqCst) {
                    // The pass runs on the core's other worker while this one waits.
                    tokio::task::block_in_place(|| {
                        pass.store(false, Ordering::SeqCst);
                        let mut watcher = watcher.lock().unwrap();
                        let watcher = watcher.as_mut().expect("the watcher is connected");
                        let mut seen = Vec::new();
                        while next_change(watcher, &mut seen)["destination"] != id.as_str() {}
                    });
                }
                Ok(())
            }),
        );
    }
    fx.start();
    let mut app = fx.app();
    assert_eq!(add_state(&mut app, &id), "undoing");
    *watcher.lock().unwrap() = Some(fx.app());
    between.store(true, Ordering::SeqCst);
    assert_eq!(add_state(&mut app, &id), "undone");
    assert!(
        !between.load(Ordering::SeqCst),
        "the pass ran between the reads"
    );
    wait_unmarked(&fx.env);
    drop(watcher);
    drop(app);
    fx.stop();
}

/// A start that couldn't read the marks can't tell a drive whose add is left from one that
/// stands: while it can't, any record reads `undoing`, with no reason.
#[test] // spec: OPS-050
fn while_the_marks_are_unread_any_record_reads_undoing() {
    let mut fx = Fx::new();
    let mut app = fx.app();
    let args = json!({"kind": "drive", "volume_guid": GUID});
    let added = add_approved(&mut app, &args, &next_key());
    assert_eq!(added["status"], "ok", "{added}");
    shown(&mut app, &added);
    let id = added["structured"]["destination"]["id"]
        .as_str()
        .unwrap()
        .to_string();
    wait_until("the add reads stood", || {
        add_state(&mut app, &id) == "stood"
    });
    drop(app);
    fx.stop();
    fx.fp.on(
        "backup.unseen_read",
        Box::new(|| Err(std::io::Error::other("the test fails the read"))),
    );
    fx.start();
    let mut app = fx.app();
    assert_eq!(add_state_read(&mut app, &id), ("undoing".to_string(), None));
    assert_eq!(add_state(&mut app, "dst_0000abcd"), "undone");
    drop(app);
    fx.stop();
}

/// An add whose caller's connection closes before it acknowledges the sheet is undone at once,
/// without waiting out the 2 minutes.
#[test] // spec: OPS-050
fn an_add_whose_caller_left_before_the_acknowledgement_is_undone() {
    let mut fx = Fx::new();
    let mut app = fx.app();
    let mut cli = fx.panel();
    let args = json!({"kind": "drive", "volume_guid": GUID});
    let key = next_key();
    approve_from(&mut app, &mut cli, &args, &key);
    let added = cli.tool("backup.destination_add", args, Some(&key));
    assert!(added["structured"]["recovery_sheet"].is_object(), "{added}");
    assert_eq!(
        lil_core::backup::records::load(&fx.env.env).unwrap().len(),
        1
    );
    drop(cli);
    wait_until("the add is undone", || undone(&fx));
    let listed = app.tool("backup.destinations", json!({}), None);
    assert_eq!(listed["structured"]["destinations"], json!([]), "{listed}");
    drop(app);
    fx.stop();
}

/// An acknowledgement the core took but whose answer is lost (`backup.sheet_answer_lost`: the
/// connection closes instead) was heard: the add stands, and a new connection reads `stood`.
/// One lost before the core weighs it (`backup.sheet_request_lost`) ends the add's wait as for
/// a caller that left: the add is undone, and a new connection reads `undone`.
#[test] // spec: OPS-050
fn an_acknowledgement_whose_answer_is_lost_stands_and_one_lost_before_it_counts_is_undone() {
    for (point, after) in [
        ("backup.sheet_answer_lost", "stood"),
        ("backup.sheet_request_lost", "undone"),
    ] {
        let mut fx = Fx::new();
        let mut app = fx.app();
        let mut panel = fx.panel();
        let args = json!({"kind": "drive", "volume_guid": GUID});
        let key = next_key();
        approve_from(&mut app, &mut panel, &args, &key);
        let added = panel.tool("backup.destination_add", args, Some(&key));
        let id = added["structured"]["destination"]["id"]
            .as_str()
            .unwrap_or_else(|| panic!("{added}"))
            .to_string();
        fx.fp
            .on(point, Box::new(|| Err(std::io::Error::other("lost"))));
        panel.send_line(
            &json!({"jsonrpc": "2.0", "id": 9999, "method": "backup/sheet_shown",
                "params": {"destination": id}})
            .to_string(),
        );
        assert!(
            panel.wait_closed(Duration::from_secs(30)),
            "{point}: the connection closes"
        );
        let mut reader = fx.panel();
        wait_until(&format!("{point}: the add reads {after}"), || {
            add_state(&mut reader, &id) == after
        });
        let listed = app.tool("backup.destinations", json!({}), None);
        let ids: Vec<&Value> = listed["structured"]["destinations"]
            .as_array()
            .unwrap()
            .iter()
            .map(|d| &d["id"])
            .collect();
        assert_eq!(
            ids.len(),
            usize::from(after == "stood"),
            "{point}: {listed}"
        );
        drop((app, panel, reader));
        fx.stop();
    }
}

/// Only the session that got the add's answer acknowledges its sheet: another app's
/// acknowledgement is refused with `caller.not_allowed`, one naming no drive being added with
/// `params.invalid`, both in plain words, and neither settles the add; the add's own then does.
#[test] // spec: OPS-050
fn an_acknowledgement_from_another_session_is_refused() {
    let mut fx = Fx::new();
    let mut app = fx.app();
    let mut cli = fx.panel();
    let args = json!({"kind": "drive", "volume_guid": GUID});
    let key = next_key();
    approve_from(&mut app, &mut cli, &args, &key);
    let added = cli.tool("backup.destination_add", args.clone(), Some(&key));
    let other = sheet_shown(&mut app, &added);
    assert_eq!(
        other["result"]["error"]["code"], "caller.not_allowed",
        "{other}"
    );
    assert_eq!(
        other["result"]["error"]["message"], SHEET_NOT_YOURS,
        "{other}"
    );
    assert_owner_words("an acknowledgement from another app", SHEET_NOT_YOURS);
    let unknown = cli.call("backup/sheet_shown", json!({"destination": "dst_00000000"}));
    assert_eq!(
        unknown["result"]["error"]["code"], "params.invalid",
        "{unknown}"
    );
    assert_eq!(
        unknown["result"]["error"]["message"], SHEET_UNKNOWN,
        "{unknown}"
    );
    assert_owner_words("an acknowledgement of no drive being added", SHEET_UNKNOWN);
    let retry = cli.tool("backup.destination_add", args, Some(&key));
    assert_eq!(
        retry["error"]["message"], ADD_SETTLING,
        "still settling: {retry}"
    );
    shown(&mut cli, &added);
    // Again from its own session: still `ok`; from another: still refused.
    shown(&mut cli, &added);
    let other = sheet_shown(&mut app, &added);
    assert_eq!(
        other["result"]["error"]["code"], "caller.not_allowed",
        "{other}"
    );
    let id = added["structured"]["destination"]["id"].clone();
    wait_until("the drive is listed", || {
        status(&mut app)["destinations"][0]["id"] == id
    });
    drop(cli);
    drop(app);
    fx.stop();
}

/// A core that stops while an add waits for its sheet's acknowledgement: its next start's pass
/// undoes the add (no backup was made to it), and leaves no mark.
#[test] // spec: OPS-050
fn a_core_that_stops_before_the_acknowledgement_undoes_the_add_at_its_next_start() {
    let mut fx = Fx::new();
    let mut app = fx.app();
    let mut cli = fx.panel();
    let args = json!({"kind": "drive", "volume_guid": GUID});
    let key = next_key();
    approve_from(&mut app, &mut cli, &args, &key);
    let added = cli.tool("backup.destination_add", args, Some(&key));
    assert!(added["structured"]["recovery_sheet"].is_object(), "{added}");
    fx.stop();
    drop(cli);
    drop(app);
    fx.start();
    wait_until("the next start undoes the add", || undone(&fx));
    let mut app = fx.app();
    assert!(checking(&mut app).is_empty());
    assert_eq!(status(&mut app)["destinations"], json!([]));
    assert!(
        fx.store
            .get(&entry(
                added["structured"]["destination"]["id"].as_str().unwrap()
            ))
            .unwrap()
            .is_none()
    );
    drop(app);
    fx.stop();
}

/// The waiting refusal's words are Appendix L's sentence, character for character (a lost `\`
/// continuation once left a run of spaces in them).
#[test] // spec: OPS-050
fn the_waiting_refusal_is_appendix_ls_sentence() {
    let spec = std::fs::read_to_string(
        std::path::Path::new(env!("CARGO_MANIFEST_DIR"))
            .join("../../docs/superpowers/specs/2026-10-12-lilith-design.md"),
    )
    .unwrap();
    let sheet = spec
        .lines()
        .find(|l| l.starts_with("- **The recovery sheet**"))
        .expect("Appendix L's recovery sheet bullet");
    assert!(
        sheet.contains(&format!("\"{SHEET_WAITING}\"")),
        "{SHEET_WAITING:?} isn't Appendix L's sentence"
    );
    assert_eq!(
        SHEET_WAITING,
        "LILITH is waiting for the recovery sheet of the drive you just added to be shown. Try \
         again once it's on screen."
    );
}

/// While an add that made the password waits for its sheet to be acknowledged, it holds no
/// lock: an add of another drive (at its ask), `backup/reconnectable` and `backup/reconnect`
/// are refused at once with `backup.busy` in words that say why, and a remove of another drive
/// goes ahead. Once the sheet is acknowledged, an add of another drive asks as usual and takes
/// the one password.
#[test] // spec: OPS-050
fn while_an_add_waits_for_its_sheet_others_are_refused_and_a_remove_goes_ahead() {
    let mut fx = Fx::new();
    let mut app = fx.app();
    let mut cli = fx.panel();
    let args = json!({"kind": "drive", "volume_guid": GUID});
    let key = next_key();
    approve_from(&mut app, &mut cli, &args, &key);
    let added = cli.tool("backup.destination_add", args, Some(&key));
    assert!(added["structured"]["recovery_sheet"].is_object(), "{added}");

    let second = json!({"kind": "drive", "volume_guid": GUID2});
    let asked = app.tool("backup.destination_add", second.clone(), Some(&next_key()));
    assert_eq!(asked["error"]["code"], "backup.busy", "{asked}");
    assert_eq!(asked["error"]["message"], SHEET_WAITING, "{asked}");
    let listed = reconnectable(&mut fx.cli());
    assert_eq!(listed["error"]["code"], "backup.busy", "{listed}");
    assert_eq!(listed["error"]["message"], SHEET_WAITING, "{listed}");
    let reconnected = reconnect(
        &mut fx.cli(),
        GUID2,
        "cccc3333",
        "ABCD EFGH IJKL MNOP QRST UVWX YZ23 4567 ABCD EFGH IJKL MNOP QRST",
    );
    assert_eq!(reconnected["error"]["code"], "backup.busy", "{reconnected}");
    assert_eq!(
        reconnected["error"]["message"], SHEET_WAITING,
        "{reconnected}"
    );
    assert_owner_words("a refusal while an add waits for its sheet", SHEET_WAITING);

    // Another destination (written here by hand: no add or reconnect can make one now) is
    // removed without waiting for the add.
    let saved = lil_core::backup::records::load(&fx.env.env).unwrap();
    let other = lil_core::backup::records::Record {
        id: "dst_3333cccc".into(),
        label: "Other".into(),
        volume_guid: GUID2.into(),
        ..saved[0].clone()
    };
    let rt = tokio::runtime::Builder::new_current_thread()
        .build()
        .unwrap();
    rt.block_on(lil_core::backup::records::add(
        &fx.env.env,
        &other,
        &FailPoints::none(),
    ))
    .unwrap();
    let (removed, _) = approved(
        &mut app,
        "backup.destination_remove",
        json!({"id": "dst_3333cccc"}),
    );
    assert_eq!(removed["status"], "ok", "{removed}");
    let left = lil_core::backup::records::load(&fx.env.env).unwrap();
    assert_eq!(left.len(), 1, "only the add's record: {left:?}");

    // Acknowledged: the add stands, and the next drive takes its password, with no sheet.
    shown(&mut cli, &added);
    let id = added["structured"]["destination"]["id"].as_str().unwrap();
    let (by_app, _) = approved(&mut app, "backup.destination_add", second);
    assert_eq!(by_app["status"], "ok", "{by_app}");
    assert!(by_app["structured"]["recovery_sheet"].is_null(), "{by_app}");
    let next = by_app["structured"]["destination"]["id"].as_str().unwrap();
    let password = |id: &str| {
        fx.shared
            .secrets
            .get(&entry(id))
            .unwrap()
            .expect("the entry")
            .expose()
            .to_string()
    };
    assert_eq!(password(next), password(id), "one password");
    assert_eq!(destination_ids(&mut app).len(), 2);
    drop((app, cli));
    fx.stop();
}

/// A core that stops right after an add's sheet was acknowledged: the add stands at its next
/// start, listed and not checked, with no mark left.
#[test] // spec: OPS-050
fn a_core_that_stops_after_the_acknowledgement_keeps_the_add() {
    let mut fx = Fx::new();
    let mut app = fx.app();
    let mut cli = fx.panel();
    let args = json!({"kind": "drive", "volume_guid": GUID});
    let key = next_key();
    approve_from(&mut app, &mut cli, &args, &key);
    let added = cli.tool("backup.destination_add", args, Some(&key));
    shown(&mut cli, &added);
    fx.stop();
    drop(cli);
    drop(app);
    fx.start();
    let mut app = fx.app();
    let id = added["structured"]["destination"]["id"].clone();
    let now = status(&mut app);
    assert_eq!(now["destinations"][0]["id"], id, "{now}");
    assert_ne!(now["destinations"][0]["checking"], json!(true), "{now}");
    assert!(unseen_marks(&fx.env).is_empty());
    assert!(fx.drive.root.join(BACKUPS_FOLDER).exists());
    drop(app);
    fx.stop();
}

/// A new password's drive whose sheet isn't acknowledged yet is hidden from every caller: the
/// caller's `backup.run {}` and named run are refused and touch nothing, its `backup.list` finds
/// no such destination, and `backup.status` lists none; its drive is still taken. Once the app
/// that asked acknowledges the sheet, it is listed, and no mark is left.
#[test] // spec: OPS-050
fn a_drive_being_added_is_hidden_till_its_sheet_is_acknowledged() {
    let mut fx = Fx::new();
    let mut app = fx.app();
    let mut cli = fx.panel();
    let args = json!({"kind": "drive", "volume_guid": GUID});
    let key = next_key();
    approve_from(&mut app, &mut cli, &args, &key);
    let added = cli.tool("backup.destination_add", args, Some(&key));
    assert_eq!(added["status"], "ok", "{added}");
    assert!(added["structured"]["recovery_sheet"].is_object(), "{added}");
    let id = added["structured"]["destination"]["id"]
        .as_str()
        .unwrap()
        .to_string();

    for args in [json!({}), json!({"destination": id})] {
        let run = app.tool("backup.run", args, Some(&next_key()));
        assert_eq!(run["error"]["code"], "backup.no_destination", "{run}");
    }
    let list = app.tool("backup.list", json!({"destination": id}), None);
    assert_eq!(list["error"]["code"], "params.invalid", "{list}");
    // Hidden, its drive is still taken: another add there is refused when it asks, as every
    // add is while this one waits for its sheet.
    let again = app.tool(
        "backup.destination_add",
        json!({"kind": "drive", "volume_guid": GUID}),
        Some(&next_key()),
    );
    assert_eq!(again["error"]["code"], "backup.busy", "{again}");
    assert_eq!(again["error"]["message"], SHEET_WAITING, "{again}");
    assert_eq!(status(&mut app)["destinations"], json!([]));
    assert_eq!(restic_calls(&fx.drive, "backup"), 0);
    assert_eq!(restic_calls(&fx.drive, "snapshots"), 0);
    assert_eq!(unseen_marks(&fx.env), std::slice::from_ref(&id));

    shown(&mut cli, &added);
    // Listed and unmarked by the time the acknowledgement is answered.
    assert_eq!(status(&mut app)["destinations"][0]["id"], json!(id));
    assert!(unseen_marks(&fx.env).is_empty());
    drop(cli);
    drop(app);
    fx.stop();
    assert!(unseen_marks(&fx.env).is_empty());
}

/// A fault in `backup/sheet_shown` once it cleared the add's mark, before the add is decided:
/// the committed clear is the decision, so the add stands. The call ends with `core.bug` (no
/// refusal the panel reads as "not added"), the add's task reads the mark (absent) and lists
/// it, `backup/add_state` reads `stood`, and it is still listed after a restart.
#[test] // spec: OPS-050
fn a_fault_after_the_acknowledgements_clear_leaves_the_add_standing() {
    let mut fx = Fx::new();
    fx.fp.on(
        "backup.mark_cleared",
        Box::new(|| panic!("the test faults the acknowledgement once the mark is cleared")),
    );
    let mut app = fx.app();
    let args = json!({"kind": "drive", "volume_guid": GUID});
    let added = add_approved(&mut app, &args, &next_key());
    assert!(added["structured"]["recovery_sheet"].is_object(), "{added}");
    let id = added["structured"]["destination"]["id"]
        .as_str()
        .unwrap()
        .to_string();
    let faulted = sheet_shown(&mut app, &added);
    assert_eq!(faulted["result"]["error"]["code"], "core.bug", "{faulted}");
    wait_until("the add stands", || add_state(&mut app, &id) == "stood");
    let listed = app.tool("backup.destinations", json!({}), None);
    assert_eq!(
        listed["structured"]["destinations"][0]["id"],
        json!(id),
        "{listed}"
    );
    assert_eq!(
        listed["structured"]["destinations"][0]["checking"], false,
        "{listed}"
    );
    assert!(unseen_marks(&fx.env).is_empty());
    drop(app);
    fx.stop();
    fx.start();
    let mut app = fx.app();
    let listed = app.tool("backup.destinations", json!({}), None);
    assert_eq!(
        listed["structured"]["destinations"][0]["id"],
        json!(id),
        "{listed}"
    );
    assert_eq!(
        listed["structured"]["destinations"][0]["checking"], false,
        "{listed}"
    );
    assert!(fx.store.get(&entry(&id)).unwrap().is_some());
    drop(app);
    fx.stop();
}

/// A clear that reports an error though it committed (`backup.mark_cleared` errs): the mark,
/// read back, is gone, so the acknowledgement answers `ok` and the add stands.
#[test] // spec: OPS-050
fn a_clear_that_errs_though_it_committed_answers_ok_and_the_add_stands() {
    let mut fx = Fx::new();
    fx.fp.on(
        "backup.mark_cleared",
        Box::new(|| Err(std::io::Error::other("the commit reported an error"))),
    );
    let mut app = fx.app();
    let args = json!({"kind": "drive", "volume_guid": GUID});
    let added = add_approved(&mut app, &args, &next_key());
    let id = added["structured"]["destination"]["id"]
        .as_str()
        .unwrap()
        .to_string();
    shown(&mut app, &added);
    wait_until("the add stands", || add_state(&mut app, &id) == "stood");
    assert!(unseen_marks(&fx.env).is_empty());
    assert!(!undone(&fx));
    drop(app);
    fx.stop();
}

/// The add flow up to an acknowledgement whose clear's outcome can't be read back (the mark
/// unreadable, `backup.mark_read` errs while `unreadable` is set): sent from the panel's
/// connection, which the core closes instead of answering. `committed`: the clear committed
/// (it reports an error all the same); else it never ran. The add's id.
fn ack_unread(fx: &Fx, app: &mut TestApp, unreadable: &Arc<AtomicBool>, committed: bool) -> String {
    let not_run = Arc::new(AtomicBool::new(!committed));
    erring_while(fx, "backup.unseen_clear", &not_run);
    let reported = Arc::new(AtomicBool::new(committed));
    erring_while(fx, "backup.mark_cleared", &reported);
    erring_while(fx, "backup.mark_read", unreadable);
    let mut panel = fx.panel();
    let args = json!({"kind": "drive", "volume_guid": GUID});
    let key = next_key();
    approve_from(app, &mut panel, &args, &key);
    let added = panel.tool("backup.destination_add", args, Some(&key));
    let id = added["structured"]["destination"]["id"]
        .as_str()
        .unwrap_or_else(|| panic!("{added}"))
        .to_string();
    panel.send_line(
        &json!({"jsonrpc": "2.0", "id": 9999, "method": "backup/sheet_shown",
            "params": {"destination": id}})
        .to_string(),
    );
    // No answer at all, so no code the panel could read as "not added".
    assert!(
        panel.wait_closed(Duration::from_secs(30)),
        "the connection closes"
    );
    not_run.store(false, Ordering::SeqCst);
    reported.store(false, Ordering::SeqCst);
    id
}

/// An acknowledgement whose mark can't be read back: nothing is removed (record, entry,
/// folders), the drive is left checking and `backup/add_state` reads `undoing` with no reason;
/// once the mark can be read, the retry decides it by the mark: present (the clear never ran),
/// it is undone; absent (the clear committed), it stands.
#[test] // spec: OPS-050
fn an_acknowledgement_whose_mark_cant_be_read_is_decided_by_the_retry() {
    for committed in [false, true] {
        let mut fx = Fx::new();
        fx.stop();
        fx.away_poll = Some(Duration::from_millis(50));
        fx.start();
        let mut app = fx.app();
        let unreadable = Arc::new(AtomicBool::new(true));
        let id = ack_unread(&fx, &mut app, &unreadable, committed);
        wait_until("the drive is left checking", || {
            checking(&mut app) == [id.clone()]
        });
        assert_eq!(add_state_read(&mut app, &id), ("undoing".to_string(), None));
        // Another app's acknowledgement is refused as for a settled add, its connection kept;
        // only the session that asked gets no answer.
        let other = app.method("backup/sheet_shown", json!({"destination": id}));
        assert_eq!(
            other["result"]["error"]["code"], "caller.not_allowed",
            "{other}"
        );
        assert_eq!(
            other["result"]["error"]["message"], SHEET_NOT_YOURS,
            "{other}"
        );
        assert_eq!(
            checking(&mut app),
            std::slice::from_ref(&id),
            "the connection is still served"
        );
        assert_eq!(
            lil_core::backup::records::load(&fx.env.env).unwrap().len(),
            1
        );
        assert!(fx.store.get(&entry(&id)).unwrap().is_some());
        assert!(fx.drive.root.join(BACKUPS_FOLDER).join(REPO_ID).is_dir());
        unreadable.store(false, Ordering::SeqCst);
        if committed {
            fx.retry_until("the retry finds the add stood", || {
                add_state(&mut app, &id) == "stood"
            });
            assert!(checking(&mut app).is_empty());
            let listed = app.tool("backup.destinations", json!({}), None);
            assert_eq!(
                listed["structured"]["destinations"][0]["id"],
                json!(id),
                "{listed}"
            );
            assert!(fx.store.get(&entry(&id)).unwrap().is_some());
        } else {
            fx.retry_until("the retry undoes the add", || undone(&fx));
            assert!(fx.store.get(&entry(&id)).unwrap().is_none());
        }
        drop(app);
        fx.stop();
    }
}

/// A core that stops while an acknowledgement's outcome is unknown, the mark still there (the
/// clear never ran): the next start finishes undoing the add, as any drive left marked.
#[test] // spec: OPS-050
fn a_stop_while_an_acknowledgement_is_unknown_is_finished_by_the_next_start() {
    let mut fx = Fx::new();
    let mut app = fx.app();
    let unreadable = Arc::new(AtomicBool::new(true));
    let id = ack_unread(&fx, &mut app, &unreadable, false);
    wait_until("the drive is left checking", || {
        checking(&mut app) == [id.clone()]
    });
    drop(app);
    fx.stop();
    unreadable.store(false, Ordering::SeqCst);
    fx.start();
    wait_until("the next start finishes the undo", || undone(&fx));
    assert!(fx.store.get(&entry(&id)).unwrap().is_none());
    fx.stop();
}
