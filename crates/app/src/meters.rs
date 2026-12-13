//! Usage limits of the signed-in plans, refreshed in the background.

use std::path::{Path, PathBuf};
use std::sync::mpsc;
use std::time::{Duration, Instant, SystemTime};

use egui::{Align2, Context, FontId, Popup, Response, Sense, Ui, WidgetInfo, pos2, vec2};
use llmdesk_core::launch::Kind;
use llmdesk_core::usage::{self, Limit, Usage, Warned};

use crate::icons;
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
    asked_by_user: bool,
}

pub struct Meters {
    list: Vec<Meter>,
    /// Numbers came in since the last look for warnings.
    fresh: bool,
    work_dir: PathBuf,
}

impl Meters {
    /// The providers' programs run in `work_dir`, which needs no files.
    pub fn new(work_dir: PathBuf) -> Self {
        let meter = |kind| Meter { kind, usage: None, error: None, pending: None, asked: None, asked_by_user: false };
        Self { list: [Kind::Claude, Kind::Antigravity].map(meter).into(), fresh: false, work_dir }
    }

    /// Collects answers, and asks again when `wanted` and the numbers are old.
    pub fn poll(&mut self, ctx: &Context, wanted: bool) {
        for meter in &mut self.list {
            if let Some(pending) = &meter.pending {
                match pending.try_recv() {
                    Ok(Ok(usage)) => {
                        (meter.usage, meter.error, meter.pending) = (Some(usage), None, None);
                        self.fresh = true;
                    }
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

    /// What the user should hear before a limit is reached.
    pub fn warnings(&mut self, warned: &mut Vec<Warned>) -> Vec<String> {
        if !std::mem::take(&mut self.fresh) {
            return Vec::new();
        }
        let now = SystemTime::now();
        let names = [(Kind::Claude, "Claude"), (Kind::Antigravity, "Gemini")];
        let limits = names.iter().flat_map(|(kind, name)| self.limits(*kind).iter().map(move |limit| (name, limit)));
        limits.filter_map(|(name, limit)| usage::warning(name, limit, warned, now)).collect()
    }

    /// Fresh numbers that a running conversation brought along.
    pub fn report(&mut self, kind: Kind, limits: Vec<Limit>) {
        let Some(meter) = self.list.iter_mut().find(|meter| meter.kind == kind) else { return };
        self.fresh = true;
        for fresh in limits {
            let usage = meter.usage.get_or_insert_with(|| Usage { limits: Vec::new(), at: SystemTime::now() });
            usage.at = SystemTime::now();
            match usage.limits.iter_mut().find(|limit| limit.label == fresh.label) {
                Some(limit) => *limit = fresh,
                None => usage.limits.push(fresh),
            }
        }
    }

    pub fn limits(&self, kind: Kind) -> &[Limit] {
        let meter = self.list.iter().find(|meter| meter.kind == kind);
        meter.and_then(|meter| meter.usage.as_ref()).map_or(&[], |usage| &usage.limits)
    }

    /// When the oldest numbers were read.
    pub fn checked(&self) -> String {
        if self.list.iter().any(|meter| meter.pending.is_some() && meter.asked_by_user) {
            return "Checking now…".into();
        }
        let oldest = self.list.iter().filter_map(|meter| Some(meter.usage.as_ref()?.at)).min();
        match oldest.map(age).as_deref() {
            None => String::new(),
            Some("now") => "Checked just now".into(),
            Some(ago) => format!("Checked {ago} ago"),
        }
    }

    /// Why there are no new numbers.
    pub fn problem(&self, kind: Kind) -> Option<&str> {
        self.list.iter().find(|meter| meter.kind == kind)?.error.as_deref()
    }

    pub fn rail_height(&self) -> f32 {
        self.list.iter().filter(|meter| meter.most_used().is_some()).count().max(1) as f32 * RING
    }

    /// The fullest limit of each plan, all in one button.
    pub fn show_rings(&self, ui: &mut Ui, theme: &Theme) -> Response {
        let size = vec2(ui.available_width(), self.rail_height());
        let (whole, response) = ui.allocate_exact_size(size, Sense::click());
        let painter = ui.painter();
        if response.hovered()
            || response.has_focus()
            || Popup::is_id_open(ui.ctx(), Popup::default_response_id(&response))
        {
            painter.rect_filled(whole.shrink2(vec2(5.0, 0.0)), 9.0, theme.highlight(0.6));
        }
        let mut top = whole.top();
        let mut hint = "Usage".to_owned();
        for meter in &self.list {
            let Some(most) = meter.most_used() else { continue };
            let share = most.used_at(SystemTime::now()) / 100.0;
            let color = if share >= 0.9 { theme.danger } else { theme.kind(meter.kind) };
            let center = pos2(whole.center().x, top + 19.0);
            ring(painter, center, 12.0, share, color, theme);
            symbol(painter, center, kind_icon(meter.kind), 11.0, theme.kind(meter.kind));
            let (at, text) = (pos2(center.x, top + 41.0), format!("{:.0}%", share * 100.0));
            hint += &format!("\n{}: {text} of {}", meter.kind.label(), most.label.to_lowercase());
            painter.text(at, Align2::CENTER_CENTER, text, FontId::proportional(11.0), theme.dim);
            top += RING;
        }
        if top == whole.top() {
            symbol(painter, pos2(whole.center().x, top + 18.0), icons::SPEED, 18.0, theme.dim);
            let at = pos2(whole.center().x, top + 39.0);
            painter.text(at, Align2::CENTER_CENTER, "Usage", FontId::proportional(11.0), theme.dim);
        }
        response.widget_info(|| WidgetInfo::labeled(egui::Role::Button, true, "Usage"));
        response.on_hover_text(hint)
    }
}

const RING: f32 = 50.0;

impl Meter {
    fn most_used(&self) -> Option<&Limit> {
        let (limits, now) = (self.usage.iter().flat_map(|usage| &usage.limits), SystemTime::now());
        limits.max_by(|a, b| a.used_at(now).total_cmp(&b.used_at(now)))
    }

    fn refresh(&mut self, ctx: &Context, work_dir: &Path, forced: bool) {
        if self.pending.is_some() {
            return;
        }
        (self.asked, self.asked_by_user) = (Some(Instant::now()), forced);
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
