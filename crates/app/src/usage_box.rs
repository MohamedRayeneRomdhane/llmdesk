//! The box beside the usage rings: what is left of each plan, and where the tokens went.

use std::sync::mpsc::{self, Receiver, TryRecvError};
use std::time::{Duration, Instant, SystemTime};

use egui::{
    Align, Align2, Color32, Context, FontId, Frame, Layout, Popup, PopupCloseBehavior, RectAlign, Response, RichText,
};
use egui::{ScrollArea, Sense, Ui, pos2, vec2};
use llmdesk_core::launch::Kind;
use llmdesk_core::spending::{Breakdown, Ledger, Spent};
use llmdesk_core::usage::{FIVE_HOURS, Limit, WEEK};
use llmdesk_core::{paths, time};
use llmdesk_rich::bold;

use crate::app::Action;
use crate::chat::choose;
use crate::icons;
use crate::meters::Meters;
use crate::theme::Theme;
use crate::widgets::{dim, elided, icon_button, kind_icon, line, symbol, tokens};

const WIDTH: f32 = 320.0;
/// Names in each list. The rest is summed up.
const MOST: usize = 4;
/// The records are read again when the box opens after this time.
const FRESH: Duration = Duration::from_secs(30);

pub struct UsageBox {
    week: bool,
    ledger: Option<Ledger>,
    spent: Option<Vec<Spent>>,
    /// For the chosen time.
    breakdown: Breakdown,
    pending: Option<Receiver<(Ledger, Vec<Spent>)>>,
    read_at: Option<Instant>,
    was_open: bool,
}

impl Default for UsageBox {
    fn default() -> Self {
        Self {
            week: true,
            ledger: Some(Ledger::default()),
            spent: None,
            breakdown: Breakdown::default(),
            pending: None,
            read_at: None,
            was_open: false,
        }
    }
}

impl UsageBox {
    /// Opens and closes with clicks on `button`. Costs nothing while closed.
    pub fn show(&mut self, button: &Response, meters: &Meters, theme: &Theme) -> Vec<Action> {
        let mut actions = Vec::new();
        self.receive();
        let popup = Popup::from_toggle_button_response(button)
            .close_behavior(PopupCloseBehavior::CloseOnClickOutside)
            .align(RectAlign::RIGHT_END)
            .gap(8.0)
            .frame(Frame::popup(&button.ctx.global_style()).inner_margin(14))
            .accessible_name("Usage");
        let open = popup.show(|ui| {
            ui.set_width(WIDTH);
            let most = ui.ctx().content_rect().height() - 60.0;
            ScrollArea::vertical()
                .max_height(most)
                .min_scrolled_height(most)
                .show(ui, |ui| self.contents(ui, meters, theme, &mut actions));
        });
        let is_open = open.is_some();
        if is_open && !self.was_open && self.read_at.is_none_or(|at| at.elapsed() > FRESH) {
            self.read(&button.ctx);
        }
        if is_open {
            // The times count down.
            button.ctx.request_repaint_after(Duration::from_secs(30));
        }
        self.was_open = is_open;
        actions
    }

    fn read(&mut self, ctx: &Context) {
        let Some(mut ledger) = self.ledger.take() else { return };
        let (sender, pending) = mpsc::channel();
        let ctx = ctx.clone();
        std::thread::spawn(move || {
            let spent = ledger.refresh(&paths::data_dir().join("chats"));
            let _ = sender.send((ledger, spent));
            ctx.request_repaint();
        });
        self.pending = Some(pending);
    }

    fn receive(&mut self) {
        match self.pending.as_ref().map(Receiver::try_recv) {
            Some(Ok((ledger, spent))) => {
                (self.ledger, self.spent) = (Some(ledger), Some(spent));
                (self.pending, self.read_at) = (None, Some(Instant::now()));
                self.sum_up();
            }
            Some(Err(TryRecvError::Disconnected)) => (self.ledger, self.pending) = (Some(Ledger::default()), None),
            _ => {}
        }
    }

    fn sum_up(&mut self) {
        let since = SystemTime::now() - if self.week { WEEK } else { FIVE_HOURS };
        self.breakdown = Breakdown::new(self.spent.as_deref().unwrap_or_default(), since);
    }

