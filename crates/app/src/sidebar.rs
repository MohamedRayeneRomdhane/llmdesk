//! Projects and their conversations, whoever took part in them.

use std::collections::HashSet;

use egui::{
    Align2, FontId, Id, Painter, Pos2, Rect, Response, ScrollArea, Sense, Stroke, StrokeKind, Ui, Vec2, pos2, vec2,
};
use llmdesk_core::launch::{Kind, Launch};
use llmdesk_core::organize::{Entry, Home, Section};
use llmdesk_core::store::Axis;
use llmdesk_core::{paths, time};
use llmdesk_rich::bold;

use crate::app::{Action, Mark, Naming, Place};
use crate::icons;
use crate::library::age;
use crate::status::{Badge, Statuses, kind_badge};
use crate::theme::Theme;
use crate::widgets::{
    dim, elided_font, icon_button, icon_button_at, line, menu_danger, menu_item, menu_width, submenu, symbol,
};

pub const WIDTH: f32 = 272.0;
const ROW: f32 = 31.0;
/// Entries of a project before "more" must be clicked, besides pinned and busy ones.
const RECENT: usize = 5;
/// Projects that start out open.
const OPEN: usize = 3;

pub struct Content<'a> {
    pub sections: &'a [Section],
    pub archive: &'a [Entry],
    pub statuses: Statuses<'a>,
    /// The conversation in the focused pane.
    pub current: Option<&'a str>,
    /// The shell for terminals.
    pub shell: Kind,
    /// All past sessions have been read.
    pub loaded: bool,
}

#[derive(Default)]
pub struct Sidebar {
    /// Projects that show all their entries.
    complete: HashSet<String>,
    archive_open: bool,
}

#[derive(Clone)]
enum Dragged {
    Session(String),
    Project(Home),
}

