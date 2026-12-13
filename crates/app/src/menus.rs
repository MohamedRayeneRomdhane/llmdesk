//! Right-click menus that several parts of the app share.

use egui::text::{CCursor, CCursorRange};
use egui::text_edit::TextEditState;
use egui::text_selection::LabelSelectionState;
use egui::{
    Context, FullOutput, Id, OpenUrl, OutputCommand, Plugin, PointerButton, Popup, Response, Ui, ViewportCommand,
};
use llmdesk_core::chat::Meta;
use llmdesk_core::organize::{Entry, Home, Section};
use llmdesk_core::store::Axis;
use llmdesk_rich::Part;

use crate::app::{Action, Mark, Naming, Place};
use crate::icons;
use crate::theme::Theme;
use crate::widgets::{menu_danger, menu_item, menu_width, submenu};

/// Where conversations are, for menus about them.
#[derive(Clone, Copy)]
pub struct Places<'a> {
    pub sections: &'a [Section],
    pub archive: &'a [Entry],
    pub metas: &'a [Meta],
}

impl Places<'_> {
    /// Everything one can do with a conversation, wherever it is shown. Nothing for one that nobody
    /// wrote in yet. Returns whether there were any entries.
    pub fn menu(&self, ui: &mut Ui, id: &str, is_shown: bool, theme: &Theme, actions: &mut Vec<Action>) -> bool {
        let own = || id.to_owned();
        let find = |list: &[Entry]| list.iter().find(|entry| entry.id == id).map(|entry| entry.pinned);
        let archived = find(self.archive);
        let Some(pinned) = archived.or_else(|| self.sections.iter().find_map(|s| find(&s.entries))) else {
            return false;
        };
        menu_width(ui);
        if !is_shown {
            if menu_item(ui, icons::CHAT, "Open", theme) {
                actions.push(Action::OpenSession(own(), Place::Tab));
            }
            if menu_item(ui, icons::SIDEBAR, "Open beside the current one", theme) {
                actions.push(Action::OpenSession(own(), Place::Split(Axis::Row)));
            }
            ui.separator();
        }
        if menu_item(ui, icons::RENAME, "Rename…", theme) {
            actions.push(Action::Name(Naming::Session(own())));
        }
        let (which, text) = if pinned { (icons::UNPIN, "Unpin") } else { (icons::PIN, "Pin to the top") };
        if menu_item(ui, which, text, theme) {
            actions.push(Action::Mark(own(), Mark::Pinned(!pinned)));
        }
        submenu(ui, icons::FOLDER, "Move to", theme, |ui| {
            menu_width(ui);
            if menu_item(ui, icons::FOLDER, "Its own folder", theme) {
                actions.push(Action::Mark(own(), Mark::Home(None)));
            }
            let others = self.sections.iter().filter(|section| section.entries.iter().all(|entry| entry.id != id));
            for section in others.take(15) {
                let which = if matches!(section.home, Home::Group(_)) { icons::GROUP } else { icons::FOLDER };
                if menu_item(ui, which, &section.name, theme) {
                    actions.push(Action::Mark(own(), Mark::Home(Some(section.home.clone()))));
                }
            }
            if menu_item(ui, icons::ADD, "New group…", theme) {
                actions.push(Action::Name(Naming::Group(Some(own()))));
            }
        });
        let text = if archived.is_some() { "Take out of the archive" } else { "Archive" };
        if menu_item(ui, icons::ARCHIVE, text, theme) {
            actions.push(Action::Mark(own(), Mark::Archived(archived.is_none())));
        }
        if self.metas.iter().any(|meta| meta.id == id) && menu_danger(ui, icons::DELETE, "Delete…", theme) {
            actions.push(Action::DeleteChat(own()));
        }
        true
    }
}

/// Ways to begin something.
pub fn new_items(ui: &mut Ui, theme: &Theme, actions: &mut Vec<Action>) {
    menu_width(ui);
    if menu_item(ui, icons::ADD, "New conversation", theme) {
        actions.push(Action::NewChat(None));
    }
    if menu_item(ui, icons::FOLDER_OPEN, "New conversation in a folder…", theme) {
        actions.push(Action::NewChatElsewhere);
    }
    if menu_item(ui, icons::TERMINAL, "New terminal", theme) {
        actions.push(Action::NewTerminal);
    }
    ui.separator();
    if menu_item(ui, icons::GROUP, "New group…", theme) {
        actions.push(Action::Name(Naming::Group(None)));
    }
    if menu_item(ui, icons::LAYERS, "New workspace…", theme) {
        actions.push(Action::Name(Naming::Space(None)));
    }
}

// ---- text ----

