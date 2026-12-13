//! What assistants can do beyond talking: skills, MCP servers and agent definitions.

use std::collections::{HashMap, HashSet};
use std::path::{Path, PathBuf};
use std::sync::mpsc::{self, Receiver, TryRecvError};

use egui::{Align, Color32, Context, Label, Layout, Popup, RichText, TextEdit, Ui, pos2, vec2};
use llmdesk_core::chat::Provider;
use llmdesk_core::mcp::{self, NewServer, Reach, Server, State};
use llmdesk_core::paths;
use llmdesk_core::skills::{self, Definition, Scope, What};
use llmdesk_rich::{bold, icon};

use crate::app::Action;
use crate::chat::choose;
use crate::icons;
use crate::menus::text_menu;
use crate::own_tools::{Own, OwnTools};
use crate::theme::Theme;
use crate::widgets::{
    card, chip, dim, icon_button, kind_icon, line, menu_danger, menu_item, menu_width, page, primary_button, submenu,
    symbol,
};

#[derive(Clone, Copy, Default, PartialEq)]
enum Tab {
    #[default]
    Skills,
    Servers,
    Agents,
    Prompts,
    Tasks,
}

#[derive(Default)]
pub struct ToolsPage {
    tab: Tab,
    own: OwnTools,
    /// Picked here. Otherwise it is the folder of the current conversation.
    project: Option<PathBuf>,
    query: String,
    /// Plugins whose skills and agents are shown.
    open: HashSet<String>,
    /// What was read, and for which project.
    skills: Vec<Definition>,
    agents: Vec<Definition>,
    read_for: Option<PathBuf>,
    servers: HashMap<(Provider, PathBuf), Result<Vec<Server>, String>>,
    pending: Vec<Receiver<News>>,
    /// Programs at work, for this project.
    checking: Vec<(Provider, PathBuf)>,
    form: Option<Form>,
    server_form: Option<ServerForm>,
    problem: Option<String>,
}

enum News {
    Definitions(PathBuf, Vec<Definition>, Vec<Definition>),
    Servers(Provider, PathBuf, Result<Vec<Server>, String>),
    /// A server was added or removed, or not.
    Changed(Provider, PathBuf, Result<(), String>),
}

struct Form {
    what: What,
    name: String,
    about: String,
    personal: bool,
    provider: Provider,
}

struct ServerForm {
    provider: Provider,
    server: NewServer,
}

impl ToolsPage {
    /// Reads the files again, because they may have changed.
    pub fn outdated(&mut self) {
        self.read_for = None;
    }

    pub fn show_tasks(&mut self) {
        self.tab = Tab::Tasks;
    }

