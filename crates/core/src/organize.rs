//! The user's own order: projects, groups, pins, names and the archive.
//!
//! Everything here only changes how LLMDesk shows sessions. The agents' own files stay untouched.

use std::cmp::Reverse;
use std::collections::BTreeMap;
use std::path::{Path, PathBuf};
use std::time::SystemTime;

use serde::{Deserialize, Serialize};

use crate::launch::Kind;
use crate::paths::{same_folder, short_name};

/// Where a session is listed: under the folder it runs in, or in a group the user made.
#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum Home {
    Folder(PathBuf),
    Group(String),
}

impl PartialEq for Home {
    fn eq(&self, other: &Self) -> bool {
        match (self, other) {
            (Self::Folder(a), Self::Folder(b)) => same_folder(a, b),
            (Self::Group(a), Self::Group(b)) => a == b,
            _ => false,
        }
    }
}

#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct SessionMarks {
    #[serde(skip_serializing_if = "Option::is_none")]
    pub name: Option<String>,
    pub pinned: bool,
    pub archived: bool,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub home: Option<Home>,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct ProjectMarks {
    home: Home,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    name: Option<String>,
    #[serde(default)]
    pub pinned: bool,
    /// Expanded or collapsed by hand.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub open: Option<bool>,
    /// Listed as part of another project.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    merged_into: Option<Home>,
}

#[derive(Clone, Debug, PartialEq)]
pub struct Entry {
    pub id: String,
    pub kind: Kind,
    pub title: String,
    pub cwd: PathBuf,
    /// Last change, or the start of a running session. That keeps rows still while agents work.
    pub modified: SystemTime,
    /// Has a running program.
    pub live: bool,
    pub pinned: bool,
}

#[derive(Clone, Debug, PartialEq)]
pub struct Section {
    pub home: Home,
    pub name: String,
    pub pinned: bool,
    pub open: Option<bool>,
    /// Where new sessions start.
    pub cwd: Option<PathBuf>,
    /// Other folders shown here.
    pub merged: Vec<PathBuf>,
    /// Pinned ones first, then running ones, then the newest.
    pub entries: Vec<Entry>,
}

impl Section {
    /// How many entries to show before the user asks for all: everything pinned or running, and a
    /// few recent ones.
    pub fn short_list(&self, recent: usize) -> usize {
        let important = self.entries.iter().take_while(|entry| entry.pinned || entry.live).count();
        let shown = important + recent;
        // A "1 more" row would take the same space as the entry itself.
        if shown + 1 >= self.entries.len() { self.entries.len() } else { shown }
    }

    pub fn is_live(&self) -> bool {
        self.entries.iter().any(|entry| entry.live)
    }
}

#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Organizer {
    sessions: BTreeMap<String, SessionMarks>,
    projects: Vec<ProjectMarks>,
}

impl Organizer {
    pub fn session(&self, id: &str) -> Option<&SessionMarks> {
        self.sessions.get(id)
    }

    pub fn mark(&mut self, id: &str, change: impl FnOnce(&mut SessionMarks)) {
        let marks = self.sessions.entry(id.to_owned()).or_default();
        change(marks);
        if *marks == SessionMarks::default() {
            self.sessions.remove(id);
        }
    }

    fn project(&self, home: &Home) -> Option<&ProjectMarks> {
        self.projects.iter().find(|project| project.home == *home)
    }

    pub fn mark_project(&mut self, home: &Home, change: impl FnOnce(&mut ProjectMarks)) {
        let index = self.projects.iter().position(|project| project.home == *home).unwrap_or_else(|| {
            let home = home.clone();
            self.projects.push(ProjectMarks { home, name: None, pinned: false, open: None, merged_into: None });
            self.projects.len() - 1
        });
        change(&mut self.projects[index]);
    }

    /// Creates a group. Adding one that exists changes nothing.
    pub fn add_group(&mut self, name: &str) -> Home {
        let home = Home::Group(name.trim().to_owned());
        self.mark_project(&home, |_| {});
        home
    }

    /// An empty name gives a folder its own name back.
    pub fn rename_project(&mut self, home: &Home, name: &str) {
        let name = name.trim();
        if let Home::Folder(_) = home {
            return self.mark_project(home, |project| project.name = (!name.is_empty()).then(|| name.to_owned()));
        }
        let new = Home::Group(name.to_owned());
        if name.is_empty() || new == *home {
            return;
        }
        // Groups are told apart by name, so taking the name of another one joins the two.
        if self.project(&new).is_some() {
            self.projects.retain(|project| project.home != *home);
        } else {
            self.mark_project(home, |project| project.home = new.clone());
        }
        self.replace_home(home, Some(&new));
    }

