//! Reads Claude Code's session files. They are undocumented, so anything unexpected is skipped.

use std::collections::HashMap;
use std::fs::{self, File};
use std::io::{Read, Seek, SeekFrom};
use std::path::{Path, PathBuf};
use std::time::SystemTime;

use serde::Deserialize;
use serde_json::Value;

use crate::{paths, process};

/// Transcripts reach hundreds of megabytes in total. Titles and prompts are repeated near the end,
/// so the edges of each file are enough.
const EDGE: u64 = 64 * 1024;
/// Second attempt for files whose last line alone is larger than `EDGE`.
const WIDE_EDGE: u64 = 1024 * 1024;

#[derive(Clone, Debug, PartialEq)]
pub struct SessionInfo {
    pub id: String,
    pub title: String,
    pub cwd: PathBuf,
    pub modified: SystemTime,
    /// Another running Claude Code process has this session open.
    pub open_elsewhere: bool,
}

fn config_dir() -> PathBuf {
    std::env::var_os("CLAUDE_CONFIG_DIR").map_or_else(|| paths::home().join(".claude"), PathBuf::from)
}

pub fn projects_dir() -> PathBuf {
    config_dir().join("projects")
}

fn live_dir() -> PathBuf {
    config_dir().join("sessions")
}

/// Whether a running Claude Code process has this session open.
pub fn is_open(id: &str) -> bool {
    live_sessions(&live_dir()).any(|live| live.session_id == id)
}

/// The session a Claude Code process is in now. It changes when the user clears the conversation
/// or switches to another one.
pub fn session_of(pid: u32) -> Option<String> {
    live_sessions(&live_dir()).find(|live| live.pid == pid).map(|live| live.session_id)
}

/// The transcript of a session, whichever project it belongs to.
pub fn transcript(projects: &Path, id: &str) -> Option<PathBuf> {
    let name = format!("{id}.jsonl");
    subfolders(projects).map(|dir| dir.join(&name)).find(|file| file.is_file())
}

/// Lists sessions, newest first. Remembers files that did not change, so refreshing is cheap.
#[derive(Default)]
pub struct SessionIndex {
    known: HashMap<PathBuf, (SystemTime, u64, Option<SessionInfo>)>,
}

impl SessionIndex {
    pub fn refresh(&mut self) -> Vec<SessionInfo> {
        self.refresh_from(&projects_dir(), &live_dir())
    }

    fn refresh_from(&mut self, projects: &Path, live: &Path) -> Vec<SessionInfo> {
        let mut previous = std::mem::take(&mut self.known);
        for dir in subfolders(projects) {
            for entry in fs::read_dir(&dir).into_iter().flatten().flatten() {
                let path = entry.path();
                if path.extension().is_none_or(|e| e != "jsonl") {
                    continue;
                }
                let Ok(meta) = entry.metadata() else { continue };
                let stamp = (meta.modified().unwrap_or(SystemTime::UNIX_EPOCH), meta.len());
                let info = match previous.remove(&path) {
                    Some((modified, len, info)) if (modified, len) == stamp => info,
                    _ => read_session(&path, stamp.0, stamp.1),
                };
                self.known.insert(path, (stamp.0, stamp.1, info));
            }
        }
        let open: Vec<String> = live_sessions(live).map(|live| live.session_id).collect();
        let mut sessions: Vec<SessionInfo> = self
            .known
            .values()
            .filter_map(|(.., info)| info.clone())
            .map(|info| SessionInfo { open_elsewhere: open.contains(&info.id), ..info })
            .collect();
        sessions.sort_by(|a, b| b.modified.cmp(&a.modified).then_with(|| a.id.cmp(&b.id)));
        sessions
    }
}

fn subfolders(dir: &Path) -> impl Iterator<Item = PathBuf> {
    fs::read_dir(dir).into_iter().flatten().flatten().map(|e| e.path()).filter(|p| p.is_dir())
}

fn read_session(path: &Path, modified: SystemTime, len: u64) -> Option<SessionInfo> {
    let id = path.file_stem()?.to_str()?.to_owned();
    let project = path.parent()?.file_name()?.to_str()?;
    let mut file = File::open(path).ok()?;

    let mut facts = Facts::default();
    facts.scan(&read_range(&mut file, len.saturating_sub(EDGE), EDGE)?, project);
    if len > EDGE && facts.is_incomplete() {
        facts.scan(&read_range(&mut file, len.saturating_sub(WIDE_EDGE), WIDE_EDGE)?, project);
    }
    if len > EDGE && facts.cwd.is_none() {
        facts.scan(&read_range(&mut file, 0, EDGE)?, project);
    }

    // `claude --resume` only finds a session from the folder it was started in.
    let cwd = facts.cwd?;
    let title = facts.name.or(facts.title).or(facts.prompt)?;
    Some(SessionInfo { id, title, cwd, modified, open_elsewhere: false })
}

fn read_range(file: &mut File, start: u64, len: u64) -> Option<String> {
    let mut bytes = Vec::with_capacity(len as usize);
    file.seek(SeekFrom::Start(start)).ok()?;
    file.take(len).read_to_end(&mut bytes).ok()?;
    Some(String::from_utf8_lossy(&bytes).into_owned())
}

/// What the edges of a transcript say about the session. The newest value wins.
#[derive(Default)]
struct Facts {
    name: Option<String>,
    title: Option<String>,
    prompt: Option<String>,
    cwd: Option<PathBuf>,
}

impl Facts {
    fn is_incomplete(&self) -> bool {
        self.cwd.is_none() || (self.name.is_none() && self.title.is_none() && self.prompt.is_none())
    }

