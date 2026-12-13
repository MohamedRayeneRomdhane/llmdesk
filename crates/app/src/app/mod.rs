//! The state of the app, and everything a user can do with it.

mod files;
mod lists;
mod office;
mod screen;
mod work;

use std::collections::{HashMap, HashSet};
use std::path::{Path, PathBuf};
use std::sync::mpsc;
use std::time::{Duration, Instant, SystemTime};

use egui::{Color32, Context, Key, KeyboardShortcut, Modifiers, Ui, UserAttentionType, ViewportCommand};
use llmdesk_core::agents::{Agent, AgentId, Agents, Change, Event, Status};
use llmdesk_core::chat::{Choice, Message, Provider, State};
use llmdesk_core::copies::Copy;
use llmdesk_core::launch::{Kind, Launch};
use llmdesk_core::organize::{Home, Organizer};
use llmdesk_core::schedule::Task;
use llmdesk_core::skills::{self, Definition};
use llmdesk_core::store::{
    Axis, Node, Prompt as SavedPrompt, Settings, Space as SavedSpace, Store, Theme as ThemeChoice, Workspace,
};
use llmdesk_core::watch::Watcher;
use llmdesk_core::{paths, releases};

use crate::chat::Thumbs;
use crate::chats::{Chats, Moved};
use crate::command::Palette;
use crate::layout::{self, Direction, PaneId};
use crate::library::Library;
use crate::menus::{Places, Selection};
use crate::meters::Meters;
use crate::models::{FileIndex, JobKind, Models};
use crate::models_page::ModelsPage;
use crate::notify::Notifier;
use crate::office_page::OfficePage;
use crate::own_tools::add_prompt;
use crate::pane::{Pane, Terminal};
use crate::sidebar::Sidebar;
use crate::status::Statuses;
use crate::theme::{self, Motion, Theme};
use crate::tools_page::ToolsPage;
use crate::tree::Tree;
use crate::usage_box::UsageBox;
use crate::window;

/// Where a new pane goes.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Place {
    Tab,
    Split(Axis),
}

/// Everything that is not a tab.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Page {
    Board,
    Office,
    Tools,
    Models,
    Settings,
}

/// Things that need a name from the user.
#[derive(Clone, Debug, PartialEq)]
pub enum Naming {
    Session(String),
    /// With its current name.
    Project(Home, String),
    /// A new group, and the session to put there.
    Group(Option<String>),
    /// A workspace, or a new one.
    Space(Option<usize>),
    /// A new file in this folder.
    File(PathBuf),
    /// A text to send again later.
    Prompt(String),
}

#[derive(Clone, Debug, PartialEq)]
pub enum Mark {
    Pinned(bool),
    Archived(bool),
    Home(Option<Home>),
}

#[derive(Clone, Debug)]
pub enum Action {
    OpenPalette,
    /// `None` returns to the tabs.
    ShowPage(Option<Page>),
    /// In this folder, or the current one.
    NewChat(Option<PathBuf>),
    /// Ask for a folder first.
    NewChatElsewhere,
    /// With this local model.
    ChatWith(String),
    /// A conversation, or an earlier session of any provider.
    OpenSession(String, Place),
    /// The same, at the last place where these words were said.
    OpenFound(String, String, Place),
    /// The first message of a conversation, for several assistants or in copies of the project.
    Begin {
        id: String,
        message: Message,
        others: Vec<Choice>,
        separate: bool,
    },
    /// The work in the copy of a conversation comes into the project.
    MergeCopy(String),
    /// After a question. The second one does it.
    RemoveCopy(String),
    RemoveCopyNow(String),
    OpenTerminal(Launch, Place),
    /// The default shell in the current folder.
    NewTerminal,
    /// Ask for a folder, then open this shell there.
    ChooseFolder(Kind),
    /// The Windows folder dialog.
    BrowseFolder(Kind, Place),
    /// The default shell in the current folder, beside or below.
    Split(Axis),
    SelectTab(usize),
    NextTab,
    PreviousTab,
    CloseTab(usize),
    CloseTabs(Vec<usize>),
    /// To another position.
    MoveTab(usize, usize),
    /// To another workspace, or a new one.
    SendTab(usize, Option<usize>),
    ClosePane(PaneId),
    /// Wherever it is open. The file itself stays.
    CloseFile(PathBuf),
    CloseFocusedPane,
    RestartPane(PaneId),
    Focus(Direction),
    SelectSpace(usize),
    CloseSpace(usize),

    Name(Naming),
    Mark(String, Mark),
    PinProject(Home, bool),
    OpenProject(Home, bool),
    /// The first project becomes part of the second.
    Merge(Home, Home),
    Separate(PathBuf),
    RemoveGroup(Home),
    /// After a question. The second one does it.
    DeleteChat(String),
    DeleteChatNow(String),
    DeleteModel(String),
    DeleteModelNow(String),

    AttachFiles(String),
    PickFolder(String),
    Export(String),
    /// A copy of a conversation up to an item, with a text to edit.
    Branch(String, usize, Option<String>),
    /// Continue in a copy, because another window has the original open.
    SendCopy(String, Message),
    /// The files of the current folder, beside the panes.
    ShowFiles,
    /// Switches between conversations and files, or hides what is already shown.
    ShowSide {
        files: bool,
    },
    /// In a pane, or in its own tab.
    OpenFile(PathBuf, bool),
    /// In its own tab, ready to write.
    EditFile(PathBuf),
    /// Something an assistant linked to. It may not be what it claims, or not exist.
    OpenLink(String),
    /// To the message being written.
    Attach(PathBuf),
    /// In Explorer.
    Reveal(PathBuf),
    /// These delete after a question. The second one does it.
    DeleteFile(PathBuf),
    DeleteFileNow(PathBuf),
    DeleteDefinition(Definition),
    DeleteDefinitionNow(Definition),
    RemoveServer(Provider, PathBuf, String),
    RemoveServerNow(Provider, PathBuf, String),
    /// With the program Windows uses for it.
    OpenPath(PathBuf),
    /// Use the same model next time.
    Remember(Choice),
    Notify(String),

