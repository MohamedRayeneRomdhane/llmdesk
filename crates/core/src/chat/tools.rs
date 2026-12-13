//! Describes tool calls of all providers in the same few words.

use std::path::Path;

use serde::{Deserialize, Serialize};
use serde_json::Value;

use super::{Diff, Extent, ToolCall, text};
use crate::claude_live::clip;
use crate::paths;

/// Longer texts are cut in the middle. The files themselves stay on disk anyway.
const LONGEST: usize = 20_000;

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum ToolKind {
    Read,
    Edit,
    Run,
    Search,
    Web,
    /// Work handed to another agent.
    Agent,
    Plan,
    #[default]
    Other,
}

/// Describes a call from its name and input, as Claude Code reports them.
pub fn describe(id: &str, name: &str, input: &Value) -> ToolCall {
    let field = |name: &str| text(input, name);
    let file = |name: &str| paths::short_name(Path::new(field(name)));
    let call = |kind, verb: &str, detail: String| ToolCall {
        id: id.into(),
        kind,
        verb: verb.into(),
        detail,
        ..ToolCall::default()
    };
    match name {
        "Read" => ToolCall { input: field("file_path").into(), ..call(ToolKind::Read, "Read", file("file_path")) },
        "NotebookEdit" => call(ToolKind::Edit, "Edit", file("notebook_path")),
        "Write" | "Edit" => {
            let path = field("file_path").to_owned();
            let (old, new) = match name {
                "Write" => (String::new(), cut(field("content"))),
                _ => (cut(field("old_string")), cut(field("new_string"))),
            };
            let extent = match input["replace_all"].as_bool() {
                // What was there before comes with the result.
                _ if name == "Write" || is_cut(&old) || is_cut(&new) => Extent::Unknown,
                Some(true) => Extent::Everywhere,
                _ => Extent::Text,
            };
            let diff = Some(Diff { path, old, new, extent });
            ToolCall { diff, ..call(ToolKind::Edit, if name == "Write" { "Write" } else { "Edit" }, file("file_path")) }
        }
        "Bash" | "PowerShell" => {
            let command = field("command");
            let detail = if field("description").is_empty() { clip(command) } else { clip(field("description")) };
            ToolCall { input: cut(command), ..call(ToolKind::Run, "Run", detail) }
        }
        "Grep" | "Glob" | "ToolSearch" => {
            let pattern = if name == "ToolSearch" { field("query") } else { field("pattern") };
            call(ToolKind::Search, "Search", clip(pattern))
        }
        "WebFetch" => call(ToolKind::Web, "Open", clip(field("url"))),
        "WebSearch" => call(ToolKind::Web, "Search the web", clip(field("query"))),
        "Agent" | "Task" => {
            ToolCall { input: cut(field("prompt")), ..call(ToolKind::Agent, "Delegate", clip(field("description"))) }
        }
        "SendMessage" => {
            let words = format!("{}: {}", field("to"), clip(field("summary")));
            ToolCall { input: cut(field("message")), ..call(ToolKind::Agent, "Message", words) }
        }
        "TodoWrite" | "EnterPlanMode" | "ExitPlanMode" => call(ToolKind::Plan, "Plan", todo(input)),
        "Skill" => call(ToolKind::Other, "Use skill", field("skill").into()),
        _ => {
            // "mcp__server__tool" reads better as "server tool".
            let verb = name.strip_prefix("mcp__").map_or_else(|| name.to_owned(), |name| name.replace("__", " "));
            let first =
                input.as_object().and_then(|fields| fields.values().find_map(Value::as_str)).unwrap_or_default();
            let input = if input.as_object().is_none_or(|fields| fields.is_empty()) {
                String::new()
            } else {
                cut(&serde_json::to_string_pretty(input).unwrap_or_default())
            };
            ToolCall { input, ..call(ToolKind::Other, &verb, clip(first)) }
        }
    }
}

