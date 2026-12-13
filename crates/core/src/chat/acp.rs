//! Antigravity through the Agent Client Protocol, which its command line tool offers for exactly
//! this: JSON-RPC, one message per line.

use std::collections::HashMap;
use std::io::{BufRead, BufReader, Write};
use std::path::Path;
use std::process::{Child, ChildStdin, Stdio};
use std::sync::{Arc, Mutex};
use std::time::Duration;

use serde_json::{Value, json};

use super::tools::cut;
use super::{
    Answer, Ask, Choice, Diff, Engine, Event, Message, Mode, Outbox, Outcome, PermissionOption, Request, SlashCommand,
    Start, ToolCall, ToolKind, read_image, text,
};
use crate::claude_live::clip;
use crate::launch::Kind;
use crate::models::group_efforts;
use crate::{changes, paths, process};

pub struct Acp {
    child: Child,
    line: Arc<Line>,
}

/// What the interface and the reading thread share.
struct Line {
    input: Mutex<Option<ChildStdin>>,
    state: Mutex<Conversation>,
    options: Start,
}

#[derive(Default)]
struct Conversation {
    session: Option<String>,
    last_id: u64,
    /// Why each unanswered request was sent.
    sent: HashMap<u64, Sent>,
    /// Messages written before the conversation was ready.
    early: Vec<Message>,
    /// Requests of the agent, by their own id.
    asked: HashMap<String, Value>,
}

#[derive(Clone, Copy, PartialEq)]
enum Sent {
    Hello,
    Open,
    Setting,
    Prompt,
}

impl Acp {
    pub fn start(options: &Start, out: Outbox) -> Result<Self, String> {
        let program = Kind::Antigravity.program().ok_or("Antigravity was not found on this computer.")?;
        let mut command = process::quiet(&program);
        command.arg("acp").current_dir(&options.cwd).stdin(Stdio::piped()).stdout(Stdio::piped());
        let mut child = command.spawn().map_err(|error| format!("Antigravity could not start: {error}"))?;
        let line =
            Arc::new(Line { input: Mutex::new(child.stdin.take()), state: Mutex::default(), options: options.clone() });
        let stdout = child.stdout.take().expect("piped");
        let reader = Reader { line: line.clone(), out };
        std::thread::spawn(move || {
            for text in BufReader::new(stdout).lines().map_while(Result::ok) {
                if let Ok(message) = serde_json::from_str::<Value>(&text) {
                    reader.read(&message);
                }
            }
            reader.out.send(Event::Ended(None));
        });
        let client = json!({"name": "llmdesk", "title": "LLMDesk", "version": env!("CARGO_PKG_VERSION")});
        let abilities = json!({"fs": {"readTextFile": false, "writeTextFile": false}, "terminal": false});
        let hello = json!({"protocolVersion": 1, "clientCapabilities": abilities, "clientInfo": client});
        line.request(Sent::Hello, "initialize", &hello);
        Ok(Self { child, line })
    }
}

impl Line {
    fn write(&self, message: &Value) {
        if let Some(input) = self.input.lock().unwrap().as_mut() {
            let _ = input.write_all(format!("{message}\n").as_bytes()).and_then(|()| input.flush());
        }
    }

    fn request(&self, sent: Sent, method: &str, params: &Value) {
        let id = {
            let mut state = self.state.lock().unwrap();
            state.last_id += 1;
            let id = state.last_id;
            state.sent.insert(id, sent);
            id
        };
        self.write(&json!({"jsonrpc": "2.0", "id": id, "method": method, "params": params}));
    }

    fn open(&self) {
        let cwd = self.options.cwd.display().to_string();
        let mut params = json!({"cwd": cwd, "mcpServers": []});
        let method = match &self.options.session {
            None => "session/new",
            Some(id) => {
                params["sessionId"] = json!(id);
                match (self.options.fork, self.options.replay) {
                    (true, _) => "session/fork",
                    (_, true) => "session/load",
                    _ => "session/resume",
                }
            }
        };
        self.request(Sent::Open, method, &params);
    }