    fn contents(&mut self, ui: &mut Ui, meters: &Meters, theme: &Theme, actions: &mut Vec<Action>) {
        ui.spacing_mut().item_spacing = vec2(6.0, 4.0);
        ui.horizontal(|ui| {
            ui.label(RichText::new("Usage").font(bold(16.0)));
            ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                if icon_button(ui, icons::REFRESH, "Check the limits again", theme).clicked() {
                    actions.push(Action::RefreshUsage);
                }
                ui.label(dim(meters.checked(), theme).size(12.0));
            });
        });
        let mut any = false;
        for (kind, name) in [(Kind::Claude, "Claude"), (Kind::Antigravity, "Gemini, through Antigravity")] {
            let (limits, problem) = (meters.limits(kind), meters.problem(kind));
            if limits.is_empty() && problem.is_none() {
                continue;
            }
            any = true;
            ui.add_space(4.0);
            heading(ui, kind, name, theme);
            for limit in limits {
                show_limit(ui, limit, theme.kind(kind), theme);
            }
            if let Some(problem) = problem {
                ui.label(dim(problem, theme));
            }
        }
        if !any {
            ui.label(dim(
                "No plan limits are known yet. They appear once Claude Code or Antigravity is set up.",
                theme,
            ));
        }

        ui.add_space(6.0);
        ui.separator();
        ui.horizontal(|ui| {
            ui.label(RichText::new("Tokens written").font(bold(14.0)))
                .on_hover_text("By Claude Code on this computer, and by Gemini and local models in LLMDesk");
            ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                for (label, week) in [("7 days", true), ("5 hours", false)] {
                    if choose(ui, label, self.week == week, theme) && self.week != week {
                        self.week = week;
                        self.sum_up();
                    }
                }
            });
        });
        if self.spent.is_none() {
            ui.label(dim("Adding them up…", theme));
            return;
        }
        if self.breakdown.total == 0 {
            ui.label(dim("Nothing in this time.", theme));
            return;
        }
        let all = self.breakdown.total;
        ui.label(dim(format!("{} in total", tokens(all)), theme));
        let models =
            self.breakdown.models.iter().map(|(kind, name, n)| (kind_icon(*kind), name, *n, theme.kind(*kind)));
        shares(ui, models, all, theme);
        ui.add_space(6.0);
        let projects = self.breakdown.projects.iter().map(|(name, n)| (icons::FOLDER, name, *n, theme.dim));
        shares(ui, projects, all, theme);
    }
}

fn heading(ui: &mut Ui, kind: Kind, name: &str, theme: &Theme) {
    let (rect, _) = ui.allocate_exact_size(vec2(ui.available_width(), 22.0), Sense::hover());
    let center = rect.center().y;
    symbol(ui.painter(), pos2(rect.left() + 8.0, center), kind_icon(kind), 14.0, theme.kind(kind));
    ui.painter().text(pos2(rect.left() + 24.0, center), Align2::LEFT_CENTER, name, bold(13.5), theme.text);
}

fn show_limit(ui: &mut Ui, limit: &Limit, color: Color32, theme: &Theme) {
    let now = SystemTime::now();
    let used = limit.used_at(now);
    let (rect, _) = ui.allocate_exact_size(vec2(ui.available_width(), 44.0), Sense::hover());
    let painter = ui.painter();
    let (first, third) = (rect.top() + 9.0, rect.top() + 34.0);
    line(painter, pos2(rect.left(), first), &limit.label, 13.0, theme.text, rect.width() - 80.0);
    let at = pos2(rect.right(), first);
    painter.text(at, Align2::RIGHT_CENTER, format!("{used:.0}% used"), FontId::proportional(13.0), theme.text);
    let color = if used >= 90.0 { theme.danger } else { color };
    bar(ui, pos2(rect.left(), rect.top() + 22.0), rect.width(), used / 100.0, color, theme);

    let left = limit.resets.and_then(|at| at.duration_since(now).ok());
    let resets = left.map(|left| format!("Starts over in {}", time::short(left))).unwrap_or_default();
    let end = line(painter, pos2(rect.left(), third), &resets, 12.0, theme.dim, rect.width());
    let warning = match limit.runs_out(now) {
        Some(left) if left.is_zero() => "used up".to_owned(),
        Some(left) => format!("at this pace used up in {}", time::short(left)),
        None => return,
    };
    let room = rect.right() - end - 14.0;
    line(painter, pos2(end + 14.0, third), &warning, 12.0, theme.accent, room);
}

fn bar(ui: &Ui, at: egui::Pos2, width: f32, share: f32, color: Color32, theme: &Theme) {
    let whole = egui::Rect::from_min_size(at - vec2(0.0, 2.5), vec2(width, 5.0));
    ui.painter().rect_filled(whole, 2.5, theme.highlight(1.4));
    if share > 0.0 {
        let filled = whole.with_max_x(whole.left() + (width * share.min(1.0)).max(5.0));
        ui.painter().rect_filled(filled, 2.5, color);
    }
}

/// Names with their part of the whole behind them.
fn shares<'a>(
    ui: &mut Ui,
    list: impl ExactSizeIterator<Item = (&'static str, &'a String, u64, Color32)>,
    all: u64,
    theme: &Theme,
) {
    let count = list.len();
    let mut rest = all;
    ui.spacing_mut().item_spacing.y = 2.0;
    for (which, name, n, color) in list.take(MOST) {
        rest -= n;
        let (rect, response) = ui.allocate_exact_size(vec2(ui.available_width(), 24.0), Sense::hover());
        let share = n as f32 / all as f32;
        let part = rect.with_max_x(rect.left() + (rect.width() * share).max(4.0));
        ui.painter().rect_filled(part, 5.0, color.gamma_multiply(0.20));
        let center = rect.center().y;
        symbol(ui.painter(), pos2(rect.left() + 13.0, center), which, 12.0, color);
        let number = elided(ui.painter(), &tokens(n), 12.5, theme.dim, 60.0);
        let right = rect.right() - 6.0 - number.size().x;
        ui.painter().galley(pos2(right, center - number.size().y / 2.0), number, theme.dim);
        line(ui.painter(), pos2(rect.left() + 27.0, center), name, 13.0, theme.text, right - rect.left() - 36.0);
        response.on_hover_text(format!("{name}: {:.0}%", share * 100.0));
    }
    if count > MOST {
        ui.label(dim(format!("{} more: {}", count - MOST, tokens(rest)), theme).size(12.0));
    }
}
