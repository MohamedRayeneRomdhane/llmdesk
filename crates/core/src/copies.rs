//! Separate copies of a project, so that several assistants can work without getting in each other's
//! way. Each is a Git worktree on a branch of its own, in LLMDesk's data folder.
//!
//! Nothing here discards work: what is left in a copy is committed to its branch before the copy
//! goes, and a branch is only deleted once the project has all of it.

use std::path::{Path, PathBuf};
use std::process::Stdio;
use std::time::Duration;

use serde::{Deserialize, Serialize};

use crate::launch::new_uuid;
use crate::skills::valid_name;
use crate::{paths, process};

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Copy {
    /// The top folder of the copy.
    pub root: PathBuf,
    /// The folder the user chose, in the project itself.
    pub origin: PathBuf,
    pub branch: String,
}

#[derive(Debug)]
pub struct Created {
    pub copy: Copy,
    /// Where to work: the same place in the copy as `origin` in the project.
    pub cwd: PathBuf,
    /// Files with changes that are not committed, and so are missing in the copy.
    pub left_out: usize,
}

#[derive(Debug, PartialEq)]
pub enum Merged {
    Nothing,
    /// This many files changed in the project.
    Done(usize),
    /// Both sides changed the same lines of these files. The project is as it was.
    Conflict {
        into: String,
        files: Vec<String>,
    },
}

fn run(dir: &Path, args: &[&str]) -> Result<(bool, String, String), String> {
    let git = paths::find_program("git").ok_or("Git was not found on this computer.")?;
    let mut command = process::quiet(&git);
    // Nobody could answer a question or close an editor here.
    command.env("GIT_TERMINAL_PROMPT", "0").env("GIT_EDITOR", "true").env("LC_ALL", "C");
    let output = command.current_dir(dir).args(["-c", "core.longpaths=true"]).args(args).stderr(Stdio::piped());
    let output = output.output().map_err(|error| format!("Git could not start: {error}"))?;
    let text = |bytes: &[u8]| String::from_utf8_lossy(bytes).trim_end().to_owned();
    Ok((output.status.success(), text(&output.stdout), text(&output.stderr)))
}

fn git(dir: &Path, args: &[&str]) -> Result<String, String> {
    let (ok, output, problem) = run(dir, args)?;
    if ok {
        return Ok(output);
    }
    // Hooks and some messages of Git itself come without "error:".
    let lines = || problem.lines().chain(output.lines()).map(str::trim).filter(|line| !line.is_empty());
    let line =
        lines().find(|line| line.starts_with("fatal:") || line.starts_with("error:")).or_else(|| lines().next_back());
    let line = line.unwrap_or("no reason given").trim_start_matches("fatal: ").trim_start_matches("error: ");
    Err(format!("Git: {line}"))
}

/// Whether the folder is part of a Git project. Quick enough for a menu.
pub fn is_possible(folder: &Path) -> bool {
    folder.ancestors().any(|dir| dir.join(".git").exists())
}

/// Makes a copy of the last commit in a new folder in `place`. Can take seconds.
pub fn create(folder: &Path, place: &Path, title: &str) -> Result<Created, String> {
    let top = paths::normalize(&git(folder, &["rev-parse", "--show-toplevel"])?);
    let inside = git(folder, &["rev-parse", "--show-prefix"])?;
    if git(folder, &["rev-parse", "--verify", "--quiet", "HEAD"]).is_err() {
        return Err("This project has no commit yet. Make one first, so that there is something to copy.".into());
    }
    let status = git(&top, &["--no-optional-locks", "status", "--porcelain", "--untracked-files=all"])?;
    let short = &new_uuid()[..4];
    let words: String = valid_name(title).chars().take(32).collect();
    let words = if words.is_empty() { "work" } else { words.trim_end_matches('-') };
    let branch = format!("llmdesk/{words}-{short}");
    std::fs::create_dir_all(place).map_err(|error| format!("The copy could not be created: {error}"))?;
    // Short, because Windows still has limits for long paths.
    let name: String = paths::short_name(&top).chars().take(24).collect();
    let root = place.join(format!("{name}-{short}"));
    git(&top, &["worktree", "add", "--quiet", "-b", &branch, &root.to_string_lossy(), "HEAD"])?;
    let cwd = paths::normalize(&root.join(&inside).to_string_lossy());
    // An ignored or new folder is not part of any commit.
    let _ = std::fs::create_dir_all(&cwd);
    let copy = Copy { root, origin: folder.to_owned(), branch };
    Ok(Created { copy, cwd, left_out: status.lines().count() })
}

