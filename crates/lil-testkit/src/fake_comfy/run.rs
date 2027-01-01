//! The run of a prompt: its branches one after another, the events of their nodes, the pictures
//! they save, and the points where it waits, fails or is cancelled.

use std::path::Path;
use std::sync::Arc;

use serde_json::{Value, json};

use super::graph::{Branch, branches, node_ids, node_steps, with_class};
use super::prompt::Phase;
use super::state::{State, now_ms};
use super::{Shared, picture};

/// What the executor needs of the prompt it runs.
struct Job {
    id: String,
    graph: Value,
    branches: Vec<Branch>,
    generation: u64,
    /// The prompt's nodes served from the cache: they save nothing.
    cached: Vec<String>,
}

impl Job {
    /// The first node to run after the first `done` branches, with its class type.
    fn node_after(&self, done: usize) -> Option<(String, String)> {
        self.branches[done..]
            .iter()
            .flat_map(|b| b.nodes.iter().chain(b.save.iter().map(|(node, _)| node)))
            .find(|n| !self.cached.contains(n))
            .map(|n| with_class(&self.graph, n))
    }
}

impl State {
    /// Node `node` of prompt `id` is `running` or `finished`: a `progress_state` with every
    /// node that is no longer pending, as ComfyUI 0.42.1 sends it.
    /// `value` of `max` (steps; 1 for a node without steps).
    fn node_state(&mut self, id: &str, node: &str, state: &str, value: u64, max: u64) {
        let Some(p) = self.prompt_mut(id) else {
            return;
        };
        #[allow(clippy::cast_precision_loss)]
        let (value, max) = (value as f64, max as f64);
        p.node_states.insert(
            node.to_string(),
            json!({"value": value, "max": max, "state": state, "node_id": node,
                   "prompt_id": id, "display_node_id": node, "parent_node_id": null,
                   "real_node_id": node}),
        );
        let data = json!({"prompt_id": id, "nodes": p.node_states});
        self.event(id, "progress_state", data);
    }

    /// Node `node` starts: `progress_state` and `executing`.
    fn node_starts(&mut self, id: &str, node: &str, steps: u64) {
        self.node_state(id, node, "running", 0, steps);
        self.event(
            id,
            "executing",
            json!({"node": node, "display_node": node, "prompt_id": id}),
        );
    }

    /// Runs the nodes of `job`'s branch `n` that save nothing.
    fn run_nodes(&mut self, job: &Job, n: usize) {
        let id = &job.id;
        for node in &job.branches[n].nodes {
            if job.cached.contains(node) {
                continue;
            }
            // ComfyUI sends `progress` only from nodes that report steps (samplers), each step
            // with a `progress_state`; every node reports its state.
            let steps = node_steps(&job.graph[node]);
            self.node_starts(id, node, steps.unwrap_or(1));
            if let Some(steps) = steps {
                for value in 1..=steps {
                    if !self.only_progress_state {
                        let data = json!({"value": value, "max": steps, "prompt_id": id,
                                          "node": node});
                        self.event(id, "progress", data);
                    }
                    self.node_state(id, node, "running", value, steps);
                }
            }
            let max = steps.unwrap_or(1);
            self.node_state(id, node, "finished", max, max);
        }
    }

    /// The running prompt, if the executor has not started it yet: starts it and runs the nodes
    /// of its first branch.
    fn next_job(&mut self) -> Option<Job> {
        let id = self.running.clone()?;
        let generation = self.generation;
        let p = self.prompt_mut(&id)?;
        if p.started {
            return None;
        }
        p.started = true;
        p.phase = Phase::Running;
        p.start_time = Some(now_ms());
        let graph = p.graph.clone();
        let cached: Vec<String> = node_ids(&graph)
            .into_iter()
            .filter(|n| self.cached.contains(n))
            .collect();
        let job = Job {
            id: id.clone(),
            branches: branches(&graph, &self.branch_order),
            graph,
            generation,
            cached,
        };
        let ts = now_ms();
        self.event(
            &id,
            "execution_start",
            json!({"prompt_id": id, "timestamp": ts}),
        );
        self.event(
            &id,
            "execution_cached",
            json!({"nodes": job.cached, "prompt_id": id, "timestamp": ts}),
        );
        self.run_nodes(&job, 0);
        Some(job)
    }
}

