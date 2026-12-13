//! Local models, through Ollama's HTTP interface on this computer.
//!
//! The few requests needed are plain HTTP to a local address, so this speaks it directly instead of
//! bringing in an HTTP library.

use std::collections::HashMap;
use std::io::{self, BufRead, BufReader, Read, Write};
use std::net::{Shutdown, TcpStream, ToSocketAddrs};
use std::sync::{Arc, Mutex};
use std::time::Duration;

use serde::Deserialize;
use serde::de::DeserializeOwned;
use serde_json::{Value, json};

use crate::models::Effort;

/// Claude Code's first request alone is about 20,000 tokens. Ollama recommends 64k for real work.
const CLAUDE_CONTEXT: u32 = 65_536;
const CLAUDE_MINIMUM: u32 = 32_768;

const QUICK: Duration = Duration::from_secs(8);
/// Loading a large model from disk can take minutes.
const PATIENT: Duration = Duration::from_secs(15 * 60);

#[derive(Clone, Debug, PartialEq)]
pub struct LocalModel {
    pub name: String,
    /// On disk, in bytes. Close to what it needs in memory, without the conversation.
    pub size: u64,
    /// Such as "8.0B".
    pub parameters: String,
    pub quantization: String,
    /// The most the model was made for.
    pub max_context: u32,
    /// Set in the model itself. Without it Ollama picks a size, usually too small for agents.
    pub context: Option<u32>,
    pub chat: bool,
    pub tools: bool,
    pub thinking: Vec<Effort>,
    /// Runs on Ollama's servers instead of this computer.
    pub remote: bool,
    pub loaded: Option<Loaded>,
}

#[derive(Clone, Debug, PartialEq)]
pub struct Loaded {
    /// Bytes in memory, all together.
    pub size: u64,
    /// The part of it in graphics memory.
    pub on_gpu: u64,
    pub context: u32,
}

impl LocalModel {
    /// The context Claude Code can count on, if it can use this model as it is.
    pub fn claude_context(&self) -> Option<u32> {
        self.context.filter(|context| self.tools && *context >= CLAUDE_MINIMUM)
    }

    /// Why Claude Code cannot use this model as it is.
    pub fn claude_problem(&self) -> Option<&'static str> {
        match () {
            () if !self.tools => Some("This model cannot use tools, which Claude Code depends on."),
            () if self.max_context < CLAUDE_MINIMUM => Some("This model's context is too small for Claude Code."),
            () if self.claude_context().is_none() => Some("Its context must be enlarged first."),
            () => None,
        }
    }

    /// Whether a copy with a larger context would work.
    pub fn can_prepare(&self) -> bool {
        self.tools && !self.remote && self.max_context >= CLAUDE_MINIMUM && self.claude_context().is_none()
    }

    pub fn prepared_context(&self) -> u32 {
        self.max_context.min(CLAUDE_CONTEXT)
    }

    fn prepared_name(&self) -> String {
        let name = self.name.strip_suffix(":latest").unwrap_or(&self.name);
        let separator = if name.contains(':') { '-' } else { ':' };
        format!("{name}{separator}{}k", self.prepared_context() / 1024)
    }
}

/// Where Ollama listens: the same `OLLAMA_HOST` its own tools use.
pub fn address() -> String {
    parse_address(&std::env::var("OLLAMA_HOST").unwrap_or_default())
}

fn parse_address(host: &str) -> String {
    let host = host.trim().trim_start_matches("http://").split('/').next().unwrap_or_default();
    let (name, port) = host.rsplit_once(':').unwrap_or((host, "11434"));
    // "All addresses" is something to listen on, not to connect to.
    let name = if matches!(name, "" | "0.0.0.0" | "[::]") { "127.0.0.1" } else { name };
    format!("{name}:{port}")
}

/// Lists models. Remembers details of models that did not change.
#[derive(Default)]
pub struct Catalog {
    details: HashMap<String, Details>,
}

#[derive(Clone, Default, Deserialize)]
struct Details {
    #[serde(default)]
    capabilities: Vec<String>,
    #[serde(default)]
    parameters: String,
    #[serde(default)]
    model_info: serde_json::Map<String, Value>,
    thinking: Option<Thinking>,
}

#[derive(Clone, Deserialize)]
struct Thinking {
    #[serde(default)]
    values: Vec<Value>,
}

