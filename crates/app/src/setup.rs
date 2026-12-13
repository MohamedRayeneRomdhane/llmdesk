//! What a new user sees first: which assistants are ready, and where to get the others.

use std::path::Path;

use egui::{Align, Layout, RichText, Sense, Ui, vec2};
use llmdesk_core::launch::{Kind, Launch};
use llmdesk_rich::bold;

use crate::app::{Action, Page, Place};
use crate::icons;
use crate::theme::Theme;
use crate::widgets::{card, dim, kind_icon, symbol};

struct Assistant {
    kind: Kind,
    name: &'static str,
    about: &'static str,
    /// The maker's own page with the installer.
    page: &'static str,
}

const ASSISTANTS: [Assistant; 3] = [
    Assistant {
        kind: Kind::Claude,
        name: "Claude",
        about: "Through Claude Code, with your own account",
        page: "https://code.claude.com/docs/en/quickstart",
    },
    Assistant {
        kind: Kind::Antigravity,
        name: "Gemini",
        about: "Through the Antigravity CLI, with your own account",
        page: "https://antigravity.google/docs/cli",
    },
    Assistant {
        kind: Kind::Ollama,
        name: "Local models",
        about: "Through Ollama, free and without an account",
        page: "https://ollama.com/download",
    },
];

/// One is enough to begin.
pub fn show(ui: &mut Ui, installed: &[Kind], folder: &Path, theme: &Theme) -> Vec<Action> {
    let mut actions = Vec::new();
    ui.label(dim("Assistants on this computer. One is enough to begin.", theme));
    ui.add_space(6.0);
    card(theme).show(ui, |ui| {
        for (index, assistant) in ASSISTANTS.iter().enumerate() {
            if index > 0 {
                ui.separator();
            }
            let ready = installed.contains(&assistant.kind);
            ui.horizontal(|ui| {
                let (rect, _) = ui.allocate_exact_size(vec2(26.0, 34.0), Sense::hover());
                let color = if ready { theme.kind(assistant.kind) } else { theme.dim };
                symbol(ui.painter(), rect.center(), kind_icon(assistant.kind), 16.0, color);
                ui.vertical(|ui| {
                    ui.spacing_mut().item_spacing.y = 1.0;
                    ui.label(RichText::new(assistant.name).font(bold(14.0)));
                    ui.label(dim(assistant.about, theme).size(12.5));
                });
                ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                    if ready {
                        actions.extend(ready_button(ui, assistant, folder));
                        let (rect, response) = ui.allocate_exact_size(vec2(18.0, 18.0), Sense::hover());
                        symbol(ui.painter(), rect.center(), icons::CHECK, 13.0, theme.good);
                        response.on_hover_text("Installed");
                    } else {
                        ui.hyperlink_to("How to install", assistant.page).on_hover_text(assistant.page);
                    }
                });
            });
        }
    });
    if installed.len() < ASSISTANTS.len() {
        ui.add_space(4.0);
        ui.label(dim("Come back here after installing one. LLMDesk notices it by itself.", theme).size(12.5));
    }
    actions
}

fn ready_button(ui: &mut Ui, assistant: &Assistant, folder: &Path) -> Option<Action> {
    if assistant.kind == Kind::Ollama {
        return ui.button("Choose a model").clicked().then_some(Action::ShowPage(Some(Page::Models)));
    }
    let hint = "Opens its own program in a terminal, where you sign in. LLMDesk does not see your sign-in.";
    let launch = || Action::OpenTerminal(Launch::new(assistant.kind, folder), Place::Tab);
    ui.button("Sign in").on_hover_text(hint).clicked().then(launch)
}
