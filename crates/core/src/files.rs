//! Files of a project: listing, finding, reading and saving.

use std::fs;
use std::path::{Path, PathBuf};
use std::time::SystemTime;

use crate::{paths, process};

/// Enough for nearly every project, and still quick to search.
const MOST: usize = 30_000;
/// Editing lays out the whole text at once, so larger files can only be read here.
pub const EDITABLE: usize = 200 * 1024;
/// Of larger files only the beginning is shown.
const SHOWN: u64 = 4 * 1024 * 1024;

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
    let partial = meta.len() > SHOWN;
    let mut bytes = Vec::new();
    let file = fs::File::open(path).map_err(problem)?;
    std::io::Read::read_to_end(&mut std::io::Read::take(file, SHOWN), &mut bytes).map_err(problem)?;
    if bytes.iter().take(8000).any(|byte| *byte == 0) {
        return Err("This is not a text file.".into());
    }
    let text = match String::from_utf8(bytes) {
        Ok(text) => text,
        // The cut can split a letter. Anything else is another encoding, which saving would damage.
        Err(error) if partial => String::from_utf8_lossy(error.as_bytes()).into_owned(),
        Err(_) => return Err("This file does not use UTF-8, so LLMDesk cannot show it safely.".into()),
    };
    // With mixed line ends the text stays as it is.
    let crlf = text.contains('\r') && text.matches("\r\n").count() == text.matches('\n').count();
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
    // A link stays one, and the file it leads to changes.
    let path = &fs::canonicalize(path).map_err(problem)?;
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

/// Moves a file or folder to the recycle bin.
#[cfg(windows)]
pub fn recycle(path: &Path) -> Result<(), String> {
    use std::os::windows::ffi::OsStrExt;

    use windows_sys::Win32::UI::Shell::{
        FO_DELETE, FOF_ALLOWUNDO, FOF_NO_UI, FOF_WANTNUKEWARNING, SHFILEOPSTRUCTW, SHFileOperationW,
    };

    if !path.is_absolute() || !path.exists() {
        return Err(format!("{} does not exist.", path.display()));
    }
    // The list ends with an empty entry. Wildcards cannot be part of a Windows file name.
    let from: Vec<u16> = path.as_os_str().encode_wide().map(|c| if c == 47 { 92 } else { c }).chain([0, 0]).collect();
    // SAFETY: all fields may be zero, and `from` outlives the call.
    let (code, aborted) = unsafe {
        let mut job: SHFILEOPSTRUCTW = std::mem::zeroed();
        job.wFunc = FO_DELETE;
        job.pFrom = from.as_ptr();
        job.fFlags = (FOF_ALLOWUNDO | FOF_NO_UI | FOF_WANTNUKEWARNING) as u16;
        (SHFileOperationW(&mut job), job.fAnyOperationsAborted)
    };
    if code == 0 && aborted == 0 { Ok(()) } else { Err(format!("{} could not be deleted.", path.display())) }
}

#[cfg(not(windows))]
pub fn recycle(_path: &Path) -> Result<(), String> {
    Err("This works only on Windows so far.".into())
}

/// Files with changes Git has not recorded, with the letter Git uses for them.
pub fn changed(root: &Path) -> Vec<(PathBuf, char)> {
    let Some(git) = paths::find_program("git") else { return Vec::new() };
    let run = |args: &[&str]| {
        let output = process::quiet(&git).current_dir(root).args(args).output().ok()?;
        output.status.success().then(|| String::from_utf8_lossy(&output.stdout).into_owned())
    };
    let Some(top) = run(&["rev-parse", "--show-toplevel"]) else { return Vec::new() };
    let top = paths::normalize(top.trim());
    let Some(status) = run(&["--no-optional-locks", "status", "--porcelain=v1", "-z", "--untracked-files=all"]) else {
        return Vec::new();
    };
    let mut found = Vec::new();
    let mut entries = status.split('\0');
    while let Some(entry) = entries.next() {
        let (Some(marks), Some(path)) = (entry.get(..2), entry.get(3..)) else { continue };
        if marks.starts_with(['R', 'C']) {
            // The old name follows.
            entries.next();
        }
        let mark = if marks == "??" { 'A' } else { marks.trim().chars().next().unwrap_or('M') };
        found.push((top.join(path.replace('/', std::path::MAIN_SEPARATOR_STR)), mark));
    }
    found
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
