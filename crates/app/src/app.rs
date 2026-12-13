use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::sync::mpsc;
use std::time::{Duration, Instant, SystemTime};

use egui::{
    Align, Align2, CentralPanel, Color32, Context, CursorIcon, FontId, Frame, Id, Key, KeyboardShortcut, Layout,
    Modifiers, Panel, Rect, RichText, Sense, Stroke, StrokeKind, Ui, UserAttentionType, ViewportCommand, pos2, vec2,
};
use llmdesk_core::agents::{Agent, AgentId, Agents, Change, Event, Status};
use llmdesk_core::launch::{Kind, Launch};
use llmdesk_core::store::{Axis, Node, Settings, Store, Theme as ThemeChoice, Workspace};
use llmdesk_core::watch::Watcher;
use llmdesk_core::{claude, paths};

use crate::command::{Item, Outcome, Palette};
use crate::layout::{self, Direction, PaneId};
use crate::library::Library;
use crate::meters::Meters;
use crate::notify::Notifier;
use crate::pane::Pane;
use crate::theme::{self, Motion, Theme};
use crate::{activity, sidebar, tabs, window};

/// Where a new pane goes.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Place {
    Tab,
    Split(Axis),
}

#[derive(Clone, Debug)]
pub enum Action {
    OpenPalette,
    /// Ask for a folder, then start this kind there.
    ChooseFolder(Kind),
    /// The Windows folder dialog.
    BrowseFolder(Kind, Place),
    Open(Launch, Place),
    Resume(String, Place),
    /// The default shell in the current folder, beside or below.
    Split(Axis),
    SelectTab(usize),
    NextTab,
    PreviousTab,
    CloseTab(usize),
    ClosePane(PaneId),
    CloseFocusedPane,
    RestartPane(PaneId),
    Focus(Direction),
    /// Go to the agent's pane, or show it in the activity panel.
    ShowAgent(AgentId),
    RefreshUsage,
    ToggleSidebar,
    ToggleActivity,
    ToggleNotifications,
    ToggleTheme,
    ToggleMotion,
    /// Change in points; `None` resets.
    FontSize(Option<f32>),
    Quit,
}

struct Tab {
    key: u64,
    layout: layout::Layout,
    focus: PaneId,
}

struct Dialog {
    title: String,
    body: String,
    confirm: &'static str,
    danger: bool,
    action: Action,
}

struct Notice {
    text: String,
    until: Instant,
}

pub struct App {
    store: Store,
    settings: Settings,
    motion: Motion,
    theme: &'static Theme,
    library: Library,
    watcher: Watcher,
    agents: Agents,
    /// Picked by hand for the activity panel. Otherwise it follows the focused pane.
    selected: Option<AgentId>,
    meters: Meters,
    notifier: Notifier,
    opened: SystemTime,
    tabs: Vec<Tab>,
    active: usize,
    panes: HashMap<PaneId, Pane>,
    next_id: u64,
    palette: Option<Palette>,
    /// Where a palette choice opens, carried from the first list to the folder list.
    palette_place: Place,
    dialog: Option<Dialog>,
    notice: Option<Notice>,
    /// Applied while drawing the panes, when their positions are known.
    move_focus: Option<Direction>,
    browsing: Option<(mpsc::Receiver<Option<PathBuf>>, Kind, Place)>,
    /// Set when quitting no longer needs a question.
    quit_confirmed: bool,
    caption_painted: Option<Color32>,
    window: (Option<(f32, f32)>, bool),
    had_focus: bool,
    #[cfg(feature = "dev-tools")]
    pub dev: crate::dev::Dev,
}

impl App {
    pub fn new(cc: &eframe::CreationContext<'_>, store: Store, settings: Settings, workspace: Workspace) -> Self {
        let ctx = &cc.egui_ctx;
        theme::install_fonts(ctx);
        // Ctrl with plus and minus changes the terminal text size instead of the whole interface.
        ctx.options_mut(|o| o.zoom_with_keyboard = false);
        let reduced = settings.reduced_motion.unwrap_or_else(window::system_prefers_reduced_motion);
        let theme = Theme::get(settings.theme);
        theme.apply(ctx);

        let wake = ctx.clone();
        let checks = paths::data_dir().join("usage");
        let mut app = Self {
            store,
            motion: Motion { reduced },
            theme,
            library: Library::new(),
            watcher: Watcher::start(checks.clone(), move || wake.request_repaint()),
            agents: Agents::default(),
            selected: None,
            meters: Meters::new(checks),
            notifier: Notifier::default(),
            opened: SystemTime::now(),
            tabs: Vec::new(),
            active: 0,
            panes: HashMap::new(),
            next_id: 1,
            palette: None,
            palette_place: Place::Tab,
            dialog: None,
            notice: None,
            move_focus: None,
            browsing: None,
            quit_confirmed: false,
            caption_painted: None,
            window: (workspace.window, workspace.maximized),
            had_focus: true,
            settings,
            #[cfg(feature = "dev-tools")]
            dev: crate::dev::Dev::default(),
        };
        for tab in &workspace.tabs {
            let layout = tab.map(&mut |launch: &Launch| app.add_pane(launch.clone()));
            let focus = layout::panes(&layout)[0];
            let key = app.new_id();
            app.tabs.push(Tab { key, layout, focus });
        }
        app.active = workspace.active.min(app.tabs.len().saturating_sub(1));
        app.library.refresh(ctx);
        app
    }

