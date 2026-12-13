//! Drawing the window.

use std::time::Instant;

use egui::{
    Align, CentralPanel, Context, CursorIcon, DragAndDrop, Frame, Id, Key, Label, Layout, Margin, Modifiers, Order,
    Panel, Rect, RichText, Sense, Stroke, StrokeKind, TextEdit, Ui, UiBuilder, ViewportCommand, pos2, vec2,
};
use llmdesk_core::paths;
use llmdesk_core::store::{Axis, Node};
use llmdesk_term::Session;

use super::{Action, App, Page, Place, Space, Tab, paste_paths};
use crate::chat::Env;
use crate::chats::Slot;
use crate::command::Outcome;
use crate::layout::{self, PaneId};
use crate::menus::text_menu;
use crate::own_tools::Own;
use crate::pane::{ChatPane, Pane, Terminal};
use crate::status::Badge;
use crate::theme::Theme;
use crate::tree::DraggedFile;
use crate::widgets::{icon_button_at, menu_item, menu_width, primary_button};
use crate::{activity, board, chat, icons, rail, settings_page, sidebar, tabs};

const ACTIVITY: f32 = 320.0;

impl App {
    pub(super) fn draw(&mut self, ui: &mut Ui) {
        let ctx = ui.ctx().clone();
        if !self.is_covered() {
            self.shortcuts(&ctx);
        }
        self.update_lists();

        let mut actions = Vec::new();
        let chrome = Frame::new().fill(self.theme.chrome);
        let side = Panel::left("rail").frame(chrome).show_separator_line(false).resizable(false);
        side.exact_size(rail::WIDTH).show(ui, |ui| actions.extend(self.rail(ui)));

        let open =
            self.motion.toggle(&ctx, Id::unique("sidebar-open"), self.settings.sidebar_open && self.page.is_none());
        if open > 0.0 {
            let width = (sidebar::WIDTH * open).round().max(1.0);
            let side = Panel::left("sidebar").frame(chrome).show_separator_line(false).resizable(false);
            side.exact_size(width).show(ui, |ui| {
                // Slides out at full width instead of squeezing its text.
                let visible = ui.max_rect();
                let full = visible.with_min_x(visible.right() - sidebar::WIDTH);
                let mut ui = ui.new_child(UiBuilder::new().max_rect(full));
                ui.set_clip_rect(visible);
                let space = &self.spaces[self.space];
                let focused = space.tabs.get(space.active).and_then(|tab| self.panes.get(&tab.focus));
                if self.settings.sidebar_files {
                    let root = focused.map(|pane| pane.cwd().to_owned()).unwrap_or_else(paths::home);
                    // The file beside a conversation stays marked while the user writes in the conversation.
                    let shown = space.tabs.get(space.active).map(|tab| layout::panes(&tab.layout)).unwrap_or_default();
                    let beside = || shown.iter().find_map(|id| self.panes.get(id)?.file());
                    let current = focused.and_then(Pane::file).or_else(beside).map(|file| file.path.as_path());
                    actions.extend(self.tree.show(&mut ui, &root, current, &mut self.files, self.theme));
                    return;
                }
                let content = sidebar::Content {
                    sections: &self.lists.sections,
                    archive: &self.lists.archive,
                    statuses: crate::status::Statuses { chats: &self.chats, agents: &self.agents },
                    current: focused.and_then(Pane::id),
                    shell: self.settings.default_shell,
                    loaded: self.library.loaded,
                };
                actions.extend(self.sidebar.show(&mut ui, &content, self.theme));
            });
        }
        Panel::top("tabs").frame(chrome).show_separator_line(false).show(ui, |ui| {
            let spaces: Vec<_> = self.spaces.iter().map(|space| self.space_info(space)).collect();
            let space = &self.spaces[self.space];
            let infos: Vec<_> = space.tabs.iter().map(|tab| self.tab_info(tab)).collect();
            let active = self.page.is_none().then_some(space.active);
            // A single conversation has its buttons up here instead of in a line of its own.
            let single = self.tab().filter(|tab| self.page.is_none() && matches!(tab.layout, Node::Pane(_)));
            let chat = single.and_then(|tab| self.chats.get(self.panes[&tab.focus].id()?));
            let chat = chat.filter(|chat| !chat.items.is_empty());
            let kept = if chat.is_some() { chat::CONTROLS } else { 0.0 };
            let look = (self.theme, self.motion);
            actions.extend(tabs::show(ui, (&spaces, self.space), &infos, active, (self.places(), kept), look));
            if let Some(chat) = chat {
                let strip = ui.min_rect();
                let rect = strip.with_min_x(strip.right() - kept);
                let builder = UiBuilder::new().id_salt("controls").layout(Layout::right_to_left(Align::Center));
                let mut ui = ui.new_child(builder.max_rect(rect.shrink2(vec2(10.0, 4.0))));
                chat::controls(&mut ui, chat, self.theme, &mut actions);
            }
        });

        let beside = self.settings.activity_open && self.page.is_none();
        let activity = self.motion.toggle(&ctx, Id::unique("activity-open"), beside);
        if activity > 0.0 {
            let width = (ACTIVITY * activity).round().max(1.0);
            let side = Panel::right("activity").frame(chrome).show_separator_line(false).resizable(false);
            side.exact_size(width).show(ui, |ui| {
                let visible = ui.max_rect();
                let full = Rect::from_min_size(visible.min, vec2(ACTIVITY, visible.height()));
                let mut ui = ui.new_child(UiBuilder::new().max_rect(full));
                ui.set_clip_rect(visible);
                let shown = self.shown_agent();
                let here = shown.is_some_and(|agent| {
                    self.pane_of(&agent.info.id).is_some() || self.chats.of_session(&agent.info.id).is_some()
                });
                actions.extend(activity::show(&mut ui, &self.agents, shown, here, self.theme));
            });
        }
        let margin = Margin { left: 2, right: if activity > 0.0 { 2 } else { 6 }, top: 0, bottom: 6 };
        CentralPanel::default().frame(chrome.inner_margin(margin)).show(ui, |ui| {
            actions.extend(match self.page {
                None => self.pane_area(ui),
                Some(page) => self.show_page(ui, page),
            });
        });

        self.overlays(&ctx);
        self.show_toast(&ctx);
        for action in actions {
            self.request(&ctx, action);
            ctx.request_repaint();
        }
    }