impl Details {
    fn max_context(&self) -> u32 {
        let value = self.model_info.iter().find(|(key, _)| key.ends_with(".context_length"));
        value.and_then(|(_, length)| length.as_u64()).unwrap_or_default() as u32
    }

    fn context(&self) -> Option<u32> {
        let mut settings = self.parameters.lines().filter_map(|line| line.split_once(char::is_whitespace));
        settings.find(|(name, _)| *name == "num_ctx")?.1.trim().parse().ok()
    }

    fn thinking(&self) -> Vec<Effort> {
        let effort = |value: &Value| match value {
            Value::Bool(on) => Some(if *on { Effort::On } else { Effort::Off }),
            Value::String(level) => Effort::parse(level),
            _ => None,
        };
        let mut known: Vec<_> = self.thinking.iter().flat_map(|thinking| &thinking.values).filter_map(effort).collect();
        // "off" and `false` mean the same, and some models list both.
        known.sort();
        known.dedup();
        let switchable = known.is_empty() && self.capabilities.iter().any(|c| c == "thinking");
        if switchable { vec![Effort::Off, Effort::On] } else { known }
    }
}

#[derive(Deserialize)]
struct Running {
    models: Option<Vec<Run>>,
}

#[derive(Deserialize)]
struct Run {
    name: String,
    #[serde(default)]
    size: u64,
    #[serde(default)]
    size_vram: u64,
    #[serde(default)]
    context_length: u32,
}

/// How much a loaded model can hold in mind.
pub(crate) fn loaded_context(model: &str) -> Option<u32> {
    let running = get::<Running>("/api/ps").ok()?.models?;
    running.iter().find(|run| run.name == model).map(|run| run.context_length)
}

impl Catalog {
    pub fn refresh(&mut self) -> Result<Vec<LocalModel>, String> {
        #[derive(Deserialize)]
        struct Tags {
            models: Option<Vec<Tag>>,
        }
        #[derive(Deserialize)]
        struct Tag {
            name: String,
            #[serde(default)]
            size: u64,
            #[serde(default)]
            digest: String,
            #[serde(default)]
            remote_host: String,
            #[serde(default)]
            details: Facts,
        }
        #[derive(Default, Deserialize)]
        struct Facts {
            #[serde(default)]
            parameter_size: String,
            #[serde(default)]
            quantization_level: String,
        }
        let tags = get::<Tags>("/api/tags")?.models.unwrap_or_default();
        let running = get::<Running>("/api/ps")?.models.unwrap_or_default();
        let mut known = HashMap::new();
        let mut models = Vec::new();
        for tag in tags {
            // The digest covers the parameters too, so it changes with them.
            let details = match self.details.get(&tag.digest) {
                Some(details) => details.clone(),
                None => post::<Details>("/api/show", &json!({"model": tag.name}), QUICK)?,
            };
            let can = |capability: &str| details.capabilities.iter().any(|c| c == capability);
            let loaded = running.iter().find(|run| run.name == tag.name);
            models.push(LocalModel {
                size: tag.size,
                parameters: tag.details.parameter_size,
                quantization: tag.details.quantization_level,
                max_context: details.max_context(),
                context: details.context(),
                chat: can("completion"),
                tools: can("tools"),
                thinking: details.thinking(),
                remote: !tag.remote_host.is_empty(),
                loaded: loaded.map(|run| Loaded { size: run.size, on_gpu: run.size_vram, context: run.context_length }),
                name: tag.name,
            });
            known.insert(tag.digest, details);
        }
        self.details = known;
        models.sort_by(|a, b| a.name.cmp(&b.name));
        Ok(models)
    }
}

/// Ends a running request from another thread.
#[derive(Clone, Default)]
pub struct Cancel(Arc<Mutex<CancelState>>);

#[derive(Default)]
struct CancelState {
    cancelled: bool,
    stream: Option<TcpStream>,
}

impl Cancel {
    pub fn cancel(&self) {
        let mut state = self.0.lock().unwrap();
        state.cancelled = true;
        if let Some(stream) = state.stream.take() {
            let _ = stream.shutdown(Shutdown::Both);
        }
    }

    pub fn is_cancelled(&self) -> bool {
        self.0.lock().unwrap().cancelled
    }

