//! A call that may rightly take minutes (Appendix M "`core/ping`", "Values"), such as `lil doctor`'s
//! checks on a slow PC: [`Client::call_tool_while_answering`] waits for it as long as the core
//! answers `core/ping` on the same connection, however long that is, and gives up only when the
//! core stops answering.

use std::time::Duration;

use lil_protocol::{Outcome, ToolOutput};
use tokio::time::{sleep, timeout};

use crate::{Client, ClientError};

/// How often a core is pinged while a call waits (Appendix M "Values").
pub const PING_EVERY: Duration = Duration::from_secs(5);
/// A ping not answered within this is missed (Appendix M "Values").
pub const PING_WITHIN: Duration = Duration::from_secs(3);
/// "Not answering": this many pings missed in a row (Appendix M "Values").
pub const PINGS_MISSED: u32 = 2;
/// How often a waiting call says that it still waits.
pub const STILL_EVERY: Duration = Duration::from_secs(15);

/// The capability of a core that answers `core/ping`.
const DIAGNOSTICS_CAPABILITY: &str = "diagnostics.v1";

/// The times a call waits by; a test shortens them.
#[derive(Debug, Clone, Copy)]
struct Waits {
    ping_every: Duration,
    ping_within: Duration,
    still_every: Duration,
}

impl Waits {
    const SPEC: Waits = Waits {
        ping_every: PING_EVERY,
        ping_within: PING_WITHIN,
        still_every: STILL_EVERY,
    };
}

impl Client {
    /// [`Client::call_tool`] with a key of its own, calling `still` every [`STILL_EVERY`] while
    /// it waits (module docs). A core from before `core/ping` isn't pinged: the call then ends
    /// with its answer or its connection, as [`Client::call_tool`] does.
    ///
    /// # Errors
    /// [`Client::call_tool`]'s, and [`ClientError::Timeout`] once the core stops answering.
    pub async fn call_tool_while_answering(
        &self,
        name: &str,
        args: serde_json::Map<String, serde_json::Value>,
        still: &mut dyn FnMut(),
    ) -> Result<Outcome<ToolOutput>, ClientError> {
        self.waited(name, args, still, Waits::SPEC).await
    }

    async fn waited(
        &self,
        name: &str,
        args: serde_json::Map<String, serde_json::Value>,
        still: &mut dyn FnMut(),
        waits: Waits,
    ) -> Result<Outcome<ToolOutput>, ClientError> {
        let say = async {
            loop {
                sleep(waits.still_every).await;
                still();
            }
        };
        tokio::select! {
            biased;
            answer = self.call_tool(name, args, None) => answer,
            () = self.silent(waits) => Err(ClientError::Timeout),
            () = say => unreachable!("it says so until the call ends"),
        }
    }

    /// Ends once the core missed [`PINGS_MISSED`] pings in a row; never for one that isn't
    /// pinged. An error is an answer too, and a closed connection ends the call itself.
    async fn silent(&self, waits: Waits) {
        let shared = &self.hello().capabilities;
        if !shared.iter().any(|c| c == DIAGNOSTICS_CAPABILITY) {
            return std::future::pending().await;
        }
        let mut missed = 0;
        while missed < PINGS_MISSED {
            sleep(waits.ping_every).await;
            match timeout(waits.ping_within, self.ping()).await {
                Ok(_) => missed = 0,
                Err(_) => missed += 1,
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use lil_protocol::method;
    use serde_json::{Map, Value, json};
    use tokio::io::{AsyncBufReadExt as _, AsyncWriteExt as _, BufReader};
    use tokio::net::windows::named_pipe::NamedPipeServer;

    use super::*;
    use crate::connect::tests::fake_pair_sharing;

    /// A failure deadline only.
    const DEADLINE: Duration = Duration::from_secs(60);

    /// Calls a tool of the fake [`core`] with `pings`: how the call ended, and how often it said
    /// that it still waits.
    fn waited(label: &str, waits: Waits, pings: Option<usize>) -> (Result<(), ClientError>, usize) {
        let rt = tokio::runtime::Builder::new_current_thread()
            .enable_all()
            .build()
            .unwrap();
        rt.block_on(async {
            let shared = vec![DIAGNOSTICS_CAPABILITY.to_string()];
            let (client, server) = fake_pair_sharing(label, shared).await;
            let fake = tokio::spawn(core(server, pings));
            let mut said = 0;
            let mut still = || said += 1;
            let call = client.waited("workspace.doctor", Map::new(), &mut still, waits);
            let ended = timeout(DEADLINE, call).await.expect("the call never ended");
            fake.abort();
            (ended.map(drop), said)
        })
    }

    /// A core that answers pings, and its tool call after `pings` of them; `None` answers nothing.
    async fn core(server: NamedPipeServer, pings: Option<usize>) {
        let (read, mut write) = tokio::io::split(server);
        let mut lines = BufReader::new(read).lines();
        let (mut call, mut pinged) = (Value::Null, 0);
        while let Ok(Some(line)) = lines.next_line().await {
            let request: Value = serde_json::from_str(&line).unwrap();
            let Some(pings) = pings else { continue };
            let mut answers = Vec::new();
            if request["method"] == method::PING {
                pinged += 1;
                answers.push((request["id"].clone(), json!({"status": "ok"})));
            } else {
                call = request["id"].clone();
            }
            if pinged == pings {
                let output = json!({"status": "ok", "structured": {}, "artifacts": [], "summary_text": "done"});
                answers.push((call.clone(), output));
            }
            for (id, result) in answers {
                let line = json!({"jsonrpc": "2.0", "id": id, "result": result});
                write
                    .write_all(format!("{line}\n").as_bytes())
                    .await
                    .unwrap();
            }
        }
    }

    /// The call outlasts every limit a silent core would meet, and says that it still waits.
    #[test] // spec: APP-034, CORE-040
    fn a_call_waits_as_long_as_the_core_answers_pings() {
        let waits = Waits {
            ping_every: Duration::from_millis(20),
            ping_within: DEADLINE,
            still_every: Duration::from_millis(20),
        };
        let (ended, said) = waited("answers", waits, Some(10));
        assert!(ended.is_ok(), "{ended:?}");
        assert!(said > 0);
    }

    #[test] // spec: APP-034, CORE-040
    fn a_call_ends_once_the_core_stops_answering() {
        let waits = Waits {
            ping_every: Duration::from_millis(5),
            ping_within: Duration::from_millis(5),
            still_every: DEADLINE,
        };
        let (ended, _) = waited("silent", waits, None);
        assert!(matches!(ended, Err(ClientError::Timeout)), "{ended:?}");
    }
}
