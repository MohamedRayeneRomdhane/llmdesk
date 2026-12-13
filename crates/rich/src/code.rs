//! Colours for code. One small scanner covers most languages, because they differ mainly in their
//! keywords, comments and quotes. It never fails: unknown languages are shown with strings, numbers
//! and common comments coloured.

use egui::text::{LayoutJob, TextFormat};
use egui::{Color32, FontId};

use crate::Palette;

#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Token {
    Plain,
    Keyword,
    String,
    Number,
    Comment,
    Function,
    Type,
    Added,
    Removed,
}

struct Language {
    names: &'static [&'static str],
    label: &'static str,
    line_comments: &'static [&'static str],
    block_comment: Option<(&'static str, &'static str)>,
    quotes: &'static str,
    keywords: &'static str,
    ignore_case: bool,
}

const C_STYLE: Option<(&str, &str)> = Some(("/*", "*/"));

const LANGUAGES: &[Language] = &[
    Language {
        names: &["rust", "rs"],
        label: "Rust",
        line_comments: &["//"],
        block_comment: C_STYLE,
        quotes: "\"",
        keywords: "as async await break const continue crate dyn else enum extern false fn for if impl in let loop match \
                   mod move mut pub ref return self Self static struct super trait true type unsafe use where while",
        ignore_case: false,
    },
    Language {
        names: &["python", "py"],
        label: "Python",
        line_comments: &["#"],
        block_comment: None,
        quotes: "\"'",
        keywords: "and as assert async await break case class continue def del elif else except False finally for from \
                   global if import in is lambda match None nonlocal not or pass raise return self True try while with \
                   yield",
        ignore_case: false,
    },
    Language {
        names: &["javascript", "js", "jsx", "typescript", "ts", "tsx", "mjs"],
        label: "JavaScript",
        line_comments: &["//"],
        block_comment: C_STYLE,
        quotes: "\"'`",
        keywords: "abstract any as async await boolean break case catch class const continue declare default delete do \
                   else enum export extends false finally for from function get if implements import in instanceof \
                   interface let new null number of private protected public readonly return set static string super \
                   switch this throw true try type typeof undefined var void while yield",
        ignore_case: false,
    },
    Language {
        names: &["json", "jsonc", "json5"],
        label: "JSON",
        line_comments: &["//"],
        block_comment: C_STYLE,
        quotes: "\"",
        keywords: "true false null",
        ignore_case: false,
    },
    Language {
        names: &["bash", "sh", "shell", "zsh", "console"],
        label: "Shell",
        line_comments: &["#"],
        block_comment: None,
        quotes: "\"'",
        keywords: "case cd do done echo elif else esac exit export fi for function if in local return set source sudo \
                   then unset until while",
        ignore_case: false,
    },
    Language {
        names: &["powershell", "ps1", "pwsh"],
        label: "PowerShell",
        line_comments: &["#"],
        block_comment: Some(("<#", "#>")),
        quotes: "\"'",
        keywords: "begin break catch continue do else elseif end exit filter finally for foreach function if in param \
                   process return switch throw trap try until while",
        ignore_case: true,
    },
    Language {
        names: &["c", "cpp", "c++", "h", "hpp", "cc"],
        label: "C++",
        line_comments: &["//"],
        block_comment: C_STYLE,
        quotes: "\"'",
        keywords: "auto bool break case catch char class const constexpr continue default delete do double else enum \
                   explicit extern false float for friend if include inline int long namespace new noexcept nullptr \
                   operator override private protected public return short signed sizeof static struct switch template \
                   this throw true try typedef typename union unsigned using virtual void volatile while define ifdef \
                   ifndef endif pragma",
        ignore_case: false,
    },
    Language {
        names: &["csharp", "cs", "c#", "java", "kotlin", "kt", "swift", "scala", "dart"],
        label: "Code",
        line_comments: &["//"],
        block_comment: C_STYLE,
        quotes: "\"'",
        keywords: "abstract as async await base bool boolean break byte case catch char class const continue data \
                   decimal default do double else enum extends extension false final finally float for foreach fun func \
                   get guard if implements import in init int interface internal is let long namespace new nil null \
                   object open out override package params private protected public readonly record ref return sealed \
                   self set short static string struct super switch this throw throws true try typeof using val var \
                   virtual void when where while yield",
        ignore_case: false,
    },
    Language {
        names: &["go", "golang"],
        label: "Go",
        line_comments: &["//"],
        block_comment: C_STYLE,
        quotes: "\"'`",
        keywords: "break case chan const continue default defer else fallthrough false for func go goto if import \
                   interface map nil package range return select struct switch true type var",
        ignore_case: false,
    },
    Language {
        names: &["html", "xml", "svg", "vue", "svelte"],
        label: "HTML",
        line_comments: &[],
        block_comment: Some(("<!--", "-->")),
        quotes: "\"'",
        keywords: "",
        ignore_case: false,
    },
    Language {
        names: &["css", "scss", "less"],
        label: "CSS",
        line_comments: &["//"],
        block_comment: C_STYLE,
        quotes: "\"'",
        keywords: "auto inherit initial none important media keyframes import from to",
        ignore_case: false,
    },
    Language {
        names: &["toml", "ini", "yaml", "yml", "dockerfile", "makefile", "cfg", "conf"],
        label: "Config",
        line_comments: &["#", ";"],
        block_comment: None,
        quotes: "\"'",
        keywords: "true false null yes no on off FROM RUN COPY CMD ENTRYPOINT ENV WORKDIR EXPOSE ARG",
        ignore_case: false,
    },
    Language {
        names: &["sql", "postgres", "mysql", "sqlite"],
        label: "SQL",
        line_comments: &["--"],
        block_comment: C_STYLE,
        quotes: "\"'",
        keywords: "add all alter and as asc begin between by cascade case check column commit constraint create cross \
                   database default delete desc distinct drop else end exists false foreign from full group having if in \
                   index inner insert into is join key left like limit not null offset on or order outer primary \
                   references returning right rollback select set table then true union unique update using values view \
                   when where with",
        ignore_case: true,
    },
    Language {
        names: &["ruby", "rb", "lua", "r", "php", "perl", "elixir", "ex", "haskell", "hs"],
        label: "Code",
        line_comments: &["#", "--", "//"],
        block_comment: None,
        quotes: "\"'",
        keywords: "and begin break case class data def defmodule deriving do else elseif elsif end ensure extends false \
                   fn for foreach function if import in instance let library local module new next nil not null or \
                   private public repeat rescue require return self static then true type unless until use where while \
                   yield",
        ignore_case: false,
    },
];

