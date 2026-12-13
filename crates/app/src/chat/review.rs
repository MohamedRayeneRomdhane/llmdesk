//! The files an assistant changed, to keep or undo one by one.

use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::sync::mpsc::{self, Receiver, TryRecvError};

use egui::text::LayoutJob;
use egui::{
    Align, Context, Frame, Label, Layout, Margin, Rect, RichText, ScrollArea, Sense, Stroke, Ui, UiBuilder, pos2, vec2,
};
use llmdesk_core::changes::{self, FileChange, Look};
use llmdesk_core::chat::{Conversation, Diff, State};
use llmdesk_core::paths;
use llmdesk_rich::bold;

use super::diff;
use crate::app::Action;
use crate::theme::Theme;
use crate::widgets::{card, dim, icon_button, line, primary_button, symbol};
use crate::{file_icons, icons};

/// A changed file, compared with what is on disk.
struct Entry {
    change: FileChange,
    look: Look,
    counts: (usize, usize),
    open: bool,
    /// Laid out when first opened, for this theme.
    text: Option<(*const Theme, Arc<LayoutJob>)>,
}

enum News {
    Read(Vec<(FileChange, Look, (usize, usize))>),
    Undone(Vec<(PathBuf, Result<(), String>)>),
}

#[derive(Default)]
pub struct Review {
    /// Shown instead of the conversation.
    pub shown: bool,
    entries: Vec<Entry>,
    /// The state of the conversation the entries belong to.
    version: Option<u64>,
    pending: Option<Receiver<News>>,
    /// Asked once before everything is undone.
    sure: bool,
}

impl Review {
    /// Compares again after the assistant changed something. Nothing happens while it works, because
    /// the files are still moving then.
    pub fn update(&mut self, ctx: &Context, chat: &mut Conversation, actions: &mut Vec<Action>) {
        match self.pending.as_ref().map(Receiver::try_recv) {
            Some(Ok(News::Read(read))) => {
                self.pending = None;
                self.read(read, chat);
            }
            Some(Ok(News::Undone(results))) => {
                self.pending = None;
                let mut problems = Vec::new();
                for (path, result) in results {
                    match result {
                        Ok(()) => chat.keep(Some(&path)),
                        Err(problem) => problems.push(problem),
                    }
                }
                if !problems.is_empty() {
                    actions.push(Action::Notify(problems.join("\n")));
                }
                actions.push(Action::FilesChanged);
            }
            Some(Err(TryRecvError::Disconnected)) => self.pending = None,
            Some(Err(TryRecvError::Empty)) | None => {}
        }
        if chat.state() != State::Idle || self.pending.is_some() || self.version == Some(chat.version) {
            return;
        }
        self.version = Some(chat.version);
        let found = chat.changes();
        if found.is_empty() {
            return self.entries.clear();
        }
        self.work(ctx, move || {
            let read = found.into_iter().map(|change| {
                let look = changes::look(&change);
                let counts = match &look {
                    Look::Changed { before, now, .. } => diff::count(before, now),
                    _ => change.edits.iter().map(diff::counts).fold((0, 0), |(a, b), (c, d)| (a + c, b + d)),
                };
                (change, look, counts)
            });
            News::Read(read.collect())
        });
    }

    fn work(&mut self, ctx: &Context, work: impl FnOnce() -> News + Send + 'static) {
        let (sender, pending) = mpsc::channel();
        let ctx = ctx.clone();
        std::thread::spawn(move || {
            let _ = sender.send(work());
            ctx.request_repaint();
        });
        self.pending = Some(pending);
    }

    fn read(&mut self, read: Vec<(FileChange, Look, (usize, usize))>, chat: &mut Conversation) {
        let before = std::mem::take(&mut self.entries);
        let was_open = |path: &Path| before.iter().any(|entry| entry.open && entry.change.path == path);
        for (change, look, counts) in read {
            if look == Look::Gone {
                // The assistant or the user already took it back.
                chat.keep(Some(&change.path));
                continue;
            }
            let open = was_open(&change.path);
            self.entries.push(Entry { change, look, counts, open, text: None });
        }
        // Forgetting files that are gone is no news about the rest.
        self.version = Some(chat.version);
        self.sure = false;
    }

    /// Another program wrote to files.
    pub fn outdated(&mut self) {
        self.version = None;
    }

    pub fn is_empty(&self) -> bool {
        self.entries.is_empty()
    }

