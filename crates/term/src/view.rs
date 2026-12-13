use std::collections::HashMap;
use std::hash::{DefaultHasher, Hash, Hasher};

use alacritty_terminal::grid::{Dimensions, Scroll};
use alacritty_terminal::index::{Column, Line, Point, Side};
use alacritty_terminal::selection::{Selection, SelectionType};
use alacritty_terminal::term::cell::{Cell, Flags};
use alacritty_terminal::term::color::Colors;
use alacritty_terminal::term::{TermMode, viewport_to_point};
use alacritty_terminal::vte::ansi::{Color, CursorShape};
use egui::epaint::text::VariationCoords;
use egui::output::IMEOutput;
use egui::text::{LayoutJob, TextFormat};
use egui::{
    Color32, CursorIcon, Event, EventFilter, FontId, ImeEvent, MouseWheelUnit, OpenUrl, PointerButton, Pos2, Rect,
    Response, Sense, Shape, Stroke, StrokeKind, Ui, Vec2, ViewportCommand, pos2, vec2,
};

use crate::palette::{DARK, Scheme};
use crate::session::{Session, Size};
use crate::{keys, links};

/// Work done by the last `show`, for performance checks.
#[derive(Clone, Copy, Default, Debug)]
pub struct ViewStats {
    pub rows_rebuilt: usize,
    /// Rows that only moved, which costs nothing.
    pub rows_moved: usize,
    pub generation: u64,
}

#[derive(Default)]
struct Row {
    hash: u64,
    /// Shapes relative to the row's top-left corner.
    shapes: Vec<Shape>,
}

/// Draws a [`Session`]. Keeps per-row shapes, so unchanged rows cost no text layout.
pub struct TerminalView {
    /// Sent when the clipboard holds an image. Programs that accept images read the clipboard
    /// themselves; this is the key that asks them to.
    pub paste_image_keys: &'static [u8],
    font: FontId,
    rows: Vec<Row>,
    cursor: Option<(CursorShape, usize, usize)>,
    seen_generation: u64,
    pixels_per_point: f32,
    scroll_remainder: f32,
    scheme: &'static Scheme,
    /// Lines scrolled back and lines of history, for the scroll bar.
    history: (usize, usize),
    /// Row, columns and address of the link under the pointer while Ctrl is held.
    link: Option<(usize, std::ops::Range<usize>, String)>,
    stats: ViewStats,
}

impl TerminalView {
    pub fn new(font_size: f32) -> Self {
        Self {
            paste_image_keys: b"",
            font: FontId::monospace(font_size),
            rows: Vec::new(),
            cursor: None,
            seen_generation: 0,
            pixels_per_point: 0.0,
            scroll_remainder: 0.0,
            scheme: &DARK,
            history: (0, 0),
            link: None,
            stats: ViewStats::default(),
        }
    }

    pub fn stats(&self) -> ViewStats {
        self.stats
    }

    /// Applies font size and colours. Cheap when nothing changed.
    pub fn set_style(&mut self, font_size: f32, scheme: &'static Scheme, session: &Session) {
        if self.font.size != font_size || self.scheme != scheme {
            self.font = FontId::monospace(font_size);
            self.scheme = scheme;
            self.forget_rows();
        }
        session.set_scheme(scheme);
    }

    fn forget_rows(&mut self) {
        self.rows.clear();
        self.seen_generation = 0;
    }

