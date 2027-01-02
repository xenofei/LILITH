//! Which model profile a picture is made with (Appendix H "Model profiles": "Which profile"): the
//! one a call names, else `models.image_generate` of the project and then of the workspace, else
//! [`DEFAULT_PROFILE`]. Nothing falls back in silence.

use std::collections::HashSet;

use lil_platform::names::{LEGACY_WORKSPACE_FILE, WORKSPACE_FILE};
use lil_protocol::{ErrorBody, codes};
use lil_schema::model_profile::ModelProfile;
use serde_json::{Value, json};

use crate::resources::{ResourceScope, Resources, Stored, unknown};
use crate::settings::SettingSource;
use crate::tools::CallCtx;

/// The resource kind of a model profile.
const PROFILE_RESOURCE: &str = "model_profile";
/// The profile of a workspace that names none.
pub const DEFAULT_PROFILE: &str = "anima";
/// The settings' task whose profile draws a picture.
const PICTURE_TASK: &str = "image_generate";

/// A profile a picture can be made with.
#[derive(Debug, Clone, PartialEq)]
pub struct Chosen {
    pub id: String,
    pub name: String,
    pub scope: ResourceScope,
    /// [`profile_hash`] of the profile's data, as a recipe keeps it.
    pub hash: String,
    /// The data itself, for a job that must not read it again.
    pub data: Value,
    pub profile: ModelProfile,
}

/// A profile that can't be used, and the sentence that says why.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Refused {
    pub id: String,
    pub name: String,
    pub scope: ResourceScope,
    pub why: String,
}

/// 64 lowercase hex characters: the SHA-256 of a profile's `data` as canonical JSON, so neither
/// the order of its keys nor its layout counts.
pub fn profile_hash(data: &Value) -> String {
    lil_protocol::canonical::args_hash(data)
}

/// The profiles the call can see, by id: each id once, the workspace's before the personal one
/// before the shipped one. One that can't be used stands there with the reason, and still hides
/// those behind it.
///
/// # Errors
/// The store's errors.
pub(super) async fn all(
    ctx: &CallCtx,
    resources: &Resources,
) -> Result<Vec<Result<Chosen, Refused>>, ErrorBody> {
    let mut stored = resources.read_kind(ctx, PROFILE_RESOURCE).await?;
    let mut seen = HashSet::new();
    stored.retain(|s| seen.insert(s.id.clone()));
    stored.sort_by(|a, b| a.id.cmp(&b.id));
    Ok(stored.into_iter().map(read).collect())
}

fn read(stored: Stored) -> Result<Chosen, Refused> {
    let Stored {
        id,
        scope,
        resource,
    } = stored;
    let refuse = |name: String, why: String| Refused {
        id: id.clone(),
        name,
        scope,
        why,
    };
    let resource = resource.map_err(|why| refuse(id.clone(), why))?;
    match ModelProfile::parse(&resource.data) {
        Ok(profile) => Ok(Chosen {
            hash: profile_hash(&resource.data),
            id,
            name: resource.name,
            scope,
            profile,
            data: resource.data,
        }),
        Err(e) => Err(refuse(resource.name, e.to_string())),
    }
}

/// The id of the profile a call that names none gets, and where it is set; `None` when nothing
/// sets it.
pub(super) fn default_profile(ctx: &CallCtx) -> (String, Option<SettingSource>) {
    let key = format!("models.{PICTURE_TASK}");
    match ctx.settings.model_for(PICTURE_TASK) {
        Some(id) => (id.to_string(), ctx.settings.sources.get(&key).copied()),
        None => (DEFAULT_PROFILE.to_string(), None),
    }
}

/// The profile `wanted`, else the default one (module docs).
///
/// # Errors
/// `resource.unknown` for an id that names no profile, with the ids there are and, when the call
/// didn't name it, the file it stands in; `params.invalid` for a profile that breaks the shape;
/// the store's errors.
pub async fn choose(
    ctx: &CallCtx,
    resources: &Resources,
    wanted: Option<&str>,
) -> Result<Chosen, ErrorBody> {
    let (id, set_in) = match wanted {
        Some(id) => (id.to_string(), None),
        None => default_profile(ctx),
    };
    let stands_in = set_in.map_or_else(String::new, |source| {
        format!(
            " It stands in {} as `models.{PICTURE_TASK}`.",
            settings_file(ctx, source)
        )
    });
    let mut profiles = all(ctx, resources).await?;
    let id_of = |p: &Result<Chosen, Refused>| match p {
        Ok(chosen) => chosen.id.clone(),
        Err(refused) => refused.id.clone(),
    };
    let Some(at) = profiles.iter().position(|p| id_of(p) == id) else {
        let ids: Vec<String> = profiles.iter().map(id_of).collect();
        let mut error = unknown(
            ctx,
            PROFILE_RESOURCE,
            &id,
            format!(
                "There is no model profile `{}`.{stands_in} The profiles there are: `{}`.",
                lil_parse::shown_text(&id, 80),
                ids.join("`, `")
            ),
        );
        if let Some(data) = &mut error.data {
            data["ids"] = json!(ids);
        }
        return Err(error);
    };
    profiles.swap_remove(at).map_err(|refused| {
        let place = match refused.scope {
            ResourceScope::Workspace => "in this workspace's library",
            ResourceScope::Personal => "in your personal library",
            ResourceScope::Shipped => "that comes with LILITH",
        };
        ErrorBody::new(
            &codes::PARAMS_INVALID,
            format!(
                "The model profile `{id}` {place} can't be used: {}{stands_in}",
                sentence(&refused.why)
            ),
            ctx.trace_id.clone(),
        )
    })
}

/// `why` as a sentence with its full stop.
fn sentence(why: &str) -> String {
    let why = lil_parse::shown_text(why, 500);
    if why.ends_with(['.', '…']) {
        why
    } else {
        format!("{why}.")
    }
}

/// The file whose settings `source` names, as the person finds it.
fn settings_file(ctx: &CallCtx, source: SettingSource) -> String {
    match (source, &ctx.project, &ctx.workspace) {
        (SettingSource::Project, Some(project), _) => format!("projects/{project}/project.yaml"),
        (SettingSource::Project, None, _) => "the project's project.yaml".to_string(),
        (SettingSource::Workspace, _, Some(open))
            if !open.store.root().join(WORKSPACE_FILE).is_file() =>
        {
            format!("the workspace's {LEGACY_WORKSPACE_FILE}")
        }
        (SettingSource::Workspace, ..) => format!("the workspace's {WORKSPACE_FILE}"),
        (SettingSource::Request, ..) => "the call's own settings".to_string(),
    }
}