/// Keeps what is selected while the right button is used.
///
/// For egui a press with any button begins a new selection, so a menu would find nothing to copy.
#[derive(Default)]
pub struct Selection {
    /// Selected outside of text fields.
    text: String,
    labels: Option<LabelSelectionState>,
    field: Option<(Id, TextEditState)>,
}

impl Plugin for Selection {
    fn debug_name(&self) -> &'static str {
        "Selection"
    }

    fn on_begin_pass(&mut self, ui: &mut Ui) {
        let ctx = ui.ctx();
        if ui.input(|i| i.pointer.primary_pressed()) && !Popup::is_any_open(ctx) {
            self.text.clear();
        }
        if ui.input(|i| i.pointer.button_pressed(PointerButton::Secondary)) {
            let labels = ctx.plugin::<LabelSelectionState>().lock().clone();
            self.labels = labels.has_selection().then_some(labels);
            if self.labels.is_none() {
                self.text.clear();
            }
            let focused = ctx.memory(|memory| memory.focused());
            self.field = focused.and_then(|id| Some((id, TextEditState::load(ctx, id)?))).filter(|(_, s)| selects(s));
        }
    }

    fn on_end_pass(&mut self, ui: &mut Ui) {
        if !ui.input(|i| i.pointer.button_down(PointerButton::Secondary)) {
            (self.labels, self.field) = (None, None);
            return;
        }
        let ctx = ui.ctx();
        if let Some(labels) = &self.labels {
            *ctx.plugin::<LabelSelectionState>().lock() = labels.clone();
        }
        // It loses the keyboard when the press was elsewhere.
        if let Some((id, state)) = &self.field
            && ctx.memory(|memory| memory.has_focus(*id))
        {
            state.clone().store(ctx, *id);
        }
    }

    fn output_hook(&mut self, _: &Context, output: &mut FullOutput) {
        for command in &output.platform_output.commands {
            if let OutputCommand::TextSelectionSettled(text) = command {
                self.text.clone_from(text);
            }
        }
    }
}

fn selects(state: &TextEditState) -> bool {
    state.cursor.char_range().is_some_and(|range| !range.is_empty())
}

/// What is selected in messages and other text that cannot be edited.
pub fn selected_text(ctx: &Context) -> String {
    ctx.plugin_opt::<Selection>().map(|plugin| plugin.lock().text.clone()).unwrap_or_default()
}

/// The menu of a text field: cut, copy, paste, and what `more` adds.
pub fn text_menu(response: &Response, text: &str, theme: &Theme, more: impl FnOnce(&mut Ui)) {
    let id = response.id;
    response.context_menu(|ui| {
        menu_width(ui);
        let state = TextEditState::load(ui.ctx(), id);
        let mut chosen = None;
        if state.as_ref().is_some_and(selects) {
            if menu_item(ui, icons::CUT, "Cut", theme) {
                chosen = Some(ViewportCommand::RequestCut);
            }
            if menu_item(ui, icons::COPY, "Copy", theme) {
                chosen = Some(ViewportCommand::RequestCopy);
            }
        }
        if menu_item(ui, icons::PASTE, "Paste", theme) {
            chosen = Some(ViewportCommand::RequestPaste);
        }
        let all = !text.is_empty() && menu_item(ui, icons::SELECT_ALL, "Select everything", theme);
        if all {
            let mut state = state.unwrap_or_default();
            let end = CCursor::new(text.chars().count());
            state.cursor.set_char_range(Some(CCursorRange::two(CCursor::new(0), end)));
            state.store(ui.ctx(), id);
        }
        if all || chosen.is_some() {
            // The menu took the keyboard, and a field only listens while it has it.
            ui.memory_mut(|memory| memory.request_focus(id));
            chosen.into_iter().for_each(|command| ui.ctx().send_viewport_cmd(command));
        }
        more(ui);
    });
}

/// Entries for a piece of a text under the pointer, and for what is selected.
pub fn part_items(ui: &mut Ui, part: Option<&Part>, selected: &str, theme: &Theme) {
    let mut copy = |which: &str, label: &str, text: &str| {
        if menu_item(ui, which, label, theme) {
            ui.ctx().copy_text(text.to_owned());
        }
    };
    if !selected.is_empty() {
        copy(icons::COPY, "Copy selected text", selected);
    }
    match part {
        Some(Part::Link(link)) => {
            copy(icons::COPY, "Copy link", link);
            if menu_item(ui, icons::GLOBE, "Open link", theme) {
                ui.ctx().open_url(OpenUrl::new_tab(link));
            }
        }
        Some(Part::Code(code)) => copy(icons::COPY, "Copy this code", code),
        Some(Part::Formula(latex)) => copy(icons::COPY, "Copy as LaTeX", latex),
        None => {}
    }
}