    fn watch(&self, stream: &TcpStream) -> io::Result<()> {
        let mut state = self.0.lock().unwrap();
        if state.cancelled {
            return Err(io::ErrorKind::ConnectionAborted.into());
        }
        state.stream = Some(stream.try_clone()?);
        Ok(())
    }
}

#[derive(Clone, Debug, Default, PartialEq, Deserialize)]
pub struct Progress {
    #[serde(default)]
    pub status: String,
    /// Bytes of the current part, which for models is nearly always the whole model.
    #[serde(default)]
    pub total: u64,
    #[serde(default)]
    pub completed: u64,
}

/// Downloads a model. An interrupted download continues where it stopped.
pub fn pull(name: &str, cancel: &Cancel, on_progress: impl FnMut(Progress)) -> Result<(), String> {
    stream("/api/pull", &json!({"model": name}), cancel, on_progress)
}

/// Makes a copy with a context large enough for Claude Code. It shares the model's data, so it takes
/// no extra disk space. Returns its name.
pub fn prepare(model: &LocalModel) -> Result<String, String> {
    let name = model.prepared_name();
    let body = json!({"model": name, "from": model.name, "parameters": {"num_ctx": model.prepared_context()}});
    stream("/api/create", &body, &Cancel::default(), |_| {})?;
    Ok(name)
}

pub fn delete(name: &str) -> Result<(), String> {
    request("DELETE", "/api/delete", Some(&json!({"model": name})), QUICK, None).map(drop)
}

pub fn load(name: &str) -> Result<(), String> {
    post::<Value>("/api/generate", &json!({"model": name, "stream": false}), PATIENT).map(drop)
}

pub fn unload(name: &str) -> Result<(), String> {
    post::<Value>("/api/generate", &json!({"model": name, "keep_alive": 0, "stream": false}), QUICK).map(drop)
}

/// Writes a short text and returns how many tokens per second that took, without loading time.
pub fn measure(name: &str) -> Result<f32, String> {
    #[derive(Deserialize)]
    struct Answer {
        #[serde(default)]
        eval_count: u64,
        #[serde(default)]
        eval_duration: u64,
    }
    let prompt = "Explain in a few sentences why the sky is blue.";
    let body = json!({"model": name, "prompt": prompt, "stream": false, "options": {"num_predict": 128}});
    let answer: Answer = post("/api/generate", &body, PATIENT)?;
    if answer.eval_duration == 0 {
        return Err("Ollama did not report a speed.".into());
    }
    Ok(answer.eval_count as f32 / (answer.eval_duration as f32 / 1e9))
}

// ---- requests ----

fn get<T: DeserializeOwned>(path: &str) -> Result<T, String> {
    parse(request("GET", path, None, QUICK, None)?)
}

fn post<T: DeserializeOwned>(path: &str, body: &Value, timeout: Duration) -> Result<T, String> {
    parse(request("POST", path, Some(body), timeout, None)?)
}

fn parse<T: DeserializeOwned>(body: Body) -> Result<T, String> {
    serde_json::from_reader(BufReader::new(body))
        .map_err(|error| format!("Ollama's answer was not understood: {error}."))
}

/// Follows a longer job to its end.
fn stream(path: &str, body: &Value, cancel: &Cancel, mut each: impl FnMut(Progress)) -> Result<(), String> {
    let mut done = false;
    lines(path, body, cancel, |progress: Progress| {
        done = progress.status == "success";
        each(progress);
    })?;
    if done { Ok(()) } else { Err("Ollama stopped before it was finished.".into()) }
}

/// Reads one JSON object per line. Errors can also arrive that way, after a successful start.
fn lines<T: DeserializeOwned>(
    path: &str,
    body: &Value,
    cancel: &Cancel,
    mut each: impl FnMut(T),
) -> Result<(), String> {
    #[derive(Deserialize)]
    struct Failure {
        error: String,
    }
    for line in BufReader::new(request("POST", path, Some(body), PATIENT, Some(cancel))?).lines() {
        let line = line.map_err(|error| format!("The connection to Ollama broke: {error}."))?;
        if let Ok(failure) = serde_json::from_str::<Failure>(&line) {
            return Err(sentence(&failure.error));
        }
        if let Ok(value) = serde_json::from_str(&line) {
            each(value);
        }
    }
    Ok(())
}