    fn new_id(&mut self) -> u64 {
        self.next_id += 1;
        self.next_id
    }

    fn add_pane(&mut self, launch: Launch) -> PaneId {
        let id = self.new_id();
        self.panes.insert(id, Pane::new(launch, self.settings.font_size));
        id
    }

    fn tab(&self) -> Option<&Tab> {
        self.tabs.get(self.active)
    }

    pub fn focused_pane(&mut self) -> Option<&mut Pane> {
        let id = self.tab()?.focus;
        self.panes.get_mut(&id)
    }

    /// Folder for new panes: that of the current pane, else the last one used.
    fn current_folder(&self) -> PathBuf {
        let current = self.tab().and_then(|tab| Some(self.panes.get(&tab.focus)?.launch.cwd.clone()));
        current
            .or_else(|| self.settings.recent_folders.iter().find(|f| f.is_dir()).cloned())
            .unwrap_or_else(paths::home)
    }

    #[cfg(feature = "dev-tools")]
    pub fn start_all_panes(&mut self, ctx: &Context) {
        self.panes.values_mut().for_each(|pane| pane.ensure_started(ctx));
    }

    #[cfg(feature = "dev-tools")]
    pub fn test_notification(&mut self, ctx: &Context) {
        if let Some(id) = self.agents.sessions().next().map(|agent| agent.info.id.clone()) {
            self.notifier.show(ctx, "Test", "Needs you: nothing, this is a test", id);
        }
    }

    #[cfg(feature = "dev-tools")]
    pub fn visible_text(&self) -> String {
        let visible = self.tab().map(|tab| layout::panes(&tab.layout)).unwrap_or_default();
        visible.iter().filter_map(|id| Some(self.panes[id].session()?.screen_text())).collect()
    }

    // ---- actions ----

    pub fn run(&mut self, ctx: &Context, action: Action) {
        match action {
            Action::OpenPalette => {
                self.library.refresh(ctx);
                self.palette_place = Place::Tab;
                self.palette = Some(Palette::new("Search sessions, folders and commands", self.main_items()));
            }
            Action::ChooseFolder(kind) => {
                self.palette = Some(Palette::new("Choose a folder", self.folder_items(kind)));
            }
            Action::BrowseFolder(kind, place) => self.browse(ctx, kind, place),
            Action::Open(launch, place) => self.open(launch, place),
            Action::Resume(id, place) => self.resume(&id, place),
            Action::Split(axis) => {
                let launch = Launch::new(self.settings.default_shell, self.current_folder());
                self.open(launch, Place::Split(axis));
            }
            Action::SelectTab(index) => self.select_tab(index),
            Action::NextTab => self.select_tab((self.active + 1) % self.tabs.len().max(1)),
            Action::PreviousTab => {
                let count = self.tabs.len().max(1);
                self.select_tab((self.active + count - 1) % count);
            }
            Action::CloseTab(index) => {
                if let Some(tab) = self.tabs.get(index) {
                    layout::panes(&tab.layout).into_iter().for_each(|id| self.close_pane(id));
                }
            }
            Action::ClosePane(id) => self.close_pane(id),
            Action::CloseFocusedPane => {
                if let Some(id) = self.tab().map(|tab| tab.focus) {
                    self.close_pane(id);
                }
            }
            Action::RestartPane(id) => {
                if let Some(pane) = self.panes.get_mut(&id) {
                    pane.restart();
                }
            }
            // Needs the panes' positions, so the pane area handles it while drawing.
            Action::Focus(direction) => self.move_focus = Some(direction),
            Action::ShowAgent(id) => self.show_agent(id),
            Action::RefreshUsage => self.meters.refresh(ctx),
            Action::ToggleActivity => self.change_settings(|s| s.activity_open = !s.activity_open),
            Action::ToggleNotifications => self.change_settings(|s| s.notifications = !s.notifications),
            Action::ToggleSidebar => self.change_settings(|s| s.sidebar_open = !s.sidebar_open),
            Action::ToggleTheme => {
                self.change_settings(|s| {
                    s.theme = if s.theme == ThemeChoice::Dark { ThemeChoice::Light } else { ThemeChoice::Dark }
                });
                self.theme = Theme::get(self.settings.theme);
                self.theme.apply(ctx);
            }
            Action::ToggleMotion => {
                self.motion.reduced = !self.motion.reduced;
                let reduced = self.motion.reduced;
                self.change_settings(|s| s.reduced_motion = Some(reduced));
            }
            Action::FontSize(change) => self.change_settings(|s| {
                let size = change.map_or(Settings::default().font_size, |by| s.font_size + by);
                s.font_size = size.clamp(*Settings::FONT_SIZES.start(), *Settings::FONT_SIZES.end());
            }),
            Action::Quit => {
                self.quit_confirmed = true;
                ctx.send_viewport_cmd(ViewportCommand::Close);
            }
        }
    }

