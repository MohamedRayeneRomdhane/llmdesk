//! Turns Claude Code's status files and transcripts into events, for every session on this
//! computer, whether LLMDesk started it or not.

use std::collections::HashMap;
use std::fs;
use std::path::{Path, PathBuf};
use std::time::{Duration, SystemTime};

use serde::Deserialize;
use serde_json::{Map, Value};

use crate::agents::{AgentId, Event, Info, Status};
use crate::claude::{self, Live};
use crate::follow::Follower;
use crate::launch::Kind;
use crate::models::Effort;
use crate::paths;
use crate::time::parse_utc;

/// How much of a transcript to read when it is older than our interest in it. New ones are read
/// from the start: Claude Code puts hundreds of kilobytes of context right after the first prompt.
const HISTORY: u64 = 256 * 1024;
const SUBAGENT_HISTORY: u64 = 64 * 1024;
/// Finished subagents to list when a session is first seen. Long sessions have hundreds.
const OLD_SUBAGENTS: usize = 20;

pub struct ClaudeWatch {
    projects: PathBuf,
    live: PathBuf,
    /// Sessions in this folder are LLMDesk's own usage checks.
    ignore: PathBuf,
    sessions: HashMap<String, Session>,
}

struct Session {
    info: Info,
    status: Status,
    process_started: SystemTime,
    transcript: Option<(Follower, PathBuf)>,
    /// The transcript did not exist yet when the session was first seen.
    new: bool,
    subagents: HashMap<String, Subagent>,
    folder_stamp: Option<SystemTime>,
    /// Which agent made a call, to find the parent of nested subagents.
    callers: HashMap<String, AgentId>,
}

struct Subagent {
    id: AgentId,
    finished: bool,
    meta_stamp: Option<SystemTime>,
    follower: Follower,
}

impl ClaudeWatch {
    pub fn new(ignore: PathBuf) -> Self {
        Self::at(claude::projects_dir(), claude::live_dir(), ignore)
    }

    fn at(projects: PathBuf, live: PathBuf, ignore: PathBuf) -> Self {
        Self { projects, live, ignore, sessions: HashMap::new() }
    }

    pub fn poll(&mut self, out: &mut Vec<Event>) {
        let own = |live: &Live| live.cwd.as_deref().is_some_and(|cwd| Path::new(cwd) == self.ignore);
        let live: Vec<Live> = claude::live_sessions(&self.live).filter(|live| !own(live)).collect();
        self.sessions.retain(|id, _| {
            let stays = live.iter().any(|live| live.session_id == *id);
            if !stays {
                out.push(Event::Gone(id.clone()));
            }
            stays
        });
        for live in live {
            let session = self.sessions.entry(live.session_id.clone()).or_insert_with(|| Session::new(&live));
            session.update(&live, out);
            session.follow(&self.projects, out);
        }
    }
}

impl Session {
    fn new(live: &Live) -> Self {
        let started = SystemTime::UNIX_EPOCH + Duration::from_millis(live.started_at.unwrap_or_default());
        Self {
            info: Info {
                id: live.session_id.clone(),
                parent: None,
                kind: Kind::Claude,
                // Filled in by the first update, which also announces the session.
                title: String::new(),
                role: None,
                cwd: PathBuf::new(),
                started,
            },
            status: Status::Idle,
            process_started: started,
            transcript: None,
            new: false,
            subagents: HashMap::new(),
            folder_stamp: None,
            callers: HashMap::new(),
        }
    }

    fn update(&mut self, live: &Live, out: &mut Vec<Event>) {
        let cwd = paths::normalize(live.cwd.as_deref().unwrap_or_default());
        // "folder-36" is a placeholder until Claude Code has named the session.
        let named = live.name.as_deref().filter(|_| live.name_source.as_deref() != Some("derived"));
        let title = named.map_or_else(|| format!("Claude Code · {}", paths::short_name(&cwd)), clip);
        if (&title, &cwd) != (&self.info.title, &self.info.cwd) {
            (self.info.title, self.info.cwd) = (title, cwd);
            out.push(Event::Seen(self.info.clone()));
        }
        let status = match live.status.as_deref() {
            None | Some("idle") => Status::Idle,
            Some("waiting") => Status::Waiting(live.waiting_for.clone()),
            Some(_) => Status::Working,
        };
        if status != self.status {
            self.status = status.clone();
            let at = live.status_updated_at.map(|ms| SystemTime::UNIX_EPOCH + Duration::from_millis(ms));
            out.push(Event::Status { id: self.info.id.clone(), status, at: at.unwrap_or_else(SystemTime::now) });
        }
    }

