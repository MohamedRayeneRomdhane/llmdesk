//! Settings, and a list of what the keyboard can do.

use egui::{CollapsingHeader, ComboBox, Grid, RichText, Slider, Ui, vec2};
use llmdesk_core::launch::Kind;
use llmdesk_core::store::{Settings, Theme as ThemeChoice};
use llmdesk_core::{paths, releases};
use llmdesk_rich::bold;

use crate::app::Action;
use crate::chat::choose;
use crate::theme::{Motion, Theme};
use crate::widgets::{card, dim, page};

const KEYS: [(&str, &str); 22] = [
    ("Enter", "Send the message"),
    ("Shift+Enter", "Start a new line"),
    ("Esc", "Stop the answer"),
    ("Arrow up", "Bring back your last message"),
    ("/ and @", "Your prompts, commands and files, while writing"),
    ("Alt+Y, Alt+A, Alt+N", "Allow once, always allow, refuse"),
    ("Ctrl+M", "Change the model"),
    ("Ctrl+N", "New conversation"),
    ("Ctrl+K", "Search everything"),
    ("Ctrl+Shift+T", "New terminal"),
    ("Ctrl+W", "Close the file or conversation"),
    ("Ctrl+Shift+W", "The same, and in terminals too"),
    ("Ctrl+Tab", "Next tab"),
    ("Ctrl+1 to Ctrl+9", "Go to a tab"),
    ("Alt+Shift+Plus", "Split to the right"),
    ("Alt+Shift+Minus", "Split downwards"),
    ("Alt+Arrow", "Move between panes"),
    ("Ctrl+Shift+B", "Show or hide the list"),
    ("Ctrl+Shift+O", "Overview"),
    ("Ctrl+Shift+F", "Office"),
    ("Ctrl+Shift+A", "Show what agents are doing"),
    ("Ctrl+Plus, Ctrl+Minus", "Text size"),
];

/// Changes `settings` in place. The caller saves and applies them.
pub fn show(ui: &mut Ui, settings: &mut Settings, motion: Motion, kinds: &[Kind], theme: &Theme) -> Vec<Action> {
    let mut actions = Vec::new();
    page(ui, "Settings", "", theme, 720.0, |ui| {
        group(ui, "Look", theme, |ui| {
            row(ui, "Theme", "", theme, |ui| {
                for (label, choice) in [("Dark", ThemeChoice::Dark), ("Light", ThemeChoice::Light)] {
                    if choose(ui, label, settings.theme == choice, theme) {
                        settings.theme = choice;
                    }
                }
            });
            row(ui, "Text size", "In conversations and terminals", theme, |ui| {
                ui.add(Slider::new(&mut settings.font_size, 10.0..=24.0).step_by(1.0).fixed_decimals(0));
            });
            row(ui, "Animations", "", theme, |ui| {
                let mut on = !motion.reduced;
                if ui.checkbox(&mut on, "Short, soft transitions").changed() {
                    actions.push(Action::ToggleMotion);
                }
            });
        });
        group(ui, "Work", theme, |ui| {
            row(ui, "Notifications", "When LLMDesk is in the background", theme, |ui| {
                ui.checkbox(&mut settings.notifications, "Tell me when someone needs me or is done");
            });
            row(ui, "Plan limits", "At 80%, or when the pace is too high", theme, |ui| {
                ui.checkbox(&mut settings.usage_warnings, "Warn me before a limit is reached");
            });
            row(ui, "Terminal", "Used for new terminals", theme, |ui| {
                ComboBox::from_id_salt("shell").selected_text(settings.default_shell.label()).show_ui(ui, |ui| {
                    for kind in kinds {
                        ui.selectable_value(&mut settings.default_shell, *kind, kind.label());
                    }
                });
            });
        });
        group(ui, "Your data", theme, |ui| {
            let text = "Conversations and settings stay on this computer, in one folder. Claude Code, Antigravity and \
                        Ollama use their own sign-in. LLMDesk never reads it.";
            ui.label(dim(text, theme));
            ui.horizontal(|ui| {
                if ui.button("Open the folder").clicked() {
                    actions.push(Action::OpenPath(paths::data_dir()));
                }
                ui.label(dim(paths::data_dir().display().to_string(), theme));
            });
        });
        group(ui, "Updates", theme, |ui| {
            row(ui, "New versions", "Asks GitHub, which sees your IP address", theme, |ui| {
                if ui.checkbox(&mut settings.check_updates, "Look once a day").changed() && settings.check_updates {
                    actions.push(Action::CheckUpdates);
                }
                if ui.button("Look now").clicked() {
                    actions.push(Action::CheckUpdates);
                }
            });
            if let Some(version) = &settings.newer_version {
                ui.horizontal(|ui| {
                    ui.label(RichText::new(format!("LLMDesk {version} is there.")).color(theme.accent));
                    if ui.button("Open the download page").clicked() {
                        ui.ctx().open_url(egui::OpenUrl::new_tab(releases::page(version)));
                    }
                });
            }
        });
        // Long, and rarely needed.
        CollapsingHeader::new(RichText::new("Keyboard shortcuts").font(bold(15.0))).show(ui, |ui| {
            Grid::new("keys").num_columns(2).spacing(vec2(28.0, 6.0)).show(ui, |ui| {
                for (keys, what) in KEYS {
                    ui.label(RichText::new(keys).font(bold(13.0)));
                    ui.label(dim(what, theme));
                    ui.end_row();
                }
            });
        });
        ui.add_space(12.0);
        ui.label(dim(format!("LLMDesk {}", env!("CARGO_PKG_VERSION")), theme));
    });
    actions
}

fn group(ui: &mut Ui, title: &str, theme: &Theme, add: impl FnOnce(&mut Ui)) {
    ui.label(RichText::new(title).font(bold(15.0)));
    card(theme).show(ui, |ui| {
        ui.set_width(ui.available_width());
        add(ui);
    });
    ui.add_space(12.0);
}

fn row(ui: &mut Ui, name: &str, about: &str, theme: &Theme, add: impl FnOnce(&mut Ui)) {
    ui.horizontal(|ui| {
        ui.set_min_height(32.0);
        ui.allocate_ui(vec2(250.0, 32.0), |ui| {
            ui.set_width(250.0);
            ui.vertical(|ui| {
                ui.spacing_mut().item_spacing.y = 0.0;
                ui.label(name);
                if !about.is_empty() {
                    ui.label(dim(about, theme).size(12.0));
                }
            });
        });
        add(ui);
    });
}
