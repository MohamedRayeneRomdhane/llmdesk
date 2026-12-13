//! Choosing who answers: provider, model and effort in one menu.

use egui::{
    Align2, Color32, FontId, Popup, PopupCloseBehavior, RectAlign, Response, Role, ScrollArea, Sense, Stroke,
    StrokeKind, Ui, WidgetInfo, pos2, vec2,
};
use llmdesk_core::chat::{Choice, Mode, Provider};
use llmdesk_core::models::Effort;
use llmdesk_rich::bold;

use crate::icons;
use crate::models::{Fit, Models};
use crate::theme::Theme;
use crate::widgets::{bytes, chip, dim, elided, kind_icon, symbol};

/// Menus of the composer open above it, as it usually sits at the bottom.
const ABOVE_RIGHT: [RectAlign; 2] = [RectAlign::BOTTOM_END, RectAlign::TOP_START];
const ABOVE_LEFT: [RectAlign; 2] = [RectAlign::BOTTOM_START, RectAlign::TOP_END];

/// More answers side by side would be too narrow to read.
const MOST_OTHERS: usize = 3;

/// `others` get the same question, where that is possible.
pub fn model_chip(
    ui: &mut Ui,
    choice: &mut Choice,
    mut others: Option<&mut Vec<Choice>>,
    models: &mut Models,
    shortcut: bool,
    theme: &Theme,
) {
    let name = models.name(choice.provider, choice.model.as_deref());
    let label = match choice.effort {
        Some(effort) if !models.efforts(choice.provider, choice.model.as_deref()).is_empty() => {
            format!("{name} · {}", effort.label())
        }
        _ => name,
    };
    let more = others.as_ref().map_or(0, |others| others.len());
    let label = if more > 0 { format!("{label} + {more}") } else { label };
    let kind = choice.provider.kind();
    let button = chip(ui, kind_icon(kind), &label, theme.kind(kind), theme).on_hover_text("Model and effort (Ctrl+M)");
    if shortcut && ui.input_mut(|i| i.consume_key(egui::Modifiers::CTRL, egui::Key::M)) {
        Popup::toggle_id(ui.ctx(), Popup::default_response_id(&button));
    }
    let menu = Popup::menu(&button).align(RectAlign::TOP_END).align_alternatives(&ABOVE_RIGHT);
    menu.close_behavior(PopupCloseBehavior::CloseOnClickOutside).show(|ui| {
        ui.set_width(310.0);
        models.wanted(ui.ctx());
        let height = (ui.ctx().content_rect().height() * 0.5).min(430.0);
        let picked = ScrollArea::vertical()
            .max_height(height)
            .show(ui, |ui| list(ui, choice, others.as_deref_mut(), models, theme));
        let picked = picked.inner;
        details(ui, choice, models, theme);
        if let Some(others) = others {
            ui.separator();
            let text = match others.len() {
                0 => "Ctrl+click asks several at once, side by side.",
                MOST_OTHERS => "Four at once is the most. Ctrl+click takes one out.",
                _ => "All of them get your message. Ctrl+click adds and takes out.",
            };
            ui.label(dim(text, theme).size(12.0));
        }
        if picked {
            ui.close();
        }
    });
}

fn heading(ui: &mut Ui, provider: Provider, theme: &Theme) {
    let (rect, _) = ui.allocate_exact_size(vec2(ui.available_width(), 28.0), Sense::hover());
    let center = rect.center().y + 2.0;
    let kind = provider.kind();
    symbol(ui.painter(), pos2(rect.left() + 14.0, center), kind_icon(kind), 13.0, theme.kind(kind));
    let at = pos2(rect.left() + 30.0, center);
    ui.painter().text(at, Align2::LEFT_CENTER, provider.label(), bold(12.5), theme.dim);
}

fn selected(response: &Response, chosen: bool, name: &str) {
    response.widget_info(|| WidgetInfo::selected(Role::RadioButton, true, chosen, name));
}