    pub fn show(&mut self, ui: &mut Ui, session: &Session) -> Response {
        let (rect, response) = ui.allocate_exact_size(ui.available_size(), Sense::click_and_drag());
        let ppp = ui.ctx().pixels_per_point();
        if ppp != self.pixels_per_point {
            self.pixels_per_point = ppp;
            self.forget_rows();
        }

        // Snap cells and their origin to whole pixels so rows and backgrounds join without seams.
        let rect = Rect::from_min_max((rect.min * ppp).round() / ppp, rect.max);
        let (advance, height) = ui.fonts_mut(|f| (f.glyph_width(&self.font, 'M'), f.row_height(&self.font)));
        let cell = vec2((advance * ppp).round().max(1.0) / ppp, (height * ppp).ceil().max(1.0) / ppp);

        session.resize(Size {
            cols: (rect.width() / cell.x).floor().clamp(2.0, 1000.0) as u16,
            rows: (rect.height() / cell.y).floor().clamp(1.0, 1000.0) as u16,
            cell_w: (cell.x * ppp) as u16,
            cell_h: (cell.y * ppp) as u16,
        });

        if response.clicked() || response.drag_started() {
            response.request_focus();
        }
        if response.has_focus() {
            let filter = EventFilter { tab: true, horizontal_arrows: true, vertical_arrows: true, escape: true };
            ui.memory_mut(|m| m.set_focus_lock_filter(response.id, filter));
            keyboard(ui, session, self.paste_image_keys);
        }
        self.mouse(ui, &response, rect, cell, session);

        let generation = session.begin_draw();
        self.stats = ViewStats { generation, ..ViewStats::default() };
        if generation != self.seen_generation {
            self.seen_generation = generation;
            self.rebuild(ui, session, cell, cell.x - advance);
        }
        self.paint(ui, rect, cell, response.has_focus());
        if response.has_focus() {
            // Lets the system place its composition window for accents and Asian scripts.
            let (_, row, col) = self.cursor.unwrap_or((CursorShape::Hidden, 0, 0));
            let min = rect.min + vec2(col as f32 * cell.x, row as f32 * cell.y);
            let cursor_rect = Rect::from_min_size(min, vec2(1.0, cell.y));
            let ime = IMEOutput { purpose: Default::default(), rect, cursor_rect, should_interrupt_composition: false };
            ui.output_mut(|o| o.ime = Some(ime));
        }
        response
    }

    fn mouse(&mut self, ui: &Ui, response: &Response, rect: Rect, cell: Vec2, session: &Session) {
        let Some(pos) = response.interact_pointer_pos().or_else(|| response.hover_pos()) else {
            self.link = None;
            return;
        };
        let mode = session.mode();
        let (col, row) = cell_at(pos, rect, cell, session);

        self.link = None;
        if response.hovered() && ui.input(|i| i.modifiers.ctrl) {
            self.link = link_at(session, row, col).map(|(columns, url)| (row, columns, url));
            if let Some((_, _, url)) = &self.link {
                ui.set_cursor_icon(CursorIcon::PointingHand);
                if response.clicked() {
                    ui.ctx().open_url(OpenUrl::new_tab(url));
                }
                return;
            }
        }
        // Shift keeps native selection available while a program captures the mouse.
        let captured = mode.intersects(TermMode::MOUSE_MODE)
            && mode.contains(TermMode::SGR_MOUSE)
            && !ui.input(|i| i.modifiers.shift);

        if response.hovered() {
            let to_lines = |unit, y: f32| match unit {
                MouseWheelUnit::Line => y * 3.0,
                MouseWheelUnit::Point => y / cell.y,
                MouseWheelUnit::Page => y * rect.height() / cell.y,
            };
            self.scroll_remainder += ui.input(|i| {
                let wheel = i.events.iter().map(|e| match e {
                    Event::MouseWheel { unit, delta, .. } => to_lines(*unit, delta.y),
                    _ => 0.0,
                });
                wheel.sum::<f32>()
            });
            let whole = self.scroll_remainder.trunc();
            self.scroll_remainder -= whole;
            if whole != 0.0 {
                wheel(session, mode, captured, whole as i32, col, row);
            }
        }

        if captured {
            report_buttons(ui, response, rect, cell, session);
            if response.dragged() && mode.intersects(TermMode::MOUSE_DRAG | TermMode::MOUSE_MOTION) {
                session.write(format!("\x1b[<32;{};{}M", col + 1, row + 1).into_bytes());
            }
            return;
        }

        let side = if (pos.x - rect.left()) % cell.x > cell.x / 2.0 { Side::Right } else { Side::Left };
        let offset = session.term.lock().grid().display_offset();
        let point = viewport_to_point(offset, Point::new(row, Column(col)));
        if response.triple_clicked() {
            select(session, Some(Selection::new(SelectionType::Lines, point, side)));
        } else if response.double_clicked() {
            select(session, Some(Selection::new(SelectionType::Semantic, point, side)));
        } else if response.drag_started_by(PointerButton::Primary) {
            select(session, Some(Selection::new(SelectionType::Simple, point, side)));
        } else if response.dragged_by(PointerButton::Primary) {
            if let Some(selection) = &mut session.term.lock().selection {
                selection.update(point, side);
            }
            session.touch();
        } else if response.clicked() {
            select(session, None);
        } else if response.secondary_clicked() {
            // Same as Windows Terminal: copy a selection, otherwise paste.
            if !copy_selection(ui, session) {
                ui.ctx().send_viewport_cmd(ViewportCommand::RequestPaste);
            }
        }
    }

