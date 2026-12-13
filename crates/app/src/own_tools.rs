//! What the user sets up for themselves on the Tools page: prompts to send again, and tasks that
//! start on their own.

use std::path::{Path, PathBuf};

use egui::{Align, ComboBox, DragValue, Label, Layout, Popup, RichText, TextEdit, Ui, vec2};
use llmdesk_core::chat::{Choice, Provider, headline};
use llmdesk_core::paths;
use llmdesk_core::schedule::{DAY_NAMES, Days, Task, local_now, when};
use llmdesk_core::skills::valid_name;
use llmdesk_core::store::Prompt;
use llmdesk_rich::bold;

use crate::app::{Action, Place};
use crate::chat::{mode_chip, model_chip};
use crate::icons;
use crate::library::age;
use crate::models::Models;
use crate::theme::Theme;
use crate::widgets::{card, chip, dim, icon_button, menu_item, menu_width, primary_button};

/// What the two lists work with.
pub struct Own<'a> {
    pub prompts: &'a mut Vec<Prompt>,
    pub tasks: &'a mut Vec<Task>,
    pub models: &'a mut Models,
    /// The choice for new conversations, which new tasks begin with.
    pub choice: &'a Choice,
}

#[derive(Default)]
pub struct OwnTools {
    /// Which prompt is being edited. `None` in it is a new one.
    prompt: Option<(Option<usize>, Prompt)>,
    task: Option<(Option<usize>, Task)>,
}

fn field(text: &mut String) -> TextEdit<'_> {
    TextEdit::singleline(text).desired_width(f32::INFINITY).margin(vec2(10.0, 7.0))
}

fn writing(text: &mut String) -> TextEdit<'_> {
    TextEdit::multiline(text).desired_width(f32::INFINITY).desired_rows(4).margin(vec2(10.0, 7.0))
}

/// Title and buttons of one entry, its text below.
fn entry(ui: &mut Ui, title: &str, text: &str, theme: &Theme, buttons: impl FnOnce(&mut Ui)) {
    card(theme).show(ui, |ui| {
        ui.set_width(ui.available_width());
        ui.horizontal(|ui| {
            ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                ui.spacing_mut().item_spacing.x = 4.0;
                buttons(ui);
                ui.with_layout(Layout::left_to_right(Align::Center), |ui| {
                    ui.add(Label::new(RichText::new(title).font(bold(14.0))).truncate());
                });
            });
        });
        ui.add(Label::new(dim(text, theme)).truncate());
    });
}

impl OwnTools {
    pub fn prompts(&mut self, ui: &mut Ui, own: &mut Own<'_>, theme: &Theme) -> Vec<Action> {
        let mut actions = Vec::new();
        let about = "Texts you want to send again. Type / and the name in any conversation. Words in {{double braces}} \
                     are blanks to fill in, and Tab goes from one to the next.";
        ui.add(Label::new(dim(about, theme)).wrap());
        ui.add_space(6.0);
        if self.prompt.is_none() && primary_button(ui, "New prompt", theme).clicked() {
            self.prompt = Some((None, Prompt::default()));
        }
        let (mut save, mut cancel) = (false, false);
        if let Some((_, prompt)) = &mut self.prompt {
            card(theme).show(ui, |ui| {
                ui.set_width(ui.available_width());
                ui.add(field(&mut prompt.name).hint_text("Name, such as review"));
                ui.add(writing(&mut prompt.text).hint_text("Review {{file}} and look for {{what matters}}."));
                ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                    let ready = !valid_name(&prompt.name).is_empty() && !prompt.text.trim().is_empty();
                    save = ui.add_enabled_ui(ready, |ui| primary_button(ui, "Save", theme).clicked()).inner;
                    cancel = ui.button("Cancel").clicked();
                });
            });
        }
        if save && let Some((index, prompt)) = self.prompt.take() {
            if let Some(index) = index.filter(|index| *index < own.prompts.len()) {
                own.prompts.remove(index);
            }
            add_prompt(own.prompts, &prompt.name, &prompt.text);
            actions.push(Action::SavePrompts);
        } else if cancel {
            self.prompt = None;
        }
        ui.add_space(8.0);
        if own.prompts.is_empty() && self.prompt.is_none() {
            let text =
                "None yet. You can also save a message you are writing or already sent, with a right click on it.";
            ui.label(dim(text, theme));
        }
        let mut removed = None;
        for (index, prompt) in own.prompts.iter().enumerate() {
            let text = prompt.text.split_whitespace().take(60).collect::<Vec<_>>().join(" ");
            entry(ui, &format!("/{}", prompt.name), &text, theme, |ui| {
                if icon_button(ui, icons::DELETE, "Delete", theme).clicked() {
                    removed = Some(index);
                }
                if icon_button(ui, icons::EDIT, "Edit", theme).clicked() {
                    self.prompt = Some((Some(index), prompt.clone()));
                }
            });
        }
        if let Some(index) = removed {
            let prompt = own.prompts.remove(index);
            self.prompt = None;
            actions.push(Action::SavePrompts);
            actions.push(Action::Notify(format!("Deleted /{}.", prompt.name)));
        }
        actions
    }

    pub fn tasks(
        &mut self,
        ui: &mut Ui,
        own: &mut Own<'_>,
        (project, folders): (&Path, &[PathBuf]),
        theme: &Theme,
    ) -> Vec<Action> {
        let mut actions = Vec::new();
        let now = local_now();
        let about = "Work that starts by itself, each time as a new conversation in the list on the left. LLMDesk has \
                     to be open. If it was closed at that time, the task starts when you open it later that day.";
        ui.add(Label::new(dim(about, theme)).wrap());
        ui.add_space(6.0);
        if self.task.is_none() && primary_button(ui, "New task", theme).clicked() {
            let task = Task::new(String::new(), project.to_owned(), own.choice.clone(), Days::Weekly(0), 9 * 60, now);
            self.task = Some((None, task));
        }
        let (mut save, mut cancel) = (false, false);
        if let Some((_, task)) = &mut self.task {
            card(theme).show(ui, |ui| {
                ui.set_width(ui.available_width());
                let hint = "Check for outdated packages and list those with known problems.";
                ui.add(writing(&mut task.prompt).hint_text(hint));
                ui.horizontal_wrapped(|ui| form(ui, task, own.models, folders, theme));
                ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                    let chosen = task.choice.provider != Provider::Local || task.choice.model.is_some();
                    let ready = !task.prompt.trim().is_empty() && chosen;
                    save = ui.add_enabled_ui(ready, |ui| primary_button(ui, "Save", theme).clicked()).inner;
                    cancel = ui.button("Cancel").clicked();
                });
            });
        }
        if save && let Some((index, mut task)) = self.task.take() {
            // A time that already passed today means the next one.
            task.since = now;
            match index.and_then(|index| own.tasks.get_mut(index)) {
                Some(known) => *known = task,
                None => own.tasks.push(task),
            }
            actions.push(Action::SaveTasks);
        } else if cancel {
            self.task = None;
        }
        ui.add_space(8.0);
        if own.tasks.is_empty() && self.task.is_none() {
            ui.label(dim("None yet.", theme));
        }
        let (mut removed, mut edited) = (None, None);
        for (index, task) in own.tasks.iter_mut().enumerate() {
            let time = format!("{} at {:02}:{:02}", task.days.label(), task.minute / 60, task.minute % 60);
            let next = task.next(now).map_or_else(|| "paused".to_owned(), |next| format!("next {}", when(next, now)));
            let last = task
                .last
                .map(age)
                .map(|last| if last == "now" { " · last just now".into() } else { format!(" · last {last} ago") });
            let last = last.unwrap_or_default();
            let text = format!("{time} · {next}{last} · {}", paths::short_name(&task.cwd));
            entry(ui, &headline(&task.prompt), &text, theme, |ui| {
                if icon_button(ui, icons::DELETE, "Delete", theme).clicked() {
                    removed = Some(index);
                }
                if icon_button(ui, icons::EDIT, "Edit", theme).clicked() {
                    edited = Some((Some(index), task.clone()));
                }
                if icon_button(ui, icons::PLAY, "Start it now", theme).clicked() {
                    actions.push(Action::RunTask(task.id.clone()));
                }
                if let Some(chat) = &task.last_chat
                    && icon_button(ui, icons::CHAT, "Show the last conversation", theme).clicked()
                {
                    actions.push(Action::OpenSession(chat.clone(), Place::Tab));
                }
                if ui.checkbox(&mut task.on, "On").changed() {
                    task.since = now;
                    actions.push(Action::SaveTasks);
                }
            });
        }
        if let Some(index) = removed {
            own.tasks.remove(index);
            self.task = None;
            actions.push(Action::SaveTasks);
        }
        self.task = edited.or(self.task.take());
        actions
    }
}

