//! The models of all providers: what is left of each plan, and managing local ones.

use egui::{Align, Color32, Layout, ProgressBar, RichText, TextEdit, Ui, vec2};
use llmdesk_core::chat::Provider;
use llmdesk_core::launch::Kind;
use llmdesk_core::ollama::LocalModel;
use llmdesk_core::time;
use llmdesk_rich::{bold, icon};

use crate::app::Action;
use crate::icons;
use crate::meters::{Meters, describe, used_now};
use crate::models::{Fit, Job, JobKind, Models};
use crate::theme::Theme;
use crate::widgets::{
    bytes, card, dim, icon_button, kind_icon, menu_danger, menu_item, menu_width, page, primary_button, tokens,
};

/// Small enough for most computers, good with tools, and well known.
const SUGGESTIONS: [(&str, &str); 4] = [
    ("qwen3:8b", "5 GB, an all-rounder that can use tools"),
    ("gemma3:4b", "3 GB, quick, understands pictures"),
    ("qwen2.5-coder:7b", "5 GB, made for code"),
    ("llama3.2:3b", "2 GB, quick answers"),
];

#[derive(Default)]
pub struct ModelsPage {
    wanted: String,
}

impl ModelsPage {
    pub fn show(&mut self, ui: &mut Ui, models: &mut Models, meters: &Meters, theme: &Theme) -> Vec<Action> {
        let mut actions = Vec::new();
        models.wanted(ui.ctx());
        let about = "Every conversation can use any of these, and change between them at any time.";
        page(ui, "Models", about, theme, 860.0, |ui| {
            plan(ui, Provider::Claude, models, meters, theme, &mut actions);
            plan(ui, Provider::Antigravity, models, meters, theme, &mut actions);
            self.local(ui, models, theme, &mut actions);
        });
        actions
    }

    fn local(&mut self, ui: &mut Ui, models: &mut Models, theme: &Theme, actions: &mut Vec<Action>) {
        ui.add_space(10.0);
        heading(ui, Kind::Ollama, "On this computer", theme);
        let mut facts = Vec::new();
        // Memory is sold in powers of two.
        let whole = |memory: u64| (memory as f64 / (1u64 << 30) as f64).round();
        facts.extend(models.graphics.map(|memory| format!("{} GB graphics memory", whole(memory))));
        facts.extend(models.memory.map(|memory| format!("{} GB main memory", whole(memory))));
        let hardware =
            if facts.is_empty() { String::new() } else { format!(" This computer has {}.", facts.join(" and ")) };
        ui.label(dim(format!("These run through Ollama, cost nothing and work offline.{hardware}"), theme));
        if let Some(problem) = &models.local_problem {
            card(theme).show(ui, |ui| {
                ui.set_width(ui.available_width());
                ui.label(problem);
                ui.label(dim("Ollama is a free program that runs models on your own computer.", theme));
                ui.hyperlink_to("Get Ollama", "https://ollama.com/download");
            });
            return;
        }
        self.download(ui, models, theme);
        for (id, job) in models.jobs.iter().filter(|(_, job)| matches!(job.kind, JobKind::Download)) {
            progress(ui, *id, job, theme);
        }
        if let Some(problem) = &models.job_problem {
            ui.label(RichText::new(problem).color(theme.danger));
        }
        let mut job = None;
        for model in &models.local {
            local_model(ui, model, models, theme, &mut job, actions);
        }
        if models.local.is_empty() && models.local_known {
            ui.label(dim("No models yet. These are good ones to begin with:", theme));
            for (name, about) in SUGGESTIONS {
                ui.horizontal(|ui| {
                    if ui.button(name).clicked() {
                        job = Some((JobKind::Download, name.to_owned()));
                    }
                    ui.label(dim(about, theme));
                });
            }
        }
        if let Some((kind, model)) = job {
            models.start(ui.ctx(), kind, &model);
        }
    }

