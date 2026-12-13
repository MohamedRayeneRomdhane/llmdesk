//! The messages of a conversation.
//!
//! Only what is on screen gets drawn. Heights of everything else are remembered, or measured a few
//! per frame, so even very long conversations open and scroll without a pause.

use std::collections::{HashMap, HashSet};
use std::hash::{DefaultHasher, Hash, Hasher};
use std::ops::Range;
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::time::{Duration, Instant};

use egui::text::LayoutJob;
use egui::{
    Align, Align2, CornerRadius, FontId, Frame, Label, Layout, Margin, Pos2, Rect, RichText, ScrollArea, Sense, Stroke,
    Ui, UiBuilder, Vec2, pos2, vec2,
};
use llmdesk_core::chat::{Author, Conversation, Item, Outcome, State, ToolCall, ToolKind};
use llmdesk_core::models::display_name;
use llmdesk_core::search::position;
use llmdesk_core::{paths, time};
use llmdesk_rich::{Document, Part, Style, bold, code, icon};

use super::{Env, diff};
use crate::app::{Action, Naming};
use crate::menus::{part_items, selected_text};
use crate::theme::Theme;
use crate::widgets::{
    self, dim, elided, icon_button, icon_button_at, kind_icon, menu_item, menu_width, symbol, tokens, working_dots,
};
use crate::{file_icons, icons};

const WIDEST: f32 = 780.0;
const STEP: f32 = 26.0;
const TOP: f32 = 18.0;

#[derive(Clone, Debug, PartialEq)]
enum Row {
    User(usize),
    /// Who speaks from here on.
    Author(usize, Author),
    Reply(usize),
    /// Tool calls and thoughts in a row.
    Steps(Range<usize>),
    Notice(usize),
    Done(usize),
}

impl Row {
    fn key(&self) -> (u8, usize) {
        match self {
            Self::User(at) => (0, *at),
            Self::Author(at, _) => (1, *at),
            Self::Reply(at) => (2, *at),
            Self::Steps(range) => (3, range.start),
            Self::Notice(at) => (4, *at),
            Self::Done(at) => (5, *at),
        }
    }

    fn space_above(&self) -> f32 {
        match self {
            Self::User(0) => 0.0,
            Self::User(_) => 26.0,
            Self::Author(..) => 16.0,
            Self::Steps(_) => 6.0,
            Self::Reply(_) | Self::Notice(_) | Self::Done(_) => 8.0,
        }
    }
}

struct Height {
    points: f32,
    measured: bool,
    /// Changes with the content.
    print: u64,
}

/// What the user can open and close.
#[derive(PartialEq, Eq, Hash)]
enum Fold {
    /// All steps in a row, by the first one.
    Group(usize),
    Step(usize),
}

#[derive(Default)]
pub struct Transcript {
    rows: Vec<Row>,
    heights: Vec<Height>,
    docs: HashMap<usize, Document>,
    /// Laid out changes and outputs, with the print they were made for.
    details: HashMap<usize, (u64, Arc<LayoutJob>)>,
    changes: HashMap<usize, (u64, (usize, usize))>,
    open: HashSet<Fold>,
    version: Option<u64>,
    width: f32,
    style: Option<(*const Theme, f32)>,
    jump: Option<Jump>,
    /// An item to show once its place is known, and to mark for a moment.
    wanted: Option<usize>,
    marked: Option<(usize, Instant)>,
    /// What the last click with the right button was on.
    target: Target,
    /// The question whose answer is under the pointer.
    hovered: Option<usize>,
    /// For the message being written.
    pub quoted: Option<String>,
}

#[derive(Default)]
struct Target {
    part: Option<Part>,
    selected: String,
    /// A step or an attached file.
    step: Option<usize>,
    file: Option<PathBuf>,
}

/// Where to move the view in the next frame.
enum Jump {
    To(f32),
    End,
}

impl Transcript {
    pub fn show_end(&mut self) {
        self.jump = Some(Jump::End);
    }

    /// Shows the last message with these words.
    pub fn find(&mut self, items: &[Item], words: &str) {
        self.wanted = items.iter().rposition(|item| match item {
            Item::User { text, .. } | Item::Reply { text, .. } => position(text, words).is_some(),
            _ => false,
        });
        self.marked = self.wanted.map(|item| (item, Instant::now()));
    }

    fn update(&mut self, chat: &Conversation, width: f32, env: &Env<'_>) {
        let style = Some((std::ptr::from_ref(env.theme), env.text_size));
        if self.width != width || self.style != style {
            (self.width, self.style) = (width, style);
            self.heights.iter_mut().for_each(|height| height.measured = false);
            self.details.clear();
        }
        if self.version == Some(chat.version) {
            return;
        }
        if self.version.is_none() {
            self.show_end();
        }
        self.version = Some(chat.version);
        self.rows = rows(&chat.items);
        self.heights.truncate(self.rows.len());
        for (index, row) in self.rows.iter().enumerate() {
            let print = print(row, &chat.items);
            match self.heights.get_mut(index) {
                Some(height) if height.print == print => {}
                // Keep the old height until the new one is known, which avoids jumps.
                Some(height) => (height.print, height.measured) = (print, false),
                None => {
                    let points = guess(row, &chat.items, width);
                    self.heights.push(Height { points, measured: false, print });
                }
            }
        }
    }