    /// Something in front takes all keys.
    fn is_covered(&self) -> bool {
        self.palette.is_some() || self.dialog.is_some() || self.prompt.is_some()
    }

    fn rail(&mut self, ui: &mut Ui) -> Vec<Action> {
        let statuses = self.statuses();
        let badges = self.lists.sections.iter().flat_map(|section| &section.entries);
        let (mut waiting, mut ready) = (0, 0);
        for entry in badges {
            match statuses.badge(&entry.id) {
                Badge::Waiting => waiting += 1,
                Badge::Ready => ready += 1,
                _ => {}
            }
        }
        let content = rail::Content {
            page: self.page,
            sidebar_open: self.settings.sidebar_open,
            files: self.settings.sidebar_files,
            waiting,
            ready,
            jobs: self.models.jobs.len(),
            update: self.settings.newer_version.is_some(),
            meters: &self.meters,
        };
        rail::show(ui, &content, &mut self.usage_box, self.theme)
    }

    fn show_page(&mut self, ui: &mut Ui, page: Page) -> Vec<Action> {
        match page {
            Page::Board => board::show(ui, &self.cards(), self.places(), self.theme),
            Page::Office => self.office(ui),
            Page::Tools => {
                let (folder, choice) = (self.current_project(), self.task_choice());
                let (prompts, tasks, models) = (&mut self.prompts, &mut self.tasks, &mut self.models);
                let own = Own { prompts, tasks, models, choice: &choice };
                self.tools_page.show(ui, &folder, &self.lists.folders, own, self.theme)
            }
            Page::Models => self.models_page.show(ui, &mut self.models, self.theme),
            Page::Settings => {
                let before = self.settings.clone();
                let actions = settings_page::show(ui, &mut self.settings, self.motion, &self.library.kinds, self.theme);
                if self.settings != before {
                    self.save_settings();
                }
                actions
            }
        }
    }

