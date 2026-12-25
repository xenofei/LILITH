//! `UntrustedPipe`: a program on a channel's core pipe that is not a trusted core.
//!
//! It is this test process, whose executable is not in the folder `lil` trusts its core in
//! (ARCH-027), so a client refuses it as untrusted before it sends anything. It accepts each
//! connection and closes it at once, keeping one instance of the pipe waiting, until dropped.
//!
//! `DeniedPipe`: a channel's core pipe that is there but refuses to be opened.

use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::thread::JoinHandle;
use std::time::Duration;

use lil_platform::pipe::create_instance;

use crate::env::TestEnv;

/// How long each wait for a connection lasts before the stop flag is read again.
const TICK: Duration = Duration::from_millis(10);

/// Holds `env`'s core pipe while it lives (module docs).
pub struct UntrustedPipe {
    stop: Arc<AtomicBool>,
    thread: Option<JoinHandle<()>>,
}

impl UntrustedPipe {
    /// Claims `env`'s core pipe; returned once it is held.
    ///
    /// # Panics
    /// If the pipe is already there or can't be made.
    pub fn hold(env: &TestEnv) -> UntrustedPipe {
        let name = env.env.pipe_name();
        let stop = Arc::new(AtomicBool::new(false));
        let (ready, held) = std::sync::mpsc::channel();
        let stopped = Arc::clone(&stop);
        let thread = std::thread::spawn(move || {
            let rt = tokio::runtime::Builder::new_current_thread()
                .enable_all()
                .build()
                .expect("a runtime for the untrusted pipe");
            rt.block_on(async move {
                let mut waiting = create_instance(&name, true).expect("the pipe is free");
                let _ = ready.send(());
                while !stopped.load(Ordering::SeqCst) {
                    // `connect` is cancel safe: a wait that times out loses no client.
                    if let Ok(connected) = tokio::time::timeout(TICK, waiting.connect()).await {
                        // A fresh instance first, so the pipe never disappears.
                        let fresh = create_instance(&name, false).expect("a further instance");
                        let client = std::mem::replace(&mut waiting, fresh);
                        drop((connected, client));
                    }
                }
            });
        });
        held.recv().expect("the untrusted pipe is held");
        UntrustedPipe {
            stop,
            thread: Some(thread),
        }
    }
}

impl Drop for UntrustedPipe {
    /// Lets the pipe go and waits for its thread. Never panics.
    fn drop(&mut self) {
        self.stop.store(true, Ordering::SeqCst);
        if let Some(thread) = self.thread.take() {
            let _ = thread.join();
        }
    }
}

/// A channel's core pipe that is there but can't be opened: one instance made for inbound
/// data only, so a client that asks to read and write (as `lil` does) gets "access denied".
/// It is never connected, so it stays there until dropped.
pub struct DeniedPipe {
    _server: tokio::net::windows::named_pipe::NamedPipeServer,
    /// Last: the instance is closed before the runtime it is registered with.
    _rt: tokio::runtime::Runtime,
}

impl DeniedPipe {
    /// Makes `env`'s core pipe as an inbound-only instance; returned once it is there.
    ///
    /// # Panics
    /// If the pipe is already there or can't be made.
    pub fn hold(env: &TestEnv) -> DeniedPipe {
        let rt = tokio::runtime::Builder::new_current_thread()
            .enable_all()
            .build()
            .expect("a runtime for the denied pipe");
        let server = rt.block_on(async {
            tokio::net::windows::named_pipe::ServerOptions::new()
                .first_pipe_instance(true)
                .access_outbound(false)
                .create(env.env.pipe_name())
                .expect("the pipe is free")
        });
        DeniedPipe {
            _server: server,
            _rt: rt,
        }
    }
}
