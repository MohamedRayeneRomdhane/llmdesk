//! A file in a pane: text to edit, rendered Markdown, or a picture.

use std::ops::Range;
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::sync::mpsc::{self, Receiver, TryRecvError};
use std::time::{Duration, Instant};

use egui::text::{CCursor, CCursorRange, LayoutJob};
use egui::{
    Align, Align2, Color32, ColorImage, Context, FontId, Frame, Key, KeyboardShortcut, Label, Layout, Margin,
    Modifiers, Panel, Rect, RichText, ScrollArea, TextEdit, TextureHandle, TextureOptions, Ui, pos2, vec2,
};
use llmdesk_core::chat::image_type;
use llmdesk_core::files::{self, TextFile};
use llmdesk_core::paths;
use llmdesk_rich::{Document, Part, Style, code};

use crate::app::Action;
use crate::menus::{part_items, selected_text, text_menu};
use crate::theme::Theme;
use crate::widgets::{dim, elided, icon_button, menu_item, menu_width, primary_button};
use crate::{file_icons, icons};

const SAVE: KeyboardShortcut = KeyboardShortcut::new(Modifiers::CTRL, Key::S);
const FIND: KeyboardShortcut = KeyboardShortcut::new(Modifiers::CTRL, Key::F);
/// How often an open file is compared with the one on disk, while something happens on screen.
const CHECK: Duration = Duration::from_secs(1);

enum Loaded {
    Text(TextFile),
    Picture(ColorImage),
}

enum State {
    Reading(Receiver<Result<Loaded, String>>),
    Text(TextFile),
    Picture(TextureHandle),
    Problem(String),
}

pub struct FileView {
    pub path: PathBuf,
    state: State,
    /// As edited. Equal to the file's text while nothing is unsaved.
    text: String,
    /// Coloured text, and what it was made from.
    job: Option<(String, f32, bool, LayoutJob)>,
    /// Starts of the lines, for files that are too large to edit.
    lines: Vec<usize>,
    preview: Option<Document>,
    show_preview: bool,
    checked: Instant,
    /// The file changed on disk while there are unsaved changes here.
    conflict: bool,
    problem: Option<String>,
    find: Option<Find>,
    /// What the last click with the right button was on, and what was selected.
    target: (Option<Part>, String),
}

#[derive(Default)]
struct Find {
    query: String,
    /// Byte offset to continue from.
    from: usize,
    found: Option<Range<usize>>,
    focus: bool,
}

impl FileView {
    pub fn new(path: PathBuf) -> Self {
        let show_preview = is_markdown(&path);
        Self {
            path,
            // Replaced when it is first shown.
            state: State::Reading(mpsc::channel().1),
            text: String::new(),
            job: None,
            lines: Vec::new(),
            preview: None,
            show_preview,
            checked: Instant::now(),
            conflict: false,
            problem: None,
            find: None,
            target: (None, String::new()),
        }
    }

    /// Shows the text instead of the rendered form, to write in it.
    pub fn edit(mut self) -> Self {
        self.show_preview = false;
        self
    }

    pub fn is_unsaved(&self) -> bool {
        matches!(&self.state, State::Text(file) if file.text != self.text)
    }

    fn read(&mut self, ctx: &Context) {
        let (sender, pending) = mpsc::channel();
        let (path, ctx) = (self.path.clone(), ctx.clone());
        std::thread::spawn(move || {
            let _ = sender.send(load(&path));
            ctx.request_repaint();
        });
        (self.state, self.checked) = (State::Reading(pending), Instant::now());
    }

    fn receive(&mut self, ctx: &Context) {
        let State::Reading(pending) = &self.state else { return self.compare(ctx) };
        match pending.try_recv() {
            Ok(Ok(Loaded::Text(file))) => {
                self.text.clone_from(&file.text);
                self.lines = std::iter::once(0).chain(file.text.match_indices('\n').map(|(at, _)| at + 1)).collect();
                (self.preview, self.conflict) = (None, false);
                self.state = State::Text(file);
            }
            Ok(Ok(Loaded::Picture(picture))) => {
                let name = self.path.display().to_string();
                self.state = State::Picture(ctx.load_texture(name, picture, TextureOptions::LINEAR));
            }
            Ok(Err(problem)) => self.state = State::Problem(problem),
            Err(TryRecvError::Empty) => {}
            Err(TryRecvError::Disconnected) => self.read(ctx),
        }
    }

