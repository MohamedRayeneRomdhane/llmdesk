//! Finding words in what was said in conversations.
//!
//! Reads the saved conversations of LLMDesk and Claude Code's own transcripts one after the other,
//! newest first. Most of a file is ruled out by comparing bytes, and only lines that can match get
//! parsed, so a gigabyte takes a second or two. No index is kept.

use std::fs;
use std::io::{BufRead, BufReader};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::SystemTime;

use memchr::memmem::Finder;
use serde_json::Value;

use crate::chat::{Item, text as field};
use crate::claude;

/// Enough to choose from. More exact words find the rest.
const MOST: usize = 40;

/// Shorter words are in nearly every conversation.
pub const SHORTEST: usize = 3;

/// A conversation to look through.
#[derive(Clone, Debug)]
pub struct Place {
    pub id: String,
    pub modified: SystemTime,
    pub saved: bool,
}

#[derive(Clone, Debug, PartialEq)]
pub struct Found {
    pub id: String,
    /// What was said around the words, on one line.
    pub excerpt: String,
}

/// Where `words` is in `text`, whatever the case of its Latin letters.
pub fn position(text: &str, words: &str) -> Option<usize> {
    let words = words.to_ascii_lowercase();
    memchr::memmem::find(text.to_ascii_lowercase().as_bytes(), words.as_bytes())
}

/// Hands each conversation with `words` to `found` as soon as it is known. `stop` ends the search.
pub fn search(words: &str, mut places: Vec<Place>, chats: &Path, stop: &AtomicBool, mut found: impl FnMut(Found)) {
    let words = words.trim().to_ascii_lowercase();
    if words.chars().count() < SHORTEST {
        return;
    }
    places.sort_by_key(|place| std::cmp::Reverse(place.modified));
    let transcripts = claude::projects_dir();
    let search = Search::new(&words, stop);
    let mut count = 0;
    for place in places {
        if stop.load(Ordering::Relaxed) || count == MOST {
            return;
        }
        let excerpt = if place.saved {
            search.in_chat(&chats.join(format!("{}.json", place.id)))
        } else {
            claude::transcript(&transcripts, &place.id).and_then(|path| search.in_transcript(path))
        };
        if let Some(excerpt) = excerpt {
            count += 1;
            found(Found { id: place.id, excerpt });
        }
    }
}

struct Search<'a> {
    words: &'a str,
    /// The words as they are written in JSON.
    finder: Finder<'static>,
    stop: &'a AtomicBool,
}

impl<'a> Search<'a> {
    fn new(words: &'a str, stop: &'a AtomicBool) -> Self {
        let quoted = Value::from(words).to_string();
        let finder = Finder::new(&quoted.as_bytes()[1..quoted.len() - 1]).into_owned();
        Self { words, finder, stop }
    }

    fn may_match(&self, line: &[u8], lower: &mut Vec<u8>) -> bool {
        lower.clear();
        lower.extend_from_slice(line);
        lower.make_ascii_lowercase();
        self.finder.find(lower).is_some()
    }

    fn in_chat(&self, path: &Path) -> Option<String> {
        let content = fs::read(path).ok()?;
        // The first line is only about the conversation.
        let items = &content[memchr::memchr(b'\n', &content)? + 1..];
        if !self.may_match(items, &mut Vec::new()) {
            return None;
        }
        let items: Vec<Item> = serde_json::from_slice(items).ok()?;
        items.iter().rev().find_map(|item| match item {
            Item::User { text, .. } | Item::Reply { text, .. } => self.excerpt(text),
            _ => None,
        })
    }