const OTHER: Language = Language {
    names: &[],
    label: "",
    line_comments: &["//", "#"],
    block_comment: C_STYLE,
    quotes: "\"",
    keywords: "",
    ignore_case: false,
};

fn language(name: &str) -> &'static Language {
    let name = name.to_ascii_lowercase();
    LANGUAGES.iter().find(|language| language.names.contains(&name.as_str())).unwrap_or(&OTHER)
}

/// What to call it above a code block.
pub fn label(name: &str) -> &str {
    match language(name).label {
        "" | "Code" | "Config" => name,
        "JavaScript" if name.starts_with('t') => "TypeScript",
        label => label,
    }
}

/// Text for people: only headings, quotes and fences of Markdown stand out.
fn prose(text: &str) -> Vec<(Token, &str)> {
    let token = |line: &str| match line.trim_start() {
        line if line.starts_with('#') => Token::Keyword,
        line if line.starts_with(['>']) || line.starts_with("```") || line.starts_with("---") => Token::Comment,
        _ => Token::Plain,
    };
    text.split_inclusive('\n').map(|line| (token(line), line)).collect()
}

/// Splits code into coloured pieces that together are exactly the input.
pub fn tokens<'a>(name: &str, code: &'a str) -> Vec<(Token, &'a str)> {
    if matches!(name, "diff" | "patch") {
        return diff(code);
    }
    if matches!(name, "md" | "markdown" | "txt" | "text") {
        return prose(code);
    }
    let language = language(name);
    let markup = language.label == "HTML";
    let keywords: Vec<&str> = language.keywords.split_whitespace().collect();
    let mut tokens: Vec<(Token, &str)> = Vec::new();
    let mut push = |token, piece: &'a str| {
        // Joining neighbours keeps the layout small.
        match tokens.last_mut() {
            Some((last, text)) if *last == token => {
                let start = text.as_ptr() as usize - code.as_ptr() as usize;
                *text = &code[start..start + text.len() + piece.len()];
            }
            _ => tokens.push((token, piece)),
        }
    };
    let mut rest = code;
    let mut before = ' ';
    while let Some(first) = rest.chars().next() {
        let comment_start = |mark: &str| rest.starts_with(mark) && (mark != "#" || !before.is_alphanumeric());
        let (token, length) = if let Some((open, close)) = language.block_comment
            && rest.starts_with(open)
        {
            (Token::Comment, rest[open.len()..].find(close).map_or(rest.len(), |at| at + open.len() + close.len()))
        } else if language.line_comments.iter().any(|mark| comment_start(mark)) && before != ':' {
            (Token::Comment, rest.find('\n').unwrap_or(rest.len()))
        } else if language.quotes.contains(first) && !(first == '\'' && before.is_alphanumeric()) {
            (Token::String, string(rest, first, language.label == "Python"))
        } else if first.is_ascii_digit() {
            let end = rest.find(|c: char| !c.is_ascii_alphanumeric() && c != '.' && c != '_').unwrap_or(rest.len());
            (Token::Number, end)
        } else if first.is_alphabetic() || first == '_' {
            let end = rest.find(|c: char| !c.is_alphanumeric() && c != '_').unwrap_or(rest.len());
            let word = &rest[..end];
            let is_keyword = |keyword: &&str| match language.ignore_case {
                true => keyword.eq_ignore_ascii_case(word),
                false => **keyword == *word,
            };
            let token = match () {
                () if markup && (before == '<' || before == '/') => Token::Keyword,
                () if markup && rest[end..].starts_with('=') => Token::Function,
                () if keywords.iter().any(is_keyword) => Token::Keyword,
                () if markup => Token::Plain,
                () if rest[end..].starts_with('(') || rest[end..].starts_with("!(") => Token::Function,
                () if first.is_uppercase() && word.chars().any(char::is_lowercase) => Token::Type,
                () => Token::Plain,
            };
            (token, end)
        } else {
            (Token::Plain, first.len_utf8())
        };
        let (piece, remaining) = rest.split_at(length);
        push(token, piece);
        before = piece.chars().next_back().unwrap_or(before);
        rest = remaining;
    }
    tokens
}