    fn configure(&self, session: &str) {
        let Choice { model, effort, mode, .. } = &self.options.choice;
        if let Some(model) = model {
            let model = effort.map_or_else(|| model.clone(), |effort| format!("{model}-{}", effort.id()));
            self.request(Sent::Setting, "session/set_model", &json!({"sessionId": session, "modelId": model}));
        }
        let mode = match mode {
            Mode::Ask => "default",
            Mode::AcceptEdits => "accept-edits",
            Mode::Auto => "auto",
            Mode::Plan => "plan",
        };
        self.request(Sent::Setting, "session/set_mode", &json!({"sessionId": session, "modeId": mode}));
    }

    fn prompt(&self, session: &str, message: Message) {
        let mut parts = vec![json!({"type": "text", "text": message.text})];
        for file in &message.files {
            parts.push(match read_image(file) {
                Some((media, data)) => json!({"type": "image", "mimeType": media, "data": data}),
                None => {
                    let path = file.display().to_string().replace('\\', "/");
                    let uri = format!("file:///{}", path.trim_start_matches('/').replace(' ', "%20"));
                    json!({"type": "resource_link", "uri": uri, "name": paths::short_name(file)})
                }
            });
        }
        self.request(Sent::Prompt, "session/prompt", &json!({"sessionId": session, "prompt": parts}));
    }
}

impl Engine for Acp {
    fn send(&mut self, message: Message) {
        let session = {
            let mut state = self.line.state.lock().unwrap();
            match &state.session {
                Some(session) => session.clone(),
                None => return state.early.push(message),
            }
        };
        self.line.prompt(&session, message);
    }

    fn answer(&mut self, request: &Request, answer: Answer) {
        let Some(id) = self.line.state.lock().unwrap().asked.remove(&request.id) else { return };
        let Answer::Permission(option) = answer else { return };
        let outcome = json!({"outcome": "selected", "optionId": option});
        self.line.write(&json!({"jsonrpc": "2.0", "id": id, "result": {"outcome": outcome}}));
    }

    fn interrupt(&mut self) {
        let (session, asked) = {
            let mut state = self.line.state.lock().unwrap();
            state.early.clear();
            (state.session.clone(), std::mem::take(&mut state.asked))
        };
        for id in asked.into_values() {
            self.line.write(&json!({"jsonrpc": "2.0", "id": id, "result": {"outcome": {"outcome": "cancelled"}}}));
        }
        let params = json!({"sessionId": session});
        self.line.write(&json!({"jsonrpc": "2.0", "method": "session/cancel", "params": params}));
    }
}

impl Drop for Acp {
    fn drop(&mut self) {
        self.line.input.lock().unwrap().take();
        for _ in 0..20 {
            if !matches!(self.child.try_wait(), Ok(None)) {
                return;
            }
            std::thread::sleep(Duration::from_millis(100));
        }
        let _ = self.child.kill();
        let _ = self.child.wait();
    }
}

struct Reader {
    line: Arc<Line>,
    out: Outbox,
}

impl Reader {
    fn read(&self, message: &Value) {
        match (text(message, "method"), &message["id"]) {
            ("session/update", _) => {
                if let Some(event) = update(&message["params"]["update"]) {
                    self.out.send(event);
                }
            }
            ("session/request_permission", id) => {
                let name = id.to_string();
                self.line.state.lock().unwrap().asked.insert(name.clone(), id.clone());
                self.out.send(Event::Ask(Request { id: name, ask: ask(&message["params"]) }));
            }
            ("", id) => {
                let sent = id.as_u64().and_then(|id| self.line.state.lock().unwrap().sent.remove(&id));
                if let Some(sent) = sent {
                    self.answered(sent, message);
                }
            }
            (_, Value::Null) => {}
            // LLMDesk offers no other services, and an unanswered request would block the agent.
            (method, id) => {
                let error = json!({"code": -32601, "message": format!("{method} is not supported")});
                self.line.write(&json!({"jsonrpc": "2.0", "id": id, "error": error}));
            }
        }
    }