    pub fn show(
        &mut self,
        ui: &mut Ui,
        current: &Path,
        folders: &[PathBuf],
        mut own: Own<'_>,
        theme: &Theme,
    ) -> Vec<Action> {
        let mut actions = Vec::new();
        let project = self.project.clone().unwrap_or_else(|| current.to_owned());
        self.receive(ui.ctx());
        if self.read_for.as_ref() != Some(&project) {
            self.read_for = Some(project.clone());
            self.spawn(ui.ctx(), {
                let project = project.clone();
                move || {
                    let skills = skills::list(What::Skill, &project);
                    let agents = skills::list(What::Agent, &project);
                    News::Definitions(project, skills, agents)
                }
            });
        }
        let about = "What your assistants can use, and what you set up for yourself.";
        page(ui, "Tools", about, theme, 860.0, |ui| {
            ui.horizontal(|ui| {
                ui.spacing_mut().item_spacing.x = 6.0;
                for (tab, label) in [
                    (Tab::Skills, "Skills"),
                    (Tab::Servers, "MCP servers"),
                    (Tab::Agents, "Agent definitions"),
                    (Tab::Prompts, "Prompts"),
                    (Tab::Tasks, "Scheduled tasks"),
                ] {
                    if choose(ui, label, self.tab == tab, theme) {
                        self.tab = tab;
                        self.problem = None;
                    }
                }
                ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                    // The other two do not belong to a project.
                    if !matches!(self.tab, Tab::Prompts | Tab::Tasks) {
                        self.project_chip(ui, &project, folders, theme);
                    }
                });
            });
            ui.add_space(8.0);
            if let Some(problem) = &self.problem {
                ui.add(Label::new(RichText::new(problem).color(theme.danger)).wrap());
            }
            match self.tab {
                Tab::Skills => self.definitions(ui, What::Skill, &project, theme, &mut actions),
                Tab::Agents => self.definitions(ui, What::Agent, &project, theme, &mut actions),
                Tab::Servers => self.servers(ui, &project, theme, &mut actions),
                Tab::Prompts => actions.extend(self.own.prompts(ui, &mut own, theme)),
                Tab::Tasks => actions.extend(self.own.tasks(ui, &mut own, (&project, folders), theme)),
            }
        });
        actions
    }

    fn spawn(&mut self, ctx: &Context, work: impl FnOnce() -> News + Send + 'static) {
        let (sender, pending) = mpsc::channel();
        let ctx = ctx.clone();
        std::thread::spawn(move || {
            let _ = sender.send(work());
            ctx.request_repaint();
        });
        self.pending.push(pending);
    }

    fn receive(&mut self, ctx: &Context) {
        let mut news = Vec::new();
        self.pending.retain(|pending| match pending.try_recv() {
            Ok(one) => {
                news.push(one);
                false
            }
            Err(error) => error == TryRecvError::Empty,
        });
        for one in news {
            match one {
                News::Definitions(project, skills, agents) => {
                    if self.read_for == Some(project) {
                        (self.skills, self.agents) = (skills, agents);
                    }
                }
                News::Servers(provider, project, list) => {
                    self.checking.retain(|one| *one != (provider, project.clone()));
                    self.servers.insert((provider, project), list);
                }
                News::Changed(provider, project, result) => {
                    self.checking.retain(|one| *one != (provider, project.clone()));
                    match result {
                        Ok(()) => {
                            (self.server_form, self.problem) = (None, None);
                            self.check(ctx, provider, &project);
                        }
                        Err(problem) => self.problem = Some(problem),
                    }
                }
            }
        }
    }

    fn check(&mut self, ctx: &Context, provider: Provider, project: &Path) {
        let key = (provider, project.to_owned());
        if self.checking.contains(&key) {
            return;
        }
        self.checking.push(key);
        let project = project.to_owned();
        self.spawn(ctx, move || {
            let list = mcp::list(provider, &project);
            News::Servers(provider, project, list)
        });
    }

    fn change(
        &mut self,
        ctx: &Context,
        provider: Provider,
        project: &Path,
        work: impl FnOnce(&Path) -> Result<(), String> + Send + 'static,
    ) {
        self.checking.push((provider, project.to_owned()));
        let project = project.to_owned();
        self.spawn(ctx, move || {
            let result = work(&project);
            News::Changed(provider, project, result)
        });
    }

    pub fn remove_server(&mut self, ctx: &Context, provider: Provider, project: &Path, name: String) {
        self.change(ctx, provider, project, move |project| mcp::remove(provider, project, &name));
    }

    fn project_chip(&mut self, ui: &mut Ui, project: &Path, folders: &[PathBuf], theme: &Theme) {
        let button = chip(ui, icons::FOLDER, &paths::short_name(project), theme.dim, theme);
        let button = button.on_hover_text(format!("For this project: {}", project.display()));
        Popup::menu(&button).show(|ui| {
            menu_width(ui);
            for folder in folders.iter().take(12) {
                if menu_item(ui, icons::FOLDER, &paths::short_name(folder), theme) {
                    self.project = Some(folder.clone());
                }
            }
        });
    }

    // ---- skills and agents ----

    fn definitions(&mut self, ui: &mut Ui, what: What, project: &Path, theme: &Theme, actions: &mut Vec<Action>) {
        let (about, button) = match what {
            What::Skill => ("Instructions an assistant reads when a task calls for them.", "New skill"),
            What::Agent => ("Specialists that Claude Code can hand a part of the work to.", "New agent"),
        };
        ui.label(dim(about, theme));
        ui.add_space(6.0);
        ui.horizontal(|ui| {
            let edit = TextEdit::singleline(&mut self.query).hint_text("Filter").desired_width(260.0);
            let edit = ui.add(edit.margin(vec2(10.0, 7.0)));
            text_menu(&edit, &self.query, theme, |_| {});
            if primary_button(ui, button, theme).clicked() {
                let (name, about) = (String::new(), String::new());
                self.form = Some(Form { what, name, about, personal: false, provider: Provider::Claude });
            }
        });
        ui.add_space(8.0);
        self.form(ui, what, project, theme, actions);

        let list = if what == What::Skill { &self.skills } else { &self.agents };
        let query = self.query.trim().to_lowercase();
        let wanted = |one: &&Definition| {
            query.is_empty() || one.name.to_lowercase().contains(&query) || one.about.to_lowercase().contains(&query)
        };
        let shown: Vec<&Definition> = list.iter().filter(wanted).collect();
        if shown.is_empty() {
            let text = match (list.is_empty(), what) {
                (false, _) => "Nothing matches.",
                (true, What::Skill) => "No skills yet.",
                (true, What::Agent) => "No agent definitions yet.",
            };
            ui.label(dim(text, theme));
        }
        let (mut changed, mut toggled) = (None, None);
        for group in shown.chunk_by(|a, b| a.scope == b.scope) {
            ui.add_space(8.0);
            let heading = |text: String| RichText::new(text).font(bold(14.0));
            match &group[0].scope {
                Scope::Project => drop(ui.label(heading(format!("In {}", paths::short_name(project))))),
                Scope::Personal => drop(ui.label(heading("For all projects".into()))),
                // Plugins can bring dozens, which nobody has to read.
                Scope::Plugin(name) => {
                    let open = !query.is_empty() || self.open.contains(name);
                    if fold(ui, name, group.len(), open, theme) {
                        toggled = Some(name.clone());
                    }
                    if !open {
                        continue;
                    }
                }
            }
            for one in group {
                if let Some(result) = definition(ui, one, project, theme, actions) {
                    changed = Some(result);
                }
            }
        }
        if let Some(name) = toggled
            && !self.open.remove(&name)
        {
            self.open.insert(name);
        }
        match changed {
            Some(Ok(_)) => {
                self.problem = None;
                self.outdated();
            }
            Some(Err(problem)) => self.problem = Some(problem),
            None => {}
        }
    }

    fn form(&mut self, ui: &mut Ui, what: What, project: &Path, theme: &Theme, actions: &mut Vec<Action>) {
        let Some(form) = self.form.as_mut().filter(|form| form.what == what) else { return };
        let (mut create, mut cancel) = (false, false);
        card(theme).show(ui, |ui| {
            ui.set_width(ui.available_width());
            let field = |text| TextEdit::singleline(text).desired_width(f32::INFINITY).margin(vec2(10.0, 7.0));
            ui.add(field(&mut form.name).hint_text("Name, such as release-notes"));
            let hint = "What it does, and when to use it. Assistants decide by this sentence.";
            ui.add(field(&mut form.about).hint_text(hint));
            ui.horizontal(|ui| {
                ui.spacing_mut().item_spacing.x = 6.0;
                if choose(ui, &format!("Only {}", paths::short_name(project)), !form.personal, theme) {
                    form.personal = false;
                }
                if choose(ui, "All projects", form.personal, theme) {
                    form.personal = true;
                }
                if what == What::Skill {
                    ui.add_space(14.0);
                    for provider in [Provider::Claude, Provider::Antigravity] {
                        if choose(ui, provider.kind().label(), form.provider == provider, theme) {
                            form.provider = provider;
                        }
                    }
                }
                ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                    let ready = !form.name.trim().is_empty() && !form.about.trim().is_empty();
                    let button = ui.add_enabled_ui(ready, |ui| primary_button(ui, "Create", theme).clicked());
                    create = button.inner;
                    cancel = ui.button("Cancel").clicked();
                });
            });
        });
        if create {
            let scope = if form.personal { Scope::Personal } else { Scope::Project };
            match skills::create(what, form.provider, &scope, project, &form.name, &form.about) {
                Ok(file) => {
                    actions.push(Action::EditFile(file));
                    (self.form, self.problem) = (None, None);
                    self.outdated();
                }
                Err(problem) => self.problem = Some(problem),
            }
        } else if cancel {
            (self.form, self.problem) = (None, None);
        }
    }

    // ---- servers ----

    fn servers(&mut self, ui: &mut Ui, project: &Path, theme: &Theme, actions: &mut Vec<Action>) {
        let about = "Servers that give assistants more tools, such as a database or an issue tracker. They run with \
                     your rights, so only add ones you trust.";
        ui.label(dim(about, theme));
        ui.add_space(6.0);
        if self.server_form.is_none() && primary_button(ui, "Add a server", theme).clicked() {
            self.server_form = Some(ServerForm { provider: Provider::Claude, server: NewServer::default() });
        }
        self.server_form(ui, project, theme);
        for provider in [Provider::Claude, Provider::Antigravity] {
            let key = (provider, project.to_owned());
            let checking = self.checking.contains(&key);
            if !checking && !self.servers.contains_key(&key) {
                self.check(ui.ctx(), provider, project);
            }
            let kind = provider.kind();
            ui.add_space(12.0);
            let mut refresh = false;
            ui.horizontal(|ui| {
                ui.label(RichText::new(kind_icon(kind)).font(icon(15.0)).color(theme.kind(kind)));
                ui.label(RichText::new(kind.label()).font(bold(15.0)));
                if checking {
                    ui.label(dim("Asking its servers…", theme));
                } else {
                    refresh = icon_button(ui, icons::REFRESH, "Check again", theme).clicked();
                }
            });
            if refresh {
                self.check(ui.ctx(), provider, project);
            }
            match self.servers.get(&key) {
                None => {}
                Some(Err(problem)) => {
                    ui.add(Label::new(RichText::new(problem).color(theme.danger)).wrap());
                }
                Some(Ok(list)) if list.is_empty() => {
                    ui.label(dim("No servers.", theme));
                }
                Some(Ok(list)) => {
                    for one in list {
                        if server(ui, one, theme) {
                            let (project, name) = (project.to_owned(), one.name.clone());
                            actions.push(Action::RemoveServer(provider, project, name));
                        }
                    }
                }
            }
        }
    }

    fn server_form(&mut self, ui: &mut Ui, project: &Path, theme: &Theme) {
        let Some(form) = &mut self.server_form else { return };
        let busy = self.checking.contains(&(form.provider, project.to_owned()));
        let (mut add, mut cancel) = (false, false);
        card(theme).show(ui, |ui| {
            ui.set_width(ui.available_width());
            let field = |text| TextEdit::singleline(text).desired_width(f32::INFINITY).margin(vec2(10.0, 7.0));
            ui.add(field(&mut form.server.name).hint_text("Name"));
            let hint =
                "Address (https://…) or command, such as npx -y @modelcontextprotocol/server-filesystem D:\\work";
            ui.add(field(&mut form.server.target).hint_text(hint));
            let remote = form.server.target.trim().starts_with("http");
            let hint = match remote {
                true => "Headers, if it needs any. One per line: Authorization: Bearer …",
                false => "Environment, if it needs any. One per line: NAME=value",
            };
            let values = TextEdit::multiline(&mut form.server.values).desired_rows(2).desired_width(f32::INFINITY);
            ui.add(values.hint_text(hint).margin(vec2(10.0, 7.0)));
            ui.horizontal(|ui| {
                ui.spacing_mut().item_spacing.x = 6.0;
                for provider in [Provider::Claude, Provider::Antigravity] {
                    if choose(ui, provider.kind().label(), form.provider == provider, theme) {
                        form.provider = provider;
                    }
                }
                if form.provider == Provider::Claude {
                    ui.add_space(14.0);
                    let here = format!("Only {}", paths::short_name(project));
                    for (reach, label) in [
                        (Reach::Project, here.as_str()),
                        (Reach::Everywhere, "All projects"),
                        (Reach::Shared, "Share in the project"),
                    ] {
                        if choose(ui, label, form.server.reach == reach, theme) {
                            form.server.reach = reach;
                        }
                    }
                }
                ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                    let ready = !busy && !form.server.name.trim().is_empty() && !form.server.target.trim().is_empty();
                    add = ui.add_enabled_ui(ready, |ui| primary_button(ui, "Add", theme).clicked()).inner;
                    cancel = ui.button("Cancel").clicked();
                });
            });
        });
        if add {
            let (provider, server) = (form.provider, form.server.clone());
            self.change(ui.ctx(), provider, project, move |project| mcp::add(provider, project, &server));
        } else if cancel {
            (self.server_form, self.problem) = (None, None);
        }
    }
}