    /// Runs an action the user asked for, after a question if it would interrupt an agent.
    fn request(&mut self, ctx: &Context, action: Action) {
        let closing: Vec<PaneId> = match &action {
            Action::ClosePane(id) => vec![*id],
            Action::CloseFocusedPane => self.tab().map(|tab| tab.focus).into_iter().collect(),
            Action::CloseTab(index) => self.tabs.get(*index).map(|tab| layout::panes(&tab.layout)).unwrap_or_default(),
            Action::Quit => self.panes.keys().copied().collect(),
            _ => Vec::new(),
        };
        let agents = closing.iter().filter(|id| self.panes.get(id).is_some_and(Pane::is_working_agent)).count();
        if agents == 0 {
            return self.run(ctx, action);
        }
        // Which pane has focus can change while the question is open.
        let action = match (action, closing.as_slice()) {
            (Action::CloseFocusedPane, [id]) => Action::ClosePane(*id),
            (action, _) => action,
        };
        let quitting = matches!(action, Action::Quit);
        let subject = if agents == 1 { "An agent is".to_owned() } else { format!("{agents} agents are") };
        let kept = if quitting { "You can continue these sessions next time." } else { "You can resume it later." };
        self.dialog = Some(Dialog {
            title: if quitting { "Quit LLMDesk?".into() } else { "Close this session?".into() },
            body: format!("{subject} still running, and closing stops any work in progress. {kept}"),
            confirm: if quitting { "Quit" } else { "Close session" },
            danger: true,
            action,
        });
    }

    fn open(&mut self, launch: Launch, place: Place) {
        self.settings.remember_folder(&launch.cwd);
        self.save_settings();
        let id = self.add_pane(launch);
        match (place, self.tabs.get_mut(self.active)) {
            (Place::Split(axis), Some(tab)) => {
                layout::split(&mut tab.layout, tab.focus, id, axis);
                tab.focus = id;
            }
            _ => {
                let key = self.new_id();
                let at = if self.tabs.is_empty() { 0 } else { self.active + 1 };
                self.tabs.insert(at, Tab { key, layout: Node::Pane(id), focus: id });
                self.active = at;
            }
        }
        self.save_workspace();
    }

    fn resume(&mut self, id: &str, place: Place) {
        // Already open here: go there instead of starting it twice.
        if let Some(pane) = self.pane_of(id) {
            return self.go_to(pane);
        }
        let Some(session) = self.library.sessions.iter().find(|session| session.id == id) else { return };
        if session.kind == Kind::Antigravity && self.agents.get(id).is_some_and(Agent::is_active) {
            return self.notify("Antigravity is still working on this conversation in another window".into());
        }
        if session.kind == Kind::Claude && claude::is_open(id) {
            self.dialog = Some(Dialog {
                title: "This session is open in another window".into(),
                body: "Two windows writing to one conversation would mix it up. You can continue from here in a copy; \
                       the original stays as it is."
                    .into(),
                confirm: "Continue in a copy",
                danger: false,
                action: Action::Open(Launch::fork(&session.id, &session.cwd), place),
            });
            return;
        }
        self.open(Launch::resume(session), place);
    }

    /// The pane that runs this session.
    fn pane_of(&self, session: &str) -> Option<PaneId> {
        self.panes.iter().find(|(_, pane)| pane.launch.session.as_deref() == Some(session)).map(|(id, _)| *id)
    }

    fn go_to(&mut self, pane: PaneId) {
        if let Some(index) = self.tabs.iter().position(|tab| layout::panes(&tab.layout).contains(&pane)) {
            self.tabs[index].focus = pane;
            self.selected = None;
            self.select_tab(index);
        }
    }

    fn show_agent(&mut self, id: AgentId) {
        match self.pane_of(&id) {
            Some(pane) => self.go_to(pane),
            // A subagent, or a session in another window.
            None => {
                self.selected = Some(id);
                if !self.settings.activity_open {
                    self.change_settings(|s| s.activity_open = true);
                }
            }
        }
    }

    /// The agent for the activity panel.
    fn shown_agent(&self) -> Option<&Agent> {
        let picked = self.selected.as_ref().and_then(|id| self.agents.get(id));
        picked.or_else(|| self.agents.get(self.panes.get(&self.tab()?.focus)?.launch.session.as_deref()?))
    }

    fn select_tab(&mut self, index: usize) {
        if index != self.active {
            self.selected = None;
        }
        if index < self.tabs.len() && index != self.active {
            self.active = index;
            self.save_workspace();
        }
    }

    fn close_pane(&mut self, id: PaneId) {
        let Some(index) = self.tabs.iter().position(|tab| layout::panes(&tab.layout).contains(&id)) else { return };
        // Ending a program can take a moment, so it must not hold up the window.
        if let Some(pane) = self.panes.remove(&id) {
            std::thread::spawn(move || drop(pane));
        }
        let tab = &mut self.tabs[index];
        let layout = std::mem::replace(&mut tab.layout, Node::Pane(0));
        match layout::remove(layout, id) {
            Some(rest) => {
                tab.layout = rest;
                if tab.focus == id {
                    tab.focus = layout::panes(&tab.layout)[0];
                }
            }
            None => {
                self.tabs.remove(index);
                if self.active > index || self.active >= self.tabs.len() {
                    self.active = self.active.saturating_sub(1);
                }
            }
        }
        self.save_workspace();
    }

    fn browse(&mut self, ctx: &Context, kind: Kind, place: Place) {
        let (tx, chosen) = mpsc::channel();
        let (start, ctx) = (self.current_folder(), ctx.clone());
        std::thread::spawn(move || {
            let dialog = rfd::FileDialog::new().set_title(format!("Start {} in", kind.label())).set_directory(start);
            let _ = tx.send(dialog.pick_folder());
            ctx.request_repaint();
        });
        self.browsing = Some((chosen, kind, place));
    }

    // ---- saving ----

    fn change_settings(&mut self, change: impl FnOnce(&mut Settings)) {
        change(&mut self.settings);
        self.save_settings();
    }