    fn in_transcript(&self, path: PathBuf) -> Option<String> {
        let mut file = BufReader::with_capacity(256 * 1024, fs::File::open(path).ok()?);
        let (mut line, mut lower, mut last) = (Vec::new(), Vec::new(), None);
        loop {
            line.clear();
            if file.read_until(b'\n', &mut line).ok()? == 0 || self.stop.load(Ordering::Relaxed) {
                return last;
            }
            if !self.may_match(&line, &mut lower) {
                continue;
            }
            let Ok(record) = serde_json::from_slice::<Value>(&line) else { continue };
            let flag = |name: &str| record[name].as_bool().unwrap_or_default();
            if !matches!(field(&record, "type"), "user" | "assistant") || flag("isMeta") || flag("isSidechain") {
                continue;
            }
            let content = &record["message"]["content"];
            let parts = content.as_array().into_iter().flatten().filter(|part| field(part, "type") == "text");
            let mut texts = content.as_str().into_iter().chain(parts.map(|part| field(part, "text")));
            // Claude Code writes notes of its own in tags.
            last = texts.find_map(|text| self.excerpt(text).filter(|_| !text.trim_start().starts_with('<'))).or(last);
        }
    }

    /// A little of what is around the words, starting between two words.
    fn excerpt(&self, text: &str) -> Option<String> {
        const BEFORE: usize = 30;
        const AFTER: usize = 120;
        let at = position(text, self.words)?;
        let start = text[..at].char_indices().rev().nth(BEFORE).map_or(0, |(index, _)| index);
        let start = if start == 0 { 0 } else { text[start..at].find(' ').map_or(at, |space| start + space + 1) };
        let end = at + self.words.len();
        let end = text[end..].char_indices().nth(AFTER).map_or(text.len(), |(index, _)| end + index);
        let words: Vec<&str> = text[start..end].split_whitespace().collect();
        Some(format!("{}{}", if start > 0 { "…" } else { "" }, words.join(" ").replace("**", "").replace('`', "")))
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::testing::TempDir;

    fn find(words: &str, look: impl Fn(&Search) -> Option<String>) -> Option<String> {
        let stop = AtomicBool::new(false);
        look(&Search::new(&words.to_ascii_lowercase(), &stop))
    }

    #[test]
    fn finds_words_in_saved_conversations() {
        let dir = TempDir::new("search");
        let path = dir.path().join("a.json");
        let items = r#"[{"type":"user","text":"Why is the \"Login\" page slow?","at":{"secs_since_epoch":0,"nanos_since_epoch":0}}]"#;
        fs::write(&path, format!("{{\"title\":\"payments\"}}\n{items}")).unwrap();
        let chat = |words| find(words, |search| search.in_chat(&path));
        assert_eq!(chat("\"login\" PAGE").as_deref(), Some("Why is the \"Login\" page slow?"));
        // Names of fields and the title are not what was said.
        assert_eq!((chat("secs_since"), chat("payments")), (None, None));
    }

    #[test]
    fn finds_the_last_mention_in_transcripts() {
        let dir = TempDir::new("search-transcript");
        let path = dir.path().join("a.jsonl");
        let lines = [
            r#"{"type":"user","message":{"content":"first webhook"}}"#,
            r#"{"type":"assistant","message":{"content":[{"type":"text","text":"second webhook"}]}}"#,
            r#"{"type":"user","message":{"content":[{"type":"tool_result","content":"webhook in a file"}]}}"#,
            r#"{"type":"user","isMeta":true,"message":{"content":"a webhook note"}}"#,
        ];
        fs::write(&path, lines.join("\n")).unwrap();
        assert_eq!(find("webhook", |search| search.in_transcript(path.clone())).as_deref(), Some("second webhook"));
        assert_eq!(find("nothing", |search| search.in_transcript(path.clone())), None);
    }

    #[test]
    fn excerpts_are_short_and_start_between_words() {
        let text = format!("{} needle {}", "ärger ".repeat(40), "more\n".repeat(80));
        let excerpt = find("needle", |search| search.excerpt(&text)).unwrap();
        assert!(excerpt.starts_with("…ärger") && excerpt.contains("needle more more") && excerpt.len() < 220);
    }
}
