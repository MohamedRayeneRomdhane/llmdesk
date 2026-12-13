#![cfg_attr(not(debug_assertions), windows_subsystem = "windows")]

mod activity;
mod app;
mod board;
mod chat;
mod chats;
mod command;
#[cfg(feature = "dev-tools")]
mod dev;
mod file_icons;
mod file_view;
mod icons;
mod layout;
mod library;
mod menus;
mod meters;
mod models;
mod models_page;
mod notify;
mod office_page;
mod own_tools;
mod pane;
mod rail;
mod settings_page;
mod setup;
mod sidebar;
mod status;
mod tabs;
mod theme;
mod tools_page;
mod tree;
mod usage_box;
mod widgets;
mod window;

use llmdesk_core::paths;
use llmdesk_core::store::Store;

/// Set by Claude Code for its own child processes. If LLMDesk is started from inside a Claude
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

fn main() -> eframe::Result {
    // SAFETY: no other thread exists yet.
    INHERITED_SESSION_MARKERS.iter().for_each(|name| unsafe { std::env::remove_var(name) });

    let store = Store::open(paths::data_dir());
    let settings = store.settings();
    let workspace = store.workspace();
    #[cfg(feature = "dev-tools")]
    let (dev, workspace) = dev::Dev::from_args(workspace);

    let (width, height) = workspace.window.unwrap_or((1280.0, 800.0));
    let viewport = egui::ViewportBuilder::default()
        .with_title("LLMDesk")
        .with_icon(window::icon())
        .with_inner_size([width.max(480.0), height.max(320.0)])
        .with_min_inner_size([480.0, 320.0])
        .with_maximized(workspace.maximized);
    #[cfg(feature = "dev-tools")]
    let viewport = viewport.with_active(!dev.in_background());

    let options = eframe::NativeOptions { viewport, ..Default::default() };
    eframe::run_native(
        "llmdesk",
        options,
        Box::new(move |cc| {
            #[allow(unused_mut)]
            let mut app = app::App::new(cc, store, settings, workspace);
            #[cfg(feature = "dev-tools")]
            {
                app.dev = dev;
            }
            Ok(Box::new(app))
        }),
    )
}
