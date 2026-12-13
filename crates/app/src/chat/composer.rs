//! Where the user writes: text, files, commands, and who should answer.

use std::ops::Range;
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::sync::mpsc::{self, Receiver, TryRecvError};

use egui::text::{CCursor, CCursorRange};
use egui::{
    Align, Align2, ColorImage, Event, FontId, Frame, Id, Key, KeyboardShortcut, Layout, Margin, Modifiers, Popup, Rect,
    RectAlign, Sense, Stroke, StrokeKind, TextEdit, Ui, Vec2, pos2, vec2,
};
use llmdesk_core::chat::{Choice, Conversation, Item, Message, Provider, State};
use llmdesk_core::store::{Prompt, blank};
use llmdesk_core::{copies, paths};

use super::{Env, picker};
use crate::app::{Action, Naming};
use crate::menus::text_menu;
use crate::widgets::{chip, elided, icon_button, icon_button_at, line, menu_item, symbol};
use crate::{file_icons, icons};

#[derive(Default)]
pub struct Composer {
    text: String,
    files: Vec<PathBuf>,
    /// The highlighted suggestion.
    selected: usize,
    /// Suggestions were closed with Escape for this text.
    dismissed: Option<String>,
    cursor_to_end: bool,
    /// A part of the text to select, in bytes.
    select: Option<Range<usize>>,
    /// The text comes from a saved prompt, so its blanks are there to be filled in.
    from_prompt: bool,
    /// Others that get the first message too.
    others: Vec<Choice>,
    /// Begin in a copy of the project.
    separate: bool,
    /// Pasted pictures on their way to a file.
    pasting: Vec<Receiver<PathBuf>>,
}

/// Something to insert while typing.
enum Suggestions {
    /// Name and description. The first ones, as many as given, are the user's own prompts.
    Commands(Vec<(String, String)>, usize),
    Files(Arc<Vec<String>>, Vec<usize>),
}

impl Suggestions {
    fn len(&self) -> usize {
        match self {
            Self::Commands(list, _) => list.len(),
            Self::Files(_, list) => list.len(),
        }
    }

    /// Name, detail and symbol. Files have their own icons.
    fn row(&self, index: usize) -> (&str, &str, Option<&'static str>) {
        match self {
            Self::Commands(list, own) => {
                (&list[index].0, &list[index].1, Some(if index < *own { icons::QUOTE } else { icons::BOLT }))
            }
            Self::Files(files, list) => {
                let path = &files[list[index]];
                let (folder, name) = path.rsplit_once('/').unwrap_or(("", path));
                (name, folder, None)
            }
        }
    }
}

impl Composer {
    pub fn set(&mut self, text: String) {
        self.text = text;
        self.cursor_to_end = true;
    }

    pub fn add(&mut self, text: &str) {
        let before = if self.text.trim().is_empty() { String::new() } else { format!("{}\n\n", self.text.trim_end()) };
        self.set(before + text);
    }

    /// Puts a part of the conversation above what is being written.
    pub fn quote(&mut self, text: &str) {
        let lines: Vec<String> = text.trim().lines().map(|line| format!("> {line}").trim_end().to_owned()).collect();
        let before = if self.text.trim().is_empty() { String::new() } else { format!("{}\n\n", self.text.trim_end()) };
        self.set(format!("{before}{}\n\n", lines.join("\n")));
    }

    pub fn attach(&mut self, file: PathBuf) {
        if !self.files.contains(&file) {
            self.files.push(file);
        }
    }

    fn is_empty(&self) -> bool {
        self.text.trim().is_empty() && self.files.is_empty()
    }