    /// Go to the agent's pane, or show it in the activity panel.
    ShowAgent(AgentId),
    /// The second one gets a message about the work of the first, ready to send.
    HandOver(AgentId, AgentId),
    /// Stops the work and closes the tab, after a question. The second one does it.
    SendHome(AgentId),
    SendHomeNow(AgentId),
    RefreshUsage,
    CheckUpdates,
    RunTask(String),
    /// The lists on the Tools page changed.
    SavePrompts,
    SaveTasks,
    ShowTasks,
    /// Files on disk are not what they were.
    FilesChanged,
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

struct Space {
    name: String,
    tabs: Vec<Tab>,
    active: usize,
}

struct Dialog {
    title: String,
    body: String,
    confirm: &'static str,
    danger: bool,
    action: Action,
}

/// A question that is answered with a text.
struct Prompt {
    title: &'static str,
    text: String,
    naming: Naming,
    just_opened: bool,
}

struct Toast {
    text: String,
    until: Instant,
}

/// What an open file dialog is for.
enum Picking {
    Attach(String),
    Folder(String),
    Export(String),
    NewChat,
    Terminal(Kind, Place),
}

pub struct App {
    store: Store,
    settings: Settings,
    organizer: Organizer,
    motion: Motion,
    theme: &'static Theme,
    library: Library,
    watcher: Watcher,
    agents: Agents,
    chats: Chats,
    models: Models,
    files: FileIndex,
    prompts: Vec<SavedPrompt>,
    tasks: Vec<Task>,
    work: work::Work,
    thumbs: Thumbs,
    /// Projects and recent work, as last put together.
    lists: lists::Lists,
    /// Picked by hand for the activity panel. Otherwise it follows the focused pane.
    selected: Option<AgentId>,
    meters: Meters,
    usage_box: UsageBox,
    notifier: Notifier,
    opened: SystemTime,
    page: Option<Page>,
    sidebar: Sidebar,
    models_page: ModelsPage,
    tools_page: ToolsPage,
    office_page: OfficePage,
    /// Messages between agents up to here were shown in the office.
    heard_until: SystemTime,
    tree: Tree,
    /// Never empty, and neither are the tabs of each once the window is open.
    spaces: Vec<Space>,
    space: usize,
    panes: HashMap<PaneId, Pane>,
    next_id: u64,
    palette: Option<Palette>,
    /// It also looks for what was said in conversations.
    palette_deep: bool,
    /// Where a palette choice opens, carried from the first list to the folder list.
    palette_place: Place,
    dialog: Option<Dialog>,
    prompt: Option<Prompt>,
    toast: Option<Toast>,
    /// The pane that had the keyboard in the last frame.
    typing_in: Option<PaneId>,
    /// Applied while drawing the panes, when their positions are known.
    move_focus: Option<Direction>,
    picking: Option<(mpsc::Receiver<Vec<PathBuf>>, Picking)>,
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
        ctx.add_plugin(Selection::default());
        // Ctrl with plus and minus changes the text size instead of the whole interface.
        ctx.options_mut(|o| o.zoom_with_keyboard = false);
        let reduced = settings.reduced_motion.unwrap_or_else(window::system_prefers_reduced_motion);
        let theme = Theme::get(settings.theme);
        theme.apply(ctx);

        let wake = ctx.clone();
        let checks = paths::data_dir().join("usage");
        let mut app = Self {
            organizer: store.organizer(),
            prompts: store.prompts(),
            tasks: store.tasks(),
            work: work::Work::default(),
            store,
            motion: Motion { reduced },
            theme,
            library: Library::new(),
            watcher: Watcher::start(checks.clone(), move || wake.request_repaint()),
            agents: Agents::default(),
            chats: Chats::new(ctx, paths::data_dir().join("chats")),
            models: Models::new(),
            files: FileIndex::default(),
            thumbs: Thumbs::default(),
            lists: lists::Lists::default(),
            selected: None,
            meters: Meters::new(checks),
            usage_box: UsageBox::default(),
            notifier: Notifier::default(),
            opened: SystemTime::now(),
            page: None,
            sidebar: Sidebar::default(),
            models_page: ModelsPage::default(),
            tools_page: ToolsPage::default(),
            office_page: OfficePage::default(),
            heard_until: SystemTime::now(),
            tree: Tree::default(),
            spaces: Vec::new(),
            space: workspace.space,
            panes: HashMap::new(),
            next_id: 1,
            palette: None,
            palette_deep: false,
            palette_place: Place::Tab,
            dialog: None,
            prompt: None,
            toast: None,
            typing_in: None,
            move_focus: None,
            picking: None,
            quit_confirmed: false,
            caption_painted: None,
            window: (workspace.window, workspace.maximized),
            had_focus: true,
            settings,
            #[cfg(feature = "dev-tools")]
            dev: crate::dev::Dev::default(),
        };
        for saved in &workspace.spaces {
            let tabs = saved.tabs.iter().map(|tab| {
                let layout = tab.map(&mut |launch: &Launch| app.add_pane(as_conversation(launch)));
                Tab { key: app.new_id(), focus: layout::panes(&layout)[0], layout }
            });
            let tabs: Vec<Tab> = tabs.collect();
            let active = saved.active.min(tabs.len().saturating_sub(1));
            app.spaces.push(Space { name: saved.name.clone(), tabs, active });
        }
        app.fill_space();
        app.library.refresh(ctx);
        // This may already be the version that was new last time.
        let own = env!("CARGO_PKG_VERSION");
        app.settings.newer_version.take_if(|version| !releases::is_newer(version, own));
        if !app.store.is_primary() {
            app.notify("LLMDesk is already open. The tabs of this second window are not saved.".into());
        }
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

    /// There is always something to write in.
    fn fill_space(&mut self) {
        if self.spaces[self.space].tabs.is_empty() {
            let cwd = self.current_project();
            let pane = self.empty_chat(cwd);
            let tab = Tab { key: self.new_id(), layout: Node::Pane(pane), focus: pane };
            let space = &mut self.spaces[self.space];
            (space.tabs, space.active) = (vec![tab], 0);
        }
    }

    fn empty_chat(&mut self, cwd: PathBuf) -> PaneId {
        let choice = self.settings.choice.clone();
        let kind = choice.provider.kind();
        let id = self.chats.create(cwd.clone(), choice);
        self.add_pane(Launch::chat(&id, kind, &cwd))
    }

    fn tab(&self) -> Option<&Tab> {
        let space = &self.spaces[self.space];
        space.tabs.get(space.active)
    }

    fn focused(&self) -> Option<&Pane> {
        self.panes.get(&self.tab()?.focus)
    }

    pub fn focused_pane(&mut self) -> Option<&mut Pane> {
        let id = self.tab()?.focus;
        self.panes.get_mut(&id)
    }

    /// Panes the user can see now.
    fn visible(&self) -> Vec<PaneId> {
        let tab = self.tab().filter(|_| self.page.is_none());
        tab.map(|tab| layout::panes(&tab.layout)).unwrap_or_default()
    }

    fn statuses(&self) -> Statuses<'_> {
        Statuses { chats: &self.chats, agents: &self.agents }
    }

    /// Folder for new panes: that of the current pane, else the last one used.
    fn current_folder(&self) -> PathBuf {
        let current = self.spaces.get(self.space).and_then(|_| Some(self.focused()?.cwd().to_owned()));
        current
            .or_else(|| self.settings.recent_folders.iter().find(|folder| folder.is_dir()).cloned())
            .unwrap_or_else(paths::home)
    }

