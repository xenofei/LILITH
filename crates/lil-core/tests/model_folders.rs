//! ComfyUI's model folders outside `<root>\models` (CORE-130, PFP-R15): which there are and in
//! which order ([`model_folders`]), and what the inventory lists of them ([`inventory::scan`]).
//!
//! Everything is a real folder below the test's own; no ComfyUI is started (QA-038).

use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::sync::atomic::{AtomicUsize, Ordering};

use lil_core::engines::comfyui::inventory::{self, ModelFile};
use lil_core::engines::comfyui::{ModelFolders, Unread, UnreadKind, model_folders};
use lil_core::state::StateRegistry;
use lil_platform::fs::{DriveKind, FileIdentity, Probe, SystemProbe, VolumeInfo, drive_kind};
use lil_platform::paths::strip_verbatim;
use lil_testkit::TestEnv;
use lil_testkit::files::{sha256_bytes, write_file};

/// A test's folder, with a ComfyUI root in it (`comfy`).
struct Place {
    env: TestEnv,
    /// The folder by its real name, as what is found below it is named: a PC may give its
    /// temporary folder by a short one (`RUNNER~1`).
    dir: PathBuf,
    root: PathBuf,
}

impl Place {
    fn new() -> Place {
        let env = TestEnv::new();
        let dir = strip_verbatim(&std::fs::canonicalize(env.root()).unwrap());
        let root = dir.join("comfy");
        write_file(&root.join("main.py"), b"");
        Place { env, dir, root }
    }

    fn at(&self, path: &str) -> PathBuf {
        self.dir.join(path)
    }

    /// Makes the folders at `paths`.
    fn folders(&self, paths: &[&str]) {
        for path in paths {
            write_file(&self.at(path).join("readme.txt"), b"");
        }
    }

    /// Writes the root's extra paths file.
    fn yaml(&self, text: &str) {
        write_file(&self.root.join("extra_model_paths.yaml"), text.as_bytes());
    }

    fn read(&self, args: &[&str]) -> ModelFolders {
        let args: Vec<String> = args.iter().map(|a| (*a).to_string()).collect();
        model_folders(&self.root, &args)
    }

    /// The folders of `kind`, in order, as they are below the test's folder.
    fn dirs(&self, read: &ModelFolders, kind: &str) -> Vec<String> {
        read.folders
            .iter()
            .filter(|f| f.kind == kind)
            .map(|f| {
                let dir = f.dir.strip_prefix(&self.dir).unwrap_or(&f.dir);
                dir.to_str().unwrap().to_string()
            })
            .collect()
    }
}

/// A junction at `link` to the folder `target` (no privilege needed).
#[allow(clippy::disallowed_methods)]
fn junction(link: &Path, target: &Path) {
    lil_platform::fs::create_junction(link, target).unwrap();
}

const ROOT_LORAS: &str = r"comfy\models\loras";

// ---------------------------------------------------------------------------------------------
// Which folders, in which order.
// ---------------------------------------------------------------------------------------------

/// Step 1: the root's own folders, whether or not they exist. Three kinds have two.
#[test] // spec: CORE-130
fn the_roots_own_folders_come_first() {
    let place = Place::new();
    let read = place.read(&["main.py"]);
    assert_eq!(read.unread, []);
    for (kind, dirs) in [
        ("checkpoints", vec!["checkpoints"]),
        ("text_encoders", vec!["text_encoders", "clip"]),
        ("diffusion_models", vec!["unet", "diffusion_models"]),
        ("controlnet", vec!["controlnet", "t2i_adapter"]),
        ("unet", vec![]),
        ("clip", vec![]),
        ("custom_nodes", vec![]),
    ] {
        let dirs: Vec<String> = dirs.iter().map(|d| format!(r"comfy\models\{d}")).collect();
        assert_eq!(place.dirs(&read, kind), dirs, "{kind}");
    }

    place.folders(&["x"]);
    place.yaml("a:\n  base_path: ..\n  loras: x\n");
    assert_eq!(place.dirs(&place.read(&[]), "loras"), [ROOT_LORAS, "x"]);
}

