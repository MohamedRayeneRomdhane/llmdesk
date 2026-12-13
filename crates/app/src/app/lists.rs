//! Lists put together from conversations, earlier sessions and running agents.

use std::collections::HashSet;
use std::hash::{DefaultHasher, Hash, Hasher};
use std::path::PathBuf;

use llmdesk_core::chat::State;
use llmdesk_core::launch::{Kind, Launch};
use llmdesk_core::organize::{Entry, Section};
use llmdesk_core::paths;
use llmdesk_core::store::Axis;

use super::{Action, App, Page, Place};
use crate::board::Card;
use crate::chat::Recent;
use crate::command::Item;
use crate::library::age;
use crate::status::Badge;

#[derive(Default)]
pub struct Lists {
    pub sections: Vec<Section>,
    pub archive: Vec<Entry>,
    pub recent: Vec<Recent>,
    /// Offered for new conversations.
    pub folders: Vec<PathBuf>,
    /// Changes when the lists may look different.
    print: Option<u64>,
}

impl Lists {
    pub fn outdated(&mut self) {
        self.print = None;
    }
}

impl App {
    /// Puts the lists together again if something changed. Cheap otherwise.
    pub(super) fn update_lists(&mut self) {
        let mut hasher = DefaultHasher::new();
        for chat in self.chats.open() {
            let state = (chat.state() as u8, chat.meta.choice.provider.label());
            (&chat.meta.id, &chat.meta.title, chat.meta.project(), state, chat.items.is_empty()).hash(&mut hasher);
        }
        for agent in self.agents.sessions() {
            (&agent.info.id, &agent.info.title, agent.is_active()).hash(&mut hasher);
        }
        (self.chats.metas.len(), self.settings.recent_folders.len()).hash(&mut hasher);
        let print = Some(hasher.finish());
        if self.lists.print == print {
            return;
        }
        let entries = self.entries();
        let (sections, archive) = self.organizer.sections(entries);

        let quiet = |entry: &&Entry| !entry.live;
        let all = sections.iter().flat_map(|s| s.entries.iter().filter(quiet).map(|entry| (s.name.as_str(), entry)));
        let mut newest: Vec<(&str, &Entry)> = all.collect();
        newest.sort_by_key(|(_, entry)| std::cmp::Reverse(entry.modified));
        let recent = newest.into_iter().take(4).map(|(place, entry)| Recent {
            id: entry.id.clone(),
            title: entry.title.clone(),
            place: place.to_owned(),
            modified: entry.modified,
            kind: entry.kind,
        });
        let recent = recent.collect();
        let mut folders = self.library.folders(&self.settings.recent_folders);
        let copies = super::work::copies_dir();
        folders.retain(|folder| !folder.starts_with(&copies));
        self.lists = Lists { sections, archive, recent, folders, print };
    }

    fn entries(&self) -> Vec<Entry> {
        let linked: HashSet<&str> = (self.chats.metas.iter().flat_map(|meta| meta.sessions()))
            .chain(self.chats.open().filter(|chat| !chat.items.is_empty()).flat_map(|chat| chat.sessions()))
            .collect();
        let mut seen = HashSet::new();
        let mut entries = Vec::new();
        let open = self.chats.open().filter(|chat| !chat.items.is_empty()).map(|chat| &chat.meta);
        for meta in open.chain(&self.chats.metas) {
            if seen.insert(meta.id.as_str()) {
                let title = if meta.title.is_empty() { "Untitled".into() } else { meta.title.clone() };
                let (id, kind) = (meta.id.clone(), meta.choice.provider.kind());
                let (cwd, modified) = (meta.project().to_owned(), meta.modified);
                let live = self.chats.get(&id).is_some_and(|chat| chat.state() != State::Idle);
                entries.push(Entry { id, kind, title, cwd, modified, live, pinned: false });
            }
        }
        let active = |id: &str| self.agents.get(id).is_some_and(|agent| agent.is_active());
        // Work in copies belongs to conversations that are listed above, or were deleted.
        let copies = super::work::copies_dir();
        for session in self.library.sessions.iter().filter(|session| !session.cwd.starts_with(&copies)) {
            if !linked.contains(session.id.as_str()) && seen.insert(&session.id) {
                let (id, title, cwd) = (session.id.clone(), session.title.clone(), session.cwd.clone());
                let live = active(&id);
                entries.push(Entry {
                    id,
                    kind: session.kind,
                    title,
                    cwd,
                    modified: session.modified,
                    live,
                    pinned: false,
                });
            }
        }
        // New sessions in other windows, before they are saved anywhere.
        for agent in self.agents.sessions().filter(|agent| agent.is_active() && !agent.info.cwd.starts_with(&copies)) {
            let info = &agent.info;
            if !linked.contains(info.id.as_str()) && seen.insert(&info.id) {
                let (id, title, cwd) = (info.id.clone(), info.title.clone(), info.cwd.clone());
                entries.push(Entry {
                    id,
                    kind: info.kind,
                    title,
                    cwd,
                    modified: agent.since,
                    live: true,
                    pinned: false,
                });
            }
        }
        entries
    }

