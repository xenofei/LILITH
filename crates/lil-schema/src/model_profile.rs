//! What a model profile says (Appendix H "Model profiles"; IMG-099, IMG-189, CORE-174): the
//! files it needs, its quick settings, how it finishes a picture, the sizes it accepts, the add-ons
//! it carries and its licence note. [`ModelProfile::parse`] reads a `model_profile` resource's
//! `data`; the resource keeps its unknown keys, and they refuse nothing here.

use serde_json::Value;

use crate::manifest::bare_sha256;
use crate::paths::{check_component, check_rel_path};
use crate::time::parse_date;

/// An adapter, which builds the graph of one kind of model, and what goes with it in a profile.
struct Adapter {
    name: &'static str,
    /// Whether its graph takes a schedule of the model's own: then the quick settings need
    /// `sigmas`, and otherwise no settings may have them.
    own_schedule: bool,
    /// Whether it draws a finish.
    finishes: bool,
}

/// The adapters there are.
const ADAPTERS: [Adapter; 2] = [
    Adapter {
        name: "anima",
        own_schedule: false,
        finishes: true,
    },
    Adapter {
        name: "qwen_image_2_1",
        own_schedule: true,
        finishes: false,
    },
];

impl Adapter {
    /// Refuses `sigmas` or a `finish` in `data` that doesn't go with the adapter.
    fn check(&self, data: &Field) -> Result<(), ProfileError> {
        let (finish, sigmas) = (data.key("finish"), data.key("draft").key("sigmas"));
        if self.own_schedule && sigmas.value.is_none() {
            return Err(sigmas.refuse(&format!(
                "is missing, and the adapter `{}` needs it",
                self.name
            )));
        }
        let finish_sigmas = finish.key("pass").key("sigmas");
        for (field, goes) in [
            (sigmas, self.own_schedule),
            (finish_sigmas, self.own_schedule),
            (finish, self.finishes),
        ] {
            if field.value.is_some() && !goes {
                return Err(field.refuse(&format!(
                    "doesn't go with the adapter `{}`, which takes none",
                    self.name
                )));
            }
        }
        Ok(())
    }
}

/// Why a profile was refused: one sentence that names the field.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ProfileError(pub String);

impl std::fmt::Display for ProfileError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(&self.0)
    }
}

impl std::error::Error for ProfileError {}

/// What is known of a model's licence (CORE-174).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct LicenceNote {
    pub name: String,
    pub url: Option<String>,
    pub note: String,
    /// What the licence limits, in fixed words such as `non_commercial`. A word this version
    /// doesn't know is kept: each recipe copies the note, and a later version may know it.
    pub flags: Vec<String>,
    /// The date the licence was read, `YYYY-MM-DD`.
    pub read: String,
}

/// One model file a profile needs.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ProfileFile {
    pub role: FileRole,
    /// ComfyUI's name for the kind of model: `diffusion_models`.
    pub folder: String,
    /// The file's path below `folder`, with `/`.
    pub name: String,
    /// In bytes.
    pub size: u64,
    /// Bare lowercase hex.
    pub sha256: String,
}

/// What a file is to its profile.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum FileRole {
    Model,
    TextEncoder,
    Vae,
    /// The model of the finish; it takes the text encoder and the VAE of the drafts.
    FinishModel,
    /// Enlarges a picture before the finish draws over it.
    Upscaler,
}

/// The roles in a profile's `files`, each of which has to be there.
const FILE_ROLES: [FileRole; 3] = [FileRole::Model, FileRole::TextEncoder, FileRole::Vae];
/// Those in its `finish.files`.
const FINISH_ROLES: [FileRole; 2] = [FileRole::FinishModel, FileRole::Upscaler];

impl FileRole {
    /// The role as a profile writes it.
    pub fn as_str(self) -> &'static str {
        match self {
            FileRole::Model => "model",
            FileRole::TextEncoder => "text_encoder",
            FileRole::Vae => "vae",
            FileRole::FinishModel => "finish_model",
            FileRole::Upscaler => "upscaler",
        }
    }
}