    /// Applies the chosen theme, wherever it was changed.
    fn follow_theme(&mut self, ctx: &Context) {
        let wanted = Theme::get(self.settings.theme);
        if !std::ptr::eq(wanted, self.theme) {
            self.theme = wanted;
            wanted.apply(ctx);
            ctx.request_repaint();
        }
    }

    fn pane_area(&mut self, ui: &mut Ui) -> Vec<Action> {
        let mut actions = Vec::new();
        let area = ui.available_rect_before_wrap();
        // Keys typed into the palette or a dialog must not reach a terminal.
        let covered = self.is_covered();
        let space = &mut self.spaces[self.space];
        let Some(tab) = space.tabs.get_mut(space.active) else { return actions };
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
        let pressed = ui.input(|i| i.pointer.any_pressed().then(|| i.pointer.interact_pos()).flatten());
        let hit = |(_, rect): &&(PaneId, Rect)| {
            !covered && pressed.is_some_and(|at| rect.contains(at)) && ui.rect_contains_pointer(*rect)
        };
        if let Some((id, _)) = arrangement.panes.iter().find(hit) {
            let space = &mut self.spaces[self.space];
            space.tabs[space.active].focus = *id;
            self.selected = None;
        }
        let focus = self.tab().map(|tab| tab.focus);
        if self.typing_in != focus {
            // What is typed must not go on into the pane the user just left.
            self.typing_in = focus;
            ui.memory_mut(|memory| memory.stop_text_input());
        }
        for (id, rect) in arrangement.panes {
            let focused = self.tab().is_some_and(|tab| tab.focus == id);
            let mut ui = ui.new_child(UiBuilder::new().id_salt(id).max_rect(rect));
            ui.set_clip_rect(rect.intersect(ui.clip_rect()));
            let Some(mut pane) = self.panes.remove(&id) else { continue };
            match &mut pane {
                Pane::Chat(chat) => {
                    ui.painter().rect_filled(rect, 8.0, self.theme.surface);
                    actions.extend(self.conversation(&mut ui, chat, (focused, covered, split.then_some(id))));
                }
                Pane::Terminal(terminal) => {
                    ui.painter().rect_filled(rect, 8.0, self.theme.terminal.background);
                    self.terminal(&mut ui, rect, (id, terminal), focused, covered, &mut actions);
                    // A conversation and a file have this in their own line.
                    if split && ui.rect_contains_pointer(rect) {
                        let button = Rect::from_min_size(rect.right_top() + vec2(-40.0, 5.0), vec2(24.0, 24.0));
                        ui.painter().rect_filled(button, 6.0, self.theme.raised);
                        let hint = "Close (Ctrl+Shift+W)";
                        let key = Id::unique(("close", id));
                        if icon_button_at(&ui, button, key, icons::CLOSE, hint, self.theme).clicked() {
                            actions.push(Action::ClosePane(id));
                        }
                    }
                }
                Pane::File(file) => {
                    ui.painter().rect_filled(rect, 8.0, self.theme.surface);
                    let active = focused && !covered;
                    actions.extend(file.view.show(&mut ui, self.settings.font_size, active, self.theme));
                }
            }
            if let Some(file) = dropped_file(&ui, rect, &pane, self.theme) {
                match &mut pane {
                    Pane::Chat(chat) => chat.view.attach(file),
                    Pane::Terminal(terminal) => paste_paths(terminal, &[file]),
                    Pane::File(_) => {}
                }
            }
            self.panes.insert(id, pane);
            if split {
                // A thin frame marks where typing goes.
                let strength = self.motion.toggle(ui.ctx(), Id::unique(("focus", id)), focused);
                let stroke = Stroke::new(1.0, self.theme.accent.gamma_multiply(0.75 * strength));
                ui.painter().rect_stroke(rect, 8.0, stroke, StrokeKind::Inside);
            }
        }
        actions
    }