    fn rebuild(&mut self, ui: &Ui, session: &Session, cell: Vec2, spacing: f32) {
        // Copy changed rows quickly so the PTY thread is not blocked during text layout.
        let (changed, colors) = {
            let term = session.term.lock();
            let grid = term.grid();
            let offset = grid.display_offset() as i32;
            let content = term.renderable_content();
            let cursor_row = content.cursor.point.line.0 + offset;
            let visible =
                content.cursor.shape != CursorShape::Hidden && (0..grid.screen_lines() as i32).contains(&cursor_row);
            self.cursor = visible.then_some((content.cursor.shape, cursor_row as usize, content.cursor.point.column.0));

            self.history = (grid.display_offset(), grid.history_size());

            let mut changed = Vec::new();
            // Scrolling moves rows without changing them, so look drawn rows up by content.
            let mut drawn: HashMap<u64, Vec<Shape>> = HashMap::new();
            self.rows.resize_with(grid.screen_lines(), Row::default);
            let mut hashes = Vec::with_capacity(self.rows.len());
            for index in 0..self.rows.len() {
                let line = Line(index as i32 - offset);
                let selected =
                    |col: usize| content.selection.is_some_and(|s| s.contains(Point::new(line, Column(col))));
                hashes.push(hash_row(&grid[line][..], selected));
            }
            for (row, hash) in self.rows.iter_mut().zip(&hashes) {
                if row.hash != *hash && row.hash != 0 {
                    drawn.insert(row.hash, std::mem::take(&mut row.shapes));
                    row.hash = 0;
                }
            }
            for (index, row) in self.rows.iter_mut().enumerate() {
                let line = Line(index as i32 - offset);
                let cells = &grid[line][..];
                let selected =
                    |col: usize| content.selection.is_some_and(|s| s.contains(Point::new(line, Column(col))));
                if row.hash != hashes[index] {
                    row.hash = hashes[index];
                    if let Some(shapes) = drawn.remove(&row.hash) {
                        row.shapes = shapes;
                        self.stats.rows_moved += 1;
                        continue;
                    }
                    let cells: Vec<_> = cells.iter().enumerate().map(|(i, c)| (c.clone(), selected(i))).collect();
                    changed.push((index, cells));
                }
            }
            (changed, *content.colors)
        };
        self.stats.rows_rebuilt = changed.len();
        for (index, cells) in changed {
            self.rows[index].shapes = row_shapes(ui, &self.font, self.scheme, &cells, &colors, cell, spacing);
        }
    }

