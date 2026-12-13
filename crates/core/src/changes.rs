//! What assistants changed in files, and how to take it back.
//!
//! Undoing reverses the recorded edits in the file as it is now. What the user wrote elsewhere in
//! the same file stays, and when an edit can no longer be found exactly, nothing is touched.

use std::path::{Path, PathBuf};

use crate::chat::{Diff, Extent, cut, is_cut};
use crate::files;

/// The edits of one file, oldest first.
#[derive(Clone, Debug, PartialEq)]
pub struct FileChange {
    pub path: PathBuf,
    pub edits: Vec<Diff>,
}

#[derive(Clone, Debug, PartialEq)]
pub enum Look {
    /// Nothing is left of the edits, so there is nothing to decide.
    Gone,
    /// The text without the edits, and the text now. `created` files did not exist before.
    Changed { before: String, now: String, created: bool },
    /// The edits cannot be taken back, for this reason.
    Stuck(&'static str),
}

const MOVED_ON: &str = "The same lines were changed again since, so LLMDesk cannot undo this safely.";
const UNKNOWN: &str = "LLMDesk does not know what was there before, so it cannot undo this.";

/// Keeps the lines that differ and three around them, so that the place can be found again.
pub fn trimmed(old: &str, new: &str) -> (String, String) {
    const AROUND: usize = 3;
    let (a, b): (Vec<&str>, Vec<&str>) = (old.split_inclusive('\n').collect(), new.split_inclusive('\n').collect());
    let before = a.iter().zip(&b).take_while(|(a, b)| a == b).count();
    let after = a[before..].iter().rev().zip(b[before..].iter().rev()).take_while(|(a, b)| a == b).count();
    let from = before.saturating_sub(AROUND);
    let part = |lines: &[&str]| lines[from..(lines.len() - after + AROUND).min(lines.len())].concat();
    (part(&a), part(&b))
}

/// The change of a whole file. `None` for `old` means that there was no such file.
pub fn of_file(path: String, old: Option<&str>, new: &str) -> Diff {
    let new = new.replace("\r\n", "\n");
    let Some(old) = old else { return Diff { path, old: String::new(), new: cut(&new), extent: Extent::Created } };
    let (old, new) = trimmed(&old.replace("\r\n", "\n"), &new);
    let (old, new) = (cut(&old), cut(&new));
    let extent = if is_cut(&old) || is_cut(&new) { Extent::Unknown } else { Extent::Lines };
    Diff { path, old, new, extent }
}

/// Where `part` is in `text`, if there is exactly one such place. `lines` counts only whole lines.
fn only_place(text: &str, part: &str, lines: bool) -> Result<Option<usize>, ()> {
    if part.is_empty() {
        return if text.is_empty() { Ok(Some(0)) } else { Err(()) };
    }
    let whole = |at: &usize| {
        let end = at + part.len();
        !lines || ((*at == 0 || text[..*at].ends_with('\n')) && (end == text.len() || part.ends_with('\n')))
    };
    // Overlapping places count too, which `match_indices` would miss.
    let mut places = Vec::new();
    let mut from = 0;
    while let Some(at) = text[from..].find(part).map(|at| at + from) {
        places.extend(Some(at).filter(whole));
        from = at + part.chars().next().map_or(1, char::len_utf8);
        if places.len() > 1 {
            return Err(());
        }
    }
    Ok(places.first().copied())
}

/// The text before the edits, or `None` if there was no file.
fn without(edits: &[Diff], now: &str) -> Result<Option<String>, &'static str> {
    let mut text = now.to_owned();
    for (index, edit) in edits.iter().enumerate().rev() {
        let lines = match edit.extent {
            Extent::Unknown => return Err(UNKNOWN),
            Extent::Created if index > 0 => return Err(UNKNOWN),
            Extent::Created if cut(&text) == edit.new => return Ok(None),
            Extent::Created => return Err(MOVED_ON),
            Extent::Everywhere => {
                let safe = !edit.new.is_empty() && !edit.old.contains(&edit.new) && text.contains(&edit.new);
                if !safe {
                    return Err(MOVED_ON);
                }
                text = text.replace(&edit.new, &edit.old);
                continue;
            }
            Extent::Text => false,
            Extent::Lines => true,
        };
        match only_place(&text, &edit.new, lines) {
            Ok(Some(at)) => text.replace_range(at..at + edit.new.len(), &edit.old),
            // Somebody already took this one back, or it never happened.
            Ok(None) if !edit.old.is_empty() && matches!(only_place(&text, &edit.old, lines), Ok(Some(_))) => {}
            _ => return Err(MOVED_ON),
        }
    }
    Ok(Some(text))
}