/// Step 2: the root's file, then each file of the command line, in its order.
#[test] // spec: CORE-130
fn every_file_the_command_line_names_is_read_after_the_roots() {
    let place = Place::new();
    place.folders(&["r", "one", "two", "three"]);
    place.yaml("a:\n  base_path: ..\n  loras: r\n");
    for name in ["one", "two", "three"] {
        let text = format!("a:\n  loras: {name}\n");
        write_file(&place.at(&format!("{name}.yaml")), text.as_bytes());
    }
    let file = |name: &str| place.at(&format!("{name}.yaml")).display().to_string();
    let (one, two, three) = (file("one"), file("two"), file("three"));
    let flag = "--extra-model-paths-config";
    let all = [ROOT_LORAS, "r", "one", "two", "three"];

    // Several files after one flag, up to the next flag.
    let read = place.read(&["main.py", flag, &one, &two, &three, "--port", "8188"]);
    assert_eq!(place.dirs(&read, "loras"), all);
    // The flag more than once, in both spellings, and shortened as argparse allows.
    let (joined, short) = (format!("{flag}={two}"), format!("--extra-mod={three}"));
    let read = place.read(&["main.py", flag, &one, "--lowvram", &joined, &short]);
    assert_eq!(place.dirs(&read, "loras"), all);
    assert_eq!(read.unread, []);
    // Another flag's value isn't a file of this one.
    let read = place.read(&["main.py", "--extra-model-paths-configs", &one]);
    assert_eq!(place.dirs(&read, "loras"), all[..2]);
}

/// A relative file counts from the folder ComfyUI was started in, which its script tells.
#[test] // spec: CORE-130
fn a_relative_file_counts_from_where_comfyui_was_started() {
    let place = Place::new();
    place.folders(&["outer", r"comfy\inner"]);
    write_file(&place.at("x.yaml"), b"a:\n  loras: outer\n");
    write_file(&place.root.join("x.yaml"), b"a:\n  loras: inner\n");
    let loras = |script: &str| {
        let read = place.read(&[script, "--extra-model-paths-config", "x.yaml"]);
        let unread: Vec<PathBuf> = read.unread.iter().map(|u| u.path.clone()).collect();
        (place.dirs(&read, "loras"), unread)
    };
    let inner = vec![ROOT_LORAS.to_string(), r"comfy\inner".to_string()];
    let outer = vec![ROOT_LORAS.to_string(), "outer".to_string()];
    assert_eq!(loras("main.py"), (inner.clone(), vec![]));
    assert_eq!(loras(r".\main.py"), (inner.clone(), vec![]));
    // The portable package.
    assert_eq!(loras(r"Comfy\main.py"), (outer, vec![]));
    // Before it was started: in its own folder.
    let read = place.read(&["--extra-model-paths-config", "x.yaml"]);
    assert_eq!(place.dirs(&read, "loras"), inner);
    // Unknown: not guessed.
    let whole = place.root.join("main.py").display().to_string();
    for script in [whole.as_str(), r"other\main.py", r"..\main.py"] {
        assert_eq!(
            loras(script),
            (inner[..1].to_vec(), vec![PathBuf::from("x.yaml")]),
            "{script}"
        );
    }
}

/// Step 6: a default folder goes to the very front, so two of them stand in reverse, and a
/// folder listed already moves only when it becomes one.
#[test] // spec: CORE-130
fn a_default_folder_goes_to_the_front() {
    let place = Place::new();
    place.folders(&["a", "b", "c", "d", ROOT_LORAS]);
    place.yaml(
        "z:\n  base_path: ..\n  loras: |\n    a\n    b\n\
         y:\n  loras: |\n    ../c\n    ../d\n  is_default: yes\n",
    );
    let flag = "--extra-model-paths-config";
    let order = |text: &str| {
        write_file(&place.at("x.yaml"), text.as_bytes());
        let read = place.read(&["main.py", flag, place.at("x.yaml").to_str().unwrap()]);
        assert_eq!(read.unread, []);
        place.dirs(&read, "loras")
    };
    assert_eq!(order("a:\n  vae: a\n"), ["d", "c", ROOT_LORAS, "a", "b"]);
    assert_eq!(
        order("a:\n  loras: b\n  is_default: false\n"),
        ["d", "c", ROOT_LORAS, "a", "b"],
        "listed already: it keeps its place"
    );
    assert_eq!(
        order("a:\n  loras: b\n  is_default: true\n"),
        ["b", "d", "c", ROOT_LORAS, "a"]
    );
    assert_eq!(
        order("a:\n  loras: comfy/models/loras\n  is_default: true\n"),
        [ROOT_LORAS, "d", "c", "a", "b"],
        "the root's own too"
    );
}

