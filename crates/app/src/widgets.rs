//! Small building blocks shared by all panels.

use std::sync::Arc;

use egui::text::{LayoutJob, TextWrapping};
use egui::{
    Align2, Color32, FontId, Frame, Galley, Id, Margin, Painter, Pos2, Rect, Response, RichText, Sense, Stroke,
    StrokeKind, Ui, Vec2, pos2, vec2,
};
use llmdesk_core::launch::Kind;
use llmdesk_rich::{bold, icon};

use crate::icons;
use crate::theme::{Motion, Theme};

/// One line of text, cut with an ellipsis when it does not fit.
pub fn elided(painter: &Painter, text: &str, size: f32, color: Color32, width: f32) -> Arc<Galley> {
    elided_font(painter, text, FontId::proportional(size), color, width)
}

pub fn elided_font(painter: &Painter, text: &str, font: FontId, color: Color32, width: f32) -> Arc<Galley> {
    let mut job = LayoutJob::simple_singleline(text.to_owned(), font, color);
    job.wrap = TextWrapping::truncate_at_width(width.max(0.0));
    painter.layout_job(job)
}

/// Draws one line, vertically centred. Returns where it ends.
pub fn line(painter: &Painter, left: Pos2, text: &str, size: f32, color: Color32, width: f32) -> f32 {
    let galley = elided(painter, text, size, color, width);
    let end = left.x + galley.size().x;
    painter.galley(pos2(left.x, left.y - galley.size().y / 2.0), galley, color);
    end
}

pub fn symbol(painter: &Painter, center: Pos2, which: &str, size: f32, color: Color32) {
    painter.text(center, Align2::CENTER_CENTER, which, icon(size), color);
}

/// What is being dragged follows the pointer.
pub fn drag_label(ui: &Ui, response: &Response, text: &str, theme: &Theme) {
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

/// Which program or company something belongs to.
pub fn kind_icon(kind: Kind) -> &'static str {
    match kind {
        Kind::Claude => icons::CHAT,
        Kind::Antigravity => icons::GLOBE,
        Kind::Ollama => icons::CHIP,
        Kind::File => icons::DOCUMENT,
        _ => icons::TERMINAL,
    }
}

/// A square button with a symbol. Needs a hint, because a symbol alone is a riddle.
pub fn icon_button(ui: &mut Ui, which: &str, hint: &str, theme: &Theme) -> Response {
    let (rect, response) = ui.allocate_exact_size(Vec2::splat(28.0), Sense::click());
    paint_icon_button(ui, rect, &response, which, theme.dim, theme);
    named(&response, hint);
    response.on_hover_text(hint)
}

pub fn icon_button_at(ui: &Ui, rect: Rect, id: Id, which: &str, hint: &str, theme: &Theme) -> Response {
    let response = ui.interact(rect, id, Sense::click());
    paint_icon_button(ui, rect, &response, which, theme.dim, theme);
    named(&response, hint);
    response.on_hover_text(hint)
}

fn paint_icon_button(ui: &Ui, rect: Rect, response: &Response, which: &str, color: Color32, theme: &Theme) {
    let lit = response.hovered() || response.has_focus();
    if lit {
        ui.painter().rect_filled(rect, 6.0, theme.highlight(1.0));
    }
    let color = if lit { theme.text } else { color };
    symbol(ui.painter(), rect.center(), which, (rect.height() * 0.5).min(15.0), color);
}

/// Tells screen readers what a drawn control is.
fn named(response: &Response, name: &str) {
    response.widget_info(|| egui::WidgetInfo::labeled(egui::Role::Button, true, name));
}

/// A rounded button with an optional symbol, for choices that show their current value.
pub fn chip(ui: &mut Ui, which: &str, text: &str, color: Color32, theme: &Theme) -> Response {
    let font = FontId::proportional(13.0);
    let galley = elided_font(ui.painter(), text, font, theme.text, 240.0);
    let lead = if which.is_empty() { 10.0 } else { 29.0 };
    let size = vec2(lead + galley.size().x + if text.is_empty() { 0.0 } else { 10.0 }, 28.0);
    let (rect, response) = ui.allocate_exact_size(size, Sense::click());
    let painter = ui.painter();
    let lit = response.hovered() || response.has_focus();
    painter.rect_filled(rect, 14.0, theme.highlight(if lit { 1.3 } else { 0.0 }));
    if !which.is_empty() {
        symbol(painter, pos2(rect.left() + 16.0, rect.center().y), which, 13.0, color);
    }
    painter.galley(pos2(rect.left() + lead, rect.center().y - galley.size().y / 2.0), galley, theme.text);
    named(&response, text);
    response
}

/// The main thing to do here.
pub fn primary_button(ui: &mut Ui, text: &str, theme: &Theme) -> Response {
    let on_accent = if theme.dark { theme.chrome } else { theme.raised };
    ui.add(egui::Button::new(RichText::new(text).color(on_accent).font(bold(14.0))).fill(theme.accent))
}

/// Keeps a menu as narrow as its usual entries allow.
pub fn menu_width(ui: &mut Ui) {
    ui.set_width(230.0);
}

/// An entry that opens more entries beside it.
pub fn submenu(ui: &mut Ui, which: &str, text: &str, theme: &Theme, add: impl FnOnce(&mut Ui)) {
    ui.spacing_mut().interact_size.y = 28.0;
    // The spaces leave room for the symbol.
    let label = RichText::new(format!("\u{2003}\u{2003}\u{2006}{text}")).size(13.5);
    let response = ui.menu_button(label, add).response;
    symbol(ui.painter(), pos2(response.rect.left() + 15.0, response.rect.center().y), which, 13.0, theme.dim);
}