/// The settings of one pass.
#[derive(Debug, Clone, PartialEq)]
pub struct PassSettings {
    pub steps: u32,
    pub cfg: f64,
    pub sampler: String,
    pub scheduler: String,
    /// The model's own schedule in place of one of ComfyUI's; `scheduler` is then `manual`.
    pub sigmas: Option<Vec<f64>>,
    /// Text put before the prompt; empty when the profile has none.
    pub prefix: String,
    /// The profile's own negative text; empty when it has none.
    pub negative: String,
}

/// How a profile makes a larger, better picture of a draft (IMG-187).
#[derive(Debug, Clone, PartialEq)]
pub struct FinishSettings {
    /// The finish model and the upscaler.
    pub files: Vec<ProfileFile>,
    pub pass: PassSettings,
    /// How much longer each side gets, from 1 to 4.
    pub scale: f64,
    /// How much of the enlarged draft is drawn anew: above 0, and at 1 all of it.
    pub denoise: f64,
}

/// The sizes a model accepts: each side a multiple of `multiple`, from `min_side` to
/// `max_side`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SizeRules {
    pub multiple: u32,
    pub min_side: u32,
    pub max_side: u32,
    /// `(width, height)`.
    pub presets: Vec<(u32, u32)>,
}

/// An add-on the profile carries.
#[derive(Debug, Clone, PartialEq)]
pub struct AddOn {
    /// Bare lowercase hex.
    pub sha256: String,
    /// In bytes.
    pub size: u64,
    /// The file's path below ComfyUI's add-on folder, with `/`.
    pub name: String,
    pub strength: f64,
}

/// A model profile's data.
#[derive(Debug, Clone, PartialEq)]
pub struct ModelProfile {
    pub adapter: String,
    pub dialect: String,
    pub best_for: Vec<String>,
    pub files: Vec<ProfileFile>,
    pub draft: PassSettings,
    /// `None` when a picture of this profile can't be finished.
    pub finish: Option<FinishSettings>,
    pub size: SizeRules,
    /// Whether add-ons work on this model; without it there are none in `add_ons`.
    pub loras: bool,
    pub add_ons: Vec<AddOn>,
    pub licence: LicenceNote,
}

impl ModelProfile {
    /// Reads a `model_profile` resource's `data`.
    ///
    /// # Errors
    /// The first field that breaks the shape, named in a sentence.
    pub fn parse(data: &Value) -> Result<ModelProfile, ProfileError> {
        let data = Field::new(data, "");
        let adapter = data.key("adapter");
        let name = adapter.text()?;
        let Some(known) = ADAPTERS.iter().find(|a| a.name == name) else {
            return Err(adapter.refuse(&format!(
                "names the adapter `{name}`, and it is one of `{}`",
                ADAPTERS.map(|a| a.name).join("`, `")
            )));
        };
        known.check(&data)?;
        let files = profile_files(&data.key("files"), &FILE_ROLES)?;
        let loras = data.key("loras").yes_or_no()?;
        let add_ons = data.key("add_ons").list_or_none(add_on)?;
        if !loras && !add_ons.is_empty() {
            return Err(data
                .key("add_ons")
                .refuse("names add-ons, and `loras` says that none work on this model"));
        }
        Ok(ModelProfile {
            adapter: name,
            dialect: data.key("dialect").text()?,
            best_for: data.key("best_for").list_or_none(|f| f.text())?,
            files,
            draft: pass_settings(&data.key("draft"))?,
            finish: finish_settings(&data.key("finish"))?,
            size: size_rules(&data.key("size"))?,
            loras,
            add_ons,
            licence: licence_note(&data.key("licence"))?,
        })
    }
}