/// The line of a plugin, which opens and closes what it brings.
fn fold(ui: &mut Ui, name: &str, count: usize, open: bool, theme: &Theme) -> bool {
    let (rect, response) = ui.allocate_exact_size(vec2(ui.available_width(), 30.0), egui::Sense::click());
    let (painter, center) = (ui.painter(), rect.center().y);
    if response.hovered() || response.has_focus() {
        painter.rect_filled(rect, 8.0, theme.highlight(0.7));
    }
    let arrow = if open { icons::CHEVRON_DOWN } else { icons::CHEVRON_RIGHT };
    symbol(painter, pos2(rect.left() + 11.0, center), arrow, 9.0, theme.dim);
    symbol(painter, pos2(rect.left() + 30.0, center), icons::LAYERS, 13.0, theme.dim);
    let end = line(painter, pos2(rect.left() + 44.0, center), name, 14.0, theme.text, rect.width() - 140.0);
    line(painter, pos2(end + 8.0, center), &format!("plugin · {count}"), 12.5, theme.dim, 90.0);
    response.widget_info(|| egui::WidgetInfo::labeled(egui::Role::Button, true, name));
    response.clicked()
}

/// Returns what a copy led to, if one was made.
fn definition(
    ui: &mut Ui,
    one: &Definition,
    project: &Path,
    theme: &Theme,
    actions: &mut Vec<Action>,
) -> Option<Result<PathBuf, String>> {
    let mut copied = None;
    let open = |actions: &mut Vec<Action>| {
        let file = one.file.clone();
        actions.push(if one.is_editable() { Action::EditFile(file) } else { Action::OpenFile(file, true) });
    };
    let (which, hint) = if one.is_editable() { (icons::EDIT, "Edit") } else { (icons::EYE, "Read") };
    let mut copies = |ui: &mut Ui| {
        menu_width(ui);
        let here = format!("{}: ", paths::short_name(project));
        for (scope, place) in [(Scope::Project, here.as_str()), (Scope::Personal, "All projects: ")] {
            for provider in [Provider::Claude, Provider::Antigravity] {
                let same = one.scope == scope && one.provider == provider;
                if same || skills::folder(one.what, provider, &scope, project).is_none() {
                    continue;
                }
                let label = format!("{place}{}", provider.kind().label());
                if menu_item(ui, kind_icon(provider.kind()), &label, theme) {
                    copied = Some(skills::copy(one, provider, &scope, project));
                }
            }
        }
    };
    let shown = card(theme).show(ui, |ui| {
        ui.set_width(ui.available_width());
        ui.horizontal(|ui| {
            let kind = one.provider.kind();
            ui.label(RichText::new(kind_icon(kind)).font(icon(13.0)).color(theme.kind(kind)));
            ui.label(RichText::new(&one.name).font(bold(14.0)));
            ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                ui.spacing_mut().item_spacing.x = 2.0;
                let more = icon_button(ui, icons::COPY, "Copy to…", theme);
                Popup::menu(&more).show(&mut copies);
                if icon_button(ui, which, hint, theme).clicked() {
                    open(actions);
                }
            });
        });
        if !one.about.is_empty() {
            ui.add(Label::new(dim(short(&one.about), theme)).wrap()).on_hover_text(&one.about);
        }
    });
    shown.response.container_context_menu(|ui| {
        menu_width(ui);
        if menu_item(ui, which, hint, theme) {
            open(actions);
        }
        submenu(ui, icons::COPY, "Copy to", theme, &mut copies);
        if menu_item(ui, icons::FOLDER_OPEN, "Show in Explorer", theme) {
            actions.push(Action::Reveal(one.file.clone()));
        }
        if one.is_editable() && menu_danger(ui, icons::DELETE, "Delete…", theme) {
            actions.push(Action::DeleteDefinition(one.clone()));
        }
    });
    copied
}