    fn scan(&mut self, text: &str, project: &str) {
        // Newest first. Lines cut off at the edge of the range fail to parse and are skipped.
        for line in text.lines().rev() {
            let interesting = ["\"ai-title\"", "\"agent-name\"", "\"custom-title\"", "\"last-prompt\""];
            let wants_cwd = self.cwd.is_none() && line.contains("\"cwd\":\"");
            if !wants_cwd && !interesting.iter().any(|kind| line.contains(kind)) {
                continue;
            }
            let Ok(record) = serde_json::from_str::<Value>(line) else { continue };
            let text = |key: &str| {
                let value = record.get(key)?.as_str()?;
                let first = value.lines().map(str::trim).find(|l| !l.is_empty())?;
                Some(first.chars().take(120).collect::<String>())
            };
            match record.get("type").and_then(Value::as_str) {
                Some("agent-name") if self.name.is_none() => self.name = text("agentName"),
                Some("custom-title") if self.name.is_none() => self.name = text("customTitle"),
                Some("ai-title") if self.title.is_none() => self.title = text("aiTitle"),
                Some("last-prompt") if self.prompt.is_none() => self.prompt = text("lastPrompt"),
                _ => {}
            }
            if wants_cwd
                && let Some(cwd) = record.get("cwd").and_then(Value::as_str)
                && project_name(cwd).eq_ignore_ascii_case(project)
            {
                self.cwd = Some(paths::normalize(cwd));
            }
        }
    }
}

/// How Claude Code names a project folder: every other character becomes a dash.
fn project_name(cwd: &str) -> String {
    cwd.chars().map(|c| if c.is_ascii_alphanumeric() { c } else { '-' }).collect()
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct Live {
    pid: u32,
    session_id: String,
    proc_start: Option<String>,
}

fn live_sessions(dir: &Path) -> impl Iterator<Item = Live> {
    let files = fs::read_dir(dir).into_iter().flatten().flatten().map(|e| e.path());
    files
        .filter(|path| path.extension().is_some_and(|e| e == "json"))
        .filter_map(|path| serde_json::from_slice::<Live>(&fs::read(path).ok()?).ok())
        // Files of crashed processes stay behind, and Windows reuses process ids.
        .filter(|live| process::is_running(live.pid, live.proc_start.as_deref().and_then(|s| s.parse().ok())))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::testing::TempDir;

    const CWD: &str = if cfg!(windows) { r"d:\work\my app" } else { "/projects/my app" };

    fn project(root: &TempDir) -> PathBuf {
        let dir = root.path().join("projects").join(project_name(CWD));
        fs::create_dir_all(&dir).unwrap();
        dir
    }

    fn line(value: Value) -> String {
        format!("{value}\n")
    }

    fn list(root: &TempDir) -> Vec<SessionInfo> {
        SessionIndex::default().refresh_from(&root.path().join("projects"), &root.path().join("sessions"))
    }

    #[test]
    fn reads_title_and_folder_from_a_large_transcript() {
        let root = TempDir::new("index");
        let mut text = line(serde_json::json!({"type": "user", "cwd": CWD}));
        text.push_str(&line(serde_json::json!({"type": "assistant", "x": "y".repeat(300_000)})));
        text.push_str(&line(serde_json::json!({"type": "ai-title", "aiTitle": "Old title"})));
        text.push_str(&line(serde_json::json!({"type": "ai-title", "aiTitle": "New title"})));
        fs::write(project(&root).join("abc.jsonl"), text).unwrap();

        let sessions = list(&root);
        assert_eq!(sessions.len(), 1);
        assert_eq!((sessions[0].id.as_str(), sessions[0].title.as_str()), ("abc", "New title"));
        assert_eq!(sessions[0].cwd, paths::normalize(CWD));
    }

    #[test]
    fn ignores_folders_the_session_only_visited() {
        let root = TempDir::new("visited");
        let mut text = line(serde_json::json!({"type": "user", "cwd": CWD}));
        text.push_str(&line(serde_json::json!({"type": "last-prompt", "lastPrompt": "\n  fix it\nplease"})));
        text.push_str(&line(serde_json::json!({"type": "user", "cwd": "/somewhere/else"})));
        fs::write(project(&root).join("abc.jsonl"), text).unwrap();

        let sessions = list(&root);
        assert_eq!(sessions[0].cwd, paths::normalize(CWD));
        assert_eq!(sessions[0].title, "fix it");
    }

    #[test]
    fn skips_broken_and_empty_transcripts() {
        let root = TempDir::new("broken");
        let dir = project(&root);
        fs::write(dir.join("a.jsonl"), "not json\n{\"type\":").unwrap();
        fs::write(dir.join("b.jsonl"), "").unwrap();
        assert!(list(&root).is_empty());
        assert!(SessionIndex::default().refresh_from(Path::new("missing"), Path::new("missing")).is_empty());
    }

    #[cfg(windows)]
    #[test]
    fn knows_which_sessions_are_open_elsewhere() {
        let root = TempDir::new("live");
        let dir = root.path().join("sessions");
        fs::create_dir_all(&dir).unwrap();
        let me = std::process::id();
        let write = |name: &str, body: Value| fs::write(dir.join(name), body.to_string()).unwrap();
        write("1.json", serde_json::json!({"pid": me, "sessionId": "running"}));
        write("2.json", serde_json::json!({"pid": me, "sessionId": "reused-pid", "procStart": "1"}));
        write("3.key", serde_json::json!({"pid": me, "sessionId": "not-a-session-file"}));
        assert_eq!(live_sessions(&dir).map(|live| live.session_id).collect::<Vec<_>>(), ["running"]);
    }
}