fn commit_all(copy: &Copy, title: &str) -> Result<(), String> {
    if git(&copy.root, &["status", "--porcelain"])?.is_empty() {
        return Ok(());
    }
    git(&copy.root, &["add", "--all"])?;
    let title = if title.is_empty() { "Work in LLMDesk" } else { title };
    git(&copy.root, &["commit", "--quiet", "-m", title]).map(drop)
}

/// Brings the work into the branch that is checked out in the project. The copy stays.
pub fn merge(copy: &Copy, title: &str) -> Result<Merged, String> {
    commit_all(copy, title)?;
    let project = paths::normalize(&git(&copy.origin, &["rev-parse", "--show-toplevel"])?);
    let Ok(into) = git(&project, &["symbolic-ref", "--quiet", "--short", "HEAD"]) else {
        return Err("The project is not on a branch right now, so there is nothing to merge into.".into());
    };
    // An unfinished merge of the user must never be touched.
    if run(&project, &["rev-parse", "--verify", "--quiet", "MERGE_HEAD"])?.0 {
        return Err("The project is in the middle of another merge. Finish that first.".into());
    }
    let branch = copy.branch.as_str();
    if git(&project, &["rev-list", "--count", &format!("HEAD..{branch}")])? == "0" {
        return Ok(Merged::Nothing);
    }
    let files = git(&project, &["diff", "--name-only", &format!("HEAD...{branch}")])?.lines().count();
    // Tried without touching any file first. Older versions of Git cannot do that.
    let git_path = paths::find_program("git").ok_or("Git was not found on this computer.")?;
    let mut trial = process::quiet(&git_path);
    let args = ["merge-tree", "--write-tree", "--name-only", "--no-messages", "HEAD", branch];
    let trial = trial.current_dir(&project).args(args).output().map_err(|error| error.to_string())?;
    match trial.status.code() {
        Some(0) => {}
        Some(1) => {
            let text = String::from_utf8_lossy(&trial.stdout);
            // The first line names the result.
            let files = text.lines().skip(1).take_while(|line| !line.is_empty()).map(str::to_owned).collect();
            return Ok(Merged::Conflict { into, files });
        }
        _ if !git(&project, &["status", "--porcelain", "--untracked-files=no"])?.is_empty() => {
            return Err("The project has changes that are not committed. Commit them first.".into());
        }
        _ => {}
    }
    let message = format!("Merge “{}”", if title.is_empty() { branch } else { title });
    let (ok, output, problem) = run(&project, &["merge", "--no-edit", "-m", &message, branch])?;
    if ok {
        return Ok(Merged::Done(files));
    }
    if run(&project, &["rev-parse", "--verify", "--quiet", "MERGE_HEAD"])?.0 {
        // Ours, as there was none before. Most likely a hook said no.
        git(&project, &["merge", "--abort"])?;
    }
    if problem.contains("would be overwritten by merge") {
        let names: Vec<&str> = problem.lines().filter(|line| line.starts_with('\t')).map(str::trim).collect();
        let names = names.join(", ");
        return Err(format!("You have changes of your own in {names}. Commit them first, then merge again."));
    }
    let reason =
        problem.lines().chain(output.lines()).find(|line| !line.trim().is_empty()).unwrap_or("no reason given");
    Err(format!("Git did not merge: {reason}"))
}

/// Removes the copy. Returns its branch if that has work the project does not have yet, which stays.
pub fn remove(copy: &Copy, title: &str) -> Result<Option<String>, String> {
    if copy.root.exists() {
        commit_all(copy, title)?;
        // Renaming fails as a whole while a program works in there. Deleting would stop half way.
        let aside = PathBuf::from(format!("{}.removed", copy.root.display()));
        let moved = (0..8).any(|attempt| {
            if attempt > 0 {
                // An assistant can take a moment to end.
                std::thread::sleep(Duration::from_millis(500));
            }
            std::fs::rename(&copy.root, &aside).is_ok()
        });
        if !moved {
            let place = copy.root.display();
            return Err(format!(
                "A program still uses the copy in {place}. Close it, such as a terminal, and try again."
            ));
        }
        // Everything is committed. What cannot be deleted now is only rubbish.
        let _ = std::fs::remove_dir_all(aside);
    }
    git(&copy.origin, &["worktree", "prune"])?;
    // Git itself refuses this while something would be lost.
    Ok(git(&copy.origin, &["branch", "--delete", &copy.branch]).err().map(|_| copy.branch.clone()))
}

#[cfg(test)]
mod tests {
    use std::fs;

    use super::*;
    use crate::testing::TempDir;