    fn download(&mut self, ui: &mut Ui, models: &mut Models, theme: &Theme) {
        ui.horizontal(|ui| {
            let edit = TextEdit::singleline(&mut self.wanted).hint_text("Name of a model, such as qwen3:8b");
            let edit = ui.add(edit.desired_width(300.0).margin(vec2(10.0, 7.0)));
            let enter = edit.lost_focus() && ui.input(|i| i.key_pressed(egui::Key::Enter));
            let name = self.wanted.trim().to_owned();
            let button = ui.add_enabled_ui(!name.is_empty(), |ui| primary_button(ui, "Download", theme).clicked());
            if !name.is_empty() && (button.inner || enter) {
                models.start(ui.ctx(), JobKind::Download, &name);
                self.wanted.clear();
            }
            ui.hyperlink_to("Browse the library", "https://ollama.com/library");
        });
    }
}

fn heading(ui: &mut Ui, kind: Kind, text: &str, theme: &Theme) {
    ui.horizontal(|ui| {
        ui.label(RichText::new(kind_icon(kind)).font(icon(16.0)).color(theme.kind(kind)));
        ui.label(RichText::new(text).font(bold(16.0)));
    });
}

fn plan(ui: &mut Ui, provider: Provider, models: &Models, meters: &Meters, theme: &Theme, actions: &mut Vec<Action>) {
    let kind = provider.kind();
    let (title, list, problem) = match provider {
        Provider::Antigravity => ("Gemini, through Antigravity", &models.gemini, models.gemini_problem.as_deref()),
        _ => ("Claude, through Claude Code", &models.claude, None),
    };
    card(theme).show(ui, |ui| {
        ui.set_width(ui.available_width());
        ui.horizontal(|ui| {
            heading(ui, kind, title, theme);
            ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                if icon_button(ui, icons::REFRESH, "Check the limits again", theme).clicked() {
                    actions.push(Action::RefreshUsage);
                }
                ui.label(dim(meters.state(kind).replace(" Click to check again.", ""), theme));
            });
        });
        let names: Vec<&str> = list.iter().map(|model| model.name.as_str()).collect();
        match problem {
            Some(problem) => ui.label(dim(problem, theme)),
            None if names.is_empty() => ui.label(dim("Asking for the list…", theme)),
            None => ui.label(names.join(", ")),
        };
        for limit in meters.limits(kind) {
            let share = used_now(limit) / 100.0;
            let color = if share >= 0.9 { theme.danger } else { theme.kind(kind) };
            ui.add_space(2.0);
            ui.label(dim(describe(limit), theme));
            bar(ui, share, color, theme);
        }
    });
    ui.add_space(6.0);
}

fn bar(ui: &mut Ui, share: f32, color: Color32, theme: &Theme) {
    let (rect, _) = ui.allocate_exact_size(vec2(ui.available_width(), 6.0), egui::Sense::hover());
    ui.painter().rect_filled(rect, 3.0, theme.highlight(1.2));
    if share > 0.0 {
        let filled = rect.with_max_x(rect.left() + (rect.width() * share.min(1.0)).max(6.0));
        ui.painter().rect_filled(filled, 3.0, color);
    }
}

fn progress(ui: &mut Ui, id: u64, job: &Job, theme: &Theme) {
    card(theme).show(ui, |ui| {
        ui.set_width(ui.available_width());
        ui.horizontal(|ui| {
            ui.label(RichText::new(&job.model).font(bold(14.0)));
            let progress = &job.progress;
            let left = progress.total.saturating_sub(progress.completed);
            let text = if progress.total == 0 {
                progress.status.clone()
            } else if job.speed > 0.0 {
                let seconds = (left as f32 / job.speed) as u64;
                let time = time::short(std::time::Duration::from_secs(seconds));
                format!("{} of {}, {time} left", bytes(progress.completed), bytes(progress.total))
            } else {
                format!("{} of {}", bytes(progress.completed), bytes(progress.total))
            };
            ui.label(dim(text, theme));
            ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                let hint = "Stop. Downloading it again later continues where it stopped.";
                if icon_button(ui, icons::CLOSE, hint, theme).clicked() {
                    job.cancel.cancel();
                }
            });
        });
        let share = job.progress.completed as f32 / job.progress.total.max(1) as f32;
        ui.push_id(id, |ui| ui.add(ProgressBar::new(share).desired_height(6.0).fill(theme.accent)));
    });
}

