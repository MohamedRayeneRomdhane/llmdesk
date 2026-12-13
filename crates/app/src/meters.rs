//! Usage limits of the signed-in plans, refreshed in the background.

use std::path::{Path, PathBuf};
use std::sync::mpsc;
use std::time::{Duration, Instant, SystemTime};

use egui::{Align2, Context, FontId, Sense, Ui, pos2, vec2};
use llmdesk_core::launch::Kind;
use llmdesk_core::time;
use llmdesk_core::usage::{self, Limit, Usage};

use crate::library::age;
use crate::theme::Theme;
use crate::widgets::{kind_icon, ring, symbol};

/// Limits move slowly, and each check starts the provider's program for a second or two.
const EVERY: Duration = Duration::from_secs(10 * 60);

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

    /// Fresh numbers that a running conversation brought along.
    pub fn report(&mut self, kind: Kind, limits: Vec<(String, f32, Option<SystemTime>)>) {
        let Some(meter) = self.list.iter_mut().find(|meter| meter.kind == kind) else { return };
        for (label, used, resets) in limits {
            let usage = meter.usage.get_or_insert_with(|| Usage { limits: Vec::new(), at: SystemTime::now() });
            usage.at = SystemTime::now();
            match usage.limits.iter_mut().find(|limit| limit.label == label) {
                Some(limit) => (limit.used, limit.resets) = (used, resets),
                None => usage.limits.push(Limit { label, used, resets }),
            }
        }
    }

    pub fn limits(&self, kind: Kind) -> &[Limit] {
        let meter = self.list.iter().find(|meter| meter.kind == kind);
        meter.and_then(|meter| meter.usage.as_ref()).map_or(&[], |usage| &usage.limits)
    }

    /// When the numbers were read, or why there are none.
    pub fn state(&self, kind: Kind) -> String {
        self.list.iter().find(|meter| meter.kind == kind).map(Meter::state).unwrap_or_default()
    }

    pub fn rail_height(&self) -> f32 {
        self.list.iter().filter(|meter| meter.most_used().is_some()).count() as f32 * RING
    }

    /// The fullest limit of each plan. Returns whether the user asked for fresh numbers.
    pub fn show_rings(&self, ui: &mut Ui, theme: &Theme) -> bool {
        let mut clicked = false;
        for meter in &self.list {
            let Some(most) = meter.most_used() else { continue };
            let (rect, response) = ui.allocate_exact_size(vec2(ui.available_width(), RING), Sense::click());
            let share = used_now(most) / 100.0;
            let color = if share >= 0.9 { theme.danger } else { theme.kind(meter.kind) };
            let center = rect.center() - vec2(0.0, 6.0);
            if response.hovered() {
                ui.painter().rect_filled(rect.shrink2(vec2(5.0, 1.0)), 9.0, theme.highlight(0.6));
            }
            ring(ui.painter(), center, 12.0, share, color, theme);
            symbol(ui.painter(), center, kind_icon(meter.kind), 11.0, theme.kind(meter.kind));
            let at = pos2(center.x, rect.bottom() - 9.0);
            let text = format!("{:.0}%", share * 100.0);
            ui.painter().text(at, Align2::CENTER_CENTER, text, FontId::proportional(11.0), theme.dim);
            let lines = meter.usage.iter().flat_map(|usage| &usage.limits).map(describe);
            let mut hint = format!("{} plan\n", meter.kind.label());
            lines.for_each(|line| hint += &format!("{line}\n"));
            clicked |= response.on_hover_text(hint + &meter.state()).clicked();
        }
        clicked
    }
}

const RING: f32 = 50.0;

/// A limit whose reset has passed since the last check starts over.
pub fn used_now(limit: &Limit) -> f32 {
    if limit.resets.is_some_and(|at| at < SystemTime::now()) { 0.0 } else { limit.used }
}

/// "5 hours: 37% used, starts over in 2h".
pub fn describe(limit: &Limit) -> String {
    let remaining = limit.resets.and_then(|at| at.duration_since(SystemTime::now()).ok());
    let resets = remaining.map(|left| format!(", starts over in {}", time::short(left))).unwrap_or_default();
    format!("{}: {:.0}% used{resets}", limit.label, used_now(limit))
}

impl Meter {
    fn most_used(&self) -> Option<&Limit> {
        let limits = self.usage.iter().flat_map(|usage| &usage.limits);
        limits.max_by(|a, b| used_now(a).total_cmp(&used_now(b)))
    }

    fn state(&self) -> String {
        match (&self.pending, &self.error, &self.usage) {
            (Some(_), ..) => "Checking now…".to_owned(),
            (None, Some(error), _) => format!("{error} Click to try again."),
            (None, None, None) => String::new(),
            (None, None, Some(usage)) => match age(usage.at).as_str() {
                "now" => "Checked just now.".to_owned(),
                ago => format!("Checked {ago} ago. Click to check again."),
            },
        }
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
