//! The picture tools (Appendix H "Picture tools"), module `image`:
//!
//! | Tool | Effect | Arguments | `structured` result |
//! |---|---|---|---|
//! | `image.profiles` | read | `{project?}` | [`ProfilesResult`] |

use std::sync::Arc;

use lil_protocol::{EffectClass, ErrorBody, codes};
use lil_schema::model_profile::{AddOn, LicenceNote};
use schemars::JsonSchema;
use serde::{Deserialize, Serialize};

use super::files::{Look, MissingFile, State, kinds_of};
use super::profiles::{Chosen, Refused, all, default_profile};
use super::{IMAGE_MODULE, words};
use crate::engines::tools::EnginesSlot;
use crate::projects::{ProjectFile, read_project, unknown_project};
use crate::resources::{ResourceScope, Resources};
use crate::tools::{CallCtx, Registry, typed_tool};

const PROFILES_DESCRIPTION: &str = "Lists the model profiles a picture can be made with: the \
    sizes each accepts, whether it uses a negative prompt, its licence note, and state: whether \
    its model files are in ComfyUI's folders. installed; unchecked (files of the right size are \
    there, and the job reads them before the first picture); missing (missing names each file, \
    its size and its folder below ComfyUI's models); or unknown (why says the reason). \
    is_default marks the one a picture gets when none is named, for project or, without it, the \
    current project. refused lists the profiles that can't be used, with why. Reads no model \
    file and starts nothing.";

#[derive(Debug, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
struct ProfilesArgs {
    /// The project whose default profile counts; without it the current one.
    project: Option<String>,
}

/// `image.profiles`' result.
#[derive(Debug, Serialize, JsonSchema)]
pub struct ProfilesResult {
    /// By id; each id once.
    profiles: Vec<ProfileRow>,
    /// The profiles that break the shape.
    refused: Vec<RefusedRow>,
}

#[derive(Debug, Serialize, JsonSchema)]
struct ProfileRow {
    id: String,
    name: String,
    scope: ResourceScope,
    /// A picture that names no profile is made with this one.
    is_default: bool,
    /// What it did best in a comparison.
    best_for: Vec<String>,
    /// `[width, height]` each.
    presets: Vec<[u32; 2]>,
    /// Each side of a picture is a multiple of this, from `min_side` to `max_side`.
    multiple: u32,
    min_side: u32,
    max_side: u32,
    /// Whether a negative prompt changes anything.
    uses_negative: bool,
    add_ons: Vec<AddOnRow>,
    licence: LicenceRow,
    state: StateWord,
    /// Why the files are missing, or why nothing is known of them.
    #[serde(skip_serializing_if = "Option::is_none")]
    why: Option<String>,
    missing: Vec<MissingFile>,
}

#[derive(Debug, Serialize, JsonSchema)]
struct AddOnRow {
    name: String,
    size: u64,
    sha256: String,
    strength: f64,
}

#[derive(Debug, Serialize, JsonSchema)]
struct LicenceRow {
    name: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    url: Option<String>,
    note: String,
    /// What it limits, in words such as `non_commercial`.
    flags: Vec<String>,
    /// The date it was read, `YYYY-MM-DD`.
    read: String,
}

#[derive(Debug, Serialize, JsonSchema)]
struct RefusedRow {
    id: String,
    name: String,
    scope: ResourceScope,
    why: String,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
enum StateWord {
    Installed,
    Unchecked,
    Missing,
    Unknown,
}

fn profile_row(chosen: Chosen, state: State, default: &str) -> ProfileRow {
    let (state, why, missing) = match state {
        State::Installed(_) => (StateWord::Installed, None, Vec::new()),
        State::Unchecked => (StateWord::Unchecked, None, Vec::new()),
        State::Missing(files) => (StateWord::Missing, Some(words::missing(&files)), files),
        State::Unknown(why) => (StateWord::Unknown, Some(why), Vec::new()),
    };
    let profile = chosen.profile;
    ProfileRow {
        is_default: chosen.id == default,
        id: chosen.id,
        name: chosen.name,
        scope: chosen.scope,
        best_for: profile.best_for,
        presets: profile.size.presets.iter().map(|&(w, h)| [w, h]).collect(),
        multiple: profile.size.multiple,
        min_side: profile.size.min_side,
        max_side: profile.size.max_side,
        // At a CFG of 1 the sampler never looks at the negative text.
        uses_negative: profile.draft.cfg > 1.0,
        add_ons: profile.add_ons.into_iter().map(add_on_row).collect(),
        licence: licence_row(profile.licence),
        state,
        why,
        missing,
    }
}

fn add_on_row(add_on: AddOn) -> AddOnRow {
    AddOnRow {
        name: add_on.name,
        size: add_on.size,
        sha256: add_on.sha256,
        strength: add_on.strength,
    }
}

fn licence_row(licence: LicenceNote) -> LicenceRow {
    LicenceRow {
        name: licence.name,
        url: licence.url,
        note: licence.note,
        flags: licence.flags,
        read: licence.read,
    }
}

async fn profiles(
    ctx: &CallCtx,
    resources: &Resources,
    engines: &EnginesSlot,
    args: ProfilesArgs,
) -> Result<(ProfilesResult, String), ErrorBody> {
    // The settings stage took the project's settings already; one that isn't there has none.
    if let Some(project) = &args.project {
        let found = read_project(&ctx.workspace()?.store, project)
            .await
            .map_err(|e| e.to_error(&ctx.trace_id))?;
        if found == ProjectFile::Missing {
            let mut error = unknown_project(project);
            error.trace_id.clone_from(&ctx.trace_id);
            return Err(error);
        }
    }
    let engines = engines.get().ok_or_else(|| {
        ErrorBody::new(
            &codes::CORE_BUG,
            "The engines are not running. This is a bug in LILITH.",
            ctx.trace_id.clone(),
        )
    })?;
    let (mut usable, mut refused) = (Vec::new(), Vec::new());
    for profile in all(ctx, resources).await? {
        match profile {
            Ok(chosen) => usable.push(chosen),
            Err(Refused {
                id,
                name,
                scope,
                why,
            }) => refused.push(RefusedRow {
                id,
                name,
                scope,
                why,
            }),
        }
    }
    let kinds: Vec<&str> = usable
        .iter()
        .flat_map(|c| kinds_of(&c.profile.files, &c.profile.add_ons))
        .collect();
    let look = Look::take(engines, &kinds).await;
    let (default, _) = default_profile(ctx);
    let profiles: Vec<ProfileRow> = usable
        .into_iter()
        .map(|chosen| {
            let state = look.state(&chosen.profile.files, &chosen.profile.add_ons);
            profile_row(chosen, state, &default)
        })
        .collect();
    let summary = format!("{} model profile(s)", profiles.len());
    Ok((ProfilesResult { profiles, refused }, summary))
}

/// Registers `image.profiles` on `reg`; `engines` is filled before the core serves.
pub fn register_image_tools(reg: &mut Registry, resources: &Arc<Resources>, engines: &EnginesSlot) {
    let (resources, engines) = (resources.clone(), engines.clone());
    reg.register(typed_tool(
        "image.profiles",
        PROFILES_DESCRIPTION,
        EffectClass::Read,
        IMAGE_MODULE,
        move |ctx, args: ProfilesArgs| {
            let (resources, engines) = (resources.clone(), engines.clone());
            Box::pin(async move { profiles(ctx, &resources, &engines, args).await })
        },
    ));
}