    /// Follows changes by others, unless that would lose something.
    fn compare(&mut self, ctx: &Context) {
        if self.checked.elapsed() < CHECK {
            return;
        }
        self.checked = Instant::now();
        let State::Text(file) = &self.state else { return };
        if files::modified(&self.path).is_none_or(|modified| modified == file.modified) {
            return;
        }
        if self.is_unsaved() {
            self.conflict = true;
        } else if let Ok(file) = files::read(&self.path) {
            // Read right here, so the view neither flickers nor loses its place.
            self.lines = std::iter::once(0).chain(file.text.match_indices('\n').map(|(at, _)| at + 1)).collect();
            self.text.clone_from(&file.text);
            (self.state, self.preview) = (State::Text(file), None);
            ctx.request_repaint();
        }
    }

    fn save(&mut self, force: bool) {
        let State::Text(file) = &mut self.state else { return };
        let changed = files::modified(&self.path).is_some_and(|modified| modified != file.modified);
        if changed && !force {
            self.conflict = true;
            return;
        }
        match files::save(&self.path, &self.text, file) {
            Ok(()) => (self.problem, self.conflict, self.preview) = (None, false, None),
            Err(problem) => self.problem = Some(problem),
        }
    }

    pub fn show(&mut self, ui: &mut Ui, size: f32, active: bool, theme: &Theme) -> Vec<Action> {
        let mut actions = Vec::new();
        self.receive(ui.ctx());
        ui.spacing_mut().item_spacing = vec2(0.0, 0.0);
        if active && ui.input_mut(|i| i.consume_shortcut(&SAVE)) {
            self.save(false);
        }
        if active && ui.input_mut(|i| i.consume_shortcut(&FIND)) && matches!(self.state, State::Text(_)) {
            self.open_find();
        }
        let top = Panel::top(ui.scope_id().with("title")).frame(Frame::NONE).exact_size(38.0);
        top.show(ui, |ui| self.title(ui, theme, &mut actions));
        self.notes(ui, theme);
        let jump = self.find_bar(ui, theme);

        match &self.state {
            State::Reading(_) => {}
            State::Problem(problem) => {
                let text = RichText::new(problem).color(theme.dim);
                ui.centered_and_justified(|ui| ui.add(Label::new(text).wrap()));
            }
            State::Picture(texture) => {
                let area = ui.available_rect_before_wrap().shrink(20.0);
                let natural = texture.resolution_vec2() / ui.ctx().pixels_per_point();
                let scale = (area.size() / natural).min_elem().min(1.0);
                let rect = Rect::from_center_size(area.center(), natural * scale);
                egui::Image::new((texture.id(), rect.size())).paint_at(ui, rect);
            }
            State::Text(_) if self.show_preview => self.rendered(ui, size, theme, &mut actions),
            State::Text(file) if file.partial || self.text.len() > files::EDITABLE => {
                self.reader(ui, size, theme, jump);
            }
            State::Text(_) => self.editor(ui, size, active, theme, jump, &mut actions),
        }
        actions
    }

    fn open_find(&mut self) {
        let query = self.find.take().map(|find| find.query).unwrap_or_default();
        self.find = Some(Find { query, focus: true, ..Find::default() });
        self.show_preview = false;
    }

