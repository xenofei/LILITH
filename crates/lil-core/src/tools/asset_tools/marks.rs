//! `asset.mark`: an asset's tags, rating and label, and a take's flag and rating.

use std::collections::BTreeSet;
use std::sync::Arc;

use lil_protocol::ErrorBody;
use lil_protocol::codes::{
    ASSET_UNKNOWN, MANIFEST_NEEDS_REPAIR, PARAMS_INVALID, STATUS_INVALID_TRANSITION,
};
use lil_schema::{
    CandidateRun, Flag, Label, Manifest, Take, file_takes, fold_tag, normalise_tags, takes_of,
};
use serde_json::{Map, Value, json};

use super::args::{MarkArgs, MarkResult, TakeMarks};
use super::shared::{asset_of, conflict, invalid, read_manifest, traced, unknown_asset};
use crate::pipeline::signoff::file_named;
use crate::store::{StoreError, Writer};
use crate::tools::pick_log;
use crate::tools::registry::CallCtx;
use crate::tools::services::AssetServices;

/// How an `asset.mark` call changes the asset's tags.
#[derive(Debug, Clone)]
enum TagsChange {
    Keep,
    Replace(Vec<String>),
    Edit {
        add: Vec<String>,
        remove: Vec<String>,
    },
}

/// The take an `asset.mark` call addresses: `run_id` and one of `take` or `file`.
#[derive(Debug, Clone)]
struct TakeAddress {
    run_id: String,
    take: Option<u32>,
    file: Option<String>,
}

/// An `asset.mark` call, its arguments checked.
#[derive(Debug, Clone)]
struct MarkRequest {
    tags: TagsChange,
    /// The take's with `take`, else the asset's.
    rating: Option<u8>,
    label: Option<Option<Label>>,
    flag: Option<Option<Flag>>,
    take: Option<TakeAddress>,
}

/// What [`apply_mark`] did: the result, and the view's values before for each mark it
/// changed (the `mark` event's `previous`).
#[derive(Debug, Clone)]
struct Applied {
    result: MarkResult,
    previous: Map<String, Value>,
}

/// The checks that need no manifest (params.invalid otherwise).
fn mark_request(ctx: &CallCtx, args: MarkArgs) -> Result<MarkRequest, ErrorBody> {
    if args.tags.is_some() && !(args.add_tags.is_empty() && args.remove_tags.is_empty()) {
        return Err(invalid(
            ctx,
            "tags replaces the tags; give it or add_tags/remove_tags, not both".to_string(),
        ));
    }
    let rating = match args.rating {
        None => None,
        Some(None) => {
            return Err(invalid(
                ctx,
                "rating can't be null: use 0 for unrated".to_string(),
            ));
        }
        Some(Some(r)) if r > lil_schema::marks::MAX_RATING => {
            return Err(invalid(ctx, "a rating is 0 to 5".to_string()));
        }
        Some(Some(r)) => Some(r),
    };
    // A take address is only for a take's own marks: a call that names a run and marks only
    // the asset is refused here, not as a closed run.
    let addresses = args.run_id.is_some() || args.take.is_some() || args.file.is_some();
    if addresses && args.flag.is_none() && rating.is_none() {
        return Err(invalid(
            ctx,
            "run_id, take and file pick a take; give flag or rating to mark it".to_string(),
        ));
    }
    let take = match args.run_id {
        None if args.take.is_some() || args.file.is_some() || args.flag.is_some() => {
            return Err(invalid(
                ctx,
                "a take's flag and rating need run_id and one of take or file".to_string(),
            ));
        }
        None => None,
        Some(run_id) => {
            if args.take.is_some() == args.file.is_some() {
                return Err(invalid(
                    ctx,
                    "with run_id, name exactly one of take or file".to_string(),
                ));
            }
            if args.take == Some(0) {
                return Err(invalid(ctx, "takes are numbered from 1".to_string()));
            }
            Some(TakeAddress {
                run_id,
                take: args.take,
                file: args.file,
            })
        }
    };
    let tags = match args.tags {
        Some(tags) => TagsChange::Replace(tags),
        None if args.add_tags.is_empty() && args.remove_tags.is_empty() => TagsChange::Keep,
        None => TagsChange::Edit {
            add: args.add_tags,
            remove: args.remove_tags,
        },
    };
    Ok(MarkRequest {
        tags,
        rating,
        label: args.label.map(|l| l.map(Label::from)),
        flag: args.flag.map(|f| f.map(Flag::from)),
        take,
    })
}

