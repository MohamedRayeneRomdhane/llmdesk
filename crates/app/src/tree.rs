//! The files of a project, beside the conversation.

use std::collections::{HashMap, HashSet};
use std::path::{Path, PathBuf};
use std::sync::mpsc::{self, Receiver};
use std::time::{Duration, Instant};

use egui::{Align2, Color32, Context, FontId, Key, ScrollArea, Sense, TextEdit, Ui, pos2, vec2};
use llmdesk_core::files::{self, Entry};
use llmdesk_core::paths;

use crate::app::{Action, Naming};
use crate::chat::find_files;
use crate::menus::text_menu;
use crate::models::FileIndex;
use crate::theme::Theme;
use crate::widgets::{dim, drag_label, icon_button, line, menu_danger, menu_item, menu_width, symbol};
use crate::{file_icons, icons};

const ROW: f32 = 27.0;
/// Agents change files all the time. This often is enough to notice.
const REFRESH: Duration = Duration::from_secs(4);

/// What a dragged file carries, to drop it on a conversation.
pub struct DraggedFile(pub PathBuf);

#[derive(Default)]
pub struct Tree {
    root: PathBuf,
    open: HashSet<PathBuf>,
    listed: HashMap<PathBuf, Vec<Entry>>,
    /// Files with changes Git has not recorded, and the folders they are in.
    changed: HashMap<PathBuf, char>,
    pending: Option<Receiver<Scan>>,
    scanned: Option<Instant>,
    received: Option<Instant>,
    query: String,
}

struct Scan {
    root: PathBuf,
    listed: HashMap<PathBuf, Vec<Entry>>,
    changed: HashMap<PathBuf, char>,
}

struct Row<'a> {
    depth: usize,
    name: &'a str,
    /// The folder of a search result.
    place: &'a str,
    path: PathBuf,
    folder: bool,
}

impl Tree {
    /// Reads the folders again soon.
    pub fn outdated(&mut self) {
        self.scanned = None;
    }

    pub fn show(
        &mut self,
        ui: &mut Ui,
        root: &Path,
        current: Option<&Path>,
        index: &mut FileIndex,
        theme: &Theme,
    ) -> Vec<Action> {
        let mut actions = Vec::new();
        ui.spacing_mut().item_spacing = vec2(0.0, 0.0);
        if self.root != root {
            *self = Self { root: root.to_owned(), open: std::mem::take(&mut self.open), ..Self::default() };
        }
        self.scan(ui.ctx());
        self.top(ui, theme, &mut actions);

        let found = if self.query.trim().is_empty() { None } else { Some(index.of(ui.ctx(), root)) };
        let rows = match &found {
            None => {
                let mut rows = Vec::new();
                self.rows(&self.root, 0, &mut rows);
                rows
            }
            Some(files) => {
                let row = |at: usize| {
                    let (place, name) = files[at].rsplit_once('/').unwrap_or(("", &files[at]));
                    let path = root.join(files[at].replace('/', std::path::MAIN_SEPARATOR_STR));
                    Row { depth: 0, name, place, path, folder: false }
                };
                find_files(files, &self.query.trim().to_lowercase(), 200).into_iter().map(row).collect()
            }
        };
        if rows.is_empty() {
            let text = match (&found, self.listed.contains_key(&self.root)) {
                (Some(_), _) => "No file has this name.",
                (None, true) => "This folder is empty.",
                (None, false) => "Reading the folder…",
            };
            ui.horizontal(|ui| {
                ui.add_space(14.0);
                ui.label(dim(text, theme));
            });
            return actions;
        }
        let mut toggled = None;
        let list = ScrollArea::vertical().id_salt(("files", found.is_some())).auto_shrink([false, false]);
        list.show_rows(ui, ROW, rows.len(), |ui, range| {
            for row in &rows[range] {
                if self.row(ui, row, current == Some(&row.path), theme, &mut actions) {
                    toggled = Some(row.path.clone());
                }
            }
        });
        if let Some(folder) = toggled {
            if !self.open.remove(&folder) {
                self.open.insert(folder);
            }
            self.outdated();
        }
        actions
    }