fn local_model(
    ui: &mut Ui,
    model: &LocalModel,
    models: &Models,
    theme: &Theme,
    job: &mut Option<(JobKind, String)>,
    actions: &mut Vec<Action>,
) {
    let mut start = |kind: JobKind| *job = Some((kind, model.name.clone()));
    let busy = models.busy(&model.name);
    card(theme).show(ui, |ui| {
        ui.set_width(ui.available_width());
        ui.spacing_mut().item_spacing.y = 4.0;
        ui.horizontal(|ui| {
            ui.label(RichText::new(model.name.trim_end_matches(":latest")).font(bold(15.0)));
            let (text, color) = match (&model.loaded, models.fit(model.size)) {
                (Some(loaded), _) if loaded.on_gpu >= loaded.size => ("In graphics memory".to_owned(), theme.good),
                (Some(loaded), _) => {
                    let share = loaded.on_gpu as f64 / loaded.size.max(1) as f64 * 100.0;
                    (format!("Loaded, {share:.0}% in graphics memory"), theme.good)
                }
                (None, Fit::Fast) => ("Fits into graphics memory".to_owned(), theme.dim),
                (None, Fit::Slow) => ("Larger than graphics memory, so it runs slowly".to_owned(), theme.dim),
                (None, Fit::TooLarge) => ("Too large for this computer".to_owned(), theme.danger),
            };
            ui.label(RichText::new(text).size(13.0).color(color));
            ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                let more = icon_button(ui, icons::MORE, "More", theme);
                egui::Popup::menu(&more).show(|ui| {
                    menu_width(ui);
                    if model.chat && menu_item(ui, icons::SPEED, "Measure its speed", theme) {
                        start(JobKind::Measure);
                    }
                    if menu_danger(ui, icons::DELETE, "Delete…", theme) {
                        actions.push(Action::DeleteModel(model.name.clone()));
                    }
                });
                if let Some(job) = busy {
                    let text = match job.kind {
                        JobKind::Load => "Loading…",
                        JobKind::Unload => "Unloading…",
                        JobKind::Measure => "Measuring…",
                        JobKind::Prepare => "Preparing…",
                        JobKind::Delete => "Deleting…",
                        JobKind::Download => "Updating…",
                    };
                    ui.label(dim(text, theme));
                } else if model.loaded.is_some() {
                    if ui.button("Unload").on_hover_text("Frees the memory it uses").clicked() {
                        start(JobKind::Unload);
                    }
                } else if model.chat && ui.button("Load").on_hover_text("Makes the first answer quicker").clicked() {
                    start(JobKind::Load);
                }
                if model.chat && ui.button("Chat").clicked() {
                    actions.push(Action::ChatWith(model.name.clone()));
                }
            });
        });
        let mut facts = vec![bytes(model.size)];
        facts.extend([&model.parameters, &model.quantization].into_iter().filter(|text| !text.is_empty()).cloned());
        facts.push(format!("up to {} tokens of context", tokens(model.max_context.into())));
        if model.tools {
            facts.push("can use tools".into());
        }
        if !model.thinking.is_empty() {
            facts.push("can think first".into());
        }
        if !model.chat {
            facts.push("not made for conversations".into());
        }
        if let Some(speed) = models.speeds.get(&model.name) {
            facts.push(format!("{speed:.0} tokens per second"));
        }
        ui.label(dim(facts.join(" · "), theme));
        if model.can_prepare() && busy.is_none() {
            ui.horizontal(|ui| {
                let context = tokens(model.prepared_context().into());
                let hint = format!(
                    "Creates a second entry with {context} tokens of context. It shares the downloaded data, so it \
                     takes no extra space, but needs more memory while running."
                );
                if ui.button("Prepare for working with files").on_hover_text(hint).clicked() {
                    start(JobKind::Prepare);
                }
            });
        }
    });
    ui.add_space(2.0);
}