    fn conversation(
        &mut self,
        ui: &mut Ui,
        pane: &mut ChatPane,
        (focused, covered, beside): (bool, bool, Option<PaneId>),
    ) -> Vec<Action> {
        let title = self.title_of(&pane.id);
        if matches!(self.chats.slot(&pane.id, &self.library.sessions), Slot::Unknown) && self.library.loaded {
            // It was never written to, or its file is gone.
            pane.id = self.chats.create(pane.cwd.clone(), self.settings.choice.clone());
        }
        let message = match self.chats.slot(&pane.id, &self.library.sessions) {
            Slot::Ready(conversation) => {
                let mut env = Env {
                    theme: self.theme,
                    motion: self.motion,
                    models: &mut self.models,
                    files: &mut self.files,
                    thumbs: &mut self.thumbs,
                    text_size: self.settings.font_size + 0.5,
                    title: &title,
                    focused,
                    covered,
                    beside,
                    busy: self.work.busy(&pane.id),
                    prompts: &self.prompts,
                    folders: &self.lists.folders,
                    recent: &self.lists.recent,
                    assistants: self.library.loaded.then_some(&self.library.assistants),
                };
                let actions = pane.view.show(ui, conversation, &mut env);
                pane.kind = conversation.meta.choice.provider.kind();
                pane.cwd.clone_from(&conversation.meta.cwd);
                return actions;
            }
            Slot::Reading | Slot::Unknown => "Opening the conversation…",
            Slot::Problem(problem) => problem,
        };
        let text = RichText::new(message).color(self.theme.dim);
        ui.centered_and_justified(|ui| ui.add(Label::new(text).wrap()));
        Vec::new()
    }

    fn terminal(
        &mut self,
        ui: &mut Ui,
        rect: Rect,
        (id, terminal): (PaneId, &mut Terminal),
        focused: bool,
        covered: bool,
        actions: &mut Vec<Action>,
    ) {
        terminal.ensure_started(ui.ctx());
        let ended = terminal.has_ended();
        let note_height = if ended { 44.0 } else { 0.0 };
        let inner = rect.shrink2(vec2(10.0, 8.0)).with_max_y(rect.bottom() - 8.0 - note_height);
        let (view, session) = terminal.view_and_session();
        if let Some(session) = session {
            view.set_style(self.settings.font_size, self.theme.terminal, session);
            let mut content = ui.new_child(UiBuilder::new().id_salt("terminal").max_rect(inner));
            let response = view.show(&mut content, session);
            if focused && !covered && !ended && !response.has_focus() {
                response.request_focus();
            } else if covered || (!focused && response.has_focus()) {
                response.surrender_focus();
            }
            if !llmdesk_term::takes_mouse(ui, session) {
                response.context_menu(|ui| terminal_menu(ui, id, session, response.id, self.theme, actions));
            }
        }
        if ended || terminal.error().is_some() {
            let enter = focused && !covered && ui.input_mut(|i| i.consume_key(Modifiers::NONE, Key::Enter));
            ended_note(ui, rect, (id, terminal), self.theme, enter, actions);
        }
    }

    fn show_toast(&mut self, ctx: &Context) {
        let Some(toast) = &self.toast else { return };
        let left = toast.until.saturating_duration_since(Instant::now());
        if left.is_zero() {
            self.toast = None;
            return;
        }
        ctx.request_repaint_after(left);
        let area = egui::Area::new(Id::unique("toast")).order(Order::Foreground).interactable(false);
        area.anchor(egui::Align2::CENTER_BOTTOM, vec2(0.0, -110.0)).show(ctx, |ui| {
            let frame = Frame::new().fill(self.theme.raised).stroke(Stroke::new(1.0, self.theme.line));
            frame.corner_radius(10).inner_margin(Margin::symmetric(16, 10)).show(ui, |ui| {
                ui.set_max_width(460.0);
                ui.label(&toast.text);
            });
        });
    }

