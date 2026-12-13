//! Markdown to blocks. Knows nothing about fonts or sizes.

use std::borrow::Cow;
use std::ops::Range;

use pulldown_cmark::{Alignment, CodeBlockKind, Event, HeadingLevel, Options, Parser, Tag, TagEnd};

#[derive(Clone, Debug, Default, PartialEq)]
pub struct Span {
    pub text: String,
    pub bold: bool,
    pub italic: bool,
    pub strike: bool,
    pub code: bool,
    pub link: Option<String>,
    /// LaTeX instead of text.
    pub math: bool,
}

#[derive(Clone, Debug, PartialEq)]
pub enum Marker {
    Bullet,
    Number(u64),
    Task(bool),
}

#[derive(Clone, Debug, PartialEq)]
pub enum Content {
    /// `heading` is 0 for normal text, else 1 to 6.
    Text {
        heading: u8,
        spans: Vec<Span>,
    },
    Code {
        language: String,
        text: String,
    },
    Math(String),
    Rule,
    Table {
        align: Vec<Alignment>,
        /// The first one is the heading.
        rows: Vec<Vec<Vec<Span>>>,
    },
}

#[derive(Clone, Debug, PartialEq)]
pub struct Block {
    pub content: Content,
    /// Depth of lists around it.
    pub depth: u8,
    /// Depth of quotes around it.
    pub quote: u8,
    pub marker: Option<Marker>,
    /// Follows the block before it closely, as in lists.
    pub tight: bool,
}

/// A part of the document between blank lines, with what it was made from.
#[derive(Debug)]
pub struct Section {
    pub source: String,
    pub blocks: Vec<Block>,
}

/// Splits a document into sections. Those that equal an old section at the same place are reported
/// as `None`, so their layout can stay. That keeps growing answers cheap.
pub fn sections(markdown: &str, old: impl Fn(usize, &str) -> bool) -> Vec<Option<Section>> {
    let markdown = normalize(markdown);
    let options =
        Options::ENABLE_TABLES | Options::ENABLE_STRIKETHROUGH | Options::ENABLE_TASKLISTS | Options::ENABLE_MATH;
    let mut sections = Vec::new();
    let mut depth = 0usize;
    let mut events: Vec<(Event<'_>, Range<usize>)> = Vec::new();
    let mut start = 0;
    for (event, range) in Parser::new_ext(&markdown, options).into_offset_iter() {
        if depth == 0 {
            start = range.start;
        }
        match &event {
            Event::Start(_) => depth += 1,
            Event::End(_) => depth -= 1,
            _ => {}
        }
        let end = range.end;
        events.push((event, range));
        if depth == 0 {
            let source = &markdown[start..end.max(start)];
            let events = std::mem::take(&mut events);
            sections.push(
                (!old(sections.len(), source))
                    .then(|| Section { source: source.to_owned(), blocks: blocks(events, &markdown) }),
            );
        }
    }
    sections
}

/// Assistants write formulas as `\(x\)` and `\[x\]` too, which Markdown would take for brackets.
fn normalize(markdown: &str) -> Cow<'_, str> {
    if !markdown.contains("\\(") && !markdown.contains("\\[") {
        return Cow::Borrowed(markdown);
    }
    let mut text = String::with_capacity(markdown.len());
    let mut fenced = false;
    for line in markdown.split_inclusive('\n') {
        let fence = line.trim_start().starts_with("```") || line.trim_start().starts_with("~~~");
        fenced ^= fence;
        if fenced || fence {
            text += line;
            continue;
        }
        // Every other piece is inline code.
        for (index, piece) in line.split('`').enumerate() {
            if index > 0 {
                text.push('`');
            }
            if index % 2 == 1 {
                text += piece;
                continue;
            }
            let mut rest = piece;
            while let Some(at) = rest.find("\\(").or_else(|| rest.find("\\)")).into_iter().chain(rest.find("\\)")).min()
            {
                let opens = rest[at..].starts_with("\\(");
                let (before, after) = (&rest[..at], &rest[at + 2..]);
                // A dollar sign only counts next to the formula, without a space.
                text += if opens { before } else { before.trim_end() };
                text.push('$');
                rest = if opens { after.trim_start() } else { after };
            }
            text += &rest.replace("\\[", "$$").replace("\\]", "$$");
        }
    }
    Cow::Owned(text)
}

/// Cells of a table, each with its text.
type Rows = Vec<Vec<Vec<Span>>>;

#[derive(Default)]
struct Builder {
    blocks: Vec<Block>,
    spans: Vec<Span>,
    format: Span,
    heading: u8,
    /// The next number of each open list, if it has numbers.
    lists: Vec<Option<u64>>,
    quote: u8,
    marker: Option<Marker>,
    /// The current list item has no blocks yet.
    item_empty: bool,
    code: Option<(String, String)>,
    table: Option<(Vec<Alignment>, Rows)>,
}

