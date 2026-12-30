//! How a name is found and swapped in free text: a place's exact file name, a QML file, model
//! names, brackets, web addresses and long names.

use super::*;

/// Writes `lines` into today's `lil-core` log, each at the clock's time.
fn log_lines(t: &TestEnv, clock: &FakeClock, lines: &[&str]) {
    let secs = clock
        .utc_now()
        .duration_since(std::time::UNIX_EPOCH)
        .unwrap()
        .as_secs() as i64;
    let date = lil_schema::time::date(secs);
    let time = &lil_schema::time::rfc3339(secs)[11..19];
    let text: String = lines.iter().map(|l| log_line(&date, time, l)).collect();
    write_file(
        &t.env.logs_dir().join(format!("lil-core.{date}.log")),
        text.as_bytes(),
    );
}

/// ComfyUI outputs whose names hold a date, a leading counter, a hash, a
/// temporary word or a GUID beside a person's name are each swapped for their label wherever
/// the exact name stands (the finding's place, its message and detail, the logs); none is
/// left in the shareable bundle, and the full form keeps them all.
#[tokio::test] // spec: QA-084
async fn a_file_places_exact_name_is_swapped_wherever_it_stands() {
    let t = TestEnv::new();
    let clock = FakeClock::new();
    let (d, bus) = diagnostics_on(&t.env, &clock);
    let ctx = common::ctx(&t, CallerKind::Cli, &bus);
    let names = [
        "2026-12-20_Sample Name_00001_.png",
        "00001_Sample Person.png",
        "Sample_a1b2c3d4e5f6a7b8.png",
        "Sämple tmpa8x9k2.png",
        "Sämplé 3f2504e0-4f89-11d3-9a0c-0305e82c3301.png",
    ];
    for name in names {
        Reporter::report(
            &*d,
            &codes::STORE_FILE_UNUSABLE,
            PlaceComponent::File,
            &format!(r"D:\Clients\Sample Name\{name}"),
            Op::of("inbox.take_output"),
            &format!("The Inbox gave up on the ComfyUI output {name}: it is locked"),
            json!({"file": name}),
        );
    }
    let line = format!("took {}", names.join(", "));
    log_lines(&t, &clock, &[&line]);
    for name in names {
        let id = d
            .findings(None, None)
            .findings
            .into_iter()
            .find(|f| f.place == format!("file:{name}"))
            .unwrap_or_else(|| panic!("no finding at {name}"))
            .id;
        let (shareable, full) = both_forms(&d, &ctx, &id).await;
        let text = joined(&shareable);
        for word in names.iter().copied().chain([
            "Sample",
            "Sämple",
            "Sämplé",
            "Person",
            "a1b2c3d4e5f6a7b8",
            "tmpa8x9k2",
            "3f2504e0",
        ]) {
            assert!(
                !text.contains(word),
                "{word} is in the shareable bundle:\n{text}"
            );
        }
        assert!(text.contains("the ComfyUI output inbox file "), "{text}");
        let full_text = joined(&full);
        assert!(
            full_text.contains(&format!("the ComfyUI output {name}: it is locked"))
                && full_text.contains("took 2026-12-20_Sample Name_00001_.png, "),
            "{full_text}"
        );
        for name in names {
            assert!(full_text.contains(name), "{name}:\n{full_text}");
        }
    }
}

