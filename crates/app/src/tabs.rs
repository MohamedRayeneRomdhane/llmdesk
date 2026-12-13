//! The strip at the top: workspaces and their tabs.

use egui::{Align2, FontId, Id, Painter, Popup, Rect, Response, Sense, Ui, pos2, vec2};
use llmdesk_core::launch::Kind;

use crate::app::{Action, Naming};
use crate::menus::{Places, new_items};
use crate::status::{Badge, kind_badge};
use crate::theme::{Motion, Theme};
use crate::widgets::{elided, line, menu_danger, menu_item, menu_width, submenu, symbol};
use crate::{file_icons, icons};

pub const HEIGHT: f32 = 38.0;
const MAX_TAB: f32 = 220.0;
const MIN_TAB: f32 = 72.0;
const BUTTON: f32 = 34.0;

pub struct TabInfo {
    /// Identifies the tab while others open and close around it.
    pub key: u64,
    pub title: String,
    pub kind: Kind,
    pub badge: Badge,
    /// The conversation or session inside.
    pub id: Option<String>,
}

pub struct SpaceInfo {
    pub name: String,
    pub tabs: usize,
    /// The most urgent status of its tabs.
    pub badge: Badge,
}

/// `active` is `None` while a page covers the tabs. `kept` is left free at the right end.
pub fn show(
    ui: &mut Ui,
    (spaces, space): (&[SpaceInfo], usize),
    tabs: &[TabInfo],
    active: Option<usize>,
    (places, kept): (Places<'_>, f32),
    (theme, motion): (&Theme, Motion),
) -> Vec<Action> {
    let mut actions = Vec::new();
    ui.spacing_mut().item_spacing = vec2(0.0, 0.0);
    let (strip, _) = ui.allocate_exact_size(vec2(ui.available_width(), HEIGHT), Sense::hover());

    let toggle = switcher(ui, strip, spaces, space, theme, &mut actions);
    let others: Vec<(usize, &str)> =
        spaces.iter().enumerate().filter(|(at, _)| *at != space).map(|(at, space)| (at, space.name.as_str())).collect();
    let space = strip.width() - toggle.width() - BUTTON - 8.0 - kept;
    let width = (space / tabs.len().max(1) as f32).clamp(MIN_TAB, MAX_TAB);
    // With very many tabs, slide the strip so the active one stays visible.
    let overflow = (width * tabs.len() as f32 - space).max(0.0);
    let wanted = ((active.unwrap_or(0) as f32 + 1.0) * width - space).clamp(0.0, overflow);
    let shift = motion.slide(ui.ctx(), Id::unique("tab-shift"), wanted);

    let area = Rect::from_min_size(pos2(toggle.right(), strip.top()), vec2(space, HEIGHT));
    let clipped = ui.painter_at(area);
    for (index, tab) in tabs.iter().enumerate() {
        let left = area.left() + index as f32 * width - shift;
        let rect = Rect::from_min_size(pos2(left, strip.top()), vec2(width, HEIGHT));
        let response =
            tab_button(ui, &clipped, rect, area, index, tab, Some(index) == active, theme, motion, &mut actions);
        let Some(response) = response else { continue };
        response.context_menu(|ui| tab_menu(ui, index, tab, tabs.len(), &others, places, theme, &mut actions));
        if response.dragged()
            && let Some(pointer) = response.interact_pointer_pos()
        {
            // Changes places as soon as the pointer is over another tab.
            let over = ((pointer.x - area.left() + shift) / width).floor().max(0.0) as usize;
            if over != index && over < tabs.len() {
                actions.push(Action::MoveTab(index, over));
            }
        }
    }
    if let Some(active) = active {
        let x = motion.slide(ui.ctx(), Id::unique("tab-line"), active as f32 * width - shift);
        let line = Rect::from_min_size(pos2(area.left() + x + 10.0, strip.bottom() - 2.0), vec2(width - 20.0, 2.0));
        clipped.rect_filled(line, 1.0, theme.accent);
    }

    let end = area.left() + (width * tabs.len() as f32).min(space);
    let new = Rect::from_min_size(pos2(end, strip.top()), vec2(BUTTON, HEIGHT));
    let plus = button(ui, new, "new", theme, motion);
    plus.context_menu(|ui| new_items(ui, theme, &mut actions));
    if plus.on_hover_text("New conversation (Ctrl+N)").clicked() {
        actions.push(Action::NewChat(None));
    }
    symbol(ui.painter(), new.center(), icons::ADD, 13.0, theme.dim);
    actions
}

/// Workspaces keep the tabs of different work apart.
fn switcher(
    ui: &mut Ui,
    strip: Rect,
    spaces: &[SpaceInfo],
    current: usize,
    theme: &Theme,
    actions: &mut Vec<Action>,
) -> Rect {
    let name = elided(ui.painter(), &spaces[current].name, 13.0, theme.text, 130.0);
    // With a single workspace its name says nothing.
    let width = if spaces.len() > 1 { name.size().x + 52.0 } else { 46.0 };
    let rect = Rect::from_min_size(strip.min, vec2(width, HEIGHT));
    let response = ui.interact(rect, Id::unique("spaces"), Sense::click());
    let lit = response.hovered() || response.has_focus();
    let painter = ui.painter();
    if lit {
        painter.rect_filled(rect.shrink2(vec2(3.0, 5.0)), 7.0, theme.highlight(0.8));
    }
    let center = rect.center().y;
    symbol(painter, pos2(rect.left() + 18.0, center), icons::LAYERS, 14.0, theme.dim);
    if spaces.len() > 1 {
        painter.galley(pos2(rect.left() + 32.0, center - name.size().y / 2.0), name, theme.text);
    }
    symbol(painter, pos2(rect.right() - 12.0, center), icons::CHEVRON_DOWN, 8.0, theme.dim);
    let urgent = spaces.iter().enumerate().filter(|(index, _)| *index != current).map(|(_, space)| space.badge);
    if urgent.clone().any(|badge| badge == Badge::Waiting) {
        painter.circle_filled(pos2(rect.left() + 25.0, center - 7.0), 4.0, theme.accent);
    } else if urgent.clone().any(|badge| badge == Badge::Ready) {
        painter.circle_filled(pos2(rect.left() + 25.0, center - 7.0), 4.0, theme.good);
    }
    response.widget_info(|| egui::WidgetInfo::labeled(egui::Role::Button, true, "Workspaces"));
    Popup::menu(&response).show(|ui| {
        ui.set_width(230.0);
        ui.spacing_mut().item_spacing.y = 1.0;
        for (index, space) in spaces.iter().enumerate() {
            let (rect, response) = ui.allocate_exact_size(vec2(ui.available_width(), 30.0), Sense::click());
            if response.hovered() || response.has_focus() || index == current {
                let strength = if index == current { 1.2 } else { 0.8 };
                ui.painter().rect_filled(rect, 5.0, theme.highlight(strength));
            }
            let center = rect.center().y;
            let color = match space.badge {
                Badge::Waiting => theme.accent,
                Badge::Ready => theme.good,
                _ => theme.dim,
            };
            symbol(ui.painter(), pos2(rect.left() + 15.0, center), icons::LAYERS, 13.0, color);
            line(ui.painter(), pos2(rect.left() + 32.0, center), &space.name, 13.5, theme.text, 140.0);
            let count = format!("{} {}", space.tabs, if space.tabs == 1 { "tab" } else { "tabs" });
            let at = pos2(rect.right() - 10.0, center);
            ui.painter().text(at, Align2::RIGHT_CENTER, count, FontId::proportional(12.0), theme.dim);
            if response.clicked() {
                actions.push(Action::SelectSpace(index));
                ui.close();
            }
        }
        ui.separator();
        if menu_item(ui, icons::ADD, "New workspace…", theme) {
            actions.push(Action::Name(Naming::Space(None)));
        }
        if menu_item(ui, icons::RENAME, "Rename this one…", theme) {
            actions.push(Action::Name(Naming::Space(Some(current))));
        }
        if spaces.len() > 1 && menu_danger(ui, icons::CLOSE, "Close this one", theme) {
            actions.push(Action::CloseSpace(current));
        }
    });
    if !lit {
        return rect;
    }
    response.on_hover_text("Workspaces keep the tabs of different work apart");
    rect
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
    actions: &mut Vec<Action>,
) -> Option<Response> {
    let visible = rect.intersect(area);
    if !visible.is_positive() {
        return None;
    }
    let id = Id::unique(("tab", tab.key));
    let response = ui.interact(visible, id, Sense::click_and_drag());
    let close = Rect::from_center_size(pos2(rect.right() - 17.0, rect.center().y), vec2(20.0, 20.0));
    let close_response = ui.interact(close.intersect(area), id.with("close"), Sense::click());
    let hovered = response.hovered() || close_response.hovered();

    let strength = motion.toggle(ui.ctx(), id.with("lit"), hovered || active);
    painter.rect_filled(rect.shrink2(vec2(2.0, 4.0)), 7.0, theme.highlight(strength * if active { 0.8 } else { 0.5 }));

    let mark = pos2(rect.left() + 18.0, rect.center().y);
    if tab.kind == Kind::File {
        file_icons::file(painter, mark, tab.title.trim_start_matches("• "), 16.0);
    } else {
        kind_badge(painter, mark, tab.kind, tab.badge, theme.chrome, theme);
    }
    let text_color = if active { theme.text } else { theme.dim };
    let left = rect.left() + 33.0;
    let right = if hovered || active { close.left() - 4.0 } else { rect.right() - 10.0 };
    let galley = elided(painter, &tab.title, 13.0, text_color, right - left);
    painter.galley(pos2(left, rect.center().y - galley.size().y / 2.0), galley, text_color);

    if hovered || active {
        if close_response.hovered() {
            painter.rect_filled(close, 5.0, theme.highlight(1.4));
        }
        symbol(painter, close.center(), icons::CLOSE, 9.5, theme.dim);
    }
    if close_response.clicked() || response.middle_clicked() {
        actions.push(Action::CloseTab(index));
    } else if response.clicked() {
        actions.push(Action::SelectTab(index));
    }
    Some(response.on_hover_text(&tab.title))
}

#[allow(clippy::too_many_arguments)]
fn tab_menu(
    ui: &mut Ui,
    index: usize,
    tab: &TabInfo,
    count: usize,
    spaces: &[(usize, &str)],
    places: Places<'_>,
    theme: &Theme,
    actions: &mut Vec<Action>,
) {
    menu_width(ui);
    if tab.id.as_ref().is_some_and(|id| places.menu(ui, id, true, theme, actions)) {
        ui.separator();
    }
    submenu(ui, icons::LAYERS, "Send to workspace", theme, |ui| {
        menu_width(ui);
        for (at, name) in spaces {
            if menu_item(ui, icons::LAYERS, name, theme) {
                actions.push(Action::SendTab(index, Some(*at)));
            }
        }
        if menu_item(ui, icons::ADD, "A new one", theme) {
            actions.push(Action::SendTab(index, None));
        }
    });
    if menu_item(ui, icons::CLOSE, "Close tab", theme) {
        actions.push(Action::CloseTab(index));
    }
    if count > 1 && menu_item(ui, icons::CLOSE, "Close other tabs", theme) {
        actions.push(Action::CloseTabs((0..count).filter(|at| *at != index).collect()));
    }
    if index + 1 < count && menu_item(ui, icons::CLOSE, "Close tabs to the right", theme) {
        actions.push(Action::CloseTabs((index + 1..count).collect()));
    }
}

fn button(ui: &Ui, rect: Rect, id: &str, theme: &Theme, motion: Motion) -> Response {
    let response = ui.interact(rect, Id::unique(("strip", id)), Sense::click());
    let hover = motion.toggle(ui.ctx(), response.id.with("hover"), response.hovered());
    ui.painter().rect_filled(rect.shrink2(vec2(3.0, 5.0)), 7.0, theme.highlight(hover * 0.8));
    response
}