    fn title(&mut self, ui: &mut Ui, theme: &Theme, actions: &mut Vec<Action>) {
        let unsaved = self.is_unsaved();
        ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
            ui.add_space(8.0);
            ui.spacing_mut().item_spacing.x = 4.0;
            if icon_button(ui, icons::CLOSE, "Close (Ctrl+W)", theme).clicked() {
                actions.push(Action::CloseFile(self.path.clone()));
            }
            if icon_button(ui, icons::FOLDER_OPEN, "Show in Explorer", theme).clicked() {
                actions.push(Action::Reveal(self.path.clone()));
            }
            if icon_button(ui, icons::ATTACH, "Add to the message", theme).clicked() {
                actions.push(Action::Attach(self.path.clone()));
            }
            if matches!(self.state, State::Text(_)) {
                if is_markdown(&self.path) {
                    let (icon, hint) = match self.show_preview {
                        true => (icons::EDIT, "Edit the text"),
                        false => (icons::EYE, "Show it formatted"),
                    };
                    if icon_button(ui, icon, hint, theme).clicked() {
                        self.show_preview ^= true;
                    }
                }
                if unsaved && primary_button(ui, "Save", theme).on_hover_text("Ctrl+S").clicked() {
                    self.save(false);
                }
            }
            ui.with_layout(Layout::left_to_right(Align::Center), |ui| {
                let (rect, response) = ui.allocate_exact_size(ui.available_size(), egui::Sense::click());
                let center = rect.center().y;
                let painter = ui.painter_at(rect);
                let name = paths::short_name(&self.path);
                file_icons::file(&painter, pos2(rect.left() + 18.0, center), &name, 18.0);
                let name = name + if unsaved { " •" } else { "" };
                let name = elided(&painter, &name, 14.0, theme.text, rect.width() - 40.0);
                let end = rect.left() + 34.0 + name.size().x;
                painter.galley(pos2(rect.left() + 34.0, center - name.size().y / 2.0), name, theme.text);
                let folder = self.path.parent().map(|folder| folder.display().to_string()).unwrap_or_default();
                if rect.right() - end > 80.0 {
                    let folder = elided(&painter, &folder, 12.0, theme.dim, rect.right() - end - 20.0);
                    painter.galley(pos2(end + 10.0, center - folder.size().y / 2.0), folder, theme.dim);
                }
                response.context_menu(|ui| {
                    menu_width(ui);
                    if menu_item(ui, icons::COPY, "Copy path", theme) {
                        ui.ctx().copy_text(self.path.display().to_string());
                    }
                    self.close_item(ui, theme, actions);
                });
                if response.middle_clicked() {
                    actions.push(Action::CloseFile(self.path.clone()));
                }
                response.on_hover_text(self.path.display().to_string());
            });
        });
        let rect = ui.max_rect();
        ui.painter().hline(rect.x_range(), rect.bottom(), egui::Stroke::new(1.0, theme.line));
    }

    fn close_item(&self, ui: &mut Ui, theme: &Theme, actions: &mut Vec<Action>) {
        if menu_item(ui, icons::CLOSE, "Close file", theme) {
            actions.push(Action::CloseFile(self.path.clone()));
        }
    }

    /// Anything the user should know before going on.
    fn notes(&mut self, ui: &mut Ui, theme: &Theme) {
        let partial = matches!(&self.state, State::Text(file) if file.partial);
        let large = matches!(&self.state, State::Text(_)) && self.text.len() > files::EDITABLE;
        let (mut reload, mut overwrite) = (false, false);
        let mut note = |text: &str, color: Color32, buttons: bool| {
            let top = Panel::top(ui.scope_id().with(text)).show_separator_line(false);
            let fill = color.gamma_multiply(0.14);
            top.frame(Frame::new().fill(fill).inner_margin(Margin::symmetric(14, 6))).show(ui, |ui| {
                ui.horizontal_wrapped(|ui| {
                    ui.spacing_mut().item_spacing = vec2(8.0, 4.0);
                    ui.label(text);
                    if buttons {
                        reload = ui.button("Show the new version").on_hover_text("Discards your changes").clicked();
                        overwrite = ui.button("Keep mine").on_hover_text("Replaces the file").clicked();
                    }
                });
            });
        };
        if self.conflict {
            note("This file was changed by someone else while you edited it.", theme.accent, true);
        }
        if let Some(problem) = &self.problem {
            note(problem, theme.danger, false);
        }
        if partial {
            note("This file is very large. Only its beginning is shown.", theme.dim, false);
        } else if large {
            note("This file is too large to edit here.", theme.dim, false);
        }
        if reload {
            self.read(ui.ctx());
        } else if overwrite {
            self.save(true);
        }
    }

    /// Returns the byte range of the match to show.
    fn find_bar(&mut self, ui: &mut Ui, theme: &Theme) -> Option<Range<usize>> {
        let find = self.find.as_mut()?;
        let (mut next, mut close) = (false, false);
        let frame = Frame::new().inner_margin(Margin::symmetric(12, 6));
        Panel::top(ui.scope_id().with("find")).frame(frame).show(ui, |ui| {
            ui.horizontal(|ui| {
                ui.spacing_mut().item_spacing.x = 8.0;
                let edit = TextEdit::singleline(&mut find.query).hint_text("Find").desired_width(220.0);
                let edit = ui.add(edit.margin(vec2(8.0, 5.0)));
                text_menu(&edit, &find.query, theme, |_| {});
                if std::mem::take(&mut find.focus) {
                    edit.request_focus();
                }
                if edit.changed() {
                    (find.from, find.found) = (0, None);
                }
                // The field gives up its focus on Enter, but the next Enter should continue.
                if edit.lost_focus() && ui.input(|i| i.key_pressed(Key::Enter)) {
                    next = true;
                    edit.request_focus();
                }
                close = ui.input(|i| i.key_pressed(Key::Escape));
                let count = if find.query.is_empty() { 0 } else { count(&self.text, &find.query) };
                let text = match count {
                    0 if find.query.is_empty() => String::new(),
                    0 => "Not found".into(),
                    1 => "1 match".into(),
                    count => format!("{count} matches, Enter for the next"),
                };
                ui.label(dim(text, theme));
                ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                    close |= icon_button(ui, icons::CLOSE, "Close (Esc)", theme).clicked();
                });
            });
        });
        let mut found = None;
        if next && !find.query.is_empty() {
            let from = find.from.min(self.text.len());
            let at = search(&self.text, &find.query, from).or_else(|| search(&self.text, &find.query, 0));
            if let Some(range) = at {
                (find.from, find.found) = (range.end, Some(range.clone()));
                found = Some(range);
            }
        }
        if close {
            self.find = None;
        }
        found
    }

    fn rendered(&mut self, ui: &mut Ui, size: f32, theme: &Theme, actions: &mut Vec<Action>) {
        let document = self.preview.get_or_insert_with(|| {
            // The block with names and settings at the start is not part of the text.
            let text = self.text.strip_prefix("---\n").and_then(|rest| Some(rest.split_once("\n---\n")?.1));
            Document::new(text.unwrap_or(&self.text))
        });
        let area = ui.interact(ui.available_rect_before_wrap(), ui.scope_id().with("rendered"), egui::Sense::hover());
        ScrollArea::vertical().auto_shrink([false, false]).show(ui, |ui| {
            let area = ui.available_width();
            let width = (area - 48.0).min(760.0);
            ui.horizontal_top(|ui| {
                ui.add_space((area - width) / 2.0);
                ui.vertical(|ui| {
                    ui.set_width(width);
                    ui.add_space(18.0);
                    let part = document.show(ui, Style { palette: theme.rich, size });
                    if ui.input(|i| i.pointer.secondary_clicked()) {
                        self.target = (part, selected_text(ui.ctx()));
                    }
                    ui.add_space(30.0);
                });
            });
        });
        area.container_context_menu(|ui| {
            menu_width(ui);
            part_items(ui, self.target.0.as_ref(), &self.target.1, theme);
            if menu_item(ui, icons::COPY, "Copy everything", theme) {
                ui.ctx().copy_text(self.text.clone());
            }
            if menu_item(ui, icons::EDIT, "Edit the text", theme) {
                self.show_preview = false;
            }
            self.close_item(ui, theme, actions);
        });
    }

    fn editor(
        &mut self,
        ui: &mut Ui,
        size: f32,
        active: bool,
        theme: &Theme,
        jump: Option<Range<usize>>,
        actions: &mut Vec<Action>,
    ) {
        let language = code::of_file(&self.path.to_string_lossy()).to_owned();
        let (mut save, mut find, mut close, unsaved) = (false, false, false, self.is_unsaved());
        let cached = &mut self.job;
        let mut layouter = |ui: &Ui, buffer: &dyn egui::TextBuffer, _: f32| {
            let text = buffer.as_str();
            let known =
                cached.take().filter(|(known, at, dark, _)| *at == size && *dark == theme.dark && known == text);
            let (text, .., job) = known.unwrap_or_else(|| {
                (text.to_owned(), size, theme.dark, code::layout(&language, text, size, theme.rich))
            });
            let galley = ui.fonts_mut(|fonts| fonts.layout_job(job.clone()));
            *cached = Some((text, size, theme.dark, job));
            galley
        };
        let digits = self.lines.len().max(1).ilog10() + 1;
        let gutter = 26.0 + digits.max(3) as f32 * size * 0.6;
        let id = ui.scope_id().with(("text", &self.path));
        if egui::text_edit::TextEditState::load(ui.ctx(), id).is_none() {
            // Otherwise writing would begin at the end.
            let mut state = egui::text_edit::TextEditState::default();
            state.cursor.set_char_range(Some(CCursorRange::one(CCursor::new(0))));
            state.store(ui.ctx(), id);
        }
        ScrollArea::both().auto_shrink([false, false]).show(ui, |ui| {
            let room = ui.available_size();
            let edit = TextEdit::multiline(&mut self.text)
                .id(id)
                .code_editor()
                .frame(Frame::NONE.inner_margin(Margin { left: gutter as i8, right: 12, top: 10, bottom: 10 }))
                .desired_width(room.x.max(100.0) - gutter - 12.0)
                .min_size(room)
                .layouter(&mut layouter);
            let mut output = edit.show(ui);
            text_menu(&output.response, &self.text, theme, |ui| {
                ui.separator();
                find = menu_item(ui, icons::SEARCH, "Find…", theme);
                save = unsaved && menu_item(ui, icons::DONE, "Save", theme);
                close = menu_item(ui, icons::CLOSE, "Close file", theme);
            });
            let clip = ui.clip_rect();
            let font = FontId::monospace(size * 0.92);
            let rows = &output.galley.rows;
            let top = output.galley_pos.y;
            let first = rows.partition_point(|row| top + row.rect().bottom() < clip.top());
            for (number, row) in rows.iter().enumerate().skip(first) {
                let rect = row.rect().translate(output.galley_pos.to_vec2());
                if rect.top() > clip.bottom() {
                    break;
                }
                let at = pos2(clip.left() + gutter - 14.0, rect.center().y);
                // Stays in place while the text scrolls sideways.
                let behind = Rect::from_min_max(pos2(clip.left(), rect.top()), pos2(at.x + 6.0, rect.bottom()));
                ui.painter().rect_filled(behind, 0.0, theme.surface);
                ui.painter().text(at, Align2::RIGHT_CENTER, number + 1, font.clone(), theme.dim.gamma_multiply(0.7));
            }
            if output.response.changed() {
                self.lines = std::iter::once(0).chain(self.text.match_indices('\n').map(|(at, _)| at + 1)).collect();
            }
            if let Some(range) = jump {
                let index = |byte: usize| CCursor::new(self.text[..byte].chars().count());
                let range = CCursorRange::two(index(range.start), index(range.end));
                output.state.cursor.set_char_range(Some(range));
                let at = output.galley.pos_from_cursor(range.primary).translate(output.galley_pos.to_vec2());
                output.state.store(ui.ctx(), id);
                ui.scroll_to_rect(at.expand2(vec2(60.0, 80.0)), None);
            }
            // The editor shows its selection only while it has the keyboard.
            let found = self.find.as_ref().and_then(|find| find.found.clone());
            if let Some(range) = found.filter(|range| self.text.get(range.clone()).is_some()) {
                let place = |byte: usize| {
                    let cursor = CCursor::new(self.text[..byte].chars().count());
                    output.galley.pos_from_cursor(cursor).translate(output.galley_pos.to_vec2())
                };
                let rect = place(range.start).union(place(range.end)).expand2(vec2(2.0, 0.0));
                ui.painter().rect_filled(rect, 3.0, theme.accent.gamma_multiply(0.3));
            }
            let nothing_focused = ui.memory(|memory| memory.focused().is_none());
            if active && nothing_focused && self.find.is_none() && !egui::Popup::is_any_open(ui.ctx()) {
                ui.memory_mut(|memory| memory.request_focus(id));
            }
        });
        if find {
            self.open_find();
        } else if save {
            self.save(false);
        } else if close {
            actions.push(Action::CloseFile(self.path.clone()));
        }
    }

    /// Only lays out the lines on screen.
    fn reader(&self, ui: &mut Ui, size: f32, theme: &Theme, jump: Option<Range<usize>>) {
        let language = code::of_file(&self.path.to_string_lossy()).to_owned();
        let height = (size * 1.45).round();
        let mut area = ScrollArea::both().auto_shrink([false, false]);
        if let Some(range) = jump {
            let line = self.lines.partition_point(|start| *start <= range.start).saturating_sub(1);
            area = area.vertical_scroll_offset((line as f32 * height - 100.0).max(0.0));
        }
        let found = self.find.as_ref().and_then(|find| find.found.as_ref()).map(|range| range.start);
        area.show_rows(ui, height, self.lines.len(), |ui, rows| {
            for row in rows {
                let start = self.lines[row];
                let end = self.lines.get(row + 1).map_or(self.text.len(), |next| next - 1);
                // A single line can be the whole file.
                let line: String = self.text[start..end].chars().take(2000).collect();
                ui.horizontal(|ui| {
                    ui.set_height(height);
                    if found.is_some_and(|at| (start..=end).contains(&at)) {
                        let top = ui.max_rect().top();
                        let row = Rect::from_x_y_ranges(ui.clip_rect().x_range(), top..=top + height);
                        ui.painter().rect_filled(row, 0.0, theme.accent.gamma_multiply(0.2));
                    }
                    ui.add_space(8.0);
                    let number = RichText::new(format!("{:>6}", row + 1)).monospace().size(size * 0.92);
                    ui.add(Label::new(number.color(theme.dim.gamma_multiply(0.7))).selectable(false));
                    ui.add_space(16.0);
                    ui.add(Label::new(Arc::new(code::layout(&language, &line, size, theme.rich))).extend());
                });
            }
        });
    }
}

