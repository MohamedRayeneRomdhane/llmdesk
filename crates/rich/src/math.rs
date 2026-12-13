//! Formulas: the part of LaTeX that assistants really use, set with Cambria Math from Windows.
//!
//! Unknown commands are shown by name instead of hiding something from the reader.

use std::sync::Arc;

use egui::epaint::text::{FontInsert, FontPriority, InsertFontFamily};
use egui::epaint::{CubicBezierShape, PathShape};
use egui::{Color32, Context, FontData, FontFamily, FontId, Painter, Pos2, Rect, Stroke, Vec2, pos2, vec2};

const FAMILY: &str = "math";

/// Loads the font with the first formula. Returns whether it is ready, which takes one frame.
pub fn ready(ctx: &Context) -> bool {
    let family = FontFamily::Name(FAMILY.into());
    if ctx.fonts(|fonts| fonts.families().contains(&family)) {
        return true;
    }
    let fonts = std::env::var_os("WINDIR").map(std::path::PathBuf::from).unwrap_or_default().join("Fonts");
    // The collection holds Cambria first and Cambria Math second.
    let (data, index) = match std::fs::read(fonts.join("cambria.ttc")) {
        Ok(bytes) => (bytes, 1),
        Err(_) => match std::fs::read(fonts.join("seguisym.ttf")) {
            Ok(bytes) => (bytes, 0),
            Err(_) => return false,
        },
    };
    let mut data = FontData::from_owned(without_bitmaps(data));
    data.index = index;
    let families = vec![InsertFontFamily { family, priority: FontPriority::Highest }];
    ctx.add_font(FontInsert::new(FAMILY, data, families));
    ctx.request_repaint();
    false
}

/// Cambria has small pictures of its digits and signs, which egui shows like emoji: without the
/// text's colour. Renaming their tables makes it use the outlines.
fn without_bitmaps(mut data: Vec<u8>) -> Vec<u8> {
    let number = |data: &[u8], at: usize| {
        data.get(at..at + 4).map_or(0, |b| u32::from_be_bytes([b[0], b[1], b[2], b[3]]) as usize)
    };
    let fonts: Vec<usize> = if data.starts_with(b"ttcf") {
        (0..number(&data, 8).min(16)).map(|font| number(&data, 12 + font * 4)).collect()
    } else {
        vec![0]
    };
    for font in fonts {
        // The number of tables is the upper half of this field.
        for table in 0..(number(&data, font + 4) >> 16) {
            let at = font + 12 + table * 16;
            match data.get_mut(at..at + 4) {
                // Keeps the tables in alphabetical order.
                Some(tag) if tag == b"EBDT" || tag == b"EBLC" => tag[3] = b'X',
                _ => {}
            }
        }
    }
    data
}

// ---- parsing ----

#[derive(Clone, Copy, Debug, PartialEq)]
enum Class {
    Ordinary,
    /// Such as +, with space around it.
    Binary,
    /// Such as =, with more space.
    Relation,
    Open,
    Close,
    Punctuation,
}

#[derive(Clone, Debug, PartialEq)]
enum Node {
    Glyphs(String, Class),
    /// Upright words, such as `\text{if}` and `\sin`.
    Words(String),
    /// A large operator. `true` puts limits above and below.
    Big(char, bool),
    Space(f32),
    Row(Vec<Node>),
    Scripts {
        base: Box<Node>,
        sub: Option<Box<Node>>,
        sup: Option<Box<Node>>,
    },
    Fraction {
        over: Box<Node>,
        under: Box<Node>,
        line: bool,
    },
    Root {
        of: Box<Node>,
        index: Option<Box<Node>>,
    },
    Fenced(char, Box<Node>, char),
    Accent(char, Box<Node>),
    Line {
        of: Box<Node>,
        above: bool,
    },
    Boxed(Box<Node>),
    Table {
        rows: Vec<Vec<Node>>,
        style: TableStyle,
    },
}

#[derive(Clone, Copy, Debug, PartialEq)]
enum TableStyle {
    Centered,
    /// Columns alternate between right and left, as in `align`.
    Aligned,
    Left,
}

#[derive(Clone, Copy, PartialEq)]
enum Alphabet {
    Italic,
    Bold,
    Blackboard,
    Script,
    Fraktur,
}

struct Parser<'a> {
    rest: &'a str,
    alphabet: Alphabet,
    depth: usize,
}

fn parse(latex: &str) -> Node {
    let mut parser = Parser { rest: latex, alphabet: Alphabet::Italic, depth: 0 };
    let mut nodes = parser.rows(TableStyle::Aligned);
    while !parser.rest.is_empty() {
        // A stray closing brace or bracket. Keep going with what follows.
        parser.rest = &parser.rest[parser.rest.chars().next().map_or(0, char::len_utf8)..];
        nodes = Node::Row(vec![nodes, parser.rows(TableStyle::Aligned)]);
    }
    nodes
}

impl<'a> Parser<'a> {
    fn skip_space(&mut self) {
        loop {
            self.rest = self.rest.trim_start();
            match self.rest.strip_prefix('%') {
                Some(comment) => self.rest = comment.split_once('\n').map_or("", |(_, rest)| rest),
                None => return,
            }
        }
    }

    fn take(&mut self, prefix: &str) -> bool {
        self.skip_space();
        let rest = self.rest.strip_prefix(prefix);
        self.rest = rest.unwrap_or(self.rest);
        rest.is_some()
    }

