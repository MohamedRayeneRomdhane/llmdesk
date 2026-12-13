//! Conversations that any assistant can take part in.
//!
//! LLMDesk keeps the conversation. Each provider runs behind an [`Engine`]: the unmodified official
//! command line tool in its structured mode, or Ollama's HTTP interface.

mod acp;
mod claude;
mod conversation;
mod local;
mod tools;

use std::path::PathBuf;
use std::sync::Arc;
use std::sync::mpsc::Sender;
use std::time::SystemTime;

use serde::{Deserialize, Serialize};
use serde_json::Value;

use crate::launch::Kind;
use crate::models::{Effort, Model, display_name};
use crate::usage::Limit;

pub use conversation::{Conversation, Meta, State, Store, headline, import};
pub use tools::{ToolKind, kind_of};
pub(crate) use tools::{cut, is_cut};

#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum Provider {
    Claude,
    Antigravity,
    /// Models in Ollama, with or without Claude Code's tools.
    Local,
}

impl Provider {
    pub const ALL: [Self; 3] = [Self::Claude, Self::Antigravity, Self::Local];

    pub fn kind(self) -> Kind {
        match self {
            Self::Claude => Kind::Claude,
            Self::Antigravity => Kind::Antigravity,
            Self::Local => Kind::Ollama,
        }
    }

    pub fn of(kind: Kind) -> Option<Self> {
        Self::ALL.into_iter().find(|provider| provider.kind() == kind)
    }

    /// The company or program behind it.
    pub fn label(self) -> &'static str {
        match self {
            Self::Claude => "Claude",
            Self::Antigravity => "Gemini",
            Self::Local => "On this computer",
        }
    }
}

/// Who answers next, and how.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Choice {
    pub provider: Provider,
    /// `None` is the provider's own default.
    pub model: Option<String>,
    pub effort: Option<Effort>,
    pub mode: Mode,
    /// For local models: run inside Claude Code, so the model can work with files. Holds the size of
    /// the model's context. `None` is a plain conversation.
    pub tools_context: Option<u32>,
}

impl Default for Choice {
    fn default() -> Self {
        Self { provider: Provider::Claude, model: None, effort: None, mode: Mode::Ask, tools_context: None }
    }
}

impl Choice {
    pub fn model_name(&self) -> String {
        self.model.as_deref().map_or_else(|| format!("{} default", self.provider.label()), display_name)
    }
}

/// What the assistant may do without asking.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum Mode {
    #[default]
    Ask,
    AcceptEdits,
    Auto,
    Plan,
}

impl Mode {
    pub const ALL: [Self; 4] = [Self::Ask, Self::AcceptEdits, Self::Auto, Self::Plan];

    pub fn label(self) -> &'static str {
        match self {
            Self::Ask => "Ask first",
            Self::AcceptEdits => "Edit freely",
            Self::Auto => "Automatic",
            Self::Plan => "Plan only",
        }
    }

    pub fn explanation(self) -> &'static str {
        match self {
            Self::Ask => "Asks before changing files or running commands.",
            Self::AcceptEdits => "Changes files without asking. Asks before running commands.",
            Self::Auto => "Works on its own and asks only before risky steps.",
            Self::Plan => "Reads and plans, but changes nothing.",
        }
    }
}

/// Who wrote a reply.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Author {
    pub provider: Provider,
    pub model: Option<String>,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(tag = "type", rename_all = "kebab-case")]
pub enum Item {
    User {
        text: String,
        #[serde(default, skip_serializing_if = "Vec::is_empty")]
        files: Vec<PathBuf>,
        at: SystemTime,
    },
    /// Markdown.
    Reply {
        text: String,
        by: Author,
    },
    Thinking {
        text: String,
    },
    Tool(Box<ToolCall>),
    /// Something about the conversation itself.
    Notice {
        text: String,
        error: bool,
    },
    /// The end of an answer.
    Done {
        by: Author,
        seconds: u64,
        tokens: u64,
        at: SystemTime,
    },
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum Outcome {
    #[default]
    Running,
    Done,
    Failed,
}

/// One step an assistant took with a tool.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct ToolCall {
    pub id: String,
    pub kind: ToolKind,
    /// What was done, such as "Read" or "Run".
    pub verb: String,
    /// What it was done to.
    pub detail: String,
    /// The full command, query or text, when the detail leaves something out.
    #[serde(skip_serializing_if = "String::is_empty")]
    pub input: String,
    #[serde(skip_serializing_if = "String::is_empty")]
    pub output: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub diff: Option<Diff>,
    pub outcome: Outcome,
    /// The call that started the subagent this one belongs to.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub parent: Option<String>,
}