    /// A project with one commit, or `None` on computers without Git.
    fn project(name: &str) -> Option<(TempDir, PathBuf, PathBuf)> {
        paths::find_program("git")?;
        let dir = TempDir::new(name);
        let (project, place) = (dir.path().join("shop"), dir.path().join("copies"));
        fs::create_dir_all(project.join("src")).unwrap();
        fs::write(project.join("src/a.txt"), "one\ntwo\nthree\n").unwrap();
        for args in [
            &["init", "--quiet", "-b", "main"][..],
            &["config", "user.name", "Test"],
            &["config", "user.email", "test@example.com"],
            &["config", "commit.gpgsign", "false"],
            &["config", "core.autocrlf", "false"],
            &["add", "--all"],
            &["commit", "--quiet", "-m", "first"],
        ] {
            git(&project, args).unwrap();
        }
        Some((dir, project, place))
    }

    #[test]
    fn work_in_a_copy_comes_back() {
        let Some((_dir, project, place)) = project("copy") else { return };
        fs::write(project.join("mine.txt"), "not committed").unwrap();
        assert!(is_possible(&project.join("src")));
        let Created { copy, cwd, left_out } = create(&project.join("src"), &place, "Fix: the login!").unwrap();
        assert_eq!((left_out, cwd.ends_with("src")), (1, true));
        assert!(copy.branch.starts_with("llmdesk/fix-the-login-"));
        assert_eq!(merge(&copy, "Fix"), Ok(Merged::Nothing));

        fs::write(cwd.join("a.txt"), "ONE\ntwo\nthree\n").unwrap();
        fs::write(cwd.join("new.txt"), "new").unwrap();
        assert_eq!(fs::read_to_string(project.join("src/a.txt")).unwrap(), "one\ntwo\nthree\n");
        assert_eq!(merge(&copy, "Fix"), Ok(Merged::Done(2)));
        assert_eq!(fs::read_to_string(project.join("src/a.txt")).unwrap(), "ONE\ntwo\nthree\n");
        assert!(project.join("mine.txt").exists());

        assert_eq!(remove(&copy, "Fix"), Ok(None));
        assert!(!copy.root.exists());
        assert_eq!(git(&project, &["branch", "--list", "llmdesk/*"]).unwrap(), "");
    }

    #[test]
    fn conflicts_leave_the_project_alone() {
        let Some((_dir, project, place)) = project("conflict") else { return };
        let Created { copy, cwd, .. } = create(&project, &place, "").unwrap();
        fs::write(cwd.join("src/a.txt"), "theirs\n").unwrap();
        fs::write(project.join("src/a.txt"), "mine\n").unwrap();
        // Not committed yet, so a merge would overwrite it.
        let problem = merge(&copy, "x").unwrap_err();
        assert!(problem.contains("src/a.txt"), "{problem}");
        git(&project, &["commit", "--quiet", "-am", "mine"]).unwrap();
        let conflict = Merged::Conflict { into: "main".into(), files: vec!["src/a.txt".into()] };
        assert_eq!(merge(&copy, "x"), Ok(conflict));
        assert_eq!(fs::read_to_string(project.join("src/a.txt")).unwrap(), "mine\n");
        assert_eq!(git(&project, &["status", "--porcelain"]).unwrap(), "");
    }

    #[test]
    fn removing_a_copy_keeps_its_work_in_the_branch() {
        let Some((_dir, project, place)) = project("remove") else { return };
        let Created { copy, cwd, .. } = create(&project, &place, "Try").unwrap();
        fs::write(cwd.join("src/b.txt"), "idea").unwrap();
        assert_eq!(remove(&copy, "Try"), Ok(Some(copy.branch.clone())));
        assert!(!copy.root.exists());
        assert_eq!(git(&project, &["show", &format!("{}:src/b.txt", copy.branch)]).unwrap(), "idea");
    }

    #[test]
    fn an_unfinished_merge_is_not_touched() {
        let Some((_dir, project, place)) = project("unfinished") else { return };
        let Created { copy, cwd, .. } = create(&project, &place, "").unwrap();
        fs::write(cwd.join("new.txt"), "x").unwrap();
        git(&project, &["checkout", "--quiet", "-b", "other"]).unwrap();
        fs::write(project.join("src/a.txt"), "other\n").unwrap();
        git(&project, &["commit", "--quiet", "-am", "other"]).unwrap();
        git(&project, &["checkout", "--quiet", "main"]).unwrap();
        fs::write(project.join("src/a.txt"), "main\n").unwrap();
        git(&project, &["commit", "--quiet", "-am", "main"]).unwrap();
        assert!(git(&project, &["merge", "other"]).is_err());
        assert!(merge(&copy, "").unwrap_err().contains("another merge"));
        assert!(run(&project, &["rev-parse", "--verify", "--quiet", "MERGE_HEAD"]).unwrap().0);
    }
}