/// The take of `run` that `take` (its number) or `file` (one of its files) addresses (P4b-R3):
/// a companion addresses its take, whose primary holds the marks. Names are compared after
/// `to_lowercase`, as `lil_schema::takes_of` compares them. A `file` with a `/` (or `\`) is a
/// path: the file entry's asset-relative `path`, or that path inside the run folder. A bare
/// name matches any entry of that name, and must lead to exactly one take. The errors carry an
/// empty trace id.
///
/// # Errors
/// `params.invalid` unless exactly one of `take` and `file` is given, or for a `file` whose
/// entries are in more than one take; `asset.unknown` for a take the run doesn't have or a
/// file in none of its takes.
pub(crate) fn resolve_take(
    run: &CandidateRun,
    take: Option<u32>,
    file: Option<&str>,
) -> Result<Take, ErrorBody> {
    let takes = takes_of(run);
    let unknown = |what: String| {
        ErrorBody::new(
            &ASSET_UNKNOWN,
            format!("The run `{}` has no {what}.", run.run_id),
            "",
        )
    };
    match (take, file) {
        (Some(n), None) => takes
            .into_iter()
            .find(|t| t.n == n)
            .ok_or_else(|| unknown(format!("take {n}"))),
        (None, Some(file)) => {
            let mut found = BTreeSet::new();
            for (f, n) in run.files.iter().zip(file_takes(run)) {
                let hit = file_named(run, f, file);
                if let (true, Some(n)) = (hit, n) {
                    found.insert(n);
                }
            }
            let mut found = found.into_iter();
            match (found.next(), found.next()) {
                (None, _) => Err(ErrorBody::new(
                    &ASSET_UNKNOWN,
                    format!(
                        "The run `{}` has no file of this name in a take.",
                        run.run_id
                    ),
                    "",
                )
                .about(json!({ "file": file }))),
                (Some(n), None) => takes
                    .into_iter()
                    .find(|t| t.n == n)
                    .ok_or_else(|| unknown(format!("take {n}"))),
                (Some(_), Some(_)) => Err(ErrorBody::new(
                    &PARAMS_INVALID,
                    format!(
                        "This name matches files in more than one take of the run `{}`; name the \
                         take, or the file's path in the run folder.",
                        run.run_id
                    ),
                    "",
                )
                .about(json!({ "file": file }))),
            }
        }
        _ => Err(ErrorBody::new(
            &PARAMS_INVALID,
            "A take is named by exactly one of take or file.",
            "",
        )),
    }
}

