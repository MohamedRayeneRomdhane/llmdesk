//! Claude Code in its structured mode: one JSON object per line in both directions.
//!
//! This is the unmodified `claude` program with the user's own sign-in. Pointed at Ollama, the same
//! program lets a local model work with files.

use std::collections::HashMap;
use std::io::{BufRead, BufReader, Read, Write};
use std::process::{Child, ChildStdin, Stdio};
use std::sync::{Arc, Mutex};
use std::time::{Duration, SystemTime};

use serde_json::{Value, json};

use super::tools::{cut, describe, output};
use super::{
    Answer, Ask, Choice, Diff, Engine, Event, Extent, Message, Mode, Outbox, PermissionOption, Provider, Question,
    Request, SlashCommand, Start, read_image, text,
};
use crate::launch::{Kind, new_uuid};
use crate::models::{Effort, Model};
use crate::usage::{FIVE_HOURS, Limit, WEEK};
use crate::{changes, claude, ollama, process};

pub struct Claude {
    child: Child,
    input: Arc<Mutex<Option<ChildStdin>>>,
    /// Raw permission requests, needed again for their answer.
    requests: Arc<Mutex<HashMap<String, Value>>>,
}

impl Claude {
    pub fn start(options: &Start, out: Outbox) -> Result<Self, String> {
        let program = Kind::Claude.program().ok_or("Claude Code was not found on this computer.")?;
        let Choice { provider, model, effort, mode, tools_context } = &options.choice;
        let mut command = process::quiet(&program);
        command.args(["-p", "--verbose", "--include-partial-messages"]);
        command.args(["--input-format", "stream-json", "--output-format", "stream-json"]);
        command.args(["--permission-prompt-tool", "stdio", "--permission-mode", mode_id(*mode)]);
        command.args(model.iter().flat_map(|model| ["--model", model]));
        if *provider == Provider::Claude {
            command.args(effort.iter().flat_map(|effort| ["--effort", effort.id()]));
        }
        let exists = |id: &&String| claude::transcript(&claude::projects_dir(), id).is_some();
        match options.session.as_ref().filter(exists) {
            Some(id) if options.fork => {
                let copy = new_uuid();
                command.args(["--resume", id, "--fork-session", "--session-id", &copy]);
            }
            Some(id) => {
                command.args(["--resume", id]);
            }
            None => {
                command.args(["--session-id", &new_uuid()]);
            }
        }
        if let (Provider::Local, Some(model), Some(context)) = (provider, model, tools_context) {
            command.envs(local_environment(model, *context));
        }
        command.current_dir(&options.cwd).stdin(Stdio::piped()).stdout(Stdio::piped()).stderr(Stdio::piped());
        let mut child = command.spawn().map_err(|error| format!("Claude Code could not start: {error}"))?;

        let input = Arc::new(Mutex::new(child.stdin.take()));
        let requests = Arc::new(Mutex::new(HashMap::new()));
        let (stdout, stderr) = (child.stdout.take().expect("piped"), child.stderr.take().expect("piped"));
        let errors = std::thread::spawn(move || {
            let mut text = String::new();
            let _ = stderr.take(16 * 1024).read_to_string(&mut text);
            text
        });
        let mut reader = Reader {
            out,
            requests: requests.clone(),
            streamed: false,
            window: 0,
            used: 0,
            local: *provider == Provider::Local,
        };
        std::thread::spawn(move || {
            for line in BufReader::new(stdout).lines().map_while(Result::ok) {
                if let Ok(record) = serde_json::from_str::<Value>(&line) {
                    reader.read(&record);
                }
            }
            let errors = errors.join().unwrap_or_default();
            let reason = errors.lines().map(str::trim).rfind(|line| !line.is_empty()).map(str::to_owned);
            reader.out.send(Event::Ended(reason));
        });

        let engine = Self { child, input, requests };
        // Asks for the models and commands, which arrive without calling a model.
        engine.write(&json!({"type": "control_request", "request_id": "hello", "request": {"subtype": "initialize"}}));
        Ok(engine)
    }

    fn write(&self, value: &Value) {
        if let Some(input) = self.input.lock().unwrap().as_mut() {
            // If the program is gone, the reader reports it.
            let _ = input.write_all(format!("{value}\n").as_bytes()).and_then(|()| input.flush());
        }
    }

    fn respond(&self, request: &str, response: &Value) {
        let response = json!({"subtype": "success", "request_id": request, "response": response});
        self.write(&json!({"type": "control_response", "response": response}));
    }
}