/// In the shareable form a QML place's file is numbered
/// unless it is one of the suite's QML files (by its repo path or its name), whatever its
/// shape (a `.qml` or `.js` file, letters alone, a relative path), and is swapped in its
/// message and data too; the suite's own file keeps its name; the full form keeps all.
#[tokio::test] // spec: QA-084, QA-118
async fn a_qml_places_file_is_numbered_unless_it_is_the_suites_own() {
    let t = TestEnv::new();
    let clock = FakeClock::new();
    let (d, bus) = diagnostics_on(&t.env, &clock);
    let ctx = common::ctx(&t, CallerKind::Cli, &bus);
    let finding_of = |found: &BTreeMap<String, String>| -> Value {
        serde_json::from_str(&found["finding.json"]).unwrap()
    };
    let user = [
        ("notes.qml:4", "notes.qml", "4"),
        ("Sample:5", "Sample", "5"),
        ("pages/Sample Diary.qml:3", "Sample Diary.qml", "3"),
        ("x.js:2", "x.js", "2"),
        ("Sample Name notes.txt:6", "Sample Name notes.txt", "6"),
        (
            "Sample Page (2).qml:7 (js)",
            "Sample Page (2).qml",
            "7 (js)",
        ),
    ];
    for (subject, name, _) in user {
        d.report(
            &codes::UI_QT_WARNING,
            Place::new(Component::Qml, subject),
            &format!("{name}: a binding loop"),
            json!({"file": name}),
        );
    }
    for (subject, name, line) in user {
        let place = Place::new(Component::Qml, subject);
        let id = finding_id(codes::UI_QT_WARNING.code, &place);
        let (shareable, full) = both_forms(&d, &ctx, &id).await;
        let finding = finding_of(&shareable);
        let shared = finding["finding"]["place"].as_str().unwrap();
        assert!(
            shared.starts_with("qml:file ") && shared.ends_with(&format!(":{line}")),
            "{subject}: {shared}"
        );
        let message = finding["occurrences"][0]["message"].as_str().unwrap();
        assert!(
            message.starts_with("file ") && message.ends_with(": a binding loop"),
            "{subject}: {message}"
        );
        let text = joined(&shareable);
        assert!(
            !text.contains("Sample")
                && !text.contains("notes")
                && !text.contains(&format!("\"{name}\""))
                && !text.contains(&id),
            "{subject}:\n{text}"
        );
        assert_eq!(
            finding_of(&full)["finding"]["place"],
            format!("qml:{subject}")
        );
        assert!(joined(&full).contains(&format!("{name}: a binding loop")));
    }

    // The suite's own QML file, by its name and by its repo path, keeps its name.
    for subject in [
        "Theme.qml:12",
        "apps/lil-ui-kit/qml/Theme.qml:12",
        "apps/lil-ui-kit/qml/Theme.qml:12 (default)",
    ] {
        let place = Place::new(Component::Qml, subject);
        d.report(
            &codes::UI_QT_WARNING,
            place.clone(),
            "Theme.qml: a binding loop",
            json!({}),
        );
        let id = finding_id(codes::UI_QT_WARNING.code, &place);
        let (shareable, full) = both_forms(&d, &ctx, &id).await;
        assert_eq!(
            finding_of(&shareable)["finding"]["place"],
            format!("qml:{subject}")
        );
        let text = joined(&shareable);
        assert!(
            text.contains(&id) && text.contains("Theme.qml: a binding loop"),
            "{text}"
        );
        assert_eq!(
            finding_of(&full)["finding"]["place"],
            format!("qml:{subject}")
        );
    }
}