    fn top_of(&self, index: usize) -> f32 {
        TOP + self.heights[..index].iter().map(|height| height.points).sum::<f32>()
    }

    pub fn show(&mut self, ui: &mut Ui, chat: &Conversation, env: &mut Env<'_>) -> Vec<Action> {
        let mut actions = Vec::new();
        let area = ui.available_rect_before_wrap();
        let width = (area.width() - 44.0).clamp(120.0, WIDEST);
        self.update(chat, width, env);
        let margin = ((area.width() - width) / 2.0).max(16.0);
        let working = chat.state() == State::Working;
        let tail = if working { 44.0 } else { 18.0 };

        if let Some(row) = self.wanted.and_then(|item| self.rows.iter().position(|row| row.key().1 == item)) {
            // Heights above can still be guesses. Going there again corrects that.
            let measured = self.heights[..row].iter().all(|height| height.measured);
            self.jump = Some(Jump::To((self.top_of(row) - area.height() * 0.25).max(0.0)));
            self.wanted = self.wanted.filter(|_| !measured);
            ui.ctx().request_repaint();
        }
        let mut scroll = ScrollArea::vertical().id_salt("transcript").auto_shrink([false, false]).stick_to_bottom(true);
        scroll = match self.jump.take() {
            Some(Jump::To(offset)) => scroll.vertical_scroll_offset(offset),
            Some(Jump::End) => {
                let end = self.top_of(self.rows.len()) + tail - area.height();
                scroll.vertical_scroll_offset(end.max(0.0))
            }
            None => scroll,
        };
        let output = scroll.show_viewport(ui, |ui, viewport| {
            let origin = ui.max_rect().min;
            let (mut shift, mut y) = (0.0, TOP);
            let started = Instant::now();
            let mut unmeasured = None;
            for index in 0..self.rows.len() {
                let height = self.heights[index].points;
                let visible = y + height > viewport.top() - 60.0 && y < viewport.bottom() + 60.0;
                let mut new = height;
                if visible {
                    let at = origin + vec2(margin, y);
                    new = self.draw(ui, at, index, chat, env, &mut actions);
                } else if !self.heights[index].measured {
                    unmeasured = Some(index);
                }
                // What grows above the view must not push it down.
                if new != height && y + height < viewport.top() {
                    shift += new - height;
                }
                y += new;
            }
            // Measure the rest from the end, where the reader is, as long as the frame allows.
            while let Some(index) = unmeasured.filter(|_| started.elapsed() < Duration::from_millis(3)) {
                let before = self.heights[index].points;
                // Far outside the window, where nothing gets painted or clicked.
                let after = self.draw(ui, pos2(origin.x + margin, -100_000.0), index, chat, env, &mut Vec::new());
                if self.top_of(index) < viewport.top() {
                    shift += after - before;
                }
                y += after - before;
                unmeasured = self.heights[..index].iter().rposition(|height| !height.measured);
            }
            if unmeasured.is_some() {
                ui.ctx().request_repaint();
            }
            if working {
                status(ui, Rect::from_min_size(origin + vec2(margin, y), vec2(width, tail)), chat, env);
            }
            ui.allocate_rect(Rect::from_min_size(origin, vec2(ui.available_width(), y + tail)), Sense::hover());
            shift
        });
        let end = (output.content_size.y - output.inner_rect.height()).max(0.0);
        let at_end = output.state.clamped_offset().y >= end - 30.0;
        if output.inner != 0.0 && !at_end {
            self.jump = Some(Jump::To(output.state.clamped_offset().y + output.inner));
            ui.ctx().request_repaint();
        }
        if !at_end {
            let center = pos2(area.center().x, area.bottom() - 24.0);
            let id = ui.scope_id().with("to-end");
            let response = ui.interact(Rect::from_center_size(center, Vec2::splat(34.0)), id, Sense::click());
            let fill = if response.hovered() { env.theme.bubble } else { env.theme.raised };
            ui.painter().circle(center, 17.0, fill, Stroke::new(1.0, env.theme.line));
            symbol(ui.painter(), center, icons::CHEVRON_DOWN, 13.0, env.theme.text);
            if response.on_hover_text("Go to the newest message").clicked() {
                self.show_end();
                ui.ctx().request_repaint();
            }
        }
        // Texts far from the end are parsed again when needed.
        if self.docs.len() > 120 {
            self.docs.retain(|at, _| at + 80 > chat.items.len());
        }
        actions
    }