    /// The user's name for it, else its own.
    pub(super) fn title_of(&self, id: &str) -> String {
        let given = self.organizer.session(id).and_then(|marks| marks.name.clone());
        let chat = || self.chats.get(id).map(|chat| chat.meta.title.clone()).filter(|title| !title.is_empty());
        let saved = || Some(self.chats.metas.iter().find(|meta| meta.id == id)?.title.clone());
        let session = || Some(self.library.sessions.iter().find(|session| session.id == id)?.title.clone());
        let live = || Some(self.agents.get(id)?.info.title.clone());
        let title = given.or_else(chat).or_else(saved).or_else(session).or_else(live);
        title.unwrap_or_else(|| "New conversation".into())
    }

    pub(super) fn cards(&self) -> Vec<Card> {
        const RECENT: usize = 8;
        let statuses = self.statuses();
        let mut quiet = Vec::new();
        let mut cards = Vec::new();
        for section in &self.lists.sections {
            for entry in &section.entries {
                let badge = statuses.badge(&entry.id);
                if matches!(badge, Badge::None | Badge::Open) {
                    quiet.push((section, entry, badge));
                } else {
                    cards.push((section, entry, badge));
                }
            }
        }
        quiet.sort_by_key(|(_, entry, badge)| (*badge == Badge::None, std::cmp::Reverse(entry.modified)));
        let cards = cards.into_iter().chain(quiet.into_iter().take(RECENT));
        let cards = cards.map(|(section, entry, badge)| Card {
            id: entry.id.clone(),
            kind: entry.kind,
            title: entry.title.clone(),
            project: section.name.clone(),
            badge,
            activity: statuses.activity(&entry.id),
            elapsed: statuses.elapsed(&entry.id),
            modified: entry.modified,
            helpers: statuses.helpers(&entry.id),
            elsewhere: self.chats.get(&entry.id).is_none() && self.agents.get(&entry.id).is_some(),
        });
        cards.collect()
    }

    // ---- the command palette ----