    /// "3 files changed" and their lines.
    pub fn summary(&self) -> (String, (usize, usize)) {
        let files = self.entries.len();
        let sum = self.entries.iter().fold((0, 0), |(a, b), entry| (a + entry.counts.0, b + entry.counts.1));
        (if files == 1 { "1 file changed".into() } else { format!("{files} files changed") }, sum)
    }

    pub fn keep_all(&mut self, chat: &mut Conversation) {
        chat.keep(None);
        self.entries.clear();
        (self.version, self.shown, self.sure) = (Some(chat.version), false, false);
    }

    /// Returns what the user asked for elsewhere.
    pub fn show(&mut self, ui: &mut Ui, chat: &mut Conversation, width: f32, theme: &'static Theme) -> Vec<Action> {
        let mut actions = Vec::new();
        let mut undo: Vec<FileChange> = Vec::new();
        let mut keep = None;
        let idle = chat.state() == State::Idle && self.pending.is_none();
        ScrollArea::vertical().id_salt("review").auto_shrink([false, false]).show(ui, |ui| {
            let area = ui.available_rect_before_wrap();
            let left = area.center().x - width / 2.0;
            let inner = Rect::from_min_size(pos2(left, area.top() + 14.0), vec2(width, f32::INFINITY));
            let mut ui = ui.new_child(UiBuilder::new().id_salt("files").max_rect(inner));
            ui.horizontal(|ui| {
                if icon_button(ui, icons::BACK, "Back to the conversation (Esc)", theme).clicked() {
                    self.shown = false;
                }
                ui.label(RichText::new("Changed files").font(bold(18.0)));
                ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                    ui.add_enabled_ui(idle && !self.entries.is_empty(), |ui| {
                        if primary_button(ui, "Keep all", theme).clicked() {
                            self.keep_all(chat);
                        }
                        let label = if self.sure { "Undo everything?" } else { "Undo all" };
                        let color = if self.sure { theme.danger } else { theme.text };
                        if ui.button(RichText::new(label).color(color)).clicked() {
                            if self.sure {
                                undo.extend(self.undoable().cloned());
                            }
                            self.sure = !self.sure;
                        }
                    });
                });
            });
            let about = "Keep what is good and undo the rest. Undo takes back only what the assistant wrote. Files that \
                         commands changed are not listed.";
            ui.add(Label::new(dim(about, theme)).wrap());
            ui.add_space(6.0);
            if self.entries.is_empty() {
                ui.add_space(20.0);
                let text = if self.pending.is_some() { "Comparing…" } else { "Nothing left to look at." };
                ui.label(dim(text, theme));
            }
            for entry in &mut self.entries {
                match entry.show(&mut ui, &chat.meta.cwd, idle, theme, &mut actions) {
                    Some(true) => keep = Some(entry.change.path.clone()),
                    Some(false) => undo.push(entry.change.clone()),
                    None => {}
                }
            }
            let bottom = ui.min_rect().bottom() + 20.0;
            ui.allocate_rect(Rect::from_min_max(inner.min, pos2(inner.right(), bottom)), Sense::hover());
        });
        if let Some(path) = keep {
            chat.keep(Some(&path));
            self.entries.retain(|entry| entry.change.path != path);
            self.version = Some(chat.version);
            self.shown &= !self.entries.is_empty();
        }
        if !undo.is_empty() && self.pending.is_none() {
            // What has been asked for is compared again in there, so nothing newer gets lost.
            self.work(ui.ctx(), move || {
                let results = undo.into_iter().map(|change| {
                    let result = changes::undo(&change);
                    (change.path, result)
                });
                News::Undone(results.collect())
            });
        }
        actions
    }

    fn undoable(&self) -> impl Iterator<Item = &FileChange> {
        let fine = self.entries.iter().filter(|entry| matches!(entry.look, Look::Changed { .. }));
        fine.map(|entry| &entry.change)
    }
}

