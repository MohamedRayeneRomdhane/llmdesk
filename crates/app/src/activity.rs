//! The panel on the right: what one agent and its team are doing.

use std::time::SystemTime;

use egui::{Align2, FontId, Frame, Label, Margin, RichText, ScrollArea, Sense, Stroke, Ui, pos2, vec2};
use llmdesk_core::agents::{Agent, Agents, Entry, Status};
use llmdesk_core::launch::Kind;
use llmdesk_core::time;

use crate::app::{Action, Place};
use crate::library::age;
use crate::sidebar::status_dot;
use crate::theme::Theme;
use crate::widgets::{elided, tokens};

const MARGIN: f32 = 14.0;
const HELPER_ROW: f32 = 26.0;
const FEED_ROW: f32 = 38.0;
/// Enough to follow the team without pushing the feed out of view.
const TEAM_HEIGHT: f32 = 220.0;

/// `here` tells whether the agent's session runs in one of LLMDesk's panes.
pub fn show(ui: &mut Ui, agents: &Agents, shown: Option<&Agent>, here: bool, theme: &Theme) -> Vec<Action> {
    let mut actions = Vec::new();
    ui.spacing_mut().item_spacing = vec2(0.0, 0.0);
    let Some(agent) = shown else {
        note(
            ui,
            "Nothing is running in this conversation. Its agents and their steps appear here while they work.",
            theme,
        );
        return actions;
    };
    header(ui, agents, agent, here, theme, &mut actions);

    let mut team = Vec::new();
    collect_team(agents, &agent.info.id, 0, &mut team);
    if !team.is_empty() {
        heading(ui, &format!("Team of {}", team.len()), theme);
        let list = ScrollArea::vertical().id_salt("team").max_height(TEAM_HEIGHT).auto_shrink([false, true]);
        list.show_rows(ui, HELPER_ROW, team.len(), |ui, range| {
            for (member, depth) in &team[range] {
                actions.extend(helper_row(ui, member, *depth, theme));
            }
        });
        ui.add_space(6.0);
    }

    heading(ui, "Activity", theme);
    if agent.feed.is_empty() {
        note(ui, "Nothing yet.", theme);
        return actions;
    }
    let list = ScrollArea::vertical().id_salt(("feed", &agent.info.id)).auto_shrink([false, false]);
    list.show_rows(ui, FEED_ROW, agent.feed.len(), |ui, range| {
        for (at, entry) in agent.feed.range(range) {
            feed_row(ui, *at, entry, theme);
        }
    });
    actions
}

/// Everyone below an agent, each directly after its parent.
fn collect_team<'a>(agents: &'a Agents, id: &'a str, depth: usize, into: &mut Vec<(&'a Agent, usize)>) {
    for child in agents.children(id) {
        into.push((child, depth));
        collect_team(agents, &child.info.id, depth + 1, into);
    }
}

fn note(ui: &mut Ui, text: &str, theme: &Theme) {
    Frame::new().inner_margin(Margin::symmetric(MARGIN as i8, 8)).show(ui, |ui| {
        ui.add(Label::new(RichText::new(text).size(13.0).color(theme.dim)).wrap());
    });
}

fn header(ui: &mut Ui, agents: &Agents, agent: &Agent, here: bool, theme: &Theme, actions: &mut Vec<Action>) {
    let info = &agent.info;
    let small = |text: String| RichText::new(text).size(12.0).color(theme.dim);
    Frame::new().inner_margin(Margin::symmetric(MARGIN as i8, 10)).show(ui, |ui| {
        ui.spacing_mut().item_spacing = vec2(8.0, 4.0);
        ui.add(Label::new(RichText::new(&info.title).size(15.0)).truncate());
        ui.horizontal(|ui| {
            let (dot, _) = ui.allocate_exact_size(vec2(12.0, 16.0), Sense::hover());
            status_dot(ui.painter(), dot.center(), agent, theme);
            let color = if matches!(agent.status, Status::Waiting(_)) { theme.accent } else { theme.text };
            let mut text = agent.activity();
            if agent.status != Status::Finished {
                text += &format!(" · {}", time::short(agent.elapsed()));
            }
            ui.add(Label::new(RichText::new(text).size(13.0).color(color)).truncate());
        });
        let mut facts = vec![info.role.clone().unwrap_or_else(|| info.kind.label().to_owned())];
        facts.extend(agent.model.clone());
        if agent.context_tokens > 0 {
            facts.push(format!("{} tokens in context", tokens(agent.context_tokens)));
        }
        ui.add(Label::new(small(facts.join(" · "))).wrap());
        ui.add(Label::new(small(info.cwd.display().to_string())).truncate());

        if let Some(parent) = info.parent.as_ref().and_then(|id| agents.get(id)) {
            ui.add_space(4.0);
            let button = ui.button(RichText::new("Show the agent that started it").size(13.0));
            if button.on_hover_text(&parent.info.title).clicked() {
                actions.push(Action::ShowAgent(parent.info.id.clone()));
            }
        } else if !here && info.kind == Kind::Claude {
            ui.add_space(4.0);
            let button = ui.button(RichText::new("Open it here").size(13.0));
            let hint = "It runs in another window. Messages you send from here go to a copy.";
            if button.on_hover_text(hint).clicked() {
                actions.push(Action::OpenSession(info.id.clone(), Place::Tab));
            }
        } else if !here {
            ui.label(small("Runs in another window".into()));
        }
    });
}

