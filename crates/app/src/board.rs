//! Everyone at work, sorted by what they need from the user.

use std::time::SystemTime;

use egui::{Align2, Color32, FontId, Sense, Stroke, StrokeKind, Ui, Vec2, pos2, vec2};
use llmdesk_core::launch::Kind;
use llmdesk_core::time;
use llmdesk_rich::bold;

use crate::app::{Action, Place};
use crate::icons;
use crate::library::age;
use crate::menus::Places;
use crate::status::{Badge, kind_badge};
use crate::theme::Theme;
use crate::widgets::{elided_font, line, page, symbol};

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

const GROUPS: [(&str, &str, &[Badge]); 4] = [
    ("Needs you", icons::WARNING, &[Badge::Waiting]),
    ("Working", icons::PLAY, &[Badge::Working]),
    ("Finished", icons::DONE, &[Badge::Ready]),
    ("Recent", icons::HISTORY, &[Badge::Open, Badge::None]),
];
const WIDEST: f32 = 340.0;
const GAP: f32 = 12.0;

/// Only groups that have something in them, so that a quiet day looks quiet.
pub fn show(ui: &mut Ui, cards: &[Card], places: Places<'_>, theme: &Theme) -> Vec<Action> {
    let mut actions = Vec::new();
    let busy = cards.iter().filter(|card| !matches!(card.badge, Badge::Open | Badge::None)).count();
    let about = match (cards.is_empty(), busy) {
        (true, _) => "Your conversations will appear here.",
        (_, 0) => "Nobody is working or waiting for you.",
        _ => "",
    };
    page(ui, "Overview", about, theme, 1120.0, |ui| {
        for (name, icon, badges) in GROUPS {
            let cards: Vec<&Card> = cards.iter().filter(|card| badges.contains(&card.badge)).collect();
            if !cards.is_empty() {
                let color = if badges.contains(&Badge::Waiting) { theme.accent } else { theme.dim };
                group(ui, (name, icon, color), &cards, places, theme, &mut actions);
                ui.add_space(18.0);
            }
        }
    });
    actions
}

fn group(
    ui: &mut Ui,
    (name, icon, color): (&str, &str, Color32),
    cards: &[&Card],
    places: Places<'_>,
    theme: &Theme,
    actions: &mut Vec<Action>,
) {
    ui.spacing_mut().item_spacing = vec2(GAP, GAP);
    let (rect, _) = ui.allocate_exact_size(vec2(ui.available_width(), 22.0), Sense::hover());
    let center = rect.center().y;
    symbol(ui.painter(), pos2(rect.left() + 8.0, center), icon, 13.0, color);
    let name = ui.painter().text(pos2(rect.left() + 24.0, center), Align2::LEFT_CENTER, name, bold(14.0), theme.text);
    let at = pos2(name.right() + 10.0, center);
    ui.painter().text(at, Align2::LEFT_CENTER, cards.len(), FontId::proportional(13.0), theme.dim);

    let room = ui.available_width();
    let columns = ((room + GAP) / (WIDEST + GAP)).ceil().max(1.0);
    let width = (room - (columns - 1.0) * GAP) / columns;
    for row in cards.chunks(columns as usize) {
        // Idle conversations need no line for what they are doing.
        let height = if row.iter().any(|card| !words(card).is_empty()) { 88.0 } else { 62.0 };
        ui.horizontal(|ui| {
            for card in row {
                show_card(ui, card, vec2(width, height), places, theme, actions);
            }
        });
    }
}

fn words(card: &Card) -> &str {
    match card.badge {
        Badge::Open | Badge::None if card.elsewhere => "Open in another window",
        _ => &card.activity,
    }
}

fn show_card(ui: &mut Ui, card: &Card, size: Vec2, places: Places<'_>, theme: &Theme, actions: &mut Vec<Action>) {
    let (rect, response) = ui.allocate_exact_size(size, Sense::click());
    if !ui.is_rect_visible(rect) {
        return;
    }
    let lit = response.hovered() || response.has_focus() || response.context_menu_opened();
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
    line(&painter, pos2(left, first + 24.0), words(card), 13.0, color, right - left);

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
    response.context_menu(|ui| {
        places.menu(ui, &card.id, false, theme, actions);
    });
    if response.clicked() {
        actions.push(Action::OpenSession(card.id.clone(), Place::Tab));
    }
}
