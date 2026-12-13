//! Where the tokens went: what each model wrote, read from records that are on this computer anyway.
//!
//! Only tokens a model wrote are counted. All providers report those in the same way, while the
//! text a model reads again with every step is priced and counted differently by each.

use std::collections::{HashMap, HashSet};
use std::fs::{self, File};
use std::hash::{DefaultHasher, Hash, Hasher};
use std::io::{BufRead, BufReader};
use std::path::{Path, PathBuf};
use std::time::{Duration, SystemTime};

use serde::Deserialize;

use crate::chat::{Item, Provider};
use crate::launch::Kind;
use crate::models::display_name;
use crate::time::parse_utc;
use crate::{claude, paths};

/// Nothing older is read.
pub const LONGEST: Duration = Duration::from_secs(7 * 24 * 3600);
/// Projects, sessions, and the folders of their subagents.
const DEPTH: usize = 5;

/// One answer, or one part of it.
#[derive(Clone, Debug, PartialEq)]
pub struct Spent {
    /// The same in every copy of a conversation.
    id: u64,
    pub at: SystemTime,
    pub kind: Kind,
    pub model: String,
    pub folder: PathBuf,
    pub tokens: u64,
}

/// Remembers files that did not change, so reading again is quick.
#[derive(Default)]
pub struct Ledger {
    known: HashMap<PathBuf, (SystemTime, u64, Vec<Spent>)>,
}

/// Names with what they wrote, most first.
pub type Shares = Vec<(String, u64)>;

#[derive(Clone, Debug, Default, PartialEq)]
pub struct Breakdown {
    pub total: u64,
    pub models: Vec<(Kind, String, u64)>,
    pub projects: Shares,
}

impl Ledger {
    /// Takes up to a second the first time, so call it from a background thread.
    pub fn refresh(&mut self, chats: &Path) -> Vec<Spent> {
        self.refresh_from(&claude::projects_dir(), chats)
    }

    fn refresh_from(&mut self, projects: &Path, chats: &Path) -> Vec<Spent> {
        let mut files = Vec::new();
        find(projects, "jsonl", DEPTH, &mut files);
        let transcripts = files.len();
        find(chats, "json", 0, &mut files);

        let mut previous = std::mem::take(&mut self.known);
        let mut seen = HashSet::new();
        let mut all = Vec::new();
        for (index, (path, modified, size)) in files.into_iter().enumerate() {
            let spent = match previous.remove(&path) {
                Some((at, length, spent)) if (at, length) == (modified, size) => spent,
                _ if index < transcripts => read_transcript(&path),
                _ => read_chat(&path).unwrap_or_default(),
            };
            all.extend(spent.iter().filter(|one| seen.insert(one.id)).cloned());
            self.known.insert(path, (modified, size, spent));
        }
        all
    }
}

/// Files that changed lately.
fn find(folder: &Path, extension: &str, depth: usize, into: &mut Vec<(PathBuf, SystemTime, u64)>) {
    for entry in fs::read_dir(folder).into_iter().flatten().flatten() {
        let (path, Ok(meta)) = (entry.path(), entry.metadata()) else { continue };
        if meta.is_dir() {
            if depth > 0 {
                find(&path, extension, depth - 1, into);
            }
        } else if path.extension().is_some_and(|e| e == extension)
            && let Ok(modified) = meta.modified()
            && modified.elapsed().unwrap_or_default() < LONGEST
        {
            into.push((path, modified, meta.len()));
        }
    }
}

fn read_transcript(path: &Path) -> Vec<Spent> {
    #[derive(Deserialize)]
    struct Line {
        timestamp: String,
        cwd: PathBuf,
        message: Message,
    }
    #[derive(Deserialize)]
    struct Message {
        id: String,
        model: String,
        usage: Usage,
    }
    #[derive(Deserialize)]
    struct Usage {
        output_tokens: u64,
    }

    let Ok(file) = File::open(path) else { return Vec::new() };
    let mut reader = BufReader::with_capacity(256 * 1024, file);
    let mut line = Vec::new();
    // An answer takes one line for each of its parts, which all carry the count so far.
    let mut answers: HashMap<u64, Spent> = HashMap::new();
    loop {
        line.clear();
        if reader.read_until(b'\n', &mut line).is_ok_and(|read| read > 0) {
            let text = std::str::from_utf8(&line).unwrap_or_default();
            if !text.contains("\"output_tokens\"") {
                continue;
            }
            let Ok(Line { timestamp, cwd, message }) = serde_json::from_str::<Line>(text) else { continue };
            // Local models with tools run in Claude Code too. Their conversations are counted below.
            let Some(at) = parse_utc(&timestamp).filter(|_| message.model.starts_with("claude")) else { continue };
            let tokens = message.usage.output_tokens;
            let id = print(&message.id);
            let known = answers.entry(id).or_insert_with(|| Spent {
                id,
                at,
                kind: Kind::Claude,
                model: display_name(&message.model),
                folder: cwd,
                tokens,
            });
            known.tokens = known.tokens.max(tokens);
        } else {
            return answers.into_values().collect();
        }
    }
}

