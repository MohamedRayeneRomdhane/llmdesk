use std::ops::Range;

const SCHEMES: [&str; 2] = ["https://", "http://"];

/// Only web addresses open from the terminal: other schemes can start programs.
pub fn is_safe(url: &str) -> bool {
    SCHEMES.iter().any(|scheme| url.starts_with(scheme))
}

/// The web address covering column `col`, with its columns.
pub fn find(line: &[char], col: usize) -> Option<(Range<usize>, String)> {
    let breaks = |c: char| c.is_whitespace() || c.is_control() || "\"'`<>|\u{2502}".contains(c);
    if breaks(*line.get(col)?) {
        return None;
    }
    let left = line[..col].iter().rposition(|c| breaks(*c)).map_or(0, |i| i + 1);
    let right = line[col..].iter().position(|c| breaks(*c)).map_or(line.len(), |i| col + i);

    // The word may start before the address, as in "(https://...".
    let starts = |at: usize| SCHEMES.iter().any(|s| line[at..right].iter().copied().take(s.len()).eq(s.chars()));
    let start = (left..=col).rev().find(|at| starts(*at))?;
    let mut end = right;
    while end > start {
        let last = line[end - 1];
        let opens = |open: char| line[start..end].iter().filter(|c| **c == open).count();
        let unmatched = (last == ')' && opens(')') > opens('(')) || (last == ']' && opens(']') > opens('['));
        if !unmatched && !".,;:!?".contains(last) {
            break;
        }
        end -= 1;
    }
    let host = SCHEMES.iter().find(|s| line[start..].iter().copied().take(s.len()).eq(s.chars()))?.len();
    (col < end && end > start + host).then(|| (start..end, line[start..end].iter().collect()))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn at(line: &str, marker: &str) -> Option<String> {
        let col = line[..line.find(marker).unwrap()].chars().count();
        find(&line.chars().collect::<Vec<_>>(), col).map(|(_, url)| url)
    }

    #[test]
    fn finds_addresses_inside_sentences() {
        assert_eq!(at("see https://a.dev/x?y=1, ok", "dev").unwrap(), "https://a.dev/x?y=1");
        assert_eq!(at("(http://localhost:3000)", "local").unwrap(), "http://localhost:3000");
        assert_eq!(
            at("[d](https://en.wikipedia.org/wiki/Rust_(game)).", "wiki/").unwrap(),
            "https://en.wikipedia.org/wiki/Rust_(game)"
        );
    }

    #[test]
    fn ignores_everything_else() {
        assert_eq!(at("plain text", "text"), None);
        assert_eq!(at("https:// nothing", "https"), None);
        assert_eq!(at("file:///C:/Windows/System32/calc.exe", "calc"), None);
        assert!(!is_safe("javascript:alert(1)"));
    }
}
