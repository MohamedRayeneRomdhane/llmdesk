//! Shows Markdown. Text can be selected across blocks, and copied as it looks.

use std::sync::Arc;

use egui::text::{LayoutJob, TextFormat, TextWrapping};
use egui::{
    Align, Color32, CursorIcon, FontId, Frame, Galley, Id, Label, Layout, Margin, OpenUrl, Rect, ScrollArea, Sense,
    Stroke, Ui, UiBuilder, pos2, vec2,
};
use pulldown_cmark::Alignment;

use crate::math::{self, Formula};
use crate::parse::{Block, Content, Marker, Section, Span, sections};
use crate::{CHECK, COPY, Palette, Style, bold, code, icon};

const INDENT: f32 = 22.0;

/// What is more than plain text in a document.
#[derive(Clone, Debug, PartialEq)]
pub enum Part {
    Link(String),
    Code(String),
    /// As LaTeX.
    Formula(String),
}

/// A text that is shown again and again, and may grow at its end.
#[derive(Default)]
pub struct Document {
    source: String,
    style: Option<Style>,
    sections: Vec<Shown>,
}

struct Shown {
    source: String,
    blocks: Vec<Ready>,
}

/// A block with its texts prepared for the current style.
struct Ready {
    block: Block,
    view: View,
}

enum View {
    Text(Vec<Piece>),
    Code { job: Arc<LayoutJob> },
    Math(Option<Formula>),
    Table { cells: Vec<Vec<Cell>>, widths: Vec<(f32, f32)> },
    Rule,
}

enum Piece {
    Text { job: Arc<LayoutJob>, links: Vec<(std::ops::Range<usize>, String)> },
    Math { latex: String, formula: Option<Formula> },
}

type Cell = Vec<Piece>;

impl Document {
    pub fn new(source: &str) -> Self {
        Self { source: source.to_owned(), ..Self::default() }
    }

    /// Cheap when nothing changed, and proportional to the changed part otherwise.
    pub fn set(&mut self, source: &str) {
        if self.source.len() != source.len() || self.source != source {
            source.clone_into(&mut self.source);
            if let Some(style) = self.style {
                self.parse(style);
            }
        }
    }

    pub fn source(&self) -> &str {
        &self.source
    }

    fn parse(&mut self, style: Style) {
        let old = &self.sections;
        let new = sections(&self.source, |index, source| old.get(index).is_some_and(|known| known.source == source));
        let count = new.len();
        for (index, section) in new.into_iter().enumerate() {
            let Some(Section { source, blocks }) = section else { continue };
            let blocks = blocks.into_iter().map(|block| Ready::new(block, &style)).collect();
            let shown = Shown { source, blocks };
            match self.sections.get_mut(index) {
                Some(known) => *known = shown,
                None => self.sections.push(shown),
            }
        }
        self.sections.truncate(count);
    }

    /// Returns what was clicked with the right button, if it is more than plain text.
    pub fn show(&mut self, ui: &mut Ui, style: Style) -> Option<Part> {
        if !self.style.is_some_and(|known| known.is_same(&style)) {
            self.style = Some(style);
            self.sections.clear();
            self.parse(style);
        }
        let (mut first, mut part) = (true, None);
        ui.spacing_mut().item_spacing = vec2(0.0, 0.0);
        for (index, section) in self.sections.iter_mut().enumerate() {
            for (inner, ready) in section.blocks.iter_mut().enumerate() {
                if !std::mem::take(&mut first) {
                    ui.add_space(ready.space_above(style.size));
                }
                let clicked = ui.push_id((index, inner), |ui| {
                    ready.show(ui, &style);
                    secondary_clicked(ui, ui.min_rect()).then(|| ready.part()).flatten()
                });
                part = part.or(clicked.inner).or_else(|| link_part(ui));
            }
        }
        part
    }
}

impl Ready {
    fn new(block: Block, style: &Style) -> Self {
        let view = match &block.content {
            Content::Text { heading, spans } => View::Text(pieces(spans, *heading, style)),
            Content::Code { language, text } => {
                View::Code { job: Arc::new(code::layout(language, text, style.size * 0.92, style.palette)) }
            }
            Content::Math(_) => View::Math(None),
            Content::Rule => View::Rule,
            Content::Table { rows, .. } => {
                let cell = |(row, spans): (usize, &Vec<Span>)| {
                    let mut spans = spans.clone();
                    spans.iter_mut().for_each(|span| span.bold |= row == 0);
                    pieces(&spans, 0, style)
                };
                let row =
                    |(index, row): (usize, &Vec<Vec<Span>>)| row.iter().map(|spans| cell((index, spans))).collect();
                View::Table { cells: rows.iter().enumerate().map(row).collect(), widths: Vec::new() }
            }
        };
        Self { block, view }
    }