    fn follow(&mut self, projects: &Path, out: &mut Vec<Event>) {
        if self.transcript.is_none() {
            // Written only after the first message.
            let Some(path) = claude::transcript(projects, &self.info.id) else {
                self.new = true;
                return;
            };
            let folder = path.with_extension("").join("subagents");
            self.transcript = Some((Follower::new(path, if self.new { u64::MAX } else { HISTORY }), folder));
        }
        let Some((follower, folder)) = &mut self.transcript else { return };
        read(follower, &self.info.id, &mut self.callers, out);

        let stamp = modified(folder);
        if stamp != self.folder_stamp {
            let first_look = self.folder_stamp.is_none();
            self.folder_stamp = stamp;
            let folder = folder.clone();
            self.find_subagents(&folder, first_look, out);
        }
        let folder = &self.transcript.as_ref().expect("set above").1;
        for (name, subagent) in self.subagents.iter_mut().filter(|(_, subagent)| !subagent.finished) {
            read(&mut subagent.follower, &subagent.id, &mut self.callers, out);
            let path = folder.join(format!("{name}.meta.json"));
            let stamp = modified(&path);
            if stamp != subagent.meta_stamp {
                subagent.meta_stamp = stamp;
                if Meta::read(&path).is_some_and(|meta| meta.finished) {
                    subagent.finished = true;
                    let at = stamp.unwrap_or_else(SystemTime::now);
                    out.push(Event::Status { id: subagent.id.clone(), status: Status::Finished, at });
                }
            }
        }
    }