enum Row<'a> {
    Project(&'a Section, bool),
    Entry(&'a Entry),
    More(&'a Section, usize),
    Archive(usize),
    Archived(&'a Entry),
}

impl Sidebar {
    pub fn show(&mut self, ui: &mut Ui, content: &Content<'_>, theme: &Theme) -> Vec<Action> {
        let mut actions = Vec::new();
        ui.spacing_mut().item_spacing = vec2(0.0, 0.0);
        top(ui, theme, &mut actions);

        let rows = self.rows(content);
        if rows.is_empty() {
            let text = if content.loaded { "Your conversations will appear here." } else { "Reading sessions…" };
            ui.horizontal(|ui| {
                ui.add_space(14.0);
                ui.label(dim(text, theme));
            });
            return actions;
        }
        // Only visible rows are laid out, so the length of the list does not matter.
        let list = ScrollArea::vertical().id_salt("projects").auto_shrink([false, false]);
        list.show_rows(ui, ROW, rows.len(), |ui, range| {
            for row in &rows[range] {
                match row {
                    Row::Project(section, open) => project(ui, section, *open, content, theme, &mut actions),
                    Row::Entry(entry) => session(ui, entry, false, content, theme, &mut actions),
                    Row::Archived(entry) => session(ui, entry, true, content, theme, &mut actions),
                    Row::More(section, count) => {
                        if small_row(ui, &format!("Show {count} more"), theme) {
                            self.complete.insert(key(&section.home));
                        }
                    }
                    Row::Archive(count) => {
                        if archive(ui, *count, self.archive_open, theme, &mut actions) {
                            self.archive_open ^= true;
                        }
                    }
                }
            }
        });
        actions
    }

    fn rows<'a>(&self, content: &Content<'a>) -> Vec<Row<'a>> {
        let mut rows = Vec::new();
        for (index, section) in content.sections.iter().enumerate() {
            let is_current = |entry: &Entry| content.current == Some(entry.id.as_str());
            let open = section.open.unwrap_or_else(|| {
                index < OPEN || section.pinned || section.is_live() || section.entries.iter().any(is_current)
            });
            rows.push(Row::Project(section, open));
            if !open {
                continue;
            }
            let count = section.entries.len();
            let shown = if self.complete.contains(&key(&section.home)) { count } else { section.short_list(RECENT) };
            rows.extend(section.entries[..shown].iter().map(Row::Entry));
            rows.extend(section.entries[shown..].iter().filter(|entry| is_current(entry)).map(Row::Entry));
            if shown < count {
                rows.push(Row::More(section, count - shown));
            }
        }
        if !content.archive.is_empty() {
            rows.push(Row::Archive(content.archive.len()));
            if self.archive_open {
                rows.extend(content.archive.iter().map(Row::Archived));
            }
        }
        rows
    }
}

fn key(home: &Home) -> String {
    format!("{home:?}")
}

fn top(ui: &mut Ui, theme: &Theme, actions: &mut Vec<Action>) {
    ui.add_space(6.0);
    ui.horizontal(|ui| {
        ui.add_space(8.0);
        ui.spacing_mut().item_spacing.x = 4.0;
        let width = ui.available_width() - 2.0 * 32.0 - 8.0;
        let (rect, response) = ui.allocate_exact_size(vec2(width, 32.0), Sense::click());
        let lit = response.hovered() || response.has_focus();
        ui.painter().rect_filled(rect, 8.0, theme.highlight(if lit { 1.5 } else { 0.9 }));
        let center = rect.center().y;
        symbol(ui.painter(), pos2(rect.left() + 17.0, center), icons::ADD, 13.0, theme.accent);
        line(ui.painter(), pos2(rect.left() + 32.0, center), "New conversation", 13.5, theme.text, width - 36.0);
        response.widget_info(|| egui::WidgetInfo::labeled(egui::Role::Button, true, "New conversation"));
        if response.on_hover_text("Ctrl+N").clicked() {
            actions.push(Action::NewChat(None));
        }
        if icon_button(ui, icons::SEARCH, "Search everything (Ctrl+K)", theme).clicked() {
            actions.push(Action::OpenPalette);
        }
        let hint = "New group, for conversations that belong together but not to one folder";
        if icon_button(ui, icons::GROUP, hint, theme).clicked() {
            actions.push(Action::Name(Naming::Group(None)));
        }
    });
    ui.add_space(6.0);
}

/// Marks the row that a dragged entry would land on.
fn drop_target(ui: &Ui, rect: Rect, response: &Response, theme: &Theme) {
    if response.dnd_hover_payload::<Dragged>().is_some() {
        let stroke = Stroke::new(1.5, theme.accent);
        ui.painter().rect_stroke(rect.shrink2(vec2(5.0, 1.0)), 6.0, stroke, StrokeKind::Inside);
    }
}

/// What is being dragged follows the pointer.
fn drag_label(ui: &Ui, response: &Response, text: &str, theme: &Theme) {
    if !response.dragged() {
        return;
    }
    let Some(pointer) = ui.ctx().pointer_interact_pos() else { return };
    let painter = ui.ctx().layer_painter(egui::LayerId::new(egui::Order::Tooltip, Id::unique("dragged")));
    let text = elided_font(&painter, text, FontId::proportional(13.0), theme.text, 200.0);
    let rect = Rect::from_min_size(pointer + vec2(12.0, 6.0), text.size() + vec2(16.0, 10.0));
    painter.rect(rect, 6.0, theme.raised, Stroke::new(1.0, theme.line), StrokeKind::Inside);
    painter.galley(rect.min + vec2(8.0, 5.0), text, theme.text);
}

fn project(
    ui: &mut Ui,
    section: &Section,
    open: bool,
    content: &Content<'_>,
    theme: &Theme,
    actions: &mut Vec<Action>,
) {
    let (rect, response) = ui.allocate_exact_size(vec2(ui.available_width(), ROW), Sense::click_and_drag());
    response.dnd_set_drag_payload(Dragged::Project(section.home.clone()));
    drag_label(ui, &response, &section.name, theme);
    drop_target(ui, rect, &response, theme);
    if let Some(dragged) = response.dnd_release_payload::<Dragged>() {
        match &*dragged {
            Dragged::Session(id) => actions.push(Action::Mark(id.clone(), Mark::Home(Some(section.home.clone())))),
            Dragged::Project(home) if *home != section.home => {
                actions.push(Action::Merge(home.clone(), section.home.clone()));
            }
            Dragged::Project(_) => {}
        }
    }
    let menu_open = response.context_menu_opened();
    let hovered = ui.rect_contains_pointer(rect) && !response.dragged() || menu_open;
    let (painter, center) = (ui.painter_at(rect), rect.center().y);
    if hovered {
        painter.rect_filled(rect.shrink2(vec2(5.0, 1.0)), 6.0, theme.highlight(0.6));
    }
    let chevron = if open { icons::CHEVRON_DOWN } else { icons::CHEVRON_RIGHT };
    symbol(&painter, pos2(rect.left() + 17.0, center), chevron, 8.5, theme.dim);
    let which = match (&section.home, open) {
        (Home::Group(_), _) => icons::GROUP,
        (Home::Folder(_), true) => icons::FOLDER_OPEN,
        (Home::Folder(_), false) => icons::FOLDER,
    };
    symbol(&painter, pos2(rect.left() + 34.0, center), which, 13.0, theme.dim);

    let mut right = rect.right() - 10.0;
    if hovered {
        let mut button = |which: &str, hint: &str| {
            let rect = Rect::from_center_size(pos2(right - 12.0, center), Vec2::splat(24.0));
            right -= 26.0;
            let id = Id::unique(("project", key(&section.home), which));
            icon_button_at(ui, rect, id, which, hint, theme)
        };
        if button(icons::ADD, "New conversation here").clicked() {
            actions.push(Action::NewChat(section.cwd.clone()));
        }
        let more = button(icons::MORE, "More");
        egui::Popup::menu(&more).show(|ui| project_menu(ui, section, content, theme, actions));
    } else {
        // A closed project still tells when something inside needs the user.
        let badges = section.entries.iter().map(|entry| content.statuses.badge(&entry.id));
        let count = |wanted: Badge| badges.clone().filter(|badge| *badge == wanted).count();
        let counts = [(Badge::Waiting, theme.accent), (Badge::Ready, theme.good), (Badge::Working, theme.dim)];
        match counts.into_iter().find(|(badge, _)| !open && count(*badge) > 0) {
            Some((badge, color)) => {
                let at = pos2(right - 8.0, center);
                painter.circle_filled(at, 8.0, color);
                let ink = if theme.dark { theme.chrome } else { theme.raised };
                let text = count(badge).to_string();
                painter.text(at, Align2::CENTER_CENTER, text, FontId::proportional(11.0), ink);
                right -= 22.0;
            }
            None if !open => {
                let text = section.entries.len().to_string();
                let at = pos2(right - 4.0, center);
                painter.text(at, Align2::RIGHT_CENTER, text, FontId::proportional(12.0), theme.dim);
                right -= 26.0;
            }
            None => {}
        }
        if section.pinned {
            symbol(&painter, pos2(right - 8.0, center), icons::PINNED, 10.0, theme.dim);
            right -= 18.0;
        }
    }
    let left = rect.left() + 48.0;
    let name = elided_font(&painter, &section.name, bold(13.0), theme.text, right - left - 4.0);
    painter.galley(pos2(left, center - name.size().y / 2.0), name, theme.text);

    response.context_menu(|ui| project_menu(ui, section, content, theme, actions));
    if response.clicked() {
        actions.push(Action::OpenProject(section.home.clone(), !open));
    }
    if let Home::Folder(folder) = &section.home {
        response.on_hover_text(folder.display().to_string());
    }
}

fn project_menu(ui: &mut Ui, section: &Section, content: &Content<'_>, theme: &Theme, actions: &mut Vec<Action>) {
    menu_width(ui);
    let home = || section.home.clone();
    if menu_item(ui, icons::ADD, "New conversation here", theme) {
        actions.push(Action::NewChat(section.cwd.clone()));
    }
    if let Some(cwd) = &section.cwd {
        if menu_item(ui, icons::TERMINAL, "Open a terminal here", theme) {
            actions.push(Action::OpenTerminal(Launch::new(content.shell, cwd), Place::Tab));
        }
        if menu_item(ui, icons::FOLDER_OPEN, "Show in Explorer", theme) {
            actions.push(Action::OpenPath(cwd.clone()));
        }
    }
    ui.separator();
    let (which, text) = if section.pinned { (icons::UNPIN, "Unpin") } else { (icons::PIN, "Pin to the top") };
    if menu_item(ui, which, text, theme) {
        actions.push(Action::PinProject(home(), !section.pinned));
    }
    if menu_item(ui, icons::RENAME, "Rename…", theme) {
        actions.push(Action::Name(Naming::Project(home(), section.name.clone())));
    }
    let others = content.sections.iter().filter(|other| other.home != section.home);
    if others.clone().next().is_some() {
        submenu(ui, icons::MERGE, "Merge into", theme, |ui| {
            menu_width(ui);
            for other in others.take(15) {
                if menu_item(ui, icons::FOLDER, &other.name, theme) {
                    actions.push(Action::Merge(home(), other.home.clone()));
                }
            }
        });
    }
    for folder in &section.merged {
        if menu_item(ui, icons::SPLIT, &format!("Separate {}", paths::short_name(folder)), theme) {
            actions.push(Action::Separate(folder.clone()));
        }
    }
    if matches!(section.home, Home::Group(_)) && menu_item(ui, icons::CLOSE, "Remove group, keep its contents", theme) {
        actions.push(Action::RemoveGroup(home()));
    }
}

fn session(
    ui: &mut Ui,
    entry: &Entry,
    archived: bool,
    content: &Content<'_>,
    theme: &Theme,
    actions: &mut Vec<Action>,
) {
    let (rect, response) = ui.allocate_exact_size(vec2(ui.available_width(), ROW), Sense::click_and_drag());
    response.dnd_set_drag_payload(Dragged::Session(entry.id.clone()));
    drag_label(ui, &response, &entry.title, theme);
    let current = content.current == Some(entry.id.as_str());
    let hovered = ui.rect_contains_pointer(rect) && !response.dragged() || response.context_menu_opened();
    let (painter, center) = (ui.painter_at(rect), rect.center().y);
    let row = rect.shrink2(vec2(5.0, 1.0));
    if current || hovered {
        painter.rect_filled(row, 6.0, theme.highlight(if current { 1.2 } else { 0.6 }));
    }
    if current {
        painter.rect_filled(row.with_max_x(row.left() + 3.0).shrink2(vec2(0.0, 6.0)), 1.5, theme.accent);
    }
    let badge = content.statuses.badge(&entry.id);
    kind_badge(&painter, pos2(rect.left() + 35.0, center), entry.kind, badge, theme.chrome, theme);

    let mut right = rect.right() - 12.0;
    if hovered {
        let button = Rect::from_center_size(pos2(right - 10.0, center), Vec2::splat(24.0));
        let id = Id::unique(("session", &entry.id, "more"));
        let more = icon_button_at(ui, button, id, icons::MORE, "More", theme);
        egui::Popup::menu(&more).show(|ui| session_menu(ui, entry, archived, content, theme, actions));
        right -= 24.0;
    } else {
        let (text, color) = match badge {
            Badge::Waiting => ("needs you".to_owned(), theme.accent),
            Badge::Working => (time::short(content.statuses.elapsed(&entry.id)), theme.dim),
            Badge::Ready => ("done".to_owned(), theme.good),
            Badge::Open | Badge::None => (age(entry.modified), theme.dim),
        };
        let font = FontId::proportional(12.0);
        right = painter.text(pos2(right, center), Align2::RIGHT_CENTER, text, font, color).left();
        if entry.pinned {
            symbol(&painter, pos2(right - 10.0, center), icons::PINNED, 9.0, theme.dim);
            right -= 18.0;
        }
    }
    let left = rect.left() + 52.0;
    let strong = matches!(badge, Badge::Waiting | Badge::Ready);
    let font = if strong { bold(13.5) } else { FontId::proportional(13.5) };
    let title = elided_font(&painter, &entry.title, font, theme.text, right - left - 8.0);
    let cut = title.elided;
    painter.galley(pos2(left, center - title.size().y / 2.0), title, theme.text);

    response.context_menu(|ui| session_menu(ui, entry, archived, content, theme, actions));
    if response.clicked() {
        actions.push(Action::OpenSession(entry.id.clone(), Place::Tab));
    }
    let activity = match badge {
        Badge::None => String::new(),
        Badge::Open => "Open in another window".to_owned(),
        _ => content.statuses.activity(&entry.id),
    };
    if cut || !activity.is_empty() {
        let break_line = if activity.is_empty() { "" } else { "\n" };
        response.on_hover_text(format!("{}{break_line}{activity}", entry.title));
    }
}

fn session_menu(
    ui: &mut Ui,
    entry: &Entry,
    archived: bool,
    content: &Content<'_>,
    theme: &Theme,
    actions: &mut Vec<Action>,
) {
    menu_width(ui);
    let id = || entry.id.clone();
    if menu_item(ui, icons::CHAT, "Open", theme) {
        actions.push(Action::OpenSession(id(), Place::Tab));
    }
    if menu_item(ui, icons::SIDEBAR, "Open beside the current one", theme) {
        actions.push(Action::OpenSession(id(), Place::Split(Axis::Row)));
    }
    ui.separator();
    if menu_item(ui, icons::RENAME, "Rename…", theme) {
        actions.push(Action::Name(Naming::Session(id())));
    }
    let (which, text) = if entry.pinned { (icons::UNPIN, "Unpin") } else { (icons::PIN, "Pin to the top") };
    if menu_item(ui, which, text, theme) {
        actions.push(Action::Mark(id(), Mark::Pinned(!entry.pinned)));
    }
    submenu(ui, icons::FOLDER, "Move to", theme, |ui| {
        menu_width(ui);
        if menu_item(ui, icons::FOLDER, "Its own folder", theme) {
            actions.push(Action::Mark(id(), Mark::Home(None)));
        }
        for section in content.sections.iter().filter(|section| !section.entries.contains(entry)).take(15) {
            let which = if matches!(section.home, Home::Group(_)) { icons::GROUP } else { icons::FOLDER };
            if menu_item(ui, which, &section.name, theme) {
                actions.push(Action::Mark(id(), Mark::Home(Some(section.home.clone()))));
            }
        }
        if menu_item(ui, icons::ADD, "New group…", theme) {
            actions.push(Action::Name(Naming::Group(Some(id()))));
        }
    });
    let text = if archived { "Take out of the archive" } else { "Archive" };
    if menu_item(ui, icons::ARCHIVE, text, theme) {
        actions.push(Action::Mark(id(), Mark::Archived(!archived)));
    }
    if menu_item(ui, icons::COPY, "Copy session ID", theme) {
        ui.ctx().copy_text(entry.id.clone());
    }
    if content.statuses.chats.metas.iter().any(|meta| meta.id == entry.id) {
        ui.separator();
        if menu_danger(ui, icons::DELETE, "Delete…", theme) {
            actions.push(Action::DeleteChat(id()));
        }
    }
}

/// Returns whether it was clicked.
fn archive(ui: &mut Ui, count: usize, open: bool, theme: &Theme, actions: &mut Vec<Action>) -> bool {
    let (rect, response) = ui.allocate_exact_size(vec2(ui.available_width(), ROW), Sense::click());
    drop_target(ui, rect, &response, theme);
    if let Some(dragged) = response.dnd_release_payload::<Dragged>()
        && let Dragged::Session(id) = &*dragged
    {
        actions.push(Action::Mark(id.clone(), Mark::Archived(true)));
    }
    let (painter, center) = (ui.painter(), rect.center().y);
    if response.hovered() {
        painter.rect_filled(rect.shrink2(vec2(5.0, 1.0)), 6.0, theme.highlight(0.6));
    }
    let chevron = if open { icons::CHEVRON_DOWN } else { icons::CHEVRON_RIGHT };
    symbol(painter, pos2(rect.left() + 17.0, center), chevron, 8.5, theme.dim);
    symbol(painter, pos2(rect.left() + 34.0, center), icons::ARCHIVE, 13.0, theme.dim);
    line(painter, pos2(rect.left() + 48.0, center), &format!("Archive ({count})"), 13.0, theme.dim, 150.0);
    response.clicked()
}

fn small_row(ui: &mut Ui, text: &str, theme: &Theme) -> bool {
    let (rect, response) = ui.allocate_exact_size(vec2(ui.available_width(), ROW), Sense::click());
    let color = if response.hovered() { theme.text } else { theme.dim };
    let at = pos2(rect.left() + 52.0, rect.center().y);
    ui.painter().text(at, Align2::LEFT_CENTER, text, FontId::proportional(12.5), color);
    response.clicked()
}

/// Where a subagent or agent stands, for the activity panel.
pub fn status_dot(painter: &Painter, center: Pos2, agent: &llmdesk_core::agents::Agent, theme: &Theme) {
    use llmdesk_core::agents::Status;
    match agent.status {
        Status::Idle => {
            painter.circle_stroke(center, 3.5, Stroke::new(1.5, theme.dim));
        }
        Status::Working => {
            painter.circle_filled(center, 4.5, theme.kind(agent.info.kind));
        }
        Status::Waiting(_) => {
            painter.circle_filled(center, 7.0, theme.accent);
            painter.vline(center.x, center.y - 4.0..=center.y + 1.0, Stroke::new(1.8, theme.chrome));
            painter.circle_filled(center + vec2(0.0, 3.3), 1.1, theme.chrome);
        }
        Status::Finished => symbol(painter, center, icons::CHECK, 10.0, theme.dim),
    }
}