    fn part(&self) -> Option<Part> {
        match &self.block.content {
            Content::Code { text, .. } => Some(Part::Code(text.clone())),
            Content::Math(latex) => Some(Part::Formula(latex.clone())),
            _ => None,
        }
    }

    fn space_above(&self, size: f32) -> f32 {
        match &self.block.content {
            _ if self.block.tight => size * 0.35,
            Content::Text { heading: 1 | 2, .. } => size * 1.35,
            Content::Text { heading: 3..=6, .. } => size * 1.1,
            _ => size * 0.75,
        }
    }

    fn show(&mut self, ui: &mut Ui, style: &Style) {
        let (depth, quote) = (f32::from(self.block.depth), f32::from(self.block.quote));
        let indent = depth * INDENT + quote * 14.0;
        if indent == 0.0 {
            return self.body(ui, style);
        }
        let area = ui.available_rect_before_wrap();
        let inner = area.with_min_x((area.left() + indent).min(area.right() - 40.0));
        let mut inside = ui.new_child(UiBuilder::new().max_rect(inner).layout(Layout::top_down(Align::Min)));
        self.body(&mut inside, style);
        let used = inside.min_rect();
        let palette = style.palette;
        for level in 0..self.block.quote {
            let x = area.left() + f32::from(level) * 14.0 + 1.5;
            let bar = Rect::from_min_max(pos2(x, area.top() - 2.0), pos2(x + 3.0, used.bottom() + 2.0));
            ui.painter().rect_filled(bar, 1.5, palette.line);
        }
        if let Some(marker) = &self.block.marker {
            let row = style.size * 1.5;
            let at = pos2(inner.left() - 8.0, area.top() + row / 2.0);
            match marker {
                Marker::Bullet => {
                    let at = at - vec2(4.0, 0.0);
                    if self.block.depth % 2 == 1 {
                        ui.painter().circle_filled(at, style.size * 0.16, palette.dim);
                    } else {
                        ui.painter().circle_stroke(at, style.size * 0.16, Stroke::new(1.2, palette.dim));
                    }
                }
                Marker::Number(number) => {
                    let font = FontId::proportional(style.size);
                    let text = format!("{number}.");
                    ui.painter().text(at + vec2(2.0, 0.0), egui::Align2::RIGHT_CENTER, text, font, palette.dim);
                }
                Marker::Task(done) => {
                    let tick = Rect::from_center_size(at - vec2(5.0, 0.0), egui::Vec2::splat(style.size * 0.9));
                    if *done {
                        ui.painter().rect_filled(tick, 3.0, palette.link);
                        let font = icon(style.size * 0.65);
                        ui.painter().text(tick.center(), egui::Align2::CENTER_CENTER, CHECK, font, palette.well);
                    } else {
                        let stroke = Stroke::new(1.3, palette.dim);
                        ui.painter().rect_stroke(tick, 3.0, stroke, egui::StrokeKind::Inside);
                    }
                }
            }
        }
        ui.allocate_rect(Rect::from_min_max(area.min, pos2(area.right(), used.bottom())), Sense::hover());
    }

    fn body(&mut self, ui: &mut Ui, style: &Style) {
        match (&self.block.content, &mut self.view) {
            (_, View::Text(pieces)) => show_pieces(ui, pieces, style),
            (Content::Code { language, text }, View::Code { job }) => show_code(ui, language, text, job, style),
            (Content::Math(latex), View::Math(formula)) => {
                let Some(formula) = formula_of(ui, formula, latex, style.size, true) else { return };
                let size = formula.size();
                ScrollArea::horizontal().auto_shrink([false, true]).show(ui, |ui| {
                    let width = ui.available_width().max(size.x);
                    let (rect, _) = ui.allocate_exact_size(vec2(width, size.y + 10.0), Sense::hover());
                    let at = pos2(rect.center().x - size.x / 2.0, rect.top() + 5.0 + formula.ascent());
                    formula.paint(ui.painter(), at, style.palette.text);
                });
            }
            (Content::Table { align, .. }, View::Table { cells, widths }) => {
                show_table(ui, align, cells, widths, style)
            }
            (_, View::Rule) => {
                let (rect, _) = ui.allocate_exact_size(vec2(ui.available_width(), 9.0), Sense::hover());
                ui.painter().hline(rect.x_range(), rect.center().y, Stroke::new(1.0, style.palette.line));
            }
            _ => unreachable!("the view was made from the content"),
        }
    }
}

