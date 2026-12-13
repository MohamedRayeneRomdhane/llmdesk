use std::path::{Path, PathBuf};
use std::time::Duration;

use serde::{Deserialize, Serialize};

use crate::history::SessionInfo;
use crate::{claude, paths};

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum Kind {
    Claude,
    Antigravity,
    /// Models on this computer. Only in conversations, not in a terminal.
    Ollama,
    PowerShell,
    GitBash,
    Cmd,
    Wsl,
    /// Not a program: a file to read or edit.
    File,
}

impl Kind {
    pub const SHELLS: [Self; 4] = [Self::PowerShell, Self::GitBash, Self::Cmd, Self::Wsl];

    pub fn label(self) -> &'static str {
        match self {
            Self::Claude => "Claude Code",
            Self::Antigravity => "Antigravity",
            Self::Ollama => "Local model",
            Self::PowerShell => "PowerShell",
            Self::GitBash => "Git Bash",
            Self::Cmd => "Command Prompt",
            Self::Wsl => "WSL",
            Self::File => "File",
        }
    }

    /// Agents do work that closing the pane would interrupt.
    pub fn is_agent(self) -> bool {
        matches!(self, Self::Claude | Self::Antigravity | Self::Ollama)
    }

    pub fn program(self) -> Option<PathBuf> {
        match self {
            Self::Claude => paths::find_program("claude"),
            Self::Antigravity => paths::find_program("agy"),
            Self::Ollama | Self::File => None,
            Self::PowerShell => paths::find_program("pwsh").or_else(|| paths::find_program("powershell")),
            Self::GitBash => git_bash(),
            Self::Cmd => paths::find_program("cmd"),
            Self::Wsl => paths::find_program("wsl"),
        }
    }
}

/// `bash` on PATH is usually the WSL launcher, so look next to Git instead.
fn git_bash() -> Option<PathBuf> {
    let git = paths::find_program("git")?;
    git.ancestors().map(|dir| dir.join("bin").join("bash.exe")).find(|bash| bash.is_file())
}

/// What a pane runs. Saved with the workspace, so a restart can bring the pane back.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Launch {
    pub kind: Kind,
    pub cwd: PathBuf,
    /// Claude's session id, chosen by LLMDesk for new sessions, or Antigravity's conversation id,
    /// known only after the first message.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub session: Option<String>,
    /// Continue as a copy, leaving the original untouched. Used once, then cleared.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub fork_of: Option<String>,
    /// Set once the pane has run, so the next start continues instead of beginning again.
    #[serde(default)]
    pub started: bool,
    /// Show this conversation instead of a terminal.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub chat: Option<String>,
    /// Show this file instead.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub file: Option<PathBuf>,
}

pub struct Command {
    pub program: String,
    pub args: Vec<String>,
}

impl Launch {
    pub fn new(kind: Kind, cwd: impl Into<PathBuf>) -> Self {
        let session = (kind == Kind::Claude).then(new_uuid);
        Self { kind, cwd: cwd.into(), session, fork_of: None, started: false, chat: None, file: None }
    }

    pub fn resume(session: &SessionInfo) -> Self {
        let session_id = Some(session.id.clone());
        Self {
            kind: session.kind,
            cwd: session.cwd.clone(),
            session: session_id,
            fork_of: None,
            started: true,
            chat: None,
            file: None,
        }
    }

    pub fn chat(id: &str, kind: Kind, cwd: &Path) -> Self {
        Self { chat: Some(id.to_owned()), session: None, ..Self::new(kind, cwd) }
    }

    /// `cwd` is the project it was opened from.
    pub fn file(path: &Path, cwd: &Path) -> Self {
        Self { file: Some(path.to_owned()), ..Self::new(Kind::File, cwd) }
    }

    /// An earlier session, in a terminal.
    pub fn continued(kind: Kind, session: &str, cwd: &Path) -> Self {
        Self { session: Some(session.to_owned()), started: true, ..Self::new(kind, cwd) }
    }

    /// Only Claude Code can continue in a copy.
    pub fn fork(id: &str, cwd: &Path) -> Self {
        Self { fork_of: Some(id.to_owned()), ..Self::new(Kind::Claude, cwd) }
    }

