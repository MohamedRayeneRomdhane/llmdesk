//! The command palette: one searchable list for starting, switching and settings.

use egui::{Align2, Area, Color32, Context, FontId, Frame, Id, Key, Margin, Order, Sense, Stroke, TextEdit, vec2};
use llmdesk_core::launch::Kind;

use crate::app::{Action, Page};
use crate::icons;
use crate::theme::{Motion, Theme};
use crate::widgets::{elided, kind_icon, symbol};

#[derive(Clone)]
pub struct Item {
    pub title: String,
    pub detail: String,
    /// Shortcut or other short text on the right.
    pub hint: String,
    kind: Option<Kind>,
    icon: &'static str,
    /// The detail matters more than the title, such as what was said in a conversation.
    quoted: bool,
    pub action: Action,
}

impl Item {
    pub fn new(title: impl Into<String>, detail: impl Into<String>, action: Action) -> Self {
        let icon = icon(&action);
        Self {
            title: title.into(),
            detail: detail.into(),
            hint: String::new(),
            kind: None,
            icon,
            quoted: false,
            action,
        }
    }

    pub fn hint(mut self, hint: impl Into<String>) -> Self {
        self.hint = hint.into();
        self
    }

    pub fn quoted(mut self) -> Self {
        self.quoted = true;
        self
    }

    pub fn kind(mut self, kind: Kind) -> Self {
        (self.kind, self.icon) = (Some(kind), kind_icon(kind));
        self
    }
}

pub struct Palette {
    placeholder: &'static str,
    items: Vec<Item>,
    query: String,
    matches: Vec<usize>,
    /// How many of them contain the query as written.
    exact: usize,
    /// What was found elsewhere for the query. Comes after the exact matches.
    found: Vec<Item>,
    /// More may come.
    searching: bool,
    selected: usize,
    scroll: f32,
    scroll_to_selected: bool,
    just_opened: bool,
}

pub enum Outcome {
    Open,
    Dismissed,
    /// `split` is set when the user held Ctrl to open beside the current pane.
    Chosen {
        action: Action,
        split: bool,
    },
}

const ROW: f32 = 36.0;
const VISIBLE_ROWS: f32 = 9.5;

impl Palette {
    pub fn new(placeholder: &'static str, items: Vec<Item>) -> Self {
        let matches = (0..items.len()).collect();
        Self {
            placeholder,
            items,
            query: String::new(),
            matches,
            exact: 0,
            found: Vec::new(),
            searching: false,
            selected: 0,
            scroll: 0.0,
            scroll_to_selected: false,
            just_opened: true,
        }
    }

    pub fn query(&self) -> &str {
        self.query.trim()
    }

    pub fn set_found(&mut self, found: Vec<Item>, searching: bool) {
        (self.found, self.searching) = (found, searching);
        self.selected = self.selected.min(self.count().saturating_sub(1));
    }

    fn count(&self) -> usize {
        self.matches.len() + self.found.len()
    }

    fn item(&self, row: usize) -> Option<&Item> {
        let found = self.exact..self.exact + self.found.len();
        if found.contains(&row) {
            return self.found.get(row - self.exact);
        }
        let row = if row < self.exact { row } else { row - self.found.len() };
        Some(&self.items[*self.matches.get(row)?])
    }