fn formula_of<'a>(
    ui: &Ui,
    formula: &'a mut Option<Formula>,
    latex: &str,
    size: f32,
    display: bool,
) -> Option<&'a Formula> {
    if formula.is_none() && math::ready(ui.ctx()) {
        *formula = Some(Formula::new(ui.ctx(), latex, size, display));
    }
    formula.as_ref()
}

fn secondary_clicked(ui: &Ui, rect: Rect) -> bool {
    ui.input(|i| i.pointer.secondary_clicked()) && ui.rect_contains_pointer(rect)
}

/// Links and formulas inside a text tell that they were clicked by leaving a note.
fn note_part(ui: &Ui, part: impl FnOnce() -> Part) {
    if ui.input(|i| i.pointer.secondary_clicked()) {
        ui.data_mut(|data| data.insert_temp(Id::NULL, Some(part())));
    }
}

fn link_part(ui: &Ui) -> Option<Part> {
    if !ui.input(|i| i.pointer.secondary_clicked()) {
        return None;
    }
    ui.data_mut(|data| data.remove_temp::<Option<Part>>(Id::NULL)).flatten()
}

// ---- text ----

fn pieces(spans: &[Span], heading: u8, style: &Style) -> Vec<Piece> {
    let size = style.size
        * match heading {
            1 => 1.5,
            2 => 1.28,
            3 => 1.12,
            _ => 1.0,
        };
    let mut pieces = Vec::new();
    let mut job = LayoutJob::default();
    let mut links = Vec::new();
    let mut chars = 0;
    let mut finish = |job: &mut LayoutJob, links: &mut Vec<_>, chars: &mut usize| {
        if !job.text.is_empty() {
            let (job, links) = (std::mem::take(job), std::mem::take(links));
            pieces.push(Piece::Text { job: Arc::new(job), links });
        }
        *chars = 0;
        pieces.len()
    };
    let mut formulas = Vec::new();
    for span in spans {
        if span.math {
            let at = finish(&mut job, &mut links, &mut chars);
            formulas.push((at, span.text.clone()));
            continue;
        }
        let length = span.text.chars().count();
        if let Some(link) = &span.link {
            links.push((chars..chars + length, link.clone()));
        }
        chars += length;
        job.append(&span.text, 0.0, format(span, heading > 0, size, style.palette));
    }
    finish(&mut job, &mut links, &mut chars);
    for (shift, (at, latex)) in formulas.into_iter().enumerate() {
        pieces.insert(at + shift, Piece::Math { latex, formula: None });
    }
    pieces
}

fn format(span: &Span, heading: bool, size: f32, palette: &Palette) -> TextFormat {
    let font = match () {
        () if span.code => FontId::monospace(size * 0.92),
        () if span.bold || heading => bold(size),
        () => FontId::proportional(size),
    };
    let color = if span.link.is_some() { palette.link } else { palette.text };
    let line = |on: bool| if on { Stroke::new(1.0, color) } else { Stroke::NONE };
    TextFormat {
        font_id: font,
        color,
        line_height: Some((size * 1.5).round()),
        italics: span.italic,
        underline: line(span.link.is_some()),
        strikethrough: line(span.strike),
        background: if span.code { palette.well } else { Color32::TRANSPARENT },
        valign: Align::Center,
        ..TextFormat::default()
    }
}

fn show_pieces(ui: &mut Ui, pieces: &mut [Piece], style: &Style) {
    if let [Piece::Text { job, links }] = pieces {
        return show_text(ui, job, links);
    }
    if pieces.is_empty() {
        ui.add_space(style.size * 1.5);
        return;
    }
    ui.horizontal_wrapped(|ui| {
        ui.spacing_mut().item_spacing = vec2(0.0, 2.0);
        let row = (style.size * 1.5).round();
        for piece in pieces {
            match piece {
                Piece::Text { job, links } => show_text(ui, job, links),
                Piece::Math { latex, formula } => {
                    let Some(formula) = formula_of(ui, formula, latex, style.size, false) else { continue };
                    let size = formula.size();
                    let (rect, response) = ui.allocate_exact_size(vec2(size.x + 2.0, size.y.max(row)), Sense::click());
                    // Low formulas share the baseline of the text. Tall ones are centred.
                    let at = if size.y < row {
                        let baseline = rect.center().y + style.size * 0.36;
                        baseline.min(rect.bottom() - (size.y - formula.ascent())).max(rect.top() + formula.ascent())
                    } else {
                        rect.top() + formula.ascent()
                    };
                    formula.paint(ui.painter(), pos2(rect.left() + 1.0, at), style.palette.text);
                    if response.contains_pointer() {
                        note_part(ui, || Part::Formula(latex.clone()));
                    }
                }
            }
        }
    });
}

