//! The recipe of a picture run (Appendix H "Picture recipes"; IMG-140, IMG-101, CORE-174,
//! PFP-R12): every value that went into the graph, so that the graph can be built again from it.
//! It is made from the profile, its files, the request and the engine's environment, and from
//! nothing else.

use lil_protocol::ErrorBody;
use lil_schema::model_profile::{FileRole, LicenceNote, ModelProfile, ProfileFile};
use serde_json::{Map, Value, json};

use super::Installed;
use super::adapters::{Draft, uses_negative, version};

/// The profile a picture was drawn with, as its job got it.
pub struct UsedProfile<'a> {
    pub id: &'a str,
    /// [`profile_hash`](super::profile_hash) of its data.
    pub hash: &'a str,
    pub profile: &'a ModelProfile,
}

/// The recipe of the quick pictures of the request `d`, drawn with `used` and its `files`.
/// `seed` is that of the run's first picture, `environment` the engine's (CORE-130); `null` when
/// it isn't known.
///
/// # Errors
/// As [`version`]'s.
pub fn draft_recipe(
    used: &UsedProfile<'_>,
    files: &Installed,
    d: &Draft<'_>,
    seed: u64,
    environment: Option<Value>,
) -> Result<Value, ErrorBody> {
    let profile = used.profile;
    let pass = &profile.draft;
    let (negative, negative_prefix) = if uses_negative(pass) {
        (d.negative, pass.negative.as_str())
    } else {
        ("", "")
    };
    Ok(json!({
        "tool": "comfyui",
        "source": "image.generate",
        "model": loaded(files, FileRole::Model),
        "seed": seed,
        "prompt": d.prompt,
        "negative": negative,
        "steps": pass.steps,
        "cfg": pass.cfg,
        "sampler": pass.sampler,
        "scheduler": pass.scheduler,
        "width": d.width,
        "height": d.height,
        "pass": "draft",
        "seeds": d.seeds,
        "prefix": pass.prefix,
        "negative_prefix": negative_prefix,
        "profile": {"id": used.id, "hash": used.hash},
        "adapter": {"id": profile.adapter, "version": version(profile)?},
        "models": models(&profile.files, files),
        "add_ons": add_ons(profile, files),
        "licence": licence(&profile.licence),
        "environment": environment,
    }))
}

/// The name of the file with `role`, as the graph's loader takes it.
fn loaded(files: &Installed, role: FileRole) -> Option<&str> {
    let found = files.files.iter().find(|(r, _)| *r == role);
    found.map(|(_, name)| name.as_str())
}

/// `[{role, name, sha256}]`, in the profile's order.
fn models(profile: &[ProfileFile], files: &Installed) -> Vec<Value> {
    let one = |file: &ProfileFile| json!({"role": file.role.as_str(), "name": loaded(files, file.role), "sha256": file.sha256});
    profile.iter().map(one).collect()
}

/// `[{name, sha256, strength}]`, in the profile's order, which is that of `files`.
fn add_ons(profile: &ModelProfile, files: &Installed) -> Vec<Value> {
    let loaded = files.add_ons.iter();
    loaded
        .zip(&profile.add_ons)
        .map(|((name, strength), add_on)| {
            json!({"name": name, "sha256": add_on.sha256, "strength": strength})
        })
        .collect()
}

/// The licence note with the keys it has in a profile.
fn licence(note: &LicenceNote) -> Value {
    let mut out = Map::new();
    out.insert("name".into(), json!(note.name));
    if let Some(url) = &note.url {
        out.insert("url".into(), json!(url));
    }
    out.insert("note".into(), json!(note.note));
    out.insert("flags".into(), json!(note.flags));
    out.insert("read".into(), json!(note.read));
    Value::Object(out)
}
