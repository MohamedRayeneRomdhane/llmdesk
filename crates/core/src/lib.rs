//! Everything about sessions, settings and launching that does not need a user interface.

pub mod agents;
mod antigravity;
pub mod changes;
pub mod chat;
pub mod claude;
mod claude_live;
pub mod copies;
pub mod files;
mod follow;
pub mod hardware;
pub mod history;
pub mod launch;
pub mod mcp;
pub mod models;
pub mod ollama;
pub mod organize;
pub mod paths;
mod process;
pub mod releases;
pub mod schedule;
pub mod search;
pub mod skills;
pub mod spending;
mod sqlite;
pub mod store;
pub mod time;
pub mod usage;
pub mod watch;

#[cfg(test)]
mod testing {
    use std::path::{Path, PathBuf};

    /// A folder that is removed again when the test ends.
    pub struct TempDir(PathBuf);

    impl TempDir {
        pub fn new(name: &str) -> Self {
            let dir = std::env::temp_dir().join(format!("llmdesk-test-{}-{name}", std::process::id()));
            let _ = std::fs::remove_dir_all(&dir);
            std::fs::create_dir_all(&dir).unwrap();
            Self(dir)
        }

        pub fn path(&self) -> &Path {
            &self.0
        }
    }

    impl Drop for TempDir {
        fn drop(&mut self) {
            let _ = std::fs::remove_dir_all(&self.0);
        }
    }
}
