//! The one background thread that watches all agents.
//!
//! It looks at file sizes and times a few times a second and reads only what was added. That costs
//! less than a directory watcher here, and it cannot miss changes.

use std::path::PathBuf;
use std::sync::mpsc::{self, Receiver, RecvTimeoutError, Sender};
use std::time::Duration;

use crate::agents::{AgentId, Agents, Event};
use crate::antigravity::AntigravityWatch;
use crate::claude_live::ClaudeWatch;

const BUSY: Duration = Duration::from_millis(250);
const QUIET: Duration = Duration::from_millis(1000);

pub struct Watcher {
    events: Receiver<Vec<Event>>,
    open: Sender<Vec<AgentId>>,
}

impl Watcher {
    /// Sessions started in `ignore` are not reported. `wake` is called after new events were sent. The thread ends when the watcher is dropped.
    pub fn start(ignore: PathBuf, wake: impl Fn() + Send + 'static) -> Self {
        let (sender, events) = mpsc::channel();
        let (open, opened) = mpsc::channel::<Vec<AgentId>>();
        std::thread::Builder::new()
            .name("agents".into())
            .spawn(move || {
                let mut claude = ClaudeWatch::new(ignore);
                let mut antigravity = AntigravityWatch::new();
                // A private copy, only to know how closely to watch.
                let mut agents = Agents::default();
                let mut open = Vec::new();
                loop {
                    let mut events = Vec::new();
                    claude.poll(&mut events);
                    antigravity.poll(&open, &mut events);
                    if !events.is_empty() {
                        events.iter().for_each(|event| drop(agents.apply(event.clone())));
                        if sender.send(events).is_err() {
                            return;
                        }
                        wake();
                    }
                    match opened.recv_timeout(if agents.any_active() { BUSY } else { QUIET }) {
                        Ok(ids) => open = ids,
                        Err(RecvTimeoutError::Timeout) => {}
                        Err(RecvTimeoutError::Disconnected) => return,
                    }
                }
            })
            .expect("the system can start a thread");
        Self { events, open }
    }

    pub fn events(&self) -> impl Iterator<Item = Event> {
        self.events.try_iter().flatten()
    }

    /// Conversations that belong to open panes.
    pub fn set_open(&self, ids: Vec<AgentId>) {
        let _ = self.open.send(ids);
    }
}