/// Length of the string that starts here. Without an end it stops at the end of the line.
fn string(text: &str, quote: char, triple: bool) -> usize {
    let long: String = [quote; 3].iter().collect();
    if triple && text.starts_with(&long) {
        return text[3..].find(&long).map_or(text.len(), |at| at + 6);
    }
    let mut escaped = false;
    for (at, c) in text.char_indices().skip(1) {
        match c {
            _ if escaped => escaped = false,
            '\\' => escaped = true,
            '\n' if quote != '`' => return at,
            c if c == quote => return at + c.len_utf8(),
            _ => {}
        }
    }
    text.len()
}

fn diff(code: &str) -> Vec<(Token, &str)> {
    let kind = |line: &str| match line.as_bytes().first() {
        Some(b'+') => Token::Added,
        Some(b'-') => Token::Removed,
        Some(b'@') => Token::Comment,
        _ => Token::Plain,
    };
    code.split_inclusive('\n').map(|line| (kind(line), line)).collect()
}

pub fn color(token: Token, palette: &Palette) -> Color32 {
    match token {
        Token::Plain => palette.text,
        Token::Keyword => palette.keyword,
        Token::String | Token::Added => palette.string,
        Token::Number => palette.number,
        Token::Comment => palette.comment,
        Token::Function => palette.function,
        Token::Type => palette.type_name,
        Token::Removed => palette.keyword,
    }
}

/// Unwrapped, ready to show in a monospace font.
pub fn layout(name: &str, code: &str, size: f32, palette: &Palette) -> LayoutJob {
    let mut job = LayoutJob::default();
    job.wrap.max_width = f32::INFINITY;
    for (token, piece) in tokens(name, code) {
        let format = TextFormat::simple(FontId::monospace(size), color(token, palette));
        job.append(piece, 0.0, TextFormat { line_height: Some((size * 1.45).round()), ..format });
    }
    job
}

/// The language of a file, by its extension.
pub fn of_file(path: &str) -> &str {
    path.rsplit(['/', '\\', '.']).next().unwrap_or_default()
}

#[cfg(test)]
mod tests {
    use super::*;

    fn find(language: &str, code: &str, piece: &str) -> Token {
        let tokens = tokens(language, code);
        assert_eq!(tokens.iter().map(|(_, text)| *text).collect::<String>(), code);
        tokens.into_iter().find(|(_, text)| text.contains(piece)).unwrap().0
    }

    #[test]
    fn common_code_is_coloured() {
        let rust = "// note\nfn main() { let s = \"a // b\"; 42; Vec::new() }";
        assert_eq!(find("rust", rust, "note"), Token::Comment);
        assert_eq!(find("rust", rust, "fn"), Token::Keyword);
        assert_eq!(find("rust", rust, "main"), Token::Function);
        assert_eq!(find("rust", rust, "a // b"), Token::String);
        assert_eq!(find("rust", rust, "42"), Token::Number);
        assert_eq!(find("rust", rust, "Vec"), Token::Type);
        assert_eq!(find("python", "x = '''a\nb''' # c", "a\nb"), Token::String);
        assert_eq!(find("sql", "SELECT 1", "SELECT"), Token::Keyword);
        assert_eq!(find("html", "<div class=\"x\">", "div"), Token::Keyword);
    }

    #[test]
    fn addresses_and_lifetimes_are_not_comments_or_strings() {
        assert_eq!(find("js", "fetch(url) // ok", "ok"), Token::Comment);
        assert_eq!(find("yaml", "url: http://x.y", "x.y"), Token::Plain);
        assert_eq!(find("rust", "fn f<'a>(x: &'a str) {}", "str"), Token::Plain);
    }

    #[test]
    fn odd_input_is_kept_as_it_is() {
        for code in ["\"open", "/* open", "ä'ö\"\\", "", "`a\nb", "#"] {
            for language in ["rust", "js", "python", "html", "nothing", "diff"] {
                let joined: String = tokens(language, code).into_iter().map(|(_, text)| text).collect();
                assert_eq!(joined, code);
            }
        }
    }
}