    pub fn show(&mut self, ctx: &Context, theme: &Theme, motion: Motion) -> Outcome {
        let (up, down, enter, escape, ctrl) = ctx.input_mut(|i| {
            let ctrl = i.modifiers.command;
            let mut pressed = |key| i.count_and_consume_key(i.modifiers, key);
            (pressed(Key::ArrowUp), pressed(Key::ArrowDown), pressed(Key::Enter) > 0, pressed(Key::Escape) > 0, ctrl)
        });
        if escape {
            return Outcome::Dismissed;
        }
        if up + down > 0 && self.count() > 0 {
            let count = self.count() as isize;
            self.selected = (self.selected as isize + down as isize - up as isize).rem_euclid(count) as usize;
            self.scroll_to_selected = true;
        }
        if enter && let Some(item) = self.item(self.selected) {
            return Outcome::Chosen { action: item.action.clone(), split: ctrl };
        }

        // Starts at 0 on the first frame, then eases in.
        let shown = motion.toggle(ctx, Id::unique("palette-shown"), !self.just_opened);
        let mut outcome = Outcome::Open;
        let screen = ctx.content_rect();
        let width = (screen.width() - 48.0).min(600.0);

        // A press anywhere else closes the palette, and must not reach the terminal below.
        let backdrop =
            Area::new(Id::unique("palette-backdrop")).order(Order::Middle).fixed_pos(screen.min).show(ctx, |ui| {
                let (rect, response) = ui.allocate_exact_size(screen.size(), Sense::click_and_drag());
                ui.painter().rect_filled(rect, 0.0, Color32::from_black_alpha((70.0 * shown) as u8));
                response
            });
        if backdrop.inner.clicked() || backdrop.inner.drag_started() {
            outcome = Outcome::Dismissed;
        }

        let top = screen.top() + (screen.height() * 0.14).min(120.0) - 8.0 * (1.0 - shown);
        Area::new(Id::unique("palette"))
            .order(Order::Foreground)
            .fixed_pos(egui::pos2(screen.center().x - width / 2.0, top))
            .show(ctx, |ui| {
                ui.set_opacity(if self.just_opened && !motion.reduced { 0.0 } else { shown.max(0.05) });
                Frame::new()
                    .fill(theme.raised)
                    .stroke(Stroke::new(1.0, theme.line))
                    .corner_radius(12)
                    .shadow(egui::Shadow {
                        offset: [0, 10],
                        blur: 32,
                        spread: 0,
                        color: Color32::from_black_alpha(if theme.dark { 110 } else { 45 }),
                    })
                    .show(ui, |ui| {
                        ui.set_width(width);
                        ui.spacing_mut().item_spacing = vec2(0.0, 0.0);
                        let edit = TextEdit::singleline(&mut self.query)
                            .hint_text(self.placeholder)
                            .frame(Frame::NONE.inner_margin(Margin::symmetric(18, 14)))
                            .font(FontId::proportional(16.0))
                            .desired_width(width);
                        let response = ui.add(edit);
                        response.request_focus();
                        if response.changed() {
                            self.filter();
                        }
                        let line = ui.allocate_exact_size(vec2(width, 1.0), Sense::hover()).0;
                        ui.painter().rect_filled(line, 0.0, theme.line);
                        if let Some(chosen) = self.list(ui, theme, width, ctrl) {
                            outcome = chosen;
                        }
                    });
            });
        if self.just_opened {
            self.just_opened = false;
            ctx.request_repaint();
        }
        outcome
    }

    fn list(&mut self, ui: &mut egui::Ui, theme: &Theme, width: f32, ctrl: bool) -> Option<Outcome> {
        if self.count() == 0 {
            let (rect, _) = ui.allocate_exact_size(vec2(width, ROW * 2.0), Sense::hover());
            let text = if self.searching {
                "Looking through your conversations…".to_owned()
            } else {
                format!("Nothing matches “{}”", self.query)
            };
            ui.painter().text(rect.center(), Align2::CENTER_CENTER, text, FontId::proportional(14.0), theme.dim);
            return None;
        }
        let mut outcome = None;
        ui.add_space(6.0);
        let height = ROW * VISIBLE_ROWS;
        let mut area = egui::ScrollArea::vertical().max_height(height).auto_shrink([false, true]);
        if std::mem::take(&mut self.scroll_to_selected) {
            let top = self.selected as f32 * ROW;
            area = area.vertical_scroll_offset(self.scroll.clamp(top + ROW - height, top.max(0.0)).max(0.0));
        }
        let pointer_moved = ui.input(|i| i.pointer.delta() != egui::Vec2::ZERO);
        let output = area.show_rows(ui, ROW, self.count(), |ui, rows| {
            for row in rows {
                let (rect, response) = ui.allocate_exact_size(vec2(width, ROW), Sense::click());
                // Follow the pointer only when it moves, so arrow keys are not overruled.
                if response.hovered() && pointer_moved {
                    self.selected = row;
                }
                let Some(item) = self.item(row) else { continue };
                if response.clicked() {
                    outcome = Some(Outcome::Chosen { action: item.action.clone(), split: ctrl });
                }
                let painter = ui.painter();
                if row == self.selected {
                    painter.rect_filled(rect.shrink2(vec2(6.0, 1.0)), 7.0, theme.highlight(1.0));
                }
                let (left, right) = (rect.left() + 18.0, rect.right() - 18.0);
                let color = item.kind.map_or(theme.dim, |kind| theme.kind(kind));
                symbol(painter, egui::pos2(left + 6.0, rect.center().y), item.icon, 14.0, color);
                let hint = painter.text(
                    egui::pos2(right, rect.center().y),
                    Align2::RIGHT_CENTER,
                    &item.hint,
                    FontId::proportional(12.0),
                    theme.dim,
                );
                let text = |text: &str, size: f32, color: Color32, x: f32, share: f32| {
                    let room = (hint.left() - 12.0 - x).max(0.0) * share;
                    let galley = elided(painter, text, size, color, room);
                    let end = x + galley.size().x;
                    painter.galley(egui::pos2(x, rect.center().y - galley.size().y / 2.0), galley, color);
                    end
                };
                let end = text(&item.title, 14.0, theme.text, left + 24.0, if item.quoted { 0.35 } else { 1.0 });
                if hint.left() - end > 60.0 {
                    text(&item.detail, 12.0, theme.dim, end + 10.0, 1.0);
                }
            }
        });
        self.scroll = output.state.clamped_offset().y;
        ui.add_space(6.0);
        outcome
    }