fn short(text: &str) -> String {
    const MOST: usize = 200;
    if text.chars().count() <= MOST {
        return text.to_owned();
    }
    text.chars().take(MOST).collect::<String>() + "…"
}

/// `plugin:design:slack` is "slack", from the plugin "design".
fn origin(name: &str) -> (&str, String) {
    if let Some((plugin, server)) = name.strip_prefix("plugin:").and_then(|rest| rest.split_once(':')) {
        return (server, format!("from the plugin {plugin}"));
    }
    match name.strip_prefix("claude.ai ") {
        Some(server) => (server, "from your claude.ai account".into()),
        None => (name, String::new()),
    }
}

/// Returns whether it should be removed.
fn server(ui: &mut Ui, one: &Server, theme: &Theme) -> bool {
    let mut remove = false;
    let color: Color32 = match one.state {
        State::Connected => theme.good,
        State::NeedsYou => theme.accent,
        State::Failed => theme.danger,
        State::Off => theme.dim,
    };
    let shown = card(theme).show(ui, |ui| {
        ui.set_width(ui.available_width());
        ui.horizontal(|ui| {
            let (dot, _) = ui.allocate_exact_size(vec2(10.0, 18.0), egui::Sense::hover());
            ui.painter().circle_filled(dot.center(), 4.0, color);
            let (name, source) = origin(&one.name);
            ui.label(RichText::new(name).font(bold(14.0)));
            ui.label(dim(source, theme));
            ui.label(RichText::new(&one.status).size(12.5).color(color));
            if one.removable {
                ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                    remove = icon_button(ui, icons::DELETE, "Remove…", theme).clicked();
                });
            }
        });
        if !one.target.is_empty() {
            ui.add(Label::new(dim(&one.target, theme)).truncate());
        }
    });
    shown.response.container_context_menu(|ui| {
        menu_width(ui);
        for (label, text) in [("Copy name", &one.name), ("Copy command or address", &one.target)] {
            if !text.is_empty() && menu_item(ui, icons::COPY, label, theme) {
                ui.ctx().copy_text(text.clone());
            }
        }
        remove |= one.removable && menu_danger(ui, icons::DELETE, "Remove…", theme);
    });
    remove
}