    fn suggestions(&self, chat: &Conversation, env: &mut Env<'_>, ui: &Ui) -> Option<Suggestions> {
        if self.dismissed.as_ref() == Some(&self.text) {
            return None;
        }
        if let Some(query) = self.text.strip_prefix('/')
            && !query.contains(char::is_whitespace)
        {
            let query = query.to_lowercase();
            let best = |names: Vec<(&String, &String)>, most: usize| {
                let mut list: Vec<_> =
                    names.into_iter().filter(|(name, _)| name.to_lowercase().contains(&query)).collect();
                list.sort_by_key(|(name, _)| !name.to_lowercase().starts_with(&query));
                let short = |text: &str| text.split_whitespace().take(30).collect::<Vec<_>>().join(" ");
                list.into_iter().take(most).map(|(name, about)| (name.clone(), short(about))).collect::<Vec<_>>()
            };
            let mut list = best(env.prompts.iter().map(|prompt| (&prompt.name, &prompt.text)).collect(), 6);
            let own = list.len();
            let known = env.models.commands.get(&chat.meta.choice.provider).into_iter().flatten();
            let known = known.map(|command| (&command.name, &command.description)).collect();
            list.extend(best(known, 9 - own));
            return Some(Suggestions::Commands(list, own)).filter(|list| list.len() > 0);
        }
        let word = self.text.rsplit(char::is_whitespace).next()?;
        let query = word.strip_prefix('@')?.to_lowercase();
        let files = env.files.of(ui.ctx(), &chat.meta.cwd);
        let found = find_files(&files, &query, 8);
        (!found.is_empty()).then_some(Suggestions::Files(files, found))
    }

    fn accept(&mut self, suggestions: &Suggestions, index: usize, cwd: &Path, prompts: &[Prompt]) {
        match suggestions {
            Suggestions::Commands(list, own) if index < *own => {
                if let Some(prompt) = prompts.iter().find(|prompt| prompt.name == list[index].0) {
                    self.set(prompt.text.clone());
                    self.select = blank(&self.text, 0);
                    self.from_prompt = self.select.is_some();
                }
            }
            Suggestions::Commands(list, _) => self.set(format!("/{} ", list[index].0)),
            Suggestions::Files(files, list) => {
                let path = &files[list[index]];
                let start = self.text.rfind('@').unwrap_or(self.text.len());
                self.attach(cwd.join(path));
                self.set(format!("{}`{path}` ", &self.text[..start]));
            }
        }
        self.selected = 0;
    }

    /// Handles keys before the text field sees them. Returns whether to send.
    fn keys(
        &mut self,
        ui: &Ui,
        suggestions: Option<&Suggestions>,
        chat: &mut Conversation,
        prompts: &[Prompt],
    ) -> bool {
        let pressed = |key: Key| ui.input_mut(|i| i.modifiers.is_none() && i.consume_key(Modifiers::NONE, key));
        let Some(list) = suggestions else {
            self.selected = 0;
            if self.from_prompt {
                // Tab goes from blank to blank, and so does Enter while some are left.
                let (first, tab) = (blank(&self.text, 0), pressed(Key::Tab));
                self.from_prompt = first.is_some();
                if let Some(first) = first
                    && (tab || pressed(Key::Enter))
                {
                    self.select = Some(first);
                    // A second Enter in a row means that the braces belong there.
                    self.from_prompt = tab;
                    return false;
                }
            }
            if chat.state() != State::Idle && pressed(Key::Escape) {
                chat.interrupt();
            }
            if self.text.is_empty() && pressed(Key::ArrowUp) {
                let last = chat.items.iter().rev().find_map(|item| match item {
                    Item::User { text, .. } => Some(text.clone()),
                    _ => None,
                });
                last.into_iter().for_each(|text| self.set(text));
            }
            return pressed(Key::Enter);
        };
        let count = list.len();
        self.selected = self.selected.min(count - 1);
        if pressed(Key::ArrowDown) {
            self.selected = (self.selected + 1) % count;
        }
        if pressed(Key::ArrowUp) {
            self.selected = (self.selected + count - 1) % count;
        }
        if pressed(Key::Escape) {
            self.dismissed = Some(self.text.clone());
        } else if pressed(Key::Tab) || pressed(Key::Enter) {
            // A command written out in full is sent, not completed.
            if matches!(list, Suggestions::Commands(list, own)
                if self.selected >= *own && self.text[1..] == list[self.selected].0)
            {
                return true;
            }
            self.accept(list, self.selected, &chat.meta.cwd, prompts);
        }
        false
    }