/// Model file names in the logs and in a message, with or
/// without a finding. A name the registry knows is swapped whole, a quote, bracket or `=`
/// inside it and all; a name nothing knows is numbered, a bracket or a space before its
/// extension and all, and so is one that only ends in a hub file's name; a
/// ComfyUI lead-in stays; a hub file's name standing alone stays; the full form keeps every
/// name.
#[tokio::test] // spec: QA-084, QA-110
async fn model_names_in_free_text_are_hidden_unless_from_a_hub() {
    let t = TestEnv::new();
    let ws = t.make_workspace("models");
    write_file(
        &ws.join("registry").join("models.yaml"),
        format!(
            "- id: hub-entry\n  files:\n\
             \x20   - path: ComfyUI/models/checkpoints/base.safetensors\n      sha256: \"{}\"\n      source: {{hub: civitai, version_id: 7}}\n\
             \x20   - path: ComfyUI/models/loras/lora.safetensors\n      sha256: \"{}\"\n      source: {{hub: civitai, version_id: 8}}\n\
             - id: own-entry\n  files:\n\
             \x20   - path: \"ComfyUI/models/checkpoints/Sample Wedding.safetensors\"\n      sha256: \"{}\"\n\
             \x20   - path: \"ComfyUI/models/loras/Sample O'Name.safetensors\"\n\
             \x20   - path: \"ComfyUI/models/loras/Sample Name (SDXL).safetensors\"\n\
             \x20   - path: \"ComfyUI/models/loras/Name=v2.safetensors\"\n\
             \x20   - path: \"ComfyUI/models/loras/Sample Person [Pony].safetensors\"\n",
            "a".repeat(64),
            "c".repeat(64),
            "b".repeat(64),
        )
        .as_bytes(),
    );
    t.register_workspace(&ws, true);
    let clock = FakeClock::new();
    let (d, bus) = diagnostics_on(&t.env, &clock);
    let ctx = common::ctx(&t, CallerKind::Cli, &bus);
    log_lines(
        &t,
        &clock,
        &[
            "Value not in list: ckpt_name: 'Sample Other.safetensors' not in \
             ['Sample Wedding.safetensors', 'base.safetensors']",
            "Requested to load Sample Person LoRA.safetensors",
            "Requested to load Sample O'Name.safetensors",
            "loading Sample Name (SDXL).safetensors",
            "loading Name=v2.safetensors",
            "loading Sample Person [Pony].safetensors",
            "Sample_Name_base.safetensors failed",
            "got Sample Name (1).safetensors and Sample [v2].safetensors",
            "Requested to load lora.safetensors",
            // A closing bracket no opening bracket opens is part of the name.
            "Requested to load Sample Name v2).safetensors",
            "got Sample Name:).safetensors",
            "got Sample )(Person.safetensors",
            "got Sample Name]v2.safetensors",
            // Brackets of another kind.
            "got Sample (Name].safetensors",
            // A closing bracket around the model name before.
            "list: (Sample A.safetensors), (Sample B.safetensors)",
            // A lead-in only where it opens a line or a message.
            "Sample Name loaded v2.safetensors",
            "Loading Sample Item.safetensors",
        ],
    );
    let listed = "Value not in list: lora_name: 'Sample Name (1).safetensors' not in \
                  [\"Sample O'Name.safetensors\", 'Sample Name (SDXL).safetensors', \
                  'Name=v2.safetensors', 'Sample Person [Pony].safetensors', 'lora.safetensors']";
    let check = |shareable: &BTreeMap<String, String>, full: &BTreeMap<String, String>| {
        let text = joined(shareable);
        for word in ["Sample", "O'Name", "SDXL", "Name=v2", "Pony", "[v2]"] {
            assert!(
                !text.contains(word),
                "{word} is in the shareable bundle:\n{text}"
            );
        }
        for kept in [
            "'base.safetensors'",
            "Requested to load lora.safetensors",
            "Requested to load model ",
            "not in ['model ",
            "Loading model ",
            "list: (model ",
            ".safetensors), (model ",
        ] {
            assert!(text.contains(kept), "{kept}:\n{text}");
        }
        let full_text = joined(full);
        for word in [
            "Sample Other.safetensors",
            "Sample Wedding.safetensors",
            "Sample Person LoRA.safetensors",
            "Sample O'Name.safetensors",
            "Sample Name (SDXL).safetensors",
            "Name=v2.safetensors",
            "Sample Person [Pony].safetensors",
            "Sample_Name_base.safetensors",
            "Sample Name (1).safetensors",
            "Sample [v2].safetensors",
            "Sample Name v2).safetensors",
            "Sample Name:).safetensors",
            "Sample )(Person.safetensors",
            "Sample Name]v2.safetensors",
            "Sample (Name].safetensors",
            "(Sample A.safetensors), (Sample B.safetensors)",
            "Sample Name loaded v2.safetensors",
        ] {
            assert!(full_text.contains(word), "{word}:\n{full_text}");
        }
    };

    // No finding.
    let preview = d
        .bundle_preview(&ctx, None, None, Form::Shareable)
        .await
        .unwrap();
    let save = |form| {
        let d = d.clone();
        let preview = preview.preview.clone();
        async move {
            let saved = d
                .bundle_save("t_models", &preview, Some(form), None)
                .await
                .unwrap();
            by_name(Path::new(&saved.path))
        }
    };
    let (shareable, full) = (save(Form::Shareable).await, save(Form::Full).await);
    check(&shareable, &full);

    // From a finding whose message lists them.
    let place = Place::new(Component::Engine, "comfyui");
    d.report(
        &codes::COMFYUI_UNREACHABLE,
        place.clone(),
        listed,
        json!({}),
    );
    let id = finding_id(codes::COMFYUI_UNREACHABLE.code, &place);
    let (shareable, full) = both_forms(&d, &ctx, &id).await;
    check(&shareable, &full);
    assert!(
        joined(&full).contains("'Sample Name (SDXL).safetensors', 'Name=v2.safetensors'"),
        "the full form keeps the message"
    );
}

