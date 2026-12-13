//! Development only: performance probe and scripted interface tests.
//!
//! - `--probe FILE [--tabs N]` measures start-up, idle cost, latency and throughput.
//! - `--script FILE` plays input from a file. Real mouse and keyboard input is ignored, so a test
//!   neither disturbs nor depends on what else happens on the desktop.

mod probe;
mod script;

use egui::{Context, RawInput};
use llmdesk_core::launch::{Kind, Launch};
use llmdesk_core::store::{Node, Workspace};

use crate::app::App;

#[derive(Default)]
pub struct Dev {
    probe: Option<probe::Probe>,
    script: Option<script::Script>,
}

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
                "--script" => dev.script = Some(script::Script::load(&value())),
                other => panic!("unknown argument {other}"),
            }
        }
        if dev.probe.is_some() {
            let launch = || Node::Pane(Launch::new(Kind::Cmd, std::env::temp_dir()));
            workspace = Workspace { tabs: (0..tabs).map(|_| launch()).collect(), ..Workspace::default() };
        }
        (dev, workspace)
    }

    pub fn is_scripted(&self) -> bool {
        self.script.is_some()
    }

    pub fn inject(&mut self, ctx: &Context, input: &mut RawInput) {
        if let Some(script) = &mut self.script {
            script.inject(ctx, input);
        }
    }
}

pub fn after_frame(app: &mut App, ctx: &Context, frame: &eframe::Frame) {
    if let Some(mut probe) = app.dev.probe.take() {
        app.start_all_panes(ctx);
        let cpu = frame.info().cpu_usage;
        if let Some(pane) = app.focused_pane() {
            probe.frame(ctx, pane.session(), pane.view.stats(), cpu);
        }
        app.dev.probe = Some(probe);
    }
    if let Some(mut script) = app.dev.script.take() {
        script.after_frame(ctx, || app.visible_text());
        app.dev.script = Some(script);
    }
}