    fn save_settings(&mut self) {
        let result = self.store.save_settings(&self.settings);
        self.report(result, "Settings could not be saved");
    }

    fn save_workspace(&mut self) {
        self.panes.values_mut().for_each(Pane::follow_session);
        self.watcher.set_open(self.panes.values().filter_map(|pane| pane.launch.session.clone()).collect());
        let launch = |id: &PaneId| self.panes[id].launch.clone();
        let workspace = Workspace {
            tabs: self.tabs.iter().map(|tab| tab.layout.map(&mut |id| launch(id))).collect(),
            active: self.active,
            window: self.window.0,
            maximized: self.window.1,
        };
        let result = self.store.save_workspace(&workspace);
        self.report(result, "The open tabs could not be saved");
    }

    fn report(&mut self, result: std::io::Result<()>, what: &str) {
        if let Err(error) = result {
            self.notify(format!("{what}: {error}"));
        }
    }

    fn notify(&mut self, text: String) {
        self.notice = Some(Notice { text, until: Instant::now() + Duration::from_secs(6) });
    }

    // ---- palette contents ----

    fn main_items(&self) -> Vec<Item> {
        let folder = self.current_folder();
        let here = paths::short_name(&folder);
        let mut items = Vec::new();
        for kind in &self.library.kinds {
            let verb = if kind.is_agent() { "New" } else { "Open" };
            let action = Action::Open(Launch::new(*kind, &folder), Place::Tab);
            items.push(Item::new(format!("{verb} {}", kind.label()), format!("in {here}"), action).kind(*kind));
        }
        for kind in self.library.kinds.iter().filter(|kind| kind.is_agent()) {
            let title = format!("New {} in another folder…", kind.label());
            items.push(Item::new(title, "", Action::ChooseFolder(*kind)).kind(*kind));
        }
        let shell = self.settings.default_shell;
        let title = format!("Open {} in another folder…", shell.label());
        items.push(Item::new(title, "", Action::ChooseFolder(shell)).kind(shell));

        for (index, tab) in self.tabs.iter().enumerate().filter(|(index, _)| *index != self.active) {
            let pane = &self.panes[&tab.focus];
            items.push(
                Item::new(format!("Go to {}", self.title(pane)), "", Action::SelectTab(index)).kind(pane.launch.kind),
            );
        }
        if !self.tabs.is_empty() {
            items.extend([
                Item::new("Split right", "", Action::Split(Axis::Row)).hint("Alt+Shift+Plus"),
                Item::new("Split down", "", Action::Split(Axis::Column)).hint("Alt+Shift+Minus"),
                Item::new("Close pane", "", Action::CloseFocusedPane).hint("Ctrl+Shift+W"),
            ]);
        }
        let other = if self.theme.dark { "Use light theme" } else { "Use dark theme" };
        let motion = if self.motion.reduced { "Turn animations on" } else { "Turn animations off" };
        let sidebar = if self.settings.sidebar_open { "Hide sidebar" } else { "Show sidebar" };
        let activity = if self.settings.activity_open { "Hide activity" } else { "Show activity" };
        let notifications =
            if self.settings.notifications { "Turn notifications off" } else { "Turn notifications on" };
        items.extend([
            Item::new(other, "", Action::ToggleTheme),
            Item::new(sidebar, "", Action::ToggleSidebar).hint("Ctrl+Shift+B"),
            Item::new(activity, "", Action::ToggleActivity).hint("Ctrl+Shift+A"),
            Item::new(notifications, "", Action::ToggleNotifications),
            Item::new(motion, "", Action::ToggleMotion),
            Item::new("Larger text", "", Action::FontSize(Some(1.0))).hint("Ctrl+Plus"),
            Item::new("Smaller text", "", Action::FontSize(Some(-1.0))).hint("Ctrl+Minus"),
            Item::new("Reset text size", "", Action::FontSize(None)).hint("Ctrl+0"),
        ]);
        for session in &self.library.sessions {
            let detail = paths::short_name(&session.cwd);
            let hint = crate::library::age(session.modified);
            let action = Action::Resume(session.id.clone(), Place::Tab);
            items.push(Item::new(&session.title, detail, action).hint(hint).kind(session.kind));
        }
        items
    }

    fn folder_items(&self, kind: Kind) -> Vec<Item> {
        let browse = Item::new("Browse…", "Pick any folder", Action::BrowseFolder(kind, self.palette_place));
        let folders = self.library.folders(&self.settings.recent_folders).into_iter().map(|folder| {
            let detail = folder.parent().map(|p| p.display().to_string()).unwrap_or_default();
            Item::new(paths::short_name(&folder), detail, Action::Open(Launch::new(kind, &folder), self.palette_place))
                .kind(kind)
        });
        std::iter::once(browse).chain(folders).collect()
    }

    // ---- each frame ----