    fn filter(&mut self) {
        let query = self.query.trim().to_lowercase();
        let mut scored: Vec<(i32, usize)> = (self.items.iter().enumerate())
            .filter_map(|(index, item)| {
                // A match in the title counts more than one that needs the detail too.
                let title = score(&query, &item.title).map(|s| s + 20);
                Some((title.or_else(|| score(&query, &format!("{} {}", item.title, item.detail)))?, index))
            })
            .collect();
        scored.sort_by_key(|(score, index)| (-score, *index));
        self.exact = scored.iter().filter(|(score, _)| *score >= LITERAL).count();
        self.matches = scored.into_iter().map(|(_, index)| index).collect();
        self.selected = 0;
        self.scroll_to_selected = true;
    }
}

fn icon(action: &Action) -> &'static str {
    match action {
        Action::NewChat(_) | Action::NewChatElsewhere => icons::ADD,
        Action::ShowPage(Some(Page::Board)) => icons::GRID,
        Action::ShowPage(Some(Page::Office)) => icons::PEOPLE,
        Action::ShowPage(Some(Page::Models)) => icons::CHIP,
        Action::ShowPage(Some(Page::Tools)) => icons::WRENCH,
        Action::ShowTasks => icons::CLOCK,
        Action::ShowFiles => icons::FOLDER,
        Action::SelectSpace(_) => icons::LAYERS,
        Action::BrowseFolder(..) => icons::FOLDER_OPEN,
        Action::Split(_) => icons::SPLIT,
        Action::CloseFocusedPane => icons::CLOSE,
        Action::ToggleSidebar | Action::ToggleActivity => icons::SIDEBAR,
        _ => icons::SETTINGS,
    }
}

/// Added for a text that contains the query as written.
const LITERAL: i32 = 100;

/// How well `query` matches, or `None`. Letters must appear in order; starts of words and
/// unbroken runs score higher, and finding the query as written beats both.
fn score(query: &str, text: &str) -> Option<i32> {
    let text = text.to_lowercase();
    let literal = if !query.is_empty() && text.contains(query) { LITERAL } else { 0 };
    let text: Vec<char> = text.chars().collect();
    let (mut total, mut at, mut run) = (literal, 0, 0);
    for wanted in query.chars().filter(|c| !c.is_whitespace()) {
        let starts_word = |i: usize| i == 0 || !text[i - 1].is_alphanumeric();
        // Continue the current run, else jump to the next word that starts with the letter.
        let next = (at..text.len()).find(|i| text[*i] == wanted && (*i == at && run > 0 || starts_word(*i)));
        let next = next.or_else(|| (at..text.len()).find(|i| text[*i] == wanted))?;
        run = if next == at && run > 0 { run + 1 } else { 1 };
        total += run * 2 + if starts_word(next) { 6 } else { 0 } - ((next - at) as i32).min(6) / 2;
        at = next + 1;
    }
    Some(total)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn best<'a>(query: &str, options: &[&'a str]) -> Option<&'a str> {
        let items = options.iter().map(|o| Item::new(*o, "", Action::NextTab)).collect();
        let mut palette = Palette::new("", items);
        palette.query = query.into();
        palette.filter();
        palette.matches.first().map(|i| options[*i])
    }

    #[test]
    fn finds_by_initials_and_fragments() {
        let options = ["New Claude Code session", "Close pane", "Split right", "Use light theme"];
        assert_eq!(best("ncc", &options), Some("New Claude Code session"));
        assert_eq!(best("theme", &options), Some("Use light theme"));
        assert_eq!(best("spl r", &options), Some("Split right"));
        assert_eq!(best("xyz", &options), None);
    }

    #[test]
    fn whole_words_beat_scattered_letters() {
        assert_eq!(best("port", &["Print old results today", "Export report"]), Some("Export report"));
        assert_eq!(best("", &["first", "second"]), Some("first"));
    }
}
