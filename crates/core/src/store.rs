//! Settings and the saved workspace, as small JSON files in the data folder.

use std::collections::HashMap;
use std::fs::{self, File};
use std::io;
use std::path::{Path, PathBuf};
use std::time::SystemTime;

use serde::de::DeserializeOwned;
use serde::{Deserialize, Serialize};

use crate::chat::Choice;
use crate::launch::{Kind, Launch};
use crate::organize::Organizer;
use crate::schedule::Task;
use crate::usage::Warned;

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum Theme {
    #[default]
    Dark,
    Light,
}

/// How the user left the office.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Office {
    pub lamps: [bool; 3],
    pub open_windows: Vec<bool>,
    /// Desks given to conversations.
    pub desks: HashMap<String, usize>,
}

impl Default for Office {
    fn default() -> Self {
        Self { lamps: [true; 3], open_windows: Vec::new(), desks: HashMap::new() }
    }
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Settings {
    pub theme: Theme,
    pub font_size: f32,
    /// `None` follows the Windows animation setting.
    pub reduced_motion: Option<bool>,
    pub sidebar_open: bool,
    /// Files instead of conversations.
    pub sidebar_files: bool,
    pub activity_open: bool,
    pub notifications: bool,
    /// Say so before a plan limit is reached.
    pub usage_warnings: bool,
    pub warned: Vec<Warned>,
    /// Ask GitHub once a day for a newer version. Off until the user wants it.
    pub check_updates: bool,
    pub updates_checked: Option<SystemTime>,
    /// A newer version, as last heard.
    pub newer_version: Option<String>,
    pub default_shell: Kind,
    /// Who answers in new conversations.
    pub choice: Choice,
    /// Most recent first.
    pub recent_folders: Vec<PathBuf>,
    pub office: Office,
}

impl Default for Settings {
    fn default() -> Self {
        Self {
            theme: Theme::Dark,
            font_size: 14.0,
            reduced_motion: None,
            sidebar_open: true,
            sidebar_files: false,
            activity_open: false,
            notifications: true,
            usage_warnings: true,
            warned: Vec::new(),
            check_updates: false,
            updates_checked: None,
            newer_version: None,
            default_shell: Kind::PowerShell,
            choice: Choice::default(),
            recent_folders: Vec::new(),
            office: Office::default(),
        }
    }
}

impl Settings {
    pub const FONT_SIZES: std::ops::RangeInclusive<f32> = 8.0..=32.0;

    pub fn remember_folder(&mut self, folder: &Path) {
        self.recent_folders.retain(|f| f != folder);
        self.recent_folders.insert(0, folder.to_owned());
        self.recent_folders.truncate(12);
    }
}

/// A text the user wants to send again. `{{words}}` in it are blanks to fill in.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
pub struct Prompt {
    /// Typed after a slash, so one word.
    pub name: String,
    pub text: String,
}

/// The first blank at or after `from`, as bytes with its braces.
pub fn blank(text: &str, from: usize) -> Option<std::ops::Range<usize>> {
    let start = from + text.get(from..)?.find("{{")?;
    let end = start + text[start..].find("}}")? + 2;
    // Blanks are short and on one line. Anything else is probably code.
    let inside = &text[start + 2..end - 2];
    if inside.contains(['\n', '{']) || inside.len() > 60 { blank(text, start + 2) } else { Some(start..end) }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum Axis {
    /// Side by side.
    Row,
    /// One above the other.
    Column,
}

/// Panes of one tab. `T` is a live pane id in the app and a [`Launch`] on disk.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum Node<T> {
    Pane(T),
    Split { axis: Axis, ratio: f32, first: Box<Node<T>>, second: Box<Node<T>> },
}

impl<T> Node<T> {
    pub fn map<U>(&self, f: &mut impl FnMut(&T) -> U) -> Node<U> {
        match self {
            Self::Pane(pane) => Node::Pane(f(pane)),
            Self::Split { axis, ratio, first, second } => Node::Split {
                axis: *axis,
                ratio: *ratio,
                first: Box::new(first.map(f)),
                second: Box::new(second.map(f)),
            },
        }
    }
}

/// A named set of tabs for one line of work.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Space {
    pub name: String,
    pub tabs: Vec<Node<Launch>>,
    pub active: usize,
}

#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Workspace {
    pub spaces: Vec<Space>,
    pub space: usize,
    /// Tabs from before there were several workspaces. Only read.
    #[serde(skip_serializing)]
    tabs: Vec<Node<Launch>>,
    /// Inner window size in points.
    pub window: Option<(f32, f32)>,
    pub maximized: bool,
}

impl Workspace {
    pub fn new(spaces: Vec<Space>, space: usize) -> Self {
        Self { spaces, space, ..Self::default() }
    }
}

pub struct Store {
    dir: PathBuf,
    /// Held while running. A second window must not restore or overwrite the same workspace.
    lock: Option<File>,
}

impl Store {
    pub fn open(dir: PathBuf) -> Self {
        let lock = fs::create_dir_all(&dir)
            .and_then(|()| File::create(dir.join("lock")))
            .ok()
            .filter(|file| file.try_lock().is_ok());
        Self { dir, lock }
    }

    pub fn is_primary(&self) -> bool {
        self.lock.is_some()
    }

    pub fn settings(&self) -> Settings {
        let mut settings: Settings = self.read("settings.json");
        let sizes = Settings::FONT_SIZES;
        settings.font_size = settings.font_size.clamp(*sizes.start(), *sizes.end());
        settings
    }