    pub fn command(&self) -> Result<Command, String> {
        let program =
            self.kind.program().ok_or_else(|| format!("{} was not found on this computer.", self.kind.label()))?;
        if !self.cwd.is_dir() {
            return Err(format!("The folder {} does not exist any more.", self.cwd.display()));
        }
        if self.kind == Kind::Claude && self.session.as_deref().is_some_and(stays_open) {
            return Err("This session is open in another window. Close it there, then start it again here.".into());
        }
        // Claude only writes a transcript after the first message. Without one there is nothing to resume.
        let has_transcript = |id: &str| claude::transcript(&claude::projects_dir(), id).is_some();
        Ok(wrap_script(&program, self.args(has_transcript)))
    }

    fn args(&self, has_transcript: impl Fn(&str) -> bool) -> Vec<String> {
        let args = |list: &[&str]| list.iter().map(|s| s.to_string()).collect();
        match (self.kind, &self.session, &self.fork_of) {
            (Kind::Claude, Some(id), _) if has_transcript(id) => args(&["--resume", id]),
            (Kind::Claude, Some(id), Some(original)) => {
                args(&["--resume", original, "--fork-session", "--session-id", id])
            }
            (Kind::Claude, Some(id), None) => args(&["--session-id", id]),
            (Kind::Antigravity, Some(id), _) => args(&["--conversation", id]),
            (Kind::Antigravity, ..) if self.started => args(&["--continue"]),
            (Kind::PowerShell, ..) => args(&["-NoLogo"]),
            (Kind::GitBash, ..) => args(&["--login", "-i"]),
            _ => Vec::new(),
        }
    }
}

/// Whether a session is in use. Waits a little, because after a quick restart its old process may
/// still be shutting down.
fn stays_open(id: &str) -> bool {
    (0..15).all(|attempt| {
        if attempt > 0 {
            std::thread::sleep(Duration::from_millis(200));
        }
        claude::is_open(id)
    })
}

/// Windows cannot start `.cmd` shims directly, which is how npm installs command line tools.
fn wrap_script(program: &Path, args: Vec<String>) -> Command {
    let program = program.to_string_lossy().into_owned();
    if paths::is_script(Path::new(&program)) {
        let args = ["/d".into(), "/c".into(), program].into_iter().chain(args).collect();
        Command { program: "cmd.exe".into(), args }
    } else {
        Command { program, args }
    }
}

pub(crate) fn new_uuid() -> String {
    let mut bytes = [0u8; 16];
    getrandom::fill(&mut bytes).expect("the operating system provides random numbers");
    // Version 4, variant 1.
    bytes[6] = bytes[6] & 0x0f | 0x40;
    bytes[8] = bytes[8] & 0x3f | 0x80;
    let hex: String = bytes.iter().map(|b| format!("{b:02x}")).collect();
    [&hex[..8], &hex[8..12], &hex[12..16], &hex[16..20], &hex[20..]].join("-")
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn new_sessions_pick_their_id_and_resume_once_written() {
        let launch = Launch::new(Kind::Claude, ".");
        let id = launch.session.clone().unwrap();
        assert_eq!(launch.args(|_| false), ["--session-id", &id]);
        assert_eq!(launch.args(|_| true), ["--resume", &id]);
    }

    #[test]
    fn a_fork_copies_once_then_resumes_the_copy() {
        let launch = Launch { fork_of: Some("original".into()), ..Launch::new(Kind::Claude, ".") };
        let id = launch.session.clone().unwrap();
        assert_eq!(launch.args(|_| false), ["--resume", "original", "--fork-session", "--session-id", &id]);
        assert_eq!(launch.args(|asked| asked == id), ["--resume", &id]);
    }

    #[test]
    fn antigravity_continues_only_after_a_first_run() {
        let mut launch = Launch::new(Kind::Antigravity, ".");
        assert!(launch.args(|_| false).is_empty());
        launch.started = true;
        assert_eq!(launch.args(|_| false), ["--continue"]);
        launch.session = Some("known".into());
        assert_eq!(launch.args(|_| false), ["--conversation", "known"]);
    }

    #[test]
    fn uuids_are_version_four_and_unique() {
        let id = new_uuid();
        assert_eq!((id.len(), &id[14..15]), (36, "4"));
        assert!("89ab".contains(&id[19..20]));
        assert_ne!(id, new_uuid());
    }

    #[test]
    fn script_shims_run_through_cmd() {
        let command = wrap_script(Path::new("C:/npm/claude.cmd"), vec!["--resume".into(), "x".into()]);
        assert_eq!(command.program, "cmd.exe");
        assert_eq!(command.args, ["/d", "/c", "C:/npm/claude.cmd", "--resume", "x"]);
    }
}