    pub fn show(&mut self, ui: &mut Ui, chat: &mut Conversation, env: &mut Env<'_>) -> Vec<Action> {
        let theme = env.theme;
        let mut actions = Vec::new();
        let id = ui.scope_id().with("message");
        let has_focus = ui.memory(|memory| memory.has_focus(id)) && !env.covered;
        if has_focus {
            self.paste_pictures(ui);
        }
        self.collect_pictures();

        let suggestions = if has_focus { self.suggestions(chat, env, ui) } else { None };
        let mut send = has_focus && self.keys(ui, suggestions.as_ref(), chat, env.prompts);
        let working = chat.state() != State::Idle;

        self.queue(ui, chat, env);
        let frame = Frame::new()
            .fill(theme.raised)
            .stroke(Stroke::new(1.0, if has_focus { theme.dim.gamma_multiply(0.6) } else { theme.line }))
            .corner_radius(16)
            .inner_margin(Margin { left: 8, right: 8, top: 8, bottom: 7 });
        let framed = frame.show(ui, |ui| {
            ui.set_width(ui.available_width());
            ui.spacing_mut().item_spacing = vec2(4.0, 4.0);
            self.attachments(ui, env);
            self.text_field(ui, id, chat, env, &mut actions);
            ui.horizontal(|ui| {
                ui.set_height(30.0);
                let hint = "Add files or pictures. You can also drop or paste them.";
                if icon_button(ui, icons::ATTACH, hint, theme).clicked() {
                    actions.push(Action::AttachFiles(chat.meta.id.clone()));
                }
                // Beside another pane there is only room for symbols.
                let (tight, very_tight) = (ui.available_width() < 400.0, ui.available_width() < 300.0);
                let fresh = chat.items.is_empty();
                folder_chip(ui, chat, very_tight, &mut self.separate, env, &mut actions);
                let mut choice = chat.meta.choice.clone();
                // Without tools a model can do nothing that needs a permission.
                let only_read = !self.others.is_empty() && !self.separate;
                if only_read {
                    let hint = "Several at once only read and answer, so that they do not write over each other. Choose \
                                “Work in a copy” in the folder menu to let each change files.";
                    let label = if tight { "" } else { "Read only" };
                    chip(ui, icons::EYE, label, theme.dim, theme).on_hover_text(hint);
                } else if choice.provider != Provider::Local || choice.tools_context.is_some() {
                    picker::mode_chip(ui, &mut choice, tight, theme);
                }
                ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                    let stop = working && self.is_empty();
                    if env.busy.is_some() {
                        ui.add(egui::Spinner::new().size(18.0).color(theme.dim)).on_hover_text("Preparing the copy");
                    } else if round_button(ui, stop, working || !self.is_empty(), env) {
                        if stop { chat.interrupt() } else { send = true }
                    }
                    ui.add_space(2.0);
                    let others = fresh.then_some(&mut self.others);
                    picker::model_chip(ui, &mut choice, others, env.models, env.focused && !env.covered, theme);
                });
                if choice != chat.meta.choice {
                    chat.meta.choice = choice.clone();
                    actions.push(Action::Remember(choice));
                }
            });
        });
        if let Some(list) = &suggestions
            && let Some(chosen) = self.popup(ui, framed.response.rect, list, env)
        {
            self.accept(list, chosen, &chat.meta.cwd, env.prompts);
        }
        if send && !self.is_empty() && env.busy.is_none() {
            self.send(chat, &mut actions);
        }
        actions
    }

    fn send(&mut self, chat: &mut Conversation, actions: &mut Vec<Action>) {
        let mut asked = std::iter::once(&chat.meta.choice).chain(&self.others);
        if asked.any(|choice| choice.provider == Provider::Local && choice.model.is_none()) {
            return actions.push(Action::Notify("Choose a local model first.".into()));
        }
        let text = std::mem::take(&mut self.text).trim().to_owned();
        let message = Message { text, files: std::mem::take(&mut self.files) };
        self.from_prompt = false;
        if chat.items.is_empty() && (self.separate || !self.others.is_empty()) {
            let others = std::mem::take(&mut self.others);
            let separate = std::mem::take(&mut self.separate);
            return actions.push(Action::Begin { id: chat.meta.id.clone(), message, others, separate });
        }
        if chat.will_fork() && chat.state() == State::Idle {
            actions.push(Action::SendCopy(chat.meta.id.clone(), message));
        } else {
            chat.send(message);
        }
    }

    fn text_field(&mut self, ui: &mut Ui, id: Id, chat: &Conversation, env: &Env<'_>, actions: &mut Vec<Action>) {
        let hint = match (chat.state() != State::Idle, chat.items.is_empty()) {
            (true, _) => "Write the next message. It is sent when this answer is done.",
            (_, true) => "Ask anything. Type / for commands and @ for files.",
            _ => "Reply…",
        };
        let room = (ui.ctx().content_rect().height() * 0.4).max(80.0);
        egui::ScrollArea::vertical().id_salt("text").max_height(room).auto_shrink([false, true]).show(ui, |ui| {
            let edit = TextEdit::multiline(&mut self.text)
                .id(id)
                .hint_text(hint)
                .font(FontId::proportional(env.text_size))
                .frame(Frame::NONE.inner_margin(Margin::symmetric(8, 5)))
                .desired_width(f32::INFINITY)
                .desired_rows(1)
                // Tab goes to the next blank instead of the next button.
                .lock_focus(self.from_prompt)
                .return_key(KeyboardShortcut::new(Modifiers::SHIFT, Key::Enter));
            let mut output = edit.show(ui);
            text_menu(&output.response, &self.text, env.theme, |ui| {
                ui.separator();
                if menu_item(ui, icons::ATTACH, "Add files…", env.theme) {
                    actions.push(Action::AttachFiles(chat.meta.id.clone()));
                }
                if !self.text.trim().is_empty() && menu_item(ui, icons::QUOTE, "Save as a prompt…", env.theme) {
                    actions.push(Action::Name(Naming::Prompt(self.text.trim().to_owned())));
                }
            });
            let at = |byte: usize| CCursor::new(self.text[..byte].chars().count());
            let blank = self.select.take().map(|part| CCursorRange::two(at(part.start), at(part.end)));
            let end = std::mem::take(&mut self.cursor_to_end).then(|| CCursorRange::one(at(self.text.len())));
            if let Some(range) = blank.or(end) {
                output.state.cursor.set_char_range(Some(range));
                output.state.store(ui.ctx(), id);
                ui.ctx().request_repaint();
            }
            // Typing goes here without a click, unless something else has the keyboard.
            let free = ui.memory(|memory| memory.focused().is_none());
            if env.focused && !env.covered && free && !Popup::is_any_open(ui.ctx()) {
                ui.memory_mut(|memory| memory.request_focus(id));
            }
        });
    }

    /// Messages waiting for their turn. They can still be taken back.
    fn queue(&mut self, ui: &mut Ui, chat: &mut Conversation, env: &Env<'_>) {
        let theme = env.theme;
        let mut back = None;
        for (index, message) in chat.queue.iter().enumerate() {
            let (rect, _) = ui.allocate_exact_size(vec2(ui.available_width(), 30.0), Sense::hover());
            ui.painter().rect_filled(rect.shrink2(vec2(8.0, 1.0)), 8.0, theme.highlight(0.6));
            let center = rect.center().y;
            symbol(ui.painter(), pos2(rect.left() + 24.0, center), icons::HISTORY, 12.0, theme.dim);
            line(ui.painter(), pos2(rect.left() + 40.0, center), &message.text, 13.0, theme.dim, rect.width() - 90.0);
            let button = Rect::from_center_size(pos2(rect.right() - 26.0, center), Vec2::splat(24.0));
            let id = ui.scope_id().with(("queued", index));
            if icon_button_at(ui, button, id, icons::EDIT, "Take back and edit", theme).clicked() {
                back = Some(index);
            }
        }
        if let Some(index) = back {
            let message = chat.queue.remove(index);
            self.set(message.text);
            message.files.into_iter().for_each(|file| self.attach(file));
        }
    }

    fn attachments(&mut self, ui: &mut Ui, env: &mut Env<'_>) {
        if self.files.is_empty() {
            return;
        }
        let theme = env.theme;
        let mut removed = None;
        ui.horizontal_wrapped(|ui| {
            for (index, file) in self.files.iter().enumerate() {
                let picture = env.thumbs.size(ui.ctx(), file).and_then(|_| env.thumbs.texture(file));
                let file_name = paths::short_name(file);
                let name = elided(ui.painter(), &file_name, 13.0, theme.text, 180.0);
                let (rect, response) = ui.allocate_exact_size(vec2(name.size().x + 66.0, 34.0), Sense::hover());
                let center = rect.center().y;
                ui.painter().rect_filled(rect, 9.0, theme.highlight(0.9));
                let icon = Rect::from_center_size(pos2(rect.left() + 19.0, center), Vec2::splat(26.0));
                match picture {
                    Some(texture) => egui::Image::new((texture, icon.size())).corner_radius(5).paint_at(ui, icon),
                    None => file_icons::file(ui.painter(), icon.center(), &file_name, 18.0),
                }
                ui.painter().galley(pos2(rect.left() + 37.0, center - name.size().y / 2.0), name, theme.text);
                let close = Rect::from_center_size(pos2(rect.right() - 14.0, center), Vec2::splat(20.0));
                let id = ui.scope_id().with(("file", index));
                if icon_button_at(ui, close, id, icons::CLOSE, "Remove", theme).clicked() {
                    removed = Some(index);
                }
                response.on_hover_text(file.display().to_string());
            }
        });
        if let Some(index) = removed {
            self.files.remove(index);
        }
    }

    /// Pictures on the clipboard, such as screenshots, become attachments.
    fn paste_pictures(&mut self, ui: &Ui) {
        let pictures: Vec<Arc<ColorImage>> = ui.input(|i| {
            let pasted = i.events.iter().filter_map(|event| match event {
                Event::PasteImage(picture) => Some(picture.clone()),
                _ => None,
            });
            pasted.collect()
        });
        for picture in pictures {
            let (sender, done) = mpsc::channel();
            let ctx = ui.ctx().clone();
            std::thread::spawn(move || {
                if let Some(path) = save_picture(&picture) {
                    let _ = sender.send(path);
                }
                ctx.request_repaint();
            });
            self.pasting.push(done);
        }
    }

    fn collect_pictures(&mut self) {
        let mut saved = Vec::new();
        self.pasting.retain(|pending| match pending.try_recv() {
            Ok(path) => {
                saved.push(path);
                false
            }
            Err(error) => error == TryRecvError::Empty,
        });
        saved.into_iter().for_each(|path| self.attach(path));
    }

    fn popup(&self, ui: &Ui, anchor: Rect, list: &Suggestions, env: &Env<'_>) -> Option<usize> {
        const ROW: f32 = 30.0;
        let theme = env.theme;
        let size = vec2(anchor.width().min(560.0), list.len() as f32 * ROW + 12.0);
        let above = anchor.top() - size.y - 6.0;
        let top = if above > ui.ctx().content_rect().top() + 40.0 { above } else { anchor.bottom() + 6.0 };
        let mut chosen = None;
        let area = egui::Area::new(Id::unique("suggestions")).order(egui::Order::Foreground);
        area.fixed_pos(pos2(anchor.left(), top)).show(ui.ctx(), |ui| {
            let (rect, _) = ui.allocate_exact_size(size, Sense::hover());
            let painter = ui.painter().clone();
            painter.rect(rect, 10.0, theme.raised, Stroke::new(1.0, theme.line), StrokeKind::Inside);
            for index in 0..list.len() {
                let top = rect.top() + 6.0 + index as f32 * ROW;
                let row = Rect::from_min_size(pos2(rect.left() + 6.0, top), vec2(size.x - 12.0, ROW));
                let response = ui.interact(row, ui.scope_id().with(index), Sense::click());
                if index == self.selected || response.hovered() {
                    painter.rect_filled(row, 6.0, theme.highlight(if index == self.selected { 1.3 } else { 0.7 }));
                }
                let (name, detail, which) = list.row(index);
                let center = row.center().y;
                let at = pos2(row.left() + 16.0, center);
                match which {
                    Some(which) => symbol(&painter, at, which, 12.0, theme.dim),
                    None => file_icons::file(&painter, at, name, 16.0),
                }
                let end = line(&painter, pos2(row.left() + 32.0, center), name, 13.5, theme.text, size.x * 0.5);
                line(&painter, pos2(end + 10.0, center), detail, 12.0, theme.dim, row.right() - end - 18.0);
                if response.clicked() {
                    chosen = Some(index);
                }
            }
        });
        chosen
    }
}

