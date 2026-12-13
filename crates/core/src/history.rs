//! Past sessions of all agents that can be resumed.

use std::path::PathBuf;
use std::time::SystemTime;

use crate::launch::Kind;
use crate::{antigravity, claude};

#[derive(Clone, Debug, PartialEq)]
pub struct SessionInfo {
    pub kind: Kind,
    pub id: String,
    pub title: String,
    pub cwd: PathBuf,
    pub modified: SystemTime,
}

/// Lists sessions, newest first. Keep it between refreshes: unchanged files are not read again.
#[derive(Default)]
pub struct History {
    claude: claude::SessionIndex,
}

impl History {
    pub fn refresh(&mut self) -> Vec<SessionInfo> {
        let mut sessions = self.claude.refresh();
        sessions.extend(antigravity::history());
        sessions.sort_by(|a, b| b.modified.cmp(&a.modified).then_with(|| a.id.cmp(&b.id)));
        sessions
    }
}
