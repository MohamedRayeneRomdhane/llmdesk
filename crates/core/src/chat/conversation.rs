use std::collections::BTreeMap;
use std::fs;
use std::io::{self, BufRead, BufReader, Read, Seek, SeekFrom};
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::sync::mpsc::{self, Receiver, TryRecvError};
use std::thread::JoinHandle;
use std::time::{Duration, Instant, SystemTime};

use serde::{Deserialize, Serialize};
use serde_json::Value;

use super::{
    Answer, Author, Choice, Engine, Event, Item, Message, Mode, Outbox, Outcome, Provider, Request, SlashCommand,
    Start, claude, start, text,
};
use crate::changes::FileChange;
use crate::claude_live::clip;
use crate::copies::Copy;
use crate::history::SessionInfo;
use crate::launch::{Kind, new_uuid};
use crate::models::{Model, display_name};
use crate::paths;
use crate::time::parse_utc;
use crate::usage::Limit;

/// A program that waits this long without work is ended. The next message starts it again.
const IDLE: Duration = Duration::from_secs(4 * 60);
/// How much of a conversation another assistant gets to read when it joins.
const HANDOFF: usize = 60_000;
/// Transcripts can be huge. Older messages stay in the file.
const IMPORT: u64 = 6 * 1024 * 1024;

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Meta {
    pub id: String,
    pub title: String,
    pub cwd: PathBuf,
    pub created: SystemTime,
    pub modified: SystemTime,
    #[serde(default)]
    pub choice: Choice,
    /// Each provider keeps its own copy of the conversation.
    #[serde(default)]
    pub links: BTreeMap<Provider, Link>,
    /// Missing in conversations from before changes could be reviewed.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    reviewed: Option<Reviewed>,
    /// Set while it works in a copy of the project.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub copy: Option<Copy>,
}

/// Up to which item the user has looked at changes: of all files, and of single ones.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
struct Reviewed {
    all: usize,
    files: BTreeMap<String, usize>,
}

impl Meta {
    /// The folder the user chose, even while the work happens in a copy of it.
    pub fn project(&self) -> &Path {
        self.copy.as_ref().map_or(&self.cwd, |copy| &copy.origin)
    }

    /// Goes on in the project itself. Assistants keep sessions by folder, so they start new ones.
    pub fn leave_copy(&mut self) {
        if let Some(copy) = self.copy.take() {
            self.cwd = copy.origin;
            self.links.clear();
        }
    }