    /// Its sessions return to their own folders.
    pub fn remove_group(&mut self, home: &Home) {
        self.projects.retain(|project| project.home != *home);
        self.replace_home(home, None);
    }

    fn replace_home(&mut self, old: &Home, new: Option<&Home>) {
        let sessions = self.sessions.values_mut().map(|marks| &mut marks.home);
        let projects = self.projects.iter_mut().map(|project| &mut project.merged_into);
        sessions.chain(projects).filter(|home| home.as_ref() == Some(old)).for_each(|home| *home = new.cloned());
        self.sessions.retain(|_, marks| *marks != SessionMarks::default());
    }

    /// Lists everything of one project under another, also what is added later.
    pub fn merge(&mut self, home: &Home, into: &Home) {
        if home == into {
            return;
        }
        self.mark_project(into, |project| project.merged_into = None);
        // Sessions moved here by hand, and folders merged earlier, come along.
        self.replace_home(home, Some(into));
        match home {
            Home::Folder(_) => self.mark_project(home, |project| project.merged_into = Some(into.clone())),
            Home::Group(_) => self.projects.retain(|project| project.home != *home),
        }
    }

    pub fn separate(&mut self, folder: &Path) {
        self.mark_project(&Home::Folder(folder.to_owned()), |project| project.merged_into = None);
    }

    /// Where a session is listed.
    pub fn home_of(&self, id: &str, cwd: &Path) -> Home {
        let moved = self.sessions.get(id).and_then(|marks| marks.home.clone());
        let home = moved.unwrap_or_else(|| Home::Folder(cwd.to_owned()));
        self.project(&home).and_then(|project| project.merged_into.clone()).unwrap_or(home)
    }

    /// Sorts sessions into projects. The second list is the archive.
    pub fn sections(&self, entries: impl IntoIterator<Item = Entry>) -> (Vec<Section>, Vec<Entry>) {
        let groups = self.projects.iter().filter(|project| matches!(project.home, Home::Group(_)));
        let mut sections: Vec<Section> = groups.map(|project| self.section(project.home.clone())).collect();
        let mut archive = Vec::new();
        for mut entry in entries {
            if let Some(marks) = self.sessions.get(&entry.id) {
                entry.pinned = marks.pinned;
                if let Some(name) = &marks.name {
                    entry.title.clone_from(name);
                }
                // A running session is never out of sight.
                if marks.archived && !entry.live {
                    archive.push(entry);
                    continue;
                }
            }
            let home = self.home_of(&entry.id, &entry.cwd);
            let index = sections.iter().position(|section| section.home == home).unwrap_or_else(|| {
                sections.push(self.section(home));
                sections.len() - 1
            });
            sections[index].entries.push(entry);
        }

        let rank = |entry: &Entry| Reverse((entry.pinned, entry.live, entry.modified));
        for section in &mut sections {
            section.entries.sort_by_key(rank);
            let newest = section.entries.iter().max_by_key(|entry| entry.modified);
            section.cwd = section.cwd.take().or_else(|| newest.map(|entry| entry.cwd.clone()));
        }
        sections.sort_by_cached_key(|section| {
            let last_used = section.entries.iter().map(|entry| entry.modified).max();
            Reverse((section.pinned, section.is_live(), last_used))
        });
        archive.sort_by_key(rank);
        (sections, archive)
    }

    fn section(&self, home: Home) -> Section {
        let marks = self.project(&home);
        let (name, cwd) = match &home {
            Home::Folder(folder) => (short_name(folder), Some(folder.clone())),
            Home::Group(name) => (name.clone(), None),
        };
        let merged = self.projects.iter().filter(|project| project.merged_into.as_ref() == Some(&home));
        let merged = merged.filter_map(|project| match &project.home {
            Home::Folder(folder) => Some(folder.clone()),
            Home::Group(_) => None,
        });
        Section {
            name: marks.and_then(|marks| marks.name.clone()).unwrap_or(name),
            pinned: marks.is_some_and(|marks| marks.pinned),
            open: marks.and_then(|marks| marks.open),
            cwd,
            merged: merged.collect(),
            entries: Vec::new(),
            home,
        }
    }
}

#[cfg(test)]
mod tests {
    use std::time::Duration;

    use super::*;