    fn top(&mut self, ui: &mut Ui, theme: &Theme, actions: &mut Vec<Action>) {
        ui.add_space(6.0);
        ui.horizontal(|ui| {
            ui.add_space(8.0);
            ui.spacing_mut().item_spacing.x = 4.0;
            let width = ui.available_width() - 2.0 * 32.0 - 8.0;
            let hint = format!("Find in {}", paths::short_name(&self.root));
            let edit = TextEdit::singleline(&mut self.query).hint_text(hint).margin(vec2(10.0, 7.0));
            let edit = ui.add(edit.desired_width(width - 20.0));
            text_menu(&edit, &self.query, theme, |_| {});
            if edit.has_focus() && ui.input(|i| i.key_pressed(Key::Escape)) {
                self.query.clear();
            }
            if icon_button(ui, icons::ADD, "New file", theme).clicked() {
                actions.push(Action::Name(Naming::File(self.root.clone())));
            }
            if icon_button(ui, icons::FOLDER_OPEN, "Show this folder in Explorer", theme).clicked() {
                actions.push(Action::OpenPath(self.root.clone()));
            }
        });
        ui.add_space(6.0);
    }

    /// Reads the open folders in the background, if that was some time ago.
    fn scan(&mut self, ctx: &Context) {
        if let Some(scan) = self.pending.as_ref().and_then(|pending| pending.try_recv().ok()) {
            (self.pending, self.received) = (None, Some(Instant::now()));
            if scan.root == self.root {
                (self.listed, self.changed) = (scan.listed, scan.changed);
            }
        }
        if self.pending.is_some() {
            return;
        }
        if let Some(left) = self.scanned.and_then(|at| REFRESH.checked_sub(at.elapsed())) {
            // What just happened on screen may have changed files too. New results cause a few frames
            // themselves, and those must not lead to the next reading for ever.
            if self.received.is_some_and(|at| at.elapsed() > Duration::from_millis(500)) {
                ctx.request_repaint_after(left);
            }
            return;
        }
        self.scanned = Some(Instant::now());
        let root = self.root.clone();
        let folders: Vec<PathBuf> = self.open.iter().filter(|folder| folder.starts_with(&root)).cloned().collect();
        let (sender, pending) = mpsc::channel();
        let ctx = ctx.clone();
        std::thread::spawn(move || {
            let folders = std::iter::once(root.clone()).chain(folders);
            let listed = folders.map(|folder| (folder.clone(), files::entries(&folder))).collect();
            let mut changed = HashMap::new();
            for (path, mark) in files::changed(&root) {
                let inside = path.ancestors().skip(1).take_while(|folder| folder.starts_with(&root));
                changed.extend(inside.map(|folder| (folder.to_owned(), 'M')));
                changed.insert(path, mark);
            }
            let _ = sender.send(Scan { root, listed, changed });
            ctx.request_repaint();
        });
        self.pending = Some(pending);
    }