impl Engine for Claude {
    fn send(&mut self, message: Message) {
        let mut content = Vec::new();
        let mut others = Vec::new();
        for file in &message.files {
            match read_image(file) {
                Some((media, data)) => {
                    let source = json!({"type": "base64", "media_type": media, "data": data});
                    content.push(json!({"type": "image", "source": source}));
                }
                None => others.push(format!("- {}", file.display())),
            }
        }
        let mut words = message.text;
        if !others.is_empty() {
            words += &format!("\n\nAttached files:\n{}", others.join("\n"));
        }
        content.push(json!({"type": "text", "text": words}));
        self.write(&json!({"type": "user", "message": {"role": "user", "content": content}}));
    }

    fn answer(&mut self, request: &Request, answer: Answer) {
        let Some(asked) = self.requests.lock().unwrap().remove(&request.id) else { return };
        let mut input = asked.get("input").cloned().unwrap_or_else(|| json!({}));
        let allow = |input: Value| json!({"behavior": "allow", "updatedInput": input});
        let response = match answer {
            Answer::Permission(choice) if choice == "deny" => {
                json!({"behavior": "deny", "message": "The user said no to this. Ask them how to go on if it matters."})
            }
            Answer::Permission(choice) if choice == "always" => {
                let mut response = allow(input);
                response["updatedPermissions"] = asked.get("permission_suggestions").cloned().unwrap_or_default();
                response
            }
            Answer::Permission(_) | Answer::Plan(true) => allow(input),
            Answer::Plan(false) => {
                json!({"behavior": "deny", "message": "The user wants to change the plan. Wait for their message."})
            }
            Answer::Questions(answers) => {
                input["answers"] = answers.into_iter().map(|(question, answer)| (question, json!(answer))).collect();
                allow(input)
            }
        };
        self.respond(&request.id, &response);
    }

    fn interrupt(&mut self) {
        let request = json!({"subtype": "interrupt"});
        self.write(&json!({"type": "control_request", "request_id": new_uuid(), "request": request}));
    }
}

impl Drop for Claude {
    fn drop(&mut self) {
        // Closing its input ends Claude Code properly, with everything saved.
        self.input.lock().unwrap().take();
        for _ in 0..30 {
            if !matches!(self.child.try_wait(), Ok(None)) {
                return;
            }
            std::thread::sleep(Duration::from_millis(100));
        }
        let _ = self.child.kill();
        let _ = self.child.wait();
    }
}

fn mode_id(mode: Mode) -> &'static str {
    match mode {
        Mode::Ask => "manual",
        Mode::AcceptEdits => "acceptEdits",
        Mode::Auto => "auto",
        Mode::Plan => "plan",
    }
}