    /// A command without its backslash: letters, or one other character.
    fn command(&mut self) -> Option<&'a str> {
        let rest = self.rest.strip_prefix('\\')?;
        let letters = rest.find(|c: char| !c.is_ascii_alphabetic()).unwrap_or(rest.len());
        let length = if letters > 0 { letters } else { rest.chars().next().map_or(0, char::len_utf8) };
        let (name, rest) = rest.split_at(length);
        self.rest = rest;
        Some(name)
    }

    fn peek_command(&self, name: &str) -> bool {
        let rest = self.rest.strip_prefix('\\').and_then(|rest| rest.strip_prefix(name));
        rest.is_some_and(|rest| !name.ends_with(char::is_alphabetic) || !rest.starts_with(|c: char| c.is_alphabetic()))
    }

    /// Cells and lines until something closes them. A single cell is just that.
    fn rows(&mut self, style: TableStyle) -> Node {
        let mut rows = vec![Vec::new()];
        loop {
            let cell = self.row();
            rows.last_mut().expect("never empty").push(cell);
            self.skip_space();
            if self.take("&") {
                continue;
            }
            if self.peek_command("\\") || self.peek_command("cr") {
                self.command();
                self.optional();
                rows.push(Vec::new());
                continue;
            }
            break;
        }
        if rows.last().is_some_and(|row| matches!(&row[..], [Node::Row(cell)] if cell.is_empty())) && rows.len() > 1 {
            rows.pop();
        }
        match &mut rows[..] {
            [row] if row.len() == 1 => row.remove(0),
            _ => Node::Table { rows, style },
        }
    }

    fn row(&mut self) -> Node {
        // Formulas are short. Something nested this deep is broken input.
        self.depth += 1;
        let mut nodes = Vec::new();
        while self.depth < 60 {
            self.skip_space();
            let stops = self.rest.is_empty()
                || self.rest.starts_with(['}', '&'])
                || ["\\", "cr", "right", "end", "middle"].iter().any(|name| self.peek_command(name));
            if stops {
                break;
            }
            let Some(node) = self.atom() else { continue };
            nodes.push(self.scripts(node));
        }
        self.depth -= 1;
        Node::Row(nodes)
    }

    fn scripts(&mut self, base: Node) -> Node {
        let (mut sub, mut sup) = (None, None);
        let mut base = base;
        loop {
            self.skip_space();
            if self.take("_") {
                sub = Some(Box::new(self.argument()));
            } else if self.take("^") {
                sup = Some(Box::new(self.argument()));
            } else if self.take("'") {
                let mut primes = "′".to_owned();
                while self.take("'") {
                    primes.push('′');
                }
                let primes = Node::Glyphs(primes, Class::Ordinary);
                sup = Some(Box::new(match sup {
                    Some(sup) => Node::Row(vec![primes, *sup]),
                    None => primes,
                }));
            } else if self.peek_command("limits") || self.peek_command("nolimits") {
                let limits = self.command() == Some("limits");
                if let Node::Big(_, above) = &mut base {
                    *above = limits;
                }
            } else {
                break;
            }
        }
        if sub.is_none() && sup.is_none() { base } else { Node::Scripts { base: Box::new(base), sub, sup } }
    }

    /// `{…}`, or the next single thing.
    fn argument(&mut self) -> Node {
        if self.depth > 100 {
            self.rest = "";
        }
        self.depth += 1;
        let node = self.argument_inside();
        self.depth -= 1;
        node
    }

    fn argument_inside(&mut self) -> Node {
        self.skip_space();
        if self.take("{") {
            let alphabet = self.alphabet;
            let node = self.rows(TableStyle::Centered);
            self.alphabet = alphabet;
            self.take("}");
            return node;
        }
        if self.rest.is_empty() || self.rest.starts_with(['}', '&']) {
            return Node::Row(Vec::new());
        }
        // Without braces only one digit belongs to the command, as in `\frac12`.
        if let Some(digit) = self.rest.chars().next().filter(char::is_ascii_digit) {
            self.rest = &self.rest[1..];
            return Node::Glyphs(styled(digit, self.alphabet).to_string(), Class::Ordinary);
        }
        self.atom().unwrap_or(Node::Row(Vec::new()))
    }

    /// `[…]`, as it is written.
    fn optional(&mut self) -> Option<&'a str> {
        let rest = self.rest.trim_start().strip_prefix('[')?;
        let (inside, rest) = rest.split_once(']')?;
        self.rest = rest;
        Some(inside)
    }

    /// `{…}`, as it is written.
    fn raw(&mut self) -> &'a str {
        self.skip_space();
        let Some(inside) = self.rest.strip_prefix('{') else {
            let length = self.rest.chars().next().map_or(0, char::len_utf8);
            let (one, rest) = self.rest.split_at(length);
            self.rest = rest;
            return one;
        };
        let mut depth = 1;
        for (at, c) in inside.char_indices() {
            match c {
                '{' => depth += 1,
                '}' => depth -= 1,
                _ => {}
            }
            if depth == 0 {
                self.rest = &inside[at + 1..];
                return &inside[..at];
            }
        }
        self.rest = "";
        inside
    }

    fn delimiter(&mut self) -> char {
        self.skip_space();
        if self.rest.starts_with('\\') {
            return match self.command().unwrap_or_default() {
                "{" | "lbrace" => '{',
                "}" | "rbrace" => '}',
                "|" | "Vert" | "lVert" | "rVert" => '‖',
                "vert" | "lvert" | "rvert" => '|',
                "langle" => '⟨',
                "rangle" => '⟩',
                "lfloor" => '⌊',
                "rfloor" => '⌋',
                "lceil" => '⌈',
                "rceil" => '⌉',
                _ => '.',
            };
        }
        let c = self.rest.chars().next().unwrap_or('.');
        self.rest = &self.rest[c.len_utf8().min(self.rest.len())..];
        c
    }

    fn with(&mut self, alphabet: Alphabet) -> Node {
        let before = std::mem::replace(&mut self.alphabet, alphabet);
        let node = self.argument();
        self.alphabet = before;
        node
    }

    fn atom(&mut self) -> Option<Node> {
        if self.rest.starts_with('{') {
            return Some(self.argument());
        }
        if let Some(name) = self.command() {
            return self.known(name);
        }
        let c = self.rest.chars().next()?;
        self.rest = &self.rest[c.len_utf8()..];
        let class = match c {
            '+' | '-' | '*' | '±' | '×' | '·' => Class::Binary,
            '=' | '<' | '>' | ':' | '≤' | '≥' | '≠' | '≈' | '→' | '∈' => Class::Relation,
            '(' | '[' => Class::Open,
            ')' | ']' | '!' => Class::Close,
            ',' | ';' => Class::Punctuation,
            '~' => return Some(Node::Space(0.28)),
            '_' | '^' => {
                // A script without a base, such as the mass number in front of an element.
                let script = Some(Box::new(self.argument()));
                let base = Box::new(Node::Row(Vec::new()));
                let (sub, sup) = if c == '_' { (script, None) } else { (None, script) };
                return Some(Node::Scripts { base, sub, sup });
            }
            _ => Class::Ordinary,
        };
        let shown = match c {
            '-' => '−',
            '*' => '∗',
            c => styled(c, self.alphabet),
        };
        if c.is_ascii_digit() {
            let length = self.rest.find(|c: char| !c.is_ascii_digit() && c != '.').unwrap_or(self.rest.len());
            // A full stop after a number ends the sentence.
            let digits = self.rest[..length].trim_end_matches('.');
            let number = std::iter::once(c).chain(digits.chars()).map(|c| styled(c, self.alphabet)).collect();
            self.rest = &self.rest[digits.len()..];
            return Some(Node::Glyphs(number, Class::Ordinary));
        }
        Some(Node::Glyphs(shown.to_string(), class))
    }

    fn known(&mut self, name: &str) -> Option<Node> {
        if let Some((_, symbol, class)) = SYMBOLS.iter().find(|(known, ..)| *known == name) {
            let shown = if *class == Class::Ordinary { styled(*symbol, self.alphabet) } else { *symbol };
            return Some(Node::Glyphs(shown.to_string(), *class));
        }
        let boxed = |node| Box::new(node);
        Some(match name {
            "frac" | "dfrac" | "tfrac" | "cfrac" | "binom" | "dbinom" | "tbinom" => {
                let (over, under) = (boxed(self.argument()), boxed(self.argument()));
                if name.ends_with("binom") {
                    Node::Fenced('(', boxed(Node::Fraction { over, under, line: false }), ')')
                } else {
                    Node::Fraction { over, under, line: true }
                }
            }
            "sqrt" => {
                let index = self.optional().map(|index| boxed(parse(index)));
                Node::Root { of: boxed(self.argument()), index }
            }
            "left" => {
                let open = self.delimiter();
                let mut inside = vec![self.rows(TableStyle::Centered)];
                while self.peek_command("middle") {
                    self.command();
                    let bar = self.delimiter();
                    inside.push(Node::Glyphs(bar.to_string(), Class::Relation));
                    inside.push(self.rows(TableStyle::Centered));
                }
                let close = if self.peek_command("right") {
                    self.command();
                    self.delimiter()
                } else {
                    '.'
                };
                Node::Fenced(open, boxed(Node::Row(inside)), close)
            }
            "big" | "Big" | "bigg" | "Bigg" | "bigl" | "Bigl" | "biggl" | "Biggl" => {
                Node::Glyphs(self.delimiter().to_string(), Class::Open)
            }
            "bigr" | "Bigr" | "biggr" | "Biggr" => Node::Glyphs(self.delimiter().to_string(), Class::Close),
            "bigm" | "Bigm" | "biggm" | "Biggm" => Node::Glyphs(self.delimiter().to_string(), Class::Relation),
            "begin" => {
                let kind = self.raw();
                let kind = kind.trim_end_matches('*');
                if matches!(kind, "array" | "alignedat" | "alignat") {
                    self.raw();
                }
                let style = match kind {
                    "cases" | "rcases" => TableStyle::Left,
                    "align" | "aligned" | "split" | "eqnarray" | "alignat" | "alignedat" => TableStyle::Aligned,
                    _ => TableStyle::Centered,
                };
                let inside = self.rows(style);
                if self.peek_command("end") {
                    self.command();
                    self.raw();
                }
                let fences = match kind {
                    "pmatrix" => ('(', ')'),
                    "bmatrix" => ('[', ']'),
                    "Bmatrix" => ('{', '}'),
                    "vmatrix" => ('|', '|'),
                    "Vmatrix" => ('‖', '‖'),
                    "cases" => ('{', '.'),
                    "rcases" => ('.', '}'),
                    _ => return Some(inside),
                };
                Node::Fenced(fences.0, boxed(inside), fences.1)
            }
            "sum" => Node::Big('∑', true),
            "prod" => Node::Big('∏', true),
            "coprod" => Node::Big('∐', true),
            "bigcup" => Node::Big('⋃', true),
            "bigcap" => Node::Big('⋂', true),
            "bigoplus" => Node::Big('⨁', true),
            "bigotimes" => Node::Big('⨂', true),
            "bigvee" => Node::Big('⋁', true),
            "bigwedge" => Node::Big('⋀', true),
            "int" => Node::Big('∫', false),
            "iint" => Node::Big('∬', false),
            "iiint" => Node::Big('∭', false),
            "oint" => Node::Big('∮', false),
            "text" | "textrm" | "textnormal" | "mbox" | "textit" | "textbf" | "mathrm" | "operatorname" | "textsf"
            | "texttt" | "mathsf" | "mathtt" | "mathit" => {
                // The star of \operatorname* moves limits, which works for every name here.
                self.take("*");
                let words = self.raw();
                match name {
                    "mathit" => parse(words),
                    _ => Node::Words(words.replace("\\ ", " ").replace(['~', '$'], " ").replace('\\', "")),
                }
            }
            "mathbf" | "boldsymbol" | "bm" | "bold" | "pmb" => self.with(Alphabet::Bold),
            "mathbb" | "Bbb" => self.with(Alphabet::Blackboard),
            "mathcal" | "mathscr" | "cal" => self.with(Alphabet::Script),
            "mathfrak" => self.with(Alphabet::Fraktur),
            "hat" | "widehat" => Node::Accent('^', boxed(self.argument())),
            "tilde" | "widetilde" => Node::Accent('~', boxed(self.argument())),
            "vec" | "overrightarrow" => Node::Accent('→', boxed(self.argument())),
            "dot" => Node::Accent('.', boxed(self.argument())),
            "ddot" => Node::Accent(':', boxed(self.argument())),
            "bar" | "overline" => Node::Line { of: boxed(self.argument()), above: true },
            "underline" => Node::Line { of: boxed(self.argument()), above: false },
            "overbrace" | "underbrace" | "smash" | "mathop" | "mathrel" | "mathbin" | "mathord" | "phantom" => {
                self.argument()
            }
            "overset" | "stackrel" | "underset" => {
                let (mark, base) = (Some(boxed(self.argument())), self.argument());
                // Limits sit above and below, which is just what these ask for.
                let base = boxed(Node::Row(vec![Node::Big('\0', true), base]));
                let (sub, sup) = if name == "underset" { (mark, None) } else { (None, mark) };
                Node::Scripts { base, sub, sup }
            }
            "boxed" | "fbox" => Node::Boxed(boxed(self.argument())),
            "pmod" => {
                let inside = self.argument();
                let words = vec![Node::Space(0.6), Node::Words("(mod ".into()), inside, Node::Words(")".into())];
                Node::Row(words)
            }
            "bmod" | "mod" => Node::Row(vec![Node::Space(0.2), Node::Words("mod".into()), Node::Space(0.2)]),
            "not" => {
                let mut node = self.atom()?;
                if let Node::Glyphs(text, _) = &mut node {
                    *text = match text.as_str() {
                        "=" => "≠".into(),
                        "∈" => "∉".into(),
                        "≡" => "≢".into(),
                        "∃" => "∄".into(),
                        "⊂" => "⊄".into(),
                        other => format!("{other}\u{338}"),
                    };
                }
                node
            }
            "tag" => Node::Row(vec![Node::Space(1.5), Node::Words(format!("({})", self.raw()))]),
            "color" | "textcolor" | "label" | "hspace" | "vspace" => {
                self.raw();
                return None;
            }
            "displaystyle" | "textstyle" | "scriptstyle" | "nonumber" | "notag" | "rm" | "hline" | "/" | "relax"
            | "limits" | "nolimits" => return None,
            "," | "thinspace" => Node::Space(0.17),
            ":" | ">" | "medspace" => Node::Space(0.22),
            ";" | "thickspace" => Node::Space(0.28),
            " " | "enspace" => Node::Space(0.3),
            "!" => Node::Space(-0.17),
            "quad" => Node::Space(1.0),
            "qquad" => Node::Space(2.0),
            "{" => Node::Glyphs("{".into(), Class::Open),
            "}" => Node::Glyphs("}".into(), Class::Close),
            "%" | "$" | "#" | "&" | "_" => Node::Glyphs(name.into(), Class::Ordinary),
            "|" | "Vert" | "lVert" | "rVert" => Node::Glyphs("‖".into(), Class::Ordinary),
            "vert" | "lvert" | "rvert" => Node::Glyphs("|".into(), Class::Ordinary),
            "lim" | "max" | "min" | "sup" | "inf" | "argmax" | "argmin" | "limsup" | "liminf" => {
                Node::Row(vec![Node::Big('\0', true), Node::Words(name.into())])
            }
            "sin" | "cos" | "tan" | "cot" | "sec" | "csc" | "sinh" | "cosh" | "tanh" | "arcsin" | "arccos"
            | "arctan" | "log" | "ln" | "lg" | "exp" | "det" | "dim" | "ker" | "gcd" | "deg" | "arg" | "Pr" | "hom" => {
                Node::Row(vec![Node::Words(name.into()), Node::Space(0.12)])
            }
            other => Node::Words(format!("\\{other}")),
        })
    }
}