    fn find_subagents(&mut self, folder: &Path, first_look: bool, out: &mut Vec<Event>) {
        let mut found: Vec<(String, SystemTime, SystemTime, Meta)> = fs::read_dir(folder)
            .into_iter()
            .flatten()
            .flatten()
            .filter_map(|entry| {
                let file = entry.file_name().into_string().ok()?;
                let name = file.strip_suffix(".meta.json")?.to_owned();
                if self.subagents.contains_key(&name) {
                    return None;
                }
                let file = entry.metadata().ok()?;
                let written = modified(&folder.join(format!("{name}.jsonl"))).or(file.modified().ok())?;
                Some((name, file.created().unwrap_or(written), written, Meta::read(&entry.path())?))
            })
            .collect();
        // Parents first, so nested ones find them.
        found.sort_by_key(|(_, created, ..)| *created);
        if first_look {
            // Claude Code marks subagents as finished. One without the mark that was last active
            // before this process started was cut off with an earlier one.
            for (_, _, written, meta) in &mut found {
                meta.finished |= *written < self.process_started;
            }
            let old = found.iter().filter(|(.., meta)| meta.finished).count().saturating_sub(OLD_SUBAGENTS);
            let mut skipped = 0;
            found.retain(|(.., meta)| {
                let skip = meta.finished && skipped < old;
                skipped += skip as usize;
                !skip
            });
        }
        for (name, created, written, meta) in found {
            let caller = meta.tool_use_id.as_ref().and_then(|call| self.callers.get(call));
            let parent = caller.filter(|_| meta.spawn_depth > 1).unwrap_or(&self.info.id).clone();
            let id = format!("{}/{name}", self.info.id);
            out.push(Event::Seen(Info {
                id: id.clone(),
                parent: Some(parent),
                kind: Kind::Claude,
                title: meta.description.as_deref().map_or_else(|| meta.agent_type.clone(), clip),
                role: Some(meta.agent_type),
                cwd: self.info.cwd.clone(),
                started: created,
            }));
            out.push(Event::Status { id: id.clone(), status: Status::Working, at: created });
            let history = if first_look { SUBAGENT_HISTORY } else { u64::MAX };
            let mut follower = Follower::new(folder.join(format!("{name}.jsonl")), history);
            read(&mut follower, &id, &mut self.callers, out);
            if meta.finished {
                out.push(Event::Status { id: id.clone(), status: Status::Finished, at: written });
            }
            self.subagents.insert(name, Subagent { id, finished: meta.finished, meta_stamp: None, follower });
        }
    }
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct Meta {
    agent_type: String,
    description: Option<String>,
    tool_use_id: Option<String>,
    #[serde(default)]
    spawn_depth: u32,
    #[serde(default)]
    finished: bool,
}

impl Meta {
    fn read(path: &Path) -> Option<Self> {
        serde_json::from_slice(&fs::read(path).ok()?).ok()
    }
}

fn modified(path: &Path) -> Option<SystemTime> {
    fs::metadata(path).and_then(|meta| meta.modified()).ok()
}

fn read(follower: &mut Follower, id: &AgentId, callers: &mut HashMap<String, AgentId>, out: &mut Vec<Event>) {
    follower.read(|line| {
        // Most records are bookkeeping, and some are large. Parse only what is used.
        if line.contains(r#""type":"assistant""#) || line.contains(r#""type":"user""#) {
            let first = out.len();
            parse(line, id, out);
            for event in &out[first..] {
                if let Event::ToolStarted { call, tool, .. } = event
                    && matches!(tool.as_str(), "Agent" | "Task")
                {
                    callers.insert(call.clone(), id.clone());
                }
            }
        }
    });
}

fn parse(line: &str, id: &AgentId, out: &mut Vec<Event>) {
    #[derive(Deserialize)]
    #[serde(rename_all = "camelCase")]
    struct Record {
        #[serde(rename = "type")]
        kind: String,
        timestamp: Option<String>,
        #[serde(default)]
        is_meta: bool,
        effort: Option<String>,
        message: Option<Message>,
    }
    #[derive(Deserialize)]
    struct Message {
        model: Option<String>,
        usage: Option<Tokens>,
        content: Value,
    }
    #[derive(Deserialize)]
    struct Tokens {
        #[serde(default)]
        input_tokens: u64,
        #[serde(default)]
        cache_creation_input_tokens: u64,
        #[serde(default)]
        cache_read_input_tokens: u64,
        #[serde(default)]
        output_tokens: u64,
    }

    let Ok(record) = serde_json::from_str::<Record>(line) else { return };
    let Some(message) = record.message else { return };
    let at = record.timestamp.as_deref().and_then(parse_utc).unwrap_or_else(SystemTime::now);
    let id = || id.clone();
    let assistant = record.kind == "assistant";

    if let (true, Some(model), Some(t)) = (assistant, message.model, message.usage)
        && model != "<synthetic>"
    {
        let tokens = t.input_tokens + t.cache_creation_input_tokens + t.cache_read_input_tokens + t.output_tokens;
        let effort = record.effort.as_deref().and_then(Effort::parse);
        out.push(Event::Context { id: id(), model, effort, tokens });
    }
    let text = |text: &str| if assistant { reply(id(), text, at) } else { prompt(id(), text, at) };
    match message.content {
        Value::String(content) if !record.is_meta => out.extend(text(&content)),
        Value::Array(blocks) => {
            for block in blocks {
                let field = |name: &str| block.get(name).and_then(Value::as_str).unwrap_or_default();
                match field("type") {
                    "text" if !record.is_meta => out.extend(text(field("text"))),
                    "tool_use" => {
                        let empty = Map::new();
                        let input = block.get("input").and_then(Value::as_object).unwrap_or(&empty);
                        started(id(), field("id"), field("name"), input, at, out);
                    }
                    "tool_result" => {
                        let failed = block.get("is_error").and_then(Value::as_bool).unwrap_or(false);
                        out.push(Event::ToolEnded { id: id(), call: field("tool_use_id").into(), failed });
                    }
                    _ => {}
                }
            }
        }
        _ => {}
    }
}

fn started(id: AgentId, call: &str, tool: &str, input: &Map<String, Value>, at: SystemTime, out: &mut Vec<Event>) {
    let field = |name: &str| input.get(name).and_then(Value::as_str);
    match tool {
        "SendMessage" => {
            let text = field("summary").or_else(|| field("message")).unwrap_or_default();
            let to = field("to").or_else(|| field("recipient")).unwrap_or("another agent").to_owned();
            out.push(Event::Message { from: id.clone(), to, text: clip(text), at });
        }
        // How a subagent hands its result to the agent that started it.
        "SubagentHandback" => {
            out.push(Event::Message { from: id.clone(), to: "parent".into(), text: "Reported back".into(), at });
        }
        _ => {}
    }
    let keys = ["description", "file_path", "notebook_path", "path", "command", "pattern", "query", "url", "skill"];
    let detail = keys.iter().find_map(|key| {
        let value = field(key)?;
        Some(if key.ends_with("path") { paths::short_name(Path::new(value)) } else { clip(value) })
    });
    let detail = detail.unwrap_or_default();
    // "mcp__server__tool" reads better as "server tool".
    let tool = tool.strip_prefix("mcp__").map_or_else(|| tool.to_owned(), |name| name.replace("__", " "));
    out.push(Event::ToolStarted { id, call: call.into(), tool, detail, at });
}

fn prompt(id: AgentId, text: &str, at: SystemTime) -> Option<Event> {
    // Claude Code adds its own notes to the conversation in tags or brackets.
    let own = text.trim_start();
    let typed = !own.is_empty() && !own.starts_with('<') && !own.starts_with("[Request interrupted");
    typed.then(|| Event::Prompt { id, text: clip(own), at })
}

fn reply(id: AgentId, text: &str, at: SystemTime) -> Option<Event> {
    (!text.trim().is_empty()).then(|| Event::Reply { id, text: clip(&text.replace("**", "").replace('`', "")), at })
}

/// The first line with text, at a length that fits a list.
pub fn clip(text: &str) -> String {
    let line = text.lines().map(str::trim).find(|line| !line.is_empty()).unwrap_or_default();
    line.trim_start_matches('#').trim_start().chars().take(200).collect()
}

#[cfg(test)]
mod tests {
    use serde_json::json;