    fn shortcuts(&mut self, ctx: &Context) {
        const CTRL_SHIFT: Modifiers = Modifiers::CTRL.plus(Modifiers::SHIFT);
        const ALT_SHIFT: Modifiers = Modifiers::ALT.plus(Modifiers::SHIFT);
        let split = self.tab().is_some_and(|tab| matches!(tab.layout, Node::Split { .. }));
        let shell = Action::Open(Launch::new(self.settings.default_shell, self.current_folder()), Place::Tab);
        // Alt with arrows stays available to programs until there is a split to move in.
        let arrow = |key, direction| (split, Modifiers::ALT, key, Action::Focus(direction));
        let table = [
            (true, Modifiers::CTRL, Key::K, Action::OpenPalette),
            (true, CTRL_SHIFT, Key::P, Action::OpenPalette),
            (true, CTRL_SHIFT, Key::T, shell),
            (true, CTRL_SHIFT, Key::W, Action::CloseFocusedPane),
            (true, CTRL_SHIFT, Key::Tab, Action::PreviousTab),
            (true, Modifiers::CTRL, Key::Tab, Action::NextTab),
            (true, CTRL_SHIFT, Key::B, Action::ToggleSidebar),
            (true, CTRL_SHIFT, Key::A, Action::ToggleActivity),
            (true, ALT_SHIFT, Key::Plus, Action::Split(Axis::Row)),
            (true, ALT_SHIFT, Key::Equals, Action::Split(Axis::Row)),
            (true, ALT_SHIFT, Key::Minus, Action::Split(Axis::Column)),
            arrow(Key::ArrowLeft, Direction::Left),
            arrow(Key::ArrowRight, Direction::Right),
            arrow(Key::ArrowUp, Direction::Up),
            arrow(Key::ArrowDown, Direction::Down),
            (true, Modifiers::CTRL, Key::Plus, Action::FontSize(Some(1.0))),
            (true, Modifiers::CTRL, Key::Equals, Action::FontSize(Some(1.0))),
            (true, Modifiers::CTRL, Key::Minus, Action::FontSize(Some(-1.0))),
            (true, Modifiers::CTRL, Key::Num0, Action::FontSize(None)),
        ];
        for (enabled, modifiers, key, action) in table {
            if enabled && ctx.input_mut(|i| i.consume_shortcut(&KeyboardShortcut::new(modifiers, key))) {
                self.request(ctx, action);
            }
        }
    }

    /// Applies what the watcher saw. Returns status changes that may deserve the user's attention.
    fn follow_agents(&mut self) -> Vec<Change> {
        let mut changes = Vec::new();
        let mut arrived = false;
        for event in self.watcher.events() {
            if let Event::Seen(info) = &event
                && info.parent.is_none()
                && self.agents.get(&info.id).is_none()
            {
                arrived = true;
                let taken = self.panes.values().any(|pane| pane.launch.session.as_ref() == Some(&info.id));
                let _ = taken || self.panes.values_mut().any(|pane| pane.adopt(info));
            }
            changes.extend(self.agents.apply(event));
        }
        if arrived {
            // Also covers Claude after /clear or /resume, which continue under another id.
            self.save_workspace();
        }
        changes
    }

    /// Tells the user when an agent in one of the panes needs them or is done. Sessions in other
    /// windows only show in the sidebar, because the user may well be looking at them.
    fn announce(&mut self, ctx: &Context, change: &Change, focused: bool, visible: &[PaneId]) {
        /// Short answers come while the user is still around.
        const LONG: Duration = Duration::from_secs(10);
        let Some((pane, agent)) = self.pane_of(&change.id).zip(self.agents.get(&change.id)) else { return };
        let what = match &change.to {
            Status::Waiting(_) => agent.activity(),
            Status::Idle if change.from == Status::Working && change.after >= LONG => "Finished".to_owned(),
            _ => return,
        };
        // What happened before LLMDesk started is not news.
        if agent.since < self.opened || (focused && visible.contains(&pane)) {
            return;
        }
        let title = agent.info.title.clone();
        if let Some(pane) = self.panes.get_mut(&pane) {
            pane.attention = true;
        }
        if !focused {
            ctx.send_viewport_cmd(ViewportCommand::RequestUserAttention(UserAttentionType::Informational));
            if self.settings.notifications {
                self.notifier.show(ctx, &title, &what, change.id.clone());
            }
        }
    }

    /// Bells, ended programs and finished background work.
    fn poll(&mut self, ctx: &Context) {
        self.library.poll();
        if let Some((chosen, kind, place)) = &self.browsing
            && let Ok(folder) = chosen.try_recv()
        {
            let (kind, place) = (*kind, *place);
            self.browsing = None;
            if let Some(folder) = folder {
                self.open(Launch::new(kind, folder), place);
            }
        }

        let focused = ctx.input(|i| i.focused);
        if focused && !self.had_focus {
            self.library.refresh(ctx);
            self.notifier.hide();
        }
        self.had_focus = focused;

        let visible = self.tab().map(|tab| layout::panes(&tab.layout)).unwrap_or_default();
        for change in self.follow_agents() {
            self.announce(ctx, &change, focused, &visible);
        }
        if let Some(id) = self.notifier.clicked() {
            ctx.send_viewport_cmd(ViewportCommand::Minimized(false));
            ctx.send_viewport_cmd(ViewportCommand::Focus);
            self.show_agent(id);
        }
        self.meters.poll(ctx, focused || self.agents.any_active());
        let panels = self.settings.sidebar_open || self.settings.activity_open;
        if panels && self.agents.any_active() {
            // Keeps the clocks in the panels running.
            ctx.request_repaint_after(Duration::from_secs(1));
        }

        let mut finished = Vec::new();
        for (id, pane) in &mut self.panes {
            let seen = focused && visible.contains(id);
            if pane.session().is_some_and(|session| session.take_bell()) && !seen {
                pane.attention = true;
                if !focused && pane.launch.kind.is_agent() {
                    ctx.send_viewport_cmd(ViewportCommand::RequestUserAttention(UserAttentionType::Informational));
                }
            }
            if seen {
                pane.attention = false;
            }
            if pane.should_close() {
                finished.push(*id);
            }
        }
        finished.into_iter().for_each(|id| self.close_pane(id));

        let (size, maximized, closing, dropped) = ctx.input(|i| {
            let viewport = i.viewport();
            let size = viewport.inner_rect.map(|r| (r.width(), r.height()));
            let dropped: Vec<PathBuf> = i.raw.dropped_files.iter().map(|f| f.path().to_owned()).collect();
            (size, viewport.maximized.unwrap_or(false), viewport.close_requested(), dropped)
        });
        // Keep the normal size while maximised, to return to it later.
        self.window = (if maximized { self.window.0 } else { size.or(self.window.0) }, maximized);
        if let Some(session) = self.focused_pane().and_then(|pane| pane.session()).filter(|_| !dropped.is_empty()) {
            session.paste(&dropped.iter().map(|path| quoted(path)).collect::<Vec<_>>().join(" "));
        }
        if closing && !self.quit_confirmed {
            self.request(ctx, Action::Quit);
            if self.dialog.is_some() {
                ctx.send_viewport_cmd(ViewportCommand::CancelClose);
            }
        }
    }