    /// Draws one row and remembers its height.
    fn draw(
        &mut self,
        ui: &mut Ui,
        at: Pos2,
        index: usize,
        chat: &Conversation,
        env: &mut Env<'_>,
        actions: &mut Vec<Action>,
    ) -> f32 {
        let row = self.rows[index].clone();
        let width = self.width;
        let builder = UiBuilder::new().id_salt(row.key()).layout(Layout::top_down(Align::Min));
        let mut ui = ui.new_child(builder.max_rect(Rect::from_min_size(at, vec2(width, 50_000.0))));
        let row_area = Rect::from_min_size(at, vec2(width, self.heights[index].points));
        let pointed = ui.rect_contains_pointer(row_area);
        if pointed || matches!(row, Row::User(_)) {
            self.hovered = pointed.then(|| question_of(&chat.items, row.key().1));
        }
        ui.spacing_mut().item_spacing = vec2(0.0, 0.0);
        ui.add_space(row.space_above());
        if let Some((_, since)) = self.marked.filter(|(item, _)| *item == row.key().1) {
            const LONG: Duration = Duration::from_secs(4);
            let bar =
                Rect::from_min_max(pos2(at.x - 12.0, at.y + row.space_above()), pos2(at.x - 9.0, row_area.bottom()));
            ui.painter().rect_filled(bar, 1.5, env.theme.accent);
            match LONG.checked_sub(since.elapsed()) {
                Some(left) => ui.ctx().request_repaint_after(left),
                None => self.marked = None,
            }
        }
        if ui.input(|i| i.pointer.secondary_clicked()) && ui.rect_contains_pointer(row_area) {
            self.target = Target { selected: selected_text(ui.ctx()), ..Target::default() };
        }
        match &row {
            Row::User(item) => self.user(&mut ui, *item, chat, env, actions),
            Row::Author(_, author) => author_line(&mut ui, author, env.theme),
            Row::Reply(item) => {
                if let Item::Reply { text, .. } = &chat.items[*item] {
                    let doc = self.docs.entry(*item).or_default();
                    doc.set(text);
                    let part = doc.show(&mut ui, Style { palette: env.theme.rich, size: env.text_size });
                    self.target.part = part.or(self.target.part.take());
                }
            }
            Row::Steps(range) => self.steps(&mut ui, range.clone(), chat, env, actions),
            Row::Notice(item) => {
                if let Item::Notice { text, error } = &chat.items[*item] {
                    notice(&mut ui, text, *error, env.theme);
                }
            }
            Row::Done(item) => {
                let begin = question_of(&chat.items, *item);
                let is_last = !chat.items[*item..].iter().any(|item| matches!(item, Item::User { .. }));
                done(&mut ui, *item, chat, env, is_last || self.hovered == Some(begin), actions);
            }
        }
        let area = ui.interact(row_area, ui.scope_id().with("row"), Sense::hover());
        area.container_context_menu(|ui| self.menu(ui, &row, chat, env.theme, actions));
        let height = ui.min_rect().bottom() - at.y;
        let known = &mut self.heights[index];
        (known.points, known.measured) = (height, true);
        height
    }

    fn menu(&mut self, ui: &mut Ui, row: &Row, chat: &Conversation, theme: &Theme, actions: &mut Vec<Action>) {
        menu_width(ui);
        let at = row.key().1;
        let copy = |ui: &mut Ui, label: &str, text: &str| {
            if !text.is_empty() && menu_item(ui, icons::COPY, label, theme) {
                ui.ctx().copy_text(text.to_owned());
            }
        };
        part_items(ui, self.target.part.as_ref(), &self.target.selected, theme);
        if !self.target.selected.is_empty() && menu_item(ui, icons::QUOTE, "Quote in my message", theme) {
            self.quoted = Some(self.target.selected.clone());
        }
        if let Some(Item::Tool(call)) = self.target.step.map(|step| &chat.items[step]) {
            copy(ui, if call.kind == ToolKind::Run { "Copy command" } else { "Copy input" }, &call.input);
            copy(ui, "Copy output", &call.output);
        }
        if let Some(file) = &self.target.file {
            if menu_item(ui, icons::DOCUMENT, "Open the file", theme) {
                actions.push(Action::OpenLink(file.display().to_string()));
            }
            if menu_item(ui, icons::FOLDER_OPEN, "Show in Explorer", theme) {
                actions.push(Action::Reveal(file.clone()));
            }
            copy(ui, "Copy path", &file.display().to_string());
        }
        match &chat.items[at] {
            Item::User { text, .. } if matches!(row, Row::User(_)) => copy(ui, "Copy message", text),
            Item::Notice { text, .. } => copy(ui, "Copy text", text),
            _ => copy(ui, "Copy the whole answer", &answer(&chat.items, at)),
        }
        if chat.state() != State::Idle {
            return;
        }
        ui.separator();
        let begin = question_of(&chat.items, at);
        if let Item::User { text, .. } = &chat.items[begin] {
            let mut again = |text: &String| {
                actions.push(Action::Branch(chat.meta.id.clone(), begin, Some(text.clone())));
            };
            if menu_item(ui, icons::EDIT, "Edit the question and ask again", theme) {
                again(text);
            }
            if matches!(row, Row::User(_)) && menu_item(ui, icons::BOLT, "Save as a prompt…", theme) {
                actions.push(Action::Name(Naming::Prompt(text.clone())));
            }
        }
        if !matches!(row, Row::User(_)) && menu_item(ui, icons::SPLIT, "Continue from here in a new branch", theme) {
            let end = chat.items[at..].iter().position(|item| matches!(item, Item::User { .. }));
            let end = end.map_or(chat.items.len(), |more| at + more);
            actions.push(Action::Branch(chat.meta.id.clone(), end, None));
        }
    }