    use super::*;
    use crate::agents::Agents;
    use crate::testing::TempDir;

    fn parsed(record: Value) -> Vec<Event> {
        let mut out = Vec::new();
        parse(&record.to_string(), &"s".to_owned(), &mut out);
        out
    }

    #[test]
    fn tool_calls_name_what_they_touch() {
        let call = |name: &str, input: Value| {
            let block = json!({"type": "tool_use", "id": "t", "name": name, "input": input});
            let events = parsed(json!({"type": "assistant", "message": {"content": [block]}}));
            match events.last() {
                Some(Event::ToolStarted { tool, detail, .. }) => format!("{tool}|{detail}"),
                other => panic!("{other:?}"),
            }
        };
        let path = if cfg!(windows) { r"D:\x\app.rs" } else { "/x/app.rs" };
        assert_eq!(call("Edit", json!({"file_path": path, "old_string": "a"})), "Edit|app.rs");
        assert_eq!(call("Bash", json!({"command": "ls\npwd", "description": "List files"})), "Bash|List files");
        assert_eq!(call("Bash", json!({"command": "\nls\npwd"})), "Bash|ls");
        assert_eq!(call("mcp__docs__search", json!({"query": "egui"})), "docs search|egui");
        assert_eq!(call("Odd", json!({"n": 1})), "Odd|");
    }

    #[test]
    fn only_typed_text_counts_as_a_prompt() {
        let user = |content: Value, meta: bool| {
            parsed(json!({"type": "user", "isMeta": meta, "message": {"content": content}})).len()
        };
        assert_eq!(user(json!("fix it"), false), 1);
        assert_eq!(user(json!([{"type": "text", "text": "fix it"}]), false), 1);
        assert_eq!(user(json!("<task-notification>done"), false), 0);
        assert_eq!(user(json!("a skill's instructions"), true), 0);
    }