fn show_text(ui: &mut Ui, job: &Arc<LayoutJob>, links: &[(std::ops::Range<usize>, String)]) {
    let label = Label::new(Arc::clone(job)).wrap();
    if links.is_empty() {
        ui.add(label);
        return;
    }
    let (at, galley, response) = label.sense(Sense::click()).layout_in_ui(ui);
    let link = ui.ctx().pointer_hover_pos().filter(|_| response.hovered()).and_then(|pointer| {
        let cursor = galley.cursor_from_pos(pointer - at).index;
        links.iter().find(|(range, _)| range.contains(&cursor.into())).map(|(_, link)| link)
    });
    if let Some(link) = link {
        ui.ctx().set_cursor_icon(CursorIcon::PointingHand);
        note_part(ui, || Part::Link(link.clone()));
        if response.clicked() {
            ui.ctx().open_url(OpenUrl::new_tab(link));
        }
        response.clone().on_hover_text_at_pointer(link);
    }
    let color = ui.visuals().text_color();
    egui::text_selection::LabelSelectionState::label_text_selection(ui, &response, at, galley, color, Stroke::NONE);
}

// ---- code ----

fn show_code(ui: &mut Ui, language: &str, text: &str, job: &Arc<LayoutJob>, style: &Style) {
    let palette = style.palette;
    Frame::new().fill(palette.well).corner_radius(8).stroke(Stroke::new(1.0, palette.line)).show(ui, |ui| {
        ui.set_width(ui.available_width());
        ui.spacing_mut().item_spacing = vec2(0.0, 0.0);
        let (bar, _) = ui.allocate_exact_size(vec2(ui.available_width(), 28.0), Sense::hover());
        let label = pos2(bar.left() + 12.0, bar.center().y);
        let font = FontId::proportional(12.0);
        ui.painter().text(label, egui::Align2::LEFT_CENTER, code::label(language), font, palette.dim);
        let button = Rect::from_min_max(pos2(bar.right() - 72.0, bar.top() + 3.0), bar.max - vec2(5.0, 2.0));
        copy_button(ui, button, text, palette);
        ui.painter().hline(bar.x_range(), bar.bottom(), Stroke::new(1.0, palette.line));
        ScrollArea::horizontal().auto_shrink([false, true]).show(ui, |ui| {
            Frame::new().inner_margin(Margin { left: 12, right: 12, top: 9, bottom: 11 }).show(ui, |ui| {
                ui.add(Label::new(Arc::clone(job)).extend());
            });
        });
    });
}

/// "Copy", and a tick for a moment after.
fn copy_button(ui: &mut Ui, rect: Rect, text: &str, palette: &Palette) {
    let id = ui.scope_id().with("copy");
    let response = ui.interact(rect, id, Sense::click()).on_hover_cursor(CursorIcon::PointingHand);
    let now = ui.input(|i| i.time);
    if response.clicked() {
        ui.ctx().copy_text(text.to_owned());
        ui.data_mut(|data| data.insert_temp(id, now));
    }
    let copied = ui.data(|data| data.get_temp::<f64>(id)).filter(|at| now - at < 1.6);
    if let Some(at) = copied {
        ui.ctx().request_repaint_after_secs((1.6 - (now - at)) as f32 + 0.02);
    }
    if response.hovered() {
        ui.painter().rect_filled(rect, 5.0, palette.text.gamma_multiply(0.08));
    }
    let (symbol, word) = if copied.is_some() { (CHECK, "Copied") } else { (COPY, "Copy") };
    let color = if response.hovered() { palette.text } else { palette.dim };
    let painter = ui.painter();
    painter.text(rect.left_center() + vec2(7.0, 0.0), egui::Align2::LEFT_CENTER, symbol, icon(12.0), color);
    let font = FontId::proportional(12.0);
    painter.text(rect.left_center() + vec2(24.0, 0.0), egui::Align2::LEFT_CENTER, word, font, color);
}

// ---- tables ----