    fn user(&mut self, ui: &mut Ui, item: usize, chat: &Conversation, env: &mut Env<'_>, actions: &mut Vec<Action>) {
        let Item::User { text, files, .. } = &chat.items[item] else { return };
        let (theme, width) = (env.theme, self.width);
        let font = FontId::proportional(env.text_size);
        let most = (width * 0.82).max(100.0);
        let galley = ui.painter().layout(text.clone(), font.clone(), theme.text, most - 28.0);
        let bubble = vec2(galley.size().x + 28.0, galley.size().y + 20.0);
        let top = ui.next_widget_position();
        let right = top.x + width;
        let mut y = top.y;
        for file in files {
            let size = env.thumbs.size(ui.ctx(), file).unwrap_or(vec2(220.0, 30.0));
            let rect = Rect::from_min_size(pos2(right - size.x, y), size);
            if ui.input(|i| i.pointer.secondary_clicked()) && ui.rect_contains_pointer(rect) {
                self.target.file = Some(file.clone());
            }
            if attachment(ui, rect, file, env) {
                actions.push(Action::OpenFile(file.clone(), false));
            }
            y += size.y + 6.0;
        }
        if !text.is_empty() {
            let rect = Rect::from_min_size(pos2(right - bubble.x, y), bubble);
            ui.painter().rect_filled(rect, CornerRadius { nw: 14, ne: 14, sw: 14, se: 4 }, theme.bubble);
            // A little wider than needed, so that rounding cannot wrap the last word.
            let inner = rect.shrink2(vec2(14.0, 10.0)).expand2(vec2(1.0, 0.0));
            let mut inside = ui.new_child(UiBuilder::new().id_salt("text").max_rect(inner));
            inside.add(Label::new(RichText::new(text).font(font).color(theme.text)).wrap());
            y = rect.bottom();
        }
        let whole = Rect::from_min_max(top, pos2(right, y));
        ui.allocate_rect(whole, Sense::hover());

        // Beside the bubble, and only when the pointer is near.
        if chat.state() == State::Idle && ui.rect_contains_pointer(whole.expand(4.0)) {
            let left = (right - bubble.x.max(60.0) - 64.0).max(top.x);
            let tools = Rect::from_min_size(pos2(left, y - 30.0), vec2(60.0, 28.0));
            let builder = UiBuilder::new().id_salt("tools").layout(Layout::left_to_right(Align::Center));
            let mut ui = ui.new_child(builder.max_rect(tools));
            ui.spacing_mut().item_spacing.x = 2.0;
            if icon_button(&mut ui, icons::COPY, "Copy", theme).clicked() {
                ui.ctx().copy_text(text.clone());
            }
            let hint = "Edit and ask again in a new branch. This conversation stays as it is.";
            if icon_button(&mut ui, icons::EDIT, hint, theme).clicked() {
                actions.push(Action::Branch(chat.meta.id.clone(), item, Some(text.clone())));
            }
        }
    }

    // ---- steps ----

    fn toggle(&mut self, fold: Fold) {
        if !self.open.remove(&fold) {
            self.open.insert(fold);
        }
    }

    fn steps(
        &mut self,
        ui: &mut Ui,
        range: Range<usize>,
        chat: &Conversation,
        env: &Env<'_>,
        actions: &mut Vec<Action>,
    ) {
        let items = &chat.items;
        let nested = |item: &Item| matches!(item, Item::Tool(call) if call.parent.is_some());
        let own: Vec<usize> = range.clone().filter(|at| !nested(&items[*at])).collect();
        let open = self.open.contains(&Fold::Group(range.start));
        let few = own.len() <= 3;
        if !few {
            let words = summary(own.iter().map(|at| &items[*at]));
            let line = Line { icon: icons::LAYERS, text: &words, note: "", open: Some(open), running: false };
            if line.show(ui, env.theme).clicked() {
                self.toggle(Fold::Group(range.start));
            }
        }
        for at in own {
            // Changes to files and running steps are worth seeing without a click.
            let always = matches!(&items[at], Item::Tool(call)
                if call.diff.is_some() || call.outcome != Outcome::Done || call.kind == ToolKind::Agent);
            if few || open || always {
                self.step(ui, at, range.clone(), (chat, env), actions);
            }
        }
    }