/// A closing bracket right before a model name's extension, whose opening bracket is before
/// the model name before it, is part of the name: the name is numbered whole, in a log's JSON
/// line and in its plain continuation line; the full form keeps it.
#[tokio::test] // spec: QA-084
async fn a_closing_bracket_right_before_the_extension_is_part_of_the_name() {
    let t = TestEnv::new();
    let clock = FakeClock::new();
    let (d, bus) = diagnostics_on(&t.env, &clock);
    let ctx = common::ctx(&t, CallerKind::Cli, &bus);
    let secs = clock
        .utc_now()
        .duration_since(std::time::UNIX_EPOCH)
        .unwrap()
        .as_secs() as i64;
    let date = lil_schema::time::date(secs);
    let time = &lil_schema::time::rfc3339(secs)[11..19];
    let (json_line, plain) = (
        "loras (Sample A.safetensors, Sample Name).safetensors",
        "loras (Other A.safetensors, Other Name).safetensors",
    );
    write_file(
        &t.env.logs_dir().join(format!("lil-core.{date}.log")),
        format!("{}{plain}\n", log_line(&date, time, json_line)).as_bytes(),
    );
    let preview = d
        .bundle_preview(&ctx, None, None, Form::Shareable)
        .await
        .unwrap();
    let mut forms = Vec::new();
    for form in [Form::Shareable, Form::Full] {
        let saved = d
            .bundle_save("t_brackets", &preview.preview, Some(form), None)
            .await
            .unwrap();
        forms.push(joined(&by_name(Path::new(&saved.path))));
    }
    let (shareable, full) = (&forms[0], &forms[1]);
    for word in ["Sample", "Other", "Name"] {
        assert!(!shareable.contains(word), "{word}:\n{shareable}");
    }
    assert!(
        shareable.contains("loras (model ") && shareable.contains(".safetensors, model "),
        "{shareable}"
    );
    assert!(
        full.contains(json_line) && full.contains(plain),
        "the full form keeps them"
    );
}

/// A web address whose user info holds a raw `/` (an `@` after its first `/`) is cut from its
/// scheme, in a log's JSON line (an HTTP status after it kept) and in its plain continuation
/// line (an encoded space in it decoded first, so cut to the line's end).
#[tokio::test] // spec: QA-084
async fn a_web_address_whose_user_info_holds_a_slash_is_cut() {
    let t = TestEnv::new();
    let clock = FakeClock::new();
    let (d, bus) = diagnostics_on(&t.env, &clock);
    let ctx = common::ctx(&t, CallerKind::Cli, &bus);
    let secs = clock
        .utc_now()
        .duration_since(std::time::UNIX_EPOCH)
        .unwrap()
        .as_secs() as i64;
    let date = lil_schema::time::date(secs);
    let time = &lil_schema::time::rfc3339(secs)[11..19];
    let (json_line, plain) = (
        "GET https://Sample:p/ss@h/x 404 Not Found",
        "see https://Other%20Name:p/ss@h/x",
    );
    write_file(
        &t.env.logs_dir().join(format!("lil-core.{date}.log")),
        format!("{}{plain}\n", log_line(&date, time, json_line)).as_bytes(),
    );
    let preview = d
        .bundle_preview(&ctx, None, None, Form::Shareable)
        .await
        .unwrap();
    let saved = d
        .bundle_save("t_userinfo", &preview.preview, Some(Form::Shareable), None)
        .await
        .unwrap();
    let shareable = joined(&by_name(Path::new(&saved.path)));
    for word in ["Sample", "Other", "Name"] {
        assert!(!shareable.contains(word), "{word}:\n{shareable}");
    }
    assert!(
        shareable.contains("GET <path> 404 Not Found") && shareable.contains("see <path>"),
        "{shareable}"
    );
}