/// The letter in one of Unicode's mathematical alphabets.
fn styled(c: char, alphabet: Alphabet) -> char {
    // Some letters had their own place before the alphabets were added.
    let exception = match (alphabet, c) {
        (Alphabet::Italic, 'h') => 'ℎ',
        (Alphabet::Blackboard, 'C') => 'ℂ',
        (Alphabet::Blackboard, 'H') => 'ℍ',
        (Alphabet::Blackboard, 'N') => 'ℕ',
        (Alphabet::Blackboard, 'P') => 'ℙ',
        (Alphabet::Blackboard, 'Q') => 'ℚ',
        (Alphabet::Blackboard, 'R') => 'ℝ',
        (Alphabet::Blackboard, 'Z') => 'ℤ',
        (Alphabet::Script, 'B') => 'ℬ',
        (Alphabet::Script, 'E') => 'ℰ',
        (Alphabet::Script, 'F') => 'ℱ',
        (Alphabet::Script, 'H') => 'ℋ',
        (Alphabet::Script, 'I') => 'ℐ',
        (Alphabet::Script, 'L') => 'ℒ',
        (Alphabet::Script, 'M') => 'ℳ',
        (Alphabet::Script, 'R') => 'ℛ',
        (Alphabet::Fraktur, 'C') => 'ℭ',
        (Alphabet::Fraktur, 'H') => 'ℌ',
        (Alphabet::Fraktur, 'I') => 'ℑ',
        (Alphabet::Fraktur, 'R') => 'ℜ',
        (Alphabet::Fraktur, 'Z') => 'ℨ',
        _ => '\0',
    };
    if exception != '\0' {
        return exception;
    }
    // Starts of capitals, small letters, digits, capital and small Greek.
    let (upper, lower, digit, greek_upper, greek_lower) = match alphabet {
        Alphabet::Italic => (0x1d434, 0x1d44e, 0, 0, 0x1d6fc),
        Alphabet::Bold => (0x1d400, 0x1d41a, 0x1d7ce, 0x1d6a8, 0x1d6c2),
        Alphabet::Blackboard => (0x1d538, 0x1d552, 0x1d7d8, 0, 0),
        Alphabet::Script => (0x1d49c, 0, 0, 0, 0),
        Alphabet::Fraktur => (0x1d504, 0x1d51e, 0, 0, 0),
    };
    let (start, first) = match c {
        'A'..='Z' => (upper, 'A'),
        'a'..='z' => (lower, 'a'),
        '0'..='9' => (digit, '0'),
        'Α'..='Ω' => (greek_upper, 'Α'),
        'α'..='ω' => (greek_lower, 'α'),
        _ => return c,
    };
    if start == 0 { c } else { char::from_u32(start + (c as u32 - first as u32)).unwrap_or(c) }
}

