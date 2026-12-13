//! A conversation on screen.

mod composer;
mod diff;
mod picker;
mod requests;
mod thumbs;
mod transcript;

use std::path::PathBuf;
use std::time::SystemTime;

use egui::{
    Align, Align2, FontId, Frame, Layout, Panel, Popup, Rect, RichText, Sense, Stroke, Ui, UiBuilder, pos2, vec2,
};
use llmdesk_core::chat::{Conversation, State};
use llmdesk_core::launch::{Kind, Launch};
use llmdesk_core::paths;
use llmdesk_rich::bold;

use crate::app::{Action, Naming, Place};
use crate::icons;
use crate::library::age;
use crate::models::{FileIndex, Models};
use crate::setup;
use crate::theme::{Motion, Theme};
use crate::widgets::{dim, elided, icon_button, kind_icon, line, menu_item, menu_width, ring, symbol, tokens};

pub use composer::find_files;
pub use picker::choose;
pub use thumbs::Thumbs;

/// What the view needs besides the conversation.
pub struct Env<'a> {
    pub theme: &'static Theme,
    pub motion: Motion,
    pub models: &'a mut Models,
    pub files: &'a mut FileIndex,
    pub thumbs: &'a mut Thumbs,
    pub text_size: f32,
    /// The name the user gave it, or its own.
    pub title: &'a str,
    /// Typing goes to this pane.
    pub focused: bool,
    /// A dialog is open in front.
    pub covered: bool,
    /// A line with its name and buttons. A single conversation has them beside the tabs.
    pub has_header: bool,
    /// Offered for new conversations.
    pub folders: &'a [PathBuf],
    /// Recent work, offered under an empty conversation.
    pub recent: &'a [Recent],
    /// Installed assistants, once that is known.
    pub assistants: Option<&'a [Kind]>,
}

pub struct Recent {
    pub id: String,
    pub title: String,
    pub place: String,
    pub modified: SystemTime,
    pub kind: Kind,
}

#[derive(Default)]
pub struct ChatView {
    transcript: transcript::Transcript,
    composer: composer::Composer,
    requests: requests::Requests,
}

impl ChatView {
    pub fn write(&mut self, text: String) {
        self.composer.set(text);
    }

    pub fn attach(&mut self, file: PathBuf) {
        self.composer.attach(file);
    }

    pub fn show(&mut self, ui: &mut Ui, chat: &mut Conversation, env: &mut Env<'_>) -> Vec<Action> {
        if !chat.commands.is_empty() {
            let known = env.models.commands.entry(chat.meta.choice.provider).or_default();
            if *known != chat.commands {
                known.clone_from(&chat.commands);
            }
        }
        if chat.items.is_empty() {
            return self.empty(ui, chat, env);
        }
        let mut actions = if env.has_header { header(ui, chat, env) } else { Vec::new() };
        let width = (ui.available_width() - 36.0).clamp(120.0, 808.0);
        let before = chat.items.len();
        let bottom = Panel::bottom(ui.scope_id().with("composer")).frame(Frame::NONE).show_separator_line(false);
        bottom.resizable(false).show(ui, |ui| {
            let area = ui.available_rect_before_wrap();
            let left = area.center().x - width / 2.0;
            let rect = Rect::from_min_size(pos2(left, area.top() + 4.0), vec2(width, area.height()));
            let builder = UiBuilder::new().id_salt("centered").layout(Layout::top_down(Align::Min));
            let mut inside = ui.new_child(builder.max_rect(rect));
            if chat.will_fork() && chat.state() == State::Idle {
                inside.horizontal(|ui| {
                    ui.add_space(8.0);
                    let text = "Open in another window. Your next message continues here in a copy.";
                    ui.label(dim(text, env.theme));
                });
            }
            self.requests.show(&mut inside, chat, env);
            actions.extend(self.composer.show(&mut inside, chat, env));
            let end = pos2(area.right(), inside.min_rect().bottom() + 12.0);
            ui.allocate_rect(Rect::from_min_max(area.min, end), Sense::hover());
        });
        if chat.items.len() > before {
            // The user's own message should be in view.
            self.transcript.show_end();
        }
        actions.extend(self.transcript.show(ui, chat, env));
        if let Some(text) = self.transcript.quoted.take() {
            self.composer.quote(&text);
        }
        actions
    }

    /// A new conversation: the message box in the middle, and a way back to recent work.
    fn empty(&mut self, ui: &mut Ui, chat: &mut Conversation, env: &mut Env<'_>) -> Vec<Action> {
        let area = ui.available_rect_before_wrap();
        let half = (area.width() - 36.0).clamp(120.0, 720.0) / 2.0;
        let (center, top) = (area.center().x, area.top() + (area.height() * 0.27).max(16.0));
        let rect = Rect::from_min_max(pos2(center - half, top), pos2(center + half, area.bottom()));
        let mut ui = ui.new_child(UiBuilder::new().id_salt("new").max_rect(rect));
        ui.vertical_centered(|ui| ui.label(RichText::new("What are we working on?").font(bold(25.0))));
        ui.add_space(18.0);
        let mut actions = self.composer.show(&mut ui, chat, env);
        let wanted = chat.meta.choice.provider.kind();
        if let Some(assistants) = env.assistants.filter(|found| env.recent.is_empty() || !found.contains(&wanted)) {
            ui.add_space(22.0);
            actions.extend(setup::show(&mut ui, assistants, &chat.meta.cwd, env.theme));
        }
        if !env.recent.is_empty() && ui.available_height() > 150.0 {
            ui.add_space(22.0);
            ui.label(dim("Continue", env.theme));
            for recent in env.recent {
                if recent_row(&mut ui, recent, env.theme) {
                    actions.push(Action::OpenSession(recent.id.clone(), Place::Tab));
                }
            }
        }
        actions
    }
}

