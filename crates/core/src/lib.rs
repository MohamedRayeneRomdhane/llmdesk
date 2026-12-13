//! Everything about sessions, settings and launching that does not need a user interface.

pub mod agents;
mod antigravity;
pub mod claude;
mod claude_live;
mod follow;
pub mod history;
pub mod launch;
pub mod paths;
mod process;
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
