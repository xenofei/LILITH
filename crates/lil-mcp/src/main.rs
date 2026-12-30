//! `lil-mcp`: the stdio MCP server `lil` that Claude Code starts (ARCH-012). It adapts the
//! protocol and lowers results (`lil_protocol::lowering`); it holds no policy and no state,
//! because the core enforces everything. It reaches the core as `mcp` through `lil-client`,
//! starting the core when none runs (ARCH-018); the core decides whether the connection
//! really is `mcp` (ARCH-047). For an `mcp` session it also starts a stopped suite app without
//! focus after an `open_in` or `ui.show` (ARCH-015, [`launch`]). It logs as every process does
//! (ARCH-117). It ends as soon as its input closes, whatever calls are in flight (ARCH-022).
//!
//! `lil-mcp --launch <exe> <arguments>` does none of this: it is the launcher that starts that app
//! and ends, so that the app isn't a session's child ([`launch::run_as_launcher`]).

mod core_link;
mod launch;
mod resources;
mod server;

use std::io;
use std::pin::Pin;
use std::task::{Context, Poll, ready};
use std::time::Duration;

use lil_platform::launch::LAUNCH_ARG;
use rmcp::ServiceExt as _;
use tokio::io::{AsyncRead, ReadBuf, Stdin};
use tokio::sync::oneshot;

/// How long answers that are ready may still be written once the input has closed: with the end
/// of the process, within the 300 ms of ARCH-022.
const LAST_ANSWERS: Duration = Duration::from_millis(100);

/// Stdin, which drops `open` when it closes.
struct Input {
    stdin: Stdin,
    open: Option<oneshot::Sender<()>>,
}

impl AsyncRead for Input {
    fn poll_read(
        mut self: Pin<&mut Self>,
        cx: &mut Context<'_>,
        buf: &mut ReadBuf<'_>,
    ) -> Poll<io::Result<()>> {
        let room = buf.remaining();
        let read = ready!(Pin::new(&mut self.stdin).poll_read(cx, buf));
        if read.is_err() || (room > 0 && buf.remaining() == room) {
            self.open = None;
        }
        Poll::Ready(read)
    }
}

#[tokio::main(flavor = "current_thread")]
async fn main() {
    let mut args = std::env::args_os().skip(1);
    if args.next().is_some_and(|a| a == LAUNCH_ARG) {
        return launch::run_as_launcher(args);
    }
    // The shared log setup (ARCH-117, P4a-R20): `lil-mcp.<YYYY-MM-DD>.log` in the channel's
    // logs folder, never stdout, which is the MCP session's. A log that can't start stops
    // nothing.
    if let Ok(env) = lil_platform::Env::from_process() {
        let _ = lil_platform::logs::init(&env, "lil-mcp");
    }
    let cwd = match std::env::current_dir() {
        Ok(cwd) => cwd,
        Err(e) => {
            eprintln!("lil-mcp: cannot read the current folder: {e}");
            std::process::exit(2);
        }
    };
    let server = server::LilServer::new(core_link::CoreLink::new(cwd));
    let (open, closed) = oneshot::channel();
    let input = Input {
        stdin: tokio::io::stdin(),
        open: Some(open),
    };
    let running = match server.serve((input, tokio::io::stdout())).await {
        Ok(running) => running,
        Err(e) => {
            eprintln!("lil-mcp: the MCP session did not start: {e}");
            std::process::exit(1);
        }
    };
    // `rmcp` waits up to 5 s for calls in flight once the input has closed; the core finishes
    // them by itself.
    let input_closed = async {
        let _ = closed.await;
        tokio::time::sleep(LAST_ANSWERS).await;
    };
    tokio::select! {
        ended = running.waiting() => {
            if let Err(e) = ended {
                eprintln!("lil-mcp: the MCP session ended with an error: {e}");
                std::process::exit(1);
            }
        }
        () = input_closed => {}
    }
    // Not a return, which would wait for a blocking call (a launch, say) to finish.
    std::process::exit(0);
}