fn save_picture(picture: &ColorImage) -> Option<PathBuf> {
    let (width, height) = (picture.width() as u32, picture.height() as u32);
    let pixels = picture.pixels().iter().flat_map(|pixel| pixel.to_srgba_unmultiplied()).collect();
    let folder = paths::data_dir().join("pasted");
    let now = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).unwrap_or_default();
    let path = folder.join(format!("picture-{}.png", now.as_millis()));
    std::fs::create_dir_all(&folder).ok()?;
    image::RgbaImage::from_raw(width, height, pixels)?.save(&path).ok()?;
    Some(path)
}

/// Send, or stop while something is running.
fn round_button(ui: &mut Ui, stop: bool, enabled: bool, env: &Env<'_>) -> bool {
    let theme = env.theme;
    let sense = if enabled { Sense::click() } else { Sense::hover() };
    let (rect, response) = ui.allocate_exact_size(Vec2::splat(32.0), sense);
    let on_accent = if theme.dark { theme.chrome } else { theme.raised };
    let (fill, color) = match (enabled, response.hovered()) {
        (true, false) => (theme.accent, on_accent),
        (true, true) => (theme.accent.gamma_multiply(0.85), on_accent),
        (false, _) => (theme.highlight(1.0), theme.dim),
    };
    ui.painter().circle_filled(rect.center(), 16.0, fill);
    if stop {
        ui.painter().rect_filled(Rect::from_center_size(rect.center(), Vec2::splat(10.0)), 2.0, color);
    } else {
        symbol(ui.painter(), rect.center() + vec2(1.0, 0.0), icons::SEND, 14.0, color);
    }
    let hint = if stop { "Stop (Esc)" } else { "Send (Enter). Shift+Enter starts a new line." };
    response.widget_info(|| egui::WidgetInfo::labeled(egui::Role::Button, enabled, hint));
    let clicked = response.clicked();
    response.on_hover_text(hint);
    clicked
}