impl Builder {
    fn push(&mut self, content: Content) {
        let tight = !self.lists.is_empty() && (!self.blocks.is_empty());
        self.blocks.push(Block {
            content,
            depth: self.lists.len() as u8,
            quote: self.quote,
            marker: self.marker.take(),
            tight,
        });
        self.item_empty = false;
    }

    /// Ends the current paragraph. Formulas on their own lines become blocks.
    fn flush(&mut self) {
        let spans = std::mem::take(&mut self.spans);
        let blank = |spans: &[Span]| spans.iter().all(|span| span.text.trim().is_empty());
        let heading = std::mem::take(&mut self.heading);
        if !blank(&spans) {
            self.push(Content::Text { heading, spans });
        }
    }

    fn text(&mut self, text: &str) {
        match self.spans.last_mut() {
            Some(last) if Span { text: String::new(), ..last.clone() } == self.format => last.text += text,
            _ => self.spans.push(Span { text: text.to_owned(), ..self.format.clone() }),
        }
    }
}

fn blocks(events: Vec<(Event<'_>, Range<usize>)>, source: &str) -> Vec<Block> {
    let mut b = Builder::default();
    for (event, range) in events {
        match event {
            Event::Start(Tag::Heading { level, .. }) => {
                b.heading = match level {
                    HeadingLevel::H1 => 1,
                    HeadingLevel::H2 => 2,
                    HeadingLevel::H3 => 3,
                    _ => 4,
                };
            }
            Event::End(TagEnd::Paragraph | TagEnd::Heading(_)) => b.flush(),
            Event::Start(Tag::BlockQuote(_)) => b.quote += 1,
            Event::End(TagEnd::BlockQuote(_)) => {
                b.flush();
                b.quote -= 1;
            }
            Event::Start(Tag::List(first)) => {
                // Items with short texts have no paragraph of their own.
                b.flush();
                b.lists.push(first);
            }
            Event::End(TagEnd::List(_)) => drop(b.lists.pop()),
            Event::Start(Tag::Item) => {
                b.marker = Some(match b.lists.last_mut() {
                    Some(Some(number)) => {
                        *number += 1;
                        Marker::Number(*number - 1)
                    }
                    _ => Marker::Bullet,
                });
                b.item_empty = true;
            }
            Event::End(TagEnd::Item) => {
                b.flush();
                if std::mem::take(&mut b.item_empty) {
                    b.push(Content::Text { heading: 0, spans: Vec::new() });
                }
            }
            Event::TaskListMarker(done) => b.marker = Some(Marker::Task(done)),
            Event::Start(Tag::CodeBlock(kind)) => {
                b.flush();
                let language = match kind {
                    CodeBlockKind::Fenced(info) => {
                        info.split([' ', ',', '{']).next().unwrap_or_default().to_ascii_lowercase()
                    }
                    CodeBlockKind::Indented => String::new(),
                };
                b.code = Some((language, String::new()));
            }
            Event::End(TagEnd::CodeBlock) => {
                if let Some((language, text)) = b.code.take() {
                    let text = text.trim_end_matches('\n').to_owned();
                    b.push(match language.as_str() {
                        "math" | "latex" | "tex" if !text.contains("\\documentclass") => Content::Math(text),
                        _ => Content::Code { language, text },
                    });
                }
            }
            Event::Start(Tag::Table(align)) => {
                b.flush();
                b.table = Some((align, Vec::new()));
            }
            Event::Start(Tag::TableHead | Tag::TableRow) => {
                if let Some((_, rows)) = &mut b.table {
                    rows.push(Vec::new());
                }
            }
            Event::End(TagEnd::TableCell) => {
                let cell = std::mem::take(&mut b.spans);
                if let Some(row) = b.table.as_mut().and_then(|(_, rows)| rows.last_mut()) {
                    row.push(cell);
                }
            }
            Event::End(TagEnd::Table) => {
                if let Some((align, rows)) = b.table.take() {
                    b.push(Content::Table { align, rows });
                }
            }
            Event::Start(Tag::Strong) => b.format.bold = true,
            Event::End(TagEnd::Strong) => b.format.bold = false,
            Event::Start(Tag::Emphasis) => b.format.italic = true,
            Event::End(TagEnd::Emphasis) => b.format.italic = false,
            Event::Start(Tag::Strikethrough) => b.format.strike = true,
            Event::End(TagEnd::Strikethrough) => b.format.strike = false,
            Event::Start(Tag::Link { dest_url, .. }) => b.format.link = Some(dest_url.into_string()),
            // Pictures are not loaded from the internet. Their description links to them.
            Event::Start(Tag::Image { dest_url, .. }) => {
                b.format.link = Some(dest_url.into_string());
                b.text("Image: ");
            }
            Event::End(TagEnd::Link | TagEnd::Image) => b.format.link = None,
            Event::Text(text) => match &mut b.code {
                Some((_, code)) => code.push_str(&text),
                None => b.text(&text),
            },
            Event::Code(text) => b.spans.push(Span { text: text.into_string(), code: true, ..b.format.clone() }),
            Event::InlineMath(latex) => {
                // "$5 to $10" is about money.
                if source[range.end..].starts_with(|c: char| c.is_ascii_digit()) {
                    b.text(&source[range]);
                } else {
                    b.spans.push(Span { text: latex.into_string(), math: true, ..b.format.clone() });
                }
            }
            Event::DisplayMath(latex) => {
                if b.table.is_some() {
                    b.spans.push(Span { text: latex.into_string(), math: true, ..Span::default() });
                } else {
                    b.flush();
                    b.push(Content::Math(latex.trim().to_owned()));
                }
            }
            Event::SoftBreak => b.text(" "),
            Event::HardBreak => b.text("\n"),
            Event::Rule => b.push(Content::Rule),
            Event::InlineHtml(html) => match html.trim().to_ascii_lowercase().as_str() {
                "<br>" | "<br/>" | "<br />" => b.text("\n"),
                _ => b.text(&html),
            },
            Event::Html(html) => b.text(&html),
            Event::End(TagEnd::HtmlBlock) => b.flush(),
            _ => {}
        }
    }
    b.flush();
    b.blocks
}

#[cfg(test)]
mod tests {
    use super::*;

    fn all(markdown: &str) -> Vec<Block> {
        sections(markdown, |_, _| false).into_iter().flatten().flat_map(|section| section.blocks).collect()
    }

    /// "bold|plain|math" of the only paragraph.
    fn inline(markdown: &str) -> String {
        let blocks = all(markdown);
        let [Block { content: Content::Text { spans, .. }, .. }] = &blocks[..] else { panic!("{blocks:?}") };
        let mark = |span: &Span| match span {
            Span { math: true, text, .. } => format!("M{text}"),
            Span { code: true, text, .. } => format!("C{text}"),
            Span { bold: true, text, .. } => format!("B{text}"),
            Span { link: Some(link), text, .. } => format!("L{text}>{link}"),
            Span { text, .. } => text.clone(),
        };
        spans.iter().map(mark).collect::<Vec<_>>().join("|")
    }

    #[test]
    fn inline_formats() {
        assert_eq!(inline("a **b** `c` [d](e)\nf"), "a |Bb| |Cc| |Ld>e| f");
    }

    #[test]
    fn formulas_in_all_common_forms() {
        assert_eq!(inline("so $x^2$ is"), "so |Mx^2| is");
        assert_eq!(inline(r"so \( x^2 \) is"), "so |Mx^2| is");
        assert_eq!(inline(r"code `\(x\)` stays"), r"code |C\(x\)| stays");
        assert_eq!(inline("from $5 to $10"), "from $5 to $10");
        assert!(matches!(&all(r"\[ a+b \]")[..], [Block { content: Content::Math(m), .. }] if m == "a+b"));
        assert!(matches!(&all("$$\na+b\n$$")[..], [Block { content: Content::Math(m), .. }] if m == "a+b"));
    }

    #[test]
    fn lists_keep_numbers_depth_and_tasks() {
        let blocks = all("3. a\n4. b\n   - [x] c\n");
        let seen: Vec<_> = blocks.iter().map(|block| (block.depth, block.marker.clone().unwrap())).collect();
        assert_eq!(seen, [(1, Marker::Number(3)), (1, Marker::Number(4)), (2, Marker::Task(true))]);
    }

    #[test]
    fn code_and_tables() {
        let blocks = all("```rust,ignore\nfn x() {}\n```\n\n| a | b |\n|---|--:|\n| 1 | 2 |\n");
        assert!(
            matches!(&blocks[0].content, Content::Code { language, text } if language == "rust" && text == "fn x() {}")
        );
        let Content::Table { align, rows } = &blocks[1].content else { panic!() };
        assert_eq!((align[1], rows.len(), rows[1][1][0].text.as_str()), (Alignment::Right, 2, "2"));
    }

    #[test]
    fn unchanged_sections_are_not_built_again() {
        let known = ["# Title", "First."];
        let result = sections("# Title\n\nFirst.\n\nSecond", |i, source| known.get(i) == Some(&source.trim_end()));
        let fresh: Vec<bool> = result.iter().map(Option::is_some).collect();
        assert_eq!(fresh, [false, false, true]);
    }

    #[test]
    fn unfinished_text_is_fine() {
        for text in ["```", "```rust\nfn", "| a |", "**bo", "$x", "$$", "- ", "[a](", "\\(", "\\[ x", "> ", "`"] {
            all(text);
        }
    }
}