    /// The same, but the project itself where the current pane works in a copy of it.
    fn current_project(&self) -> PathBuf {
        let folder = self.current_folder();
        if !folder.starts_with(work::copies_dir()) {
            return folder;
        }
        let metas = self.chats.open().map(|chat| &chat.meta).chain(&self.chats.metas);
        let copies = metas.filter_map(|meta| meta.copy.as_ref());
        copies
            .into_iter()
            .find(|copy| folder.starts_with(&copy.root))
            .map_or_else(paths::home, |copy| copy.origin.clone())
    }

    #[cfg(feature = "dev-tools")]
    pub fn start_all_panes(&mut self, ctx: &Context) {
        self.panes.values_mut().filter_map(Pane::terminal).for_each(|terminal| terminal.ensure_started(ctx));
    }

    #[cfg(feature = "dev-tools")]
    pub fn test_notification(&mut self, ctx: &Context) {
        if let Some(id) = self.agents.sessions().next().map(|agent| agent.info.id.clone()) {
            self.notifier.show(ctx, "Test", "Needs you: nothing, this is a test", Some(id));
        }
    }

    #[cfg(feature = "dev-tools")]
    pub fn visible_text(&self) -> String {
        let text = |id: PaneId| match &self.panes[&id] {
            Pane::Chat(chat) => Some(self.chats.get(&chat.id)?.to_markdown()),
            Pane::Terminal(terminal) => Some(terminal.session()?.screen_text()),
            Pane::File(file) => Some(file.view.path.display().to_string()),
        };
        self.visible().into_iter().filter_map(text).collect()
    }

    // ---- actions ----