/// A list of files with the given `roles`, in which each of them is.
fn profile_files(list: &Field, roles: &[FileRole]) -> Result<Vec<ProfileFile>, ProfileError> {
    let files = list.list(|file| profile_file(file, roles))?;
    match roles.iter().find(|r| files.iter().all(|f| f.role != **r)) {
        None => Ok(files),
        Some(role) => {
            let role = role.as_str();
            Err(list.refuse(&format!("has no file with the role `{role}`")))
        }
    }
}

fn profile_file(file: &Field, roles: &[FileRole]) -> Result<ProfileFile, ProfileError> {
    let role = file.key("role");
    let named = role.text()?;
    let Some(&role) = roles.iter().find(|r| r.as_str() == named) else {
        let roles: Vec<&str> = roles.iter().map(|r| r.as_str()).collect();
        return Err(role.refuse(&format!(
            "is `{named}`, and a file in this list is one of `{}`",
            roles.join("`, `")
        )));
    };
    Ok(ProfileFile {
        role,
        folder: file.key("folder").folder()?,
        name: file.key("name").path_below()?,
        size: file.key("size").whole()?,
        sha256: file.key("sha256").sha256()?,
    })
}

/// The `scheduler` of a pass whose schedule is its `sigmas`.
const MANUAL: &str = "manual";

fn pass_settings(pass: &Field) -> Result<PassSettings, ProfileError> {
    let steps = pass.key("steps").whole()?;
    let sigmas = sigmas(&pass.key("sigmas"), steps)?;
    let scheduler = pass.key("scheduler");
    let named = scheduler.text()?;
    if (named == MANUAL) != sigmas.is_some() {
        return Err(scheduler.refuse(&format!(
            "is `{named}`, and it has to be `{MANUAL}` with `sigmas` and never without"
        )));
    }
    Ok(PassSettings {
        steps,
        cfg: pass.key("cfg").number()?,
        sampler: pass.key("sampler").text()?,
        scheduler: named,
        sigmas,
        prefix: pass.key("prefix").text_if_given()?.unwrap_or_default(),
        negative: pass.key("negative").text_if_given()?.unwrap_or_default(),
    })
}

/// The schedule of a pass of `steps`, when it has one of its own.
fn sigmas(sigmas: &Field, steps: u32) -> Result<Option<Vec<f64>>, ProfileError> {
    if sigmas.value.is_none() {
        return Ok(None);
    }
    let numbers = sigmas.list(|n| n.number())?;
    let needed = u64::from(steps) + 1;
    if numbers.len() as u64 != needed {
        return Err(sigmas.refuse(&format!(
            "has {} numbers, and {steps} steps need {needed}",
            numbers.len()
        )));
    }
    if !numbers.is_sorted_by(|a, b| a > b) {
        return Err(sigmas.refuse("has a number that isn't smaller than the one before it"));
    }
    if numbers.last() != Some(&0.0) {
        return Err(sigmas.refuse("doesn't end with 0"));
    }
    Ok(Some(numbers))
}

fn finish_settings(finish: &Field) -> Result<Option<FinishSettings>, ProfileError> {
    if finish.value.is_none() {
        return Ok(None);
    }
    let (scale, denoise) = (finish.key("scale"), finish.key("denoise"));
    let (by, anew) = (scale.number()?, denoise.number()?);
    if !(1.0..=4.0).contains(&by) {
        return Err(scale.refuse(&format!("is {by}, and it has to be from 1 to 4")));
    }
    if !(anew > 0.0 && anew <= 1.0) {
        return Err(denoise.refuse(&format!(
            "is {anew}, and it has to be above 0 and at most 1"
        )));
    }
    Ok(Some(FinishSettings {
        files: profile_files(&finish.key("files"), &FINISH_ROLES)?,
        pass: pass_settings(&finish.key("pass"))?,
        scale: by,
        denoise: anew,
    }))
}

