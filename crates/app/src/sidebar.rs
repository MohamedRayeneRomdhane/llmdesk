use egui::{Align2, FontId, Id, ScrollArea, Sense, Ui, pos2, vec2};
use llmdesk_core::claude::SessionInfo;
use llmdesk_core::launch::{Kind, Launch};
use llmdesk_core::paths;
use llmdesk_core::store::Axis;

use crate::app::{Action, Place};
use crate::command::elided;
use crate::library::{Library, age, same_folder};
use crate::theme::{Motion, Theme};

const ROW: f32 = 30.0;

enum Row<'a> {
    Folder(&'a SessionInfo),
    Session(&'a SessionInfo),
}

/// Past Claude sessions grouped by folder, the most recently used folder first.
pub fn show(ui: &mut Ui, library: &Library, theme: &Theme, motion: Motion) -> Vec<Action> {
    let mut actions = Vec::new();
    ui.spacing_mut().item_spacing = vec2(0.0, 0.0);
    let (header, _) = ui.allocate_exact_size(vec2(ui.available_width(), 34.0), Sense::hover());
    let left = header.left() + 14.0;
    ui.painter().text(
        pos2(left, header.center().y),
        Align2::LEFT_CENTER,
        "Claude sessions",
        FontId::proportional(13.0),
        theme.dim,
    );

    let rows = rows(&library.sessions);
    if rows.is_empty() {
        let text = if library.loaded { "Sessions you start will appear here." } else { "Reading sessions…" };
        ui.horizontal(|ui| {
            ui.add_space(14.0);
            ui.add(egui::Label::new(egui::RichText::new(text).size(13.0).color(theme.dim)).wrap());
        });
        return actions;
    }

    // Only visible rows are laid out, so the length of the list does not matter.
    ScrollArea::vertical().auto_shrink([false, false]).show_rows(ui, ROW, rows.len(), |ui, range| {
        for row in &rows[range] {
            let (rect, response) = ui.allocate_exact_size(vec2(ui.available_width(), ROW), Sense::click());
            let painter = ui.painter_at(rect);
            let center = rect.center().y;
            match row {
                Row::Folder(session) => {
                    let name = paths::short_name(&session.cwd);
                    let galley = elided(&painter, &name, 12.0, theme.dim, rect.width() - 50.0);
                    painter.galley(pos2(left, rect.bottom() - 7.0 - galley.size().y), galley, theme.dim);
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
                Row::Session(session) => {
                    let id = Id::unique(("session", &session.id));
                    let hover = motion.toggle(ui.ctx(), id, response.hovered() || response.context_menu_opened());
                    painter.rect_filled(rect.shrink2(vec2(6.0, 1.0)), 6.0, theme.highlight(hover * 0.8));
                    let time = painter.text(
                        pos2(rect.right() - 14.0, center),
                        Align2::RIGHT_CENTER,
                        if session.open_elsewhere { "open".into() } else { age(session.modified) },
                        FontId::proportional(12.0),
                        if session.open_elsewhere { theme.accent } else { theme.dim },
                    );
                    let galley = elided(&painter, &session.title, 13.5, theme.text, time.left() - 10.0 - left);
                    let cut = galley.elided;
                    painter.galley(pos2(left, center - galley.size().y / 2.0), galley, theme.text);

                    if response.clicked() {
                        actions.push(Action::Resume(session.id.clone(), Place::Tab));
                    }
                    response.context_menu(|ui| {
                        let mut item = |ui: &mut Ui, text: &str, action: Action| {
                            if ui.button(text).clicked() {
                                actions.push(action);
                                ui.close();
                            }
                        };
                        item(ui, "Resume", Action::Resume(session.id.clone(), Place::Tab));
                        item(
                            ui,
                            "Resume beside current pane",
                            Action::Resume(session.id.clone(), Place::Split(Axis::Row)),
                        );
                        item(ui, "Continue as a copy", Action::Open(Launch::fork(session), Place::Tab));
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
            }
        }
    });
    actions
}

fn rows(sessions: &[SessionInfo]) -> Vec<Row<'_>> {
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

pub fn plus(painter: &egui::Painter, center: egui::Pos2, color: egui::Color32) {
    let stroke = egui::Stroke::new(1.4, color);
    painter.hline(center.x - 4.5..=center.x + 4.5, center.y, stroke);
    painter.vline(center.x, center.y - 4.5..=center.y + 4.5, stroke);
}
