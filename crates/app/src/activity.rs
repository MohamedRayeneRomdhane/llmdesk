//! The panel on the right: what one agent and its team are doing.

use std::sync::Arc;

use egui::text::{LayoutJob, TextFormat, TextWrapping};
use egui::{
    Align2, Color32, FontId, Frame, Galley, Label, Margin, Painter, Pos2, Response, RichText, ScrollArea, Sense,
    Stroke, Ui, pos2, vec2,
};
use llmdesk_core::agents::{Agent, Agents, Entry, Status};
use llmdesk_core::launch::Kind;
use llmdesk_core::models::display_name;
use llmdesk_core::{paths, time};
use llmdesk_rich::bold;

use crate::app::{Action, Place};
use crate::library::age;
use crate::sidebar::status_dot;
use crate::theme::Theme;
use crate::widgets::{elided, line, menu_item, menu_width, symbol, tokens};
use crate::{file_icons, icons};

const MARGIN: f32 = 14.0;
const HELPER_ROW: f32 = 32.0;
const STEP_ROW: f32 = 32.0;
/// Enough to follow the team without pushing the feed out of view.
const TEAM_HEIGHT: f32 = 226.0;
/// Where the text begins, beside the symbols.
const TEXT: f32 = MARGIN + 30.0;
/// Lines shown of what somebody wrote.
const LINES: usize = 4;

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
        heading(ui, "Team", &team.len().to_string(), theme);
        let list = ScrollArea::vertical().id_salt("team").max_height(TEAM_HEIGHT).auto_shrink([false, true]);
        list.show_rows(ui, HELPER_ROW, team.len(), |ui, range| {
            for (member, depth) in &team[range] {
                actions.extend(helper_row(ui, member, *depth, theme));
            }
        });
        ui.add_space(8.0);
    }

    heading(ui, "Activity", "", theme);
    if agent.feed.is_empty() {
        note(ui, "Nothing yet.", theme);
        return actions;
    }
    let list = ScrollArea::vertical().id_salt(("feed", &agent.info.id)).auto_shrink([false, false]);
    list.show(ui, |ui| {
        let mut shown = String::new();
        for (at, entry) in &agent.feed {
            // The same time again and again would only be noise.
            let time = age(*at).to_string();
            let is_new = time != shown;
            if feed_row(ui, if is_new { &time } else { "" }, entry, theme) {
                shown = time;
            }
        }
        ui.add_space(12.0);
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
    Frame::new().inner_margin(Margin::symmetric(MARGIN as i8, 12)).show(ui, |ui| {
        ui.spacing_mut().item_spacing = vec2(8.0, 8.0);
        let room = ui.available_width();
        let title = wrapped(ui, &info.title, bold(15.0), theme.text, room, 2);
        let (rect, response) = ui.allocate_exact_size(vec2(room, title.size().y), Sense::hover());
        ui.painter().galley(rect.min, title, theme.text);
        response.on_hover_text(&info.title);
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
        facts.extend(agent.model.as_deref().map(display_name));
        if agent.context_tokens > 0 {
            facts.push(format!("{} tokens", tokens(agent.context_tokens)));
        }
        ui.add(Label::new(small(facts.join(" · "))).wrap());
        let (rect, response) = ui.allocate_exact_size(vec2(ui.available_width(), 18.0), Sense::hover());
        let center = rect.center().y;
        symbol(ui.painter(), pos2(rect.left() + 6.0, center), icons::FOLDER, 12.0, theme.dim);
        let name = paths::short_name(&info.cwd);
        line(ui.painter(), pos2(rect.left() + 20.0, center), &name, 12.0, theme.dim, rect.width() - 20.0);
        response.on_hover_text(info.cwd.display().to_string());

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

fn heading(ui: &mut Ui, text: &str, count: &str, theme: &Theme) {
    let (rect, _) = ui.allocate_exact_size(vec2(ui.available_width(), 38.0), Sense::hover());
    ui.painter().hline(rect.x_range().shrink(MARGIN), rect.top(), Stroke::new(1.0, theme.line));
    let at = pos2(rect.left() + MARGIN, rect.center().y + 1.0);
    let name = ui.painter().text(at, Align2::LEFT_CENTER, text, bold(13.0), theme.text);
    let at = pos2(name.right() + 8.0, at.y);
    ui.painter().text(at, Align2::LEFT_CENTER, count, FontId::proportional(12.0), theme.dim);
}

/// Steps take one line, and what somebody wrote gets a paragraph of its own. Returns whether there
/// was anything to show.
fn feed_row(ui: &mut Ui, time: &str, entry: &Entry, theme: &Theme) -> bool {
    match entry {
        // The message itself is an entry too.
        Entry::Tool { tool, .. } if matches!(tool.as_str(), "SendMessage" | "SubagentHandback") => return false,
        Entry::Tool { tool, detail, failed, .. } => step(ui, time, (tool, detail, *failed), theme),
        Entry::Prompt(text) => words(ui, time, (icons::PERSON, "You", theme.accent), text, theme),
        Entry::Reply(text) => words(ui, time, (icons::CHAT, "Reply", theme.dim), text, theme),
        Entry::Message { to, text } => {
            words(ui, time, (icons::SEND, &format!("To {to}"), theme.accent), text, theme);
        }
    }
    true
}

fn step(ui: &mut Ui, time: &str, (tool, detail, failed): (&str, &str, bool), theme: &Theme) {
    let (rect, response) = ui.allocate_exact_size(vec2(ui.available_width(), STEP_ROW), Sense::hover());
    let (icon, verb, is_file) = describe(tool);
    if !ui.is_rect_visible(rect) {
        return;
    }
    let painter = ui.painter_at(rect);
    let center = rect.center().y;
    let at = pos2(rect.left() + MARGIN + 9.0, center);
    if is_file && detail.contains('.') {
        file_icons::file(&painter, at, detail, 16.0);
    } else {
        symbol(&painter, at, icon, 13.0, if failed { theme.danger } else { theme.dim });
    }
    let end = clock(&painter, pos2(rect.right() - MARGIN, center), time, theme);

    let font = |size| FontId::proportional(size);
    let mut job = LayoutJob { wrap: TextWrapping::truncate_at_width(end - rect.left() - TEXT), ..Default::default() };
    let first = if failed { format!("{verb} failed") } else { verb.clone() };
    job.append(&first, 0.0, TextFormat::simple(font(13.0), if failed { theme.danger } else { theme.dim }));
    job.append(detail, 7.0, TextFormat::simple(font(13.0), theme.text));
    let text = painter.layout_job(job);
    let cut = text.elided;
    painter.galley(pos2(rect.left() + TEXT, center - text.size().y / 2.0), text, theme.text);
    copy_menu(&response, detail, theme);
    if cut {
        response.on_hover_text(format!("{first}\n{detail}"));
    }
}

fn words(ui: &mut Ui, time: &str, (icon, name, color): (&str, &str, Color32), text: &str, theme: &Theme) {
    const NAME: f32 = 20.0;
    let room = ui.available_width() - TEXT - MARGIN;
    let body = wrapped(ui, text, FontId::proportional(13.0), theme.text, room, LINES);
    let height = 8.0 + NAME + 2.0 + body.size().y + 10.0;
    let (rect, response) = ui.allocate_exact_size(vec2(ui.available_width(), height), Sense::hover());
    if !ui.is_rect_visible(rect) {
        return;
    }
    let painter = ui.painter_at(rect);
    let center = rect.top() + 8.0 + NAME / 2.0;
    symbol(&painter, pos2(rect.left() + MARGIN + 9.0, center), icon, 13.0, color);
    let end = clock(&painter, pos2(rect.right() - MARGIN, center), time, theme);
    let left = rect.left() + TEXT;
    line(&painter, pos2(left, center), name, 12.5, color, end - left);
    let cut = body.elided;
    painter.galley(pos2(left, center + NAME / 2.0 + 2.0), body, theme.text);
    copy_menu(&response, text, theme);
    if cut {
        response.on_hover_text(text);
    }
}

/// Returns where the space for other text ends.
fn clock(painter: &Painter, at: Pos2, time: &str, theme: &Theme) -> f32 {
    if time.is_empty() {
        return at.x;
    }
    painter.text(at, Align2::RIGHT_CENTER, time, FontId::proportional(11.5), theme.dim).left() - 10.0
}

fn copy_menu(response: &Response, text: &str, theme: &Theme) {
    response.context_menu(|ui| {
        menu_width(ui);
        if menu_item(ui, icons::COPY, "Copy text", theme) {
            ui.ctx().copy_text(text.to_owned());
        }
    });
}

fn wrapped(ui: &Ui, text: &str, font: FontId, color: Color32, width: f32, rows: usize) -> Arc<Galley> {
    let text = text.trim().to_owned();
    let mut job = LayoutJob::simple(text, font, color, width);
    job.wrap.max_rows = rows;
    ui.painter().layout_job(job)
}

/// Symbol, verb, and whether the detail is the name of a file. Both assistants name their tools
/// for models, not for people.
fn describe(tool: &str) -> (&'static str, String, bool) {
    let (icon, verb, is_file) = match tool {
        "Read" | "view_file" => (icons::DOCUMENT, "Read", true),
        "Edit" | "MultiEdit" | "NotebookEdit" | "replace_file_content" | "multi_replace_file_content" => {
            (icons::EDIT, "Edit", true)
        }
        "Write" | "write_to_file" => (icons::EDIT, "Write", true),
        "Bash" | "PowerShell" | "run_command" => (icons::TERMINAL, "Run", false),
        "Grep" | "Glob" | "ToolSearch" | "grep_search" | "find_by_name" | "codebase_search" => {
            (icons::SEARCH, "Search", false)
        }
        "list_dir" => (icons::FOLDER, "List", false),
        "WebFetch" | "read_url_content" => (icons::GLOBE, "Open", false),
        "WebSearch" | "search_web" => (icons::GLOBE, "Search the web", false),
        "Agent" | "Task" => (icons::ROBOT, "Delegate", false),
        "TodoWrite" | "EnterPlanMode" | "ExitPlanMode" => (icons::LIST, "Plan", false),
        "Skill" => (icons::BOLT, "Use skill", false),
        _ => return (icons::WRENCH, tool.replace('_', " "), false),
    };
    (icon, verb.to_owned(), is_file)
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
    status_dot(&painter, pos2(left + 9.0, center), agent, theme);
    let clock = if agent.is_active() { time::short(agent.elapsed()) } else { age(agent.since) };
    let at = pos2(rect.right() - MARGIN, center);
    let clock = painter.text(at, Align2::RIGHT_CENTER, clock, FontId::proportional(12.0), theme.dim);
    let color = if agent.status == Status::Finished { theme.dim } else { theme.text };
    let title = elided(&painter, &info.title, 13.0, color, clock.left() - left - 42.0);
    painter.galley(pos2(left + 30.0, center - title.size().y / 2.0), title, color);
    let role = info.role.as_deref().unwrap_or(info.kind.label());
    let response = response.on_hover_text(format!("{}\n{role} · {}", info.title, agent.activity()));
    response.clicked().then(|| Action::ShowAgent(info.id.clone()))
}