/// Step 4: what the folders count from.
#[test] // spec: CORE-130
fn base_path_is_expanded_and_counts_from_the_file() {
    let place = Place::new();
    place.folders(&["shared/x", "other", r"comfy\beside"]);
    let second = |yaml: &str| {
        place.yaml(yaml);
        let read = place.read(&[]);
        assert_eq!(read.unread, [], "{yaml}");
        place.dirs(&read, "loras").pop().unwrap()
    };
    let shared = place.at("shared").display().to_string();
    let other = place.at("other").display().to_string();
    let x = r"shared\x";
    assert_eq!(
        second(&format!("a:\n  base_path: {shared}\n  loras: x\n")),
        x
    );
    assert_eq!(second("a:\n  base_path: ../shared/\n  loras: ./x/\n"), x);
    // Left out: from the file, too.
    assert_eq!(second("a:\n  loras: beside\n"), r"comfy\beside");
    assert_eq!(second("a:\n  loras: ../shared/x\n"), x);
    // An absolute folder stands for itself.
    let yaml = format!("a:\n  base_path: {shared}\n  loras: {other}\n");
    assert_eq!(second(&yaml), "other");

    // An environment variable: the folder is made in the one it names.
    let temp = tempfile::tempdir_in(std::env::var("TMP").unwrap()).unwrap();
    write_file(&temp.path().join(r"m\readme.txt"), b"");
    let name = temp.path().file_name().unwrap().to_str().unwrap();
    let found = second(&format!("a:\n  base_path: '%TMP%/{name}'\n  loras: m\n"));
    assert_eq!(Path::new(&found), temp.path().join("m"));
}

/// Step 3 and 5: one folder a line, the old names, and the kinds that hold no models.
#[test] // spec: CORE-130
fn one_key_can_hold_several_folders_and_an_old_name() {
    let place = Place::new();
    place.folders(&["a", "b", "own"]);
    place.yaml(
        "a:\n  base_path: ..\n  unet: |\n    b\n\n    a\n  clip: a\n  my_kind: own\n  \
         custom_nodes: gone\n  configs: a\n",
    );
    let read = place.read(&[]);
    assert_eq!(
        place.dirs(&read, "diffusion_models"),
        [
            r"comfy\models\unet",
            r"comfy\models\diffusion_models",
            "b",
            "a"
        ]
    );
    assert_eq!(
        place.dirs(&read, "text_encoders"),
        [r"comfy\models\text_encoders", r"comfy\models\clip", "a"]
    );
    assert_eq!(place.dirs(&read, "my_kind"), ["own"]);
    for ignored in ["unet", "clip", "custom_nodes", "configs"] {
        assert_eq!(place.dirs(&read, ignored), Vec::<String>::new());
    }
    assert_eq!(read.unread, []);
}

/// A file or folder that can't be read is named, and the others count.
#[test] // spec: CORE-130
fn what_cannot_be_read_is_named_and_the_rest_goes_on() {
    let place = Place::new();
    place.folders(&["good"]);
    let extra = place.root.join("extra_model_paths.yaml");
    write_file(
        &place.at("fine.yaml"),
        b"a:\n  loras: |\n    gone\n    good\n",
    );
    let fine = place.at("fine.yaml").display().to_string();
    let missing = place.at("missing.yaml").display().to_string();
    let args = ["main.py", "--extra-model-paths-config", &missing, &fine];
    let large = vec![b'#'; 8 << 20];
    for bytes in [
        &b"a:\n  loras: \xff\xfe\n"[..],
        b"",
        b"- a list\n",
        b"a:\n  1: x\n",
        b"a: &a\n  loras: *a\n",
        b"a: {\n",
        &large,
    ] {
        write_file(&extra, bytes);
        let read = place.read(&args);
        let unread: Vec<_> = read
            .unread
            .iter()
            .map(|u| (u.path.clone(), u.kind, u.why.is_some()))
            .collect();
        assert_eq!(
            unread,
            [
                (extra.clone(), UnreadKind::PathsFile, true),
                (place.at("missing.yaml"), UnreadKind::PathsFile, true),
            ]
        );
        assert_eq!(place.dirs(&read, "loras"), [ROOT_LORAS, "good"]);
    }
    // Without the root's file there is nothing to read there.
    lil_testkit::files::remove_file(&extra);
    assert_eq!(place.read(&["main.py"]).unread, []);
}

