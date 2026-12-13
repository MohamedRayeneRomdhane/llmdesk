//! Development only: performance probe and scripted interface tests.
//!
//! - `--probe FILE [--tabs N] [--background]` measures start-up, idle cost, latency and throughput.
//!   In the background it stays behind other windows, which makes the latency a little worse.
//! - `--script FILE` plays input from a file. Real mouse and keyboard input is ignored, so a test
//!   neither disturbs nor depends on what else happens on the desktop.
//! - `--crowd N` fills the office with pretend agents, to see and measure it when it is full.

mod probe;
mod script;

use std::sync::atomic::{AtomicBool, Ordering};
use std::time::{Duration, SystemTime};

use egui::{Context, RawInput};
use llmdesk_core::launch::{Kind, Launch};
use llmdesk_core::store::{Node, Space, Workspace};
use llmdesk_office::{Doing, Guest, Team};

use crate::app::App;
use crate::office_page::Visitor;
use crate::pane::Pane;

#[derive(Default)]
pub struct Dev {
    probe: Option<probe::Probe>,
    script: Option<script::Script>,
    background: bool,
    crowd: usize,
    kept_painting: bool,
}

/// Cleared while measuring the cost of doing nothing.
static PAINTING: AtomicBool = AtomicBool::new(true);

impl Dev {
    pub fn from_args(mut workspace: Workspace) -> (Self, Workspace) {
        let mut dev = Self::default();
        let mut tabs = 1;
        let mut args = std::env::args().skip(1);
        while let Some(arg) = args.next() {
            let mut value = || args.next().unwrap_or_else(|| panic!("{arg} needs a value"));
            match arg.as_str() {
                "--tabs" => tabs = value().parse().expect("a number"),
                "--probe" => dev.probe = Some(probe::Probe::new(value().into())),
                "--crowd" => dev.crowd = value().parse().expect("a number"),
                "--background" => dev.background = true,
                "--script" => dev.script = Some(script::Script::load(&value())),
                other => panic!("unknown argument {other}"),
            }
        }
        if dev.probe.is_some() {
            let launch = || Node::Pane(Launch::new(Kind::Cmd, std::env::temp_dir()));
            let tabs = (0..tabs).map(|_| launch()).collect();
            let space = Space { name: "Main".into(), tabs, active: 0 };
            workspace = Workspace::new(vec![space], 0);
        }
        (dev, workspace)
    }

    /// Whether the window opens behind others.
    pub fn in_background(&self) -> bool {
        self.script.is_some() || self.background
    }

    /// They change what they do every few seconds, each at another time.
    pub fn crowd(&self) -> Vec<Visitor> {
        use Doing::*;
        const TITLES: [&str; 5] =
            ["Fix the login", "Write the release notes", "Compare two libraries", "Clean up tests", "Plan the trip"];
        const DOING: [Doing; 9] = [Writing, Running, Writing, Reading, Thinking, Idle, Browsing, Waiting, Thinking];
        let seconds = SystemTime::now().duration_since(SystemTime::UNIX_EPOCH).unwrap_or_default().as_secs() as usize;
        let one = |number: usize| {
            let parent = (number % 4 == 3).then(|| format!("crowd {}", number - 1));
            let kind = [Kind::Claude, Kind::Antigravity, Kind::Ollama][number % 3];
            let team = [Team::Claude, Team::Gemini, Team::Local][number % 3];
            let doing = DOING[(seconds / 8 + number * 5) % DOING.len()];
            let guest = Guest { id: format!("crowd {number}"), parent, team, doing };
            Visitor { guest, title: TITLES[number % TITLES.len()].into(), kind }
        };
        (0..self.crowd).map(one).collect()
    }

    pub fn inject(&mut self, ctx: &Context, input: &mut RawInput) {
        if let Some(script) = &mut self.script {
            script.inject(ctx, input);
        }
    }
}

/// Windows stops asking covered windows to paint, and scripts run while painting.
#[cfg(windows)]
fn keep_painting(window: &impl raw_window_handle::HasWindowHandle, every: Duration) {
    use raw_window_handle::RawWindowHandle;
    use windows_sys::Win32::Graphics::Gdi::InvalidateRect;

    let Ok(RawWindowHandle::Win32(handle)) = window.window_handle().map(|handle| handle.as_raw()) else { return };
    let window = handle.hwnd.get();
    std::thread::spawn(move || {
        loop {
            std::thread::sleep(every);
            if !PAINTING.load(Ordering::Relaxed) {
                continue;
            }
            // SAFETY: harmless for any window handle, even one that no longer exists.
            unsafe { InvalidateRect(window as _, std::ptr::null(), 0) };
        }
    });
}

#[cfg(not(windows))]
fn keep_painting(_window: &impl raw_window_handle::HasWindowHandle, _every: Duration) {}

pub fn after_frame(app: &mut App, ctx: &Context, frame: &eframe::Frame) {
    if app.dev.in_background() && !std::mem::replace(&mut app.dev.kept_painting, true) {
        keep_painting(frame, Duration::from_millis(if app.dev.script.is_some() { 100 } else { 5 }));
    }
    if let Some(mut probe) = app.dev.probe.take() {
        app.start_all_panes(ctx);
        let cpu = frame.info().cpu_usage;
        if let Some(pane) = app.focused_pane().and_then(Pane::terminal) {
            probe.frame(ctx, pane.session(), pane.view.stats(), cpu);
        }
        app.dev.probe = Some(probe);
    }
    if let Some(mut script) = app.dev.script.take() {
        script.after_frame(ctx, frame.info().cpu_usage, || app.visible_text());
        if std::mem::take(&mut script.notify) {
            app.test_notification(ctx);
        }
        app.dev.script = Some(script);
    }
}