    fn answered(&self, sent: Sent, message: &Value) {
        let result = &message["result"];
        let error = message.get("error").map(|error| {
            let detail = text(&error["data"], "message");
            let words = if detail.is_empty() { text(error, "message") } else { detail };
            format!("Antigravity: {words}")
        });
        match (sent, error) {
            (Sent::Hello, None) => self.line.open(),
            (Sent::Hello | Sent::Open, Some(error)) => self.out.send(Event::Ended(Some(error))),
            (Sent::Open, None) => {
                let known = self.line.options.session.clone().filter(|_| !self.line.options.fork);
                let session = result["sessionId"].as_str().map(str::to_owned).or(known).unwrap_or_default();
                let models = &result["models"];
                let list = models["availableModels"].as_array().into_iter().flatten();
                self.out.send(Event::Session(session.clone()));
                self.out.send(Event::Models(group_efforts(
                    list.map(|model| (text(model, "modelId"), text(model, "name"))),
                )));
                if self.line.options.replay {
                    return self.out.send(Event::Done { tokens: 0, error: None });
                }
                let model = self.line.options.choice.model.as_deref().unwrap_or(text(models, "currentModelId"));
                self.out.send(Event::Model(crate::models::split_effort(model).0.to_owned()));
                self.line.configure(&session);
                let early = {
                    let mut state = self.line.state.lock().unwrap();
                    state.session = Some(session.clone());
                    std::mem::take(&mut state.early)
                };
                early.into_iter().for_each(|message| self.line.prompt(&session, message));
            }
            // An unknown model or mode falls back to the default, which is better than no answer.
            (Sent::Setting, _) => {}
            (Sent::Prompt, error) => {
                let tokens = result["usage"]["outputTokens"].as_u64().unwrap_or_default();
                self.out.send(Event::Done { tokens, error });
            }
        }
    }
}

fn update(update: &Value) -> Option<Event> {
    let words = || text(&update["content"], "text").to_owned();
    Some(match text(update, "sessionUpdate") {
        "user_message_chunk" => Event::User(words()),
        "agent_message_chunk" => Event::Text(words()),
        "agent_thought_chunk" => Event::Thinking(words()),
        "tool_call" => Event::Tool(step(update)),
        "tool_call_update" => match text(update, "status") {
            status @ ("completed" | "failed") => {
                let (output, diff) = results(update);
                let id = text(update, "toolCallId").to_owned();
                Event::ToolDone { id, output, diff, failed: status == "failed" }
            }
            _ => Event::Tool(step(update)),
        },
        "plan" => {
            let entries = update["entries"].as_array().into_iter().flatten();
            let (mut done, mut all, mut current) = (0, 0, "");
            for entry in entries {
                all += 1;
                match text(entry, "status") {
                    "completed" => done += 1,
                    "in_progress" => current = text(entry, "content"),
                    _ => {}
                }
            }
            let detail = format!("{done} of {all} {}", clip(current)).trim().to_owned();
            let (kind, outcome) = (ToolKind::Plan, Outcome::Done);
            Event::Tool(ToolCall {
                id: "plan".into(),
                kind,
                verb: "Plan".into(),
                detail,
                outcome,
                ..ToolCall::default()
            })
        }
        "session_info_update" => Event::Title(text(update, "title").to_owned()),
        "usage_update" => {
            let number = |name: &str| update[name].as_u64().unwrap_or_default();
            Event::Context { used: number("used"), size: number("size") }
        }
        "available_commands_update" => {
            let commands = update["availableCommands"].as_array().into_iter().flatten();
            let command = |value: &Value| SlashCommand {
                name: text(value, "name").to_owned(),
                description: clip(text(value, "description")),
            };
            Event::Commands(commands.map(command).collect())
        }
        _ => return None,
    })
}