    fn paint(&self, ui: &Ui, rect: Rect, cell: Vec2, focused: bool) {
        let painter = ui.painter_at(rect);
        painter.rect_filled(rect, 0.0, self.scheme.background);
        painter.extend(self.rows.iter().enumerate().flat_map(|(index, row)| {
            let origin = rect.min.to_vec2() + vec2(0.0, index as f32 * cell.y);
            row.shapes.iter().map(move |shape| {
                let mut shape = shape.clone();
                shape.translate(origin);
                shape
            })
        }));

        if let Some((row, columns, _)) = &self.link {
            let y = rect.top() + (*row as f32 + 1.0) * cell.y - 1.5;
            let x = |col: usize| rect.left() + col as f32 * cell.x;
            painter.hline(x(columns.start)..=x(columns.end), y, Stroke::new(1.0, self.scheme.foreground));
        }
        if self.history.0 > 0 {
            let total = (self.history.1 + self.rows.len()) as f32;
            let height = (rect.height() * self.rows.len() as f32 / total).max(24.0);
            let position = 1.0 - self.history.0 as f32 / self.history.1 as f32;
            let top = rect.top() + position * (rect.height() - height);
            let bar = Rect::from_min_size(pos2(rect.right() - 5.0, top), vec2(4.0, height));
            painter.rect_filled(bar, 2.0, self.scheme.foreground.gamma_multiply(0.35));
        }

        let Some((shape, row, col)) = self.cursor else { return };
        let min = rect.min + vec2(col as f32 * cell.x, row as f32 * cell.y);
        let full = Rect::from_min_size(min, cell);
        match shape {
            _ if !focused => {
                painter.rect_stroke(full, 0.0, Stroke::new(1.0, self.scheme.cursor), StrokeKind::Inside);
            }
            CursorShape::Beam => {
                painter.rect_filled(full.with_max_x(min.x + 2.0), 0.0, self.scheme.cursor);
            }
            CursorShape::Underline => {
                painter.rect_filled(full.with_min_y(full.max.y - 2.0), 0.0, self.scheme.cursor);
            }
            _ => {
                painter.rect_filled(full, 0.0, self.scheme.cursor.gamma_multiply(0.55));
            }
        }
    }
}

fn keyboard(ui: &Ui, session: &Session, paste_image_keys: &'static [u8]) {
    let (events, mods) = ui.input(|i| (i.events.clone(), i.modifiers));
    if events.is_empty() {
        return;
    }
    let mode = session.mode();
    for event in events {
        match event {
            Event::Text(text) if !keys::text_is_handled(mods) => typed(session, text.into_bytes()),
            Event::Key { key, pressed: true, modifiers, .. } => {
                if let Some(bytes) = keys::encode(key, modifiers, mode) {
                    typed(session, bytes);
                }
            }
            // Ctrl+C copies a selection, otherwise it interrupts as in any terminal.
            Event::Copy => {
                if !copy_selection(ui, session) {
                    typed(session, vec![0x03]);
                }
            }
            Event::Cut => typed(session, vec![0x18]),
            Event::Paste(text) => session.paste(&text),
            Event::PasteImage(_) => session.write(paste_image_keys),
            Event::Ime(ImeEvent::Commit(text)) => typed(session, text.into_bytes()),
            _ => {}
        }
    }
}

/// Copies and clears the selection. Returns false when nothing is selected.
fn copy_selection(ui: &Ui, session: &Session) -> bool {
    let selected = session.term.lock().selection_to_string().filter(|text| !text.is_empty());
    let Some(text) = selected else { return false };
    ui.ctx().copy_text(text);
    select(session, None);
    true
}

fn link_at(session: &Session, row: usize, col: usize) -> Option<(std::ops::Range<usize>, String)> {
    let term = session.term.lock();
    let grid = term.grid();
    let cells = &grid[Line(row as i32 - grid.display_offset() as i32)][..];
    if let Some(link) = cells.get(col)?.hyperlink() {
        let same = |c: &Cell| c.hyperlink().is_some_and(|other| other == link);
        let start = cells[..col].iter().rposition(|c| !same(c)).map_or(0, |i| i + 1);
        let end = cells[col..].iter().position(|c| !same(c)).map_or(cells.len(), |i| col + i);
        return links::is_safe(link.uri()).then(|| (start..end, link.uri().to_owned()));
    }
    let text: Vec<char> = cells.iter().map(|c| c.c).collect();
    links::find(&text, col)
}