/// A drive letter no volume has.
fn free_drive() -> char {
    let mut letters = ('D'..='Z').rev();
    let free = letters.find(|l| drive_kind(*l) == DriveKind::NoRootDir);
    free.expect("a free drive letter")
}

/// Example files name a folder for every kind: one that isn't there holds nothing. One whose
/// drive is off, or that a link leads to, may come back.
#[test] // spec: CORE-130
fn a_folder_that_is_not_there_holds_nothing_unless_it_is_away() {
    let place = Place::new();
    place.yaml("a:\n  base_path: ..\n  loras: gone/deep\n");
    let read = place.read(&[]);
    assert_eq!((place.dirs(&read, "loras").len(), read.unread), (1, vec![]));

    let off = PathBuf::from(format!(r"{}:\shared\loras", free_drive()));
    junction(&place.at("link"), &place.at("away"));
    place.yaml(&format!(
        "a:\n  base_path: ..\n  loras: |\n    {}\n    link/loras\n",
        off.display()
    ));
    let read = place.read(&[]);
    assert_eq!(place.dirs(&read, "loras"), [ROOT_LORAS]);
    let away = |path| Unread {
        path,
        kind: UnreadKind::Folder,
        why: None,
    };
    assert_eq!(read.unread, [away(off), away(place.at(r"link\loras"))]);
}

/// A folder counts once in a kind, where it is first, whatever name leads to it.
#[test] // spec: CORE-130
fn a_folder_listed_twice_counts_where_it_is_first() {
    let place = Place::new();
    place.folders(&["a", "b", ROOT_LORAS]);
    junction(&place.at("link"), &place.at("a"));
    junction(&place.at("root_link"), &place.at(ROOT_LORAS));
    place.yaml(
        "a:\n  base_path: ..\n  loras: |\n    a\n    b\n    A\n    link\n    root_link\n  vae: a\n",
    );
    let read = place.read(&[]);
    assert_eq!(place.dirs(&read, "loras"), [ROOT_LORAS, "a", "b"]);
    assert_eq!(
        place.dirs(&read, "vae"),
        [r"comfy\models\vae", "a"],
        "another kind has its own list"
    );
    // The link comes first as a default folder.
    place.yaml(
        "a:\n  base_path: ..\n  loras: a\nb:\n  base_path: ..\n  loras: link\n  is_default: true\n",
    );
    let read = place.read(&[]);
    assert_eq!(place.dirs(&read, "loras"), ["link", ROOT_LORAS]);
}

// ---------------------------------------------------------------------------------------------
// What the inventory lists.
// ---------------------------------------------------------------------------------------------

/// The real probe, counting the files it opens to read.
#[derive(Debug, Default)]
struct Counting(AtomicUsize);

impl Probe for Counting {
    fn identity(&self, path: &Path) -> std::io::Result<FileIdentity> {
        SystemProbe.identity(path)
    }

    fn volume_info(&self, path: &Path) -> std::io::Result<VolumeInfo> {
        SystemProbe.volume_info(path)
    }

    fn open_read(&self, path: &Path) -> std::io::Result<std::fs::File> {
        self.0.fetch_add(1, Ordering::SeqCst);
        SystemProbe.open_read(path)
    }
}

/// The inventory of `place`, and how many files were opened for it.
async fn scan(place: &Place, states: &StateRegistry) -> (Vec<ModelFile>, usize) {
    let probe = Arc::new(Counting::default());
    let found = inventory::scan(
        &place.root.join("models"),
        &place.read(&["main.py"]),
        probe.clone(),
        states.suite_db(),
        Arc::new(|| false),
    )
    .await
    .unwrap();
    (found.files, probe.0.load(Ordering::SeqCst))
}

