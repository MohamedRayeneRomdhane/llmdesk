//! Skills and agent definitions: Markdown files that start with a name and a description.

use std::fs;
use std::path::{Path, PathBuf};

use serde::Deserialize;

use crate::chat::Provider;
use crate::{claude, files, paths};

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum What {
    /// A folder with a `SKILL.md`. Claude Code and Antigravity use the same format.
    Skill,
    /// A Claude Code subagent, in a single file.
    Agent,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Scope {
    Project,
    /// For all projects on this computer.
    Personal,
    /// Part of this plugin, which updates replace.
    Plugin(String),
}

#[derive(Clone, Debug, PartialEq)]
pub struct Definition {
    pub what: What,
    pub provider: Provider,
    pub scope: Scope,
    pub name: String,
    pub about: String,
    pub file: PathBuf,
}

impl Definition {
    pub fn is_editable(&self) -> bool {
        !matches!(self.scope, Scope::Plugin(_))
    }

    /// What belongs to it: the whole folder of a skill, or the file of an agent.
    fn root(&self) -> &Path {
        match self.what {
            What::Skill => self.file.parent().unwrap_or(&self.file),
            What::Agent => &self.file,
        }
    }
}

/// Where definitions of this sort live, if the provider has any.
pub fn folder(what: What, provider: Provider, scope: &Scope, project: &Path) -> Option<PathBuf> {
    let base = match (provider, scope) {
        (Provider::Claude, Scope::Project) => project.join(".claude"),
        (Provider::Claude, Scope::Personal) => claude::config_dir(),
        (Provider::Antigravity, Scope::Project) => project.join(".agents"),
        (Provider::Antigravity, Scope::Personal) => paths::home().join(".gemini").join("config"),
        _ => return None,
    };
    match what {
        What::Skill => Some(base.join("skills")),
        What::Agent => (provider == Provider::Claude).then(|| base.join("agents")),
    }
}

/// Everything that applies in this project, the user's own things first.
pub fn list(what: What, project: &Path) -> Vec<Definition> {
    let mut found = Vec::new();
    for scope in [Scope::Project, Scope::Personal] {
        // In the home folder both are the same place.
        if scope == Scope::Project && paths::same_folder(project, &paths::home()) {
            continue;
        }
        for provider in [Provider::Claude, Provider::Antigravity] {
            if let Some(folder) = folder(what, provider, &scope, project) {
                read_folder(what, provider, &scope, &folder, &mut found);
            }
        }
    }
    for (name, path) in plugins(project) {
        let folder = path.join(if what == What::Skill { "skills" } else { "agents" });
        read_folder(what, Provider::Claude, &Scope::Plugin(name), &folder, &mut found);
    }
    found
}

fn read_folder(what: What, provider: Provider, scope: &Scope, folder: &Path, found: &mut Vec<Definition>) {
    for entry in files::entries(folder) {
        let file = match what {
            What::Skill => entry.path.join("SKILL.md"),
            What::Agent => entry.path,
        };
        if what == What::Agent && file.extension().is_none_or(|extension| extension != "md") {
            continue;
        }
        let Ok(text) = files::read(&file) else { continue };
        let fallback = entry.name.trim_end_matches(".md").to_owned();
        let name = field(&text.text, "name").filter(|name| !name.is_empty()).unwrap_or(fallback);
        let about = field(&text.text, "description").unwrap_or_default();
        found.push(Definition { what, provider, scope: scope.clone(), name, about, file });
    }
}

#[derive(Deserialize)]
struct Installed {
    plugins: std::collections::BTreeMap<String, Vec<Install>>,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct Install {
    install_path: PathBuf,
    /// Missing if it is installed for all projects.
    project_path: Option<PathBuf>,
}

/// Name and folder of Claude Code's plugins that are installed for this project.
fn plugins(project: &Path) -> Vec<(String, PathBuf)> {
    let list = claude::config_dir().join("plugins").join("installed_plugins.json");
    let Some(installed) = fs::read(list).ok().and_then(|json| serde_json::from_slice::<Installed>(&json).ok()) else {
        return Vec::new();
    };
    let here = |install: &Install| {
        let Some(path) = &install.project_path else { return true };
        project.ancestors().any(|folder| paths::same_folder(folder, path))
    };
    let mut found = Vec::new();
    for (name, installs) in installed.plugins {
        if let Some(install) = installs.into_iter().find(here) {
            found.push((name.split('@').next().unwrap_or(&name).to_owned(), install.install_path));
        }
    }
    found
}

/// A value from the block between two `---` lines at the start, including text over several lines.
fn field(text: &str, name: &str) -> Option<String> {
    let mut lines = text.strip_prefix('\u{feff}').unwrap_or(text).lines();
    if lines.next()?.trim_end() != "---" {
        return None;
    }
    let mut lines = lines.take_while(|line| line.trim_end() != "---").peekable();
    while let Some(line) = lines.next() {
        let Some(value) = line.strip_prefix(name).and_then(|rest| rest.strip_prefix(':')) else { continue };
        let value = value.trim();
        let mut words: Vec<&str> = Vec::new();
        // `>` and `|`, with or without `-`, announce text below.
        if !matches!(value.trim_end_matches(['-', '+']), ">" | "|") {
            words.push(value);
        }
        while let Some(more) = lines.next_if(|line| line.starts_with([' ', '\t']) || line.trim().is_empty()) {
            words.push(more.trim());
        }
        let joined = words.join(" ").trim().to_owned();
        let quoted = |quote: char| joined.strip_prefix(quote).and_then(|rest| rest.strip_suffix(quote));
        if let Some(inner) = quoted('"') {
            return Some(inner.replace("\\\"", "\"").replace("\\\\", "\\"));
        }
        return Some(quoted('\'').map(|inner| inner.replace("''", "'")).unwrap_or(joined));
    }
    None
}

/// The form both programs ask for: lower case letters, digits and single hyphens.
pub fn valid_name(text: &str) -> String {
    let lower = text.trim().to_lowercase();
    let words = lower.split(|c: char| !c.is_ascii_alphanumeric()).filter(|word| !word.is_empty());
    words.collect::<Vec<_>>().join("-").chars().take(64).collect::<String>().trim_end_matches('-').to_owned()
}

/// Writes a file to fill in. Returns where it is.
pub fn create(
    what: What,
    provider: Provider,
    scope: &Scope,
    project: &Path,
    name: &str,
    about: &str,
) -> Result<PathBuf, String> {
    let name = valid_name(name);
    if name.is_empty() {
        return Err("The name needs at least one letter or digit.".into());
    }
    let folder = folder(what, provider, scope, project).ok_or("This is not possible there.")?;
    let file = match what {
        What::Skill => folder.join(&name).join("SKILL.md"),
        What::Agent => folder.join(format!("{name}.md")),
    };
    // Quoted, because a colon in the text would end the value.
    let about = about.split_whitespace().collect::<Vec<_>>().join(" ").replace('\\', "\\\\").replace('"', "\\\"");
    let body = match what {
        What::Skill => "# Steps\n\n1. \n",
        What::Agent => "You are \n",
    };
    write_new(&file, &format!("---\nname: {name}\ndescription: \"{about}\"\n---\n\n{body}"))?;
    Ok(file)
}

fn write_new(file: &Path, text: &str) -> Result<(), String> {
    use std::io::Write;
    let problem = |error: std::io::Error| match error.kind() {
        std::io::ErrorKind::AlreadyExists => "There is already one with this name.".to_owned(),
        _ => format!("It could not be saved: {error}"),
    };
    fs::create_dir_all(file.parent().unwrap_or(file)).map_err(problem)?;
    fs::File::create_new(file).and_then(|mut file| file.write_all(text.as_bytes())).map_err(problem)
}

/// Copies a skill with all its files. Returns where the copy is.
pub fn copy(from: &Definition, provider: Provider, scope: &Scope, project: &Path) -> Result<PathBuf, String> {
    let folder = folder(from.what, provider, scope, project).ok_or("This is not possible there.")?;
    let root = from.root();
    let to = folder.join(root.file_name().unwrap_or_default());
    if to.exists() {
        return Err("There is already one with this name.".into());
    }
    let problem = |error: std::io::Error| format!("It could not be copied: {error}");
    match from.what {
        What::Skill => copy_folder(root, &to).map_err(problem)?,
        What::Agent => {
            fs::create_dir_all(&folder).map_err(problem)?;
            fs::copy(root, &to).map_err(problem)?;
        }
    }
    Ok(if from.what == What::Skill { to.join("SKILL.md") } else { to })
}

fn copy_folder(from: &Path, to: &Path) -> std::io::Result<()> {
    fs::create_dir_all(to)?;
    for entry in fs::read_dir(from)? {
        let entry = entry?;
        let (kind, target) = (entry.file_type()?, to.join(entry.file_name()));
        // Links could lead anywhere, even back here.
        if kind.is_dir() {
            copy_folder(&entry.path(), &target)?;
        } else if kind.is_file() {
            fs::copy(entry.path(), target)?;
        }
    }
    Ok(())
}

/// Moves it to the recycle bin.
pub fn delete(definition: &Definition) -> Result<(), String> {
    if !definition.is_editable() {
        return Err("It belongs to a plugin.".into());
    }
    files::recycle(definition.root())
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::testing::TempDir;

    #[test]
    fn descriptions_come_in_many_forms() {
        let about = |yaml: &str| field(&format!("---\nname: x\n{yaml}\n---\ndescription: no"), "description");
        assert_eq!(about("description: Plain text: yes").as_deref(), Some("Plain text: yes"));
        assert_eq!(about(r#"description: "With \"quotes\"""#).as_deref(), Some(r#"With "quotes""#));
        assert_eq!(about("description: 'It''s'").as_deref(), Some("It's"));
        assert_eq!(about("description: >-\n  Over\n  two lines\ntools: a").as_deref(), Some("Over two lines"));
        assert_eq!(about("other: 1"), None);
        assert_eq!(field("no block", "name"), None);
    }

    #[test]
    fn created_copied_and_found() {
        let dir = TempDir::new("skills");
        let project = dir.path();
        let about = r#"Use it: "often" \ always"#;
        let file = create(What::Skill, Provider::Claude, &Scope::Project, project, " Release Notes! ", about).unwrap();
        assert!(file.ends_with(".claude/skills/release-notes/SKILL.md"));
        assert!(create(What::Skill, Provider::Claude, &Scope::Project, project, "release notes", "").is_err());
        fs::write(file.parent().unwrap().join("extra.txt"), "x").unwrap();

        let mut found = Vec::new();
        let folder = folder(What::Skill, Provider::Claude, &Scope::Project, project).unwrap();
        read_folder(What::Skill, Provider::Claude, &Scope::Project, &folder, &mut found);
        assert_eq!((found[0].name.as_str(), found[0].about.as_str()), ("release-notes", about));

        let copied = copy(&found[0], Provider::Antigravity, &Scope::Project, project).unwrap();
        assert!(copied.ends_with(".agents/skills/release-notes/SKILL.md"));
        assert!(copied.with_file_name("extra.txt").exists());
        assert!(copy(&found[0], Provider::Antigravity, &Scope::Project, project).is_err());
    }

    #[test]
    fn names_are_cleaned() {
        assert_eq!(valid_name("  Fix: the BUG (now)"), "fix-the-bug-now");
        assert_eq!(valid_name("../../evil"), "evil");
        assert_eq!(valid_name("é!"), "");
    }
}