/// Points Claude Code at Ollama, for this one process. Other sessions and the sign-in stay as they are.
fn local_environment(model: &str, context: u32) -> [(&'static str, String); 8] {
    [
        ("ANTHROPIC_BASE_URL", format!("http://{}", ollama::address())),
        ("ANTHROPIC_AUTH_TOKEN", "ollama".to_owned()),
        ("ANTHROPIC_API_KEY", String::new()),
        // Claude Code assumes a far larger context for models it does not know.
        ("CLAUDE_CODE_MAX_CONTEXT_TOKENS", context.to_string()),
        // Subagents and background work ask for these by family.
        ("ANTHROPIC_DEFAULT_FABLE_MODEL", model.to_owned()),
        ("ANTHROPIC_DEFAULT_OPUS_MODEL", model.to_owned()),
        ("ANTHROPIC_DEFAULT_SONNET_MODEL", model.to_owned()),
        ("ANTHROPIC_DEFAULT_HAIKU_MODEL", model.to_owned()),
    ]
}

struct Reader {
    out: Outbox,
    requests: Arc<Mutex<HashMap<String, Value>>>,
    /// The current message already arrived piece by piece.
    streamed: bool,
    window: u64,
    used: u64,
    local: bool,
}

impl Reader {
    fn read(&mut self, record: &Value) {
        let parent = text(record, "parent_tool_use_id");
        match text(record, "type") {
            "control_response" => self.greeting(&record["response"]),
            "control_request" if text(&record["request"], "subtype") == "can_use_tool" => {
                let id = text(record, "request_id").to_owned();
                let request = record["request"].clone();
                self.out.send(Event::Ask(Request { id: id.clone(), ask: ask(&request) }));
                self.requests.lock().unwrap().insert(id, request);
            }
            "control_cancel_request" => {
                let id = text(record, "request_id");
                self.requests.lock().unwrap().remove(id);
                self.out.send(Event::AskGone(id.to_owned()));
            }
            "system" if text(record, "subtype") == "init" => {
                self.out.send(Event::Session(text(record, "session_id").to_owned()));
                self.out.send(Event::Model(text(record, "model").to_owned()));
            }
            "stream_event" if parent.is_empty() => self.stream(&record["event"]),
            "assistant" | "user" => {
                for event in content(record, !parent.is_empty() || self.streamed) {
                    self.out.send(event);
                }
                if text(record, "type") == "assistant" && parent.is_empty() {
                    self.count(&record["message"]["usage"]);
                    self.streamed = false;
                }
            }
            "rate_limit_event" if !self.local => {
                self.out.send(Event::Limits(limits(&record["rate_limit_info"]["unifiedWindows"])));
            }
            "result" => self.finish(record),
            _ => {}
        }
    }

    fn greeting(&self, response: &Value) {
        if text(response, "request_id") != "hello" {
            return;
        }
        // The same answer holds account details, which are none of LLMDesk's business.
        let greeting = &response["response"];
        let list = |name: &str| greeting[name].as_array().cloned().unwrap_or_default();
        if !self.local {
            self.out.send(Event::Models(list("models").iter().filter_map(model).collect()));
        }
        let command = |value: &Value| SlashCommand {
            name: text(value, "name").to_owned(),
            description: crate::claude_live::clip(text(value, "description")),
        };
        self.out.send(Event::Commands(list("commands").iter().map(command).collect()));
    }

    fn stream(&mut self, event: &Value) {
        let delta = &event["delta"];
        match (text(event, "type"), text(delta, "type")) {
            ("content_block_delta", "text_delta") => {
                self.streamed = true;
                self.out.send(Event::Text(text(delta, "text").to_owned()));
            }
            ("content_block_delta", "thinking_delta") => {
                self.streamed = true;
                let words = text(delta, "thinking");
                self.out.send(Event::Thinking(words.to_owned()));
            }
            ("content_block_start", _) if text(&event["content_block"], "type") == "tool_use" => {
                // Its input can take a while to arrive, for example when writing a long file.
                let block = &event["content_block"];
                self.out.send(Event::Tool(describe(text(block, "id"), text(block, "name"), &json!({}))));
            }
            ("content_block_stop", _) => self.out.send(Event::TextEnd),
            _ => {}
        }
    }

    fn count(&mut self, usage: &Value) {
        let tokens = |name: &str| usage[name].as_u64().unwrap_or_default();
        let used = tokens("input_tokens")
            + tokens("cache_creation_input_tokens")
            + tokens("cache_read_input_tokens")
            + tokens("output_tokens");
        if used > 0 {
            self.used = used;
            self.out.send(Event::Context { used, size: self.window });
        }
    }

    fn finish(&mut self, record: &Value) {
        let models = record["modelUsage"].as_object();
        let window = models.into_iter().flatten().filter_map(|(_, usage)| usage["contextWindow"].as_u64()).max();
        self.window = window.unwrap_or(self.window);
        self.out.send(Event::Context { used: self.used, size: self.window });
        let tokens = record["usage"]["output_tokens"].as_u64().unwrap_or_default();
        let failed = record["is_error"].as_bool().unwrap_or_default();
        let reason = [text(record, "result"), text(&record["errors"], "0"), text(record, "subtype")];
        let reason = reason.into_iter().find(|reason| !reason.is_empty()).unwrap_or("Claude Code stopped.");
        self.out.send(Event::Done { tokens, error: failed.then(|| reason.to_owned()) });
    }
}

fn model(value: &Value) -> Option<Model> {
    // The default is one of the others, and old versions only lengthen the list.
    let id = text(value, "value");
    if id == "default" || id.is_empty() || value["overflow"].as_bool().unwrap_or_default() {
        return None;
    }
    let levels = value["supportedEffortLevels"].as_array().into_iter().flatten();
    let efforts = levels.filter_map(|level| Effort::parse(level.as_str()?)).collect();
    Some(Model { id: id.to_owned(), name: text(value, "displayName").to_owned(), efforts })
}

fn limits(windows: &Value) -> Vec<Limit> {
    // The same names as in `usage`, so that both update the same entries.
    let window = |name: &str, label: &str, length: Duration| {
        let window = windows.get(name)?;
        let resets = window["resetsAt"].as_u64().map(|at| SystemTime::UNIX_EPOCH + Duration::from_secs(at));
        let used = window["utilization"].as_f64()? as f32 * 100.0;
        Some(Limit { label: label.to_owned(), used, resets, window: Some(length) })
    };
    [window("five_hour", "5 hours", FIVE_HOURS), window("seven_day", "Week", WEEK)].into_iter().flatten().collect()
}

fn ask(request: &Value) -> Ask {
    let (name, input) = (text(request, "tool_name"), &request["input"]);
    if name == "AskUserQuestion"
        && let Ok(questions) = serde_json::from_value::<Vec<Question>>(input["questions"].clone())
    {
        return Ask::Questions(questions);
    }
    if name == "ExitPlanMode" {
        return Ask::Plan(text(input, "plan").to_owned());
    }
    let option = |id: &str, label: &str, allows, lasting| PermissionOption {
        id: id.into(),
        label: label.into(),
        allows,
        lasting,
    };
    let mut options = vec![option("allow", "Allow", true, false)];
    if let Some(suggestion) = request["permission_suggestions"].as_array().and_then(|list| list.first()) {
        let label = match (text(suggestion, "type"), text(suggestion, "mode"), text(suggestion, "destination")) {
            ("setMode", "acceptEdits", _) => "Allow all edits",
            (_, _, "session") => "Allow for this session",
            _ => "Always allow",
        };
        options.push(option("always", label, true, true));
    }
    options.push(option("deny", "Don't allow", false, false));
    Ask::Permission { call: Box::new(describe(text(request, "tool_use_id"), name, input)), options }
}

/// Reads one message as it appears both in the stream and in saved transcripts. `steps_only` skips
/// text that is already known.
pub(super) fn content(record: &Value, steps_only: bool) -> Vec<Event> {
    let parent = text(record, "parent_tool_use_id");
    let parent = (!parent.is_empty()).then(|| parent.to_owned());
    let assistant = text(record, "type") == "assistant";
    let mut events = Vec::new();
    for block in record["message"]["content"].as_array().into_iter().flatten() {
        match text(block, "type") {
            "text" if assistant && !steps_only => {
                events.extend([Event::Text(text(block, "text").to_owned()), Event::TextEnd]);
            }
            "thinking" if assistant && !steps_only => {
                events.extend([Event::Thinking(text(block, "thinking").to_owned()), Event::TextEnd]);
            }
            "tool_use" => {
                let mut call = describe(text(block, "id"), text(block, "name"), &block["input"]);
                call.parent.clone_from(&parent);
                events.push(Event::Tool(call));
            }
            "tool_result" => events.push(Event::ToolDone {
                id: text(block, "tool_use_id").to_owned(),
                output: cut(&output(&block["content"])),
                diff: written(record),
                failed: block["is_error"].as_bool().unwrap_or_default(),
            }),
            _ => {}
        }
    }
    events
}

/// What an edit did to its file. The stream and the saved transcripts name this field differently.
fn written(record: &Value) -> Option<Diff> {
    let blocks = record["message"]["content"].as_array()?;
    if blocks.len() != 1 {
        return None;
    }
    let result = record.get("tool_use_result").or_else(|| record.get("toolUseResult"))?;
    let path = result["filePath"].as_str()?.to_owned();
    let before = result["originalFile"].as_str();
    if let Some(new) = result["content"].as_str() {
        // Claude Code says whether there was a file. Without that, it stays unknown.
        return match text(result, "type") {
            "create" => Some(changes::of_file(path, None, new)),
            "update" => before.map(|old| changes::of_file(path, Some(old), new)),
            _ => None,
        };
    }
    let (old, new) = (result["oldString"].as_str()?, result["newString"].as_str()?);
    let before = before.filter(|before| !old.is_empty() && before.contains(old))?;
    let everywhere = result["replaceAll"].as_bool().unwrap_or_default();
    let after = if everywhere { before.replace(old, new) } else { before.replacen(old, new, 1) };
    let diff = changes::of_file(path, Some(before), &after);
    // The piece itself is better than lines that are too long to keep.
    (diff.extent != Extent::Unknown).then_some(diff)
}

#[cfg(test)]
mod tests {
    use std::sync::mpsc;

    use super::*;

    fn events(records: &[Value]) -> Vec<Event> {
        let (tx, rx) = mpsc::channel();
        let out = Outbox::new(tx, Arc::new(|| {}));
        let mut reader = Reader { out, requests: Arc::default(), streamed: false, window: 0, used: 0, local: false };
        records.iter().for_each(|record| reader.read(record));
        drop(reader);
        rx.iter().collect()
    }

    #[test]
    fn streamed_text_is_not_repeated_by_the_complete_message() {
        let delta = |words: &str| {
            let delta = json!({"type": "text_delta", "text": words});
            json!({"type": "stream_event", "event": {"type": "content_block_delta", "delta": delta}})
        };
        let whole = json!({"type": "assistant", "message": {"content": [{"type": "text", "text": "Hello"}]}});
        assert_eq!(
            events(&[delta("Hel"), delta("lo"), whole.clone()]),
            [Event::Text("Hel".into()), Event::Text("lo".into())]
        );
        assert_eq!(events(&[whole]), [Event::Text("Hello".into()), Event::TextEnd]);
    }

    #[test]
    fn results_say_what_was_in_a_file_before() {
        let record = |result: Value| {
            let blocks = json!([{"type": "tool_result", "tool_use_id": "t", "content": "ok"}]);
            json!({"type": "user", "message": {"content": blocks}, "tool_use_result": result})
        };
        let write = |kind: &str, before: Value| json!({"type": kind, "filePath": "a", "content": "new\n", "originalFile": before});
        let created = written(&record(write("create", Value::Null))).unwrap();
        assert_eq!((created.extent, created.new.as_str()), (Extent::Created, "new\n"));
        let replaced = written(&record(write("update", json!("old\n")))).unwrap();
        assert_eq!((replaced.extent, replaced.old.as_str()), (Extent::Lines, "old\n"));
        let edit =
            json!({"filePath": "a", "oldString": "b", "newString": "", "originalFile": "a\nb\n", "replaceAll": false});
        let edit = written(&record(edit)).unwrap();
        assert_eq!((edit.old.as_str(), edit.new.as_str()), ("a\nb\n", "a\n\n"));
        // Without the original, the piece from the call is kept.
        assert_eq!(written(&record(json!({"filePath": "a", "oldString": "b", "newString": "c"}))), None);
    }

    #[test]
    fn permission_requests_offer_what_claude_suggests() {
        let request = json!({"type": "control_request", "request_id": "r", "request": {
            "subtype": "can_use_tool", "tool_name": "Write", "tool_use_id": "t",
            "input": {"file_path": "a.txt", "content": "hi"},
            "permission_suggestions": [{"type": "setMode", "mode": "acceptEdits", "destination": "session"}],
        }});
        let events = events(&[request]);
        let [Event::Ask(Request { ask: Ask::Permission { call, options }, .. })] = &events[..] else {
            panic!("{events:?}")
        };
        assert_eq!((call.verb.as_str(), call.detail.as_str()), ("Write", "a.txt"));
        let labels: Vec<&str> = options.iter().map(|option| option.label.as_str()).collect();
        assert_eq!(labels, ["Allow", "Allow all edits", "Don't allow"]);
    }

    #[test]
    fn steps_of_subagents_name_their_parent_and_their_text_is_left_out() {
        let blocks = json!([{"type": "text", "text": "hm"},
            {"type": "tool_use", "id": "b", "name": "Read", "input": {"file_path": "x.rs"}}]);
        let record = json!({"type": "assistant", "parent_tool_use_id": "a", "message": {"content": blocks}});
        match &events(&[record])[..] {
            [Event::Tool(call)] => assert_eq!((call.id.as_str(), call.parent.as_deref()), ("b", Some("a"))),
            other => panic!("{other:?}"),
        }
    }

    #[test]
    fn the_greeting_lists_current_models_only() {
        let models = json!([
            {"value": "default", "displayName": "Default"},
            {"value": "opus", "displayName": "Opus 5.5", "supportedEffortLevels": ["low", "max"]},
            {"value": "old", "displayName": "Old", "overflow": true},
        ]);
        let response = json!({"request_id": "hello", "response": {"models": models, "commands": []}});
        let events = events(&[json!({"type": "control_response", "response": response})]);
        let opus = Model { id: "opus".into(), name: "Opus 5.5".into(), efforts: vec![Effort::Low, Effort::Max] };
        assert_eq!(events[0], Event::Models(vec![opus]));
    }

    #[test]
    fn results_report_context_and_errors() {
        let result = json!({"type": "result", "is_error": true, "result": "Please run /login",
            "usage": {"output_tokens": 7}, "modelUsage": {"m": {"contextWindow": 200_000}}});
        assert_eq!(
            events(&[result]),
            [
                Event::Context { used: 0, size: 200_000 },
                Event::Done { tokens: 7, error: Some("Please run /login".into()) }
            ]
        );
    }
}