    fn step(
        &mut self,
        ui: &mut Ui,
        at: usize,
        range: Range<usize>,
        (chat, env): (&Conversation, &Env<'_>),
        actions: &mut Vec<Action>,
    ) {
        let top = ui.next_widget_position().y;
        self.show_step(ui, at, range, (chat, env), actions);
        let rect = ui.min_rect().with_min_y(top);
        if ui.input(|i| i.pointer.secondary_clicked()) && ui.rect_contains_pointer(rect) {
            self.target.step = Some(at);
            if let Item::Tool(call) = &chat.items[at] {
                self.target.file = file_of(call).map(|file| chat.meta.cwd.join(file));
            }
        }
    }

    fn show_step(
        &mut self,
        ui: &mut Ui,
        at: usize,
        range: Range<usize>,
        (chat, env): (&Conversation, &Env<'_>),
        actions: &mut Vec<Action>,
    ) {
        let theme = env.theme;
        let open = self.open.contains(&Fold::Step(at));
        let call = match &chat.items[at] {
            Item::Thinking { text } => {
                let line = Line { icon: icons::BULB, text: "Thought", note: "", open: Some(open), running: false };
                if line.show(ui, theme).clicked() {
                    self.toggle(Fold::Step(at));
                }
                if open {
                    inset(ui, |ui| {
                        let doc = self.docs.entry(at).or_default();
                        doc.set(text);
                        doc.show(ui, Style { palette: theme.rich, size: env.text_size - 1.0 });
                    });
                }
                return;
            }
            Item::Tool(call) => call,
            _ => return,
        };
        let busy = chat.state() != State::Idle;
        let children = range.filter_map(|child| match &chat.items[child] {
            Item::Tool(step) if step.parent.as_ref() == Some(&call.id) => Some(step),
            _ => None,
        });
        let children: Vec<_> = children.collect();
        let note = match &call.diff {
            Some(diff) => {
                let print = call_print(call);
                if self.changes.get(&at).is_none_or(|known| known.0 != print) {
                    self.changes.insert(at, (print, diff::counts(diff)));
                }
                let (added, removed) = self.changes[&at].1;
                format!("+{added} −{removed}")
            }
            None if !children.is_empty() => format!("{} steps", children.len()),
            None => String::new(),
        };
        let expandable =
            !call.input.is_empty() || !call.output.is_empty() || call.diff.is_some() || !children.is_empty();
        let line = Line {
            icon: step_icon(call),
            text: &call.label(),
            note: &note,
            open: expandable.then_some(open),
            running: call.outcome == Outcome::Running && busy,
        };
        let response = line.show(ui, theme);
        if let Some(file) = file_of(call)
            && ui.rect_contains_pointer(response.rect)
        {
            let right = response.rect.right();
            let rect = Rect::from_min_max(pos2(right - 26.0, response.rect.top()), pos2(right, response.rect.bottom()));
            let id = response.id.with("open");
            if icon_button_at(ui, rect, id, icons::DOCUMENT, "Open the file", theme).clicked() {
                actions.push(Action::OpenLink(file.to_owned()));
                return;
            }
        }
        if call.outcome == Outcome::Failed {
            let corner = pos2(response.rect.left() + 15.0, response.rect.center().y + 5.0);
            ui.painter().circle_filled(corner, 3.5, theme.danger);
        }
        if response.clicked() && expandable {
            self.toggle(Fold::Step(at));
        }
        if !open || !expandable {
            return;
        }
        inset(ui, |ui| {
            for step in children {
                let text = step.label();
                let running = step.outcome == Outcome::Running && busy;
                Line { icon: step_icon(step), text: &text, note: "", open: None, running }.show(ui, theme);
            }
            if let Some(diff) = &call.diff {
                self.well(ui, at * 2, call, theme, |size| diff::layout(diff, size, theme));
            } else if !call.input.is_empty() {
                let language = if call.kind == ToolKind::Run { "bash" } else { "" };
                self.well(ui, at * 2, call, theme, |size| code::layout(language, &call.input, size, theme.rich));
            }
            if !call.output.is_empty() && call.diff.is_none() {
                ui.add_space(4.0);
                let language = if call.kind == ToolKind::Read { code::of_file(&call.detail) } else { "" };
                self.well(ui, at * 2 + 1, call, theme, |size| code::layout(language, &call.output, size, theme.rich));
            }
        });
    }

    /// A box with code that scrolls when it is long.
    fn well(&mut self, ui: &mut Ui, key: usize, call: &ToolCall, theme: &Theme, make: impl Fn(f32) -> LayoutJob) {
        let print = call_print(call);
        if self.details.get(&key).is_none_or(|known| known.0 != print) {
            self.details.insert(key, (print, Arc::new(make(12.0))));
        }
        let job = Arc::clone(&self.details[&key].1);
        let frame = Frame::new().fill(theme.rich.well).corner_radius(7).stroke(Stroke::new(1.0, theme.line));
        frame.inner_margin(Margin::symmetric(10, 8)).show(ui, |ui| {
            ui.set_width(ui.available_width());
            ScrollArea::both().id_salt(key).max_height(300.0).auto_shrink([false, true]).show(ui, |ui| {
                ui.add(Label::new(job).extend());
            });
        });
    }
}

/// The file a step was about.
fn file_of(call: &ToolCall) -> Option<&str> {
    let file = match &call.diff {
        Some(diff) => Some(diff.path.as_str()),
        None => (call.kind == ToolKind::Read).then_some(call.input.as_str()),
    };
    file.filter(|file| !file.is_empty())
}

/// Where the turn an item belongs to begins.
fn question_of(items: &[Item], at: usize) -> usize {
    items[..=at].iter().rposition(|item| matches!(item, Item::User { .. })).unwrap_or(0)
}

/// All that was written in a turn, as Markdown.
fn answer(items: &[Item], at: usize) -> String {
    let begin = question_of(items, at);
    let turn = items[begin..].iter().enumerate();
    let turn = turn.take_while(|(index, item)| *index == 0 || !matches!(item, Item::User { .. }));
    let replies = turn.filter_map(|(_, item)| match item {
        Item::Reply { text, .. } => Some(text.as_str()),
        _ => None,
    });
    replies.collect::<Vec<_>>().join("\n\n")
}

fn inset(ui: &mut Ui, add: impl FnOnce(&mut Ui)) {
    ui.add_space(3.0);
    let area = ui.available_rect_before_wrap();
    let mut inside = ui.new_child(UiBuilder::new().id_salt("inset").max_rect(area.with_min_x(area.left() + 27.0)));
    inside.spacing_mut().item_spacing = vec2(0.0, 0.0);
    add(&mut inside);
    let bottom = inside.min_rect().bottom() + 6.0;
    ui.allocate_rect(Rect::from_min_max(area.min, pos2(area.right(), bottom)), Sense::hover());
}

fn step_icon(call: &ToolCall) -> &'static str {
    match call.kind {
        ToolKind::Read => icons::DOCUMENT,
        ToolKind::Edit => icons::EDIT,
        ToolKind::Run => icons::TERMINAL,
        ToolKind::Search => icons::SEARCH,
        ToolKind::Web => icons::GLOBE,
        ToolKind::Agent => icons::ROBOT,
        ToolKind::Plan => icons::LIST,
        ToolKind::Other => icons::WRENCH,
    }
}

/// "Ran 2 commands, read 3 files".
fn summary<'a>(items: impl Iterator<Item = &'a Item>) -> String {
    const WORDS: [(ToolKind, &str, &str, &str); 8] = [
        (ToolKind::Edit, "changed", "file", "files"),
        (ToolKind::Run, "ran", "command", "commands"),
        (ToolKind::Read, "read", "file", "files"),
        (ToolKind::Search, "searched", "time", "times"),
        (ToolKind::Web, "opened", "page", "pages"),
        (ToolKind::Agent, "asked", "agent", "agents"),
        (ToolKind::Plan, "updated the plan", "time", "times"),
        (ToolKind::Other, "used", "tool", "tools"),
    ];
    let mut counts = [0; 8];
    for item in items {
        if let Item::Tool(call) = item
            && let Some(index) = WORDS.iter().position(|(kind, ..)| *kind == call.kind)
        {
            counts[index] += 1;
        }
    }
    let parts = WORDS.iter().zip(counts).filter(|(_, count)| *count > 0);
    let parts = parts.map(|((_, verb, one, many), n)| format!("{verb} {n} {}", if n == 1 { one } else { many }));
    let text = parts.collect::<Vec<_>>().join(", ");
    let text = if text.is_empty() { "thought" } else { &text };
    text[..1].to_uppercase() + &text[1..]
}

