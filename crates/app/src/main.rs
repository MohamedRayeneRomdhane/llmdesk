#![cfg_attr(not(debug_assertions), windows_subsystem = "windows")]

mod probe;

use std::sync::{Arc, mpsc};

use bureau_term::{Session, SpawnOptions, TerminalView};
use egui::{FontData, FontDefinitions, FontFamily};

/// Set by Claude Code for its own child processes. If Bureau is started from inside a Claude
/// session, passing these on would make new sessions believe they are nested in that one.
const INHERITED_SESSION_MARKERS: [&str; 12] = [
    "CLAUDECODE",
    "CLAUDE_PID",
    "CLAUDE_EFFORT",
    "CLAUDE_CODE_CHILD_NOTES_DIR",
    "CLAUDE_CODE_CHILD_SESSION",
    "CLAUDE_CODE_ENTRYPOINT",
    "CLAUDE_CODE_EXECPATH",
    "CLAUDE_CODE_MESSAGING_SOCKET",
    "CLAUDE_CODE_MESSAGING_TOKEN",
    "CLAUDE_CODE_SESSION_ATTENDED",
    "CLAUDE_CODE_SESSION_ID",
    "CLAUDE_CODE_STARTER_READS_FOLDER_SETTINGS",
];

#[derive(Default)]
struct Args {
    command: Vec<String>,
    tabs: usize,
    probe: Option<std::path::PathBuf>,
    /// Experiment switches for the probe, e.g. `--without fallback,icon`.
    without: String,
}

impl Args {
    /// `bureau [--tabs N] [--probe FILE] [-- program args...]`
    fn parse() -> Self {
        let mut parsed = Self { tabs: 1, ..Self::default() };
        let mut args = std::env::args().skip(1);
        while let Some(arg) = args.next() {
            match arg.as_str() {
                "--tabs" => parsed.tabs = args.next().and_then(|n| n.parse().ok()).unwrap_or(1).max(1),
                "--without" => parsed.without = args.next().unwrap_or_default(),
                "--probe" => parsed.probe = args.next().map(Into::into),
                "--" => parsed.command = args.by_ref().collect(),
                _ => {}
            }
        }
        if parsed.command.is_empty() {
            parsed.command = vec!["powershell.exe".into(), "-NoLogo".into()];
        }
        parsed
    }
}

fn main() -> eframe::Result {
    // SAFETY: no other thread exists yet.
    INHERITED_SESSION_MARKERS.iter().for_each(|name| unsafe { std::env::remove_var(name) });
    let args = Args::parse();
    probe::mark("main_ms");

    let options = eframe::NativeOptions {
        viewport: egui::ViewportBuilder::default().with_inner_size([1200.0, 760.0]).with_title("Bureau"),
        system_font_fallback: !args.without.contains("fallback"),
        ..Default::default()
    };
    eframe::run_native("bureau", options, Box::new(|cc| Ok(Box::new(App::new(cc, args)))))
}

struct Tab {
    session: Option<std::io::Result<Session>>,
    /// Creating a pseudo console takes around 100 ms, so it happens off the UI thread.
    starting: mpsc::Receiver<std::io::Result<Session>>,
    view: TerminalView,
}

impl Tab {
    fn start(ctx: &egui::Context, command: &[String]) -> Self {
        let mut options = SpawnOptions::new(&command[0]);
        options.args = command[1..].to_vec();
        let (tx, starting) = mpsc::channel();
        let ctx = ctx.clone();
        std::thread::spawn(move || {
            let wake = ctx.clone();
            // If the tab was closed meanwhile, the session is dropped here, which ends the child.
            let _ = tx.send(Session::spawn(options, move || wake.request_repaint()));
            ctx.request_repaint();
        });
        Self { session: None, starting, view: TerminalView::new(14.0) }
    }

    fn title(&self, index: usize) -> String {
        match &self.session {
            Some(Ok(session)) => {
                let title = session.title().unwrap_or_else(|| format!("Terminal {}", index + 1));
                if session.has_exited() { format!("{title} (ended)") } else { title }
            }
            Some(Err(_)) => "Failed to start".into(),
            None => "Starting…".into(),
        }
    }
}

struct App {
    tabs: Vec<Tab>,
    active: usize,
    probe: Option<probe::Probe>,
}

impl App {
    fn new(cc: &eframe::CreationContext<'_>, args: Args) -> Self {
        probe::mark("window_and_gl_ready_ms");
        cc.egui_ctx.set_fonts(system_fonts());
        cc.egui_ctx.set_theme(egui::Theme::Dark);
        let tabs = (0..args.tabs).map(|_| Tab::start(&cc.egui_ctx, &args.command)).collect();
        probe::mark("app_created_ms");
        Self { tabs, active: 0, probe: args.probe.map(probe::Probe::new) }
    }
}

impl eframe::App for App {
    fn ui(&mut self, ui: &mut egui::Ui, frame: &mut eframe::Frame) {
        for tab in self.tabs.iter_mut().filter(|tab| tab.session.is_none()) {
            tab.session = tab.starting.try_recv().ok();
        }
        egui::Panel::top("tabs").show(ui, |ui| {
            ui.horizontal(|ui| {
                for (index, tab) in self.tabs.iter().enumerate() {
                    ui.selectable_value(&mut self.active, index, tab.title(index));
                }
            });
        });
        let Tab { session, view, .. } = &mut self.tabs[self.active];
        egui::CentralPanel::default().show(ui, |ui| match session {
            Some(Ok(session)) => {
                let response = view.show(ui, session);
                if ui.memory(|m| m.focused().is_none()) {
                    response.request_focus();
                }
            }
            Some(Err(error)) => {
                ui.label(format!("This terminal could not start: {error}"));
            }
            None => {}
        });
        if let Some(probe) = &mut self.probe {
            let session = session.as_ref().and_then(|s| s.as_ref().ok());
            probe.frame(ui.ctx(), session, view.stats(), frame.info().cpu_usage);
        }
    }
}

/// Uses fonts that ship with Windows, so none are bundled. Missing glyphs fall back on demand.
fn system_fonts() -> FontDefinitions {
    let dir = std::env::var_os("WINDIR").map(std::path::PathBuf::from).unwrap_or_default().join("Fonts");
    let mut fonts = FontDefinitions::empty();
    // Each family uses the first text font found, then the symbol font for agent UI glyphs.
    for (family, text_fonts) in [
        (FontFamily::Proportional, ["segoeui.ttf", "tahoma.ttf"]),
        (FontFamily::Monospace, ["CascadiaMono.ttf", "consola.ttf"]),
    ] {
        let text_font = text_fonts.into_iter().find(|name| dir.join(name).exists());
        for name in text_font.into_iter().chain(["seguisym.ttf"]) {
            if !fonts.font_data.contains_key(name) {
                let Ok(bytes) = std::fs::read(dir.join(name)) else { continue };
                fonts.font_data.insert(name.into(), Arc::new(FontData::from_owned(bytes)));
            }
            fonts.families.entry(family.clone()).or_default().push(name.into());
        }
    }
    fonts
}
