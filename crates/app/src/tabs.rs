use egui::{Align2, Color32, FontId, Id, Painter, Pos2, Rect, Response, Sense, Stroke, Ui, pos2, vec2};
use llmdesk_core::launch::Kind;

use crate::app::Action;
use crate::command::elided;
use crate::sidebar::plus;
use crate::theme::{Motion, Theme};

pub const HEIGHT: f32 = 38.0;
const MAX_TAB: f32 = 220.0;
const MIN_TAB: f32 = 72.0;
const BUTTON: f32 = 34.0;

pub struct TabInfo {
    /// Identifies the tab while others open and close around it.
    pub key: u64,
    pub title: String,
    pub kind: Kind,
    pub attention: bool,
    pub ended: bool,
}

pub fn show(ui: &mut Ui, tabs: &[TabInfo], active: usize, theme: &Theme, motion: Motion) -> Vec<Action> {
    let mut actions = Vec::new();
    ui.spacing_mut().item_spacing = vec2(0.0, 0.0);
    let (strip, _) = ui.allocate_exact_size(vec2(ui.available_width(), HEIGHT), Sense::hover());

    let toggle = Rect::from_min_size(strip.min, vec2(BUTTON + 6.0, HEIGHT));
    let response = button(ui, toggle, "sidebar", theme, motion).on_hover_text("Show or hide sessions (Ctrl+Shift+B)");
    panel_icon(ui.painter(), toggle.center(), theme.dim);
    if response.clicked() {
        actions.push(Action::ToggleSidebar);
    }

    let search = "Search or run…   Ctrl K";
    let search_width = if strip.width() > 560.0 { 176.0 } else { 0.0 };
    let space = strip.width() - toggle.width() - BUTTON - search_width - 8.0;
    let width = (space / tabs.len().max(1) as f32).clamp(MIN_TAB, MAX_TAB);
    // With very many tabs, slide the strip so the active one stays visible.
    let overflow = (width * tabs.len() as f32 - space).max(0.0);
    let wanted = ((active as f32 + 1.0) * width - space).clamp(0.0, overflow);
    let shift = motion.slide(ui.ctx(), Id::unique("tab-shift"), wanted);

    let area = Rect::from_min_size(pos2(toggle.right(), strip.top()), vec2(space, HEIGHT));
    let clipped = ui.painter_at(area);
    for (index, tab) in tabs.iter().enumerate() {
        let left = area.left() + index as f32 * width - shift;
        let rect = Rect::from_min_size(pos2(left, strip.top()), vec2(width, HEIGHT));
        if let Some(action) = tab_button(ui, &clipped, rect, area, index, tab, index == active, theme, motion) {
            actions.push(action);
        }
    }
    if !tabs.is_empty() {
        let x = motion.slide(ui.ctx(), Id::unique("tab-line"), active as f32 * width - shift);
        let line = Rect::from_min_size(pos2(area.left() + x + 10.0, strip.bottom() - 2.0), vec2(width - 20.0, 2.0));
        clipped.rect_filled(line, 1.0, theme.accent);
    }

    let end = area.left() + (width * tabs.len() as f32).min(space);
    let new = Rect::from_min_size(pos2(end, strip.top()), vec2(BUTTON, HEIGHT));
    if button(ui, new, "new", theme, motion).on_hover_text("New session (Ctrl+Shift+T)").clicked() {
        actions.push(Action::OpenPalette);
    }
    plus(ui.painter(), new.center(), theme.dim);

    if search_width > 0.0 {
        let rect = Rect::from_min_max(pos2(strip.right() - search_width, strip.top()), strip.max);
        if button(ui, rect, "search", theme, motion).clicked() {
            actions.push(Action::OpenPalette);
        }
        ui.painter().text(rect.center(), Align2::CENTER_CENTER, search, FontId::proportional(13.0), theme.dim);
    }
    actions
}

#[allow(clippy::too_many_arguments)]
fn tab_button(
    ui: &Ui,
    painter: &Painter,
    rect: Rect,
    area: Rect,
    index: usize,
    tab: &TabInfo,
    active: bool,
    theme: &Theme,
    motion: Motion,
) -> Option<Action> {
    let visible = rect.intersect(area);
    if !visible.is_positive() {
        return None;
    }
    let id = Id::unique(("tab", tab.key));
    let response = ui.interact(visible, id, Sense::click());
    let close = Rect::from_center_size(pos2(rect.right() - 17.0, rect.center().y), vec2(20.0, 20.0));
    let close_response = ui.interact(close.intersect(area), id.with("close"), Sense::click());
    let hovered = response.hovered() || close_response.hovered();

    let strength = motion.toggle(ui.ctx(), id.with("lit"), hovered || active);
    painter.rect_filled(rect.shrink2(vec2(2.0, 4.0)), 7.0, theme.highlight(strength * if active { 0.8 } else { 0.5 }));

    let dot = pos2(rect.left() + 17.0, rect.center().y);
    let color = if tab.ended { theme.line } else { theme.kind(tab.kind) };
    painter.circle_filled(dot, 4.0, color);
    if tab.attention {
        painter.circle_stroke(dot, 7.0, Stroke::new(1.5, theme.accent));
    }
    let text_color = if active { theme.text } else { theme.dim };
    let left = rect.left() + 29.0;
    let right = if hovered || active { close.left() - 4.0 } else { rect.right() - 10.0 };
    let galley = elided(painter, &tab.title, 13.0, text_color, right - left);
    painter.galley(pos2(left, rect.center().y - galley.size().y / 2.0), galley, text_color);

    if hovered || active {
        if close_response.hovered() {
            painter.rect_filled(close, 5.0, theme.highlight(1.4));
        }
        cross(painter, close.center(), theme.dim);
    }
    if close_response.clicked() || response.middle_clicked() {
        return Some(Action::CloseTab(index));
    }
    let clicked = response.clicked();
    response.on_hover_text(&tab.title);
    clicked.then_some(Action::SelectTab(index))
}

fn button(ui: &Ui, rect: Rect, id: &str, theme: &Theme, motion: Motion) -> Response {
    let response = ui.interact(rect, Id::unique(("strip", id)), Sense::click());
    let hover = motion.toggle(ui.ctx(), response.id.with("hover"), response.hovered());
    ui.painter().rect_filled(rect.shrink2(vec2(3.0, 5.0)), 7.0, theme.highlight(hover * 0.8));
    response
}

fn cross(painter: &Painter, center: Pos2, color: Color32) {
    let stroke = Stroke::new(1.3, color);
    painter.line_segment([center - vec2(3.5, 3.5), center + vec2(3.5, 3.5)], stroke);
    painter.line_segment([center + vec2(-3.5, 3.5), center + vec2(3.5, -3.5)], stroke);
}

fn panel_icon(painter: &Painter, center: Pos2, color: Color32) {
    let rect = Rect::from_center_size(center, vec2(16.0, 13.0));
    let stroke = Stroke::new(1.3, color);
    painter.rect_stroke(rect, 3.0, stroke, egui::StrokeKind::Middle);
    painter.vline(rect.left() + 5.5, rect.y_range(), stroke);
}