const SYMBOLS: &[(&str, char, Class)] = {
    use Class::{Binary as B, Close as C, Open as P, Ordinary as O, Punctuation as U, Relation as R};
    &[
        ("alpha", 'α', O),
        ("beta", 'β', O),
        ("gamma", 'γ', O),
        ("delta", 'δ', O),
        ("epsilon", 'ϵ', O),
        ("varepsilon", 'ε', O),
        ("zeta", 'ζ', O),
        ("eta", 'η', O),
        ("theta", 'θ', O),
        ("vartheta", 'ϑ', O),
        ("iota", 'ι', O),
        ("kappa", 'κ', O),
        ("lambda", 'λ', O),
        ("mu", 'μ', O),
        ("nu", 'ν', O),
        ("xi", 'ξ', O),
        ("pi", 'π', O),
        ("varpi", 'ϖ', O),
        ("rho", 'ρ', O),
        ("varrho", 'ϱ', O),
        ("sigma", 'σ', O),
        ("varsigma", 'ς', O),
        ("tau", 'τ', O),
        ("upsilon", 'υ', O),
        ("phi", 'ϕ', O),
        ("varphi", 'φ', O),
        ("chi", 'χ', O),
        ("psi", 'ψ', O),
        ("omega", 'ω', O),
        ("Gamma", 'Γ', O),
        ("Delta", 'Δ', O),
        ("Theta", 'Θ', O),
        ("Lambda", 'Λ', O),
        ("Xi", 'Ξ', O),
        ("Pi", 'Π', O),
        ("Sigma", 'Σ', O),
        ("Upsilon", 'Υ', O),
        ("Phi", 'Φ', O),
        ("Psi", 'Ψ', O),
        ("Omega", 'Ω', O),
        ("infty", '∞', O),
        ("partial", '∂', O),
        ("nabla", '∇', O),
        ("hbar", 'ℏ', O),
        ("ell", 'ℓ', O),
        ("Re", 'ℜ', O),
        ("Im", 'ℑ', O),
        ("aleph", 'ℵ', O),
        ("emptyset", '∅', O),
        ("varnothing", '∅', O),
        ("forall", '∀', O),
        ("exists", '∃', O),
        ("neg", '¬', O),
        ("lnot", '¬', O),
        ("angle", '∠', O),
        ("top", '⊤', O),
        ("bot", '⊥', O),
        ("prime", '′', O),
        ("degree", '°', O),
        ("ldots", '…', O),
        ("dots", '…', O),
        ("dotsc", '…', O),
        ("cdots", '⋯', O),
        ("dotsb", '⋯', O),
        ("vdots", '⋮', O),
        ("ddots", '⋱', O),
        ("square", '□', O),
        ("Box", '□', O),
        ("blacksquare", '■', O),
        ("triangle", '△', O),
        ("star", '⋆', B),
        ("checkmark", '✓', O),
        ("dagger", '†', B),
        ("imath", 'ı', O),
        ("jmath", 'ȷ', O),
        ("backslash", '\\', O),
        ("pm", '±', B),
        ("mp", '∓', B),
        ("times", '×', B),
        ("div", '÷', B),
        ("cdot", '⋅', B),
        ("ast", '∗', B),
        ("circ", '∘', B),
        ("bullet", '∙', B),
        ("oplus", '⊕', B),
        ("ominus", '⊖', B),
        ("otimes", '⊗', B),
        ("odot", '⊙', B),
        ("cup", '∪', B),
        ("cap", '∩', B),
        ("setminus", '∖', B),
        ("wedge", '∧', B),
        ("land", '∧', B),
        ("vee", '∨', B),
        ("lor", '∨', B),
        ("sqcup", '⊔', B),
        ("sqcap", '⊓', B),
        ("leq", '≤', R),
        ("le", '≤', R),
        ("geq", '≥', R),
        ("ge", '≥', R),
        ("lt", '<', R),
        ("gt", '>', R),
        ("neq", '≠', R),
        ("ne", '≠', R),
        ("approx", '≈', R),
        ("equiv", '≡', R),
        ("sim", '∼', R),
        ("simeq", '≃', R),
        ("cong", '≅', R),
        ("propto", '∝', R),
        ("ll", '≪', R),
        ("gg", '≫', R),
        ("in", '∈', R),
        ("notin", '∉', R),
        ("ni", '∋', R),
        ("subset", '⊂', R),
        ("supset", '⊃', R),
        ("subseteq", '⊆', R),
        ("supseteq", '⊇', R),
        ("subsetneq", '⊊', R),
        ("mid", '∣', R),
        ("nmid", '∤', R),
        ("parallel", '∥', R),
        ("perp", '⟂', R),
        ("vdash", '⊢', R),
        ("models", '⊨', R),
        ("prec", '≺', R),
        ("succ", '≻', R),
        ("preceq", '⪯', R),
        ("succeq", '⪰', R),
        ("doteq", '≐', R),
        ("coloneqq", '≔', R),
        ("triangleq", '≜', R),
        ("to", '→', R),
        ("rightarrow", '→', R),
        ("leftarrow", '←', R),
        ("gets", '←', R),
        ("leftrightarrow", '↔', R),
        ("Rightarrow", '⇒', R),
        ("implies", '⟹', R),
        ("Leftarrow", '⇐', R),
        ("impliedby", '⟸', R),
        ("Leftrightarrow", '⇔', R),
        ("iff", '⟺', R),
        ("longrightarrow", '⟶', R),
        ("longleftarrow", '⟵', R),
        ("Longrightarrow", '⟹', R),
        ("mapsto", '↦', R),
        ("uparrow", '↑', R),
        ("downarrow", '↓', R),
        ("hookrightarrow", '↪', R),
        ("rightharpoonup", '⇀', R),
        ("rightleftharpoons", '⇌', R),
        ("nearrow", '↗', R),
        ("searrow", '↘', R),
        ("therefore", '∴', R),
        ("because", '∵', R),
        ("colon", ':', U),
        ("langle", '⟨', P),
        ("rangle", '⟩', C),
        ("lfloor", '⌊', P),
        ("rfloor", '⌋', C),
        ("lceil", '⌈', P),
        ("rceil", '⌉', C),
        ("lbrace", '{', P),
        ("rbrace", '}', C),
        ("lbrack", '[', P),
        ("rbrack", ']', C),
    ]
};

