//! Usage limits of the signed-in plans, refreshed in the background.

use std::path::{Path, PathBuf};
use std::sync::mpsc;
use std::time::{Duration, Instant, SystemTime};

use egui::{Align2, Context, FontId, Rect, Sense, Stroke, Ui, pos2, vec2};
use llmdesk_core::launch::Kind;
use llmdesk_core::time;
use llmdesk_core::usage::{self, Usage};

use crate::command::elided;
use crate::library::age;
use crate::theme::{Motion, Theme};

/// Limits move slowly, and each check starts the provider's program for a second or two.
const EVERY: Duration = Duration::from_secs(10 * 60);
const ROW: f32 = 34.0;

struct Meter {
    kind: Kind,
    usage: Option<Usage>,
    error: Option<String>,
    pending: Option<mpsc::Receiver<Result<Usage, String>>>,
    asked: Option<Instant>,
}

pub struct Meters {
    list: Vec<Meter>,
    work_dir: PathBuf,
}

impl Meters {
    /// The providers' programs run in `work_dir`, which needs no files.
    pub fn new(work_dir: PathBuf) -> Self {
        let meter = |kind| Meter { kind, usage: None, error: None, pending: None, asked: None };
        Self { list: [Kind::Claude, Kind::Antigravity].map(meter).into(), work_dir }
    }

    /// Collects answers, and asks again when `wanted` and the numbers are old.
    pub fn poll(&mut self, ctx: &Context, wanted: bool) {
        for meter in &mut self.list {
            if let Some(pending) = &meter.pending {
                match pending.try_recv() {
                    Ok(Ok(usage)) => (meter.usage, meter.error, meter.pending) = (Some(usage), None, None),
                    Ok(Err(error)) => (meter.error, meter.pending) = (Some(error), None),
                    Err(mpsc::TryRecvError::Empty) => {}
                    Err(mpsc::TryRecvError::Disconnected) => meter.pending = None,
                }
            }
            // After a failure only a click tries again.
            let due = meter.asked.is_none_or(|asked| asked.elapsed() > EVERY) && meter.error.is_none();
            if wanted && due {
                meter.refresh(ctx, &self.work_dir, false);
            }
        }
    }

    pub fn refresh(&mut self, ctx: &Context) {
        self.list.iter_mut().for_each(|meter| meter.refresh(ctx, &self.work_dir, true));
    }

    /// Height to reserve at the bottom of the sidebar.
    pub fn height(&self) -> f32 {
        let rows: usize = self.list.iter().flat_map(|meter| &meter.usage).map(|usage| usage.limits.len()).sum();
        if rows == 0 { 0.0 } else { rows as f32 * ROW + 14.0 }
    }

    /// Returns whether the user asked for fresh numbers.
    pub fn show(&self, ui: &mut Ui, theme: &Theme, motion: Motion) -> bool {
        let area = ui.available_rect_before_wrap();
        ui.painter().hline(area.x_range().shrink(14.0), area.top(), Stroke::new(1.0, theme.line));
        ui.add_space(8.0);
        let mut clicked = false;
        for meter in &self.list {
            for limit in meter.usage.iter().flat_map(|usage| &usage.limits) {
                clicked |= meter.row(ui, limit, theme, motion);
            }
        }
        clicked
    }
}

impl Meter {
    fn row(&self, ui: &mut Ui, limit: &usage::Limit, theme: &Theme, motion: Motion) -> bool {
        let (rect, response) = ui.allocate_exact_size(vec2(ui.available_width(), ROW), Sense::click());
        let painter = ui.painter_at(rect);
        let hover = motion.toggle(ui.ctx(), response.id, response.hovered());
        painter.rect_filled(rect.shrink2(vec2(6.0, 1.0)), 6.0, theme.highlight(hover * 0.6));

        let (left, right, line) = (rect.left() + 14.0, rect.right() - 14.0, rect.top() + 11.0);
        let remaining = limit.resets.and_then(|at| at.duration_since(SystemTime::now()).ok());
        // A limit whose reset has passed since the last check starts over.
        let used = if limit.resets.is_some() && remaining.is_none() { 0.0 } else { limit.used };
        let nearly_gone = used >= 90.0;
        let value = painter.text(
            pos2(right, line),
            Align2::RIGHT_CENTER,
            format!("{used:.0}%"),
            FontId::proportional(12.0),
            if nearly_gone { theme.danger } else { theme.text },
        );
        let label = elided(&painter, &limit.label, 12.0, theme.dim, value.left() - 8.0 - left);
        painter.galley(pos2(left, line - label.size().y / 2.0), label, theme.dim);

        let track = Rect::from_min_max(pos2(left, rect.bottom() - 11.0), pos2(right, rect.bottom() - 7.0));
        painter.rect_filled(track, 2.0, theme.highlight(1.2));
        let filled = motion.slide(ui.ctx(), response.id.with("fill"), used / 100.0);
        if filled > 0.0 {
            let end = track.left() + (track.width() * filled).max(4.0);
            let color = if nearly_gone { theme.danger } else { theme.kind(self.kind) };
            painter.rect_filled(track.with_max_x(end), 2.0, color);
        }

        let resets = remaining.map(|time| format!("Starts over in {}. ", time::short(time))).unwrap_or_default();
        let checked = match (&self.pending, &self.error, &self.usage) {
            (Some(_), ..) => "Checking now…".to_owned(),
            (None, Some(error), _) => format!("{error} Click to try again."),
            (None, None, usage) => match usage.as_ref().map(|usage| age(usage.at)).as_deref() {
                None | Some("now") => "Checked just now.".to_owned(),
                Some(ago) => format!("Checked {ago} ago. Click to check again."),
            },
        };
        response.on_hover_text(resets + &checked).clicked()
    }

    fn refresh(&mut self, ctx: &Context, work_dir: &Path, forced: bool) {
        if self.pending.is_some() {
            return;
        }
        self.asked = Some(Instant::now());
        let (kind, work_dir, ctx) = (self.kind, work_dir.to_owned(), ctx.clone());
        let (tx, pending) = mpsc::channel();
        std::thread::spawn(move || {
            if !usage::available(kind) {
                return;
            }
            let known =
                usage::cached(kind).filter(|known| !forced && known.at.elapsed().unwrap_or_default() < EVERY).map(Ok);
            let answer = known.unwrap_or_else(|| {
                std::fs::create_dir_all(&work_dir).map_err(|error| error.to_string())?;
                usage::refresh(kind, &work_dir)
            });
            let _ = tx.send(answer);
            ctx.request_repaint();
        });
        self.pending = Some(pending);
    }
}