    pub fn run(&mut self, ctx: &Context, action: Action) {
        match action {
            Action::OpenPalette => {
                self.library.refresh(ctx);
                // So that the newest messages can be found.
                self.chats.save_all();
                (self.palette_place, self.palette_deep) = (Place::Tab, true);
                self.palette = Some(Palette::new("Search conversations, folders and commands", self.main_items()));
            }
            Action::ShowPage(page) => {
                self.page = page;
                self.tools_page.outdated();
            }
            Action::NewChat(cwd) => self.new_chat(cwd, None),
            Action::NewChatElsewhere => self.pick(ctx, Picking::NewChat),
            Action::ChatWith(model) => {
                let provider = Provider::Local;
                let choice =
                    Choice { provider, model: Some(model), effort: None, tools_context: None, ..self.settings.choice };
                self.new_chat(None, Some(choice));
            }
            Action::OpenSession(id, place) => self.open_session(&id, place),
            Action::OpenFound(id, words, place) => self.open_found(&id, words, place),
            Action::Begin { id, message, others, separate } => self.begin(ctx, &id, message, others, separate),
            Action::MergeCopy(id) => self.merge_copy(ctx, &id),
            Action::RemoveCopy(id) => self.ask_to_remove_copy(&id),
            Action::RemoveCopyNow(id) => self.remove_copy(ctx, &id),
            Action::OpenTerminal(launch, place) => {
                // One session must not run in two places.
                if let Some(id) =
                    launch.session.clone().and_then(|session| self.chats.of_session(&session).map(str::to_owned))
                {
                    self.chats.release(&id);
                }
                self.open(launch, place);
            }
            Action::NewTerminal => {
                let launch = Launch::new(self.settings.default_shell, self.current_folder());
                self.open(launch, Place::Tab);
            }
            Action::ChooseFolder(kind) => {
                self.palette_deep = false;
                self.palette = Some(Palette::new("Choose a folder", self.folder_items(kind)));
            }
            Action::BrowseFolder(kind, place) => self.pick(ctx, Picking::Terminal(kind, place)),
            Action::Split(axis) => {
                let launch = Launch::new(self.settings.default_shell, self.current_folder());
                self.open(launch, Place::Split(axis));
            }
            Action::SelectTab(index) => self.select_tab(index),
            Action::NextTab => {
                let space = &self.spaces[self.space];
                self.select_tab((space.active + 1) % space.tabs.len().max(1));
            }
            Action::PreviousTab => {
                let space = &self.spaces[self.space];
                let count = space.tabs.len().max(1);
                self.select_tab((space.active + count - 1) % count);
            }
            Action::CloseTab(index) => {
                if let Some(tab) = self.spaces[self.space].tabs.get(index) {
                    layout::panes(&tab.layout).into_iter().for_each(|id| self.close_pane(id));
                }
            }
            Action::CloseTabs(indices) => self.panes_in(&indices).into_iter().for_each(|id| self.close_pane(id)),
            Action::MoveTab(from, to) => {
                let space = &mut self.spaces[self.space];
                if from.max(to) < space.tabs.len() {
                    let active = space.tabs.get(space.active).map(|tab| tab.key);
                    let tab = space.tabs.remove(from);
                    space.tabs.insert(to, tab);
                    space.active = space.tabs.iter().position(|tab| Some(tab.key) == active).unwrap_or(0);
                    self.save_workspace();
                }
            }
            Action::SendTab(index, space) => self.send_tab(index, space),
            Action::ClosePane(id) => self.close_pane(id),
            Action::CloseFile(path) => self.file_pane(&path).into_iter().for_each(|id| self.close_pane(id)),
            Action::CloseFocusedPane => {
                if let Some(id) = self.tab().map(|tab| tab.focus) {
                    self.close_pane(id);
                }
            }
            Action::RestartPane(id) => {
                if let Some(terminal) = self.panes.get_mut(&id).and_then(Pane::terminal) {
                    terminal.restart();
                }
            }
            // Needs the panes' positions, so the pane area handles it while drawing.
            Action::Focus(direction) => self.move_focus = Some(direction),
            Action::SelectSpace(index) => self.select_space(index),
            Action::CloseSpace(index) => self.close_space(index),

            Action::Name(naming) => self.ask_name(naming),
            Action::Mark(id, mark) => self.organize(|organizer| {
                organizer.mark(&id, |marks| match mark {
                    Mark::Pinned(pinned) => marks.pinned = pinned,
                    Mark::Archived(archived) => marks.archived = archived,
                    Mark::Home(home) => marks.home = home,
                });
            }),
            Action::PinProject(home, pinned) => {
                self.organize(|organizer| organizer.mark_project(&home, |project| project.pinned = pinned));
            }
            Action::OpenProject(home, open) => {
                self.organize(|organizer| organizer.mark_project(&home, |project| project.open = Some(open)));
            }
            Action::Merge(home, into) => self.organize(|organizer| organizer.merge(&home, &into)),
            Action::Separate(folder) => self.organize(|organizer| organizer.separate(&folder)),
            Action::RemoveGroup(home) => self.organize(|organizer| organizer.remove_group(&home)),
            Action::DeleteChat(id) => {
                let copy = self.copy_of(&id).map_or_else(String::new, |copy| {
                    let branch = &copy.branch;
                    format!(" Its copy of the project goes too. Work that is not merged stays in the branch {branch}.")
                });
                self.dialog = Some(Dialog {
                    title: format!("Delete “{}”?", self.title_of(&id)),
                    body: format!(
                        "LLMDesk forgets this conversation. Files that were changed in it stay as they are, and \
                         Claude Code and Antigravity keep their own records.{copy}"
                    ),
                    confirm: "Delete",
                    danger: true,
                    action: Action::DeleteChatNow(id),
                });
            }
            Action::DeleteChatNow(id) => {
                let (pane, copy, title) = (self.pane_of(&id), self.copy_of(&id), self.title_of(&id));
                self.chats.delete(&id);
                if let Some(copy) = copy {
                    self.drop_copy_of(ctx, copy, title);
                }
                pane.into_iter().for_each(|pane| self.close_pane(pane));
                self.organize(|organizer| organizer.mark(&id, |marks| *marks = Default::default()));
            }
            Action::DeleteModel(name) => {
                self.dialog = Some(Dialog {
                    title: format!("Delete {name}?"),
                    body: "This removes the downloaded model from this computer. You can download it again later."
                        .into(),
                    confirm: "Delete",
                    danger: true,
                    action: Action::DeleteModelNow(name),
                });
            }
            Action::DeleteModelNow(name) => self.models.start(ctx, JobKind::Delete, &name),

            Action::AttachFiles(id) => self.pick(ctx, Picking::Attach(id)),
            Action::PickFolder(id) => self.pick(ctx, Picking::Folder(id)),
            Action::Export(id) => self.pick(ctx, Picking::Export(id)),
            Action::Branch(id, items, text) => {
                let Some(branch) = self.chats.branch(&id, items) else { return };
                self.open_session(&branch, Place::Tab);
                if let (Some(text), Some(chat)) = (text, self.focused_pane().and_then(Pane::chat)) {
                    chat.view.write(text);
                }
            }
            Action::SendCopy(id, message) => {
                let (Some(pane), Some(copy)) = (self.pane_of(&id), self.chats.copy(&id)) else { return };
                if let Some(chat) = self.panes.get_mut(&pane).and_then(Pane::chat) {
                    chat.id.clone_from(&copy);
                }
                self.chats.close(&id);
                if let Some(chat) = self.chats.get_mut(&copy) {
                    chat.send(message);
                }
                self.save_workspace();
            }
            Action::ShowFiles => {
                self.page = None;
                self.change_settings(|s| (s.sidebar_open, s.sidebar_files) = (true, true));
            }
            Action::ShowSide { files } => {
                let shown = self.page.take().is_none() && self.settings.sidebar_files == files;
                self.change_settings(|s| {
                    s.sidebar_open = !(shown && s.sidebar_open);
                    s.sidebar_files = files;
                });
            }
            Action::OpenFile(path, own_tab) => self.open_file(ctx, &path, own_tab),
            Action::EditFile(path) => self.edit_file(&path),
            Action::OpenLink(link) => self.open_link(ctx, &link),
            Action::Attach(path) => self.attach(path),
            Action::Reveal(path) => self.reveal(&path),
            Action::DeleteFile(path) => {
                self.ask_to_delete(&paths::short_name(&path), Action::DeleteFileNow(path.clone()));
            }
            Action::DeleteFileNow(path) => self.delete_file(&path),
            Action::DeleteDefinition(one) => self.ask_to_delete(&one.name, Action::DeleteDefinitionNow(one.clone())),
            Action::DeleteDefinitionNow(one) => {
                if let Err(problem) = skills::delete(&one) {
                    self.notify(problem);
                }
                self.tools_page.outdated();
            }
            Action::RemoveServer(provider, project, name) => {
                self.dialog = Some(Dialog {
                    title: format!("Remove {name}?"),
                    body: format!("{} can no longer use this server. You can add it again.", provider.kind().label()),
                    confirm: "Remove",
                    danger: true,
                    action: Action::RemoveServerNow(provider, project, name),
                });
            }
            Action::RemoveServerNow(provider, project, name) => {
                self.tools_page.remove_server(ctx, provider, &project, name);
            }
            Action::OpenPath(path) => self.open_path(&path),
            Action::Remember(choice) => self.change_settings(|s| s.choice = choice),
            Action::Notify(text) => self.notify(text),

            Action::ShowAgent(id) => self.show_agent(id),
            Action::HandOver(from, to) => self.hand_over(&from, &to),
            Action::SendHome(id) => self.ask_to_send_home(id),
            Action::SendHomeNow(id) => self.send_home(&id),
            Action::RefreshUsage => self.meters.refresh(ctx),
            Action::CheckUpdates => self.look_for_update(ctx, true),
            Action::RunTask(id) => self.run_task(&id),
            Action::SavePrompts => self.save_prompts(),
            Action::SaveTasks => self.save_tasks(),
            Action::ShowTasks => {
                self.page = Some(Page::Tools);
                self.tools_page.show_tasks();
            }
            Action::FilesChanged => self.tree.outdated(),
            Action::ToggleActivity => self.change_settings(|s| s.activity_open = !s.activity_open),
            Action::ToggleNotifications => self.change_settings(|s| s.notifications = !s.notifications),
            Action::ToggleSidebar => self.change_settings(|s| s.sidebar_open = !s.sidebar_open),
            Action::ToggleTheme => {
                let dark = self.settings.theme == ThemeChoice::Dark;
                self.change_settings(|s| s.theme = if dark { ThemeChoice::Light } else { ThemeChoice::Dark });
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
    ///
    /// Conversations go on without their tab, so closing one needs no question.
    fn request(&mut self, ctx: &Context, action: Action) {
        let closing: Vec<PaneId> = match &action {
            Action::ClosePane(id) => vec![*id],
            Action::CloseFile(path) => self.file_pane(path).into_iter().collect(),
            Action::CloseFocusedPane => self.tab().map(|tab| tab.focus).into_iter().collect(),
            Action::CloseTab(index) => self.panes_in(&[*index]),
            Action::CloseTabs(indices) => self.panes_in(indices),
            Action::CloseSpace(index) => {
                let tabs = self.spaces.get(*index).into_iter().flat_map(|space| &space.tabs);
                tabs.flat_map(|tab| layout::panes(&tab.layout)).collect()
            }
            Action::Quit => self.panes.keys().copied().collect(),
            _ => Vec::new(),
        };
        let quitting = matches!(action, Action::Quit);
        let in_terminal = |id: &&PaneId| matches!(self.panes.get(id), Some(Pane::Terminal(t)) if t.is_working_agent());
        let mut agents = closing.iter().filter(in_terminal).count();
        if quitting {
            agents += self.chats.open().filter(|chat| chat.state() != State::Idle).count();
        }
        let unsaved = |id: &PaneId| self.panes.get(id)?.file().filter(|file| file.is_unsaved());
        let unsaved: Vec<String> =
            closing.iter().filter_map(unsaved).map(|file| paths::short_name(&file.path)).collect();
        if agents == 0 && unsaved.is_empty() {
            return self.run(ctx, action);
        }
        // Which pane has focus can change while the question is open.
        let action = match (action, closing.as_slice()) {
            (Action::CloseFocusedPane, [id]) => Action::ClosePane(*id),
            (action, _) => action,
        };
        let lost = match unsaved.as_slice() {
            [] => String::new(),
            [one] => format!("Your changes in {one} are not saved and will be lost."),
            files => format!("Your changes in {} files are not saved and will be lost.", files.len()),
        };
        if agents == 0 {
            let title = if quitting { "Quit without saving?" } else { "Close without saving?" }.into();
            let confirm = if quitting { "Quit" } else { "Close" };
            self.dialog = Some(Dialog { title, body: lost, confirm, danger: true, action });
            return;
        }
        let subject = if agents == 1 { "An agent is".to_owned() } else { format!("{agents} agents are") };
        let kept = if quitting { "You can continue next time." } else { "You can resume it later." };
        self.dialog = Some(Dialog {
            title: if quitting { "Quit LLMDesk?".into() } else { "Close this session?".into() },
            body: format!("{subject} still at work, and closing stops that. {kept} {lost}").trim_end().to_owned(),
            confirm: if quitting { "Quit" } else { "Close" },
            danger: true,
            action,
        });
    }

    fn new_chat(&mut self, cwd: Option<PathBuf>, choice: Option<Choice>) {
        self.page = None;
        let folder = cwd.clone().unwrap_or_else(|| self.current_project());
        // An empty conversation is as good as a new one.
        if let Some(id) = self.empty_in_focus() {
            if let Some(chat) = self.chats.get_mut(&id) {
                chat.meta.cwd.clone_from(&folder);
                if let Some(choice) = choice {
                    chat.meta.choice = choice;
                }
            }
            return;
        }
        let id = self.chats.create(folder.clone(), choice.unwrap_or_else(|| self.settings.choice.clone()));
        let kind = self.chats.get(&id).map_or(Kind::Claude, |chat| chat.meta.choice.provider.kind());
        self.open(Launch::chat(&id, kind, &folder), Place::Tab);
    }

    /// The conversation in focus, if nobody wrote in it yet.
    fn empty_in_focus(&self) -> Option<String> {
        let Some(Pane::Chat(pane)) = self.focused() else { return None };
        self.chats.get(&pane.id).filter(|chat| chat.items.is_empty()).map(|_| pane.id.clone())
    }

    fn open(&mut self, launch: Launch, place: Place) {
        self.page = None;
        // A copy of a project is not a place to begin something else.
        if !launch.cwd.starts_with(work::copies_dir()) {
            self.settings.remember_folder(&launch.cwd);
            self.save_settings();
        }
        let id = self.add_pane(launch);
        let key = self.new_id();
        let space = &mut self.spaces[self.space];
        match (place, space.tabs.get_mut(space.active)) {
            (Place::Split(axis), Some(tab)) => {
                layout::split(&mut tab.layout, tab.focus, id, axis);
                tab.focus = id;
            }
            _ => {
                let at = if space.tabs.is_empty() { 0 } else { space.active + 1 };
                space.tabs.insert(at, Tab { key, layout: Node::Pane(id), focus: id });
                space.active = at;
            }
        }
        self.selected = None;
        self.save_workspace();
    }

    fn open_session(&mut self, id: &str, place: Place) {
        // Already open here: go there instead of showing it twice.
        if let Some(pane) = self.pane_of(id) {
            return self.go_to(pane);
        }
        let id = self.chats.of_session(id).unwrap_or(id).to_owned();
        if let Some(pane) = self.pane_of(&id) {
            return self.go_to(pane);
        }
        let known = self.chats.get(&id).map(|chat| &chat.meta);
        let known = known.or_else(|| self.chats.metas.iter().find(|meta| meta.id == id));
        let (kind, cwd) = match known {
            Some(meta) => (meta.choice.provider.kind(), meta.cwd.clone()),
            None => {
                let Some(session) = self.library.sessions.iter().find(|session| session.id == id) else {
                    return self.notify("This session has no messages yet.".into());
                };
                let busy = self.agents.get(&id).is_some_and(Agent::is_active);
                if session.kind == Kind::Antigravity && busy {
                    return self.notify("Antigravity is still working on this in another window.".into());
                }
                (session.kind, session.cwd.clone())
            }
        };
        // Take the place of an empty conversation.
        if let (Place::Tab, Some(empty)) = (place, self.empty_in_focus()) {
            if let Some(pane) = self.focused_pane() {
                *pane = Pane::new(Launch::chat(&id, kind, &cwd), 14.0);
            }
            self.chats.close(&empty);
            (self.page, self.selected) = (None, None);
            return self.save_workspace();
        }
        self.open(Launch::chat(&id, kind, &cwd), place);
    }

    fn copy_of(&self, id: &str) -> Option<Copy> {
        let open = self.chats.get(id).map(|chat| &chat.meta);
        open.or_else(|| self.chats.metas.iter().find(|meta| meta.id == id))?.copy.clone()
    }

    /// The pane that shows this conversation or session.
    fn pane_of(&self, id: &str) -> Option<PaneId> {
        self.panes.iter().find(|(_, pane)| pane.id() == Some(id)).map(|(id, _)| *id)
    }

    fn go_to(&mut self, pane: PaneId) {
        for (index, space) in self.spaces.iter_mut().enumerate() {
            if let Some(at) = space.tabs.iter().position(|tab| layout::panes(&tab.layout).contains(&pane)) {
                (space.active, space.tabs[at].focus) = (at, pane);
                (self.space, self.page, self.selected) = (index, None, None);
                return self.save_workspace();
            }
        }
    }

    fn show_agent(&mut self, id: AgentId) {
        let conversation = self.chats.of_session(&id).map(str::to_owned);
        let pane = self.pane_of(&id).or_else(|| self.pane_of(conversation.as_deref()?));
        match pane {
            Some(pane) => self.go_to(pane),
            None if conversation.is_some() || self.chats.get(&id).is_some() => {
                self.open_session(&conversation.unwrap_or(id), Place::Tab);
            }
            // A subagent, or a session in another window.
            None => {
                // Beside the conversation it works for, if that is open here.
                let root = office::root(&id);
                let boss = self.pane_of(root).or_else(|| self.pane_of(self.chats.of_session(root)?));
                boss.into_iter().for_each(|pane| self.go_to(pane));
                self.page = None;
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
        // A file beside the conversation has nobody to show.
        let beside = || layout::panes(&self.tab()?.layout).into_iter().find_map(|id| self.panes.get(&id)?.id());
        picked.or_else(|| self.statuses().agent(self.focused()?.id().or_else(beside)?))
    }

    fn select_tab(&mut self, index: usize) {
        self.page = None;
        let space = &mut self.spaces[self.space];
        if index < space.tabs.len() && index != space.active {
            space.active = index;
            self.selected = None;
            self.save_workspace();
        }
    }

    fn panes_in(&self, tabs: &[usize]) -> Vec<PaneId> {
        let tabs = tabs.iter().filter_map(|index| self.spaces[self.space].tabs.get(*index));
        tabs.flat_map(|tab| layout::panes(&tab.layout)).collect()
    }

    fn send_tab(&mut self, index: usize, to: Option<usize>) {
        if index >= self.spaces[self.space].tabs.len() || to.is_some_and(|to| to >= self.spaces.len()) {
            return;
        }
        let to = to.unwrap_or_else(|| {
            let name = format!("Workspace {}", self.spaces.len() + 1);
            self.spaces.push(Space { name, tabs: Vec::new(), active: 0 });
            self.spaces.len() - 1
        });
        let space = &mut self.spaces[self.space];
        let tab = space.tabs.remove(index);
        if space.active > index || space.active >= space.tabs.len() {
            space.active = space.active.saturating_sub(1);
        }
        self.spaces[to].tabs.push(tab);
        self.notify(format!("Moved to {}.", self.spaces[to].name));
        self.fill_space();
        self.save_workspace();
    }

    /// For menus about conversations.
    fn places(&self) -> Places<'_> {
        Places { sections: &self.lists.sections, archive: &self.lists.archive, metas: &self.chats.metas }
    }

    fn select_space(&mut self, index: usize) {
        if index < self.spaces.len() {
            (self.space, self.page, self.selected) = (index, None, None);
            self.fill_space();
            self.save_workspace();
        }
    }

    fn close_space(&mut self, index: usize) {
        if self.spaces.len() < 2 || index >= self.spaces.len() {
            return;
        }
        let panes: Vec<PaneId> = self.spaces[index].tabs.iter().flat_map(|tab| layout::panes(&tab.layout)).collect();
        panes.into_iter().for_each(|pane| self.drop_pane(pane));
        self.spaces.remove(index);
        if self.space >= index {
            self.space = self.space.saturating_sub(1);
        }
        self.fill_space();
        self.save_workspace();
    }

    fn drop_pane(&mut self, id: PaneId) {
        match self.panes.remove(&id) {
            Some(Pane::Chat(pane)) => {
                if self.chats.get(&pane.id).is_some_and(|chat| chat.state() != State::Idle) {
                    self.notify("It goes on working. You find it in the list on the left.".into());
                }
                self.chats.close(&pane.id);
            }
            // Ending a program can take a moment, so it must not hold up the window.
            Some(Pane::Terminal(terminal)) => drop(std::thread::spawn(move || drop(terminal))),
            Some(Pane::File(_)) | None => {}
        }
    }

    fn close_pane(&mut self, id: PaneId) {
        self.drop_pane(id);
        for space in &mut self.spaces {
            let Some(index) = space.tabs.iter().position(|tab| layout::panes(&tab.layout).contains(&id)) else {
                continue;
            };
            let tab = &mut space.tabs[index];
            let layout = std::mem::replace(&mut tab.layout, Node::Pane(0));
            match layout::remove(layout, id) {
                Some(rest) => {
                    tab.layout = rest;
                    if tab.focus == id {
                        tab.focus = layout::panes(&tab.layout)[0];
                    }
                }
                None => {
                    space.tabs.remove(index);
                    if space.active > index || space.active >= space.tabs.len() {
                        space.active = space.active.saturating_sub(1);
                    }
                }
            }
        }
        self.fill_space();
        self.save_workspace();
    }

    fn open_path(&mut self, path: &Path) {
        // Explorer opens files with their usual program, and folders itself.
        if std::process::Command::new("explorer").arg(path).spawn().is_err() {
            self.notify(format!("{} could not be opened.", path.display()));
        }
    }

    // ---- file dialogs ----

    fn pick(&mut self, ctx: &Context, purpose: Picking) {
        let (sender, chosen) = mpsc::channel();
        let (ctx, start) = (ctx.clone(), self.current_folder());
        let dialog = rfd::FileDialog::new().set_directory(start);
        let run: Box<dyn FnOnce() -> Vec<PathBuf> + Send> = match &purpose {
            Picking::Attach(_) => Box::new(move || dialog.set_title("Add files").pick_files().unwrap_or_default()),
            Picking::Export(id) => {
                let name: String =
                    self.title_of(id).chars().filter(|c| !r#"\/:*?"<>|"#.contains(*c)).take(60).collect();
                let dialog = dialog.set_title("Save the conversation").set_file_name(format!("{}.md", name.trim()));
                Box::new(move || dialog.save_file().into_iter().collect())
            }
            Picking::Folder(_) | Picking::NewChat | Picking::Terminal(..) => {
                Box::new(move || dialog.set_title("Choose a folder").pick_folder().into_iter().collect())
            }
        };
        std::thread::spawn(move || {
            let _ = sender.send(run());
            ctx.request_repaint();
        });
        self.picking = Some((chosen, purpose));
    }

    fn picked(&mut self) {
        let Some(chosen) = self.picking.as_ref().and_then(|(chosen, _)| chosen.try_recv().ok()) else { return };
        let Some((_, purpose)) = self.picking.take() else { return };
        let Some(first) = chosen.first().cloned() else { return };
        match purpose {
            Picking::Attach(id) => {
                let pane = self.pane_of(&id).and_then(|pane| self.panes.get_mut(&pane));
                if let Some(chat) = pane.and_then(Pane::chat) {
                    chosen.into_iter().for_each(|file| chat.view.attach(file));
                }
            }
            Picking::Folder(id) => {
                self.settings.remember_folder(&first);
                self.save_settings();
                if let Some(chat) = self.chats.get_mut(&id) {
                    chat.meta.cwd = first;
                }
            }
            Picking::Export(id) => {
                let text = self.chats.get(&id).map(|chat| chat.to_markdown()).unwrap_or_default();
                match std::fs::write(&first, text) {
                    Ok(()) => self.notify(format!("Saved as {}", first.display())),
                    Err(error) => self.notify(format!("The file could not be saved: {error}")),
                }
            }
            Picking::NewChat => self.new_chat(Some(first), None),
            Picking::Terminal(kind, place) => self.open(Launch::new(kind, first), place),
        }
    }

    // ---- names ----

    fn ask_name(&mut self, naming: Naming) {
        let (title, text) = match &naming {
            Naming::Session(id) => ("Rename the conversation", self.title_of(id)),
            Naming::Project(_, name) => ("Rename the project", name.clone()),
            Naming::Group(_) => ("New group", String::new()),
            Naming::Space(None) => ("New workspace", String::new()),
            Naming::Space(Some(index)) => ("Rename the workspace", self.spaces[*index].name.clone()),
            Naming::File(_) => ("New file", String::new()),
            Naming::Prompt(_) => ("Save as a prompt", String::new()),
        };
        self.prompt = Some(Prompt { title, text, naming, just_opened: true });
    }

    fn name(&mut self, naming: Naming, text: &str) {
        let text = text.trim();
        match naming {
            // An empty name brings back the original one.
            Naming::Session(id) => {
                let name = (!text.is_empty()).then(|| text.to_owned());
                self.organize(|organizer| organizer.mark(&id, |marks| marks.name = name));
            }
            Naming::Project(home, _) => self.organize(|organizer| organizer.rename_project(&home, text)),
            _ if text.is_empty() => {}
            Naming::Group(session) => self.organize(|organizer| {
                let home = organizer.add_group(text);
                if let Some(id) = session {
                    organizer.mark(&id, |marks| marks.home = Some(home));
                }
            }),
            Naming::Space(None) => {
                self.spaces.push(Space { name: text.to_owned(), tabs: Vec::new(), active: 0 });
                self.select_space(self.spaces.len() - 1);
            }
            Naming::Space(Some(index)) => {
                if let Some(space) = self.spaces.get_mut(index) {
                    text.clone_into(&mut space.name);
                }
                self.save_workspace();
            }
            Naming::File(folder) => self.create_file(&folder, text),
            Naming::Prompt(prompt) => {
                if skills::valid_name(text).is_empty() {
                    return self.notify("The name needs at least one letter or digit.".into());
                }
                let name = add_prompt(&mut self.prompts, text, &prompt);
                self.save_prompts();
                self.notify(format!("Saved. Type /{name} in any conversation to use it."));
            }
        }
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

    fn organize(&mut self, change: impl FnOnce(&mut Organizer)) {
        change(&mut self.organizer);
        self.lists.outdated();
        let result = self.store.save_organizer(&self.organizer);
        self.report(result, "The order of your projects could not be saved");
    }

    fn save_workspace(&mut self) {
        self.panes.values_mut().filter_map(Pane::terminal).for_each(|terminal| terminal.follow_session());
        let mut open: Vec<AgentId> = self.panes.values().filter_map(|pane| pane.id().map(str::to_owned)).collect();
        open.extend(self.chats.open().flat_map(|chat| chat.sessions().map(str::to_owned)));
        self.watcher.set_open(open);
        let spaces = self.spaces.iter().map(|space| SavedSpace {
            name: space.name.clone(),
            tabs: space.tabs.iter().map(|tab| tab.layout.map(&mut |id| self.panes[id].launch())).collect(),
            active: space.active,
        });
        let mut workspace = Workspace::new(spaces.collect(), self.space);
        (workspace.window, workspace.maximized) = self.window;
        let result = self.store.save_workspace(&workspace);
        self.report(result, "The open tabs could not be saved");
    }

    fn report(&mut self, result: std::io::Result<()>, what: &str) {
        if let Err(error) = result {
            self.notify(format!("{what}: {error}"));
        }
    }

    fn notify(&mut self, text: String) {
        // Long enough to read it.
        let time = Duration::from_secs(4) + Duration::from_millis(45) * text.chars().count().min(200) as u32;
        self.toast = Some(Toast { text, until: Instant::now() + time });
    }

    // ---- what happens by itself ----

    fn shortcuts(&mut self, ctx: &Context) {
        const CTRL_SHIFT: Modifiers = Modifiers::CTRL.plus(Modifiers::SHIFT);
        const ALT_SHIFT: Modifiers = Modifiers::ALT.plus(Modifiers::SHIFT);
        // Escape closes an open menu first.
        let menu = egui::Popup::is_any_open(ctx);
        let split = self.tab().is_some_and(|tab| matches!(tab.layout, Node::Split { .. }));
        let shell = Action::OpenTerminal(Launch::new(self.settings.default_shell, self.current_folder()), Place::Tab);
        // Programs in terminals use most keys with Ctrl themselves.
        let free = self.page.is_some() || !matches!(self.focused(), Some(Pane::Terminal(_)));
        let board = (self.page != Some(Page::Board)).then_some(Page::Board);
        let office = (self.page != Some(Page::Office)).then_some(Page::Office);
        let arrow = |key, direction| (split, Modifiers::ALT, key, Action::Focus(direction));
        let table = [
            (true, Modifiers::CTRL, Key::K, Action::OpenPalette),
            (true, CTRL_SHIFT, Key::P, Action::OpenPalette),
            (true, CTRL_SHIFT, Key::N, Action::NewChat(None)),
            (free, Modifiers::CTRL, Key::N, Action::NewChat(None)),
            (true, CTRL_SHIFT, Key::T, shell),
            (true, CTRL_SHIFT, Key::W, Action::CloseFocusedPane),
            (free && self.page.is_none(), Modifiers::CTRL, Key::W, Action::CloseFocusedPane),
            (true, CTRL_SHIFT, Key::Tab, Action::PreviousTab),
            (true, Modifiers::CTRL, Key::Tab, Action::NextTab),
            (true, CTRL_SHIFT, Key::B, Action::ToggleSidebar),
            (true, CTRL_SHIFT, Key::E, Action::ShowFiles),
            (true, CTRL_SHIFT, Key::A, Action::ToggleActivity),
            (true, CTRL_SHIFT, Key::O, Action::ShowPage(board)),
            (true, CTRL_SHIFT, Key::F, Action::ShowPage(office)),
            (self.page.is_some() && !menu, Modifiers::NONE, Key::Escape, Action::ShowPage(None)),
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
        const DIGITS: [Key; 9] =
            [Key::Num1, Key::Num2, Key::Num3, Key::Num4, Key::Num5, Key::Num6, Key::Num7, Key::Num8, Key::Num9];
        let digits = DIGITS.into_iter().enumerate();
        let digits = digits.map(|(index, key)| (true, Modifiers::CTRL, key, Action::SelectTab(index)));
        for (enabled, modifiers, key, action) in table.into_iter().chain(digits) {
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
                let taken = self.panes.values().any(|pane| pane.id() == Some(info.id.as_str()))
                    || self.chats.of_session(&info.id).is_some();
                let mut terminals = self.panes.values_mut().filter_map(Pane::terminal);
                let _ = taken || terminals.any(|terminal| terminal.adopt(info));
            }
            changes.extend(self.agents.apply(event));
        }
        if arrived {
            // Also covers Claude after /clear or /resume, which continue under another id.
            self.save_workspace();
        }
        changes
    }

    /// What an agent in one of the terminals just did, if that is news. Sessions in other windows
    /// only show in the lists, because the user may well be looking at them.
    fn agent_news(&self, change: &Change) -> Option<(String, String, String)> {
        let pane = self.pane_of(&change.id)?;
        let agent = self.agents.get(&change.id)?;
        // What happened before LLMDesk started is no news.
        if !matches!(self.panes[&pane], Pane::Terminal(_)) || agent.since < self.opened {
            return None;
        }
        let what = match &change.to {
            Status::Waiting(_) => agent.activity(),
            Status::Idle if change.from == Status::Working && change.after >= LONG => "Finished".to_owned(),
            _ => return None,
        };
        Some((change.id.clone(), agent.info.title.clone(), what))
    }

    fn chat_news(&self, moved: &Moved) -> Option<(String, String, String)> {
        let what = match moved.to {
            State::Waiting => "Needs your answer".to_owned(),
            State::Idle if moved.after >= LONG => "Finished".to_owned(),
            _ => return None,
        };
        Some((moved.id.clone(), self.title_of(&moved.id), what))
    }

    /// Tells the user that someone needs them or is done.
    fn announce(&mut self, ctx: &Context, (id, title, what): (String, String, String), seen: &HashSet<String>) {
        if seen.contains(&id) {
            return;
        }
        self.chats.attention.insert(id.clone());
        if !self.had_focus {
            ctx.send_viewport_cmd(ViewportCommand::RequestUserAttention(UserAttentionType::Informational));
            if self.settings.notifications {
                self.notifier.show(ctx, &title, &what, Some(id));
            }
        } else if what != "Finished" {
            self.notify(format!("{title}: {what}"));
        }
    }

    /// News from conversations, ended programs and finished background work.
    fn poll(&mut self, ctx: &Context) {
        if self.library.poll() {
            self.lists.outdated();
        }
        self.models.poll(ctx);
        self.picked();

        let focused = ctx.input(|i| i.focused);
        if focused && !self.had_focus {
            self.library.refresh(ctx);
            self.notifier.hide();
            self.tree.outdated();
            self.tools_page.outdated();
            self.panes.values_mut().filter_map(Pane::chat).for_each(|chat| chat.view.files_changed());
        }
        self.had_focus = focused;

        let visible = self.visible();
        let shown = visible.iter().filter_map(|id| Some(self.panes.get(id)?.id()?.to_owned()));
        let shown: HashSet<String> = if focused { shown.collect() } else { HashSet::new() };
        let mut news: Vec<_> = self.follow_agents().iter().filter_map(|change| self.agent_news(change)).collect();
        let moved = self.chats.poll(ctx, &shown);
        news.extend(moved.iter().filter_map(|moved| self.chat_news(moved)));
        news.into_iter().for_each(|news| self.announce(ctx, news, &shown));
        for (provider, limits) in self.chats.take_limits() {
            self.meters.report(provider.kind(), limits);
        }
        if let Some(id) = self.notifier.clicked() {
            ctx.send_viewport_cmd(ViewportCommand::Minimized(false));
            ctx.send_viewport_cmd(ViewportCommand::Focus);
            self.show_agent(id);
        }
        let working = self.chats.open().any(|chat| chat.state() != State::Idle);
        self.meters.poll(ctx, focused || self.agents.any_active() || working);
        self.poll_work(ctx);
        if self.agents.any_active() || working {
            // Keeps the clocks in the lists running.
            ctx.request_repaint_after(Duration::from_secs(1));
        }

        let mut finished = Vec::new();
        for (id, pane) in &mut self.panes {
            let Pane::Terminal(terminal) = pane else { continue };
            let seen = focused && visible.contains(id);
            if terminal.session().is_some_and(|session| session.take_bell()) && !seen {
                self.chats.attention.extend(terminal.launch.session.clone());
                if !focused && terminal.launch.kind.is_agent() {
                    ctx.send_viewport_cmd(ViewportCommand::RequestUserAttention(UserAttentionType::Informational));
                }
            }
            if terminal.should_close() {
                finished.push(*id);
            }
        }
        finished.into_iter().for_each(|id| self.close_pane(id));
        self.window_events(ctx);
    }

    fn window_events(&mut self, ctx: &Context) {
        let (size, maximized, closing, dropped) = ctx.input(|i| {
            let viewport = i.viewport();
            let size = viewport.inner_rect.map(|r| (r.width(), r.height()));
            let dropped: Vec<PathBuf> = i.raw.dropped_files.iter().map(|f| f.path().to_owned()).collect();
            (size, viewport.maximized.unwrap_or(false), viewport.close_requested(), dropped)
        });
        // Keep the normal size while maximised, to return to it later.
        self.window = (if maximized { self.window.0 } else { size.or(self.window.0) }, maximized);
        if !dropped.is_empty() && self.page.is_none() {
            match self.focused_pane() {
                Some(Pane::Chat(chat)) => dropped.into_iter().for_each(|file| chat.view.attach(file)),
                Some(Pane::Terminal(terminal)) => paste_paths(terminal, &dropped),
                Some(Pane::File(_)) => dropped.iter().for_each(|file| self.open_file(ctx, file, true)),
                None => {}
            }
        }
        if closing && !self.quit_confirmed {
            self.request(ctx, Action::Quit);
            if self.dialog.is_some() {
                ctx.send_viewport_cmd(ViewportCommand::CancelClose);
            }
        }
    }
}

/// Short answers come while the user is still around.
const LONG: Duration = Duration::from_secs(10);

/// Agents that ran in a terminal come back as conversations.
fn as_conversation(launch: &Launch) -> Launch {
    match &launch.session {
        Some(session) if launch.chat.is_none() && launch.kind.is_agent() => {
            Launch::chat(session, launch.kind, &launch.cwd)
        }
        _ => launch.clone(),
    }
}

fn paste_paths(terminal: &Terminal, files: &[PathBuf]) {
    let paths: Vec<String> = files.iter().map(|path| quoted(path)).collect();
    if let Some(session) = terminal.session() {
        session.paste(&paths.join(" "));
    }
}

fn quoted(path: &Path) -> String {
    let path = path.display().to_string();
    if path.contains(' ') { format!("\"{path}\"") } else { path }
}

impl eframe::App for App {
    fn logic(&mut self, ctx: &Context, _frame: &mut eframe::Frame) {
        // Also runs while minimised, so nothing goes unnoticed.
        self.poll(ctx);
    }

    fn ui(&mut self, ui: &mut Ui, frame: &mut eframe::Frame) {
        let ctx = ui.ctx().clone();
        if self.caption_painted != Some(self.theme.chrome) {
            window::set_caption_color(frame, self.theme.chrome);
            self.caption_painted = Some(self.theme.chrome);
        }
        self.draw(ui);
        self.check_links(&ctx);
        #[cfg(feature = "dev-tools")]
        crate::dev::after_frame(self, &ctx, frame);
    }

    #[cfg(feature = "dev-tools")]
    fn raw_input_hook(&mut self, ctx: &Context, input: &mut egui::RawInput) {
        self.dev.inject(ctx, input);
    }

    fn on_exit(&mut self, _gl: Option<&eframe::glow::Context>) {
        self.chats.save_all();
        self.save_workspace();
    }
}