/// Runs the prompts, one at a time.
pub(super) async fn executor(shared: Arc<Shared>) {
    loop {
        let job = shared.lock().next_job();
        match job {
            Some(job) => run(&shared, job).await,
            None => shared.wake.notified().await,
        }
    }
}

/// The node a failure or an interruption before the first output is reported on: the first one.
fn first_node(graph: &Value) -> (String, String) {
    with_class(
        graph,
        &node_ids(graph).into_iter().next().unwrap_or_default(),
    )
}

/// Whether the run of `job` may go on: `false` when the fake restarted or the prompt was
/// cancelled (then ended here, on the node `at`, unless the test holds cancels back).
fn still_running(st: &mut State, job: &Job, at: &(String, String)) -> bool {
    if st.generation != job.generation {
        return false;
    }
    match st.prompt(&job.id) {
        None => false,
        Some(p) if p.cancel && !st.hold_cancels => {
            st.interrupt(&job.id, at.clone());
            false
        }
        Some(_) => true,
    }
}

/// The point after `saved` outputs of `job`, where `next` is the node to run next (`None`: no node
/// is left). The prompt waits here while it is held, and fails here if it is meant to. Returns
/// whether the run goes on.
async fn pass(shared: &Shared, job: &Job, saved: u32, next: Option<(String, String)>) -> bool {
    let at = next.clone().unwrap_or_else(|| first_node(&job.graph));
    // Held prompts wait here until released (or cancelled, or forgotten).
    loop {
        {
            let mut st = shared.lock();
            if !still_running(&mut st, job, &at) {
                return false;
            }
            let Some(p) = st.prompt_mut(&job.id) else {
                return false;
            };
            if p.hold_after.take_if(|after| *after == saved).is_some() {
                p.held = true;
            }
            if !p.held {
                break;
            }
        }
        shared.wake.notified().await;
    }
    if next.is_none() {
        return true;
    }
    let mut st = shared.lock();
    let failure = st
        .prompt_mut(&job.id)
        .and_then(|p| p.fail.take_if(|(after, _)| *after == saved));
    let Some((_, failure)) = failure else {
        return true;
    };
    if saved > 0 {
        let steps = node_steps(&job.graph[&at.0]).unwrap_or(1);
        st.node_starts(&job.id, &at.0, steps);
    }
    st.fail(&job.id, &failure, at);
    false
}