/// A file name over the place's limit keeps its extension in the place; the
/// shareable bundle swaps the whole name wherever it stands (the message, the data and a log
/// line), its label keeping the extension; the full form keeps it.
#[tokio::test] // spec: QA-084
async fn a_long_file_name_is_swapped_whole_and_keeps_its_extension() {
    let t = TestEnv::new();
    let clock = FakeClock::new();
    let (d, bus) = diagnostics_on(&t.env, &clock);
    let ctx = common::ctx(&t, CallerKind::Cli, &bus);
    let name = format!("{}end.png", "Sample Name ".repeat(20));
    assert!(name.chars().count() > 240);
    Reporter::report(
        &*d,
        &codes::STORE_FILE_UNUSABLE,
        PlaceComponent::File,
        &format!(r"D:\out\{name}"),
        Op::of("inbox.take_output"),
        &format!("The Inbox gave up on the ComfyUI output {name}: it is locked"),
        json!({"file": name}),
    );
    log_lines(&t, &clock, &[&format!("took {name}, then stopped")]);
    let finding = d.findings(None, None).findings.remove(0);
    assert!(
        finding.place.ends_with(".png") && finding.place.chars().count() == 205,
        "{}",
        finding.place
    );
    let (shareable, full) = both_forms(&d, &ctx, &finding.id).await;
    let text = joined(&shareable);
    assert!(
        !text.contains("Sample") && !text.contains("end.png"),
        "{text}"
    );
    assert!(
        text.contains("\"file:inbox file 1.png\"")
            && text.contains("the ComfyUI output inbox file 1.png: it is locked")
            && text.contains("took inbox file 1.png, then stopped"),
        "{text}"
    );
    assert!(joined(&full).contains(&format!("output {name}: it is locked")));
}

/// A file name over the place's limit with no extension the place keeps (none,
/// or one over 16 characters, its dot past the cut or inside it) is swapped from its kept
/// start to the end of the name wherever it stands, in the message, the data and a log line,
/// and a `:` after it stays; the full form keeps it.
#[tokio::test] // spec: QA-084
async fn a_long_file_name_with_no_kept_extension_is_swapped() {
    let t = TestEnv::new();
    let clock = FakeClock::new();
    let (d, bus) = diagnostics_on(&t.env, &clock);
    let ctx = common::ctx(&t, CallerKind::Cli, &bus);
    let names = [
        format!("Sample One {}end", "Sample Name ".repeat(20)),
        format!(
            "Sample Two {}end.abcdefghijklmnopqrst",
            "Sample Name ".repeat(20)
        ),
        // 205 characters, its 17-letter extension's dot at character 187, inside the cut.
        format!(
            "Sample Three {}endxyz.abcdefghijklmnopq",
            "Sample Name ".repeat(14)
        ),
    ];
    assert_eq!(names[2].chars().count(), 205);
    assert_eq!(names[2].find('.'), Some(187));
    for name in &names {
        Reporter::report(
            &*d,
            &codes::STORE_FILE_UNUSABLE,
            PlaceComponent::File,
            &format!(r"D:\out\{name}"),
            Op::of("store.write"),
            &format!("Could not write {name}: it is locked"),
            json!({"file": name}),
        );
    }
    let lines: Vec<String> = names.iter().map(|name| format!("took {name}")).collect();
    log_lines(
        &t,
        &clock,
        &lines.iter().map(String::as_str).collect::<Vec<_>>(),
    );
    let found = d.findings(None, None).findings;
    assert_eq!(found.len(), 3);
    for finding in &found {
        assert_eq!(finding.place.chars().count(), 205, "{}", finding.place);
        let (shareable, full) = both_forms(&d, &ctx, &finding.id).await;
        let text = joined(&shareable);
        for word in ["Sample", "end", "abcdefghij"] {
            assert!(!text.contains(word), "{word}:\n{text}");
        }
        assert!(
            text.contains("\"file:file ")
                && text.contains(": it is locked")
                && text.contains("took file "),
            "{text}"
        );
        assert!(
            (1..=3).any(|n| text.contains(&format!("Could not write file {n}: it is locked"))),
            "{text}"
        );
        let full_text = joined(&full);
        assert!(
            names
                .iter()
                .any(|name| full_text.contains(&format!("Could not write {name}: it is locked"))),
            "{full_text}"
        );
    }
}