    #[test]
    fn counts_the_whole_conversation_as_context() {
        let usage = json!({"input_tokens": 2, "cache_read_input_tokens": 100, "output_tokens": 8});
        let events = parsed(
            json!({"type": "assistant", "effort": "xhigh", "message": {"model": "m", "usage": usage, "content": []}}),
        );
        assert_eq!(
            events,
            [Event::Context { id: "s".into(), model: "m".into(), effort: Some(Effort::XHigh), tokens: 110 }]
        );
    }

    /// A whole session on disk: subagent starts, works, spawns another, finishes, session ends.
    #[cfg(windows)]
    #[test]
    fn follows_a_session_and_its_team() {
        let root = TempDir::new("claude-live");
        let (projects, live) = (root.path().join("projects"), root.path().join("sessions"));
        let team = projects.join("p").join("s1").join("subagents");
        fs::create_dir_all(&team).unwrap();
        fs::create_dir_all(&live).unwrap();
        let status = |status: &str| {
            let body = json!({"pid": std::process::id(), "sessionId": "s1", "cwd": "D:\\work", "name": "Fix login",
                "status": status, "waitingFor": "permission prompt", "startedAt": 1000});
            fs::write(live.join("1.json"), body.to_string()).unwrap();
        };
        let spawn = |call: &str| {
            let block = json!({"type": "tool_use", "id": call, "name": "Agent", "input": {"description": "d"}});
            format!("{}\n", json!({"type": "assistant", "message": {"content": [block]}}))
        };
        let meta = |name: &str, call: &str, depth: u32, finished: bool| {
            let body = json!({"agentType": "Explore", "description": name, "toolUseId": call,
                "spawnDepth": depth, "finished": finished});
            fs::write(team.join(format!("agent-{name}.meta.json")), body.to_string()).unwrap();
        };

        let mut watch = ClaudeWatch::at(projects.clone(), live.clone(), root.path().join("own"));
        let mut agents = Agents::default();
        let mut poll = |agents: &mut Agents| {
            let mut out = Vec::new();
            watch.poll(&mut out);
            out.into_iter().filter_map(|event| agents.apply(event)).collect::<Vec<_>>()
        };

        let own = json!({"pid": std::process::id(), "sessionId": "check", "cwd": root.path().join("own")});
        fs::write(live.join("2.json"), own.to_string()).unwrap();
        status("busy");
        poll(&mut agents);
        assert!(agents.get("check").is_none());
        assert_eq!(agents.get("s1").unwrap().info.title, "Fix login");
        assert_eq!(agents.get("s1").unwrap().status, Status::Working);

        fs::write(projects.join("p").join("s1.jsonl"), spawn("call-a")).unwrap();
        fs::write(team.join("agent-a.jsonl"), spawn("call-b")).unwrap();
        meta("a", "call-a", 1, false);
        poll(&mut agents);
        assert_eq!(agents.get("s1/agent-a").unwrap().status, Status::Working);

        std::thread::sleep(Duration::from_millis(20));
        fs::write(team.join("agent-b.jsonl"), "").unwrap();
        meta("b", "call-b", 2, false);
        poll(&mut agents);
        assert_eq!(agents.get("s1/agent-b").unwrap().info.parent.as_deref(), Some("s1/agent-a"));

        std::thread::sleep(Duration::from_millis(20));
        meta("a", "call-a", 1, true);
        poll(&mut agents);
        assert_eq!(agents.get("s1/agent-a").unwrap().status, Status::Finished);

        status("waiting");
        let changes = poll(&mut agents);
        assert_eq!(changes[0].to, Status::Waiting(Some("permission prompt".into())));

        fs::remove_file(live.join("1.json")).unwrap();
        poll(&mut agents);
        assert_eq!(agents.sessions().count(), 0);
        assert!(agents.get("s1/agent-b").is_none());
    }
}