fn states(place: &Place) -> StateRegistry {
    StateRegistry::open(
        &place.env.env,
        Arc::new(|what: &str| panic!("fatal: {what}")),
    )
    .unwrap()
}

/// `(path, dir below the test's folder, hidden)` of each file.
fn listed<'a>(place: &Place, files: &'a [ModelFile]) -> Vec<(&'a str, Option<String>, bool)> {
    files
        .iter()
        .map(|f| {
            let dir = f.dir.as_ref().map(|d| {
                let dir = d.strip_prefix(&place.dir).unwrap();
                dir.to_str().unwrap().to_string()
            });
            (f.path.as_str(), dir, f.hidden)
        })
        .collect()
}

/// An extra file is named as if it stood below `models`, and says where it is. Of two files
/// with one kind and name, the one ComfyUI loads isn't hidden.
#[tokio::test] // spec: CORE-130
async fn an_extra_file_is_listed_by_kind_and_a_later_one_as_hidden() {
    let place = Place::new();
    let states = states(&place);
    for (path, bytes) in [
        (r"comfy\models\unet\both.safetensors", "old"),
        (r"comfy\models\diffusion_models\both.safetensors", "new"),
        (r"comfy\models\loras\sub\same.safetensors", "root"),
        (r"comfy\models\vae\v.safetensors", "root vae"),
        (r"comfy\models\my_kind\m.safetensors", "nobody lists it"),
        (r"shared\l\Sub\Same.safetensors", "shared"),
        (r"shared\l\only.gguf", "only"),
        (r"shared\u\both.safetensors", "shared both"),
        (r"shared\v\v.safetensors", "default vae"),
        (r"shared\l\note.txt", "not a model"),
    ] {
        write_file(&place.at(path), bytes.as_bytes());
    }
    let base = "base_path: ../shared";
    place.yaml(&format!(
        "a:\n  {base}\n  loras: l\n  unet: u\nb:\n  {base}\n  vae: v\n  is_default: true\n"
    ));
    let (files, _) = scan(&place, &states).await;
    let at = |dir: &str| Some(format!(r"shared\{dir}"));
    assert_eq!(
        listed(&place, &files),
        [
            (r"diffusion_models\both.safetensors", None, true),
            (r"diffusion_models\both.safetensors", at("u"), true),
            (r"loras\Sub\Same.safetensors", at("l"), true),
            (r"loras\only.gguf", at("l"), false),
            (r"loras\sub\same.safetensors", None, false),
            (r"my_kind\m.safetensors", None, false),
            (r"unet\both.safetensors", None, false),
            (r"vae\v.safetensors", at("v"), false),
            (r"vae\v.safetensors", None, true),
        ]
    );
    assert_eq!(files[7].sha256, Some(sha256_bytes(b"default vae")));
}

/// Without an extra file the list is the one the root alone gives, links between its folders
/// and all; only the hidden files are marked.
#[tokio::test] // spec: CORE-130, CORE-164
async fn without_an_extra_file_nothing_is_added_or_renamed() {
    let place = Place::new();
    let states = states(&place);
    let models = place.root.join("models");
    for path in [
        "loose.safetensors",
        r"unet\a.safetensors",
        r"clip\t.safetensors",
        r"diffusion_models\a.safetensors",
        r"loras\deep\l.safetensors",
        r"my_kind\m.safetensors",
    ] {
        write_file(&models.join(path), path.as_bytes());
    }
    // One kind's folder is a link to another's.
    junction(
        &models.join("checkpoints"),
        &models.join("diffusion_models"),
    );
    let plain = inventory::scan(
        &models,
        &ModelFolders::default(),
        Arc::new(SystemProbe),
        states.suite_db(),
        Arc::new(|| false),
    )
    .await
    .unwrap()
    .files;
    let (mut files, _) = scan(&place, &states).await;
    let mut hidden = Vec::new();
    for file in files.iter_mut().filter(|f| f.hidden) {
        file.hidden = false;
        hidden.push(file.path.clone());
    }
    assert_eq!(files, plain);
    assert_eq!(files.len(), 6);
    // Listed under one of the two names, as before; under the kind's own it is hidden.
    let linked = files.iter().any(|f| f.path == r"checkpoints\a.safetensors");
    assert_eq!(hidden.is_empty(), linked, "{hidden:?}");

    // An extra file can give a folder of the root to another kind.
    place.yaml("a:\n  loras: models/my_kind\n");
    let (files, _) = scan(&place, &states).await;
    let added: Vec<&ModelFile> = files.iter().filter(|f| f.dir.is_some()).collect();
    assert_eq!(added.len(), 1);
    assert_eq!(added[0].path, r"loras\m.safetensors");
    assert_eq!(files.len(), 7);
}