/// The folder the assistant works in. It is fixed with the first message.
fn folder_chip(
    ui: &mut Ui,
    chat: &mut Conversation,
    tight: bool,
    separate: &mut bool,
    env: &Env<'_>,
    actions: &mut Vec<Action>,
) {
    let theme = env.theme;
    let full = chat.meta.cwd.display().to_string();
    let name = if tight { String::new() } else { paths::short_name(chat.meta.project()) };
    let in_copy = *separate || chat.meta.copy.is_some();
    let (which, color) = if in_copy { (icons::MERGE, theme.accent) } else { (icons::FOLDER, theme.dim) };
    let button = chip(ui, which, &name, color, theme);
    if !chat.items.is_empty() {
        let hint = "The folder it works in. Start a new conversation to use another one.";
        if button.on_hover_text(format!("{full}\n{hint}")).clicked() {
            actions.push(Action::ShowFiles);
        }
        return;
    }
    let button = button.on_hover_text(if in_copy { format!("A copy of {full}") } else { full });
    let below = [RectAlign::TOP_START];
    Popup::menu(&button).align(RectAlign::BOTTOM_START).align_alternatives(&below).show(|ui| {
        ui.set_width(300.0);
        ui.spacing_mut().item_spacing.y = 1.0;
        for folder in env.folders.iter().take(10) {
            let (rect, response) = ui.allocate_exact_size(vec2(ui.available_width(), 28.0), Sense::click());
            if response.hovered() || response.has_focus() {
                ui.painter().rect_filled(rect, 5.0, theme.highlight(1.0));
            }
            let center = rect.center().y;
            symbol(ui.painter(), pos2(rect.left() + 15.0, center), icons::FOLDER, 13.0, theme.dim);
            let font = FontId::proportional(13.5);
            let at = pos2(rect.left() + 32.0, center);
            ui.painter().text(at, Align2::LEFT_CENTER, paths::short_name(folder), font, theme.text);
            if response.on_hover_text(folder.display().to_string()).clicked() {
                chat.meta.cwd.clone_from(folder);
                *separate = false;
                ui.close();
            }
        }
        ui.separator();
        if menu_item(ui, icons::FOLDER_OPEN, "Choose another folder…", theme) {
            *separate = false;
            actions.push(Action::PickFolder(chat.meta.id.clone()));
        }
        if copies::is_possible(&chat.meta.cwd) {
            ui.separator();
            ui.horizontal_wrapped(|ui| {
                ui.add_space(8.0);
                ui.checkbox(separate, "Work in a copy of the project")
                    .on_hover_text("Uses a Git worktree, so your own files stay as they are until you merge.");
            });
        }
    });
}