fn heading(ui: &mut Ui, text: &str, theme: &Theme) {
    let (rect, _) = ui.allocate_exact_size(vec2(ui.available_width(), 30.0), Sense::hover());
    ui.painter().hline(rect.x_range().shrink(MARGIN), rect.top(), Stroke::new(1.0, theme.line));
    let at = pos2(rect.left() + MARGIN, rect.center().y);
    ui.painter().text(at, Align2::LEFT_CENTER, text, FontId::proportional(12.0), theme.dim);
}

fn feed_row(ui: &mut Ui, at: SystemTime, entry: &Entry, theme: &Theme) {
    let (rect, response) = ui.allocate_exact_size(vec2(ui.available_width(), FEED_ROW), Sense::hover());
    let painter = ui.painter_at(rect);
    let (label, text, color) = match entry {
        Entry::Tool { tool, detail, failed: true, .. } => (format!("{tool} failed"), detail, theme.danger),
        Entry::Tool { tool, detail, .. } => (tool.clone(), detail, theme.dim),
        Entry::Prompt(text) => ("You".to_owned(), text, theme.accent),
        Entry::Reply(text) => ("Reply".to_owned(), text, theme.dim),
        Entry::Message { to, text } => (format!("To {to}"), text, theme.accent),
    };
    let (left, right) = (rect.left() + MARGIN, rect.right() - MARGIN);
    let (first, second) = (rect.top() + 10.0, rect.top() + 26.0);
    let time = pos2(right, first);
    let time = painter.text(time, Align2::RIGHT_CENTER, age(at), FontId::proportional(11.0), theme.dim);
    let label = elided(&painter, &label, 12.0, color, time.left() - 8.0 - left);
    painter.galley(pos2(left, first - label.size().y / 2.0), label, color);
    let body = elided(&painter, text, 13.0, theme.text, right - left);
    let cut = body.elided;
    painter.galley(pos2(left, second - body.size().y / 2.0), body, theme.text);
    if cut {
        response.on_hover_text(text);
    }
}

/// One member of the team in a single line.
fn helper_row(ui: &mut Ui, agent: &Agent, depth: usize, theme: &Theme) -> Option<Action> {
    let info = &agent.info;
    let (rect, response) = ui.allocate_exact_size(vec2(ui.available_width(), HELPER_ROW), Sense::click());
    let painter = ui.painter_at(rect);
    if response.hovered() || response.has_focus() {
        painter.rect_filled(rect.shrink2(vec2(6.0, 1.0)), 6.0, theme.highlight(0.8));
    }
    let (left, center) = (rect.left() + MARGIN + depth as f32 * 14.0, rect.center().y);
    status_dot(&painter, pos2(left + 4.0, center), agent, theme);
    let clock = if agent.is_active() { time::short(agent.elapsed()) } else { age(agent.since) };
    let at = pos2(rect.right() - MARGIN, center);
    let clock = painter.text(at, Align2::RIGHT_CENTER, clock, FontId::proportional(12.0), theme.dim);
    let color = if agent.status == Status::Finished { theme.dim } else { theme.text };
    let title = elided(&painter, &info.title, 12.5, color, clock.left() - left - 26.0);
    painter.galley(pos2(left + 18.0, center - title.size().y / 2.0), title, color);
    let role = info.role.as_deref().unwrap_or(info.kind.label());
    let response = response.on_hover_text(format!("{}\n{role} · {}", info.title, agent.activity()));
    response.clicked().then(|| Action::ShowAgent(info.id.clone()))
}
