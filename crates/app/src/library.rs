//! Past sessions and installed programs, read from disk on a background thread.

use std::path::{Path, PathBuf};
use std::sync::mpsc;
use std::time::SystemTime;

use egui::Context;
use llmdesk_core::claude::{SessionIndex, SessionInfo};
use llmdesk_core::launch::Kind;

type Loaded = (SessionIndex, Vec<SessionInfo>, Vec<Kind>);

pub struct Library {
    /// Newest first.
    pub sessions: Vec<SessionInfo>,
    pub kinds: Vec<Kind>,
    pub loaded: bool,
    index: Option<SessionIndex>,
    pending: Option<mpsc::Receiver<Loaded>>,
}

impl Library {
    pub fn new() -> Self {
        Self {
            sessions: Vec::new(),
            kinds: Kind::ALL.to_vec(),
            loaded: false,
            index: Some(SessionIndex::default()),
            pending: None,
        }
    }

    pub fn refresh(&mut self, ctx: &Context) {
        // One refresh at a time: the index is away while its thread works.
        let Some(mut index) = self.index.take() else { return };
        let (tx, pending) = mpsc::channel();
        let ctx = ctx.clone();
        std::thread::spawn(move || {
            let sessions = index.refresh();
            let kinds = Kind::ALL.into_iter().filter(|kind| kind.program().is_some()).collect();
            let _ = tx.send((index, sessions, kinds));
            ctx.request_repaint();
        });
        self.pending = Some(pending);
    }

    pub fn poll(&mut self) {
        let Some(pending) = &self.pending else { return };
        match pending.try_recv() {
            Ok((index, sessions, kinds)) => {
                (self.index, self.sessions, self.kinds) = (Some(index), sessions, kinds);
                self.loaded = true;
                self.pending = None;
            }
            Err(mpsc::TryRecvError::Empty) => {}
            Err(mpsc::TryRecvError::Disconnected) => {
                // The thread panicked. Start over on the next refresh instead of staying stuck.
                self.index = Some(SessionIndex::default());
                self.pending = None;
            }
        }
    }

    /// Folders worth offering: recently used in LLMDesk, then those with past sessions.
    pub fn folders(&self, recent: &[PathBuf]) -> Vec<PathBuf> {
        let mut folders: Vec<PathBuf> = Vec::new();
        for folder in recent.iter().chain(self.sessions.iter().map(|s| &s.cwd)) {
            let same = |other: &PathBuf| same_folder(other, folder);
            if !folders.iter().any(same) && folder.is_dir() {
                folders.push(folder.clone());
            }
        }
        folders
    }
}

/// Windows paths differ only in spelling when their case differs.
pub fn same_folder(a: &Path, b: &Path) -> bool {
    if cfg!(windows) { a.as_os_str().eq_ignore_ascii_case(b.as_os_str()) } else { a == b }
}

/// "now", "5m", "3h", "2d", "4w".
pub fn age(time: SystemTime) -> String {
    let minutes = time.elapsed().unwrap_or_default().as_secs() / 60;
    match minutes {
        0 => "now".into(),
        1..60 => format!("{minutes}m"),
        60..1440 => format!("{}h", minutes / 60),
        1440..20160 => format!("{}d", minutes / 1440),
        _ => format!("{}w", minutes / 10080),
    }
}

#[cfg(test)]
mod tests {
    use std::time::Duration;

    use super::*;

    #[test]
    fn ages_are_short() {
        let ago = |minutes: u64| age(SystemTime::now() - Duration::from_secs(minutes * 60 + 1));
        assert_eq!([ago(0), ago(59), ago(60), ago(1440 * 3), ago(1440 * 21)], ["now", "59m", "1h", "3d", "3w"]);
        assert_eq!(age(SystemTime::now() + Duration::from_secs(900)), "now");
    }
}