fn step(call: &Value) -> ToolCall {
    let (kind, verb) = match text(call, "kind") {
        "read" => (ToolKind::Read, "Read"),
        "edit" => (ToolKind::Edit, "Edit"),
        "delete" => (ToolKind::Edit, "Delete"),
        "move" => (ToolKind::Edit, "Move"),
        "search" => (ToolKind::Search, "Search"),
        "execute" => (ToolKind::Run, "Run"),
        "fetch" => (ToolKind::Web, "Open"),
        "think" => (ToolKind::Plan, "Think"),
        _ => (ToolKind::Other, ""),
    };
    let title = text(call, "title");
    let path = text(&call["locations"][0], "path");
    let detail = match kind {
        ToolKind::Read | ToolKind::Edit if !path.is_empty() => paths::short_name(Path::new(path)),
        _ => clip(title),
    };
    let input = match kind {
        ToolKind::Run | ToolKind::Other => {
            let raw = &call["rawInput"];
            let command = ["CommandLine", "command", "Command"].iter().map(|name| text(raw, name));
            match command.into_iter().find(|command| !command.is_empty()) {
                Some(command) => command.to_owned(),
                None if raw.as_object().is_some_and(|fields| !fields.is_empty()) => {
                    serde_json::to_string_pretty(raw).unwrap_or_default()
                }
                None => String::new(),
            }
        }
        _ => path.to_owned(),
    };
    ToolCall {
        id: text(call, "toolCallId").to_owned(),
        kind,
        verb: if verb.is_empty() { "Use a tool".to_owned() } else { verb.to_owned() },
        detail,
        input: cut(&input),
        diff: results(call).1,
        ..ToolCall::default()
    }
}

/// Text and change of a step.
fn results(call: &Value) -> (String, Option<Diff>) {
    let parts = call["content"].as_array().into_iter().flatten();
    let (mut words, mut diff) = (Vec::new(), None);
    for part in parts {
        match text(part, "type") {
            "content" => words.push(text(&part["content"], "text")),
            "diff" => {
                // Both texts are whole files. Without an old one, the file is new.
                let path = text(part, "path").trim_start_matches('/').to_owned();
                diff = Some(changes::of_file(path, part["oldText"].as_str(), text(part, "newText")));
            }
            _ => {}
        }
    }
    (cut(&words.join("\n")), diff)
}

fn ask(params: &Value) -> Ask {
    let options = params["options"].as_array().into_iter().flatten().map(|option| {
        let kind = text(option, "kind");
        PermissionOption {
            id: text(option, "optionId").to_owned(),
            label: text(option, "name").to_owned(),
            allows: kind.starts_with("allow"),
            lasting: kind.ends_with("always"),
        }
    });
    Ask::Permission { call: Box::new(step(&params["toolCall"])), options: options.collect() }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn updates_become_events() {
        let chunk = json!({"sessionUpdate": "agent_message_chunk", "content": {"type": "text", "text": "Hi"}});
        assert_eq!(update(&chunk), Some(Event::Text("Hi".into())));
        assert_eq!(update(&json!({"sessionUpdate": "from_the_future"})), None);
        let usage = json!({"sessionUpdate": "usage_update", "used": 5, "size": 100});
        assert_eq!(update(&usage), Some(Event::Context { used: 5, size: 100 }));
    }

    #[test]
    fn finished_edits_carry_their_change() {
        let diff = json!({"type": "diff", "path": "/C:/x/a.txt", "newText": "hi"});
        let done = json!({"sessionUpdate": "tool_call_update", "toolCallId": "c", "status": "completed",
            "kind": "edit", "content": [diff]});
        let Some(Event::ToolDone { id, diff: Some(diff), failed: false, .. }) = update(&done) else { panic!() };
        assert_eq!((id.as_str(), diff.path.as_str(), diff.new.as_str()), ("c", "C:/x/a.txt", "hi"));
    }

    #[test]
    fn permission_options_keep_their_meaning() {
        let options = json!([{"optionId": "1", "name": "Allow", "kind": "allow_once"},
            {"optionId": "2", "name": "Always", "kind": "allow_always"},
            {"optionId": "3", "name": "Reject", "kind": "reject_once"}]);
        let params = json!({"toolCall": {"toolCallId": "c", "kind": "execute", "title": "ls",
            "rawInput": {"CommandLine": "ls -la"}}, "options": options});
        let Ask::Permission { call, options } = ask(&params) else { panic!() };
        assert_eq!((call.verb.as_str(), call.detail.as_str(), call.input.as_str()), ("Run", "ls", "ls -la"));
        let meaning: Vec<_> = options.iter().map(|option| (option.allows, option.lasting)).collect();
        assert_eq!(meaning, [(true, false), (true, true), (false, false)]);
    }
}