/// Claude Code keeps its own records, so only the other providers count here.
fn read_chat(path: &Path) -> Option<Vec<Spent>> {
    #[derive(Deserialize)]
    struct Meta {
        cwd: PathBuf,
    }
    let text = fs::read_to_string(path).ok()?;
    let (meta, items) = text.split_once('\n')?;
    let folder = serde_json::from_str::<Meta>(meta).ok()?.cwd;
    let items: Vec<Item> = serde_json::from_str(items).ok()?;
    let spent = items.into_iter().filter_map(|item| match item {
        Item::Done { by, tokens, at, .. } if by.provider != Provider::Claude && tokens > 0 => Some(Spent {
            id: print(&(at, tokens)),
            at,
            kind: by.provider.kind(),
            model: by.model.as_deref().map_or_else(|| by.provider.label().to_owned(), display_name),
            folder: folder.clone(),
            tokens,
        }),
        _ => None,
    });
    Some(spent.collect())
}

fn print(what: &impl Hash) -> u64 {
    let mut hasher = DefaultHasher::new();
    what.hash(&mut hasher);
    hasher.finish()
}

impl Breakdown {
    pub fn new(spent: &[Spent], since: SystemTime) -> Self {
        let mut models: HashMap<(&str, Kind), u64> = HashMap::new();
        let mut projects: HashMap<String, u64> = HashMap::new();
        let mut total = 0;
        for one in spent.iter().filter(|one| one.at >= since) {
            *models.entry((&one.model, one.kind)).or_default() += one.tokens;
            *projects.entry(paths::short_name(&one.folder)).or_default() += one.tokens;
            total += one.tokens;
        }
        let mut models: Vec<_> = models.into_iter().map(|((name, kind), n)| (kind, name.to_owned(), n)).collect();
        models.sort_by(|a, b| b.2.cmp(&a.2).then_with(|| a.1.cmp(&b.1)));
        let mut projects: Shares = projects.into_iter().collect();
        projects.sort_by(|a, b| b.1.cmp(&a.1).then_with(|| a.0.cmp(&b.0)));
        Self { total, models, projects }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::testing::TempDir;

    #[test]
    fn counts_every_answer_once() {
        let dir = TempDir::new("spending");
        let (projects, chats) = (dir.path().join("projects"), dir.path().join("chats"));
        let agents = projects.join("p/session/subagents");
        fs::create_dir_all(&agents).unwrap();
        fs::create_dir_all(&chats).unwrap();
        let line = |id: &str, model: &str, tokens: u64, cwd: &str| {
            format!(
                r#"{{"type":"assistant","timestamp":"2026-12-13T01:00:00Z","cwd":"{cwd}","message":{{"id":"{id}","model":"{model}","content":[],"usage":{{"input_tokens":9,"output_tokens":{tokens}}}}}}}"#
            )
        };
        let opus = "claude-opus-5-5";
        // Two parts of one answer, an answer of a local model, and something unrelated.
        let first = [line("a", opus, 5, "/work/site"), line("a", opus, 70, "/work/site"), "{}".into()].join("\n");
        fs::write(projects.join("p/one.jsonl"), first + "\n" + &line("l", "qwen3:8b", 999, "/work/site")).unwrap();
        // A continued session starts with a copy of the first.
        let second = [line("a", opus, 70, "/work/site"), line("b", opus, 30, "/work/trip")].join("\n");
        fs::write(projects.join("p/two.jsonl"), second).unwrap();
        fs::write(agents.join("agent-1.jsonl"), line("c", "claude-haiku-5-5", 50, "/work/site")).unwrap();

        let at = serde_json::to_string(&SystemTime::now()).unwrap();
        let done = |provider: &str, tokens: u64| {
            format!(
                r#"{{"type":"done","by":{{"provider":"{provider}","model":"qwen3:8b"}},"seconds":1,"tokens":{tokens},"at":{at}}}"#
            )
        };
        let chat = format!("{{\"cwd\":\"/work/trip\"}}\n[{},{}]", done("local", 20), done("claude", 400));
        fs::write(chats.join("chat.json"), &chat).unwrap();
        fs::write(chats.join("branch.json"), &chat).unwrap();

        let mut ledger = Ledger::default();
        let spent = ledger.refresh_from(&projects, &chats);
        let all = Breakdown::new(&spent, SystemTime::UNIX_EPOCH);
        assert_eq!(all.total, 170);
        let named = |name: &str| name.to_owned();
        let models = [
            (Kind::Claude, named("Opus 5.5"), 100),
            (Kind::Claude, named("Haiku 5.5"), 50),
            (Kind::Ollama, named("qwen3:8b"), 20),
        ];
        assert_eq!(all.models, models);
        assert_eq!(all.projects, [(named("site"), 120), (named("trip"), 50)]);
        assert_eq!(ledger.refresh_from(&projects, &chats).len(), spent.len());
        assert_eq!(Breakdown::new(&spent, SystemTime::now() + LONGEST), Breakdown::default());
    }
}