    fn overlays(&mut self, ctx: &Context) {
        self.follow_theme(ctx);
        self.search_inside(ctx);
        if let Some(palette) = &mut self.palette {
            match palette.show(ctx, self.theme, self.motion) {
                Outcome::Open => {}
                Outcome::Dismissed => self.palette = None,
                Outcome::Chosen { action, split } => {
                    self.palette = None;
                    if split {
                        self.palette_place = Place::Split(Axis::Row);
                    }
                    let place = self.palette_place;
                    let action = match action {
                        Action::OpenTerminal(launch, _) => Action::OpenTerminal(launch, place),
                        Action::OpenSession(id, _) => Action::OpenSession(id, place),
                        Action::OpenFound(id, words, _) => Action::OpenFound(id, words, place),
                        Action::BrowseFolder(kind, _) => Action::BrowseFolder(kind, place),
                        other => other,
                    };
                    self.request(ctx, action);
                }
            }
        }
        self.show_prompt(ctx);
        let Some(dialog) = &self.dialog else { return };
        let (mut confirmed, mut cancelled) = (false, false);
        let modal = egui::Modal::new(Id::unique("question")).frame(modal_frame(ctx)).show(ctx, |ui| {
            ui.set_width(380.0);
            ui.label(RichText::new(&dialog.title).font(llmdesk_rich::bold(17.0)));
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

    fn show_prompt(&mut self, ctx: &Context) {
        let Some(prompt) = &mut self.prompt else { return };
        let (mut confirmed, mut cancelled) = (false, false);
        let modal = egui::Modal::new(Id::unique("name")).frame(modal_frame(ctx)).show(ctx, |ui| {
            ui.set_width(340.0);
            ui.label(RichText::new(prompt.title).font(llmdesk_rich::bold(17.0)));
            ui.add_space(6.0);
            let edit = TextEdit::singleline(&mut prompt.text).desired_width(f32::INFINITY).margin(vec2(10.0, 8.0));
            let edit = ui.add(edit.hint_text("Name"));
            text_menu(&edit, &prompt.text, self.theme, |_| {});
            if std::mem::take(&mut prompt.just_opened) {
                edit.request_focus();
            }
            confirmed = edit.lost_focus() && ui.input(|i| i.key_pressed(Key::Enter));
            ui.add_space(10.0);
            ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                confirmed |= primary_button(ui, "OK", self.theme).clicked();
                cancelled = ui.button("Cancel").clicked();
            });
        });
        if confirmed {
            let prompt = self.prompt.take().expect("checked above");
            self.name(prompt.naming, &prompt.text);
        } else if cancelled || modal.should_close() {
            self.prompt = None;
        }
    }

    // ---- titles ----

    /// What an agent in a terminal calls its work, else the title of its session, else kind and folder.
    pub(super) fn pane_title(&self, pane: &Pane) -> String {
        let terminal = match pane {
            Pane::Chat(chat) => return self.title_of(&chat.id),
            Pane::File(file) => {
                let mark = if file.view.is_unsaved() { "• " } else { "" };
                let path = &file.view.path;
                // All skills have the same file name.
                let named = if path.ends_with("SKILL.md") { path.parent().unwrap_or(path) } else { path };
                return format!("{mark}{}", paths::short_name(named));
            }
            Pane::Terminal(terminal) => terminal,
        };
        let session = || terminal.launch.session.as_deref().map(|id| self.title_of(id));
        let session = || session().filter(|title| title != "New conversation");
        terminal.own_title().or_else(session).unwrap_or_else(|| terminal.default_title())
    }

    /// The most urgent status in a tab.
    fn tab_badge(&self, tab: &Tab) -> Badge {
        let statuses = self.statuses();
        let panes = layout::panes(&tab.layout);
        let badges = panes.iter().filter_map(|id| self.panes.get(id)?.id()).map(|id| statuses.badge(id));
        let badges: Vec<Badge> = badges.collect();
        let order = [Badge::Waiting, Badge::Ready, Badge::Working];
        order.into_iter().find(|badge| badges.contains(badge)).unwrap_or(Badge::None)
    }

    fn tab_info(&self, tab: &Tab) -> tabs::TabInfo {
        // A file beside a conversation belongs to it, so the tab keeps its name.
        let work = || layout::panes(&tab.layout).into_iter().find(|id| self.panes[id].file().is_none());
        let shown = if self.panes[&tab.focus].file().is_some() { work().unwrap_or(tab.focus) } else { tab.focus };
        let pane = &self.panes[&shown];
        let (title, id) = (self.pane_title(pane), pane.id().map(str::to_owned));
        tabs::TabInfo { key: tab.key, title, kind: pane.kind(), badge: self.tab_badge(tab), id }
    }

    fn space_info(&self, space: &Space) -> tabs::SpaceInfo {
        let badges: Vec<Badge> = space.tabs.iter().map(|tab| self.tab_badge(tab)).collect();
        let order = [Badge::Waiting, Badge::Ready, Badge::Working];
        let badge = order.into_iter().find(|badge| badges.contains(badge)).unwrap_or(Badge::None);
        tabs::SpaceInfo { name: space.name.clone(), tabs: space.tabs.len(), badge }
    }
}

fn terminal_menu(ui: &mut Ui, id: PaneId, session: &Session, view: Id, theme: &Theme, actions: &mut Vec<Action>) {
    menu_width(ui);
    if llmdesk_term::selected(session).is_some() && menu_item(ui, icons::COPY, "Copy", theme) {
        llmdesk_term::copy_selection(ui, session);
    }
    if menu_item(ui, icons::PASTE, "Paste", theme) {
        ui.memory_mut(|memory| memory.request_focus(view));
        ui.ctx().send_viewport_cmd(ViewportCommand::RequestPaste);
    }
    ui.separator();
    if menu_item(ui, icons::SPLIT, "New terminal beside it", theme) {
        actions.push(Action::Split(Axis::Row));
    }
    if menu_item(ui, icons::SPLIT, "New terminal below it", theme) {
        actions.push(Action::Split(Axis::Column));
    }
    if menu_item(ui, icons::CLOSE, "Close", theme) {
        actions.push(Action::ClosePane(id));
    }
}

/// Marks a pane that takes the file being dragged over it. Returns the file once it is dropped.
fn dropped_file(ui: &Ui, rect: Rect, pane: &Pane, theme: &Theme) -> Option<std::path::PathBuf> {
    let over = || ui.ctx().pointer_interact_pos().is_some_and(|at| rect.contains(at));
    if matches!(pane, Pane::File(_)) || !DragAndDrop::has_payload_of_type::<DraggedFile>(ui.ctx()) || !over() {
        return None;
    }
    ui.painter().rect_filled(rect, 8.0, theme.accent.gamma_multiply(0.08));
    ui.painter().rect_stroke(rect, 8.0, Stroke::new(1.5, theme.accent), StrokeKind::Inside);
    let dropped = ui.input(|i| i.pointer.any_released());
    let file = dropped.then(|| DragAndDrop::take_payload::<DraggedFile>(ui.ctx())).flatten()?;
    Some(file.0.clone())
}

fn modal_frame(ctx: &Context) -> Frame {
    Frame::popup(&ctx.global_style()).inner_margin(22).corner_radius(12)
}

/// Shown when a program ended or could not start.
fn ended_note(
    ui: &mut Ui,
    rect: Rect,
    (id, terminal): (PaneId, &Terminal),
    theme: &Theme,
    enter: bool,
    actions: &mut Vec<Action>,
) {
    if let Some(error) = terminal.error() {
        let area = rect.shrink(16.0).with_max_y(rect.bottom() - 52.0);
        let mut ui = ui.new_child(UiBuilder::new().id_salt("error").max_rect(area));
        ui.label(RichText::new("This session could not start").size(16.0));
        ui.add(Label::new(RichText::new(error).color(theme.dim)).wrap());
    }
    let bar = Rect::from_min_max(pos2(rect.left() + 12.0, rect.bottom() - 44.0), rect.max - vec2(12.0, 8.0));
    let mut ui = ui.new_child(UiBuilder::new().id_salt("ended").max_rect(bar));
    ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
        if ui.button("Close").clicked() {
            actions.push(Action::ClosePane(id));
        }
        let label =
            if terminal.launch.kind.is_agent() && terminal.error().is_none() { "Continue" } else { "Start again" };
        if ui.button(RichText::new(label).color(theme.accent)).clicked() || enter {
            actions.push(Action::RestartPane(id));
        }
        ui.with_layout(Layout::left_to_right(Align::Center), |ui| {
            if terminal.error().is_none() {
                let text = format!("{} has ended.", terminal.launch.kind.label());
                ui.add(Label::new(RichText::new(text).color(theme.dim)).truncate());
            }
        });
    });
}