/// One compact line for a step.
struct Line<'a> {
    icon: &'static str,
    text: &'a str,
    note: &'a str,
    /// Set when there is more to show.
    open: Option<bool>,
    running: bool,
}

impl Line<'_> {
    fn show(&self, ui: &mut Ui, theme: &Theme) -> egui::Response {
        let sense = if self.open.is_some() { Sense::click() } else { Sense::hover() };
        let (rect, response) = ui.allocate_exact_size(vec2(ui.available_width(), STEP), sense);
        if !ui.is_rect_visible(rect) {
            return response;
        }
        let (painter, center) = (ui.painter(), rect.center().y);
        let lit = self.open.is_some() && (response.hovered() || response.has_focus());
        let color = if lit || self.running { theme.text } else { theme.dim };
        let icon_color = if self.running { theme.accent } else { color };
        symbol(painter, pos2(rect.left() + 9.0, center), self.icon, 13.0, icon_color);
        let left = rect.left() + 27.0;
        let note_width = if self.note.is_empty() { 0.0 } else { 84.0 };
        let room = rect.right() - left - note_width - 22.0;
        // Only the first line of long commands.
        let text = self.text.lines().next().unwrap_or_default();
        let mut end = widgets::line(painter, pos2(left, center), text, 13.5, color, room);
        if !self.note.is_empty() {
            let font = FontId::proportional(12.0);
            end = painter.text(pos2(end + 8.0, center), Align2::LEFT_CENTER, self.note, font, theme.dim).right();
        }
        if let Some(open) = self.open.filter(|open| lit || *open) {
            let which = if open { icons::CHEVRON_DOWN } else { icons::CHEVRON_RIGHT };
            symbol(painter, pos2(end + 13.0, center), which, 9.0, theme.dim);
        }
        response.widget_info(|| egui::WidgetInfo::labeled(egui::Role::Button, true, self.text));
        response
    }
}