/// Best matches for a query, by file name first. Returns positions in the list.
pub fn find_files(files: &[String], query: &str, most: usize) -> Vec<usize> {
    let rank = |path: &String| {
        let lower = path.to_lowercase();
        let name = lower.rsplit('/').next().unwrap_or(&lower);
        match () {
            () if name.starts_with(query) => Some(0),
            () if name.contains(query) => Some(1),
            () if lower.contains(query) => Some(2),
            () => None,
        }
    };
    let found = files.iter().enumerate().filter_map(|(index, path)| Some((rank(path)?, path.len(), index)));
    let mut found: Vec<(i32, usize, usize)> = found.collect();
    found.sort_unstable();
    found.into_iter().take(most).map(|(.., index)| index).collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn files_are_found_by_name_before_folder() {
        let files: Vec<String> = ["app/lib.rs", "src/app.rs", "src/map.rs", "x.txt"].map(str::to_owned).into();
        let names: Vec<&str> = find_files(&files, "app", 5).into_iter().map(|index| files[index].as_str()).collect();
        assert_eq!(names, ["src/app.rs", "app/lib.rs"]);
    }

    #[test]
    fn quotes_go_above_the_answer() {
        let mut composer = Composer::default();
        composer.quote("one\n\ntwo\n");
        assert_eq!(composer.text, "> one\n>\n> two\n\n");
        composer.set("Why?".into());
        composer.quote("three");
        assert_eq!(composer.text, "Why?\n\n> three\n\n");
    }

    #[test]
    fn accepting_a_file_replaces_the_typed_part() {
        let mut composer = Composer { text: "look at @ap".into(), ..Composer::default() };
        let list = Suggestions::Files(Arc::new(vec!["src/app.rs".into()]), vec![0]);
        composer.accept(&list, 0, Path::new("root"), &[]);
        assert_eq!(composer.text, "look at `src/app.rs` ");
        assert_eq!(composer.files, [Path::new("root").join("src/app.rs")]);
    }

    #[test]
    fn accepting_a_prompt_selects_its_first_blank() {
        let mut composer = Composer { text: "/rev".into(), ..Composer::default() };
        let prompts = [Prompt { name: "review".into(), text: "Review {{file}} for {{what}}.".into() }];
        let list = Suggestions::Commands(vec![("review".into(), String::new())], 1);
        composer.accept(&list, 0, Path::new("root"), &prompts);
        assert_eq!(composer.text, prompts[0].text);
        assert_eq!((composer.select, composer.from_prompt), (Some(7..15), true));
    }
}