fn typed(session: &Session, bytes: Vec<u8>) {
    {
        let mut term = session.term.lock();
        if term.grid().display_offset() != 0 {
            term.scroll_display(Scroll::Bottom);
        }
    }
    session.write(bytes);
}

fn select(session: &Session, selection: Option<Selection>) {
    session.term.lock().selection = selection;
    session.touch();
}

fn wheel(session: &Session, mode: TermMode, captured: bool, lines: i32, col: usize, row: usize) {
    let count = lines.unsigned_abs() as usize;
    if captured {
        let code = if lines > 0 { 64 } else { 65 };
        // One report per wheel notch; programs apply their own step size.
        session.write(format!("\x1b[<{code};{};{}M", col + 1, row + 1).repeat(count.div_ceil(3)).into_bytes());
    } else if mode.contains(TermMode::ALT_SCREEN | TermMode::ALTERNATE_SCROLL) {
        session.write(if lines > 0 { "\x1bOA" } else { "\x1bOB" }.repeat(count).into_bytes());
    } else {
        session.term.lock().scroll_display(Scroll::Delta(lines));
        session.touch();
    }
}

fn report_buttons(ui: &Ui, response: &Response, rect: Rect, cell: Vec2, session: &Session) {
    for event in ui.input(|i| i.events.clone()) {
        let Event::PointerButton { pos, button, pressed, .. } = event else { continue };
        let code = match button {
            PointerButton::Primary => 0,
            PointerButton::Middle => 1,
            PointerButton::Secondary => 2,
            _ => continue,
        };
        // A release outside the terminal still has to end a press that started inside.
        if response.contains_pointer() || (!pressed && response.is_pointer_button_down_on()) {
            let (col, row) = cell_at(pos, rect, cell, session);
            let end = if pressed { 'M' } else { 'm' };
            session.write(format!("\x1b[<{code};{};{}{end}", col + 1, row + 1).into_bytes());
        }
    }
}

fn cell_at(pos: Pos2, rect: Rect, cell: Vec2, session: &Session) -> (usize, usize) {
    let size = session.size();
    let axis = |v: f32, max: u16| (v.max(0.0) as usize).min(max as usize - 1);
    (axis((pos.x - rect.left()) / cell.x, size.cols), axis((pos.y - rect.top()) / cell.y, size.rows))
}

fn hash_row(cells: &[Cell], selected: impl Fn(usize) -> bool) -> u64 {
    let mut hasher = DefaultHasher::new();
    let color = |c: Color| match c {
        Color::Named(n) => 1 << 24 | n as u32,
        Color::Indexed(i) => 2 << 24 | i as u32,
        Color::Spec(c) => 3 << 24 | u32::from_be_bytes([0, c.r, c.g, c.b]),
    };
    for (i, cell) in cells.iter().enumerate() {
        (cell.c, cell.flags.bits(), color(cell.fg), color(cell.bg), selected(i)).hash(&mut hasher);
        if let Some(extra) = cell.zerowidth() {
            extra.hash(&mut hasher);
        }
    }
    // Zero marks a row that was never built.
    hasher.finish().max(1)
}

/// One character in `width`. Symbols from fallback fonts are often wider than that, and would
/// cover the next character at full size.
fn symbol(ui: &Ui, mut job: LayoutJob, col: usize, width: f32, cell: Vec2) -> Option<Shape> {
    if job.text.trim().is_empty() {
        return None;
    }
    let at = pos2(col as f32 * cell.x, 0.0);
    let galley = ui.painter().layout_job(job.clone());
    let drawn = galley.mesh_bounds.width();
    // Lines and blocks stick out on purpose, to join their neighbours.
    let joins = job.text.starts_with(|c| matches!(c, '\u{2500}'..='\u{259f}'));
    if joins || drawn <= width * 1.15 {
        return Some(Shape::galley(at, galley, Color32::WHITE));
    }
    for section in &mut job.sections {
        section.format.font_id.size *= width / drawn;
    }
    let galley = ui.painter().layout_job(job);
    let center = vec2(0.0, (cell.y - galley.size().y) / 2.0);
    Some(Shape::galley(at + center, galley, Color32::WHITE))
}