// ---- layout ----

enum Mark {
    /// Text whose baseline starts at the position.
    Text(Pos2, String, FontId),
    Fill(Rect),
    Line(Vec<Pos2>, f32),
    Curve([Pos2; 4], f32),
    Frame(Rect, f32),
}

/// A laid out piece. Its origin is on the baseline at the left.
#[derive(Default)]
struct Piece {
    width: f32,
    ascent: f32,
    descent: f32,
    marks: Vec<Mark>,
}

impl Piece {
    fn height(&self) -> f32 {
        self.ascent + self.descent
    }

    /// Puts another piece into this one.
    fn place(&mut self, other: Piece, at: Vec2) {
        self.ascent = self.ascent.max(other.ascent - at.y);
        self.descent = self.descent.max(other.descent + at.y);
        self.marks.extend(other.marks.into_iter().map(|mark| mark.moved(at)));
    }

    fn append(&mut self, other: Piece) {
        let width = other.width;
        self.place(other, vec2(self.width, 0.0));
        self.width += width;
    }
}

impl Mark {
    fn moved(self, by: Vec2) -> Self {
        match self {
            Self::Text(at, text, font) => Self::Text(at + by, text, font),
            Self::Fill(rect) => Self::Fill(rect.translate(by)),
            Self::Line(points, width) => Self::Line(points.into_iter().map(|point| point + by).collect(), width),
            Self::Curve(points, width) => Self::Curve(points.map(|point| point + by), width),
            Self::Frame(rect, width) => Self::Frame(rect.translate(by), width),
        }
    }
}

struct Setter<'a> {
    ctx: &'a Context,
    family: FontFamily,
}

#[derive(Clone, Copy)]
struct Mode {
    size: f32,
    /// Full-size fractions, and limits above and below.
    display: bool,
}

impl Mode {
    fn script(self, base: f32) -> Self {
        Self { size: (self.size * 0.72).max(base * 0.55), display: false }
    }
}