fn recent_row(ui: &mut Ui, recent: &Recent, theme: &Theme) -> bool {
    let (rect, response) = ui.allocate_exact_size(vec2(ui.available_width(), 34.0), Sense::click());
    if response.hovered() || response.has_focus() {
        ui.painter().rect_filled(rect, 8.0, theme.highlight(0.8));
    }
    let (painter, center) = (ui.painter(), rect.center().y);
    symbol(painter, pos2(rect.left() + 17.0, center), kind_icon(recent.kind), 14.0, theme.kind(recent.kind));
    let place = format!("{} · {}", recent.place, age(recent.modified));
    let note = elided(painter, &place, 12.5, theme.dim, rect.width() * 0.35);
    let right = rect.right() - 12.0 - note.size().x;
    painter.galley(pos2(right, center - note.size().y / 2.0), note, theme.dim);
    let room = right - rect.left() - 50.0;
    line(painter, pos2(rect.left() + 36.0, center), &recent.title, 14.0, theme.text, room);
    response.widget_info(|| egui::WidgetInfo::labeled(egui::Role::Button, true, &recent.title));
    response.clicked()
}

fn header(ui: &mut Ui, chat: &Conversation, env: &Env<'_>) -> Vec<Action> {
    let mut actions = Vec::new();
    let theme = env.theme;
    let (rect, _) = ui.allocate_exact_size(vec2(ui.available_width(), 38.0), Sense::hover());
    ui.painter().hline(rect.x_range(), rect.bottom(), Stroke::new(1.0, theme.line.gamma_multiply(0.7)));
    let builder = UiBuilder::new().id_salt("header").layout(Layout::right_to_left(Align::Center));
    let mut bar = ui.new_child(builder.max_rect(rect.shrink2(vec2(14.0, 4.0))));
    controls(&mut bar, chat, theme, &mut actions);

    let space = bar.available_rect_before_wrap();
    let (painter, center) = (ui.painter(), rect.center().y);
    symbol(painter, pos2(space.left() + 7.0, center), icons::FOLDER, 13.0, theme.dim);
    let place = paths::short_name(&chat.meta.cwd);
    let end = line(painter, pos2(space.left() + 21.0, center), &place, 13.0, theme.dim, space.width() * 0.35);
    symbol(painter, pos2(end + 11.0, center), icons::CHEVRON_RIGHT, 8.0, theme.dim);
    line(painter, pos2(end + 21.0, center), env.title, 13.5, theme.text, space.right() - end - 26.0);
    actions
}

/// The width `controls` need.
pub const CONTROLS: f32 = 148.0;

/// The buttons of a conversation, from the right.
pub fn controls(ui: &mut Ui, chat: &Conversation, theme: &Theme, actions: &mut Vec<Action>) {
    ui.spacing_mut().item_spacing.x = 4.0;
    let more = icon_button(ui, icons::MORE, "More", theme);
    Popup::menu(&more).show(|ui| menu(ui, chat, theme, actions));
    if icon_button(ui, icons::PEOPLE, "Show what its agents are doing (Ctrl+Shift+A)", theme).clicked() {
        actions.push(Action::ToggleActivity);
    }
    context(ui, chat.context, theme);
}

fn menu(ui: &mut Ui, chat: &Conversation, theme: &Theme, actions: &mut Vec<Action>) {
    menu_width(ui);
    let id = || chat.meta.id.clone();
    if menu_item(ui, icons::RENAME, "Rename…", theme) {
        actions.push(Action::Name(Naming::Session(id())));
    }
    if menu_item(ui, icons::COPY, "Copy as Markdown", theme) {
        ui.ctx().copy_text(chat.to_markdown());
    }
    if menu_item(ui, icons::DOCUMENT, "Save as Markdown…", theme) {
        actions.push(Action::Export(id()));
    }
    if chat.state() == State::Idle && menu_item(ui, icons::SPLIT, "Continue in a new branch", theme) {
        actions.push(Action::Branch(id(), chat.items.len(), None));
    }
    let provider = chat.meta.choice.provider;
    if let Some(link) = chat.meta.links.get(&provider).filter(|_| provider.kind() != Kind::Ollama) {
        let launch = Launch::continued(provider.kind(), &link.session, &chat.meta.cwd);
        if menu_item(ui, icons::TERMINAL, "Continue in a terminal", theme) {
            actions.push(Action::OpenTerminal(launch, Place::Tab));
        }
    }
}

/// How full the assistant's memory is.
fn context(ui: &mut Ui, (used, size): (u64, u64), theme: &Theme) {
    if used == 0 || size == 0 {
        return;
    }
    let share = (used as f32 / size as f32).min(1.0);
    let (rect, response) = ui.allocate_exact_size(vec2(58.0, 28.0), Sense::hover());
    let color = if share > 0.8 { theme.danger } else { theme.dim };
    let at = pos2(rect.right() - 6.0, rect.center().y);
    let font = FontId::proportional(12.0);
    let label = ui.painter().text(at, Align2::RIGHT_CENTER, format!("{:.0}%", share * 100.0), font, color);
    ring(ui.painter(), pos2(label.left() - 11.0, rect.center().y), 6.0, share, color, theme);
    let (used, size) = (tokens(used), tokens(size));
    response.on_hover_text(format!("{used} of {size} tokens in use. Long conversations are shortened automatically."));
}