fn natural(ui: &Ui, cell: &mut Cell, size: f32) -> (f32, f32) {
    let galley = |job: &LayoutJob, width: f32| -> Arc<Galley> {
        let mut job = job.clone();
        job.wrap = TextWrapping { max_width: width, ..TextWrapping::default() };
        ui.fonts_mut(|fonts| fonts.layout_job(job))
    };
    let mut widths = (0.0f32, 0.0f32);
    for piece in cell {
        let (least, full) = match piece {
            // Laid out into no space at all, the longest word remains.
            Piece::Text { job, .. } => (galley(job, 1.0).size().x, galley(job, f32::INFINITY).size().x),
            Piece::Math { latex, formula } => {
                let width = formula_of(ui, formula, latex, size, false).map_or(0.0, |formula| formula.size().x + 2.0);
                (width, width)
            }
        };
        widths = (widths.0.max(least), widths.1 + full);
    }
    (widths.0.ceil() + 1.0, widths.1.ceil() + 1.0)
}

fn show_table(ui: &mut Ui, align: &[Alignment], cells: &mut [Vec<Cell>], widths: &mut Vec<(f32, f32)>, style: &Style) {
    const PAD: f32 = 10.0;
    let waiting = |piece: &Piece| matches!(piece, Piece::Math { formula: None, .. });
    if widths.is_empty() || cells.iter().flatten().flatten().any(waiting) {
        *widths = vec![(0.0, 0.0); cells.iter().map(Vec::len).max().unwrap_or(0)];
        for row in cells.iter_mut() {
            for (column, cell) in row.iter_mut().enumerate() {
                let (least, full) = natural(ui, cell, style.size);
                widths[column] = (widths[column].0.max(least.min(260.0)), widths[column].1.max(full));
            }
        }
    }
    let available = ui.available_width() - 2.0 * PAD * widths.len() as f32 - 2.0;
    let (least, full) = widths.iter().fold((0.0, 0.0), |sum, width| (sum.0 + width.0, sum.1 + width.1));
    // Everything in full if it fits, else the long columns give way.
    let share = if full <= available { 1.0 } else { ((available - least) / (full - least).max(1.0)).clamp(0.0, 1.0) };
    let widths: Vec<f32> = widths.iter().map(|(least, full)| least + (full - least) * share).collect();
    let total = widths.iter().sum::<f32>() + 2.0 * PAD * widths.len() as f32;

    let palette = style.palette;
    ScrollArea::horizontal().auto_shrink([false, true]).show(ui, |ui| {
        let top = ui.available_rect_before_wrap().min;
        let mut y = top.y;
        let mut lines = Vec::new();
        for (index, row) in cells.iter_mut().enumerate() {
            let background = ui.painter().add(egui::Shape::Noop);
            let mut bottom = y + style.size * 1.5;
            let mut x = top.x;
            for (column, width) in widths.iter().enumerate() {
                if let Some(cell) = row.get_mut(column).filter(|cell| !cell.is_empty()) {
                    let rect = Rect::from_min_size(pos2(x + PAD, y + 6.0), vec2(*width, f32::INFINITY));
                    let layout = match align.get(column) {
                        Some(Alignment::Right) => Layout::top_down(Align::Max),
                        Some(Alignment::Center) => Layout::top_down(Align::Center),
                        _ => Layout::top_down(Align::Min),
                    };
                    let builder = UiBuilder::new().id_salt((index, column)).max_rect(rect).layout(layout);
                    let mut inside = ui.new_child(builder);
                    inside.spacing_mut().item_spacing = vec2(0.0, 0.0);
                    show_pieces(&mut inside, cell, style);
                    bottom = bottom.max(inside.min_rect().bottom());
                }
                x += width + 2.0 * PAD;
            }
            bottom += 6.0;
            if index == 0 {
                let rect = Rect::from_min_max(pos2(top.x, y), pos2(top.x + total, bottom));
                ui.painter().set(background, egui::epaint::RectShape::filled(rect, 6.0, palette.well));
            } else if index > 1 {
                lines.push(y);
            }
            y = bottom;
        }
        let rect = Rect::from_min_max(top, pos2(top.x + total, y));
        for y in lines {
            ui.painter().hline(rect.x_range(), y, Stroke::new(1.0, palette.line.gamma_multiply(0.7)));
        }
        ui.painter().rect_stroke(rect, 6.0, Stroke::new(1.0, palette.line), egui::StrokeKind::Inside);
        ui.allocate_rect(rect, Sense::hover());
    });
}