impl Setter<'_> {
    fn glyphs(&self, text: &str, font: FontId) -> Piece {
        let galley = self.ctx.fonts_mut(|f| f.layout_no_wrap(text.to_owned(), font.clone(), Color32::WHITE));
        let mut piece = Piece { width: galley.size().x, ..Piece::default() };
        for glyph in galley.rows.iter().flat_map(|row| &row.glyphs) {
            // The ink, because the font's own line height leaves room for the tallest symbols.
            let (top, height) = (glyph.uv_rect.offset.y, glyph.uv_rect.size.y);
            piece.ascent = piece.ascent.max(-top);
            piece.descent = piece.descent.max(top + height);
        }
        piece.marks.push(Mark::Text(Pos2::ZERO, text.to_owned(), font));
        piece
    }

    fn math(&self, text: &str, size: f32) -> Piece {
        self.glyphs(text, FontId::new(size, self.family.clone()))
    }

    /// Where fraction lines and tall brackets are centred, above the baseline.
    fn axis(size: f32) -> f32 {
        size * 0.26
    }

    fn set(&self, node: &Node, mode: Mode, base: f32) -> Piece {
        let size = mode.size;
        let line = (size * 0.055).max(0.9);
        match node {
            Node::Glyphs(text, _) => self.math(text, size),
            Node::Words(text) => {
                // The normal text font, with its spaces.
                let font = if text.starts_with('\\') {
                    FontId::monospace(size * 0.8)
                } else {
                    FontId::new(size, self.family.clone())
                };
                self.glyphs(text, font)
            }
            Node::Big('\0', _) => Piece::default(),
            Node::Big(symbol, _) => {
                let tall = matches!(symbol, '∫' | '∬' | '∭' | '∮');
                let scale = if !mode.display {
                    1.1
                } else if tall {
                    1.7
                } else {
                    1.45
                };
                let mut inside = self.math(&symbol.to_string(), size * scale);
                let shift = (inside.ascent - inside.descent) / 2.0 - Self::axis(size);
                let width = inside.width;
                (inside.ascent, inside.descent) = (inside.ascent - shift, inside.descent + shift);
                inside.marks = inside.marks.into_iter().map(|mark| mark.moved(vec2(0.0, shift))).collect();
                inside.width = width + size * 0.08;
                inside
            }
            Node::Space(amount) => Piece { width: amount * size, ..Piece::default() },
            Node::Row(nodes) => self.row(nodes, mode, base),
            Node::Scripts { base: inner, sub, sup } => self.scripts(inner, sub.as_deref(), sup.as_deref(), mode, base),
            Node::Fraction { over, under, line: has_line } => {
                let inner = if mode.display { Mode { size, display: false } } else { mode.script(base) };
                let (over, under) = (self.set(over, inner, base), self.set(under, inner, base));
                let gap = size * 0.18;
                let width = over.width.max(under.width) + size * 0.2;
                let axis = Self::axis(size);
                let mut piece = Piece { width: width + size * 0.12, ..Piece::default() };
                let x = size * 0.06;
                if *has_line {
                    let rule = Rect::from_min_size(pos2(x, -axis - line / 2.0), vec2(width, line));
                    piece.marks.push(Mark::Fill(rule));
                }
                let (over_at, under_at) = (-axis - gap - over.descent, -axis + gap + under.ascent);
                let center = |inside: &Piece| x + (width - inside.width) / 2.0;
                let (left, right) = (center(&over), center(&under));
                piece.place(over, vec2(left, over_at));
                piece.place(under, vec2(right, under_at));
                piece
            }
            Node::Root { of, index } => {
                let inside = self.set(of, mode, base);
                let (top, bottom) = (inside.ascent + size * 0.18, inside.descent.max(size * 0.05));
                let hook = size * 0.55;
                let mut piece = Piece::default();
                let mut left = 0.0;
                if let Some(index) = index {
                    let index = self.set(index, mode.script(base), base);
                    left = (index.width - hook * 0.45).max(0.0);
                    let raised = -(top - bottom) * 0.5 - size * 0.15;
                    piece.place(index, vec2(0.0, raised));
                }
                let width = inside.width;
                let points = [(0.0, -size * 0.22), (hook * 0.3, -size * 0.3), (hook * 0.6, bottom), (hook, -top)];
                let mut points: Vec<Pos2> = points.into_iter().map(|(x, y)| pos2(left + x, y)).collect();
                points.push(pos2(left + hook + width + size * 0.08, -top));
                piece.marks.push(Mark::Line(points, line));
                piece.place(inside, vec2(left + hook + size * 0.04, 0.0));
                piece.ascent = piece.ascent.max(top + line);
                piece.width = left + hook + width + size * 0.12;
                piece
            }
            Node::Fenced(open, inside, close) => {
                let inside = self.set(inside, mode, base);
                let axis = Self::axis(size);
                // Brackets reach equally far above and below the axis.
                let reach = (inside.ascent - axis).max(inside.descent + axis).max(size * 0.42) + size * 0.06;
                let mut piece = Piece::default();
                piece.append(self.fence(*open, reach, size));
                piece.append(inside);
                piece.append(self.fence(*close, reach, size));
                piece
            }
            Node::Accent(symbol, of) => {
                let inside = self.set(of, mode, base);
                let (width, top) = (inside.width, inside.ascent + size * 0.1);
                let mut piece = Piece { width, ..Piece::default() };
                // Letters lean to the right, and so does their top.
                let middle = width / 2.0 + size * 0.06;
                let wide = (width * 0.4).clamp(size * 0.16, size * 0.9);
                piece.place(inside, Vec2::ZERO);
                match symbol {
                    '^' => {
                        let points = [(-wide, 0.0), (0.0, -size * 0.16), (wide, 0.0)];
                        let points = points.map(|(x, y)| pos2(middle + x, y - top)).to_vec();
                        piece.marks.push(Mark::Line(points, line));
                    }
                    '~' => {
                        let points =
                            [(-wide, 0.0), (-wide * 0.3, -size * 0.2), (wide * 0.3, size * 0.1), (wide, -size * 0.1)];
                        piece.marks.push(Mark::Curve(points.map(|(x, y)| pos2(middle + x, y - top)), line));
                    }
                    '→' => {
                        let wide = (width * 0.5).max(size * 0.25);
                        let (tip, y, head) = (middle + wide, -top - size * 0.04, size * 0.11);
                        piece.marks.push(Mark::Line(vec![pos2(middle - wide, y), pos2(tip, y)], line));
                        let arrow =
                            vec![pos2(tip - head, y - head * 0.8), pos2(tip, y), pos2(tip - head, y + head * 0.8)];
                        piece.marks.push(Mark::Line(arrow, line));
                    }
                    dots => {
                        let side = size * 0.11;
                        let places: &[f32] = if *dots == ':' { &[-0.13, 0.13] } else { &[0.0] };
                        for place in places {
                            let at = pos2(middle + place * size, -top - side / 2.0);
                            piece.marks.push(Mark::Fill(Rect::from_center_size(at, Vec2::splat(side))));
                        }
                    }
                }
                piece.ascent = piece.ascent.max(top + size * 0.18);
                piece
            }
            Node::Line { of, above } => {
                let mut piece = self.set(of, mode, base);
                let y = if *above { -piece.ascent - size * 0.12 } else { piece.descent + size * 0.1 };
                piece.marks.push(Mark::Fill(Rect::from_min_size(pos2(size * 0.03, y), vec2(piece.width, line))));
                piece.ascent = piece.ascent.max(line - y);
                piece.descent = piece.descent.max(y + line);
                piece
            }
            Node::Boxed(of) => {
                let inside = self.set(of, mode, base);
                let pad = size * 0.35;
                let (width, ascent, descent) = (inside.width + 2.0 * pad, inside.ascent + pad, inside.descent + pad);
                let mut piece = Piece { width, ascent, descent, marks: Vec::new() };
                piece.marks.push(Mark::Frame(Rect::from_min_max(pos2(0.0, -ascent), pos2(width, descent)), line));
                piece.place(inside, vec2(pad, 0.0));
                piece
            }
            Node::Table { rows, style } => self.table(rows, *style, mode, base),
        }
    }

    fn row(&self, nodes: &[Node], mode: Mode, base: f32) -> Piece {
        let mut piece = Piece::default();
        let mut before: Option<Class> = None;
        for (index, node) in nodes.iter().enumerate() {
            let class = class(node);
            // A sign at the start or after another operator belongs to what follows.
            let is_sign = class == Class::Binary
                && (index + 1 == nodes.len()
                    || before.is_none_or(|before| !matches!(before, Class::Ordinary | Class::Close)));
            let class = if is_sign { Class::Ordinary } else { class };
            // Small formulas in exponents have no room for spaces.
            let space = match (before, class) {
                _ if mode.size < base * 0.8 => 0.0,
                (None, _) | (_, Class::Close) if class != Class::Relation => 0.0,
                (Some(Class::Relation), Class::Relation) => 0.0,
                (Some(Class::Relation), _) | (Some(_), Class::Relation) => 0.28,
                (Some(Class::Binary), _) | (Some(_), Class::Binary) => 0.22,
                (Some(Class::Punctuation), _) => 0.17,
                _ => 0.0,
            };
            piece.width += space * mode.size;
            piece.append(self.set(node, mode, base));
            if !matches!(node, Node::Space(_)) {
                before = Some(class);
            }
        }
        piece
    }

    fn scripts(&self, inner: &Node, sub: Option<&Node>, sup: Option<&Node>, mode: Mode, base: f32) -> Piece {
        let size = mode.size;
        let limits = match inner {
            Node::Big(_, above) => *above,
            Node::Row(nodes) => matches!(nodes.first(), Some(Node::Big('\0', _))),
            _ => false,
        };
        let inside = self.set(inner, mode, base);
        let small = mode.script(base);
        let (sub, sup) = (sub.map(|node| self.set(node, small, base)), sup.map(|node| self.set(node, small, base)));
        let mut piece = Piece::default();
        if limits && mode.display {
            let width = [Some(&inside), sub.as_ref(), sup.as_ref()].into_iter().flatten();
            let width = width.map(|piece| piece.width).fold(0.0, f32::max);
            let (top, bottom) = (inside.ascent, inside.descent);
            let gap = size * 0.14;
            let center = |part: &Piece| (width - part.width) / 2.0;
            let x = center(&inside);
            piece.place(inside, vec2(x, 0.0));
            if let Some(sup) = sup {
                let at = vec2(center(&sup), -top - gap - sup.descent);
                piece.place(sup, at);
            }
            if let Some(sub) = sub {
                let at = vec2(center(&sub), bottom + gap + sub.ascent);
                piece.place(sub, at);
            }
            piece.width = width + size * 0.08;
            return piece;
        }
        // Tall bases carry their scripts at the corners.
        let mut up = (inside.ascent - size * 0.32).max(size * 0.36);
        let mut down = (inside.descent + size * 0.06).max(size * 0.18);
        if let (Some(sub), Some(sup)) = (&sub, &sup) {
            let overlap = size * 0.1 - (down - sub.ascent + up - sup.descent);
            if overlap > 0.0 {
                up += overlap / 2.0;
                down += overlap / 2.0;
            }
        }
        let x = inside.width + size * 0.04;
        piece.append(inside);
        let mut width = 0.0f32;
        for (part, y) in [(sup, -up), (sub, down)] {
            if let Some(part) = part {
                width = width.max(part.width);
                piece.place(part, vec2(x, y));
            }
        }
        piece.width = x + width + size * 0.05;
        piece
    }

    fn table(&self, rows: &[Vec<Node>], style: TableStyle, mode: Mode, base: f32) -> Piece {
        let size = mode.size;
        let inner = Mode { size, display: mode.display && style == TableStyle::Aligned };
        let cells: Vec<Vec<Piece>> =
            rows.iter().map(|row| row.iter().map(|cell| self.set(cell, inner, base)).collect()).collect();
        let columns = cells.iter().map(Vec::len).max().unwrap_or(0);
        let width_of =
            |column: usize| cells.iter().filter_map(|row| row.get(column)).map(|cell| cell.width).fold(0.0, f32::max);
        let widths: Vec<f32> = (0..columns).map(width_of).collect();
        // Pairs of aligned columns meet at the relation sign.
        let gap = |column: usize| match style {
            TableStyle::Aligned if column.is_multiple_of(2) => size * 0.28,
            _ => size,
        };
        let lead = size * if style == TableStyle::Aligned { 0.55 } else { 0.4 };
        let heights = cells.iter().map(|row| {
            let most = |of: fn(&Piece) -> f32, least: f32| row.iter().map(of).fold(least, f32::max);
            (most(|cell| cell.ascent, size * 0.62), most(|cell| cell.descent, size * 0.2))
        });
        let heights: Vec<(f32, f32)> = heights.collect();
        let total = heights.iter().map(|(a, d)| a + d).sum::<f32>() + lead * heights.len().saturating_sub(1) as f32;

        let mut piece = Piece::default();
        let mut y = -Self::axis(size) - total / 2.0;
        for (row, (ascent, descent)) in cells.into_iter().zip(heights) {
            let mut x = 0.0;
            for (column, cell) in row.into_iter().enumerate() {
                let room = widths[column] - cell.width;
                let shift = match style {
                    TableStyle::Centered => room / 2.0,
                    TableStyle::Aligned if column.is_multiple_of(2) => room,
                    _ => 0.0,
                };
                piece.place(cell, vec2(x + shift, y + ascent));
                x += widths[column] + gap(column);
            }
            y += ascent + descent + lead;
        }
        let gaps: f32 = (0..columns.saturating_sub(1)).map(gap).sum();
        piece.width = widths.iter().sum::<f32>() + gaps;
        piece
    }

    /// A bracket that reaches this far above and below the axis. Small ones come from the font.
    fn fence(&self, symbol: char, reach: f32, size: f32) -> Piece {
        if symbol == '.' {
            return Piece { width: size * 0.08, ..Piece::default() };
        }
        if reach < size * 0.62 {
            return self.math(&symbol.to_string(), size);
        }
        let axis = Self::axis(size);
        let (top, middle, bottom) = (-axis - reach, -axis, -axis + reach);
        let line = (size * 0.07).max(1.0);
        let width = size * 0.42;
        let (near, far) = (size * 0.1, size * 0.32);
        let mut piece = Piece { width, ascent: -top, descent: bottom, marks: Vec::new() };
        let mut polyline = |points: &[(f32, f32)]| {
            piece.marks.push(Mark::Line(points.iter().map(|(x, y)| pos2(*x, *y)).collect(), line));
        };
        match symbol {
            '[' => polyline(&[(far, top), (near, top), (near, bottom), (far, bottom)]),
            ']' => polyline(&[(near, top), (far, top), (far, bottom), (near, bottom)]),
            '⌈' => polyline(&[(far, top), (near, top), (near, bottom)]),
            '⌉' => polyline(&[(near, top), (far, top), (far, bottom)]),
            '⌊' => polyline(&[(near, top), (near, bottom), (far, bottom)]),
            '⌋' => polyline(&[(far, top), (far, bottom), (near, bottom)]),
            '⟨' => polyline(&[(far, top), (near, middle), (far, bottom)]),
            '⟩' => polyline(&[(near, top), (far, middle), (near, bottom)]),
            '|' | '∣' => polyline(&[(width / 2.0, top), (width / 2.0, bottom)]),
            '‖' => {
                polyline(&[(width * 0.35, top), (width * 0.35, bottom)]);
                polyline(&[(width * 0.65, top), (width * 0.65, bottom)]);
            }
            '(' | ')' => {
                let (tips, belly) = if symbol == '(' { (far, near - far * 0.35) } else { (near, far + near) };
                let bend = reach * 0.55;
                let points = [pos2(tips, top), pos2(belly, top + bend), pos2(belly, bottom - bend), pos2(tips, bottom)];
                piece.marks.push(Mark::Curve(points, line * 1.15));
            }
            '{' | '}' => {
                let (tips, spine, nose) =
                    if symbol == '{' { (far, 0.21 * size, near * 0.4) } else { (near, 0.21 * size, width) };
                for (end, sign) in [(top, 1.0), (bottom, -1.0)] {
                    let turn = size * 0.35 * sign;
                    let first =
                        [pos2(tips, end), pos2(spine, end), pos2(spine, end + turn * 0.4), pos2(spine, end + turn)];
                    let last = [
                        pos2(spine, middle - turn),
                        pos2(spine, middle - turn * 0.4),
                        pos2(spine, middle),
                        pos2(nose, middle),
                    ];
                    piece.marks.push(Mark::Curve(first, line));
                    piece.marks.push(Mark::Line(vec![pos2(spine, end + turn), pos2(spine, middle - turn)], line));
                    piece.marks.push(Mark::Curve(last, line));
                }
            }
            other => return self.math(&other.to_string(), size),
        }
        piece
    }
}