fn entry(ui: &mut Ui, name: &str, (note, note_color): (&str, Color32), chosen: bool, theme: &Theme) -> bool {
    let (rect, response) = ui.allocate_exact_size(vec2(ui.available_width(), 28.0), Sense::click());
    if response.hovered() || response.has_focus() || chosen {
        ui.painter().rect_filled(rect, 5.0, theme.highlight(if chosen { 1.2 } else { 0.8 }));
    }
    selected(&response, chosen, name);
    let center = rect.center().y;
    let painter = ui.painter();
    let right = pos2(rect.right() - if chosen { 28.0 } else { 10.0 }, center);
    let note = painter.text(right, Align2::RIGHT_CENTER, note, FontId::proportional(12.0), note_color);
    let title = elided(painter, name, 13.5, theme.text, note.left() - rect.left() - 38.0);
    painter.galley(pos2(rect.left() + 30.0, center - title.size().y / 2.0), title, theme.text);
    if chosen {
        symbol(painter, pos2(rect.right() - 15.0, center), icons::CHECK, 12.0, theme.accent);
    }
    response.clicked()
}

/// Returns whether the user picked one.
fn list(ui: &mut Ui, choice: &mut Choice, others: Option<&mut Vec<Choice>>, models: &Models, theme: &Theme) -> bool {
    ui.spacing_mut().item_spacing.y = 1.0;
    let is =
        |choice: &Choice, provider, model: &String| choice.provider == provider && choice.model.as_ref() == Some(model);
    let also =
        |provider, model: &String| others.as_ref().is_some_and(|all| all.iter().any(|one| is(one, provider, model)));
    let mut picked: Option<(Provider, String)> = None;
    for provider in [Provider::Claude, Provider::Antigravity] {
        heading(ui, provider, theme);
        let list = if provider == Provider::Claude { &models.claude } else { &models.gemini };
        for model in list {
            let chosen = is(choice, provider, &model.id) || also(provider, &model.id);
            if entry(ui, &model.name, ("", theme.dim), chosen, theme) {
                picked = Some((provider, model.id.clone()));
            }
        }
        if provider == Provider::Antigravity && list.is_empty() {
            let text = models.gemini_problem.as_deref().unwrap_or("Asking Antigravity for its models…");
            ui.label(dim(text, theme));
        }
    }
    heading(ui, Provider::Local, theme);
    let mut any = false;
    for model in models.local.iter().filter(|model| model.chat) {
        any = true;
        let chosen = is(choice, Provider::Local, &model.name) || also(Provider::Local, &model.name);
        let (note, color) = match (&model.loaded, models.fit(model.size)) {
            (Some(_), _) => ("Ready".to_owned(), theme.good),
            (None, Fit::Fast) => (bytes(model.size), theme.dim),
            (None, Fit::Slow) => (format!("{}, slow", bytes(model.size)), theme.dim),
            (None, Fit::TooLarge) => (format!("{}, too large", bytes(model.size)), theme.danger),
        };
        if entry(ui, model.name.trim_end_matches(":latest"), (&note, color), chosen, theme) {
            picked = Some((Provider::Local, model.name.clone()));
        }
    }
    if !any {
        let text = match &models.local_problem {
            Some(problem) => problem.as_str(),
            None if models.local_known => "No models yet. Download one on the Models page.",
            None => "Looking for models…",
        };
        ui.label(dim(text, theme));
    }
    let Some((provider, model)) = picked else { return false };
    let efforts = models.efforts(provider, Some(&model));
    if let Some(others) = others {
        if !ui.input(|i| i.modifiers.command) {
            others.clear();
        } else {
            if is(choice, provider, &model) {
                // Another one takes its place, if there is one.
                if !others.is_empty() {
                    *choice = others.remove(0);
                }
            } else if let Some(at) = others.iter().position(|one| is(one, provider, &model)) {
                others.remove(at);
            } else if others.len() < MOST_OTHERS {
                let effort = choice.effort.filter(|effort| efforts.contains(effort));
                let (model, mode) = (Some(model), choice.mode);
                others.push(Choice { provider, model, effort, mode, tools_context: None });
            }
            return false;
        }
    }
    choice.effort = choice.effort.filter(|effort| efforts.contains(effort));
    (choice.provider, choice.model, choice.tools_context) = (provider, Some(model), None);
    true
}