    fn entry(id: &str, cwd: &str, minutes_ago: u64) -> Entry {
        let modified = SystemTime::UNIX_EPOCH + Duration::from_secs(1_000_000 - minutes_ago * 60);
        let (id, title) = (id.to_owned(), format!("title {id}"));
        Entry { id, kind: Kind::Claude, title, cwd: cwd.into(), modified, live: false, pinned: false }
    }

    fn folder(path: &str) -> Home {
        Home::Folder(path.into())
    }

    /// "shop: a b" for each section.
    fn listed(organizer: &Organizer, entries: &[Entry]) -> Vec<String> {
        let line = |section: &Section| {
            let ids: Vec<&str> = section.entries.iter().map(|entry| entry.id.as_str()).collect();
            format!("{}: {}", section.name, ids.join(" "))
        };
        organizer.sections(entries.to_vec()).0.iter().map(line).collect()
    }

    #[test]
    fn important_sessions_and_projects_come_first() {
        let mut organizer = Organizer::default();
        organizer.mark("old", |marks| marks.pinned = true);
        let live = Entry { live: true, ..entry("live", "p/shop", 50) };
        let list = [entry("new", "p/shop", 9), live, entry("old", "p/shop", 99), entry("x", "p/blog", 1)];
        assert_eq!(listed(&organizer, &list), ["shop: old live new", "blog: x"]);
        organizer.mark_project(&folder("p/blog"), |project| project.pinned = true);
        assert_eq!(listed(&organizer, &list), ["blog: x", "shop: old live new"]);
    }

    #[test]
    fn archived_sessions_return_while_they_run() {
        let mut organizer = Organizer::default();
        organizer.mark("a", |marks| marks.archived = true);
        let (sections, archive) = organizer.sections([entry("a", "p", 1)]);
        assert_eq!((sections.len(), archive.len()), (0, 1));
        let (sections, archive) = organizer.sections([Entry { live: true, ..entry("a", "p", 1) }]);
        assert_eq!((sections.len(), archive.len()), (1, 0));
    }

    #[test]
    fn groups_collect_sessions_of_any_folder() {
        let mut organizer = Organizer::default();
        let group = organizer.add_group(" Setup ");
        organizer.mark("a", |marks| marks.home = Some(group.clone()));
        let list = [entry("a", "p/one", 1), entry("b", "p/one", 2)];
        assert_eq!(listed(&organizer, &list), ["Setup: a", "one: b"]);
        assert_eq!(organizer.sections(list.clone()).0[0].cwd, Some("p/one".into()));

        organizer.rename_project(&group, "Computer");
        assert_eq!(listed(&organizer, &list), ["Computer: a", "one: b"]);

        organizer.remove_group(&Home::Group("Computer".into()));
        assert_eq!(listed(&organizer, &list), ["one: a b"]);
        assert!(organizer.sessions.is_empty());
    }

    #[test]
    fn merged_folders_stay_merged_until_separated() {
        let mut organizer = Organizer::default();
        let list = [entry("a", "p/one", 1), entry("b", "p/two", 2), entry("c", "p/three", 3)];
        organizer.merge(&folder("p/three"), &folder("p/two"));
        organizer.merge(&folder("p/two"), &folder("p/one"));
        assert_eq!(listed(&organizer, &list), ["one: a b c"]);

        // The other way round must not leave the two pointing at each other.
        organizer.merge(&folder("p/one"), &folder("p/two"));
        assert_eq!(listed(&organizer, &list), ["two: a b c"]);

        organizer.separate(Path::new("p/one"));
        assert_eq!(listed(&organizer, &list), ["one: a", "two: b c"]);
    }

    #[test]
    fn short_lists_never_hide_a_single_entry() {
        let list = |count: u64| (0..count).map(|i| entry(&i.to_string(), "p", i)).collect::<Vec<_>>();
        let organizer = Organizer::default();
        assert_eq!(organizer.sections(list(4)).0[0].short_list(3), 4);
        assert_eq!(organizer.sections(list(9)).0[0].short_list(3), 3);
    }

    #[test]
    fn survives_saving() {
        let mut organizer = Organizer::default();
        let group = organizer.add_group("G");
        organizer.mark("a", |marks| marks.home = Some(group));
        organizer.merge(&folder("x"), &folder("y"));
        let json = serde_json::to_string(&organizer).unwrap();
        assert_eq!(serde_json::from_str::<Organizer>(&json).unwrap(), organizer);
    }
}