fn row_shapes(
    ui: &Ui,
    font: &FontId,
    scheme: &Scheme,
    cells: &[(Cell, bool)],
    colors: &Colors,
    cell: Vec2,
    spacing: f32,
) -> Vec<Shape> {
    let mut backgrounds: Vec<(usize, usize, Color32)> = Vec::new();
    let mut texts = Vec::new();
    let mut run = LayoutJob::default();
    let mut run_start = 0;
    let bold = VariationCoords::new([(b"wght", 700.0)]);

    let flush = |run: &mut LayoutJob, start: usize, texts: &mut Vec<Shape>| {
        let mut job = std::mem::take(run);
        if !job.text.trim().is_empty() {
            job.wrap.max_width = f32::INFINITY;
            let galley = ui.painter().layout_job(job);
            texts.push(Shape::galley(pos2(start as f32 * cell.x, 0.0), galley, Color32::WHITE));
        }
    };

    for (col, (c, selected)) in cells.iter().enumerate() {
        let (mut fg, mut bg) = (scheme.resolve(c.fg, colors), scheme.resolve(c.bg, colors));
        if c.flags.contains(Flags::INVERSE) {
            std::mem::swap(&mut fg, &mut bg);
        }
        if c.flags.contains(Flags::DIM) {
            fg = fg.lerp_to_gamma(bg, 0.4);
        }
        if *selected {
            bg = scheme.selection;
        }
        if c.flags.contains(Flags::HIDDEN) {
            fg = bg;
        }
        if bg != scheme.background {
            match backgrounds.last_mut() {
                Some((_, end, color)) if *end == col && *color == bg => *end += 1,
                _ => backgrounds.push((col, col + 1, bg)),
            }
        }
        if c.flags.intersects(Flags::WIDE_CHAR_SPACER | Flags::LEADING_WIDE_CHAR_SPACER) {
            flush(&mut run, run_start, &mut texts);
            continue;
        }

        let line = |on: bool| if on { Stroke::new(1.0, fg) } else { Stroke::NONE };
        let format = TextFormat {
            font_id: font.clone(),
            extra_letter_spacing: spacing,
            color: fg,
            italics: c.flags.contains(Flags::ITALIC),
            coords: if c.flags.contains(Flags::BOLD) { bold.clone() } else { VariationCoords::default() },
            underline: line(c.flags.intersects(Flags::ALL_UNDERLINES)),
            strikethrough: line(c.flags.contains(Flags::STRIKEOUT)),
            ..TextFormat::default()
        };
        // Characters outside ASCII may come from a fallback font with another width, so each one
        // is placed on its own column instead of trusting the run's advance.
        let alone = !c.c.is_ascii() || c.zerowidth().is_some();
        if alone {
            flush(&mut run, run_start, &mut texts);
        }
        if run.text.is_empty() {
            run_start = col;
        }
        let mut text = String::from(if c.c.is_control() { ' ' } else { c.c });
        text.extend(c.zerowidth().into_iter().flatten());
        run.append(&text, 0.0, format);
        if alone {
            let columns = if c.flags.contains(Flags::WIDE_CHAR) { 2.0 } else { 1.0 };
            texts.extend(symbol(ui, std::mem::take(&mut run), col, columns * cell.x, cell));
        }
    }
    flush(&mut run, run_start, &mut texts);

    let mut shapes: Vec<Shape> = backgrounds
        .into_iter()
        .map(|(start, end, color)| {
            let rect = Rect::from_min_max(pos2(start as f32 * cell.x, 0.0), pos2(end as f32 * cell.x, cell.y));
            Shape::rect_filled(rect, 0.0, color)
        })
        .collect();
    shapes.append(&mut texts);
    shapes
}