    fn rows<'a>(&'a self, folder: &Path, depth: usize, rows: &mut Vec<Row<'a>>) {
        for entry in self.listed.get(folder).into_iter().flatten() {
            let open = entry.folder && self.open.contains(&entry.path);
            let (path, folder) = (entry.path.clone(), entry.folder);
            rows.push(Row { depth, name: &entry.name, place: "", path, folder });
            if open {
                self.rows(&entry.path, depth + 1, rows);
            }
        }
    }

    /// Returns whether a folder was opened or closed.
    fn row(&self, ui: &mut Ui, row: &Row<'_>, current: bool, theme: &Theme, actions: &mut Vec<Action>) -> bool {
        let (rect, response) = ui.allocate_exact_size(vec2(ui.available_width(), ROW), Sense::click_and_drag());
        if !row.folder {
            response.dnd_set_drag_payload(DraggedFile(row.path.clone()));
            drag_label(ui, &response, row.name, theme);
        }
        let lit = response.hovered() || response.has_focus() || response.context_menu_opened();
        let painter = ui.painter();
        if current || lit {
            let strength = if current { 1.3 } else { 0.7 };
            painter.rect_filled(rect.shrink2(vec2(5.0, 0.5)), 6.0, theme.highlight(strength));
        }
        let (left, center) = (rect.left() + 15.0 + row.depth as f32 * 14.0, rect.center().y);
        let open = row.folder && self.open.contains(&row.path);
        if row.folder {
            let arrow = if open { icons::CHEVRON_DOWN } else { icons::CHEVRON_RIGHT };
            symbol(painter, pos2(left, center), arrow, 8.0, theme.dim);
        }
        let at = pos2(left + 17.0, center);
        if row.folder {
            file_icons::folder(painter, at, row.name, open, 18.0);
        } else {
            file_icons::file(painter, at, row.name, 16.0);
        }
        let mark = self.changed.get(&row.path);
        let color = match mark {
            Some('A') => theme.good,
            Some('D') => theme.danger,
            Some(_) => theme.accent,
            None => theme.text,
        };
        let room = rect.right() - left - 53.0;
        let end = line(painter, pos2(left + 32.0, center), row.name, 13.0, color, room);
        if !row.place.is_empty() && rect.right() - end > 50.0 {
            let width = rect.right() - end - 20.0;
            line(painter, pos2(end + 8.0, center), row.place, 11.5, theme.dim, width);
        } else if let Some(mark) = mark {
            let at = pos2(rect.right() - 16.0, center);
            let text = if row.folder { "•".to_owned() } else { mark.to_string() };
            painter.text(at, Align2::CENTER_CENTER, text, FontId::proportional(11.5), faded(color));
        }
        response.widget_info(|| egui::WidgetInfo::labeled(egui::Role::Button, true, row.name));
        response.context_menu(|ui| menu(ui, row, current, theme, actions));
        if response.clicked() && !row.folder {
            actions.push(Action::OpenFile(row.path.clone(), ui.input(|i| i.modifiers.command)));
        }
        response.clicked() && row.folder
    }
}

fn faded(color: Color32) -> Color32 {
    color.gamma_multiply(0.85)
}

fn menu(ui: &mut Ui, row: &Row<'_>, current: bool, theme: &Theme, actions: &mut Vec<Action>) {
    menu_width(ui);
    let path = || row.path.clone();
    if row.folder {
        if menu_item(ui, icons::CHAT, "New conversation here", theme) {
            actions.push(Action::NewChat(Some(path())));
        }
        if menu_item(ui, icons::ADD, "New file here…", theme) {
            actions.push(Action::Name(Naming::File(path())));
        }
    } else {
        if current {
            if menu_item(ui, icons::CLOSE, "Close file", theme) {
                actions.push(Action::CloseFile(path()));
            }
        } else if menu_item(ui, icons::DOCUMENT, "Open", theme) {
            actions.push(Action::OpenFile(path(), false));
        }
        if menu_item(ui, icons::SIDEBAR, "Open in its own tab", theme) {
            actions.push(Action::OpenFile(path(), true));
        }
        if menu_item(ui, icons::ATTACH, "Add to the message", theme) {
            actions.push(Action::Attach(path()));
        }
    }
    ui.separator();
    if menu_item(ui, icons::COPY, "Copy path", theme) {
        ui.ctx().copy_text(row.path.display().to_string());
    }
    if menu_item(ui, icons::FOLDER_OPEN, "Show in Explorer", theme) {
        actions.push(Action::Reveal(path()));
    }
    ui.separator();
    if menu_danger(ui, icons::DELETE, "Delete…", theme) {
        actions.push(Action::DeleteFile(path()));
    }
}