    fn pane_area(&mut self, ui: &mut Ui) -> Vec<Action> {
        let mut actions = Vec::new();
        let area = ui.available_rect_before_wrap();
        if self.tabs.is_empty() {
            return self.welcome(ui);
        }
        // Keys typed into the palette or a dialog must not reach a terminal.
        let covered = self.palette.is_some() || self.dialog.is_some();
        let tab = &mut self.tabs[self.active];
        let arrangement = layout::arrange(&tab.layout, area);

        if let Some(direction) = self.move_focus.take() {
            tab.focus = layout::neighbour(&arrangement.panes, tab.focus, direction).unwrap_or(tab.focus);
        }

        for divider in &arrangement.dividers {
            let response = ui.interact(divider.rect, Id::unique((tab.key, &divider.path)), Sense::drag());
            let icon =
                if divider.axis == Axis::Row { CursorIcon::ResizeHorizontal } else { CursorIcon::ResizeVertical };
            let response = response.on_hover_and_drag_cursor(icon);
            if let Some(pointer) = response.interact_pointer_pos().filter(|_| response.dragged()) {
                layout::set_ratio(&mut tab.layout, &divider.path, divider.ratio_at(pointer));
                ui.ctx().request_repaint();
            }
            let lit = self.motion.toggle(ui.ctx(), response.id.with("lit"), response.hovered() || response.dragged());
            if lit > 0.0 {
                let line = divider.rect.shrink(2.0);
                ui.painter().rect_filled(line, 1.0, self.theme.accent.gamma_multiply(lit));
            }
        }

        let split = arrangement.panes.len() > 1;
        for (id, rect) in arrangement.panes {
            let pane = self.panes.get_mut(&id).expect("every pane in a layout exists");
            pane.ensure_started(ui.ctx());
            let focused = tab.focus == id;
            let mut ui = ui.new_child(egui::UiBuilder::new().id_salt(id).max_rect(rect));
            ui.painter().rect_filled(rect, 6.0, self.theme.terminal.background);

            let ended = pane.has_ended();
            let note_height = if ended { 44.0 } else { 0.0 };
            let inner = rect.shrink2(vec2(10.0, 8.0)).with_max_y(rect.bottom() - 8.0 - note_height);
            let font_size = self.settings.font_size;
            let (view, session) = pane.view_and_session();
            if let Some(session) = session {
                view.set_style(font_size, self.theme.terminal, session);
                let mut content = ui.new_child(egui::UiBuilder::new().id_salt("terminal").max_rect(inner));
                let response = view.show(&mut content, session);
                if response.is_pointer_button_down_on() && !covered {
                    tab.focus = id;
                    self.selected = None;
                }
                if focused && !covered && !ended && !response.has_focus() {
                    response.request_focus();
                } else if covered || (!focused && response.has_focus()) {
                    response.surrender_focus();
                }
            }
            if ended || pane.error().is_some() {
                let enter = focused && !covered && ui.input_mut(|i| i.consume_key(Modifiers::NONE, Key::Enter));
                if ended_note(&mut ui, rect, pane, self.theme, enter, id, &mut actions) {
                    tab.focus = id;
                }
            }
            if split {
                // A thin frame marks where typing goes.
                let strength = self.motion.toggle(ui.ctx(), Id::unique(("focus", id)), focused);
                let stroke = Stroke::new(1.0, self.theme.accent.gamma_multiply(0.75 * strength));
                ui.painter().rect_stroke(rect, 6.0, stroke, StrokeKind::Inside);
            }
        }
        actions
    }

    fn welcome(&mut self, ui: &mut Ui) -> Vec<Action> {
        let mut actions = Vec::new();
        let folder = self.current_folder();
        let area = ui.available_rect_before_wrap();
        let height = 56.0 * self.library.kinds.len() as f32 + 70.0;
        let column = Rect::from_center_size(area.center(), vec2(area.width().min(420.0), height.min(area.height())));
        let mut ui = ui.new_child(egui::UiBuilder::new().max_rect(column));
        ui.label(RichText::new("Start a session").size(20.0));
        let place = RichText::new(format!("in {}", folder.display())).size(13.0).color(self.theme.dim);
        ui.add(egui::Label::new(place).truncate());
        ui.add_space(12.0);
        ui.spacing_mut().item_spacing.y = 6.0;
        for kind in &self.library.kinds {
            let (rect, response) = ui.allocate_exact_size(vec2(ui.available_width(), 46.0), Sense::click());
            let hover = self.motion.toggle(ui.ctx(), response.id, response.hovered());
            let painter = ui.painter();
            painter.rect_filled(rect, 9.0, self.theme.highlight(0.45 + 0.5 * hover));
            painter.circle_filled(pos2(rect.left() + 22.0, rect.center().y), 5.0, self.theme.kind(*kind));
            let text = pos2(rect.left() + 42.0, rect.center().y);
            painter.text(text, Align2::LEFT_CENTER, kind.label(), FontId::proportional(15.0), self.theme.text);
            if response.clicked() {
                actions.push(Action::Open(Launch::new(*kind, &folder), Place::Tab));
            }
        }
        actions
    }