/// A piece of an answer. The last one has the counts.
#[derive(Default, Deserialize)]
#[serde(default)]
pub(crate) struct ChatPiece {
    pub message: ChatText,
    pub prompt_eval_count: u64,
    pub eval_count: u64,
}

#[derive(Default, Deserialize)]
#[serde(default)]
pub(crate) struct ChatText {
    pub content: String,
    pub thinking: String,
}

pub(crate) fn chat(body: &Value, cancel: &Cancel, each: impl FnMut(ChatPiece)) -> Result<(), String> {
    lines("/api/chat", body, cancel, each)
}

fn request(
    method: &str,
    path: &str,
    body: Option<&Value>,
    timeout: Duration,
    cancel: Option<&Cancel>,
) -> Result<Body, String> {
    let address = address();
    let unreachable = |_| format!("Ollama is not running at {address}.");
    let target = address.to_socket_addrs().map_err(unreachable)?.next().ok_or("The address of Ollama is not valid.")?;
    let connection = TcpStream::connect_timeout(&target, Duration::from_secs(2)).map_err(unreachable)?;
    let answer = exchange(connection, &address, method, path, body, timeout, cancel);
    let (status, body) = answer.map_err(|error| match error.kind() {
        io::ErrorKind::TimedOut | io::ErrorKind::WouldBlock => "Ollama did not answer in time.".to_owned(),
        _ => format!("The connection to Ollama broke: {error}."),
    })?;
    if status == 200 {
        return Ok(body);
    }
    #[derive(Deserialize)]
    struct Failure {
        error: String,
    }
    let failure = parse::<Failure>(body);
    Err(failure.map_or_else(|_| format!("Ollama answered with error {status}."), |failure| sentence(&failure.error)))
}

fn exchange(
    mut connection: TcpStream,
    host: &str,
    method: &str,
    path: &str,
    body: Option<&Value>,
    timeout: Duration,
    cancel: Option<&Cancel>,
) -> io::Result<(u16, Body)> {
    connection.set_read_timeout(Some(timeout))?;
    if let Some(cancel) = cancel {
        cancel.watch(&connection)?;
    }
    let body = body.map(Value::to_string).unwrap_or_default();
    let head = format!(
        "{method} {path} HTTP/1.1\r\nHost: {host}\r\nConnection: close\r\nContent-Type: application/json\r\n\
         Content-Length: {}\r\n\r\n",
        body.len()
    );
    connection.write_all((head + &body).as_bytes())?;
    read_head(Box::new(BufReader::new(connection)))
}

fn read_head(mut source: Box<dyn BufRead + Send>) -> io::Result<(u16, Body)> {
    let invalid = || io::Error::from(io::ErrorKind::InvalidData);
    let mut line = String::new();
    source.read_line(&mut line)?;
    let status = line.split(' ').nth(1).and_then(|code| code.parse().ok()).ok_or_else(invalid)?;
    let mut framing = Framing::UntilClosed;
    loop {
        line.clear();
        source.read_line(&mut line)?;
        let Some((name, value)) = line.split_once(':') else { break };
        match (name.to_ascii_lowercase().as_str(), value.trim()) {
            ("content-length", length) => framing = Framing::Left(length.parse().map_err(|_| invalid())?),
            ("transfer-encoding", "chunked") => framing = Framing::Chunk(0),
            _ => {}
        }
    }
    Ok((status, Body { source, framing }))
}

enum Framing {
    UntilClosed,
    Left(u64),
    /// Bytes left in the current chunk.
    Chunk(u64),
    Done,
}

struct Body {
    source: Box<dyn BufRead + Send>,
    framing: Framing,
}

impl Read for Body {
    fn read(&mut self, into: &mut [u8]) -> io::Result<usize> {
        if let Framing::Chunk(0) = self.framing {
            let mut line = String::new();
            self.source.read_line(&mut line)?;
            // Each chunk but the first follows the line break that ends the one before.
            if line.trim().is_empty() {
                self.source.read_line(&mut line)?;
            }
            let size = line.trim().split(';').next().unwrap_or_default();
            let size = u64::from_str_radix(size, 16).map_err(|_| io::Error::from(io::ErrorKind::UnexpectedEof))?;
            self.framing = if size == 0 { Framing::Done } else { Framing::Chunk(size) };
        }
        match &mut self.framing {
            Framing::UntilClosed => self.source.read(into),
            Framing::Done => Ok(0),
            Framing::Left(left) | Framing::Chunk(left) => {
                let most = into.len().min(*left as usize);
                let count = self.source.read(&mut into[..most])?;
                *left -= count as u64;
                Ok(count)
            }
        }
    }
}