/// Compares the file with the edits. Reads it, so call this from a background thread.
pub fn look(change: &FileChange) -> Look {
    let created = change.edits.first().is_some_and(|edit| edit.extent == Extent::Created);
    if !change.path.exists() {
        return if created { Look::Gone } else { Look::Stuck("The file is gone.") };
    }
    let file = match files::read(&change.path) {
        Ok(file) if !file.partial => file,
        _ => return Look::Stuck("This is not a text file LLMDesk can change."),
    };
    match without(&change.edits, &file.text) {
        Ok(Some(before)) if before == file.text => Look::Gone,
        Ok(Some(before)) => Look::Changed { before, now: file.text, created: false },
        Ok(None) => Look::Changed { before: String::new(), now: file.text, created: true },
        Err(reason) => Look::Stuck(reason),
    }
}

/// Takes the edits back. Files that were created go to the recycle bin.
pub fn undo(change: &FileChange) -> Result<(), String> {
    let undone = |path: &Path| -> Result<(), String> {
        let mut file = files::read(path)?;
        if file.partial {
            return Err("The file is too large.".into());
        }
        match without(&change.edits, &file.text)? {
            None => files::recycle(path),
            Some(before) => files::save(path, &before, &mut file),
        }
    };
    undone(&change.path).map_err(|reason| format!("{}: {reason}", crate::paths::short_name(&change.path)))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::testing::TempDir;

    fn edit(old: &str, new: &str) -> Diff {
        Diff { path: String::new(), old: old.into(), new: new.into(), extent: Extent::Text }
    }

    #[test]
    fn edits_are_taken_back_in_reverse_order() {
        let edits = [edit("one", "two"), edit("two", "three")];
        assert_eq!(without(&edits, "a three b"), Ok(Some("a one b".into())));
    }

    #[test]
    fn what_the_user_wrote_elsewhere_stays() {
        let change = of_file(String::new(), Some("a\nb\nc\nd\ne\nf\n"), "a\nb\nc\nX\ne\nf\n");
        assert_eq!(without(&[change], "mine\na\nb\nc\nX\ne\nf\n"), Ok(Some("mine\na\nb\nc\nd\ne\nf\n".into())));
    }

    #[test]
    fn unclear_places_are_left_alone() {
        assert_eq!(without(&[edit("one", "x")], "x x"), Err(MOVED_ON));
        assert_eq!(without(&[edit("one", "aa")], "aaa"), Err(MOVED_ON));
        assert_eq!(without(&[edit("one", "new")], "something else"), Err(MOVED_ON));
        assert_eq!(without(&[edit("one", "")], "text"), Err(MOVED_ON));
        // A rewritten file that happens to contain the same word.
        assert_eq!(without(&[of_file(String::new(), Some("old"), "x")], "max value"), Err(MOVED_ON));
        let unknown = Diff { extent: Extent::Unknown, ..edit("a", "b") };
        assert_eq!(without(&[unknown], "b"), Err(UNKNOWN));
    }

    #[test]
    fn edits_that_are_already_undone_do_not_count() {
        assert_eq!(without(&[edit("one", "two")], "a one b"), Ok(Some("a one b".into())));
    }

    #[test]
    fn removed_lines_come_back_at_their_place() {
        let change = of_file(String::new(), Some("a\nb\nc\n"), "a\nc\n");
        assert_eq!(without(&[change], "a\nc\n"), Ok(Some("a\nb\nc\n".into())));
        let emptied = of_file(String::new(), Some("a\n"), "");
        assert_eq!(without(&[emptied], ""), Ok(Some("a\n".into())));
    }

    #[test]
    fn replacing_everywhere_needs_a_clear_way_back() {
        let all = |old, new| Diff { extent: Extent::Everywhere, ..edit(old, new) };
        assert_eq!(without(&[all("a1", "b2")], "b2 b2"), Ok(Some("a1 a1".into())));
        assert_eq!(without(&[all("a", "")], "x"), Err(MOVED_ON));
    }

    #[test]
    fn files_are_restored_with_their_line_ends() {
        let dir = TempDir::new("undo");
        let path = dir.path().join("a.txt");
        std::fs::write(&path, "one\r\nTWO\r\nthree\r\n").unwrap();
        let change = of_file(String::new(), Some("one\ntwo\nthree\n"), "one\nTWO\nthree\n");
        let change = FileChange { path: path.clone(), edits: vec![change] };
        assert!(matches!(look(&change), Look::Changed { created: false, .. }));
        undo(&change).unwrap();
        assert_eq!(std::fs::read_to_string(&path).unwrap(), "one\r\ntwo\r\nthree\r\n");
        assert_eq!(look(&change), Look::Gone);
    }

    #[test]
    fn created_files_are_recognised_even_when_long() {
        let long = "line\n".repeat(9000);
        let created = of_file(String::new(), None, &long);
        assert_eq!(without(std::slice::from_ref(&created), &long), Ok(None));
        assert_eq!(without(&[created], &format!("{long}more")), Err(MOVED_ON));
        let replaced = of_file(String::new(), Some(&long), &"other\n".repeat(9000));
        assert_eq!(replaced.extent, Extent::Unknown);
    }
}