fn size_rules(size: &Field) -> Result<SizeRules, ProfileError> {
    let multiple: u32 = size.key("multiple").whole()?;
    if multiple == 0 {
        return Err(size
            .key("multiple")
            .refuse("is 0, and no size is a multiple of that"));
    }
    let min_side: u32 = size.key("min_side").whole()?;
    let max_side: u32 = size.key("max_side").whole()?;
    if min_side > max_side {
        return Err(size
            .key("min_side")
            .refuse("is larger than `size.max_side`"));
    }
    let presets = size.key("presets").list(|preset| {
        let sides: Vec<u32> = preset.list(|side| side.whole())?;
        let [width, height] = sides[..] else {
            return Err(preset.refuse("isn't a width and a height"));
        };
        let fits =
            |side: u32| side.is_multiple_of(multiple) && (min_side..=max_side).contains(&side);
        if !(fits(width) && fits(height)) {
            return Err(preset.refuse(&format!(
                "is {width} x {height}, and each side has to be a multiple of {multiple} \
                 from {min_side} to {max_side}"
            )));
        }
        Ok((width, height))
    })?;
    Ok(SizeRules {
        multiple,
        min_side,
        max_side,
        presets,
    })
}

fn add_on(add_on: &Field) -> Result<AddOn, ProfileError> {
    Ok(AddOn {
        sha256: add_on.key("sha256").sha256()?,
        size: add_on.key("size").whole()?,
        name: add_on.key("name").path_below()?,
        strength: add_on.key("strength").number()?,
    })
}

/// A licence note, in a profile or in `registry/models.yaml`.
pub(crate) fn licence_note(licence: &Field) -> Result<LicenceNote, ProfileError> {
    let read = licence.key("read");
    let date = read.text()?;
    if parse_date(&date).is_none() {
        return Err(read.refuse("isn't a date (YYYY-MM-DD)"));
    }
    Ok(LicenceNote {
        name: licence.key("name").text()?,
        url: licence.key("url").text_if_given()?,
        note: licence.key("note").text()?,
        flags: licence.key("flags").list_or_none(|f| f.text())?,
        read: date,
    })
}

/// A value and where it stands, so that every refusal names its field.
pub(crate) struct Field<'a> {
    /// `None` when the key is absent or null.
    value: Option<&'a Value>,
    path: String,
}

impl<'a> Field<'a> {
    pub(crate) fn new(value: &'a Value, path: &str) -> Self {
        Field {
            value: Some(value),
            path: path.to_string(),
        }
    }