fn author_line(ui: &mut Ui, author: &Author, theme: &Theme) {
    let kind = author.provider.kind();
    let (rect, _) = ui.allocate_exact_size(vec2(ui.available_width(), 22.0), Sense::hover());
    let center = rect.center().y;
    symbol(ui.painter(), pos2(rect.left() + 9.0, center), kind_icon(kind), 14.0, theme.kind(kind));
    let name = author.model.as_deref().map_or_else(|| author.provider.label().to_owned(), display_name);
    ui.painter().text(pos2(rect.left() + 27.0, center), Align2::LEFT_CENTER, name, bold(13.5), theme.text);
}

fn notice(ui: &mut Ui, text: &str, error: bool, theme: &Theme) {
    let color = if error { theme.danger } else { theme.dim };
    let frame = Frame::new().corner_radius(8).inner_margin(Margin::symmetric(12, 9));
    frame.fill(color.gamma_multiply(0.10)).show(ui, |ui| {
        ui.set_width(ui.available_width());
        ui.horizontal_top(|ui| {
            ui.spacing_mut().item_spacing.x = 10.0;
            ui.label(RichText::new(icons::WARNING).font(icon(14.0)).color(color));
            ui.add(Label::new(RichText::new(text).size(13.5)).wrap());
        });
    });
}

/// The facts about an answer, and what to do with it once the pointer is near.
fn done(ui: &mut Ui, at: usize, chat: &Conversation, env: &Env<'_>, lit: bool, actions: &mut Vec<Action>) {
    let Item::Done { seconds, tokens: count, .. } = &chat.items[at] else { return };
    let theme = env.theme;
    let begin = question_of(&chat.items, at);
    ui.horizontal(|ui| {
        ui.set_height(28.0);
        ui.spacing_mut().item_spacing.x = 2.0;
        if lit && icon_button(ui, icons::COPY, "Copy the answer as Markdown", theme).clicked() {
            ui.ctx().copy_text(answer(&chat.items, at));
        }
        if lit && chat.state() == State::Idle {
            if let Item::User { text, .. } = &chat.items[begin]
                && icon_button(ui, icons::REFRESH, "Ask again in a new branch", theme).clicked()
            {
                actions.push(Action::Branch(chat.meta.id.clone(), begin, Some(text.clone())));
            }
            let hint = "Continue from here in a new branch. This conversation stays as it is.";
            if icon_button(ui, icons::SPLIT, hint, theme).clicked() {
                actions.push(Action::Branch(chat.meta.id.clone(), at + 1, None));
            }
        }
        ui.add_space(if lit { 6.0 } else { 0.0 });
        let mut facts = time::short(Duration::from_secs(*seconds));
        if *count > 0 {
            facts += &format!(" · {} tokens", tokens(*count));
        }
        ui.label(dim(facts, theme).size(12.0));
    });
}

/// What happens right now, below the last message.
fn status(ui: &Ui, rect: Rect, chat: &Conversation, env: &Env<'_>) {
    let center = rect.top() + 24.0;
    let kind = chat.meta.choice.provider.kind();
    working_dots(ui, pos2(rect.left() + 10.0, center), env.theme.kind(kind), env.motion);
    let elapsed = chat.elapsed();
    let mut text = chat.activity();
    if chat.is_starting() && elapsed.as_secs() > 5 {
        text = "Starting. Large local models can take minutes".into();
    }
    if elapsed.as_secs() >= 3 {
        text += &format!(" · {}", time::short(elapsed));
    }
    widgets::line(ui.painter(), pos2(rect.left() + 30.0, center), &text, 13.0, env.theme.dim, rect.width() - 40.0);
    ui.ctx().request_repaint_after(Duration::from_secs(1));
}