async fn run(shared: &Shared, job: Job) {
    let first = first_node(&job.graph);
    if !pass(shared, &job, 0, Some(first.clone())).await {
        return;
    }
    let mut saved = 0;
    for (n, branch) in job.branches.iter().enumerate() {
        // `next_job` ran the nodes of the first one.
        if n > 0 {
            let mut st = shared.lock();
            let at = job.node_after(n).unwrap_or_else(|| first.clone());
            if !still_running(&mut st, &job, &at) {
                return;
            }
            st.run_nodes(&job, n);
        }
        let Some((node, prefix)) = &branch.save else {
            continue;
        };
        let bytes = picture::picture(&job.graph, node, &shared.root.join("input"));
        let output = (prefix.clone(), bytes);
        let cached = job.cached.contains(node);
        let image = if cached {
            match shared.lock().saved.get(&output) {
                Some(image) => image.clone(),
                None => continue,
            }
        } else {
            shared.lock().node_starts(&job.id, node, 1);
            let (subfolder, file) = write_output(&shared.root.join("output"), prefix, &output.1);
            // ComfyUI 0.42.1 adds the file's media metadata.
            json!({"filename": file, "subfolder": subfolder, "type": "output",
                   "metadata": {"kind": "image", "width": picture::SIDE,
                                "height": picture::SIDE}})
        };
        // In a block, so the guard is gone before the await.
        let go_on = {
            let mut st = shared.lock();
            if st.generation != job.generation {
                return;
            }
            if let Some(p) = st.prompt_mut(&job.id) {
                p.outputs
                    .insert(node.clone(), json!({"images": [image.clone()]}));
            }
            let data = json!({"node": node, "display_node": node,
                              "output": {"images": [image.clone()]}, "prompt_id": job.id});
            st.event(&job.id, "executed", data);
            if !cached {
                st.node_state(&job.id, node, "finished", 1, 1);
                st.saved.insert(output, image);
            }
            match st.restart_after {
                Some(after) if !cached => {
                    st.outputs_since_armed += 1;
                    let restart = st.outputs_since_armed >= after;
                    if restart {
                        st.restart_now();
                    }
                    !restart
                }
                _ => true,
            }
        };
        if !go_on {
            return;
        }
        tokio::task::yield_now().await;
        saved += 1;
        if !pass(shared, &job, saved, job.node_after(n + 1)).await {
            return;
        }
    }
    let mut st = shared.lock();
    if !still_running(&mut st, &job, &first) {
        return;
    }
    let extra = std::mem::take(&mut st.extra_outputs);
    for (n, extra) in extra.into_iter().enumerate() {
        if extra.write {
            let dir = shared.root.join("output").join(&extra.subfolder);
            std::fs::create_dir_all(&dir)
                .unwrap_or_else(|e| panic!("cannot create {}: {e}", dir.display()));
            let path = dir.join(&extra.filename);
            std::fs::write(&path, PNG)
                .unwrap_or_else(|e| panic!("cannot write {}: {e}", path.display()));
        }
        let image = json!({"filename": extra.filename, "subfolder": extra.subfolder,
                           "type": "output"});
        if let Some(p) = st.prompt_mut(&job.id) {
            p.outputs
                .insert(format!("extra{n}"), json!({"images": [image]}));
        }
    }
    let data = json!({"prompt_id": job.id, "timestamp": now_ms()});
    st.event(&job.id, "execution_success", data);
    st.finish(&job.id, Phase::Completed);
}

/// A 1×1 PNG: what [`FakeComfy::report_extra_output`](super::FakeComfy::report_extra_output) writes.
const PNG: &[u8] = &[
    0x89, 0x50, 0x4e, 0x47, 0x0d, 0x0a, 0x1a, 0x0a, 0x00, 0x00, 0x00, 0x0d, 0x49, 0x48, 0x44, 0x52,
    0x00, 0x00, 0x00, 0x01, 0x00, 0x00, 0x00, 0x01, 0x08, 0x06, 0x00, 0x00, 0x00, 0x1f, 0x15, 0xc4,
    0x89, 0x00, 0x00, 0x00, 0x0d, 0x49, 0x44, 0x41, 0x54, 0x78, 0x9c, 0x63, 0xf8, 0xcf, 0xc0, 0xf0,
    0x1f, 0x00, 0x05, 0x00, 0x01, 0xff, 0x89, 0x99, 0x3d, 0x1d, 0x00, 0x00, 0x00, 0x00, 0x49, 0x45,
    0x4e, 0x44, 0xae, 0x42, 0x60, 0x82,
];

/// Writes `bytes` as the next `<prefix>_<n:05>_.png` under `output` (a `/` in the prefix names a
/// subfolder); returns `(subfolder, file name)`.
fn write_output(output: &Path, prefix: &str, bytes: &[u8]) -> (String, String) {
    let (subfolder, base) = prefix.rsplit_once('/').unwrap_or(("", prefix));
    let dir = output.join(subfolder);
    std::fs::create_dir_all(&dir)
        .unwrap_or_else(|e| panic!("cannot create {}: {e}", dir.display()));
    let start = format!("{base}_");
    let taken = std::fs::read_dir(&dir)
        .map(|entries| {
            entries
                .filter_map(Result::ok)
                .filter_map(|e| {
                    let name = e.file_name().to_string_lossy().into_owned();
                    name.strip_prefix(&start)?
                        .strip_suffix("_.png")?
                        .parse::<u32>()
                        .ok()
                })
                .max()
                .unwrap_or(0)
        })
        .unwrap_or(0);
    let file = format!("{base}_{:05}_.png", taken + 1);
    std::fs::write(dir.join(&file), bytes)
        .unwrap_or_else(|e| panic!("cannot write {}: {e}", dir.join(&file).display()));
    (subfolder.to_string(), file)
}
