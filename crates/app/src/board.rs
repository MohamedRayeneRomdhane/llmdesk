//! Everyone at work, sorted by what they need from the user.

use std::time::SystemTime;

use egui::{Align2, FontId, Rect, ScrollArea, Sense, Stroke, StrokeKind, Ui, UiBuilder, pos2, vec2};
use llmdesk_core::launch::Kind;
use llmdesk_core::time;
use llmdesk_rich::bold;

use crate::app::{Action, Place};
use crate::icons;
use crate::library::age;
use crate::status::{Badge, kind_badge};
use crate::theme::Theme;
use crate::widgets::{dim, elided_font, line, symbol};

pub struct Card {
    pub id: String,
    pub kind: Kind,
    pub title: String,
    pub project: String,
    pub badge: Badge,
    pub activity: String,
    pub elapsed: std::time::Duration,
    pub modified: SystemTime,
    pub helpers: usize,
    /// Runs in another window.
    pub elsewhere: bool,
}

const COLUMNS: [(&str, &str, &str, &[Badge]); 4] = [
    ("Needs you", icons::WARNING, "Nobody is waiting for you.", &[Badge::Waiting]),
    ("Working", icons::PLAY, "Nobody is working right now.", &[Badge::Working]),
    ("Finished", icons::DONE, "Results you have not seen yet appear here.", &[Badge::Ready]),
    ("Recent", icons::HISTORY, "Nothing here yet.", &[Badge::Open, Badge::None]),
];
const CARD: f32 = 92.0;
const GAP: f32 = 14.0;

pub fn show(ui: &mut Ui, cards: &[Card], theme: &Theme) -> Vec<Action> {
    let mut actions = Vec::new();
    let area = ui.available_rect_before_wrap();
    ui.painter().rect_filled(area, 8.0, theme.surface);
    let inner = area.shrink2(vec2(22.0, 0.0));
    let title = pos2(inner.left(), area.top() + 36.0);
    ui.painter().text(title, Align2::LEFT_CENTER, "Overview", bold(24.0), theme.text);
    let new = Rect::from_min_size(pos2(inner.right() - 150.0, title.y - 16.0), vec2(150.0, 32.0));
    let mut top = ui.new_child(UiBuilder::new().id_salt("new").max_rect(new));
    if crate::widgets::primary_button(&mut top, "New conversation", theme).clicked() {
        actions.push(Action::NewChat(None));
    }

    let body = inner.with_min_y(area.top() + 66.0);
    if body.width() >= 820.0 {
        let width = (body.width() - 3.0 * GAP) / 4.0;
        for (index, column) in COLUMNS.iter().enumerate() {
            let left = body.left() + index as f32 * (width + GAP);
            let rect = Rect::from_min_size(pos2(left, body.top()), vec2(width, body.height() - 8.0));
            let mut ui = ui.new_child(UiBuilder::new().id_salt(index).max_rect(rect));
            let list = ScrollArea::vertical().id_salt(("column", index)).auto_shrink([false, false]);
            list.show(&mut ui, |ui| section(ui, column, cards, theme, &mut actions));
        }
    } else {
        let mut ui = ui.new_child(UiBuilder::new().id_salt("stacked").max_rect(body));
        ScrollArea::vertical().auto_shrink([false, false]).show(&mut ui, |ui| {
            for column in &COLUMNS {
                section(ui, column, cards, theme, &mut actions);
                ui.add_space(10.0);
            }
        });
    }
    actions
}

fn section(
    ui: &mut Ui,
    (name, icon, empty, badges): &(&str, &str, &str, &[Badge]),
    cards: &[Card],
    theme: &Theme,
    actions: &mut Vec<Action>,
) {
    let cards: Vec<&Card> = cards.iter().filter(|card| badges.contains(&card.badge)).collect();
    ui.spacing_mut().item_spacing.y = 8.0;
    let (rect, _) = ui.allocate_exact_size(vec2(ui.available_width(), 26.0), Sense::hover());
    let center = rect.center().y;
    let urgent = badges.contains(&Badge::Waiting) && !cards.is_empty();
    let color = if urgent { theme.accent } else { theme.dim };
    symbol(ui.painter(), pos2(rect.left() + 8.0, center), icon, 13.0, color);
    let name = ui.painter().text(pos2(rect.left() + 24.0, center), Align2::LEFT_CENTER, name, bold(14.0), theme.text);
    if !cards.is_empty() {
        let at = pos2(name.right() + 10.0, center);
        ui.painter().text(at, Align2::LEFT_CENTER, cards.len(), FontId::proportional(13.0), theme.dim);
    }
    if cards.is_empty() {
        ui.label(dim(*empty, theme));
    }
    for card in cards {
        if show_card(ui, card, theme) {
            actions.push(Action::OpenSession(card.id.clone(), Place::Tab));
        }
    }
}

fn show_card(ui: &mut Ui, card: &Card, theme: &Theme) -> bool {
    let (rect, response) = ui.allocate_exact_size(vec2(ui.available_width() - 6.0, CARD), Sense::click());
    if !ui.is_rect_visible(rect) {
        return false;
    }
    let lit = response.hovered() || response.has_focus();
    let border = match card.badge {
        Badge::Waiting => theme.accent,
        _ if lit => theme.dim.gamma_multiply(0.5),
        _ => theme.line,
    };
    let fill = if lit { theme.raised } else { theme.chrome };
    ui.painter().rect(rect, 10.0, fill, Stroke::new(1.0, border), StrokeKind::Inside);
    let painter = ui.painter_at(rect.shrink(2.0));
    let (left, right) = (rect.left() + 14.0, rect.right() - 12.0);
    let first = rect.top() + 20.0;
    kind_badge(&painter, pos2(left + 7.0, first), card.kind, card.badge, fill, theme);
    let title = elided_font(&painter, &card.title, bold(14.0), theme.text, right - left - 26.0);
    painter.galley(pos2(left + 26.0, first - title.size().y / 2.0), title, theme.text);

    let color = if card.badge == Badge::Waiting { theme.accent } else { theme.dim };
    let words = match card.badge {
        Badge::Open | Badge::None if card.elsewhere => "Open in another window",
        _ => &card.activity,
    };
    line(&painter, pos2(left, first + 25.0), words, 13.0, color, right - left);

    let bottom = rect.bottom() - 17.0;
    let when = match card.badge {
        Badge::Working | Badge::Waiting => time::short(card.elapsed),
        _ => age(card.modified),
    };
    let when = painter.text(pos2(right, bottom), Align2::RIGHT_CENTER, when, FontId::proportional(12.0), theme.dim);
    let mut end = when.left() - 10.0;
    if card.helpers > 0 {
        let font = FontId::proportional(12.0);
        let count = painter.text(pos2(end, bottom), Align2::RIGHT_CENTER, card.helpers, font, theme.dim);
        symbol(&painter, pos2(count.left() - 10.0, bottom), icons::PEOPLE, 12.0, theme.dim);
        end = count.left() - 24.0;
    }
    symbol(&painter, pos2(left + 6.0, bottom), icons::FOLDER, 11.0, theme.dim);
    line(&painter, pos2(left + 18.0, bottom), &card.project, 12.0, theme.dim, end - left - 18.0);
    response.widget_info(|| egui::WidgetInfo::labeled(egui::Role::Button, true, &card.title));
    response.clicked()
}
