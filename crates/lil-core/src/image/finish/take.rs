//! The picture that `image.finish` is given: the take that a candidate ref names, and what its run
//! says of its making. Manifests are files that other programs write too, so nothing in a recipe is
//! taken for more than its shape.

use lil_protocol::ErrorBody;
use lil_protocol::codes::{
    ASSET_UNKNOWN, CodeSpec, PARAMS_INVALID, REF_HASH_MISMATCH, REF_INVALID,
    STATUS_INVALID_TRANSITION,
};
use lil_schema::{AssetRef, CandidateRun, Manifest};
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};

use crate::image::asset::existing;
use crate::image::generate::MAX_SEED;
use crate::projects::Resolver;
use crate::store::{StoreError, WsPath, path_key};
use crate::tools::CallCtx;
use crate::tools::asset_tools::Asset;

/// A picture that can be finished.
pub(super) struct Take {
    pub(super) asset: Asset,
    pub(super) draft: DraftFile,
    /// The one the picture was drawn with.
    pub(super) seed: u64,
    pub(super) made: Made,
}

/// The picture as the job is given it. No `Debug`: the recipe holds the texts.
#[derive(Serialize, Deserialize)]
pub(super) struct DraftFile {
    /// Its candidate ref.
    pub(super) r#ref: String,
    /// Its path in the asset's folder.
    pub(super) path: String,
    pub(super) sha256: String,
    /// The recipe of its run, as it stands there.
    pub(super) recipe: Value,
}

/// What a recipe of `image.generate` has to say of a picture's making. No `Debug`: it holds the
/// texts.
#[derive(Deserialize)]
pub(super) struct Made {
    #[expect(
        dead_code,
        reason = "the job reads it from the recipe; here it has to be a text"
    )]
    prompt: String,
    #[expect(dead_code, reason = "as `prompt`")]
    negative: String,
    pub(super) width: u32,
    pub(super) height: u32,
    pub(super) profile: MadeWith,
}

/// The profile it was made with.
#[derive(Deserialize)]
pub(super) struct MadeWith {
    pub(super) id: String,
    pub(super) hash: String,
}

/// The picture that `text` names.
///
/// # Errors
/// `ref.invalid`; what [`Resolver::resolve_ref`] and [`existing`] say of the asset; `asset.unknown`
/// for a run or a file it doesn't have; `status.invalid_transition` for a run that was rejected or
/// trashed; `params.invalid` for a picture that is finished already or that `image.generate` didn't
/// make; `ref.hash_mismatch` for one whose file is gone or changed; the store's errors.
pub(super) async fn take(ctx: &CallCtx, text: &str) -> Result<Take, ErrorBody> {
    let refuse = |code, why| refused(ctx, text, code, why);
    let traced = |mut error: ErrorBody| {
        error.trace_id.clone_from(&ctx.trace_id);
        error
    };
    let parsed = in_this_workspace(ctx, text)?;
    let AssetRef::Candidate { run, file, .. } = &parsed else {
        return Err(refuse(
            &REF_INVALID,
            "This ref names a sealed version, and only a picture of a candidate run can be \
             finished. asset.get lists the runs with their refs."
                .into(),
        ));
    };
    // An old name of the asset leads to where it is now.
    let open = ctx.workspace()?;
    let resolver = Resolver::load(&open.index, &open.store)
        .await
        .map_err(traced)?;
    let found = resolver.resolve_ref(&parsed).await.map_err(traced)?;
    let or = "pick a picture of another asset";
    let asset_id = found.asset_id.unwrap_or_default();
    let (asset, manifest) = existing(ctx, found.project, &asset_id, or).await?;

    let view = manifest.view();
    let mut runs = view.candidate_runs.iter();
    let Some(run) = runs.find(|r| r.run_id.eq_ignore_ascii_case(run)) else {
        return Err(refuse(
            &ASSET_UNKNOWN,
            format!("The asset has no candidate run `{run}`; asset.get lists its runs."),
        ));
    };
    let run_id = &run.run_id;
    if let Some(is) = closed(run) {
        return Err(refuse(
            &STATUS_INVALID_TRANSITION,
            format!(
                "The run `{run_id}` {is}, so its pictures can't be finished. Pick a picture of \
                 another run."
            ),
        ));
    }
    let path = format!("candidates/{run_id}/{file}");
    let key = path_key(&path);
    let Some(file) = run.files.iter().find(|f| path_key(&f.path) == key) else {
        return Err(refuse(
            &ASSET_UNKNOWN,
            format!("The run `{run_id}` has no file of this name; asset.get lists its files."),
        ));
    };

    let recipe = recipe_of(&manifest, run_id);
    if is_finished(&recipe) {
        return Err(refuse(
            &PARAMS_INVALID,
            "This picture is finished already. Pick one that image.generate made.".into(),
        ));
    }
    let seed = file.seed.and_then(|seed| u64::try_from(seed).ok());
    let seed = seed.filter(|seed| *seed <= MAX_SEED);
    let (Some(made), Some(seed), Some(sha256)) = (made(&recipe), seed, &file.sha256) else {
        return Err(refuse(
            &PARAMS_INVALID,
            "This picture can't be finished, because it isn't one that image.generate made, or \
             its recipe can't be read. Pick another one."
                .into(),
        ));
    };

    let error = |e: StoreError| e.to_error(&ctx.trace_id);
    let on_disk = WsPath::parse(&format!(
        "projects/{}/assets/{asset_id}/{path}",
        asset.project
    ))
    .map_err(error)?;
    match asset.store().hash(&on_disk).await.map_err(error)? {
        Some(now) if now == *sha256 => {}
        Some(_) => {
            return Err(refuse(
                &REF_HASH_MISMATCH,
                "The picture's file was changed after it was made, so it can't be finished. Pick \
                 another picture."
                    .into(),
            ));
        }
        None => {
            return Err(refuse(
                &REF_HASH_MISMATCH,
                format!(
                    "The picture's file is no longer in its run `{run_id}`, so it can't be \
                     finished. Pick another picture."
                ),
            ));
        }
    }
    let draft = DraftFile {
        r#ref: found.r#ref.unwrap_or_else(|| text.to_string()),
        path,
        sha256: sha256.clone(),
        recipe,
    };
    Ok(Take {
        asset,
        draft,
        seed,
        made,
    })
}