impl Entry {
    /// `Some(true)` keeps it, `Some(false)` undoes it.
    fn show(
        &mut self,
        ui: &mut Ui,
        cwd: &Path,
        idle: bool,
        theme: &'static Theme,
        actions: &mut Vec<Action>,
    ) -> Option<bool> {
        let mut answer = None;
        let path = &self.change.path.clone();
        ui.add_space(4.0);
        card(theme).inner_margin(Margin::symmetric(10, 6)).show(ui, |ui| {
            ui.set_width(ui.available_width());
            ui.spacing_mut().item_spacing.y = 4.0;
            let (rect, response) = ui.allocate_exact_size(vec2(ui.available_width(), 32.0), Sense::click());
            let center = rect.center().y;
            let name = paths::short_name(path);
            let arrow = if self.open { icons::CHEVRON_DOWN } else { icons::CHEVRON_RIGHT };
            symbol(ui.painter(), pos2(rect.left() + 8.0, center), arrow, 9.0, theme.dim);
            file_icons::file(ui.painter(), pos2(rect.left() + 28.0, center), &name, 17.0);

            let right = Rect::from_min_max(pos2(rect.right() - 170.0, rect.top()), rect.max);
            let builder = UiBuilder::new().id_salt(path).max_rect(right).layout(Layout::right_to_left(Align::Center));
            let mut buttons = ui.new_child(builder);
            buttons.spacing_mut().item_spacing.x = 4.0;
            let undoable = matches!(self.look, Look::Changed { .. });
            buttons.add_enabled_ui(idle, |ui| {
                if ui.button(RichText::new("Keep").color(theme.good)).clicked() {
                    answer = Some(true);
                }
                let hint = match &self.look {
                    Look::Stuck(reason) => reason,
                    Look::Changed { created: true, .. } => "Moves the new file to the recycle bin.",
                    _ => "Brings back what was there before.",
                };
                let undo = ui.add_enabled(undoable, egui::Button::new(RichText::new("Undo").color(theme.danger)));
                if undo.on_hover_text(hint).on_disabled_hover_text(hint).clicked() {
                    answer = Some(false);
                }
            });
            if icon_button(&mut buttons, icons::DOCUMENT, "Open the file", theme).clicked() {
                actions.push(Action::OpenFile(path.clone(), false));
            }

            let (painter, left) = (ui.painter(), rect.left() + 44.0);
            // The name matters most. The rest only shows where it fits.
            let free = buttons.min_rect().left() - left - 8.0;
            let room = if free > 170.0 { free - 76.0 } else { free };
            let end = line(painter, pos2(left, center), &name, 14.0, theme.text, room);
            let folder = path.parent().map(|folder| folder.strip_prefix(cwd).unwrap_or(folder));
            let folder = folder.map(|folder| folder.display().to_string()).unwrap_or_default();
            let rest = room - (end - left) - 8.0;
            let shown = !folder.is_empty() && rest > 24.0;
            let end = if shown { line(painter, pos2(end + 8.0, center), &folder, 12.5, theme.dim, rest) } else { end };
            if room < free {
                let (added, removed) = self.counts;
                let end = line(painter, pos2(end + 8.0, center), &format!("+{added}"), 12.5, theme.good, 34.0);
                line(painter, pos2(end + 5.0, center), &format!("−{removed}"), 12.5, theme.danger, 34.0);
            }
            response.widget_info(|| egui::WidgetInfo::labeled(egui::Role::Button, true, &name));
            if response.clicked() {
                self.open = !self.open;
            }
            if let Look::Stuck(reason) = &self.look {
                ui.add(Label::new(dim(*reason, theme).size(12.5)).wrap());
            }
            if self.open {
                let job = self.text(theme);
                let frame = Frame::new().fill(theme.rich.well).corner_radius(7).stroke(Stroke::new(1.0, theme.line));
                frame.inner_margin(Margin::symmetric(10, 8)).show(ui, |ui| {
                    ui.set_width(ui.available_width());
                    let scroll = ScrollArea::both().id_salt((path, "text")).max_height(420.0);
                    scroll.auto_shrink([false, true]).show(ui, |ui| ui.add(Label::new(job).extend()));
                });
            }
        });
        answer
    }

    fn text(&mut self, theme: &'static Theme) -> Arc<LayoutJob> {
        let (change, look) = (&self.change, &self.look);
        if self.text.as_ref().is_none_or(|(made_for, _)| !std::ptr::eq(*made_for, theme)) {
            let job = match look {
                Look::Changed { before, now, .. } => {
                    let whole = Diff { old: before.clone(), new: now.clone(), ..Diff::default() };
                    diff::layout(&whole, 12.0, theme)
                }
                // What was recorded, as the whole cannot be put together.
                _ => {
                    let mut job = LayoutJob::default();
                    job.wrap.max_width = f32::INFINITY;
                    for edit in &change.edits {
                        let part = diff::layout(edit, 12.0, theme);
                        for section in part.sections {
                            let text = &part.text[section.byte_range.start.0..section.byte_range.end.0];
                            job.append(text, section.leading_space, section.format);
                        }
                    }
                    job
                }
            };
            self.text = Some((theme, Arc::new(job)));
        }
        self.text.as_ref().expect("made above").1.clone()
    }
}