fn sentence(text: &str) -> String {
    let mut letters = text.trim().trim_end_matches(['-', ' ', '.']).chars();
    let first = letters.next().map(|c| c.to_uppercase().to_string()).unwrap_or_default();
    format!("{first}{}.", letters.as_str())
}

#[cfg(test)]
mod tests {
    use super::*;

    fn read(raw: &str) -> (u16, io::Result<String>) {
        let (status, mut body) = read_head(Box::new(io::Cursor::new(raw.to_owned().into_bytes()))).unwrap();
        let mut text = String::new();
        (status, body.read_to_string(&mut text).map(|_| text))
    }

    #[test]
    fn reads_all_ways_a_body_can_end() {
        let sized = "HTTP/1.1 200 OK\r\nContent-Length: 2\r\n\r\n{}ignored";
        let chunked =
            "HTTP/1.1 200 OK\r\ntransfer-encoding: chunked\r\n\r\n3\r\n{\"a\r\nA;x=y\r\n\":\"12345\"}\r\n0\r\n\r\n";
        let open = "HTTP/1.0 404 Not Found\r\n\r\n{\"error\":\"x\"}";
        assert_eq!(read(sized).1.unwrap(), "{}");
        assert_eq!(read(chunked).1.unwrap(), r#"{"a":"12345"}"#);
        assert_eq!((read(open).0, read(open).1.unwrap().as_str()), (404, r#"{"error":"x"}"#));
    }

    #[test]
    fn a_broken_chunked_body_is_an_error() {
        assert!(read("HTTP/1.1 200 OK\r\nTransfer-Encoding: chunked\r\n\r\n3\r\nabc\r\n").1.is_err());
    }

    #[test]
    fn addresses_are_completed() {
        assert_eq!(parse_address(""), "127.0.0.1:11434");
        assert_eq!(parse_address("0.0.0.0"), "127.0.0.1:11434");
        assert_eq!(parse_address("http://desk:99/"), "desk:99");
        assert_eq!(parse_address(":11500"), "127.0.0.1:11500");
    }

    fn model(name: &str, context: Option<u32>) -> LocalModel {
        LocalModel {
            name: name.into(),
            size: 1,
            parameters: String::new(),
            quantization: String::new(),
            max_context: 262_144,
            context,
            chat: true,
            tools: true,
            thinking: Vec::new(),
            remote: false,
            loaded: None,
        }
    }

    #[test]
    fn claude_code_needs_tools_and_room() {
        assert_eq!(model("a", Some(65_536)).claude_context(), Some(65_536));
        assert!(model("a", Some(16_384)).claude_context().is_none() && model("a", Some(16_384)).can_prepare());
        assert!(model("a", None).can_prepare());
        let plain = LocalModel { tools: false, ..model("a", Some(65_536)) };
        assert!(plain.claude_context().is_none() && !plain.can_prepare());
        let small = LocalModel { max_context: 8192, ..model("a", None) };
        assert!(!small.can_prepare());
    }

    #[test]
    fn prepared_copies_get_their_own_name() {
        assert_eq!(model("qwen:30b", None).prepared_name(), "qwen:30b-64k");
        assert_eq!(model("qwen:latest", None).prepared_name(), "qwen:64k");
        assert_eq!(LocalModel { max_context: 40_960, ..model("q:1b", None) }.prepared_name(), "q:1b-40k");
    }

    #[test]
    fn reads_model_details() {
        let details: Details = serde_json::from_value(json!({
            "capabilities": ["completion", "thinking"],
            "parameters": "stop    \"x\"\nnum_ctx    40960",
            "model_info": {"general.architecture": "q", "q.context_length": 262144},
        }))
        .unwrap();
        assert_eq!((details.max_context(), details.context()), (262_144, Some(40_960)));
        assert_eq!(details.thinking(), [Effort::Off, Effort::On]);
        let levels: Details = serde_json::from_value(json!({"thinking": {"values": ["low", "high", 3]}})).unwrap();
        assert_eq!(levels.thinking(), [Effort::Low, Effort::High]);
    }
}
