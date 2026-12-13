//! Reads Antigravity's conversation list (SQLite, opened read-only) and transcripts. Both are
//! undocumented, so anything unexpected is skipped.

use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::time::{Duration, SystemTime};

use serde::Deserialize;
use serde_json::{Map, Value};

use crate::agents::{AgentId, Event, Info, Status};
use crate::claude_live::clip;
use crate::follow::Follower;
use crate::history::SessionInfo;
use crate::launch::Kind;
use crate::models::split_effort;
use crate::time::parse_utc;
use crate::{paths, sqlite};

const HISTORY: u64 = 256 * 1024;
/// Idle conversations leave the live list after this long. There is no list of open windows.
const LINGER: Duration = Duration::from_secs(10 * 60);

/// Files of the command line tool.
pub fn dir() -> PathBuf {
    paths::home().join(".gemini").join("antigravity-cli")
}

/// Whether the user went through the first-run pages, which ask to accept the terms. LLMDesk does
/// not use the tool on its own before that.
pub fn is_set_up() -> bool {
    std::fs::read(dir().join("cache").join("onboarding.json")).is_ok_and(|json| onboarded(&json))
}

fn onboarded(json: &[u8]) -> bool {
    let state: HashMap<String, Value> = serde_json::from_slice(json).unwrap_or_default();
    state.iter().any(|(name, done)| name.ends_with("nboardingComplete") && *done == Value::Bool(true))
}

/// Files of the desktop app.
fn desktop_dir() -> PathBuf {
    paths::home().join(".gemini").join("antigravity")
}

struct Conversation {
    id: String,
    title: String,
    status: Status,
    parent: Option<String>,
    agent: Option<String>,
    cwd: PathBuf,
    modified: SystemTime,
}

fn conversations(dir: &Path, limit: usize) -> Option<Vec<Conversation>> {
    let sql = format!(
        "SELECT conversation_id, title, preview, status, not_fully_idle, parent_conversation_id, agent_name,
                workspace_uris, last_modified_time
         FROM conversation_summaries WHERE NOT killed ORDER BY last_modified_time DESC LIMIT {limit}"
    );
    let rows = sqlite::query(&dir.join("conversation_summaries.db"), &sql)?;
    let filled = |text: String| (!text.trim().is_empty()).then_some(text);
    let conversation = |row: Vec<String>| {
        let [id, title, preview, status, busy, parent, agent, folders, modified] = row.try_into().ok()?;
        Some(Conversation {
            id,
            title: clip(&filled(title).unwrap_or(preview)),
            status: status_of(&status, busy == "1"),
            parent: filled(parent),
            agent: filled(agent),
            cwd: first_folder(&folders).unwrap_or_default(),
            modified: parse_utc(&modified).unwrap_or(SystemTime::UNIX_EPOCH),
        })
    };
    Some(rows.into_iter().filter_map(conversation).collect())
}

fn status_of(status: &str, busy: bool) -> Status {
    match status {
        s if s.contains("WAITING") || s.contains("BLOCKED") => Status::Waiting(None),
        s if s.contains("RUNNING") || s.contains("BUSY") => Status::Working,
        _ if busy => Status::Working,
        _ => Status::Idle,
    }
}

/// The first entry of a list such as `["file:///d%3A/work/my%20app"]`.
fn first_folder(json: &str) -> Option<PathBuf> {
    let uri = serde_json::from_str::<Vec<String>>(json).ok()?.into_iter().next()?;
    let path = uri.strip_prefix("file://")?;
    let mut bytes = Vec::with_capacity(path.len());
    let mut rest = path.as_bytes();
    while let [first, tail @ ..] = rest {
        let escaped = tail.get(..2).and_then(|hex| u8::from_str_radix(std::str::from_utf8(hex).ok()?, 16).ok());
        (bytes, rest) = match (first, escaped) {
            (b'%', Some(byte)) => ([bytes, vec![byte]].concat(), &tail[2..]),
            _ => ([bytes, vec![*first]].concat(), tail),
        };
    }
    let path = String::from_utf8(bytes).ok()?;
    // "/d:/x" is a Windows path with a slash too many.
    let path = if path.as_bytes().get(2) == Some(&b':') { &path[1..] } else { &path[..] };
    Some(paths::normalize(path))
}

/// Past conversations the command line tool can resume, newest first.
pub fn history() -> Vec<SessionInfo> {
    let list = conversations(&dir(), 200).unwrap_or_default();
    list.into_iter()
        .filter(|c| c.parent.is_none() && !c.title.is_empty() && !c.cwd.as_os_str().is_empty())
        .map(|c| SessionInfo { kind: Kind::Antigravity, id: c.id, title: c.title, cwd: c.cwd, modified: c.modified })
        .collect()
}

pub struct AntigravityWatch {
    places: Vec<Place>,
}

struct Place {
    dir: PathBuf,
    /// Size and time of the database files at the last look.
    stamp: Vec<Option<(u64, SystemTime)>>,
    known: HashMap<AgentId, Known>,
}

