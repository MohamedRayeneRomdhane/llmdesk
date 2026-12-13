//! Files of a project: listing, finding, reading and saving.

use std::fs;
use std::path::{Path, PathBuf};
use std::time::SystemTime;

use crate::{paths, process};

/// Enough for nearly every project, and still quick to search.
const MOST: usize = 30_000;
/// Larger files are shown only in part and cannot be changed here.
pub const EDITABLE: u64 = 1024 * 1024;

/// Folders that tools fill, in projects without Git.
const SKIPPED: [&str; 10] =
    [".git", "node_modules", "target", "dist", "build", "__pycache__", ".venv", "venv", ".next", ".idea"];

/// Paths of all files relative to `root`, with `/` between folders. Respects `.gitignore`.
pub fn list(root: &Path) -> Vec<String> {
    let git = paths::find_program("git").filter(|_| root.ancestors().any(|dir| dir.join(".git").exists()));
    if let Some(git) = git {
        let args = ["ls-files", "-z", "--cached", "--others", "--exclude-standard"];
        let output = process::quiet(&git).current_dir(root).args(args).output();
        if let Some(output) = output.ok().filter(|output| output.status.success()) {
            let text = String::from_utf8_lossy(&output.stdout);
            return text.split('\0').filter(|path| !path.is_empty()).take(MOST).map(str::to_owned).collect();
        }
    }
    let (mut files, mut folders) = (Vec::new(), vec![root.to_owned()]);
    while let Some(folder) = folders.pop() {
        for entry in fs::read_dir(&folder).into_iter().flatten().flatten() {
            let Ok(kind) = entry.file_type() else { continue };
            let name = entry.file_name();
            if kind.is_dir() && !SKIPPED.iter().any(|skipped| name == *skipped) {
                folders.push(entry.path());
            } else if kind.is_file()
                && let Ok(path) = entry.path().strip_prefix(root)
            {
                files.push(path.to_string_lossy().replace('\\', "/"));
            }
        }
        if files.len() > MOST || folders.len() > MOST {
            break;
        }
    }
    files.sort();
    files.truncate(MOST);
    files
}

#[derive(Clone, Debug, PartialEq)]
pub struct Entry {
    pub name: String,
    pub path: PathBuf,
    pub folder: bool,
}

/// One folder, folders first.
pub fn entries(folder: &Path) -> Vec<Entry> {
    let read = fs::read_dir(folder).into_iter().flatten().flatten();
    let mut entries: Vec<Entry> = read
        .filter_map(|entry| {
            let folder = entry.metadata().ok()?.is_dir();
            Some(Entry { name: entry.file_name().to_string_lossy().into_owned(), path: entry.path(), folder })
        })
        .filter(|entry| entry.name != ".git")
        .collect();
    entries.sort_by_cached_key(|entry| (!entry.folder, entry.name.to_lowercase()));
    entries
}

/// A text file as it was read, to notice changes by others.
#[derive(Clone, Debug, PartialEq)]
pub struct TextFile {
    pub text: String,
    pub modified: SystemTime,
    /// Only the beginning was read.
    pub partial: bool,
    /// Windows line ends, which saving keeps.
    crlf: bool,
}

pub fn read(path: &Path) -> Result<TextFile, String> {
    let problem = |error: std::io::Error| format!("The file could not be read: {error}");
    let meta = fs::metadata(path).map_err(problem)?;
    let partial = meta.len() > EDITABLE;
    let mut bytes = Vec::new();
    let file = fs::File::open(path).map_err(problem)?;
    std::io::Read::read_to_end(&mut std::io::Read::take(file, EDITABLE), &mut bytes).map_err(problem)?;
    if bytes.iter().take(8000).any(|byte| *byte == 0) {
        return Err("This is not a text file.".into());
    }
    let text = match String::from_utf8(bytes) {
        Ok(text) => text,
        // The cut can split a letter. Anything else is another encoding, which saving would damage.
        Err(error) if partial => String::from_utf8_lossy(error.as_bytes()).into_owned(),
        Err(_) => return Err("This file does not use UTF-8, so LLMDesk cannot show it safely.".into()),
    };
    let crlf = text.contains("\r\n");
    let text = if crlf { text.replace("\r\n", "\n") } else { text };
    Ok(TextFile { text, modified: meta.modified().map_err(problem)?, partial, crlf })
}

pub fn modified(path: &Path) -> Option<SystemTime> {
    fs::metadata(path).and_then(|meta| meta.modified()).ok()
}

/// Saves in one step, so that a crash cannot leave half a file. Updates `file` on success.
pub fn save(path: &Path, text: &str, file: &mut TextFile) -> Result<(), String> {
    let content = if file.crlf { text.replace('\n', "\r\n") } else { text.to_owned() };
    let problem = |error: std::io::Error| format!("The file could not be saved: {error}");
    let mut partial = path.as_os_str().to_owned();
    partial.push(".llmdesk-new");
    let partial = PathBuf::from(partial);
    fs::write(&partial, content).map_err(problem)?;
    fs::rename(&partial, path).map_err(|error| {
        let _ = fs::remove_file(&partial);
        problem(error)
    })?;
    file.text = text.to_owned();
    file.modified = modified(path).unwrap_or_else(SystemTime::now);
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::testing::TempDir;

    #[test]
    fn lists_without_generated_folders() {
        let dir = TempDir::new("files");
        for path in ["src/a.rs", "b.txt", "node_modules/x/y.js"] {
            fs::create_dir_all(dir.path().join(path).parent().unwrap()).unwrap();
            fs::write(dir.path().join(path), "x").unwrap();
        }
        assert_eq!(list(dir.path()), ["b.txt", "src/a.rs"]);
        let names: Vec<String> = entries(dir.path()).into_iter().map(|entry| entry.name).collect();
        assert_eq!(names, ["node_modules", "src", "b.txt"]);
    }

    #[test]
    fn line_ends_survive_editing() {
        let dir = TempDir::new("edit");
        let path = dir.path().join("a.txt");
        fs::write(&path, "one\r\ntwo\r\n").unwrap();
        let mut file = read(&path).unwrap();
        assert_eq!(file.text, "one\ntwo\n");
        save(&path, "one\n2\n", &mut file).unwrap();
        assert_eq!(fs::read_to_string(&path).unwrap(), "one\r\n2\r\n");
        assert_eq!(entries(dir.path()).len(), 1);
    }

    #[test]
    fn other_content_is_refused() {
        let dir = TempDir::new("binary");
        let path = dir.path().join("a.bin");
        fs::write(&path, [1, 0, 2]).unwrap();
        assert!(read(&path).is_err());
        fs::write(&path, [b'a', 0xe4]).unwrap();
        assert!(read(&path).is_err());
    }
}
