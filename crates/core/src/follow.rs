//! Reads what was added to a growing line-based file since the last look.

use std::fs::{self, File};
use std::io::{Read, Seek, SeekFrom};
use std::path::PathBuf;

/// Most read in one go. More than this at once means we are far behind, and only the end matters.
const MAX_STEP: u64 = 4 * 1024 * 1024;

pub struct Follower {
    path: PathBuf,
    offset: u64,
    /// Start of a line whose end has not been written yet.
    partial: Vec<u8>,
    /// The first line after jumping into the middle of a file is incomplete.
    skip_line: bool,
}

impl Follower {
    /// Starts with the last `history` bytes.
    pub fn new(path: PathBuf, history: u64) -> Self {
        let len = fs::metadata(&path).map_or(0, |meta| meta.len());
        let mut follower = Self { path, offset: 0, partial: Vec::new(), skip_line: false };
        follower.jump(len.saturating_sub(history));
        follower
    }

    fn jump(&mut self, offset: u64) {
        // Starting one byte early tells a line's start from its middle: after a line break, the
        // incomplete line to skip is empty.
        self.offset = offset.saturating_sub(1);
        self.skip_line = offset > 0;
        self.partial.clear();
    }

    /// Calls `line` for each complete new line.
    pub fn read(&mut self, mut line: impl FnMut(&str)) {
        let Ok(len) = fs::metadata(&self.path).map(|meta| meta.len()) else { return };
        if len == self.offset {
            return;
        }
        if len < self.offset || len - self.offset > MAX_STEP {
            // Rewritten, or grown by more than is worth catching up on.
            self.jump(len.saturating_sub(MAX_STEP));
        }
        let Ok(mut file) = File::open(&self.path) else { return };
        if file.seek(SeekFrom::Start(self.offset)).is_err() {
            return;
        }
        let Ok(read) = file.take(len - self.offset).read_to_end(&mut self.partial) else { return };
        self.offset += read as u64;

        let Some(end) = self.partial.iter().rposition(|byte| *byte == b'\n') else { return };
        let rest = self.partial.split_off(end + 1);
        let complete = std::mem::replace(&mut self.partial, rest);
        for bytes in complete.split(|byte| *byte == b'\n') {
            if std::mem::take(&mut self.skip_line) {
                continue;
            }
            if let Ok(text) = std::str::from_utf8(bytes)
                && !text.trim().is_empty()
            {
                line(text);
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use std::io::Write;

    use super::*;
    use crate::testing::TempDir;

    fn lines(follower: &mut Follower) -> Vec<String> {
        let mut lines = Vec::new();
        follower.read(|line| lines.push(line.to_owned()));
        lines
    }

    #[test]
    fn delivers_each_line_once_and_waits_for_its_end() {
        let dir = TempDir::new("follow");
        let path = dir.path().join("log");
        let mut file = File::create(&path).unwrap();
        let mut follower = Follower::new(path, 1000);
        assert!(lines(&mut follower).is_empty());
        file.write_all("one\ntwö".as_bytes()).unwrap();
        assert_eq!(lines(&mut follower), ["one"]);
        file.write_all(b" more\n\nthree\n").unwrap();
        assert_eq!(lines(&mut follower), ["twö more", "three"]);
        assert!(lines(&mut follower).is_empty());
    }

    #[test]
    fn starts_near_the_end_and_survives_a_rewrite() {
        let dir = TempDir::new("follow-tail");
        let path = dir.path().join("log");
        fs::write(&path, "aaaaaaaaaa\nbbbbbbbbbb\ncccccccccc\n").unwrap();
        let mut follower = Follower::new(path.clone(), 15);
        assert_eq!(lines(&mut follower), ["cccccccccc"]);
        fs::write(&path, "new\n").unwrap();
        assert_eq!(lines(&mut follower), ["new"]);
        File::options().append(true).open(&path).unwrap().write_all(b"next\n").unwrap();
        assert_eq!(lines(&mut follower), ["next"]);

        // Starting exactly at the end must not lose the next line.
        let mut follower = Follower::new(path.clone(), 0);
        File::options().append(true).open(&path).unwrap().write_all(b"last\n").unwrap();
        assert_eq!(lines(&mut follower), ["last"]);
    }
}