fn details(ui: &mut Ui, choice: &mut Choice, models: &Models, theme: &Theme) {
    let efforts = models.efforts(choice.provider, choice.model.as_deref());
    if !efforts.is_empty() {
        ui.separator();
        ui.label(dim("Thinking effort", theme));
        ui.horizontal_wrapped(|ui| {
            ui.spacing_mut().item_spacing = vec2(4.0, 4.0);
            for effort in std::iter::once(None).chain(efforts.into_iter().map(Some)) {
                let label = effort.map_or("Default", Effort::label);
                if choose(ui, label, choice.effort == effort, theme) {
                    choice.effort = effort;
                }
            }
        });
    }
    let local = models.local.iter().find(|local| Some(&local.name) == choice.model.as_ref());
    if let (Provider::Local, Some(model)) = (choice.provider, local) {
        ui.separator();
        let mut on = choice.tools_context.is_some();
        let context = model.claude_context();
        ui.add_enabled_ui(context.is_some(), |ui| {
            if ui.checkbox(&mut on, "Let it work with files and commands").changed() {
                choice.tools_context = context.filter(|_| on);
            }
        });
        let note = match model.claude_problem() {
            Some(problem) if model.can_prepare() => format!("{problem} You can do that on the Models page."),
            Some(problem) => problem.to_owned(),
            None => "Runs the model inside Claude Code. It starts slower, because it reads long instructions.".into(),
        };
        ui.label(dim(note, theme).size(12.0));
    }
}

/// One of several small options.
pub fn choose(ui: &mut Ui, label: &str, chosen: bool, theme: &Theme) -> bool {
    let galley = elided(ui.painter(), label, 12.5, theme.text, 200.0);
    let (rect, response) = ui.allocate_exact_size(vec2(galley.size().x + 18.0, 25.0), Sense::click());
    let lit = response.hovered() || response.has_focus();
    let strength = match (chosen, lit) {
        (true, _) => 2.0,
        (false, true) => 1.2,
        (false, false) => 0.6,
    };
    ui.painter().rect_filled(rect, 6.0, theme.highlight(strength));
    if chosen {
        ui.painter().rect_stroke(rect, 6.0, Stroke::new(1.0, theme.accent), StrokeKind::Inside);
    }
    ui.painter().galley(rect.center() - galley.size() / 2.0, galley, theme.text);
    selected(&response, chosen, label);
    response.clicked()
}

fn mode_icon(mode: Mode) -> &'static str {
    match mode {
        Mode::Ask => icons::SHIELD,
        Mode::AcceptEdits => icons::EDIT,
        Mode::Auto => icons::BOLT,
        Mode::Plan => icons::LIST,
    }
}

pub fn mode_chip(ui: &mut Ui, choice: &mut Choice, tight: bool, theme: &Theme) {
    let label = if tight { "" } else { choice.mode.label() };
    let button = chip(ui, mode_icon(choice.mode), label, theme.dim, theme).on_hover_text(format!(
        "{}: {}",
        choice.mode.label(),
        choice.mode.explanation()
    ));
    Popup::menu(&button).align(RectAlign::TOP_START).align_alternatives(&ABOVE_LEFT).show(|ui| {
        ui.set_width(350.0);
        ui.spacing_mut().item_spacing.y = 1.0;
        for mode in Mode::ALL {
            let (rect, response) = ui.allocate_exact_size(vec2(ui.available_width(), 44.0), Sense::click());
            let chosen = choice.mode == mode;
            if response.hovered() || response.has_focus() || chosen {
                ui.painter().rect_filled(rect, 5.0, theme.highlight(if chosen { 1.2 } else { 0.8 }));
            }
            selected(&response, chosen, mode.label());
            let (left, top, painter) = (rect.left(), rect.top(), ui.painter());
            symbol(painter, pos2(left + 17.0, rect.center().y), mode_icon(mode), 14.0, theme.dim);
            painter.text(pos2(left + 36.0, top + 14.0), Align2::LEFT_CENTER, mode.label(), bold(13.5), theme.text);
            let font = FontId::proportional(12.0);
            painter.text(pos2(left + 36.0, top + 31.0), Align2::LEFT_CENTER, mode.explanation(), font, theme.dim);
            if response.clicked() {
                choice.mode = mode;
                ui.close();
            }
        }
    });
}