/// What a tool is for, when only its name is known. The names come from different providers.
pub fn kind_of(name: &str) -> ToolKind {
    let known = describe("", name, &Value::Null).kind;
    if known != ToolKind::Other {
        return known;
    }
    let name = name.to_lowercase();
    let words: [(&[&str], ToolKind); 5] = [
        (&["command", "terminal", "execute"], ToolKind::Run),
        (&["web", "url", "browser"], ToolKind::Web),
        (&["search", "find", "grep"], ToolKind::Search),
        (&["write", "edit", "replace"], ToolKind::Edit),
        (&["read", "view", "list"], ToolKind::Read),
    ];
    let matching = words.iter().find(|(words, _)| words.iter().any(|word| name.contains(word)));
    matching.map_or(ToolKind::Other, |(_, kind)| *kind)
}

/// The step in progress, and how many are done.
fn todo(input: &Value) -> String {
    let Some(steps) = input.get("todos").and_then(Value::as_array) else { return String::new() };
    let done = steps.iter().filter(|step| text(step, "status") == "completed").count();
    let current = steps.iter().find(|step| text(step, "status") == "in_progress");
    let current = current.map(|step| format!(", {}", clip(text(step, "content")))).unwrap_or_default();
    format!("{done} of {}{current}", steps.len())
}

/// Text of a tool's answer, which is either plain or a list of parts.
pub fn output(content: &Value) -> String {
    match content {
        Value::String(text) => cut(text),
        Value::Array(parts) => {
            let words = parts.iter().map(|part| match text(part, "type") {
                "image" => "[image]",
                _ => text(part, "text"),
            });
            cut(&words.filter(|text| !text.is_empty()).collect::<Vec<_>>().join("\n"))
        }
        _ => String::new(),
    }
}

const LEFT_OUT: &str = " characters left out …\n";

/// Whether `cut` took something out.
pub fn is_cut(text: &str) -> bool {
    text.len() > LONGEST && text.contains(LEFT_OUT)
}

/// Keeps the beginning and the end.
pub fn cut(text: &str) -> String {
    if text.len() <= LONGEST {
        return text.to_owned();
    }
    let edge = |mut at: usize| {
        while !text.is_char_boundary(at) {
            at -= 1;
        }
        at
    };
    let (head, tail) = (edge(LONGEST / 2), edge(text.len() - LONGEST / 2));
    format!("{}\n… {}{LEFT_OUT}{}", &text[..head], tail - head, &text[tail..])
}

#[cfg(test)]
mod tests {
    use serde_json::json;

    use super::*;

    #[test]
    fn tools_of_all_providers_have_a_kind() {
        use ToolKind::*;
        let names = ["Bash", "run command", "search web", "grep search", "view file", "replace file content", "Skill"];
        assert_eq!(names.map(kind_of), [Run, Run, Web, Search, Read, Edit, Other]);
    }

    #[test]
    fn calls_read_like_short_sentences() {
        let say = |name: &str, input: Value| {
            let call = describe("1", name, &input);
            call.label()
        };
        let path = if cfg!(windows) { r"D:\x\app.rs" } else { "/x/app.rs" };
        assert_eq!(say("Read", json!({"file_path": path})), "Read app.rs");
        assert_eq!(say("Bash", json!({"command": "ls -la", "description": "List files"})), "List files");
        assert_eq!(say("mcp__docs__search", json!({"q": "egui"})), "docs search egui");
        let steps =
            json!({"todos": [{"content": "A", "status": "completed"}, {"content": "B", "status": "in_progress"}]});
        assert_eq!(say("TodoWrite", steps), "Plan 1 of 2, B");
    }

    #[test]
    fn edits_carry_their_change() {
        let diff = describe("1", "Edit", &json!({"file_path": "a", "old_string": "x", "new_string": "y"})).diff;
        assert_eq!(diff, Some(Diff { path: "a".into(), old: "x".into(), new: "y".into(), extent: Extent::Text }));
    }

    #[test]
    fn long_texts_keep_both_ends() {
        let long = format!("start{}end", "ä".repeat(LONGEST));
        let short = cut(&long);
        assert!(short.starts_with("start") && short.ends_with("end") && short.len() < LONGEST + 100);
    }
}
