//! What changed between two texts, line by line.

use egui::FontId;
use egui::text::{LayoutJob, TextFormat};
use llmdesk_core::chat::Diff;

use crate::theme::Theme;

#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Change {
    Same,
    Added,
    Removed,
}

pub fn lines<'a>(old: &'a str, new: &'a str) -> Vec<(Change, &'a str)> {
    let (old, new): (Vec<&str>, Vec<&str>) = (old.lines().collect(), new.lines().collect());
    let before = old.iter().zip(&new).take_while(|(a, b)| a == b).count();
    let (old_rest, new_rest) = (&old[before..], &new[before..]);
    let after = old_rest.iter().rev().zip(new_rest.iter().rev()).take_while(|(a, b)| a == b).count();
    let (a, b) = (&old_rest[..old_rest.len() - after], &new_rest[..new_rest.len() - after]);

    let mut result: Vec<_> = old[..before].iter().map(|line| (Change::Same, *line)).collect();
    if a.len() * b.len() > 400_000 {
        // Comparing every pair would take too long, and such a change is a rewrite anyway.
        result.extend(a.iter().map(|line| (Change::Removed, *line)));
        result.extend(b.iter().map(|line| (Change::Added, *line)));
    } else {
        // Lengths of the longest common part of each pair of endings.
        let width = b.len() + 1;
        let mut common = vec![0u32; (a.len() + 1) * width];
        for i in (0..a.len()).rev() {
            for j in (0..b.len()).rev() {
                common[i * width + j] = if a[i] == b[j] {
                    common[(i + 1) * width + j + 1] + 1
                } else {
                    common[(i + 1) * width + j].max(common[i * width + j + 1])
                };
            }
        }
        let (mut i, mut j) = (0, 0);
        while i < a.len() || j < b.len() {
            if i < a.len() && j < b.len() && a[i] == b[j] {
                result.push((Change::Same, a[i]));
                (i, j) = (i + 1, j + 1);
            } else if j == b.len() || (i < a.len() && common[(i + 1) * width + j] >= common[i * width + j + 1]) {
                result.push((Change::Removed, a[i]));
                i += 1;
            } else {
                result.push((Change::Added, b[j]));
                j += 1;
            }
        }
    }
    result.extend(old[old.len() - after..].iter().map(|line| (Change::Same, *line)));
    result
}

/// Added and removed lines.
pub fn counts(diff: &Diff) -> (usize, usize) {
    count(&diff.old, &diff.new)
}

pub fn count(old: &str, new: &str) -> (usize, usize) {
    let lines = lines(old, new);
    let count = |wanted| lines.iter().filter(|(change, _)| *change == wanted).count();
    (count(Change::Added), count(Change::Removed))
}

/// The change with a little of what surrounds it.
pub fn layout(diff: &Diff, size: f32, theme: &Theme) -> LayoutJob {
    const AROUND: usize = 3;
    const MOST: usize = 600;
    let lines = lines(&diff.old, &diff.new);
    let near = |index: usize| {
        let around = index.saturating_sub(AROUND)..(index + AROUND + 1).min(lines.len());
        lines[around].iter().any(|(change, _)| *change != Change::Same)
    };
    let mut job = LayoutJob::default();
    job.wrap.max_width = f32::INFINITY;
    let mut skipped = false;
    let mut shown = 0;
    for (index, (change, text)) in lines.iter().enumerate() {
        if !near(index) {
            skipped = true;
            continue;
        }
        let format = |color| TextFormat::simple(FontId::monospace(size), color);
        if std::mem::take(&mut skipped) {
            job.append("  ⋯\n", 0.0, format(theme.dim));
        }
        if shown == MOST {
            job.append(&format!("  {} more lines", lines.len() - index), 0.0, format(theme.dim));
            break;
        }
        shown += 1;
        let (sign, color) = match change {
            Change::Same => (" ", theme.dim),
            Change::Added => ("+", theme.good),
            Change::Removed => ("−", theme.danger),
        };
        job.append(&format!("{sign} {text}\n"), 0.0, format(color));
    }
    job
}

#[cfg(test)]
mod tests {
    use super::*;

    fn show(old: &str, new: &str) -> String {
        let sign = |change| match change {
            Change::Same => ' ',
            Change::Added => '+',
            Change::Removed => '-',
        };
        let lines = lines(old, new).into_iter().map(|(change, line)| format!("{}{line}", sign(change)));
        lines.collect::<Vec<_>>().join("|")
    }

    #[test]
    fn only_changed_lines_are_marked() {
        assert_eq!(show("a\nb\nc", "a\nx\nc"), " a|-b|+x| c");
        assert_eq!(show("", "a\nb"), "+a|+b");
        assert_eq!(show("a\nb\nc\nd", "b\nc\ne\nd"), "-a| b| c|+e| d");
        assert_eq!(show("a\na", "a"), " a|-a");
    }
}
