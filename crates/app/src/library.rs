//! Past sessions and installed programs, read from disk on a background thread.

use std::path::PathBuf;
use std::sync::mpsc;
use std::time::SystemTime;

use egui::Context;
use llmdesk_core::history::{History, SessionInfo};
use llmdesk_core::launch::Kind;
use llmdesk_core::paths::{self, same_folder};

type Loaded = (History, Vec<SessionInfo>, Vec<Kind>, Vec<Kind>);

pub struct Library {
    /// Newest first.
    pub sessions: Vec<SessionInfo>,
    /// Installed shells.
    pub kinds: Vec<Kind>,
    /// Installed assistants.
    pub assistants: Vec<Kind>,
    pub loaded: bool,
    index: Option<History>,
    pending: Option<mpsc::Receiver<Loaded>>,
}

impl Library {
    pub fn new() -> Self {
        Self {
            sessions: Vec::new(),
            kinds: Kind::SHELLS.to_vec(),
            assistants: Vec::new(),
            loaded: false,
            index: Some(History::default()),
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
            let kinds = Kind::SHELLS.into_iter().filter(|kind| kind.program().is_some()).collect();
            let found = |kind: &Kind| match kind {
                // Its server can run on another computer, so the program alone does not decide.
                Kind::Ollama => paths::find_program("ollama").is_some() || std::env::var_os("OLLAMA_HOST").is_some(),
                kind => kind.program().is_some(),
            };
            let assistants = [Kind::Claude, Kind::Antigravity, Kind::Ollama].into_iter().filter(found).collect();
            let _ = tx.send((index, sessions, kinds, assistants));
            ctx.request_repaint();
        });
        self.pending = Some(pending);
    }

    /// Returns whether there is a new list.
    pub fn poll(&mut self) -> bool {
        let Some(pending) = &self.pending else { return false };
        match pending.try_recv() {
            Ok((index, sessions, kinds, assistants)) => {
                (self.index, self.sessions, self.kinds) = (Some(index), sessions, kinds);
                self.assistants = assistants;
                self.loaded = true;
                self.pending = None;
                return true;
            }
            Err(mpsc::TryRecvError::Empty) => {}
            Err(mpsc::TryRecvError::Disconnected) => {
                // The thread panicked. Start over on the next refresh instead of staying stuck.
                self.index = Some(History::default());
                self.pending = None;
            }
        }
        false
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
