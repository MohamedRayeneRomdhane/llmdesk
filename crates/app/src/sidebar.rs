//! The panel on the left: running agents, past sessions and usage limits.

use egui::{Align2, Color32, FontId, Id, Painter, Pos2, ScrollArea, Sense, Stroke, Ui, UiBuilder, pos2, vec2};
use llmdesk_core::agents::{Agent, Agents, Status};
use llmdesk_core::history::SessionInfo;
use llmdesk_core::launch::{Kind, Launch};
use llmdesk_core::store::Axis;
use llmdesk_core::{paths, time};

use crate::app::{Action, Place};
use crate::command::elided;
use crate::library::{Library, age, same_folder};
use crate::meters::Meters;
use crate::theme::{Motion, Theme};

const ROW: f32 = 30.0;
const AGENT_ROW: f32 = 44.0;
pub const HELPER_ROW: f32 = 26.0;
const MARGIN: f32 = 14.0;

pub struct Content<'a> {
    pub library: &'a Library,
    pub agents: &'a Agents,
    pub meters: &'a Meters,
    /// The agent in the activity panel or the focused pane.
    pub selected: Option<&'a str>,
}

enum Row<'a> {
    Folder(&'a SessionInfo),
    Session(&'a SessionInfo),
}

pub fn show(ui: &mut Ui, content: &Content<'_>, theme: &Theme, motion: Motion) -> Vec<Action> {
    let mut actions = Vec::new();
    ui.spacing_mut().item_spacing = vec2(0.0, 0.0);
    let area = ui.available_rect_before_wrap();
    let (rest, meters) = area.split_top_bottom_at_y(area.bottom() - content.meters.height());
    if content.meters.height() > 0.0 {
        let mut ui = ui.new_child(UiBuilder::new().id_salt("meters").max_rect(meters));
        if content.meters.show(&mut ui, theme, motion) {
            actions.push(Action::RefreshUsage);
        }
    }
    let mut ui = ui.new_child(UiBuilder::new().id_salt("sessions").max_rect(rest));
    running(&mut ui, content, theme, motion, &mut actions);
    past(&mut ui, content, theme, motion, &mut actions);
    actions
}

fn heading(ui: &mut Ui, text: &str, theme: &Theme) {
    let (rect, _) = ui.allocate_exact_size(vec2(ui.available_width(), 34.0), Sense::hover());
    let at = pos2(rect.left() + MARGIN, rect.center().y);
    ui.painter().text(at, Align2::LEFT_CENTER, text, FontId::proportional(13.0), theme.dim);
}

// ---- running agents ----

fn running(ui: &mut Ui, content: &Content<'_>, theme: &Theme, motion: Motion, actions: &mut Vec<Action>) {
    let mut rows = Vec::new();
    for session in content.agents.sessions() {
        rows.push((session, 0));
        active_helpers(content.agents, &session.info.id, 1, &mut rows);
    }
    if rows.is_empty() {
        return;
    }
    heading(ui, "Running", theme);
    let most = ui.available_height() * 0.5;
    ScrollArea::vertical().id_salt("running").max_height(most).auto_shrink([false, true]).show(ui, |ui| {
        for (agent, depth) in rows {
            let selected = content.selected == Some(agent.info.id.as_str());
            actions.extend(agent_row(ui, agent, depth, selected, theme, motion));
        }
    });
    ui.add_space(4.0);
}

/// Finished ones are only listed in the activity panel.
fn active_helpers<'a>(agents: &'a Agents, id: &'a str, depth: usize, rows: &mut Vec<(&'a Agent, usize)>) {
    for child in agents.children(id) {
        if child.is_active() {
            rows.push((child, depth));
        }
        active_helpers(agents, &child.info.id, depth + 1, rows);
    }
}

