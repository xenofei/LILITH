//! `engine_exited` (QA-109): an engine that went when the suite didn't stop it, at
//! `engine:comfyui`, keyed by the engine and which exit it is. The supervisor records the exit
//! ([`EngineExit`]): an owned engine's exit code and the last lines of its error output, paths
//! left out; for an attached one, that it stopped answering. Each exit is one fault, at the run
//! that first sees it; an engine that answers is healthy; a stopped one is neither.

use serde_json::json;

use super::{Component, DetectorFuture, Diagnostics, Observed, Seen, lock};
use crate::engines::comfyui::supervisor::{EngineExit, ExitKind};

/// The engine's id: its place's subject, and the start of its key.
const ENGINE: &str = "comfyui";

pub(super) fn run(d: &Diagnostics) -> DetectorFuture<'_> {
    Box::pin(async move {
        let Some(engines) = d.sources.engines.as_ref().and_then(|slot| slot.get()) else {
            return Vec::new();
        };
        let comfy = engines.comfy();
        let exit = comfy.last_exit();
        let ready = comfy.ready_rx().borrow().1;
        let (key, observed) = {
            let mut memory = lock(&d.detectors.memory);
            match exit {
                Some(exit) if exit.seq > memory.exit_seen => {
                    memory.exit_seen = exit.seq;
                    // A key of its own: an exit at the very next run is a new fault too.
                    (format!("{ENGINE}:{}", exit.seq), fault(&exit))
                }
                _ if ready => (ENGINE.to_string(), Observed::Healthy),
                _ => return Vec::new(),
            }
        };
        vec![Seen {
            component: Component::Engine,
            subject: ENGINE.to_string(),
            key,
            observed,
        }]
    })
}

fn fault(exit: &EngineExit) -> Observed {
    match &exit.how {
        ExitKind::Owned { code, lines } => {
            let code_text = code.map_or_else(|| "an unknown code".to_string(), |c| c.to_string());
            let last = if lines.is_empty() {
                "It wrote no error output".to_string()
            } else {
                format!("Its last error output:\n{}", lines.join("\n"))
            };
            Observed::Fault {
                message: format!(
                    "ComfyUI, which the suite started, exited with {code_text} when the suite \
                     didn't stop it. {last}"
                ),
                data: json!({"class": "owned", "exit_code": code, "lines": lines}),
            }
        }
        ExitKind::Attached => Observed::Fault {
            message: "The ComfyUI the suite attached to stopped answering".to_string(),
            data: json!({"class": "attached"}),
        },
    }
}
