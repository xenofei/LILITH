//! The asset tools' arguments and results, as their schemas publish them.

use lil_schema::{Bump, Flag, Label};
use schemars::JsonSchema;
use serde::{Deserialize, Serialize};
use serde_json::Value;

use crate::pipeline::HandOff;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Deserialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub(super) enum ImportMode {
    Copy,
    LinkExternal,
}

#[derive(Debug, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub(super) struct ImportArgs {
    /// A project slug; omitted: the call's project.
    pub(super) project: Option<String>,
    pub(super) asset_id: String,
    /// The asset type, for a new asset.
    #[serde(rename = "type")]
    pub(super) asset_type: String,
    /// Absolute paths of the files.
    pub(super) files: Vec<String>,
    pub(super) mode: ImportMode,
    /// From the app (`ui:*`): also import the files named like Claude Code's instructions or
    /// settings (`CLAUDE*.md`, `AGENTS.md`, `.claude`, `.mcp.json`), which are otherwise left
    /// out (CORE-040). Ignored for anyone else, whose import of such a file is refused.
    pub(super) include_instruction_files: Option<bool>,
}

/// A file `asset.import` left out, and why (`instruction_surface`; CORE-040). Its name came
/// from the files dropped in, so it is untrusted data, always tagged (ARCH-060).
#[derive(Debug, Clone, Serialize, JsonSchema)]
pub(super) struct LeftOut {
    pub(super) name: String,
    pub(super) reason: String,
    pub(super) untrusted: bool,
}

/// An imported or collected file: its name, which is untrusted data (ARCH-060).
#[derive(Debug, Clone, Serialize, JsonSchema)]
pub(super) struct NamedFile {
    pub(super) name: String,
    pub(super) untrusted: bool,
}

#[derive(Debug, Serialize, JsonSchema)]
pub(super) struct ImportResult {
    #[serde(rename = "ref")]
    pub(super) r#ref: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub(super) run_id: Option<String>,
    pub(super) handoff: HandOff,
    pub(super) files: Vec<NamedFile>,
    /// What failed after the manifest recorded the operation (ruling P2b-R31).
    pub(super) warnings: Vec<String>,
    /// The files left out of your import from the app (CORE-040), when any were.
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub(super) left_out: Vec<LeftOut>,
}

#[derive(Debug, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub(super) struct AssetArgs {
    /// A project slug; omitted: the call's project.
    pub(super) project: Option<String>,
    pub(super) asset_id: String,
}

#[derive(Debug, Serialize, JsonSchema)]
pub(super) struct CollectResult {
    pub(super) run_id: String,
    pub(super) handoff: HandOff,
    pub(super) files: Vec<NamedFile>,
    /// What failed after the manifest recorded the operation (ruling P2b-R31).
    pub(super) warnings: Vec<String>,
}

#[derive(Debug, Clone, Copy, Deserialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub(super) enum BumpArg {
    Major,
    Minor,
    Patch,
}

impl From<BumpArg> for Bump {
    fn from(b: BumpArg) -> Bump {
        match b {
            BumpArg::Major => Bump::Major,
            BumpArg::Minor => Bump::Minor,
            BumpArg::Patch => Bump::Patch,
        }
    }
}

#[derive(Debug, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub(super) struct SignoffArgs {
    /// A project slug; omitted: the call's project.
    pub(super) project: Option<String>,
    pub(super) asset_id: String,
    pub(super) run_id: String,
    /// The chosen file names in the run; exactly one of files and takes.
    pub(super) files: Option<Vec<String>>,
    /// The chosen takes (1-based): each take's primary file and its companions.
    pub(super) takes: Option<Vec<u32>>,
    /// The confirmed bump; omitted: the proposed version.
    pub(super) bump: Option<BumpArg>,
    /// Other open runs to keep open (pinned) instead of rejecting them.
    #[serde(default)]
    pub(super) keep_runs: Vec<String>,
    /// The Review view the sign-off came from.
    pub(super) review_view: Option<ReviewView>,
    /// A version an automatic sign-off made: this sign-off overrides its pick, with another
    /// take of that run.
    pub(super) overrides: Option<String>,
}

#[derive(Debug, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub(super) struct RestoreArgs {
    /// A project slug; omitted: the call's project.
    pub(super) project: Option<String>,
    pub(super) asset_id: String,
    /// The sealed version to restore.
    pub(super) version: String,
    /// The new version's bump; omitted: minor.
    pub(super) bump: Option<BumpArg>,
}

/// A Review view (Appendix H "Pick log"): validated on `asset.mark` and `asset.signoff`, stored
/// nowhere until the pick log records it.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Deserialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub(super) enum ReviewView {
    Grid,
    Loupe,
    Compare,
    Survey,
}

impl ReviewView {
    /// Its wire name, as the pick log's `view` records it.
    pub(super) fn as_str(self) -> &'static str {
        match self {
            ReviewView::Grid => "grid",
            ReviewView::Loupe => "loupe",
            ReviewView::Compare => "compare",
            ReviewView::Survey => "survey",
        }
    }
}

#[derive(Debug, Clone, Copy, Deserialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub(super) enum LabelArg {
    Red,
    Yellow,
    Green,
    Blue,
    Purple,
}