    /// The providers' sessions that belong to this conversation alone.
    pub fn sessions(&self) -> impl Iterator<Item = &str> {
        self.links.values().filter(|link| !link.fork).map(|link| link.session.as_str())
    }
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Link {
    /// The provider's id for its copy.
    pub session: String,
    /// How many items it knows. The rest is told to it with the next message.
    seen: usize,
    /// Belongs to another program too, so continue in a copy.
    #[serde(default)]
    fork: bool,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum State {
    Idle,
    Working,
    /// Needs an answer from the user.
    Waiting,
}

enum Running {
    No,
    Starting(Receiver<Result<Box<dyn Engine>, String>>, Vec<Message>),
    Yes(Box<dyn Engine>),
}

#[derive(Clone, Copy, PartialEq)]
enum Open {
    Nothing,
    Text,
    Thinking,
}

pub struct Conversation {
    pub meta: Meta,
    pub items: Vec<Item>,
    pub requests: Vec<Request>,
    /// Written while the assistant was busy. Sent when it is done.
    pub queue: Vec<Message>,
    pub commands: Vec<SlashCommand>,
    /// Reported by the provider, for pickers.
    pub models: Option<(Provider, Vec<Model>)>,
    /// New plan limits, until the interface takes them.
    pub limits: Vec<Limit>,
    /// Tokens in use and their limit. Zero means unknown.
    pub context: (u64, u64),
    /// Changes with every change of the items, so that drawn text can be reused.
    pub version: u64,
    running: Running,
    /// What the running engine was started with.
    started_with: Choice,
    events: Option<Receiver<Event>>,
    wake: Arc<dyn Fn() + Send + Sync>,
    busy: Option<Instant>,
    last_used: Instant,
    open: Open,
    model: Option<String>,
    unsaved: bool,
}

impl Conversation {
    pub fn new(cwd: PathBuf, choice: Choice, wake: Arc<dyn Fn() + Send + Sync>) -> Self {
        let now = SystemTime::now();
        let (title, links) = (String::new(), BTreeMap::new());
        let id = new_uuid();
        let meta = Meta { id, title, cwd, created: now, modified: now, choice, links, reviewed: None, copy: None };
        Self::with(meta, Vec::new(), wake)
    }

    pub fn with(mut meta: Meta, items: Vec<Item>, wake: Arc<dyn Fn() + Send + Sync>) -> Self {
        // Nobody wants to go through everything from before this was recorded.
        meta.reviewed.get_or_insert_with(|| Reviewed { all: items.len(), ..Reviewed::default() });
        if meta.copy.as_ref().is_some_and(|copy| !copy.root.exists()) {
            meta.leave_copy();
        }
        Self {
            started_with: meta.choice.clone(),
            meta,
            items,
            requests: Vec::new(),
            queue: Vec::new(),
            commands: Vec::new(),
            models: None,
            limits: Vec::new(),
            context: (0, 0),
            version: 0,
            running: Running::No,
            events: None,
            wake,
            busy: None,
            last_used: Instant::now(),
            open: Open::Nothing,
            model: None,
            unsaved: false,
        }
    }

    /// Continues a session of one of the providers. `shared` when another program has it open.
    pub fn adopt(info: &SessionInfo, items: Vec<Item>, shared: bool, wake: Arc<dyn Fn() + Send + Sync>) -> Self {
        let provider = Provider::of(info.kind).unwrap_or(Provider::Claude);
        let choice = Choice { provider, ..Choice::default() };
        let mut conversation = Self::new(info.cwd.clone(), choice, wake);
        // The same conversation as before, so pins and names stay with it.
        conversation.meta.id.clone_from(&info.id);
        conversation.meta.title.clone_from(&info.title);
        conversation.meta.modified = info.modified;
        let link = Link { session: info.id.clone(), seen: items.len(), fork: shared };
        conversation.meta.links.insert(provider, link);
        conversation.items = items;
        conversation.keep(None);
        conversation.unsaved = false;
        conversation
    }

    /// A new conversation that begins like this one. Assistants read the earlier part when they join.
    pub fn branch(&self, items: usize) -> Self {
        let mut branch = Self::new(self.meta.cwd.clone(), self.meta.choice.clone(), self.wake.clone());
        branch.meta.title.clone_from(&self.meta.title);
        branch.items = self.items[..items.min(self.items.len())].to_vec();
        branch.meta.reviewed = self.meta.reviewed.clone().map(|mut reviewed| {
            let items = branch.items.len();
            reviewed.all = reviewed.all.min(items);
            reviewed.files.values_mut().for_each(|seen| *seen = (*seen).min(items));
            reviewed
        });
        branch.meta.copy.clone_from(&self.meta.copy);
        branch.unsaved = true;
        branch
    }

    /// The same conversation under a new name. Providers continue in copies of their own, so that
    /// another window can go on with the original.
    pub fn copy(&self) -> Self {
        let mut copy = self.branch(self.items.len());
        copy.meta.links.clone_from(&self.meta.links);
        copy.meta.links.values_mut().for_each(|link| link.fork = true);
        copy
    }

    pub fn state(&self) -> State {
        match (self.requests.is_empty(), self.busy) {
            (false, _) => State::Waiting,
            (true, Some(_)) => State::Working,
            (true, None) => State::Idle,
        }
    }

    /// How long the current answer has taken.
    pub fn elapsed(&self) -> Duration {
        self.busy.map(|since| since.elapsed()).unwrap_or_default()
    }

    /// The program still loads, which for large local models can take minutes.
    pub fn is_starting(&self) -> bool {
        matches!(self.running, Running::Starting(..))
    }

    /// The session ids the providers know this conversation by.
    pub fn sessions(&self) -> impl Iterator<Item = &str> {
        self.meta.sessions()
    }

    /// The next message continues in a copy, because another program has the original open.
    pub fn will_fork(&self) -> bool {
        self.meta.links.get(&self.meta.choice.provider).is_some_and(|link| link.fork)
    }

    pub fn has_engine(&self) -> bool {
        !matches!(self.running, Running::No)
    }

    /// The last step, for lists.
    pub fn activity(&self) -> String {
        match self.state() {
            State::Waiting => "Needs your answer".into(),
            State::Idle => match self.items.iter().rev().find(|item| !matches!(item, Item::Done { .. })) {
                Some(Item::Reply { text, .. }) => clip(&text.replace("**", "").replace('`', "")),
                Some(Item::Notice { text, .. }) => clip(text),
                _ => String::new(),
            },
            State::Working => match self.items.last() {
                Some(Item::Tool(call)) if call.outcome == Outcome::Running => call.label(),
                Some(Item::Reply { .. }) => "Writing".into(),
                _ if self.is_starting() => "Starting".into(),
                _ => "Thinking".into(),
            },
        }
    }

    // ---- what the user does ----

    pub fn send(&mut self, message: Message) {
        if self.busy.is_some() {
            self.queue.push(message);
            return;
        }
        if self.meta.title.is_empty() {
            self.meta.title = headline(&message.text);
            if let (true, Some(file)) = (self.meta.title.is_empty(), message.files.first()) {
                self.meta.title = crate::paths::short_name(file);
            }
        }
        let handoff = self.handoff();
        let history = self.history();
        let now = SystemTime::now();
        self.items.push(Item::User { text: message.text.clone(), files: message.files.clone(), at: now });
        self.meta.modified = now;
        self.touch();
        (self.busy, self.last_used) = (Some(Instant::now()), Instant::now());
        self.open = Open::Nothing;

        // The slash must stay in front, or the provider would not see a command.
        let command =
            message.text.starts_with('/') && self.commands.iter().any(|c| message.text[1..].starts_with(&c.name));
        let text = match handoff {
            Some(earlier) if !command => format!("{earlier}\n\n{}", message.text),
            _ => message.text,
        };
        let message = Message { text, files: message.files };
        match &mut self.running {
            Running::Yes(engine) if self.started_with == self.meta.choice => engine.send(message),
            _ => self.launch(message, history),
        }
    }

    fn launch(&mut self, first: Message, history: Vec<(bool, String)>) {
        let previous = std::mem::replace(&mut self.running, Running::No);
        let choice = self.meta.choice.clone();
        let link = self.meta.links.get(&choice.provider);
        let options = Start {
            cwd: self.meta.cwd.clone(),
            session: link.map(|link| link.session.clone()),
            fork: link.is_some_and(|link| link.fork),
            replay: false,
            choice: choice.clone(),
        };
        let (events, receiver) = mpsc::channel();
        let outbox = Outbox::new(events, self.wake.clone());
        let (tx, result) = mpsc::channel();
        let wake = self.wake.clone();
        std::thread::spawn(move || {
            // The old program must be gone before another one may continue the same session.
            drop(previous);
            let _ = tx.send(start(options, history, outbox));
            wake();
        });
        self.events = Some(receiver);
        self.running = Running::Starting(result, vec![first]);
        self.started_with = choice;
        // Each model has its own limit.
        self.context = (0, 0);
        self.model = None;
    }

    pub fn answer(&mut self, id: &str, answer: Answer) {
        let Some(index) = self.requests.iter().position(|request| request.id == id) else { return };
        let request = self.requests.remove(index);
        if answer == Answer::Plan(true) && self.meta.choice.mode == Mode::Plan {
            // The program leaves plan mode by itself. Starting it again would put it back.
            self.meta.choice.mode = Mode::Ask;
            self.started_with.mode = Mode::Ask;
        }
        if let Running::Yes(engine) = &mut self.running {
            engine.answer(&request, answer);
        }
    }

    pub fn interrupt(&mut self) {
        self.requests.clear();
        match &mut self.running {
            Running::Yes(engine) => engine.interrupt(),
            Running::Starting(_, waiting) => {
                waiting.clear();
                self.finish(0, None);
            }
            Running::No => self.finish(0, None),
        }
    }

    // ---- what the provider does ----

    /// Applies news. Returns whether there was any.
    pub fn poll(&mut self) -> bool {
        let before = self.version;
        if let Running::Starting(result, _) = &self.running
            && let Ok(result) = result.try_recv()
        {
            let Running::Starting(_, waiting) = std::mem::replace(&mut self.running, Running::No) else {
                unreachable!()
            };
            match result {
                Ok(mut engine) => {
                    waiting.into_iter().for_each(|message| engine.send(message));
                    self.running = Running::Yes(engine);
                }
                Err(error) => self.ended(Some(error)),
            }
            self.touch();
        }
        while let Some(events) = &self.events {
            match events.try_recv() {
                Ok(event) => self.apply(event),
                Err(TryRecvError::Empty) => break,
                Err(TryRecvError::Disconnected) => self.events = None,
            }
        }
        if self.busy.is_none() && self.has_engine() && self.last_used.elapsed() > IDLE {
            let idle = std::mem::replace(&mut self.running, Running::No);
            std::thread::spawn(move || drop(idle));
        }
        self.version != before
    }

    /// Shows what another program added meanwhile to a conversation it has open.
    pub fn follow(&mut self, items: Vec<Item>) {
        if self.busy.is_none() && self.will_fork() && self.items != items {
            if let Some(link) = self.meta.links.get_mut(&self.meta.choice.provider) {
                link.seen = items.len();
            }
            self.items = items;
            // The other window looks after its own changes.
            self.keep(None);
        }
    }

    // ---- changed files ----

    /// Files with changes the user has not decided about, in the order they were first changed.
    pub fn changes(&self) -> Vec<FileChange> {
        let reviewed = self.meta.reviewed.clone().unwrap_or_default();
        let mut found: Vec<FileChange> = Vec::new();
        for (index, item) in self.items.iter().enumerate().skip(reviewed.all) {
            let Item::Tool(call) = item else { continue };
            let Some(diff) = call.diff.as_ref().filter(|diff| !diff.path.is_empty()) else { continue };
            if call.outcome != Outcome::Done {
                continue;
            }
            let path = paths::normalize(&self.meta.cwd.join(&diff.path).to_string_lossy());
            if reviewed.files.get(&key(&path)).is_some_and(|seen| index < *seen) {
                continue;
            }
            match found.iter_mut().find(|known| paths::same_folder(&known.path, &path)) {
                Some(known) => known.edits.push(diff.clone()),
                None => found.push(FileChange { path, edits: vec![diff.clone()] }),
            }
        }
        found
    }

    /// The user decided about the changes of this file so far, or of all.
    pub fn keep(&mut self, file: Option<&Path>) {
        let items = self.items.len();
        let reviewed = self.meta.reviewed.get_or_insert_default();
        match file {
            Some(file) => drop(reviewed.files.insert(key(file), items)),
            None => *reviewed = Reviewed { all: items, ..Reviewed::default() },
        }
        self.touch();
    }

    /// Its program, to be ended before something else needs the folder. Only while nothing runs.
    pub fn let_go(&mut self) -> Option<Box<dyn Engine>> {
        if self.busy.is_some() {
            return None;
        }
        match std::mem::replace(&mut self.running, Running::No) {
            Running::Yes(engine) => Some(engine),
            _ => None,
        }
    }

    /// After a change of `meta` from outside.
    pub fn changed(&mut self) {
        self.touch();
    }

    pub fn rename(&mut self, title: &str) {
        self.meta.title = title.to_owned();
        self.touch();
    }

    fn touch(&mut self) {
        self.version += 1;
        self.unsaved = true;
    }

    fn author(&self) -> Author {
        let choice = &self.started_with;
        Author { provider: choice.provider, model: self.model.clone().or_else(|| choice.model.clone()) }
    }

    fn apply(&mut self, event: Event) {
        match event {
            Event::User(text) => {
                self.open = Open::Nothing;
                self.items.push(Item::User { text, files: Vec::new(), at: self.meta.modified });
            }
            Event::Text(more) if more.is_empty() && self.open != Open::Text => return,
            Event::Text(more) => match self.items.last_mut().filter(|_| self.open == Open::Text) {
                Some(Item::Reply { text, .. }) => text.push_str(&more),
                _ => {
                    self.open = Open::Text;
                    self.items.push(Item::Reply { text: more.trim_start().to_owned(), by: self.author() });
                }
            },
            Event::Thinking(more) if more.is_empty() => return,
            Event::Thinking(more) => match self.items.last_mut().filter(|_| self.open == Open::Thinking) {
                Some(Item::Thinking { text }) => text.push_str(&more),
                _ => {
                    self.open = Open::Thinking;
                    self.items.push(Item::Thinking { text: more });
                }
            },
            Event::TextEnd => {
                self.open = Open::Nothing;
                return;
            }
            Event::Tool(call) => {
                self.open = Open::Nothing;
                match self.step(&call.id) {
                    Some(known) => {
                        let (outcome, output) = (known.outcome, std::mem::take(&mut known.output));
                        *known = super::ToolCall { outcome: outcome.max_by_progress(call.outcome), output, ..call };
                    }
                    None => self.items.push(Item::Tool(Box::new(call))),
                }
            }
            Event::ToolDone { id, output, diff, failed } => {
                let Some(call) = self.step(&id) else { return };
                call.outcome = if failed { Outcome::Failed } else { Outcome::Done };
                call.output = output;
                if diff.is_some() {
                    call.diff = diff;
                }
            }
            Event::Ask(request) => self.requests.push(request),
            Event::AskGone(id) => self.requests.retain(|request| request.id != id),
            Event::Session(session) if !session.is_empty() => {
                let seen = self.meta.links.get(&self.started_with.provider).map_or(0, |link| link.seen);
                let link = Link { session, seen, fork: false };
                self.meta.links.insert(self.started_with.provider, link);
            }
            Event::Session(_) => return,
            Event::Model(model) => self.model = Some(model),
            Event::Models(models) => self.models = Some((self.started_with.provider, models)),
            Event::Commands(commands) => self.commands = commands,
            // A name the user gave is kept elsewhere and wins anyway. Whoever joins later only
            // knows a part of the conversation, so the name stays.
            Event::Title(title) if !title.is_empty() && self.meta.links.len() < 2 => self.meta.title = title,
            Event::Title(_) => return,
            Event::Context { used, size } => {
                self.context = (used, if size > 0 { size } else { self.context.1 });
            }
            Event::Limits(limits) => self.limits = limits,
            Event::Done { tokens, error } => self.finish(tokens, error),
            Event::Ended(reason) => self.ended(reason),
        }
        self.touch();
    }

    fn step(&mut self, id: &str) -> Option<&mut super::ToolCall> {
        self.items.iter_mut().rev().find_map(|item| match item {
            Item::Tool(call) if call.id == id => Some(&mut **call),
            _ => None,
        })
    }

    fn finish(&mut self, tokens: u64, error: Option<String>) {
        let seconds = self.elapsed().as_secs();
        self.settle();
        if let Some(error) = error {
            self.items.push(Item::Notice { text: error, error: true });
        } else if self.busy.is_some() {
            self.items.push(Item::Done { by: self.author(), seconds, tokens, at: SystemTime::now() });
        }
        (self.busy, self.last_used) = (None, Instant::now());
        self.meta.modified = SystemTime::now();
        let seen = self.items.len();
        if let Some(link) = self.meta.links.get_mut(&self.started_with.provider) {
            link.seen = seen;
        }
        self.touch();
        if !self.queue.is_empty() {
            let next = self.queue.remove(0);
            self.send(next);
        }
    }

    pub fn is_unsaved(&self) -> bool {
        self.unsaved
    }

    /// Nothing runs any more, whatever the last news said.
    fn settle(&mut self) {
        self.open = Open::Nothing;
        self.requests.clear();
        for item in &mut self.items {
            if let Item::Tool(call) = item
                && call.outcome == Outcome::Running
            {
                call.outcome = Outcome::Done;
            }
        }
    }

    fn ended(&mut self, reason: Option<String>) {
        self.running = Running::No;
        if self.busy.is_some() {
            let name = self.started_with.provider.label();
            self.queue.clear();
            self.finish(0, Some(reason.unwrap_or_else(|| format!("{name} stopped unexpectedly."))));
        }
    }

    // ---- several assistants in one conversation ----

    /// What the chosen provider missed, as text for its next message.
    fn handoff(&self) -> Option<String> {
        let provider = self.meta.choice.provider;
        // Plain local conversations get every message as it was said.
        if provider == Provider::Local && self.meta.choice.tools_context.is_none() {
            return None;
        }
        let seen = self.meta.links.get(&provider).map_or(0, |link| link.seen).min(self.items.len());
        let missed = self.transcript(&self.items[seen..]);
        // A smaller context must also hold the instructions and the work to come.
        let most = self.meta.choice.tools_context.map_or(HANDOFF, |tokens| (tokens as usize).min(HANDOFF));
        (!missed.is_empty()).then(|| {
            let missed = tail(&missed, most);
            format!(
                "<earlier-conversation>\nThe user also talked with other AI assistants in this conversation. This is \
                 what you have not seen yet. Continue from here as if you had been part of it.\n\n{missed}\n\
                 </earlier-conversation>"
            )
        })
    }

    fn transcript(&self, items: &[Item]) -> String {
        let mut text = String::new();
        for item in items {
            match item {
                Item::User { text: words, files, .. } => {
                    text += &format!("User: {words}\n");
                    files.iter().for_each(|file| text += &format!("[attached {}]\n", file.display()));
                }
                Item::Reply { text: words, by } => {
                    let name = by.model.as_deref().map_or_else(|| by.provider.label().to_owned(), display_name);
                    text += &format!("{name}: {words}\n");
                }
                Item::Tool(call) if call.parent.is_none() => text += &format!("[{}]\n", call.label()),
                _ => {}
            }
        }
        text
    }

    /// The conversation as plain messages, for models that keep no history of their own.
    fn history(&self) -> Vec<(bool, String)> {
        let mut messages: Vec<(bool, String)> = Vec::new();
        for item in &self.items {
            let (user, words) = match item {
                Item::User { text, .. } => (true, text),
                Item::Reply { text, .. } => (false, text),
                _ => continue,
            };
            match messages.last_mut() {
                Some((same, text)) if *same == user => *text += &format!("\n\n{words}"),
                _ => messages.push((user, words.clone())),
            }
        }
        messages
    }

    pub fn to_markdown(&self) -> String {
        let mut text = format!("# {}\n", self.meta.title);
        for item in &self.items {
            match item {
                Item::User { text: words, .. } => text += &format!("\n## You\n\n{words}\n"),
                Item::Reply { text: words, by } => {
                    let name = by.model.as_deref().map_or_else(|| by.provider.label().to_owned(), display_name);
                    text += &format!("\n## {name}\n\n{words}\n");
                }
                Item::Tool(call) if call.parent.is_none() => text += &format!("\n- {}\n", call.label()),
                _ => {}
            }
        }
        text
    }
}

fn key(path: &Path) -> String {
    path.to_string_lossy().to_lowercase()
}

impl Outcome {
    /// Late news about a finished step must not make it look busy again.
    fn max_by_progress(self, other: Self) -> Self {
        if self == Self::Running { other } else { self }
    }
}

/// The last `most` bytes, from the start of a line.
fn tail(text: &str, most: usize) -> &str {
    if text.len() <= most {
        return text;
    }
    let mut from = text.len() - most;
    while !text.is_char_boundary(from) {
        from += 1;
    }
    text[from..].split_once('\n').map_or(&text[from..], |(_, rest)| rest)
}

/// Reads an earlier session of a provider. Takes a moment, so call it from a background thread.
pub fn import(info: &SessionInfo) -> Result<Vec<Item>, String> {
    match info.kind {
        Kind::Antigravity => import_antigravity(info),
        _ => import_claude(info),
    }
}

fn silent() -> Arc<dyn Fn() + Send + Sync> {
    Arc::new(|| {})
}

fn import_claude(info: &SessionInfo) -> Result<Vec<Item>, String> {
    let path =
        crate::claude::transcript(&crate::claude::projects_dir(), &info.id).ok_or("The session was not found.")?;
    read_transcript(&path).map_err(|error| format!("The session could not be read: {error}"))
}

fn read_transcript(path: &Path) -> io::Result<Vec<Item>> {
    let mut file = fs::File::open(path)?;
    let length = file.metadata()?.len();
    let mut conversation =
        Conversation::new(PathBuf::new(), Choice { provider: Provider::Claude, ..Choice::default() }, silent());
    if length > IMPORT {
        file.seek(SeekFrom::Start(length - IMPORT))?;
        let text = "Earlier messages are not shown here. Claude still remembers them.".into();
        conversation.items.push(Item::Notice { text, error: false });
    }
    for line in BufReader::new(file.take(IMPORT)).split(b'\n') {
        // The first line can be cut off, which makes it invalid.
        let Ok(record) = serde_json::from_slice::<Value>(&line?) else { continue };
        let flag = |name: &str| record[name].as_bool().unwrap_or_default();
        if flag("isMeta") || flag("isSidechain") || flag("isCompactSummary") {
            continue;
        }
        let message = &record["message"];
        if text(&record, "type") == "assistant" {
            conversation.model = message["model"].as_str().filter(|model| !model.starts_with('<')).map(str::to_owned);
        }
        if text(&record, "type") == "user" {
            let at = parse_utc(text(&record, "timestamp")).unwrap_or(SystemTime::UNIX_EPOCH);
            let mut words: Vec<&str> = message["content"].as_str().into_iter().collect();
            let parts = message["content"].as_array().into_iter().flatten();
            words.extend(parts.filter(|part| text(part, "type") == "text").map(|part| text(part, "text")));
            // Claude Code adds its own notes to the conversation in tags or brackets.
            words.retain(|words| {
                let words = words.trim_start();
                !words.is_empty() && !words.starts_with('<') && !words.starts_with("[Request interrupted")
            });
            if !words.is_empty() {
                conversation.items.push(Item::User { text: words.join("\n\n"), files: Vec::new(), at });
            }
        }
        claude::content(&record, false).into_iter().for_each(|event| conversation.apply(event));
    }
    conversation.settle();
    Ok(conversation.items)
}

fn import_antigravity(info: &SessionInfo) -> Result<Vec<Item>, String> {
    let choice = Choice { provider: Provider::Antigravity, ..Choice::default() };
    let mut conversation = Conversation::new(info.cwd.clone(), choice.clone(), silent());
    conversation.meta.modified = info.modified;
    let (events, receiver) = mpsc::channel();
    let options = Start { choice, cwd: info.cwd.clone(), session: Some(info.id.clone()), fork: false, replay: true };
    let _engine = start(options, Vec::new(), Outbox::new(events, silent()))?;
    loop {
        match receiver.recv_timeout(Duration::from_secs(30)) {
            Ok(Event::Done { error: None, .. }) => break,
            Ok(Event::Done { error: Some(error), .. } | Event::Ended(Some(error))) => return Err(error),
            Ok(Event::Ended(None)) | Err(_) => return Err("Antigravity did not open this conversation.".into()),
            Ok(event) => conversation.apply(event),
        }
    }
    conversation.settle();
    Ok(conversation.items)
}

// ---- saving ----

type Job = (PathBuf, Option<(Meta, Vec<Item>)>);

/// Conversations on disk: one file each, whose first line alone is enough for lists.
pub struct Store {
    dir: PathBuf,
    jobs: Option<mpsc::Sender<Job>>,
    writer: Option<JoinHandle<()>>,
}

impl Store {
    pub fn open(dir: PathBuf) -> Self {
        let (jobs, queue) = mpsc::channel::<Job>();
        let writer = std::thread::spawn(move || {
            for (path, content) in queue {
                let _ = match content {
                    Some((meta, items)) => write(&path, &meta, &items),
                    None => fs::remove_file(path),
                };
            }
        });
        Self { dir, jobs: Some(jobs), writer: Some(writer) }
    }

    fn path(&self, id: &str) -> PathBuf {
        self.dir.join(format!("{id}.json"))
    }

    pub fn list(&self) -> Vec<Meta> {
        let files = fs::read_dir(&self.dir).into_iter().flatten().flatten().map(|entry| entry.path());
        files.filter(|path| path.extension().is_some_and(|e| e == "json")).filter_map(|path| read_meta(&path)).collect()
    }

    pub fn load(&self, id: &str) -> Option<(Meta, Vec<Item>)> {
        let text = fs::read_to_string(self.path(id)).ok()?;
        let (meta, items) = text.split_once('\n')?;
        Some((serde_json::from_str(meta).ok()?, serde_json::from_str(items).ok()?))
    }

    /// Saves in the background, if something changed. Empty conversations are not worth keeping.
    pub fn save(&self, conversation: &mut Conversation) {
        if std::mem::take(&mut conversation.unsaved) && !conversation.items.is_empty() {
            let content = (conversation.meta.clone(), conversation.items.clone());
            self.hand_over(&conversation.meta.id, Some(content));
        }
    }

    pub fn delete(&self, id: &str) {
        self.hand_over(id, None);
    }

    fn hand_over(&self, id: &str, content: Option<(Meta, Vec<Item>)>) {
        if let Some(jobs) = &self.jobs {
            let _ = jobs.send((self.path(id), content));
        }
    }
}

impl Drop for Store {
    fn drop(&mut self) {
        // Everything handed over is written before the program ends.
        self.jobs.take();
        if let Some(writer) = self.writer.take() {
            let _ = writer.join();
        }
    }
}

fn read_meta(path: &Path) -> Option<Meta> {
    let mut line = String::new();
    BufReader::new(fs::File::open(path).ok()?).read_line(&mut line).ok()?;
    serde_json::from_str(&line).ok()
}

fn write(path: &Path, meta: &Meta, items: &[Item]) -> io::Result<()> {
    if let Some(dir) = path.parent() {
        fs::create_dir_all(dir)?;
    }
    let partial = path.with_extension("new");
    fs::write(&partial, format!("{}\n{}", serde_json::to_string(meta)?, serde_json::to_string(items)?))?;
    fs::rename(partial, path)
}

/// A title from a message: its start, cut between words.
pub fn headline(text: &str) -> String {
    const LONGEST: usize = 60;
    let line = text.lines().map(str::trim).find(|line| !line.is_empty()).unwrap_or_default();
    // The first sentence, if there are several.
    let line = line.split_inclusive(['.', '?', '!']).next().filter(|s| s.len() > 15).unwrap_or(line);
    let line = line.trim_end_matches(['.', ':']);
    let Some((cut, _)) = line.char_indices().nth(LONGEST) else { return line.to_owned() };
    let start = &line[..cut];
    let end = start.rfind(' ').filter(|at| *at > LONGEST / 2).unwrap_or(cut);
    format!("{}…", start[..end].trim_end_matches([',', ' ']))
}

#[cfg(test)]
mod tests {
    #[test]
    fn titles_end_between_words() {
        use super::headline;
        assert_eq!(headline("\nFix the login. Then deploy it."), "Fix the login. Then deploy it");
        assert_eq!(headline("Why is the login so slow? Please fix it."), "Why is the login so slow?");
        let long = headline("Create a file that contains every single word of the dictionary, sorted by length");
        assert_eq!(long, "Create a file that contains every single word of the…");
    }

    use serde_json::json;

    use super::*;
    use crate::testing::TempDir;

    fn conversation(provider: Provider) -> Conversation {
        Conversation::new(PathBuf::from("."), Choice { provider, ..Choice::default() }, silent())
    }

    fn says(conversation: &mut Conversation, provider: Provider, question: &str, answer: &str) {
        conversation.started_with.provider = provider;
        conversation.items.push(Item::User { text: question.into(), files: Vec::new(), at: SystemTime::UNIX_EPOCH });
        conversation.busy = Some(Instant::now());
        conversation.apply(Event::Session(format!("{provider:?}")));
        conversation.apply(Event::Text(answer.into()));
        conversation.apply(Event::Done { tokens: 1, error: None });
    }

    #[test]
    fn pieces_join_into_replies_and_steps_split_them() {
        let mut chat = conversation(Provider::Claude);
        let step = super::super::ToolCall { id: "t".into(), verb: "Read".into(), ..Default::default() };
        for event in [
            Event::Text("Hel".into()),
            Event::Text("lo".into()),
            Event::TextEnd,
            Event::Tool(step),
            Event::ToolDone { id: "t".into(), output: "x".into(), diff: None, failed: true },
            Event::Text("Bye".into()),
        ] {
            chat.apply(event);
        }
        let texts = chat.items.iter().map(|item| match item {
            Item::Reply { text, .. } => text.as_str(),
            Item::Tool(call) if call.outcome == Outcome::Failed => "failed",
            _ => "?",
        });
        let texts: Vec<&str> = texts.collect();
        assert_eq!(texts, ["Hello", "failed", "Bye"]);
    }

    #[test]
    fn a_new_assistant_reads_only_what_it_missed() {
        let mut chat = conversation(Provider::Claude);
        assert_eq!(chat.handoff(), None);
        says(&mut chat, Provider::Claude, "first", "from claude");
        assert_eq!(chat.handoff(), None);

        chat.meta.choice.provider = Provider::Antigravity;
        let handoff = chat.handoff().unwrap();
        assert!(handoff.contains("User: first") && handoff.contains("Claude: from claude"));

        says(&mut chat, Provider::Antigravity, "second", "from gemini");
        assert_eq!(chat.handoff(), None);
        chat.meta.choice.provider = Provider::Claude;
        let handoff = chat.handoff().unwrap();
        assert!(!handoff.contains("first") && handoff.contains("Gemini: from gemini"));

        chat.meta.choice.provider = Provider::Local;
        assert_eq!(chat.handoff(), None);
        assert_eq!(chat.history().len(), 4);
        chat.meta.choice.tools_context = Some(40_000);
        assert!(chat.handoff().unwrap().contains("from claude"));
    }

    #[test]
    fn branches_start_over_with_every_provider() {
        let mut chat = conversation(Provider::Claude);
        says(&mut chat, Provider::Claude, "first", "one");
        says(&mut chat, Provider::Claude, "second", "two");
        let branch = chat.branch(3);
        assert!(branch.meta.links.is_empty() && branch.meta.id != chat.meta.id);
        let handoff = branch.handoff().unwrap();
        assert!(handoff.contains("one") && !handoff.contains("two"));
    }

    #[test]
    fn saved_conversations_come_back() {
        let dir = TempDir::new("chats");
        let mut chat = conversation(Provider::Claude);
        says(&mut chat, Provider::Claude, "question", "answer");
        let store = Store::open(dir.path().to_owned());
        store.save(&mut chat);
        store.save(&mut conversation(Provider::Claude));
        drop(store);

        let store = Store::open(dir.path().to_owned());
        assert_eq!(store.list(), [chat.meta.clone()]);
        assert_eq!(store.load(&chat.meta.id).unwrap(), (chat.meta.clone(), chat.items.clone()));
        store.delete(&chat.meta.id);
        drop(store);
        assert!(Store::open(dir.path().to_owned()).list().is_empty());
    }

    #[test]
    fn transcripts_become_conversations() {
        let dir = TempDir::new("import");
        let path = dir.path().join("s.jsonl");
        let tool = json!({"type": "tool_use", "id": "t", "name": "Read", "input": {"file_path": "a.rs"}});
        let result = json!({"type": "tool_result", "tool_use_id": "t", "content": "code"});
        let reply = json!({"type": "text", "text": "Done"});
        let records = [
            json!({"type": "user", "message": {"content": "Fix it"}, "timestamp": "2026-12-13T01:00:00Z"}),
            json!({"type": "user", "isMeta": true, "message": {"content": "hidden"}}),
            json!({"type": "user", "message": {"content": "<command-name>x</command-name>"}}),
            json!({"type": "assistant", "message": {"model": "claude-opus-5-5", "content": [tool]}}),
            json!({"type": "user", "message": {"content": [result]}}),
            json!({"type": "assistant", "isSidechain": true, "message": {"content": [reply]}}),
            json!({"type": "assistant", "message": {"model": "claude-opus-5-5", "content": [reply]}}),
        ];
        let lines: Vec<String> = records.iter().map(Value::to_string).collect();
        fs::write(&path, lines.join("\n")).unwrap();
        let items = read_transcript(&path).unwrap();
        assert_eq!(items.len(), 3, "{items:?}");
        assert!(matches!(&items[0], Item::User { text, .. } if text == "Fix it"));
        assert!(matches!(&items[1], Item::Tool(call) if call.output == "code" && call.outcome == Outcome::Done));
        assert!(matches!(&items[2], Item::Reply { by, .. } if by.model.as_deref() == Some("claude-opus-5-5")));
    }

    #[test]
    fn messages_wait_while_the_assistant_is_busy() {
        let mut chat = conversation(Provider::Claude);
        chat.busy = Some(Instant::now());
        chat.send(Message { text: "later".into(), files: Vec::new() });
        assert_eq!((chat.queue.len(), chat.items.len(), chat.state()), (1, 0, State::Working));
    }
}