    fn status_bar(&self, ui: &mut Ui) {
        ui.horizontal_centered(|ui| {
            ui.add_space(6.0);
            let text = |text: String, color| RichText::new(text).size(12.0).color(color);
            if let Some(pane) = self.tab().and_then(|tab| self.panes.get(&tab.focus)) {
                ui.label(text(pane.launch.kind.label().into(), self.theme.kind(pane.launch.kind)));
                ui.label(text(pane.launch.cwd.display().to_string(), self.theme.dim));
            }
            ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                ui.add_space(6.0);
                let count = |wanted: fn(&Status) -> bool| self.agents.sessions().filter(|a| wanted(&a.status)).count();
                let working = count(|status| *status == Status::Working);
                let waiting = count(|status| matches!(status, Status::Waiting(_)));
                if waiting > 0 {
                    let verb = if waiting == 1 { "needs" } else { "need" };
                    ui.label(text(format!("{waiting} {verb} you"), self.theme.accent));
                }
                if working > 0 {
                    ui.label(text(format!("{working} working"), self.theme.dim));
                }
                let notice = self.notice.as_ref().filter(|notice| notice.until > Instant::now());
                if let Some(notice) = notice {
                    ui.label(text(notice.text.clone(), self.theme.danger));
                    ui.ctx().request_repaint_after(notice.until - Instant::now());
                } else if !self.store.is_primary() {
                    ui.label(text("Second window: these tabs are not saved".into(), self.theme.dim));
                }
            });
        });
    }

    fn overlays(&mut self, ctx: &Context) {
        if let Some(palette) = &mut self.palette {
            match palette.show(ctx, self.theme, self.motion) {
                Outcome::Open => {}
                Outcome::Dismissed => self.palette = None,
                Outcome::Chosen { action, split } => {
                    self.palette = None;
                    if split && !self.tabs.is_empty() {
                        self.palette_place = Place::Split(Axis::Row);
                    }
                    let place = self.palette_place;
                    let action = match action {
                        Action::Open(launch, _) => Action::Open(launch, place),
                        Action::Resume(id, _) => Action::Resume(id, place),
                        Action::BrowseFolder(kind, _) => Action::BrowseFolder(kind, place),
                        other => other,
                    };
                    self.request(ctx, action);
                }
            }
        }
        if let Some(dialog) = &self.dialog {
            let (mut confirmed, mut cancelled) = (false, false);
            let frame = Frame::popup(&ctx.global_style()).inner_margin(22).corner_radius(12);
            let modal = egui::Modal::new(Id::unique("question")).frame(frame).show(ctx, |ui| {
                ui.set_width(380.0);
                ui.label(RichText::new(&dialog.title).size(17.0));
                ui.add_space(2.0);
                ui.label(RichText::new(&dialog.body).color(self.theme.dim));
                ui.add_space(10.0);
                ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                    let color = if dialog.danger { self.theme.danger } else { self.theme.accent };
                    let confirm = ui.button(RichText::new(dialog.confirm).color(color));
                    let cancel = ui.button("Cancel");
                    // Enter takes the safe choice, unless Tab moved elsewhere.
                    if ui.memory(|m| m.focused().is_none()) {
                        if dialog.danger { &cancel } else { &confirm }.request_focus();
                    }
                    confirmed = confirm.clicked();
                    cancelled = cancel.clicked();
                });
            });
            if confirmed {
                let action = self.dialog.take().expect("checked above").action;
                self.run(ctx, action);
            } else if cancelled || modal.should_close() {
                self.dialog = None;
            }
        }
    }
}

impl eframe::App for App {
    fn logic(&mut self, ctx: &Context, _frame: &mut eframe::Frame) {
        // Also runs while minimised, so bells and ended programs are noticed.
        self.poll(ctx);
    }