impl From<LabelArg> for Label {
    fn from(l: LabelArg) -> Label {
        match l {
            LabelArg::Red => Label::Red,
            LabelArg::Yellow => Label::Yellow,
            LabelArg::Green => Label::Green,
            LabelArg::Blue => Label::Blue,
            LabelArg::Purple => Label::Purple,
        }
    }
}

#[derive(Debug, Clone, Copy, Deserialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub(super) enum FlagArg {
    Pick,
    Reject,
}

impl From<FlagArg> for Flag {
    fn from(f: FlagArg) -> Flag {
        match f {
            FlagArg::Pick => Flag::Pick,
            FlagArg::Reject => Flag::Reject,
        }
    }
}

/// A present field, `null` included: `Some(None)` for `null`, `Some(Some(v))` for a value (an
/// absent field is `None` through `#[serde(default)]`).
pub(crate) fn present<'de, D, T>(d: D) -> Result<Option<Option<T>>, D::Error>
where
    D: serde::Deserializer<'de>,
    T: Deserialize<'de>,
{
    Option::<T>::deserialize(d).map(Some)
}

#[derive(Debug, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub(super) struct MarkArgs {
    /// A project slug; omitted: the call's project.
    pub(super) project: Option<String>,
    pub(super) asset_id: String,
    /// The run of the take to mark; needs take or file.
    pub(super) run_id: Option<String>,
    /// The take (1-based).
    pub(super) take: Option<u32>,
    /// A file of the take: it addresses the take's primary file.
    pub(super) file: Option<String>,
    /// Replaces the asset's tags.
    pub(super) tags: Option<Vec<String>>,
    #[serde(default)]
    pub(super) add_tags: Vec<String>,
    #[serde(default)]
    pub(super) remove_tags: Vec<String>,
    /// 0-5, 0 unrated: the take's with run_id, else the asset's. Not null.
    // Read as present-or-null so `null` can be refused; published as a plain integer, with no
    // `default: null` (schemars leaves out a default that `skip_serializing_if` would skip).
    #[serde(
        default,
        deserialize_with = "present",
        skip_serializing_if = "Option::is_none"
    )]
    #[schemars(with = "u8")]
    pub(super) rating: Option<Option<u8>>,
    /// null clears.
    #[serde(default, deserialize_with = "present")]
    pub(super) label: Option<Option<LabelArg>>,
    /// The take's flag; null clears.
    #[serde(default, deserialize_with = "present")]
    pub(super) flag: Option<Option<FlagArg>>,
    /// The Review view the decision came from.
    pub(super) review_view: Option<ReviewView>,
}

/// A take's marks in `asset.mark`'s result.
#[derive(Debug, Clone, PartialEq, Serialize, JsonSchema)]
pub(super) struct TakeMarks {
    pub(super) run_id: String,
    pub(super) take: u32,
    pub(super) flag: Option<String>,
    pub(super) rating: u8,
}

#[derive(Debug, Clone, PartialEq, Serialize, JsonSchema)]
pub(super) struct MarkResult {
    pub(super) tags: Vec<String>,
    pub(super) rating: u8,
    pub(super) label: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub(super) take: Option<TakeMarks>,
}

#[derive(Debug, Serialize, JsonSchema)]
pub(super) struct SignoffResult {
    #[serde(rename = "ref")]
    pub(super) r#ref: String,
    pub(super) version: String,
    pub(super) handoff: HandOff,
    /// What failed after the manifest recorded the operation (ruling P2b-R31).
    pub(super) warnings: Vec<String>,
}

#[derive(Debug, Serialize, JsonSchema)]
pub(super) struct RestoreResult {
    #[serde(rename = "ref")]
    pub(super) r#ref: String,
    pub(super) version: String,
    pub(super) restored_from: String,
    pub(super) handoff: HandOff,
    /// What failed after the manifest recorded the operation (ruling P2b-R31).
    pub(super) warnings: Vec<String>,
}

#[derive(Debug, Serialize, JsonSchema)]
pub(super) struct StatusResult {
    pub(super) status: String,
}

#[derive(Debug, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub(super) struct DeprecateArgs {
    /// A project slug; omitted: the call's project.
    pub(super) project: Option<String>,
    pub(super) asset_id: String,
    /// true deprecates; false returns to the status before.
    pub(super) deprecated: bool,
}

/// `asset.accept_move`'s redirect: names `<project>/<asset_id>`.
#[derive(Debug, Serialize, JsonSchema)]
pub(super) struct RedirectNames {
    pub(super) from: String,
    pub(super) to: String,
}

#[derive(Debug, Serialize, JsonSchema)]
pub(super) struct AcceptMoveResult {
    pub(super) project: String,
    pub(super) asset_id: String,
    pub(super) redirect: RedirectNames,
    /// ARCH-125's "Old refs to <name> will now reach this asset" when the folder's name is a
    /// redirect's `from`.
    pub(super) warnings: Vec<String>,
}

#[derive(Debug, Serialize, JsonSchema)]
pub(super) struct MakeIndependentResult {
    pub(super) creation_uuid: String,
}

#[derive(Debug, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub(super) struct PinArgs {
    /// A project slug; omitted: the call's project.
    pub(super) project: Option<String>,
    pub(super) asset_id: String,
    #[serde(rename = "ref")]
    pub(super) r#ref: String,
    pub(super) reason: String,
}

#[derive(Debug, Serialize, JsonSchema)]
pub(super) struct PinResult {
    pub(super) pinned_inputs: Value,
}
