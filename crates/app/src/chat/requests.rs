//! Questions the assistant cannot go on without.

use std::collections::HashMap;
use std::sync::Arc;

use egui::{Frame, Key, Label, Margin, Modifiers, RichText, ScrollArea, Stroke, TextEdit, Ui, vec2};
use llmdesk_core::chat::{Answer, Ask, Conversation, PermissionOption, Question, Request, ToolCall, ToolKind};
use llmdesk_rich::{Document, Style, bold, code, icon};

use super::{Env, diff};
use crate::icons;
use crate::widgets::{dim, primary_button};

#[derive(Default)]
pub struct Requests {
    /// What was chosen so far, by question.
    chosen: HashMap<(String, usize), Vec<String>>,
    own: HashMap<(String, usize), String>,
    plan: Document,
}

impl Requests {
    pub fn show(&mut self, ui: &mut Ui, chat: &mut Conversation, env: &Env<'_>) {
        let Some(request) = chat.requests.first().cloned() else { return };
        let theme = env.theme;
        let others = chat.requests.len() - 1;
        let frame = Frame::new()
            .fill(theme.raised)
            .stroke(Stroke::new(1.5, theme.accent.gamma_multiply(0.8)))
            .corner_radius(14)
            .inner_margin(Margin::symmetric(16, 13));
        let answer = frame.show(ui, |ui| {
            ui.set_width(ui.available_width());
            ui.spacing_mut().item_spacing = vec2(8.0, 8.0);
            let answer = match &request.ask {
                Ask::Permission { call, options } => permission(ui, call, options, env),
                Ask::Plan(plan) => self.plan(ui, plan, env),
                Ask::Questions(questions) => self.questions(ui, &request, questions, env),
            };
            if others > 0 {
                ui.label(dim(format!("{others} more after this"), theme));
            }
            answer
        });
        if let Some(answer) = answer.inner {
            self.chosen.retain(|(id, _), _| *id != request.id);
            self.own.retain(|(id, _), _| *id != request.id);
            chat.answer(&request.id, answer);
        }
        ui.add_space(8.0);
    }

    fn plan(&mut self, ui: &mut Ui, plan: &str, env: &Env<'_>) -> Option<Answer> {
        heading(ui, icons::LIST, "The plan is ready", env);
        ScrollArea::vertical().id_salt("plan").max_height(340.0).auto_shrink([false, true]).show(ui, |ui| {
            self.plan.set(plan);
            self.plan.show(ui, Style { palette: env.theme.rich, size: env.text_size });
        });
        let buttons = ui.horizontal(|ui| {
            if primary_button(ui, "Start", env.theme).clicked() {
                return Some(Answer::Plan(true));
            }
            ui.button("Keep planning").clicked().then_some(Answer::Plan(false))
        });
        buttons.inner
    }

    fn questions(&mut self, ui: &mut Ui, request: &Request, questions: &[Question], env: &Env<'_>) -> Option<Answer> {
        let theme = env.theme;
        for (index, question) in questions.iter().enumerate() {
            let key = (request.id.clone(), index);
            heading(ui, icons::CHAT, &question.question, env);
            let chosen = self.chosen.entry(key.clone()).or_default();
            for option in &question.options {
                let on = chosen.contains(&option.label);
                let clicked = if question.multiple {
                    ui.checkbox(&mut on.clone(), &option.label).clicked()
                } else {
                    ui.radio(on, &option.label).clicked()
                };
                if !option.description.is_empty() {
                    ui.horizontal(|ui| {
                        ui.add_space(22.0);
                        ui.add(Label::new(dim(&option.description, theme)).wrap());
                    });
                }
                if clicked {
                    if question.multiple && on {
                        chosen.retain(|label| *label != option.label);
                    } else {
                        if !question.multiple {
                            chosen.clear();
                        }
                        chosen.push(option.label.clone());
                    }
                }
            }
            let own = self.own.entry(key).or_default();
            ui.add(TextEdit::singleline(own).hint_text("Or write your own answer").desired_width(f32::INFINITY));
        }
        let answers = questions.iter().enumerate().map(|(index, question)| {
            let key = (request.id.clone(), index);
            let mut parts = self.chosen.get(&key).cloned().unwrap_or_default();
            parts.extend(self.own.get(&key).map(|own| own.trim().to_owned()).filter(|own| !own.is_empty()));
            (question.question.clone(), parts.join(", "))
        });
        let answers: Vec<(String, String)> = answers.collect();
        let complete = answers.iter().all(|(_, answer)| !answer.is_empty());
        let button = ui.add_enabled_ui(complete, |ui| primary_button(ui, "Answer", theme).clicked());
        button.inner.then_some(Answer::Questions(answers))
    }
}

fn heading(ui: &mut Ui, which: &str, text: &str, env: &Env<'_>) {
    ui.horizontal_top(|ui| {
        ui.label(RichText::new(which).font(icon(15.0)).color(env.theme.accent));
        ui.add(Label::new(RichText::new(text).font(bold(14.5))).wrap());
    });
}

fn permission(ui: &mut Ui, call: &ToolCall, options: &[PermissionOption], env: &Env<'_>) -> Option<Answer> {
    let theme = env.theme;
    let question = match call.kind {
        ToolKind::Run => "Run this command?".to_owned(),
        _ => format!("{}?", call.label()),
    };
    heading(ui, icons::WARNING, &question, env);
    let job = match &call.diff {
        Some(change) => Some(diff::layout(change, 12.5, theme)),
        None if !call.input.is_empty() => Some(code::layout("bash", &call.input, 12.5, theme.rich)),
        None if call.kind == ToolKind::Run => Some(code::layout("bash", &call.detail, 12.5, theme.rich)),
        None => None,
    };
    if let Some(job) = job {
        let frame = Frame::new().fill(theme.rich.well).corner_radius(7).inner_margin(Margin::symmetric(10, 8));
        frame.show(ui, |ui| {
            ui.set_width(ui.available_width());
            ScrollArea::both().id_salt("what").max_height(260.0).auto_shrink([false, true]).show(ui, |ui| {
                ui.add(Label::new(Arc::new(job)).extend());
            });
        });
    }
    let first = |allows: bool, lasting: Option<bool>| {
        let fits = |option: &PermissionOption| {
            option.allows == allows && lasting.is_none_or(|lasting| option.lasting == lasting)
        };
        options.iter().position(fits)
    };
    let keys = [
        (first(true, Some(false)), Key::Y, "Alt+Y"),
        (first(true, Some(true)), Key::A, "Alt+A"),
        (first(false, None), Key::N, "Alt+N"),
    ];
    let buttons = ui.horizontal_wrapped(|ui| {
        let mut answer = None;
        for (index, option) in options.iter().enumerate() {
            let button = if index == 0 { primary_button(ui, &option.label, theme) } else { ui.button(&option.label) };
            let mut chosen = false;
            if let Some((_, key, hint)) = keys.iter().find(|(at, ..)| *at == Some(index)) {
                chosen = env.focused && !env.covered && ui.input_mut(|i| i.consume_key(Modifiers::ALT, *key));
                chosen |= button.on_hover_text(*hint).clicked();
            } else {
                chosen |= button.clicked();
            }
            if chosen {
                answer = Some(Answer::Permission(option.id.clone()));
            }
        }
        answer
    });
    buttons.inner
}
