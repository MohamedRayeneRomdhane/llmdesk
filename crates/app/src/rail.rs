//! The narrow strip on the left: the parts of the app, and how much of each plan is used.

use egui::{Align2, Color32, FontId, Rect, Sense, Ui, pos2, vec2};

use crate::app::{Action, Page};
use crate::icons;
use crate::meters::Meters;
use crate::theme::Theme;
use crate::usage_box::UsageBox;
use crate::widgets::symbol;

pub const WIDTH: f32 = 64.0;
const ITEM: f32 = 52.0;

pub struct Content<'a> {
    pub page: Option<Page>,
    pub sidebar_open: bool,
    /// The sidebar shows files instead of conversations.
    pub files: bool,
    /// Conversations that need the user, and those that finished unseen.
    pub waiting: usize,
    pub ready: usize,
    /// Downloads and similar jobs.
    pub jobs: usize,
    /// There is a newer version of LLMDesk.
    pub update: bool,
    pub meters: &'a Meters,
}

pub fn show(ui: &mut Ui, content: &Content<'_>, usage_box: &mut UsageBox, theme: &Theme) -> Vec<Action> {
    let mut actions = Vec::new();
    ui.spacing_mut().item_spacing = vec2(0.0, 2.0);
    ui.add_space(6.0);
    let attention = match content {
        Content { waiting, .. } if *waiting > 0 => Some((*waiting, theme.accent)),
        Content { ready, .. } if *ready > 0 => Some((*ready, theme.good)),
        _ => None,
    };
    for (files, icon, label, hint) in [
        (false, icons::CHAT, "Chats", "Your projects and conversations"),
        (true, icons::FOLDER, "Files", "The files of this project (Ctrl+Shift+E)"),
    ] {
        let chosen = content.page.is_none() && content.files == files;
        let hint = if chosen && content.sidebar_open { "Hide the list (Ctrl+Shift+B)" } else { hint };
        if item(ui, icon, label, hint, chosen, None, theme) {
            actions.push(Action::ShowSide { files });
        }
    }
    let mut pages = vec![(icons::GRID, "Overview", "What everyone is doing", Page::Board, attention)];
    pages.push((icons::PEOPLE, "Office", "See your agents at work (Ctrl+Shift+F)", Page::Office, None));
    pages.push((icons::WRENCH, "Tools", "Prompts, scheduled tasks, skills and MCP servers", Page::Tools, None));
    let jobs = (content.jobs > 0).then_some((content.jobs, theme.dim));
    pages.push((icons::CHIP, "Models", "Downloads, local models and what you can choose from", Page::Models, jobs));
    for (icon, label, hint, page, badge) in pages {
        let chosen = content.page == Some(page);
        if item(ui, icon, label, hint, chosen, badge, theme) {
            actions.push(Action::ShowPage((!chosen).then_some(page)));
        }
    }

    let bottom = ui.max_rect().bottom();
    let usage = content.meters.rail_height();
    let settings = Rect::from_min_size(pos2(ui.max_rect().left(), bottom - ITEM - 4.0), vec2(WIDTH, ITEM));
    let rings = settings.translate(vec2(0.0, -usage)).with_max_y(settings.top());
    if rings.top() > ui.next_widget_position().y {
        let mut ui = ui.new_child(egui::UiBuilder::new().id_salt("usage").max_rect(rings));
        ui.spacing_mut().item_spacing.y = 0.0;
        let button = content.meters.show_rings(&mut ui, theme);
        actions.extend(usage_box.show(&button, content.meters, theme));
    }
    let mut ui = ui.new_child(egui::UiBuilder::new().id_salt("settings").max_rect(settings));
    let chosen = content.page == Some(Page::Settings);
    let (hint, badge) =
        if content.update { ("A new version is there", Some((1, theme.accent))) } else { ("Settings", None) };
    if item(&mut ui, icons::SETTINGS, "Settings", hint, chosen, badge, theme) {
        actions.push(Action::ShowPage((!chosen).then_some(Page::Settings)));
    }
    actions
}

fn item(
    ui: &mut Ui,
    icon: &str,
    label: &str,
    hint: &str,
    chosen: bool,
    badge: Option<(usize, Color32)>,
    theme: &Theme,
) -> bool {
    let (rect, response) = ui.allocate_exact_size(vec2(WIDTH, ITEM), Sense::click());
    let lit = response.hovered() || response.has_focus();
    let painter = ui.painter();
    if chosen || lit {
        let strength = if chosen { 1.1 } else { 0.6 };
        painter.rect_filled(rect.shrink2(vec2(5.0, 1.0)), 9.0, theme.highlight(strength));
    }
    let color = if chosen || lit { theme.text } else { theme.dim };
    let center = rect.center() - vec2(0.0, 8.0);
    symbol(painter, center, icon, 18.0, if chosen { theme.accent } else { color });
    let at = pos2(rect.center().x, rect.bottom() - 12.0);
    painter.text(at, Align2::CENTER_CENTER, label, FontId::proportional(11.0), color);
    if let Some((count, fill)) = badge {
        let at = center + vec2(12.0, -7.0);
        let ink = if theme.dark { theme.chrome } else { theme.raised };
        painter.circle_filled(at, 7.5, fill);
        painter.text(at, Align2::CENTER_CENTER, count.min(99), FontId::proportional(10.5), ink);
    }
    response.widget_info(|| egui::WidgetInfo::selected(egui::Role::Button, true, chosen, label));
    let clicked = response.clicked();
    response.on_hover_text(hint);
    clicked
}