struct Known {
    info: Info,
    status: Status,
    modified: SystemTime,
    follower: Follower,
    open_calls: Vec<String>,
}

impl AntigravityWatch {
    pub fn new() -> Self {
        Self::at(vec![dir(), desktop_dir()])
    }

    fn at(dirs: Vec<PathBuf>) -> Self {
        let place = |dir| Place { dir, stamp: Vec::new(), known: HashMap::new() };
        Self { places: dirs.into_iter().map(place).collect() }
    }

    /// Conversations in `open` belong to an open pane and stay listed while idle.
    pub fn poll(&mut self, open: &[AgentId], out: &mut Vec<Event>) {
        self.places.iter_mut().for_each(|place| place.poll(open, out));
    }
}

impl Place {
    fn poll(&mut self, open: &[AgentId], out: &mut Vec<Event>) {
        let stamp = |name: &str| {
            let meta = std::fs::metadata(self.dir.join(name)).ok()?;
            Some((meta.len(), meta.modified().ok()?))
        };
        let stamps = vec![stamp("conversation_summaries.db"), stamp("conversation_summaries.db-wal")];
        if stamps != self.stamp
            && let Some(list) = conversations(&self.dir, 40)
        {
            self.stamp = stamps;
            list.into_iter().rev().for_each(|conversation| self.update(conversation, open, out));
        }
        self.known.retain(|id, known| {
            let quiet = known.modified.elapsed().unwrap_or_default() > LINGER;
            let stays = open.contains(id) || !quiet;
            if !stays {
                out.push(Event::Gone(id.clone()));
            }
            stays
        });
        for (id, known) in &mut self.known {
            let calls = &mut known.open_calls;
            known.follower.read(|line| parse(line, id, calls, out));
        }
    }

    fn update(&mut self, conversation: Conversation, open: &[AgentId], out: &mut Vec<Event>) {
        let Conversation { id, title, status, parent, agent, cwd, modified } = conversation;
        let recent = modified.elapsed().unwrap_or_default() < LINGER;
        if !self.known.contains_key(&id) && !open.contains(&id) && !(recent && status != Status::Idle) {
            return;
        }
        let title = if title.is_empty() { format!("Antigravity · {}", paths::short_name(&cwd)) } else { title };
        let known = self.known.entry(id.clone()).or_insert_with(|| {
            let log = self.dir.join("brain").join(&id).join(".system_generated").join("logs").join("transcript.jsonl");
            Known {
                info: Info {
                    id: id.clone(),
                    parent,
                    kind: Kind::Antigravity,
                    title: String::new(),
                    role: agent,
                    cwd,
                    started: modified,
                },
                status: Status::Idle,
                modified,
                follower: Follower::new(log, HISTORY),
                open_calls: Vec::new(),
            }
        });
        known.modified = modified;
        if known.info.title != title {
            known.info.title = title;
            out.push(Event::Seen(known.info.clone()));
        }
        // A subagent that stops has reported back.
        let status = if status == Status::Idle && known.info.parent.is_some() { Status::Finished } else { status };
        if known.status != status {
            known.status = status.clone();
            out.push(Event::Status { id, status, at: modified });
        }
    }
}