/// Why nothing new is made of `run`'s files; `None` when it may be. A run that was signed off keeps
/// those that weren't chosen.
fn closed(run: &CandidateRun) -> Option<&'static str> {
    match run.status.as_deref() {
        _ if run.trashed_utc.is_some() => Some("is in the trash"),
        None | Some("open" | "selected") => None,
        Some("rejected") => Some("was rejected"),
        Some(_) => Some("is closed"),
    }
}

/// The recipe of the run `run_id`; `null` when it has none.
fn recipe_of(manifest: &Manifest, run_id: &str) -> Value {
    let runs = manifest.get("candidate_runs").and_then(Value::as_array);
    let mut runs = runs.into_iter().flatten();
    let run = runs.find(|r| r["run_id"].as_str().is_some_and(|id| id == run_id));
    run.map_or(Value::Null, |run| run["recipe"].clone())
}

/// Whether the recipe is a finished picture's. One that holds a `draft` never goes into another.
fn is_finished(recipe: &Value) -> bool {
    recipe["pass"] == "finish" || recipe.get("draft").is_some()
}

/// What `recipe` says; `None` when it isn't one of `image.generate`.
fn made(recipe: &Value) -> Option<Made> {
    let ours = recipe["source"] == "image.generate";
    ours.then(|| Made::deserialize(recipe).ok()).flatten()
}

/// The ref `text`, which is one of the session's workspace.
fn in_this_workspace(ctx: &CallCtx, text: &str) -> Result<AssetRef, ErrorBody> {
    let refuse = |why: String| refused(ctx, text, &REF_INVALID, why);
    let parsed: AssetRef = text.parse().map_err(refuse)?;
    let (AssetRef::Sealed { ws, .. } | AssetRef::Candidate { ws, .. }) = &parsed;
    let ours = &ctx.workspace()?.ws.id;
    if ws != ours {
        return Err(refuse(format!(
            "This ref is of another workspace ({ws}); this session's workspace is {ours}."
        )));
    }
    Ok(parsed)
}

/// A refusal of the ref `text`.
fn refused(ctx: &CallCtx, text: &str, code: &CodeSpec, why: String) -> ErrorBody {
    ErrorBody::new(code, why, ctx.trace_id.clone()).about(json!({ "ref": text }))
}