impl ToolCall {
    pub fn label(&self) -> String {
        // The detail of a command can be a description, which is a sentence of its own.
        let sentence =
            self.kind == ToolKind::Run && !self.input.is_empty() && self.detail.starts_with(char::is_uppercase);
        if sentence { self.detail.clone() } else { format!("{} {}", self.verb, self.detail) }
    }
}

#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
pub struct Diff {
    pub path: String,
    pub old: String,
    pub new: String,
    #[serde(default, skip_serializing_if = "Extent::is_unknown")]
    pub extent: Extent,
}

/// How a change was recorded, which decides how it can be taken back.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum Extent {
    /// From an older version, or too long to keep whole.
    #[default]
    Unknown,
    /// A piece of text, replaced once.
    Text,
    /// The same, wherever it was.
    Everywhere,
    /// Whole lines, with a few around the change.
    Lines,
    /// There was no file before.
    Created,
}

impl Extent {
    fn is_unknown(&self) -> bool {
        *self == Self::Unknown
    }
}

/// The assistant cannot go on without the user.
#[derive(Clone, Debug, PartialEq)]
pub struct Request {
    pub id: String,
    pub ask: Ask,
}

#[derive(Clone, Debug, PartialEq)]
pub enum Ask {
    Permission {
        call: Box<ToolCall>,
        options: Vec<PermissionOption>,
    },
    /// A finished plan, in Markdown.
    Plan(String),
    Questions(Vec<Question>),
}

#[derive(Clone, Debug, PartialEq)]
pub struct PermissionOption {
    pub id: String,
    pub label: String,
    pub allows: bool,
    /// Also answers the same question in the future.
    pub lasting: bool,
}

#[derive(Clone, Debug, PartialEq, Deserialize)]
pub struct Question {
    pub question: String,
    #[serde(default)]
    pub header: String,
    #[serde(default)]
    pub options: Vec<QuestionOption>,
    #[serde(default, rename = "multiSelect")]
    pub multiple: bool,
}

#[derive(Clone, Debug, PartialEq, Deserialize)]
pub struct QuestionOption {
    pub label: String,
    #[serde(default)]
    pub description: String,
}

#[derive(Clone, Debug, PartialEq)]
pub enum Answer {
    /// The id of a [`PermissionOption`].
    Permission(String),
    /// Accept the plan, or keep planning.
    Plan(bool),
    /// Question and answer.
    Questions(Vec<(String, String)>),
}

/// A command the provider understands when a message starts with `/`.
#[derive(Clone, Debug, PartialEq)]
pub struct SlashCommand {
    pub name: String,
    pub description: String,
}

/// What an engine reports while it works.
#[derive(Clone, Debug, PartialEq)]
pub enum Event {
    /// The provider's own id of this conversation.
    Session(String),
    /// The model that really answers.
    Model(String),
    Models(Vec<Model>),
    Commands(Vec<SlashCommand>),
    Title(String),
    /// A message of the user, when an earlier conversation is read again.
    User(String),
    /// More text of the current reply.
    Text(String),
    Thinking(String),
    /// The next text starts a new paragraph of its own.
    TextEnd,
    /// A new step, or more about a known one.
    Tool(ToolCall),
    ToolDone {
        id: String,
        output: String,
        diff: Option<Diff>,
        failed: bool,
    },
    Ask(Request),
    /// The provider no longer waits for an answer.
    AskGone(String),
    /// Tokens the conversation takes up now, and how many fit.
    Context {
        used: u64,
        size: u64,
    },
    /// Plan limits as percentages with their reset time: five hours, seven days.
    Limits(Vec<Limit>),
    /// The answer is complete.
    Done {
        tokens: u64,
        error: Option<String>,
    },
    /// The program ended. With a reason, if it was not asked to.
    Ended(Option<String>),
}