fn class(node: &Node) -> Class {
    match node {
        Node::Glyphs(_, class) => *class,
        Node::Scripts { base, .. } => class(base),
        _ => Class::Ordinary,
    }
}

/// A formula ready to draw.
pub struct Formula {
    piece: Piece,
}

impl Formula {
    /// The font must be [`ready`].
    pub fn new(ctx: &Context, latex: &str, size: f32, display: bool) -> Self {
        let setter = Setter { ctx, family: FontFamily::Name(FAMILY.into()) };
        // Cambria is smaller than the interface font at the same size.
        let size = size * 1.12;
        Self { piece: setter.set(&parse(latex), Mode { size, display }, size) }
    }

    pub fn size(&self) -> Vec2 {
        vec2(self.piece.width, self.piece.height())
    }

    pub fn ascent(&self) -> f32 {
        self.piece.ascent
    }

    /// `at` is the left end of the baseline.
    pub fn paint(&self, painter: &Painter, at: Pos2, color: Color32) {
        let by = at.to_vec2();
        for mark in &self.piece.marks {
            match mark {
                Mark::Text(pos, text, font) => {
                    let galley = painter.layout_no_wrap(text.clone(), font.clone(), color);
                    let baseline = galley.rows.first().and_then(|row| Some(row.pos.y + row.glyphs.first()?.pos.y));
                    painter.galley(*pos + by - vec2(0.0, baseline.unwrap_or_default()), Arc::clone(&galley), color);
                }
                Mark::Fill(rect) => {
                    // Thin lines stay sharp on whole pixels.
                    let pixel = painter.pixels_per_point();
                    let rect = rect.translate(by);
                    let height = (rect.height() * pixel).round().max(1.0) / pixel;
                    let top = (rect.top() * pixel).round() / pixel;
                    let rect = Rect::from_min_max(pos2(rect.left(), top), pos2(rect.right(), top + height));
                    painter.rect_filled(rect, 0.0, color);
                }
                Mark::Line(points, width) => {
                    let points = points.iter().map(|point| *point + by).collect();
                    painter.add(PathShape::line(points, Stroke::new(*width, color)));
                }
                Mark::Curve(points, width) => {
                    let points = points.map(|point| point + by);
                    let stroke = Stroke::new(*width, color);
                    painter.add(CubicBezierShape::from_points_stroke(points, false, Color32::TRANSPARENT, stroke));
                }
                Mark::Frame(rect, width) => {
                    let stroke = Stroke::new(*width, color);
                    painter.rect_stroke(rect.translate(by), 2.0, stroke, egui::StrokeKind::Inside);
                }
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A short form of the tree.
    fn show(node: &Node) -> String {
        let all = |nodes: &[Node]| nodes.iter().map(show).collect::<String>();
        match node {
            Node::Glyphs(text, _) | Node::Words(text) => text.clone(),
            Node::Big('\0', _) => String::new(),
            Node::Big(symbol, _) => symbol.to_string(),
            Node::Space(_) => " ".into(),
            Node::Row(nodes) => all(nodes),
            Node::Scripts { base, sub, sup } => {
                let part = |sign: &str, node: &Option<Box<Node>>| {
                    node.as_ref().map(|node| format!("{sign}({})", show(node))).unwrap_or_default()
                };
                format!("{}{}{}", show(base), part("_", sub), part("^", sup))
            }
            Node::Fraction { over, under, .. } => format!("({}/{})", show(over), show(under)),
            Node::Root { of, index } => {
                format!("√{}({})", index.as_ref().map(|node| show(node)).unwrap_or_default(), show(of))
            }
            Node::Fenced(open, inside, close) => format!("{open}{}{close}", show(inside)),
            Node::Accent(symbol, of) => format!("{}{symbol}", show(of)),
            Node::Line { of, .. } => format!("{}¯", show(of)),
            Node::Boxed(of) => format!("[{}]", show(of)),
            Node::Table { rows, .. } => rows.iter().map(|row| all(row)).collect::<Vec<_>>().join("\n"),
        }
    }

    fn read(latex: &str) -> String {
        // Back to plain letters, to keep the expectations readable.
        let plain = |c: char| match c as u32 {
            n @ 0x1d434..=0x1d44d => char::from(b'A' + (n - 0x1d434) as u8),
            n @ 0x1d44e..=0x1d467 => char::from(b'a' + (n - 0x1d44e) as u8),
            _ => c,
        };
        show(&parse(latex)).chars().map(plain).collect()
    }

    #[test]
    fn everyday_formulas() {
        assert_eq!(read("x^2 + y_i"), "x^(2)+y_(i)");
        assert_eq!(read(r"\frac{-b \pm \sqrt{b^2-4ac}}{2a}"), "(−b±√(b^(2)−4ac)/2a)");
        assert_eq!(read(r"\sum_{i=1}^n i"), "∑_(i=1)^(n)i");
        assert_eq!(read(r"\left( \frac12 \right]"), "((1/2)]");
        assert_eq!(read(r"\mathbb{R}^n \to \mathbb{R}"), "ℝ^(n)→ℝ");
        assert_eq!(read(r"f'(x) = \text{ if } x"), "f^(′)(x)= if x");
        assert_eq!(read(r"\sqrt[3]{x}"), "√3(x)");
        assert_eq!(read("3.14."), "3.14.");
    }

    #[test]
    fn tables_and_lines() {
        assert_eq!(read(r"\begin{pmatrix} a & b \\ c & d \end{pmatrix}"), "(ab\ncd)");
        assert_eq!(read(r"\begin{cases} 1 & x>0 \\ 0 \end{cases}"), "{1x>0\n0.");
        assert_eq!(read(r"a &= b \\ &= c"), "a=b\n=c");
    }

    #[test]
    fn unknown_and_broken_input_is_shown() {
        assert_eq!(read(r"\mystery x"), r"\mysteryx");
        for latex in
            ["{", "}", "x^", "\\frac{a", "\\left(", "\\begin{matrix}", "\\", "&&", "a}b", "\\right)", "_", "\\end{x}"]
        {
            read(latex);
        }
        assert_eq!(read("a}b"), "ab");
        read(&"{".repeat(5000));
        read(&"\\sqrt".repeat(5000));
    }
}