fn parse(line: &str, id: &AgentId, open_calls: &mut Vec<String>, out: &mut Vec<Event>) {
    #[derive(Deserialize)]
    struct Record {
        step_index: u64,
        #[serde(rename = "type")]
        kind: String,
        created_at: Option<String>,
        exit_code: Option<i64>,
        model: Option<String>,
        #[serde(default)]
        input_tokens: u64,
        #[serde(default)]
        cache_read_tokens: u64,
        #[serde(default)]
        output_tokens: u64,
        #[serde(default)]
        content: String,
        #[serde(default)]
        tool_calls: Vec<Call>,
    }
    #[derive(Deserialize)]
    struct Call {
        name: String,
        #[serde(default)]
        args: Map<String, Value>,
    }

    let Ok(record) = serde_json::from_str::<Record>(line) else { return };
    let at = record.created_at.as_deref().and_then(parse_utc).unwrap_or_else(SystemTime::now);
    // Results do not say which call they belong to. The next step of any kind means the calls of
    // the previous step are done.
    let failed = record.exit_code.is_some_and(|code| code != 0);
    out.extend(open_calls.drain(..).map(|call| Event::ToolEnded { id: id.clone(), call, failed }));

    if let Some(model) = record.model {
        let tokens = record.input_tokens + record.cache_read_tokens + record.output_tokens;
        let (name, effort) = split_effort(&model);
        out.push(Event::Context { id: id.clone(), model: name.to_owned(), effort, tokens });
    }
    match record.kind.as_str() {
        "USER_INPUT" => {
            let text = record.content.split("<USER_REQUEST>").nth(1).unwrap_or(&record.content);
            let text = clip(text.split("</USER_REQUEST>").next().unwrap_or_default());
            if !text.is_empty() {
                out.push(Event::Prompt { id: id.clone(), text, at });
            }
        }
        "PLANNER_RESPONSE" if !record.content.trim().is_empty() => {
            out.push(Event::Reply {
                id: id.clone(),
                text: clip(&record.content.replace("**", "").replace('`', "")),
                at,
            });
        }
        _ => {}
    }
    for (index, call) in record.tool_calls.into_iter().enumerate() {
        // Arguments are JSON inside JSON: the text "\"Echo hi\"" with its own quotes.
        let arg = |name: &str| {
            let raw = call.args.get(name)?.as_str()?;
            Some(serde_json::from_str::<String>(raw).unwrap_or_else(|_| raw.to_owned()))
        };
        let detail = arg("toolSummary").or_else(|| arg("CommandLine")).map(|text| clip(&text)).unwrap_or_default();
        let name = format!("{}.{index}", record.step_index);
        open_calls.push(name.clone());
        let tool = call.name.replace('_', " ");
        out.push(Event::ToolStarted { id: id.clone(), call: name, tool, detail, at });
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::agents::Agents;
    use crate::testing::TempDir;

    #[test]
    fn is_not_used_before_its_setup_is_done() {
        assert!(!onboarded(br#"{"consumerOnboardingComplete": false, "onboardingComplete": false}"#));
        assert!(!onboarded(b""));
        assert!(onboarded(br#"{"consumerOnboardingComplete": true, "onboardingComplete": false}"#));
    }

    #[test]
    fn decodes_workspace_folders() {
        let folder = |json| first_folder(json).unwrap_or_default();
        if cfg!(windows) {
            assert_eq!(folder(r#"["file:///d%3A/work/my%20app"]"#), PathBuf::from(r"D:\work\my app"));
            assert_eq!(folder(r#"["file:///C:/Users/caf%C3%A9"]"#), PathBuf::from(r"C:\Users\café"));
        }
        assert_eq!(folder("[]"), PathBuf::new());
        assert_eq!(folder(r#"["vscode-remote://x"]"#), PathBuf::new());
    }

    #[cfg(windows)]
    #[test]
    fn follows_a_conversation() {
        let root = TempDir::new("agy");
        let dir = root.path().to_owned();
        let db = dir.join("conversation_summaries.db");
        sqlite::execute(
            &db,
            "CREATE TABLE conversation_summaries (conversation_id text, title text, preview text, status text,
                not_fully_idle numeric, killed numeric, parent_conversation_id text, agent_name text,
                workspace_uris text, last_modified_time datetime)",
        );
        let set = |status: &str| {
            sqlite::execute(&db, "DELETE FROM conversation_summaries");
            let row = format!(
                "INSERT INTO conversation_summaries VALUES ('c1', '', 'Say hi', '{status}', 0, 0, '', '',
                 '[\"file:///C:/work\"]', strftime('%Y-%m-%d %H:%M:%f+00:00', 'now'))"
            );
            sqlite::execute(&db, &row);
        };
        let logs = dir.join("brain/c1/.system_generated/logs");
        std::fs::create_dir_all(&logs).unwrap();
        let transcript = logs.join("transcript.jsonl");
        std::fs::write(&transcript, "").unwrap();

        let mut watch = AntigravityWatch::at(vec![dir]);
        let mut agents = Agents::default();
        let mut poll = |agents: &mut Agents, open: &[AgentId]| {
            let mut out = Vec::new();
            watch.poll(open, &mut out);
            out.into_iter().for_each(|event| drop(agents.apply(event)));
        };

        set("CASCADE_RUN_STATUS_IDLE");
        poll(&mut agents, &[]);
        assert!(agents.get("c1").is_none(), "idle conversations of others are not live");

        std::thread::sleep(Duration::from_millis(20));
        set("CASCADE_RUN_STATUS_RUNNING");
        let start = r#"{"step_index":1,"type":"PLANNER_RESPONSE","model":"gemini","input_tokens":10,"output_tokens":5,
            "tool_calls":[{"name":"run_command","args":{"CommandLine":"\"echo hi\"","toolSummary":"\"Echo hi\""}}]}"#;
        std::fs::write(&transcript, start.replace('\n', "") + "\n").unwrap();
        poll(&mut agents, &[]);
        let agent = agents.get("c1").unwrap();
        assert_eq!((agent.info.title.as_str(), agent.context_tokens), ("Say hi", 15));
        assert_eq!(agent.activity(), "run command: Echo hi");

        let mut file = std::fs::File::options().append(true).open(&transcript).unwrap();
        std::io::Write::write_all(&mut file, b"{\"step_index\":2,\"type\":\"GENERIC\",\"exit_code\":1}\n").unwrap();
        poll(&mut agents, &[]);
        assert_eq!(agents.get("c1").unwrap().activity(), "Thinking");

        std::thread::sleep(Duration::from_millis(20));
        set("CASCADE_RUN_STATUS_IDLE");
        poll(&mut agents, &["c1".into()]);
        assert_eq!(agents.get("c1").unwrap().status, Status::Idle);
    }
}