/// Applies `req` to `m` (Appendix H "Organising tools"): the asset's marks through
/// `Manifest::set_marks` (tags normalised when this call writes them, P4b-R26), then the
/// take's flag and rating through `Manifest::set_take_mark` on an open run. The errors carry
/// an empty trace id; on an error `m` may be half-changed, so callers apply it to a copy or
/// inside a manifest edit that is then not written.
fn apply_mark(m: &mut Manifest, req: &MarkRequest) -> Result<Applied, ErrorBody> {
    let bad = |why: String| ErrorBody::new(&PARAMS_INVALID, why, "");
    let before = m.marks();
    let mut marks = before.clone();
    match &req.tags {
        TagsChange::Keep => {}
        TagsChange::Replace(tags) => marks.tags = normalise_tags(tags).map_err(bad)?,
        TagsChange::Edit { add, remove } => {
            // The caller's own tags: their error is the caller's.
            normalise_tags(add).map_err(bad)?;
            let gone: BTreeSet<String> = remove.iter().map(|t| fold_tag(t.trim())).collect();
            let mut tags: Vec<String> = before
                .tags
                .iter()
                .filter(|t| !gone.contains(&fold_tag(t.trim())))
                .cloned()
                .collect();
            // A hand-written tag that breaks P4b-R26 is named, never dropped or cut.
            for tag in &tags {
                if let Err(why) = normalise_tags(std::slice::from_ref(tag)) {
                    return Err(bad(format!(
                        "the asset's hand-written tag {tag:?} breaks the tag rules ({why}); \
                         remove it with remove_tags or replace the list with tags"
                    )));
                }
            }
            if let Err(why) = normalise_tags(&tags) {
                return Err(bad(format!(
                    "the asset's hand-written tags break the tag rules ({why}); replace the \
                     list with tags"
                )));
            }
            tags.extend(add.iter().cloned());
            marks.tags = normalise_tags(&tags).map_err(bad)?;
        }
    }
    if req.take.is_none()
        && let Some(rating) = req.rating
    {
        marks.rating = rating;
    }
    if let Some(label) = req.label {
        marks.label = label;
    }
    m.set_marks(&marks).map_err(bad)?;
    let after = m.marks();
    let label_value = |l: Option<Label>| l.map_or(Value::Null, |l| Value::from(l.as_str()));
    let mut previous = Map::new();
    if after.tags != before.tags {
        previous.insert("tags".into(), json!(before.tags));
    }
    if after.rating != before.rating {
        previous.insert("rating".into(), json!(before.rating));
    }
    if after.label != before.label {
        previous.insert("label".into(), label_value(before.label));
    }

    let take = match &req.take {
        None => None,
        Some(addr) => {
            let view = m.view();
            let Some(run) = view
                .candidate_runs
                .iter()
                .find(|r| r.run_id.eq_ignore_ascii_case(&addr.run_id))
            else {
                return Err(ErrorBody::new(
                    &ASSET_UNKNOWN,
                    format!(
                        "The asset has no candidate run `{}`; asset.get lists its runs.",
                        addr.run_id
                    ),
                    "",
                )
                .about(json!({ "asset_id": view.asset_id })));
            };
            if !run.is_open() {
                return Err(ErrorBody::new(
                    &STATUS_INVALID_TRANSITION,
                    "This run is closed: its marks don't change after sign-off.",
                    "",
                ));
            }
            let t = resolve_take(run, addr.take, addr.file.as_deref())?;
            // Only what changes the view is written, as `set_marks` does: a hand-written value
            // the view already shows (a rating of 7 read as 5) stays until that mark changes.
            let flag = req.flag.filter(|f| *f != t.flag);
            let rating = req.rating.filter(|r| *r != t.rating);
            if flag.is_some() || rating.is_some() {
                m.set_take_mark(&run.run_id, t.n, flag, rating)
                    .map_err(|why| ErrorBody::new(&MANIFEST_NEEDS_REPAIR, why, ""))?;
            }
            let run_id = run.run_id.clone();
            let now = m
                .view()
                .candidate_runs
                .iter()
                .find(|r| r.run_id == run_id)
                .and_then(|r| takes_of(r).into_iter().find(|n| n.n == t.n))
                .unwrap_or_else(|| t.clone());
            if now.flag != t.flag {
                previous.insert("flag".into(), json!(t.flag.map(Flag::as_str)));
            }
            if now.rating != t.rating {
                previous.insert("rating".into(), json!(t.rating));
            }
            Some(TakeMarks {
                run_id,
                take: t.n,
                flag: now.flag.map(|f| f.as_str().to_string()),
                rating: now.rating,
            })
        }
    };
    Ok(Applied {
        result: MarkResult {
            tags: after.tags,
            rating: after.rating,
            label: after.label.map(|l| l.as_str().to_string()),
            take,
        },
        previous,
    })
}