/// One entry of a menu with a symbol. Closes the menu when chosen.
pub fn menu_item(ui: &mut Ui, which: &str, text: &str, theme: &Theme) -> bool {
    menu_entry(ui, which, text, theme.text, theme)
}

pub fn menu_danger(ui: &mut Ui, which: &str, text: &str, theme: &Theme) -> bool {
    menu_entry(ui, which, text, theme.danger, theme)
}

fn menu_entry(ui: &mut Ui, which: &str, text: &str, color: Color32, theme: &Theme) -> bool {
    ui.spacing_mut().item_spacing.y = 1.0;
    let font = FontId::proportional(13.5);
    let width = ui.painter().layout_no_wrap(text.to_owned(), font.clone(), color).size().x + 48.0;
    let (rect, response) =
        ui.allocate_exact_size(vec2(width.max(ui.available_width()).max(170.0), 28.0), Sense::click());
    if response.hovered() || response.has_focus() {
        ui.painter().rect_filled(rect, 5.0, theme.highlight(1.0));
    }
    let symbol_color = if color == theme.text { theme.dim } else { color };
    symbol(ui.painter(), pos2(rect.left() + 15.0, rect.center().y), which, 13.0, symbol_color);
    ui.painter().text(pos2(rect.left() + 32.0, rect.center().y), Align2::LEFT_CENTER, text, font, color);
    named(&response, text);
    let clicked = response.clicked();
    if clicked {
        ui.close();
    }
    clicked
}

/// A share of something as part of a circle.
pub fn ring(painter: &Painter, center: Pos2, radius: f32, share: f32, color: Color32, theme: &Theme) {
    painter.circle_stroke(center, radius, Stroke::new(2.2, theme.highlight(1.6)));
    let steps = (share * 40.0).ceil() as usize;
    if steps > 0 {
        let point = |index: usize| {
            let turn = (index as f32 / steps as f32 * share - 0.25) * std::f32::consts::TAU;
            center + vec2(turn.cos(), turn.sin()) * radius
        };
        painter.line((0..=steps).map(point).collect(), Stroke::new(2.2, color));
    }
}

/// Three dots that wait. Asks for few frames, because it can be on screen for minutes.
pub fn working_dots(ui: &Ui, center: Pos2, color: Color32, motion: Motion) {
    let time = ui.input(|i| i.time);
    for index in 0..3 {
        let phase = (time * 1.6 - f64::from(index) * 0.22).rem_euclid(1.0) as f32;
        let glow = if motion.reduced { 0.8 } else { 0.3 + 0.7 * (phase * std::f32::consts::PI).sin().powi(2) };
        let at = center + vec2((index as f32 - 1.0) * 7.0, 0.0);
        ui.painter().circle_filled(at, 2.3, color.gamma_multiply(glow));
    }
    if !motion.reduced {
        ui.ctx().request_repaint_after_secs(1.0 / 20.0);
    }
}

/// A card on a page.
pub fn card(theme: &Theme) -> Frame {
    Frame::new()
        .fill(theme.chrome)
        .stroke(Stroke::new(1.0, theme.line))
        .corner_radius(10)
        .inner_margin(Margin::symmetric(16, 14))
}

/// Title, explanation and contents of a full page, in a readable width.
pub fn page(ui: &mut Ui, title: &str, about: &str, theme: &Theme, width: f32, add: impl FnOnce(&mut Ui)) {
    let area = ui.available_rect_before_wrap();
    ui.painter().rect_filled(area, 8.0, theme.surface);
    egui::ScrollArea::vertical().id_salt(title).auto_shrink([false, false]).show(ui, |ui| {
        let inner = (area.width() - 48.0).min(width);
        ui.horizontal(|ui| {
            ui.add_space(((area.width() - inner) / 2.0).max(0.0));
            ui.vertical(|ui| {
                ui.set_width(inner);
                ui.add_space(28.0);
                ui.label(RichText::new(title).font(bold(24.0)));
                if !about.is_empty() {
                    ui.label(RichText::new(about).color(theme.dim));
                }
                ui.add_space(14.0);
                add(ui);
                ui.add_space(40.0);
            });
        });
    });
}

pub fn dim(text: impl Into<String>, theme: &Theme) -> RichText {
    RichText::new(text).size(13.0).color(theme.dim)
}

/// "950", "12k", "1.2M".
pub fn tokens(count: u64) -> String {
    match count {
        0..1000 => count.to_string(),
        1000..1_000_000 => format!("{}k", count / 1000),
        _ => format!("{:.1}M", count as f64 / 1e6),
    }
}

/// "640 MB", "4.7 GB".
pub fn bytes(count: u64) -> String {
    match count as f64 / 1e9 {
        giga if giga >= 1.0 => format!("{giga:.1} GB"),
        giga => format!("{:.0} MB", giga * 1e3),
    }
}

#[cfg(test)]
mod tests {
    #[test]
    fn counts_are_short() {
        assert_eq!([950, 12_900, 1_240_000].map(super::tokens), ["950", "12k", "1.2M"]);
        assert_eq!([640_000_000, 4_700_000_000].map(super::bytes), ["640 MB", "4.7 GB"]);
    }
}
