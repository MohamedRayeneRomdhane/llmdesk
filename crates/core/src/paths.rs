use std::ffi::OsStr;
use std::path::{Path, PathBuf};

pub fn home() -> PathBuf {
    std::env::home_dir().unwrap_or_default()
}

/// Where LLMDesk keeps its own files.
///
/// Inside a checkout that is `.local/data`, which Git ignores. Elsewhere it is a `data`
/// folder next to the executable, which keeps the app portable.
pub fn data_dir() -> PathBuf {
    if let Some(dir) = std::env::var_os("LLMDESK_DATA") {
        return dir.into();
    }
    let exe = std::env::current_exe().unwrap_or_default();
    match checkout_root(&exe) {
        Some(root) => root.join(".local").join("data"),
        None => exe.parent().unwrap_or(Path::new(".")).join("data"),
    }
}

fn checkout_root(exe: &Path) -> Option<&Path> {
    exe.ancestors().find(|dir| dir.join(".llmdesk-root").is_file())
}

/// Finds a program in LLMDesk's own tool folder, then on PATH, then where its installer puts it.
/// The last one matters right after an installation: a running program does not see a new PATH.
pub fn find_program(name: &str) -> Option<PathBuf> {
    let own = std::env::current_exe().ok().and_then(|exe| Some(checkout_root(&exe)?.join(".local").join("bin")));
    let path = std::env::var_os("PATH").unwrap_or_default();
    let usual = [r".local\bin", r"AppData\Local\agy\bin", r"AppData\Local\Programs\Ollama"].map(|dir| home().join(dir));
    find_in(name, own.into_iter().chain(std::env::split_paths(&path)).chain(usual))
}

fn find_in(name: &str, dirs: impl Iterator<Item = PathBuf>) -> Option<PathBuf> {
    // Real executables win over script shims in the same folder.
    let names: &[String] = &if cfg!(windows) {
        ["exe", "cmd", "bat"].map(|ext| format!("{name}.{ext}")).to_vec()
    } else {
        vec![name.to_owned()]
    };
    dirs.filter(|dir| dir.is_absolute())
        .find_map(|dir| names.iter().map(|n| dir.join(n)).find(|candidate| candidate.is_file()))
}

pub fn is_script(program: &Path) -> bool {
    program
        .extension()
        .and_then(OsStr::to_str)
        .is_some_and(|e| matches!(e.to_ascii_lowercase().as_str(), "cmd" | "bat"))
}

/// One spelling per folder: `d:/x/` and `D:\x` become the same path.
pub fn normalize(path: &str) -> PathBuf {
    if !cfg!(windows) {
        return path.into();
    }
    let mut text = path.replace('/', "\\");
    if let Some(drive) = text.get_mut(..1)
        && path.as_bytes().get(1) == Some(&b':')
    {
        drive.make_ascii_uppercase();
    }
    while text.len() > 3 && text.ends_with('\\') {
        text.pop();
    }
    text.into()
}

/// Windows paths differ only in spelling when their case differs.
pub fn same_folder(a: &Path, b: &Path) -> bool {
    if cfg!(windows) { a.as_os_str().eq_ignore_ascii_case(b.as_os_str()) } else { a == b }
}

/// Last folder name, or the whole path for a drive root.
pub fn short_name(path: &Path) -> String {
    path.file_name().map_or_else(|| path.display().to_string(), |name| name.to_string_lossy().into_owned())
}

#[cfg(all(test, windows))]
mod tests {
    use super::*;

    #[test]
    fn normalises_spelling() {
        assert_eq!(normalize("d:/work/x/"), PathBuf::from(r"D:\work\x"));
        assert_eq!(normalize(r"c:\"), PathBuf::from(r"C:\"));
        assert_eq!(normalize(""), PathBuf::from(""));
    }

    #[test]
    fn prefers_executables_and_skips_relative_path_entries() {
        let dir = crate::testing::TempDir::new("which");
        std::fs::write(dir.path().join("tool.cmd"), "").unwrap();
        let found = || find_in("tool", [PathBuf::from("."), dir.path().to_owned()].into_iter());
        assert!(is_script(&found().unwrap()));
        std::fs::write(dir.path().join("tool.exe"), "").unwrap();
        assert!(!is_script(&found().unwrap()));
    }
}