/// Links and folders listed twice: each file once in a kind. A folder of the root keeps the
/// name it had without the extra file.
#[tokio::test] // spec: CORE-130
async fn a_file_reached_twice_is_listed_once() {
    let place = Place::new();
    let states = states(&place);
    write_file(&place.at(r"comfy\models\loras\root.safetensors"), b"1");
    write_file(&place.at(r"shared\a.safetensors"), b"2");
    junction(&place.at("link"), &place.at("shared"));
    junction(&place.at("root_link"), &place.at(ROOT_LORAS));
    // `shared` holds a link to itself, too.
    junction(&place.at(r"shared\loop"), &place.at("shared"));
    place.yaml(
        "a:\n  base_path: ..\n  loras: |\n    shared\n    link\nb:\n  base_path: ..\n  \
         loras: root_link\n  is_default: true\nc:\n  base_path: ..\n  checkpoints: shared\n",
    );
    let (files, opened) = scan(&place, &states).await;
    let shared = || Some("shared".to_string());
    assert_eq!(
        listed(&place, &files),
        [
            (r"checkpoints\a.safetensors", shared(), false),
            (r"loras\a.safetensors", shared(), false),
            (r"loras\root.safetensors", None, false),
        ]
    );
    assert_eq!(files[0].file_key, files[1].file_key);
    assert_eq!(opened, 2, "read once, although two kinds list it");
    let (again, opened_again) = scan(&place, &states).await;
    assert_eq!((again, opened_again), (files, 0));
}

/// A folder that is away for a while costs no second hash; a file that is gone loses its row.
#[tokio::test] // spec: CORE-130
async fn the_hashes_of_a_folder_that_is_away_are_kept() {
    let place = Place::new();
    let states = states(&place);
    write_file(&place.at(r"drive\a.safetensors"), b"a");
    write_file(&place.at(r"drive\b.safetensors"), b"b");
    // The folder stands in another one that ComfyUI looks in, too.
    let yaml = "a:\n  base_path: ../outer\n  loras: |\n    link\n    gone\n  vae: .\n";
    place.folders(&["outer"]);
    place.yaml(yaml);
    let link = place.at(r"outer\link");
    junction(&link, &place.at("drive"));
    let rows = || {
        let conn = rusqlite::Connection::open(states.suite_db().path()).unwrap();
        conn.query_row("SELECT count(*) FROM model_hashes", [], |r| {
            r.get::<_, i64>(0)
        })
        .unwrap()
    };
    let (files, opened) = scan(&place, &states).await;
    assert_eq!((files.len(), opened, rows()), (4, 2, 2));

    // Away: the link leads nowhere.
    rename(&place.at("drive"), &place.at("off"));
    assert_eq!(scan(&place, &states).await, (vec![], 0));
    assert_eq!(rows(), 2);
    // So is the file that names the folder.
    place.yaml("a: {\n");
    assert_eq!(scan(&place, &states).await, (vec![], 0));
    assert_eq!(rows(), 2);

    place.yaml(yaml);
    rename(&place.at("off"), &place.at("drive"));
    lil_testkit::files::remove_file(&place.at(r"drive\b.safetensors"));
    let (files, opened) = scan(&place, &states).await;
    assert_eq!((files.len(), opened, rows()), (2, 0, 1));
}

/// Gives the folder `from` the name `to`.
#[allow(clippy::disallowed_methods)]
fn rename(from: &Path, to: &Path) {
    std::fs::rename(from, to).unwrap();
}