    fn ui(&mut self, ui: &mut Ui, frame: &mut eframe::Frame) {
        let ctx = ui.ctx().clone();
        if self.caption_painted != Some(self.theme.chrome) {
            window::set_caption_color(frame, self.theme.chrome);
            self.caption_painted = Some(self.theme.chrome);
        }
        if self.dialog.is_none() && self.palette.is_none() {
            self.shortcuts(&ctx);
        }

        let mut actions = Vec::new();
        let chrome = Frame::new().fill(self.theme.chrome);
        Panel::top("tabs").frame(chrome).show_separator_line(false).show(ui, |ui| {
            let infos: Vec<_> = self.tabs.iter().map(|tab| self.tab_info(tab)).collect();
            actions.extend(tabs::show(ui, &infos, self.active, self.theme, self.motion));
        });
        Panel::bottom("status").frame(chrome).show_separator_line(false).exact_size(24.0).show(ui, |ui| {
            self.status_bar(ui);
        });
        let open = self.motion.toggle(&ctx, Id::unique("sidebar-open"), self.settings.sidebar_open);
        if open > 0.0 {
            const WIDTH: f32 = 250.0;
            let width = (WIDTH * open).round().max(1.0);
            Panel::left("sessions").frame(chrome).show_separator_line(false).resizable(false).exact_size(width).show(
                ui,
                |ui| {
                    // Slides out at full width instead of squeezing its text.
                    let visible = ui.max_rect();
                    let full = Rect::from_min_max(pos2(visible.right() - WIDTH, visible.top()), visible.max);
                    let mut ui = ui.new_child(egui::UiBuilder::new().max_rect(full));
                    ui.set_clip_rect(visible);
                    let content = sidebar::Content {
                        library: &self.library,
                        agents: &self.agents,
                        meters: &self.meters,
                        selected: self.shown_agent().map(|agent| agent.info.id.as_str()),
                    };
                    actions.extend(sidebar::show(&mut ui, &content, self.theme, self.motion));
                },
            );
        }
        let activity = self.motion.toggle(&ctx, Id::unique("activity-open"), self.settings.activity_open);
        if activity > 0.0 {
            const WIDTH: f32 = 300.0;
            let width = (WIDTH * activity).round().max(1.0);
            Panel::right("activity").frame(chrome).show_separator_line(false).resizable(false).exact_size(width).show(
                ui,
                |ui| {
                    let visible = ui.max_rect();
                    let full = Rect::from_min_size(visible.min, vec2(WIDTH, visible.height()));
                    let mut ui = ui.new_child(egui::UiBuilder::new().max_rect(full));
                    ui.set_clip_rect(visible);
                    let shown = self.shown_agent();
                    let here = shown.is_some_and(|agent| self.pane_of(&agent.info.id).is_some());
                    actions.extend(activity::show(&mut ui, &self.agents, shown, here, self.theme, self.motion));
                },
            );
        }
        let side = |open: f32| if open > 0.0 { 2 } else { 6 };
        let margin = egui::Margin { left: side(open), right: side(activity), top: 0, bottom: 0 };
        CentralPanel::default().frame(chrome.inner_margin(margin)).show(ui, |ui| actions.extend(self.pane_area(ui)));

        self.overlays(&ctx);
        for action in actions {
            self.request(&ctx, action);
            ctx.request_repaint();
        }
        #[cfg(feature = "dev-tools")]
        crate::dev::after_frame(self, &ctx, frame);
    }

    #[cfg(feature = "dev-tools")]
    fn raw_input_hook(&mut self, ctx: &Context, input: &mut egui::RawInput) {
        self.dev.inject(ctx, input);
    }

    fn on_exit(&mut self, _gl: Option<&eframe::glow::Context>) {
        self.save_workspace();
    }
}

impl App {
    /// What the agent calls its work, else the saved title of its session, else kind and folder.
    fn title(&self, pane: &Pane) -> String {
        let saved = || {
            let id = pane.launch.session.as_deref()?;
            Some(self.library.sessions.iter().find(|session| session.id == id)?.title.clone())
        };
        let live = || Some(self.agents.get(pane.launch.session.as_deref()?)?.info.title.clone());
        pane.own_title().or_else(saved).or_else(live).unwrap_or_else(|| pane.default_title())
    }

    fn tab_info(&self, tab: &Tab) -> tabs::TabInfo {
        let pane = &self.panes[&tab.focus];
        let attention = layout::panes(&tab.layout).iter().any(|id| self.panes[id].attention);
        let ended = pane.has_ended() || pane.error().is_some();
        tabs::TabInfo { key: tab.key, title: self.title(pane), kind: pane.launch.kind, attention, ended }
    }
}

/// Shown when a program ended or could not start. Returns whether it was clicked.
fn ended_note(
    ui: &mut Ui,
    rect: Rect,
    pane: &Pane,
    theme: &Theme,
    enter: bool,
    id: PaneId,
    actions: &mut Vec<Action>,
) -> bool {
    if let Some(error) = pane.error() {
        let area = rect.shrink(16.0).with_max_y(rect.bottom() - 52.0);
        let mut ui = ui.new_child(egui::UiBuilder::new().id_salt("error").max_rect(area));
        ui.label(RichText::new("This session could not start").size(16.0));
        ui.add(egui::Label::new(RichText::new(error).color(theme.dim)).wrap());
    }
    let bar = rect.shrink2(vec2(12.0, 8.0)).with_min_y(rect.bottom() - 44.0);
    let mut ui = ui.new_child(egui::UiBuilder::new().id_salt("ended").max_rect(bar));
    let mut clicked = false;
    ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
        if ui.button("Close").clicked() {
            actions.push(Action::ClosePane(id));
            clicked = true;
        }
        let label = if pane.launch.kind.is_agent() && pane.error().is_none() { "Continue" } else { "Start again" };
        if ui.button(RichText::new(label).color(theme.accent)).clicked() || enter {
            actions.push(Action::RestartPane(id));
            clicked = true;
        }
        ui.with_layout(Layout::left_to_right(Align::Center), |ui| {
            if pane.error().is_none() {
                let text = format!("{} has ended.", pane.launch.kind.label());
                ui.add(egui::Label::new(RichText::new(text).color(theme.dim)).truncate());
            }
        });
    });
    clicked
}

fn quoted(path: &Path) -> String {
    let path = path.display().to_string();
    if path.contains(' ') { format!("\"{path}\"") } else { path }
}