    pub(super) fn main_items(&self) -> Vec<Item> {
        let folder = self.current_folder();
        let here = paths::short_name(&folder);
        let shell = self.settings.default_shell;
        let mut items = vec![
            Item::new("New conversation", format!("in {here}"), Action::NewChat(None)).hint("Ctrl+N"),
            Item::new("New conversation in another folder…", "", Action::NewChatElsewhere),
        ];
        for kind in &self.library.kinds {
            let launch = Launch::new(*kind, &folder);
            let item = Item::new(
                format!("Open {}", kind.label()),
                format!("in {here}"),
                Action::OpenTerminal(launch, Place::Tab),
            );
            items.push(if *kind == shell { item.hint("Ctrl+Shift+T") } else { item }.kind(*kind));
        }
        let title = format!("Open {} in another folder…", shell.label());
        items.push(Item::new(title, "", Action::ChooseFolder(shell)).kind(shell));
        items.extend([
            Item::new("Office", "See your agents at work", Action::ShowPage(Some(Page::Office))).hint("Ctrl+Shift+F"),
            Item::new("Overview", "Who is working, and who needs you", Action::ShowPage(Some(Page::Board)))
                .hint("Ctrl+Shift+O"),
            Item::new("Models", "Plans, downloads and local models", Action::ShowPage(Some(Page::Models))),
            Item::new("Files", format!("in {here}"), Action::ShowFiles).hint("Ctrl+Shift+E"),
            Item::new("Tools", "Prompts, skills, MCP servers, agent definitions", Action::ShowPage(Some(Page::Tools))),
            Item::new("Scheduled tasks", "Work that starts by itself", Action::ShowTasks),
            Item::new("Settings", "", Action::ShowPage(Some(Page::Settings))),
        ]);

        let space = &self.spaces[self.space];
        for (index, tab) in space.tabs.iter().enumerate().filter(|(index, _)| *index != space.active) {
            let pane = &self.panes[&tab.focus];
            items.push(
                Item::new(format!("Go to {}", self.pane_title(pane)), "", Action::SelectTab(index)).kind(pane.kind()),
            );
        }
        for (index, space) in self.spaces.iter().enumerate().filter(|(index, _)| *index != self.space) {
            items.push(Item::new(format!("Workspace {}", space.name), "", Action::SelectSpace(index)));
        }
        let other = if self.theme.dark { "Use light theme" } else { "Use dark theme" };
        let notifications =
            if self.settings.notifications { "Turn notifications off" } else { "Turn notifications on" };
        let sidebar = if self.settings.sidebar_open { "Hide the list" } else { "Show the list" };
        let activity = if self.settings.activity_open { "Hide activity" } else { "Show activity" };
        items.extend([
            Item::new("Split right", "with a terminal", Action::Split(Axis::Row)).hint("Alt+Shift+Plus"),
            Item::new("Split down", "with a terminal", Action::Split(Axis::Column)).hint("Alt+Shift+Minus"),
            Item::new("Close pane", "", Action::CloseFocusedPane).hint("Ctrl+Shift+W"),
            Item::new(other, "", Action::ToggleTheme),
            Item::new(sidebar, "", Action::ToggleSidebar).hint("Ctrl+Shift+B"),
            Item::new(activity, "", Action::ToggleActivity).hint("Ctrl+Shift+A"),
            Item::new(notifications, "", Action::ToggleNotifications),
            Item::new("Larger text", "", Action::FontSize(Some(1.0))).hint("Ctrl+Plus"),
            Item::new("Smaller text", "", Action::FontSize(Some(-1.0))).hint("Ctrl+Minus"),
            Item::new("Reset text size", "", Action::FontSize(None)).hint("Ctrl+0"),
        ]);
        for section in &self.lists.sections {
            for entry in &section.entries {
                let action = Action::OpenSession(entry.id.clone(), Place::Tab);
                items.push(Item::new(&entry.title, &section.name, action).hint(age(entry.modified)).kind(entry.kind));
            }
        }
        for entry in &self.lists.archive {
            let action = Action::OpenSession(entry.id.clone(), Place::Tab);
            items.push(Item::new(&entry.title, "in the archive", action).hint(age(entry.modified)).kind(entry.kind));
        }
        items
    }

    pub(super) fn folder_items(&self, kind: Kind) -> Vec<Item> {
        let place = self.palette_place;
        let browse = Item::new("Browse…", "Pick any folder", Action::BrowseFolder(kind, place));
        let folders = self.lists.folders.iter().map(|folder| {
            let detail = folder.parent().map(|parent| parent.display().to_string()).unwrap_or_default();
            let action = Action::OpenTerminal(Launch::new(kind, folder), place);
            Item::new(paths::short_name(folder), detail, action).kind(kind)
        });
        std::iter::once(browse).chain(folders).collect()
    }
}