pub(super) async fn mark(
    ctx: &CallCtx,
    services: &AssetServices,
    args: MarkArgs,
) -> Result<(MarkResult, String), ErrorBody> {
    let project = args.project.clone();
    let asset_id = args.asset_id.clone();
    let review_view = args.review_view;
    let req = mark_request(ctx, args)?;
    let a = asset_of(ctx, project, &asset_id).await?;
    let store = a.store().clone();
    let error = |e: StoreError| e.to_error(&ctx.trace_id);
    // The asset's version lock, as `asset.signoff` holds it from its seal to its manifest
    // edit: a mark never lands between the two.
    let guard = store
        .version_lock(&a.project, &a.asset_id)
        .lock_owned()
        .await;
    let Some(m) = read_manifest(&store, &a.manifest).await.map_err(error)? else {
        return Err(unknown_asset(ctx, &a));
    };
    // The refusals, with their own codes, on a copy; the edit applies the same again.
    apply_mark(&mut m.clone(), &req).map_err(|e| traced(ctx, e))?;
    let applied: Arc<std::sync::Mutex<Option<Applied>>> = Arc::default();
    let seen = applied.clone();
    let rel = a.manifest.clone();
    let edit = move |m: &mut Manifest| {
        if m.get("asset_id").is_none() {
            return Err(StoreError::NeedsRepair(rel.clone()));
        }
        // Refused now though the copy passed: the manifest changed meanwhile.
        let out = apply_mark(m, &req).map_err(|e| {
            if e.code == STATUS_INVALID_TRANSITION.code {
                return StoreError::InvalidTransition(e.message);
            }
            tracing::warn!(path = %rel, code = %e.code, why = %e.message, "the manifest changed during a mark");
            conflict(&rel)
        })?;
        *seen
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner) = Some(out);
        Ok(())
    };
    // The manifest, then the index (the store's change sink refreshes it), then the events.
    let (after, _) = store
        .edit_manifest(&a.manifest, &edit, Writer::of(&ctx.session.caller))
        .await
        .map_err(error)?;
    let Applied { result, previous } = applied
        .lock()
        .unwrap_or_else(std::sync::PoisonError::into_inner)
        .take()
        .expect("the manifest edit ran");
    let flag_changed = previous.contains_key("flag");
    if !previous.is_empty() {
        let mut event = json!({"kind": "mark", "asset": a.asset_id});
        if let Some(t) = &result.take {
            event["run_id"] = json!(t.run_id);
            event["take"] = json!(t.take);
        }
        event["previous"] = Value::Object(previous);
        ctx.events.publish(&a.topic(), event.clone());
        ctx.events.publish(&format!("project:{}", a.project), event);
    }
    // After the Record step (the manifest edit): a pick, reject or clear from Review that
    // changed the take's flag goes to the pick log (CORE-176), which never fails the mark. The
    // line is appended (stamped and waited for, at most `pick_log::APPEND_BUDGET`) before the
    // version lock goes, so the log takes one asset's marks in the manifest's order; the recipe
    // and the thumbnail copy run in tasks of their own.
    if let (Some(view), Some(t), true, true) = (
        review_view,
        &result.take,
        flag_changed,
        pick_log::logs_caller(ctx),
    ) {
        let decided = pick_log::Decided {
            utc: lil_schema::time::rfc3339(store.now_utc()),
            project: a.project.clone(),
            asset_id: a.asset_id.clone(),
            decision: match t.flag.as_deref() {
                Some("pick") => pick_log::Decision::Pick,
                Some(_) => pick_log::Decision::Reject,
                None => pick_log::Decision::Cleared,
            },
            view: view.as_str(),
        };
        if let Some(line) = pick_log::mark_line(&decided, &after, &t.run_id, t.take) {
            let thumb = a.dir.join(&line.file).ok();
            let sha = line.sha256.clone();
            let at = thumb.as_ref().zip(sha.as_deref());
            pick_log::log_pick(
                ctx,
                services.thumbs.get().cloned(),
                line,
                at,
                pick_log::APPEND_BUDGET,
            )
            .await;
        }
    }
    drop(guard);
    let summary = match &result.take {
        Some(t) => format!("marked {} take {} of run {}", a.asset_id, t.take, t.run_id),
        None => format!("marked {}", a.asset_id),
    };
    Ok((result, summary))
}