    pub fn workspace(&self) -> Workspace {
        let mut workspace: Workspace =
            if self.is_primary() { self.read("workspace.json") } else { Workspace::default() };
        if workspace.spaces.is_empty() {
            let tabs = std::mem::take(&mut workspace.tabs);
            workspace.spaces.push(Space { name: "Main".into(), tabs, active: 0 });
        }
        workspace.space = workspace.space.min(workspace.spaces.len() - 1);
        workspace
    }

    pub fn organizer(&self) -> Organizer {
        self.read("organize.json")
    }

    pub fn save_organizer(&self, organizer: &Organizer) -> io::Result<()> {
        self.write("organize.json", organizer)
    }

    pub fn prompts(&self) -> Vec<Prompt> {
        self.read("prompts.json")
    }

    pub fn save_prompts(&self, prompts: &[Prompt]) -> io::Result<()> {
        self.write("prompts.json", &prompts)
    }

    pub fn tasks(&self) -> Vec<Task> {
        self.read("tasks.json")
    }

    pub fn save_tasks(&self, tasks: &[Task]) -> io::Result<()> {
        self.write("tasks.json", &tasks)
    }

    pub fn save_settings(&self, settings: &Settings) -> io::Result<()> {
        self.write("settings.json", settings)
    }

    pub fn save_workspace(&self, workspace: &Workspace) -> io::Result<()> {
        if self.is_primary() { self.write("workspace.json", workspace) } else { Ok(()) }
    }

    fn read<T: DeserializeOwned + Default>(&self, name: &str) -> T {
        let path = self.dir.join(name);
        let Ok(bytes) = fs::read(&path) else { return T::default() };
        serde_json::from_slice(&bytes).unwrap_or_else(|_| {
            // Keep the unreadable file for inspection instead of overwriting it on the next save.
            let _ = fs::rename(&path, self.dir.join(format!("{name}.broken")));
            T::default()
        })
    }

    fn write(&self, name: &str, value: &impl Serialize) -> io::Result<()> {
        // Replace in one step, so a crash cannot leave half a file.
        let partial = self.dir.join(format!("{name}.new"));
        fs::write(&partial, serde_json::to_vec_pretty(value)?)?;
        fs::rename(partial, self.dir.join(name))
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::testing::TempDir;

    #[test]
    fn workspace_round_trips() {
        let dir = TempDir::new("store");
        let store = Store::open(dir.path().to_owned());
        let pane = |kind| Box::new(Node::Pane(Launch::new(kind, "x")));
        let split =
            Node::Split { axis: Axis::Row, ratio: 0.3, first: pane(Kind::Claude), second: pane(Kind::PowerShell) };
        let space = Space { name: "Shop".into(), tabs: vec![split], active: 0 };
        let saved = Workspace { spaces: vec![space], window: Some((900.0, 600.0)), ..Workspace::default() };
        store.save_workspace(&saved).unwrap();
        assert_eq!(store.workspace(), saved);
    }

    #[test]
    fn blanks_are_found_one_after_the_other() {
        let text = "Review {{file}} for {{what to look for}}. Keep { braces } and {{\ncode }}.";
        let first = blank(text, 0).unwrap();
        assert_eq!(&text[first.clone()], "{{file}}");
        let second = blank(text, first.end).unwrap();
        assert_eq!(&text[second.clone()], "{{what to look for}}");
        assert_eq!(blank(text, second.end), None);
    }

    #[test]
    fn second_window_leaves_the_workspace_alone() {
        let dir = TempDir::new("second");
        let first = Store::open(dir.path().to_owned());
        let space = Space { name: "Mine".into(), ..Space::default() };
        first.save_workspace(&Workspace { spaces: vec![space], ..Workspace::default() }).unwrap();
        let second = Store::open(dir.path().to_owned());
        assert!(!second.is_primary());
        assert_eq!(second.workspace().spaces[0].name, "Main");
        second.save_workspace(&Workspace::default()).unwrap();
        assert_eq!(first.workspace().spaces[0].name, "Mine");
    }

    #[test]
    fn tabs_from_before_workspaces_are_kept() {
        let dir = TempDir::new("old-workspace");
        let old = r#"{"tabs": [{"pane": {"kind": "cmd", "cwd": "x"}}], "active": 0, "maximized": true}"#;
        fs::write(dir.path().join("workspace.json"), old).unwrap();
        let workspace = Store::open(dir.path().to_owned()).workspace();
        assert_eq!((workspace.spaces[0].tabs.len(), workspace.maximized), (1, true));
    }

    #[test]
    fn unreadable_settings_are_kept_aside() {
        let dir = TempDir::new("broken-settings");
        fs::write(dir.path().join("settings.json"), "{oops").unwrap();
        let store = Store::open(dir.path().to_owned());
        assert_eq!(store.settings(), Settings::default());
        assert!(dir.path().join("settings.json.broken").exists());
    }

    #[test]
    fn unknown_or_missing_settings_are_tolerated() {
        let dir = TempDir::new("partial");
        fs::write(dir.path().join("settings.json"), r#"{"font_size": 900, "from_the_future": 1}"#).unwrap();
        let settings = Store::open(dir.path().to_owned()).settings();
        assert_eq!((settings.font_size, settings.theme), (32.0, Theme::Dark));
    }
}