/// One agent. Subagents take a single line.
pub fn agent_row(
    ui: &mut Ui,
    agent: &Agent,
    depth: usize,
    selected: bool,
    theme: &Theme,
    motion: Motion,
) -> Option<Action> {
    let info = &agent.info;
    let helper = info.parent.is_some();
    let height = if helper { HELPER_ROW } else { AGENT_ROW };
    let (rect, response) = ui.allocate_exact_size(vec2(ui.available_width(), height), Sense::click());
    let painter = ui.painter_at(rect);
    let id = ui.scope_id().with(("agent", &info.id));
    let strength = motion.toggle(ui.ctx(), id, selected || response.hovered());
    let fill = theme.highlight(strength * if selected { 1.0 } else { 0.8 });
    painter.rect_filled(rect.shrink2(vec2(6.0, 1.0)), 6.0, fill);

    let left = rect.left() + MARGIN + depth as f32 * 14.0;
    let right = rect.right() - MARGIN;
    let line = if helper { rect.center().y } else { rect.top() + 14.0 };
    status_dot(&painter, pos2(left + 4.0, line), agent, theme);
    let text = left + 18.0;

    // Idle agents show since when, busy ones how long the current step takes.
    let clock = if agent.is_active() { time::short(agent.elapsed()) } else { age(agent.since) };
    let at = pos2(right, line);
    let clock = painter.text(at, Align2::RIGHT_CENTER, clock, FontId::proportional(12.0), theme.dim);

    let color = if agent.status == Status::Finished { theme.dim } else { theme.text };
    let size = if helper { 12.5 } else { 13.5 };
    let title = elided(&painter, &info.title, size, color, clock.left() - 8.0 - text);
    painter.galley(pos2(text, line - title.size().y / 2.0), title, color);
    if !helper {
        let activity = match agent.status {
            Status::Idle => format!("Idle in {}", paths::short_name(&info.cwd)),
            _ => agent.activity(),
        };
        let color = if matches!(agent.status, Status::Waiting(_)) { theme.accent } else { theme.dim };
        let activity = elided(&painter, &activity, 12.0, color, right - text);
        painter.galley(pos2(text, rect.top() + 31.0 - activity.size().y / 2.0), activity, color);
    }

    let role = info.role.as_deref().unwrap_or(info.kind.label());
    let response = response.on_hover_text(format!("{}\n{role} · {}", info.title, agent.activity()));
    response.clicked().then(|| Action::ShowAgent(info.id.clone()))
}

/// Shape and colour both tell the status, so it does not depend on colour vision.
pub fn status_dot(painter: &Painter, center: Pos2, agent: &Agent, theme: &Theme) {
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
        Status::Finished => {
            let stroke = Stroke::new(1.5, theme.dim);
            painter.line_segment([center + vec2(-3.5, 0.0), center + vec2(-1.0, 2.5)], stroke);
            painter.line_segment([center + vec2(-1.0, 2.5), center + vec2(3.5, -3.0)], stroke);
        }
    }
}

// ---- past sessions ----

/// Grouped by folder, the most recently used folder first.
fn past(ui: &mut Ui, content: &Content<'_>, theme: &Theme, motion: Motion, actions: &mut Vec<Action>) {
    let library = content.library;
    heading(ui, "Past sessions", theme);
    let rows = rows(library.sessions.iter().filter(|session| content.agents.get(&session.id).is_none()));
    if rows.is_empty() {
        let text = if library.loaded { "Sessions you start will appear here." } else { "Reading sessions…" };
        ui.horizontal(|ui| {
            ui.add_space(MARGIN);
            ui.add(egui::Label::new(egui::RichText::new(text).size(13.0).color(theme.dim)).wrap());
        });
        return;
    }

    // Only visible rows are laid out, so the length of the list does not matter.
    ScrollArea::vertical().id_salt("past").auto_shrink([false, false]).show_rows(ui, ROW, rows.len(), |ui, range| {
        for row in &rows[range] {
            match row {
                Row::Folder(session) => folder_row(ui, session, theme, motion, actions),
                Row::Session(session) => session_row(ui, session, theme, motion, actions),
            }
        }
    });
}