    fn key(&self, key: &str) -> Field<'a> {
        let dot = if self.path.is_empty() { "" } else { "." };
        Field {
            value: self.value.and_then(|v| v.get(key)).filter(|v| !v.is_null()),
            path: format!("{}{dot}{key}", self.path),
        }
    }

    fn refuse(&self, what: &str) -> ProfileError {
        ProfileError(format!("`{}` {what}.", self.path))
    }

    /// What `read` makes of the value, or a refusal that says it isn't `kind`.
    fn as_kind<T>(
        &self,
        kind: &str,
        read: impl FnOnce(&'a Value) -> Option<T>,
    ) -> Result<T, ProfileError> {
        let value = self.value.ok_or_else(|| self.refuse("is missing"))?;
        read(value).ok_or_else(|| self.refuse(&format!("isn't {kind}")))
    }

    fn text(&self) -> Result<String, ProfileError> {
        self.as_kind("a text", |v| v.as_str().map(str::to_string))
    }

    fn text_if_given(&self) -> Result<Option<String>, ProfileError> {
        self.value.map(|_| self.text()).transpose()
    }

    fn yes_or_no(&self) -> Result<bool, ProfileError> {
        self.as_kind("true or false", Value::as_bool)
    }

    fn whole<T: TryFrom<u64>>(&self) -> Result<T, ProfileError> {
        self.as_kind("a whole number that fits", |v| {
            v.as_u64().and_then(|n| T::try_from(n).ok())
        })
    }

    fn number(&self) -> Result<f64, ProfileError> {
        self.as_kind("a finite number", |v| v.as_f64().filter(|n| n.is_finite()))
    }

    /// A SHA-256, in either case and with or without `sha256:`, as bare lowercase hex.
    fn sha256(&self) -> Result<String, ProfileError> {
        self.as_kind("a SHA-256 hash", |v| {
            bare_sha256(&v.as_str()?.to_ascii_lowercase()).map(str::to_string)
        })
    }

    /// The name of one folder: `check_component` lets a `/` through, since it is given one part.
    fn folder(&self) -> Result<String, ProfileError> {
        self.as_kind("the name of one folder", |v| {
            v.as_str()
                .filter(|f| !f.contains('/') && check_component(f).is_ok())
                .map(str::to_string)
        })
    }

    /// A file's path below its folder.
    fn path_below(&self) -> Result<String, ProfileError> {
        self.as_kind("a file's path below its folder, written with `/`", |v| {
            v.as_str()
                .filter(|p| check_rel_path(p).is_ok())
                .map(str::to_string)
        })
    }

    fn list<T>(
        &self,
        read: impl Fn(&Field<'a>) -> Result<T, ProfileError>,
    ) -> Result<Vec<T>, ProfileError> {
        self.as_kind("a list", Value::as_array)?
            .iter()
            .enumerate()
            .map(|(i, value)| read(&Field::new(value, &format!("{}[{i}]", self.path))))
            .collect()
    }

    fn list_or_none<T>(
        &self,
        read: impl Fn(&Field<'a>) -> Result<T, ProfileError>,
    ) -> Result<Vec<T>, ProfileError> {
        self.value
            .map_or_else(|| Ok(Vec::new()), |_| self.list(read))
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    fn hash(c: char) -> String {
        c.to_string().repeat(64)
    }

    fn sample() -> Value {
        json!({
            "adapter": "anima",
            "dialect": "anima",
            "files": [
                {"role": "model", "folder": "diffusion_models", "name": "sample/model.safetensors",
                 "size": 4_000_000_000_u64, "sha256": hash('a')},
                {"role": "text_encoder", "folder": "text_encoders", "name": "text.safetensors",
                 "size": 1200, "sha256": format!("sha256:{}", hash('B'))},
                {"role": "vae", "folder": "vae", "name": "vae.safetensors",
                 "size": 300, "sha256": hash('c')}
            ],
            "draft": {"steps": 8, "cfg": 1, "sampler": "euler", "scheduler": "simple"},
            "size": {"multiple": 16, "min_side": 512, "max_side": 1536,
                     "presets": [[1024, 1024], [832, 1216]]},
            "loras": true,
            "licence": {"name": "Sample licence", "note": "Read it first.", "read": "2026-12-30"}
        })
    }

    /// [`sample`] with a finish.
    fn finishing() -> Value {
        let mut data = sample();
        data["finish"] = json!({
            "files": [
                {"role": "finish_model", "folder": "diffusion_models", "name": "fine.safetensors",
                 "size": 4000, "sha256": hash('d')},
                {"role": "upscaler", "folder": "upscale_models", "name": "larger.safetensors",
                 "size": 30, "sha256": hash('e')}
            ],
            "pass": {"steps": 12, "cfg": 4.5, "sampler": "euler", "scheduler": "simple"},
            "scale": 1.5,
            "denoise": 0.35
        });
        data
    }

    /// [`sample`] for the adapter with a schedule of its own.
    fn scheduled() -> Value {
        let mut data = sample();
        data["adapter"] = json!("qwen_image_2_1");
        data["draft"] = json!({"steps": 3, "cfg": 1, "sampler": "euler", "scheduler": "manual",
                               "sigmas": [1, 0.75, 0.25, 0]});
        data
    }

    /// The sentence `parse` refuses the sample with once `change` is made to it.
    fn refusal(change: impl FnOnce(&mut Value)) -> String {
        let mut data = sample();
        change(&mut data);
        ModelProfile::parse(&data).unwrap_err().to_string()
    }

    #[test] // spec: IMG-099
    fn a_whole_profile_is_read_and_unknown_keys_refuse_nothing() {
        let mut data = sample();
        data["best_for"] = json!(["places"]);
        data["licence"]["flags"] = json!(["non_commercial", "a_later_one"]);
        data["draft"]["prefix"] = json!("sketch, ");
        data["add_ons"] =
            json!([{"sha256": hash('d'), "size": 7, "name": "extra.safetensors", "strength": 0.8}]);
        data["later"] = json!({"any": "thing"});
        data["files"][0]["later"] = json!(1);
        let p = ModelProfile::parse(&data).unwrap();
        assert_eq!(p.best_for, ["places"]);
        assert_eq!(p.files.len(), 3);
        assert_eq!(p.files[1].role, FileRole::TextEncoder);
        assert_eq!(p.files[1].sha256, hash('b'), "bare and in small letters");
        assert_eq!((p.draft.steps, p.draft.cfg), (8, 1.0));
        assert_eq!(p.draft.prefix, "sketch, ");
        assert_eq!(p.draft.negative, "");
        assert_eq!(p.size.presets, [(1024, 1024), (832, 1216)]);
        assert_eq!(p.add_ons[0].strength, 0.8);
        assert_eq!(p.licence.url, None);
        assert_eq!(p.licence.flags, ["non_commercial", "a_later_one"]);
    }

    #[test] // spec: IMG-099
    fn an_unknown_adapter_is_refused() {
        let said = refusal(|d| d["adapter"] = json!("other"));
        assert!(
            said.contains("`adapter`") && said.contains("other"),
            "{said}"
        );
        assert!(said.contains("`anima`, `qwen_image_2_1`"), "{said}");
    }

    #[test] // spec: IMG-099, IMG-112
    fn a_schedule_of_the_models_own_is_read() {
        let p = ModelProfile::parse(&scheduled()).unwrap();
        assert_eq!(p.draft.sigmas.unwrap(), [1.0, 0.75, 0.25, 0.0]);
        assert_eq!(p.draft.scheduler, "manual");
        assert_eq!(ModelProfile::parse(&sample()).unwrap().draft.sigmas, None);
    }

    #[test] // spec: IMG-099, IMG-112
    fn a_schedule_that_breaks_the_shape_is_refused_by_its_field() {
        for (key, bad, field) in [
            ("sigmas", json!([1, 0.75, 0]), "`draft.sigmas` has 3"),
            ("sigmas", json!([1, 0.9, 0.75, 0.25, 0]), "`draft.sigmas`"),
            ("sigmas", json!([]), "`draft.sigmas`"),
            ("sigmas", json!([1, 0.25, 0.75, 0]), "`draft.sigmas`"),
            ("sigmas", json!([1, 0.75, 0.75, 0]), "`draft.sigmas`"),
            ("sigmas", json!([1, 0.75, 0.25, 0.1]), "`draft.sigmas`"),
            ("sigmas", json!([1, 0.75, 0, -1]), "`draft.sigmas`"),
            ("sigmas", json!([1, "0.75", 0.25, 0]), "`draft.sigmas[1]`"),
            ("sigmas", json!("1, 0.75, 0.25, 0"), "`draft.sigmas`"),
            ("scheduler", json!("simple"), "`draft.scheduler`"),
        ] {
            let mut data = scheduled();
            data["draft"][key] = bad.clone();
            let said = ModelProfile::parse(&data).unwrap_err().to_string();
            assert!(said.contains(field), "{bad}: {said}");
        }
        let said = refusal(|d| d["draft"]["scheduler"] = json!("manual"));
        assert!(said.contains("`draft.scheduler`"), "{said}");
    }

    /// The adapter would leave it out of its graph, and nobody would know.
    #[test] // spec: IMG-099, IMG-112, PFP-R22
    fn a_schedule_or_a_finish_that_does_not_go_with_the_adapter_is_refused() {
        let refused = |data: &Value, field: &str, adapter: &str| {
            let said = ModelProfile::parse(data).unwrap_err().to_string();
            assert!(said.contains(field) && said.contains(adapter), "{said}");
        };
        let (own, finish) = (scheduled()["draft"].clone(), finishing()["finish"].clone());
        let mut data = sample();
        data["draft"] = own.clone();
        refused(&data, "`draft.sigmas`", "`anima`");
        let mut data = finishing();
        data["finish"]["pass"] = own;
        refused(&data, "`finish.pass.sigmas`", "`anima`");
        let mut data = scheduled();
        data["draft"] = sample()["draft"].clone();
        refused(&data, "`draft.sigmas`", "`qwen_image_2_1`");
        let mut data = scheduled();
        data["finish"] = finish;
        refused(&data, "`finish`", "`qwen_image_2_1`");
    }

    #[test] // spec: IMG-099
    fn a_missing_model_text_encoder_or_vae_is_refused() {
        for (i, role) in ["model", "text_encoder", "vae"].into_iter().enumerate() {
            let said = refusal(|d| {
                d["files"].as_array_mut().unwrap().remove(i);
            });
            assert!(
                said.contains("`files`") && said.contains(&format!("`{role}`")),
                "{said}"
            );
        }
    }

    #[test] // spec: IMG-099, IMG-187
    fn a_finish_is_read_and_a_profile_may_have_none() {
        assert_eq!(ModelProfile::parse(&sample()).unwrap().finish, None);
        let mut none = sample();
        none["finish"] = Value::Null;
        assert_eq!(ModelProfile::parse(&none).unwrap().finish, None);
        let finish = ModelProfile::parse(&finishing()).unwrap().finish.unwrap();
        let roles: Vec<&str> = finish.files.iter().map(|f| f.role.as_str()).collect();
        assert_eq!(roles, ["finish_model", "upscaler"]);
        assert_eq!((finish.pass.steps, finish.pass.cfg), (12, 4.5));
        assert_eq!((finish.scale, finish.denoise), (1.5, 0.35));
        for (scale, denoise) in [(json!(1), json!(1)), (json!(4), json!(0.01))] {
            let mut edge = finishing();
            edge["finish"]["scale"] = scale;
            edge["finish"]["denoise"] = denoise;
            assert!(ModelProfile::parse(&edge).is_ok(), "{edge}");
        }
    }

    #[test] // spec: IMG-099, IMG-187
    fn a_finish_that_breaks_the_shape_is_refused_by_its_field() {
        let refusal = |change: &dyn Fn(&mut Value)| {
            let mut data = finishing();
            change(&mut data);
            ModelProfile::parse(&data).unwrap_err().to_string()
        };
        for (field, bad) in [
            ("scale", json!(0.99)),
            ("scale", json!(4.01)),
            ("scale", json!("2")),
            ("scale", Value::Null),
            ("denoise", json!(0)),
            ("denoise", json!(1.01)),
            ("denoise", json!(-0.5)),
            ("denoise", Value::Null),
            ("files", Value::Null),
        ] {
            let said = refusal(&|d| d["finish"][field] = bad.clone());
            assert!(said.contains(&format!("`finish.{field}`")), "{bad}: {said}");
        }
        let said = refusal(&|d| d["finish"]["pass"]["steps"] = json!("many"));
        assert!(said.contains("`finish.pass.steps`"), "{said}");
        for (i, role) in ["finish_model", "upscaler"].into_iter().enumerate() {
            let said = refusal(&|d| {
                d["finish"]["files"].as_array_mut().unwrap().remove(i);
            });
            assert!(
                said.contains("`finish.files`") && said.contains(&format!("`{role}`")),
                "{said}"
            );
        }
    }

    /// A finish has its own files and takes the text encoder and the VAE of the drafts: one of
    /// them in the other list would be loaded by nobody.
    #[test] // spec: IMG-099, IMG-187
    fn a_file_in_the_wrong_list_is_refused() {
        for (list, i, role) in [
            ("/files", 0, "finish_model"),
            ("/files", 2, "upscaler"),
            ("/finish/files", 0, "model"),
            ("/finish/files", 1, "vae"),
            ("/finish/files", 1, "other"),
        ] {
            let mut data = finishing();
            data.pointer_mut(list).unwrap()[i]["role"] = json!(role);
            let said = ModelProfile::parse(&data).unwrap_err().to_string();
            let field = format!("`{}[{i}].role`", list[1..].replace('/', "."));
            assert!(
                said.contains(&field) && said.contains(&format!("`{role}`")),
                "{said}"
            );
        }
    }

    #[test] // spec: IMG-099
    fn a_hash_that_is_not_one_is_refused() {
        for bad in [json!("abc"), json!("g".repeat(64)), json!(7), Value::Null] {
            let said = refusal(|d| d["files"][2]["sha256"] = bad);
            assert!(said.contains("`files[2].sha256`"), "{said}");
        }
        let said = refusal(|d| {
            d["add_ons"] = json!([{"sha256": "x", "size": 1, "name": "a", "strength": 1}]);
        });
        assert!(said.contains("`add_ons[0].sha256`"), "{said}");
    }

    #[test] // spec: IMG-099
    fn a_preset_that_breaks_the_size_rules_is_refused() {
        for bad in [
            json!([1000, 1024]),
            json!([1024, 496]),
            json!([1552, 1024]),
            json!([1024]),
            json!([1024, 1024, 1024]),
        ] {
            let said = refusal(|d| d["size"]["presets"][1] = bad);
            assert!(said.contains("`size.presets[1]`"), "{said}");
        }
    }

    /// Without this, checking a preset would divide by zero.
    #[test] // spec: IMG-099
    fn size_rules_no_size_can_meet_are_refused() {
        let said = refusal(|d| d["size"]["multiple"] = json!(0));
        assert!(said.contains("`size.multiple`"), "{said}");
        let said = refusal(|d| d["size"]["min_side"] = json!(2048));
        assert!(said.contains("`size.min_side`"), "{said}");
    }

    /// It can't be sent, and it is never left out in silence.
    #[test] // spec: IMG-099
    fn an_add_on_on_a_model_that_takes_none_is_refused() {
        let said = refusal(|d| {
            d["loras"] = json!(false);
            d["add_ons"] = json!([{"sha256": hash('d'), "size": 1, "name": "a", "strength": 1}]);
        });
        assert!(
            said.contains("`add_ons`") && said.contains("`loras`"),
            "{said}"
        );
        let mut none = sample();
        none["loras"] = json!(false);
        none["add_ons"] = json!([]);
        assert!(!ModelProfile::parse(&none).unwrap().loras);
    }

    /// JSON has no infinity: it comes as null, or as the text YAML writes it with.
    #[test] // spec: IMG-099
    fn a_number_that_is_not_finite_is_refused() {
        for bad in [json!(f64::INFINITY), json!(f64::NAN), json!(".inf")] {
            let said = refusal(|d| d["draft"]["cfg"] = bad.clone());
            assert!(said.contains("`draft.cfg`"), "{said}");
            let said = refusal(|d| {
                d["add_ons"] =
                    json!([{"sha256": hash('d'), "size": 1, "name": "a", "strength": bad}]);
            });
            assert!(said.contains("`add_ons[0].strength`"), "{said}");
        }
    }

    #[test] // spec: IMG-099
    fn a_folder_or_file_name_that_leaves_its_folder_is_refused() {
        for bad in ["..", "a/b", "C:", ""] {
            let said = refusal(|d| d["files"][0]["folder"] = json!(bad));
            assert!(said.contains("`files[0].folder`"), "{said}");
        }
        for bad in ["../x", "a/../../x", "/x", "C:/x", "\\\\host\\x", ""] {
            let said = refusal(|d| d["files"][0]["name"] = json!(bad));
            assert!(said.contains("`files[0].name`"), "{said}");
            let said = refusal(|d| {
                d["add_ons"] =
                    json!([{"sha256": hash('d'), "size": 1, "name": bad, "strength": 1}]);
            });
            assert!(said.contains("`add_ons[0].name`"), "{said}");
        }
    }
}