fn is_markdown(path: &Path) -> bool {
    path.extension().is_some_and(|extension| extension.eq_ignore_ascii_case("md"))
}

fn load(path: &Path) -> Result<Loaded, String> {
    if image_type(path).is_none_or(|media| media == "image/gif") {
        return files::read(path).map(Loaded::Text);
    }
    const LARGEST: u32 = 2048;
    let picture = image::open(path).map_err(|error| format!("The picture could not be read: {error}"))?;
    let large = picture.width().max(picture.height()) > LARGEST;
    let pixels = if large { picture.thumbnail(LARGEST, LARGEST) } else { picture }.to_rgba8();
    let size = [pixels.width() as usize, pixels.height() as usize];
    Ok(Loaded::Picture(ColorImage::from_rgba_unmultiplied(size, pixels.as_raw())))
}

/// The next place that says `query`, in any case. Only ASCII letters are compared without case, so
/// that positions stay the same.
fn search(text: &str, query: &str, from: usize) -> Option<Range<usize>> {
    let (haystack, needle) = (text.as_bytes(), query.as_bytes());
    let mut windows = haystack.get(from..)?.windows(needle.len());
    let at = from + windows.position(|window| window.eq_ignore_ascii_case(needle))?;
    text.is_char_boundary(at).then_some(at..at + needle.len())
}

fn count(text: &str, query: &str) -> usize {
    let (mut count, mut from) = (0, 0);
    while let Some(range) = search(text, query, from) {
        (count, from) = (count + 1, range.end);
    }
    count
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn finds_without_case_and_continues() {
        let text = "Über App, app and APP";
        assert_eq!(count(text, "app"), 3);
        assert_eq!(search(text, "APP", 0), Some(6..9));
        assert_eq!(search(text, "app", 9), Some(11..14));
        assert_eq!(search(text, "ü", 0), None);
        assert_eq!(search(text, "Ü", 0), Some(0..2));
    }
}