fn folder_row(ui: &mut Ui, session: &SessionInfo, theme: &Theme, motion: Motion, actions: &mut Vec<Action>) {
    let (rect, response) = ui.allocate_exact_size(vec2(ui.available_width(), ROW), Sense::click());
    let painter = ui.painter_at(rect);
    let name = paths::short_name(&session.cwd);
    let galley = elided(&painter, &name, 12.0, theme.dim, rect.width() - 50.0);
    painter.galley(pos2(rect.left() + MARGIN, rect.bottom() - 7.0 - galley.size().y), galley, theme.dim);
    let hover = motion.toggle(ui.ctx(), response.id, response.hovered());
    if hover > 0.0 {
        let color = theme.text.gamma_multiply(hover);
        plus(&painter, pos2(rect.right() - 22.0, rect.bottom() - 14.0), color);
    }
    let response = response.on_hover_text(format!("New Claude session in {}", session.cwd.display()));
    if response.clicked() {
        actions.push(Action::Open(Launch::new(Kind::Claude, &session.cwd), Place::Tab));
    }
}

fn session_row(ui: &mut Ui, session: &SessionInfo, theme: &Theme, motion: Motion, actions: &mut Vec<Action>) {
    let (rect, response) = ui.allocate_exact_size(vec2(ui.available_width(), ROW), Sense::click());
    let painter = ui.painter_at(rect);
    let center = rect.center().y;
    let id = Id::unique(("session", &session.id));
    let hover = motion.toggle(ui.ctx(), id, response.hovered() || response.context_menu_opened());
    painter.rect_filled(rect.shrink2(vec2(6.0, 1.0)), 6.0, theme.highlight(hover * 0.8));

    // Most sessions are Claude's. Only the others are marked.
    let mut left = rect.left() + MARGIN;
    if session.kind != Kind::Claude {
        painter.circle_filled(pos2(left + 3.0, center), 3.0, theme.kind(session.kind));
        left += 12.0;
    }
    let at = pos2(rect.right() - MARGIN, center);
    let font = FontId::proportional(12.0);
    let time = painter.text(at, Align2::RIGHT_CENTER, age(session.modified), font, theme.dim);
    let galley = elided(&painter, &session.title, 13.5, theme.text, time.left() - 10.0 - left);
    let cut = galley.elided;
    painter.galley(pos2(left, center - galley.size().y / 2.0), galley, theme.text);

    let resume = |place| Action::Resume(session.id.clone(), place);
    if response.clicked() {
        actions.push(resume(Place::Tab));
    }
    response.context_menu(|ui| {
        let mut item = |ui: &mut Ui, text: &str, action: Action| {
            if ui.button(text).clicked() {
                actions.push(action);
                ui.close();
            }
        };
        item(ui, "Resume", resume(Place::Tab));
        item(ui, "Resume beside current pane", resume(Place::Split(Axis::Row)));
        if session.kind == Kind::Claude {
            let copy = Launch::fork(&session.id, &session.cwd);
            item(ui, "Continue as a copy", Action::Open(copy, Place::Tab));
        }
        ui.separator();
        if ui.button("Copy session ID").clicked() {
            ui.ctx().copy_text(session.id.clone());
            ui.close();
        }
    });
    if cut {
        response.on_hover_text(&session.title);
    }
}

fn rows<'a>(sessions: impl Iterator<Item = &'a SessionInfo>) -> Vec<Row<'a>> {
    let mut groups: Vec<Vec<&SessionInfo>> = Vec::new();
    for session in sessions {
        match groups.iter_mut().find(|group| same_folder(&group[0].cwd, &session.cwd)) {
            Some(group) => group.push(session),
            None => groups.push(vec![session]),
        }
    }
    let mut rows = Vec::new();
    for group in groups {
        rows.push(Row::Folder(group[0]));
        rows.extend(group.into_iter().map(Row::Session));
    }
    rows
}

pub fn plus(painter: &Painter, center: Pos2, color: Color32) {
    let stroke = Stroke::new(1.4, color);
    painter.hline(center.x - 4.5..=center.x + 4.5, center.y, stroke);
    painter.vline(center.x, center.y - 4.5..=center.y + 4.5, stroke);
}