fn form(ui: &mut Ui, task: &mut Task, models: &mut Models, folders: &[PathBuf], theme: &Theme) {
    ui.spacing_mut().item_spacing.x = 6.0;
    ComboBox::from_id_salt("days").selected_text(task.days.label()).show_ui(ui, |ui| {
        for days in [Days::Every, Days::Workdays].into_iter().chain((0..DAY_NAMES.len() as u8).map(Days::Weekly)) {
            ui.selectable_value(&mut task.days, days, days.label());
        }
    });
    let (mut hour, mut minute) = (task.minute / 60, task.minute % 60);
    ui.label("at");
    let two = |value: f64, _| format!("{value:02.0}");
    ui.add(DragValue::new(&mut hour).range(0..=23).speed(0.1).custom_formatter(two)).on_hover_text("Hour");
    ui.label(":");
    ui.add(DragValue::new(&mut minute).range(0..=59).speed(0.3).custom_formatter(two)).on_hover_text("Minute");
    task.minute = hour * 60 + minute;
    let button = chip(ui, icons::FOLDER, &paths::short_name(&task.cwd), theme.dim, theme);
    let button = button.on_hover_text(task.cwd.display().to_string());
    Popup::menu(&button).show(|ui| {
        menu_width(ui);
        for folder in folders.iter().take(12) {
            if menu_item(ui, icons::FOLDER, &paths::short_name(folder), theme) {
                task.cwd.clone_from(folder);
            }
        }
    });
    model_chip(ui, &mut task.choice, None, models, false, theme);
    if task.choice.provider != Provider::Local || task.choice.tools_context.is_some() {
        mode_chip(ui, &mut task.choice, false, theme);
    }
}

/// Adds a prompt, or replaces the one with the same name. Returns its name.
pub fn add_prompt(prompts: &mut Vec<Prompt>, name: &str, text: &str) -> String {
    let name = valid_name(name);
    prompts.retain(|prompt| prompt.name != name);
    prompts.push(Prompt { name: name.clone(), text: text.trim().to_owned() });
    prompts.sort_by(|a, b| a.name.cmp(&b.name));
    name
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn prompts_have_one_word_names_and_replace_each_other() {
        let mut prompts = Vec::new();
        assert_eq!(add_prompt(&mut prompts, " Code Review ", "a"), "code-review");
        add_prompt(&mut prompts, "ask", "b");
        add_prompt(&mut prompts, "code review", "c");
        let all: Vec<(&str, &str)> = prompts.iter().map(|one| (one.name.as_str(), one.text.as_str())).collect();
        assert_eq!(all, [("ask", "b"), ("code-review", "c")]);
    }
}