/// A place's name inside a model name the bundle doesn't know is left to the backstop,
/// which numbers the whole model name; elsewhere the place's name is swapped.
#[tokio::test] // spec: QA-084
async fn a_place_name_inside_a_model_name_does_not_split_it() {
    let t = TestEnv::new();
    let clock = FakeClock::new();
    let (d, bus) = diagnostics_on(&t.env, &clock);
    let ctx = common::ctx(&t, CallerKind::Cli, &bus);
    Reporter::report(
        &*d,
        &codes::STORE_FILE_UNUSABLE,
        PlaceComponent::File,
        r"D:\out\Sample",
        Op::of("store.write"),
        "Could not write Sample",
        json!({}),
    );
    log_lines(
        &t,
        &clock,
        &["loading Other Sample Person.safetensors", "Sample: done"],
    );
    let finding = d.findings(None, None).findings.remove(0);
    let (shareable, full) = both_forms(&d, &ctx, &finding.id).await;
    let text = joined(&shareable);
    for word in ["Sample", "Other", "Person"] {
        assert!(!text.contains(word), "{word}:\n{text}");
    }
    assert!(
        text.contains("loading model 1.safetensors")
            && text.contains("file 1: done")
            && text.contains("Could not write file 1"),
        "{text}"
    );
    assert!(joined(&full).contains("loading Other Sample Person.safetensors"));
}

/// A model file the engine's inventory alone holds (here the one the suite
/// state.db keeps from an earlier run), named in a log line, is numbered as a known model
/// file, whole, an `=` inside it and all; the backstop alone would leave the words before the
/// `=`.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)] // spec: QA-084, QA-110
async fn a_model_name_only_the_inventory_holds_is_numbered() {
    let t = TestEnv::new();
    let clock = FakeClock::new();
    let dyn_clock: Arc<dyn Clock> = clock.clone();
    let bus = Arc::new(EventBus::new(dyn_clock));
    let (sources, _states) = sources_naming(&t.env, &clock, &bus, &["unnamed".to_string()]).await;
    let conn = Connection::open(t.env.suite_state_db()).unwrap();
    conn.execute(
        "INSERT INTO model_hashes (path, size, mtime, file_id, sha256)
         VALUES ('C:\\comfy\\models\\loras\\Sample=Inventory.safetensors', 4, 7, 'v-f', ?1)",
        [&"d".repeat(64)],
    )
    .unwrap();
    drop(conn);
    let d = diagnostics_with(&t.env, &clock, &bus, sources);
    let ctx = common::ctx(&t, CallerKind::Cli, &bus);
    log_lines(
        &t,
        &clock,
        &["lora: Sample=Inventory.safetensors, strength 1"],
    );
    let preview = d
        .bundle_preview(&ctx, None, None, Form::Shareable)
        .await
        .unwrap();
    let saved = d
        .bundle_save("t_inventory", &preview.preview, Some(Form::Shareable), None)
        .await
        .unwrap();
    let text = joined(&by_name(Path::new(&saved.path)));
    assert!(
        !text.contains("Sample") && text.contains("lora: model 1.safetensors, strength 1"),
        "{text}"
    );
}