/// Everything an engine needs to start.
#[derive(Clone, Debug)]
pub struct Start {
    pub choice: Choice,
    pub cwd: PathBuf,
    /// The provider's earlier conversation to continue.
    pub session: Option<String>,
    /// Leave that one as it is and continue in a copy.
    pub fork: bool,
    /// Read the earlier conversation instead of continuing it.
    pub replay: bool,
}

#[derive(Clone, Debug, Default, PartialEq)]
pub struct Message {
    pub text: String,
    pub files: Vec<PathBuf>,
}

/// A running provider. Dropping it ends its program.
pub trait Engine: Send {
    fn send(&mut self, message: Message);
    fn answer(&mut self, request: &Request, answer: Answer);
    /// Stops the current answer but keeps the conversation.
    fn interrupt(&mut self);
}

/// Where engines send their events. Wakes the interface each time.
#[derive(Clone)]
pub struct Outbox {
    events: Sender<Event>,
    wake: Arc<dyn Fn() + Send + Sync>,
}

impl Outbox {
    pub fn new(events: Sender<Event>, wake: Arc<dyn Fn() + Send + Sync>) -> Self {
        Self { events, wake }
    }

    fn send(&self, event: Event) {
        if self.events.send(event).is_ok() {
            (self.wake)();
        }
    }
}

fn start(options: Start, history: Vec<(bool, String)>, out: Outbox) -> Result<Box<dyn Engine>, String> {
    Ok(match (options.choice.provider, options.choice.tools_context) {
        (Provider::Claude, _) | (Provider::Local, Some(_)) => Box::new(claude::Claude::start(&options, out)?),
        (Provider::Antigravity, _) => Box::new(acp::Acp::start(&options, out)?),
        (Provider::Local, None) => Box::new(local::Local::start(&options, history, out)?),
    })
}

const IMAGES: [(&str, &str); 5] =
    [("png", "image/png"), ("jpg", "image/jpeg"), ("jpeg", "image/jpeg"), ("gif", "image/gif"), ("webp", "image/webp")];

/// The media type, if this is a picture that models can look at.
pub fn image_type(path: &std::path::Path) -> Option<&'static str> {
    let extension = path.extension()?.to_str()?.to_ascii_lowercase();
    IMAGES.iter().find(|(name, _)| *name == extension).map(|(_, media)| *media)
}

/// A picture as base64, unless it is missing or too large to send.
fn read_image(path: &std::path::Path) -> Option<(&'static str, String)> {
    const LARGEST: u64 = 5 * 1024 * 1024;
    let media = image_type(path)?;
    let small = std::fs::metadata(path).is_ok_and(|meta| meta.len() <= LARGEST);
    small.then(|| std::fs::read(path).ok()).flatten().map(|bytes| (media, base64(&bytes)))
}

fn base64(bytes: &[u8]) -> String {
    const LETTERS: &[u8; 64] = b"ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789+/";
    let mut text = String::with_capacity(bytes.len().div_ceil(3) * 4);
    for chunk in bytes.chunks(3) {
        let bits = chunk.iter().chain([&0, &0]).take(3).fold(0u32, |bits, byte| bits << 8 | u32::from(*byte));
        for place in 0..4 {
            let letter = LETTERS[(bits >> (18 - 6 * place) & 63) as usize] as char;
            text.push(if place <= chunk.len() { letter } else { '=' });
        }
    }
    text
}

/// A text field of a JSON object, or nothing.
pub(crate) fn text<'a>(value: &'a Value, name: &str) -> &'a str {
    value.get(name).and_then(Value::as_str).unwrap_or_default()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn base64_matches_the_standard() {
        let cases = [("", ""), ("f", "Zg=="), ("fo", "Zm8="), ("foo", "Zm9v"), ("foobar", "Zm9vYmFy")];
        for (plain, encoded) in cases {
            assert_eq!(base64(plain.as_bytes()), encoded);
        }
    }
}