/// A picture or the name of another file. Returns whether it was clicked.
fn attachment(ui: &Ui, rect: Rect, file: &Path, env: &Env<'_>) -> bool {
    let theme = env.theme;
    let response =
        ui.interact(rect, ui.scope_id().with(file), Sense::click()).on_hover_text(file.display().to_string());
    if let Some(texture) = env.thumbs.texture(file) {
        egui::Image::new((texture, rect.size())).corner_radius(10).paint_at(ui, rect);
    } else {
        ui.painter().rect_filled(rect, 10.0, theme.bubble);
        let center = rect.center().y;
        let name = paths::short_name(file);
        file_icons::file(ui.painter(), pos2(rect.left() + 17.0, center), &name, 16.0);
        let name = elided(ui.painter(), &name, 13.0, theme.text, rect.width() - 42.0);
        ui.painter().galley(pos2(rect.left() + 32.0, center - name.size().y / 2.0), name, theme.text);
    }
    response.clicked()
}

fn rows(items: &[Item]) -> Vec<Row> {
    let mut rows: Vec<Row> = Vec::new();
    let mut named = false;
    for (at, item) in items.iter().enumerate() {
        let is_user = |item: &Item| matches!(item, Item::User { .. });
        if is_user(item) {
            named = false;
            rows.push(Row::User(at));
            continue;
        }
        if !named && !matches!(item, Item::Notice { .. }) {
            // Steps do not say who took them, but the reply after them does.
            let author = items[at..].iter().take_while(|item| !is_user(item)).find_map(|item| match item {
                Item::Reply { by, .. } | Item::Done { by, .. } => Some(by.clone()),
                _ => None,
            });
            if let Some(author) = author {
                rows.push(Row::Author(at, author));
                named = true;
            }
        }
        match (item, rows.last_mut()) {
            (Item::Reply { .. }, _) => rows.push(Row::Reply(at)),
            (Item::Notice { .. }, _) => rows.push(Row::Notice(at)),
            (Item::Done { .. }, _) => rows.push(Row::Done(at)),
            (_, Some(Row::Steps(range))) => range.end = at + 1,
            _ => rows.push(Row::Steps(at..at + 1)),
        }
    }
    rows
}

fn call_print(call: &ToolCall) -> u64 {
    let mut hasher = DefaultHasher::new();
    (call.outcome as u8, &call.detail, call.input.len(), call.output.len()).hash(&mut hasher);
    call.diff.as_ref().map(|diff| (diff.old.len(), diff.new.len())).hash(&mut hasher);
    hasher.finish()
}

fn print(row: &Row, items: &[Item]) -> u64 {
    let mut hasher = DefaultHasher::new();
    row.key().hash(&mut hasher);
    let range = match row {
        Row::Steps(range) => range.clone(),
        _ => row.key().1..row.key().1 + 1,
    };
    for item in &items[range] {
        match item {
            Item::Tool(call) => call_print(call).hash(&mut hasher),
            Item::Reply { text, .. } | Item::User { text, .. } | Item::Thinking { text } => {
                text.len().hash(&mut hasher);
            }
            Item::Notice { .. } | Item::Done { .. } => {}
        }
    }
    hasher.finish()
}

/// A first idea of a height, corrected once drawn or measured.
fn guess(row: &Row, items: &[Item], width: f32) -> f32 {
    match row {
        Row::User(at) | Row::Reply(at) => match &items[*at] {
            Item::User { text, .. } | Item::Reply { text, .. } => {
                let lines = (text.len() as f32 * 7.5 / width).ceil().max(text.lines().count() as f32);
                lines * 22.0 + 24.0
            }
            _ => 40.0,
        },
        Row::Steps(range) => 6.0 + STEP * range.len().min(3) as f32,
        Row::Author(..) => 38.0,
        Row::Notice(_) | Row::Done(_) => 40.0,
    }
}

#[cfg(test)]
mod tests {
    use llmdesk_core::chat::Provider;

    use super::*;

    fn tool(kind: ToolKind) -> Item {
        Item::Tool(Box::new(ToolCall { kind, outcome: Outcome::Done, ..ToolCall::default() }))
    }

    #[test]
    fn steps_are_grouped_and_every_turn_names_its_author() {
        let by = Author { provider: Provider::Claude, model: None };
        let user = || Item::User { text: "q".into(), files: vec![], at: std::time::SystemTime::UNIX_EPOCH };
        let reply = || Item::Reply { text: "a".into(), by: by.clone() };
        let items = [user(), tool(ToolKind::Read), tool(ToolKind::Run), reply(), user(), reply()];
        let expected = [
            Row::User(0),
            Row::Author(1, by.clone()),
            Row::Steps(1..3),
            Row::Reply(3),
            Row::User(4),
            Row::Author(5, by.clone()),
            Row::Reply(5),
        ];
        assert_eq!(rows(&items), expected);
    }

    #[test]
    fn summaries_read_like_a_sentence() {
        let items = [tool(ToolKind::Read), tool(ToolKind::Run), tool(ToolKind::Read)];
        assert_eq!(summary(items.iter()), "Ran 1 command, read 2 files");
        assert_eq!(summary([Item::Thinking { text: String::new() }].iter()), "Thought");
    }
}
