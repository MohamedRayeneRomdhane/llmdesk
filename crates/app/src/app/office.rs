//! Who is in the office, and what happens when the user moves them around.

use std::time::SystemTime;

use egui::Ui;
use llmdesk_core::agents::{Agent, Entry, Status};
use llmdesk_core::chat::{Conversation, Item, Outcome, State, ToolKind, kind_of};
use llmdesk_core::launch::Kind;
use llmdesk_core::{paths, time};
use llmdesk_office::{Doing, Guest, Team};

use super::{Action, App, Dialog, Pane, Place};
use crate::office_page::{Details, Talk, Visitor};

impl App {
    pub(super) fn office(&mut self, ui: &mut Ui) -> Vec<Action> {
        let visitors = self.visitors();
        let talks = self.talks();
        let mut page = std::mem::take(&mut self.office_page);
        let mut saved = self.settings.office.clone();
        let look = (self.theme, self.motion);
        let actions = page.show(ui, (&visitors, talks), &|id| self.details(id), &mut saved, look, self.places());
        self.office_page = page;
        if saved != self.settings.office {
            self.change_settings(|s| s.office = saved);
        }
        actions
    }

    /// Conversations with something in them, sessions elsewhere, and all helpers at work.
    fn visitors(&self) -> Vec<Visitor> {
        let chats = self.chats.open().filter(|chat| !chat.items.is_empty()).map(|chat| {
            let kind = chat.meta.choice.provider.kind();
            let guest =
                Guest { id: chat.meta.id.clone(), parent: None, team: team(kind), doing: conversation_doing(chat) };
            Visitor { guest, title: self.title_of(&chat.meta.id), kind }
        });
        let mut visitors: Vec<Visitor> = chats.collect();
        // A tab from last time is only read once someone looks at it.
        for meta in self.chats.metas.iter().filter(|meta| self.chats.get(&meta.id).is_none()) {
            if self.pane_of(&meta.id).is_some() {
                let kind = meta.choice.provider.kind();
                let guest = Guest { id: meta.id.clone(), parent: None, team: team(kind), doing: Doing::Idle };
                visitors.push(Visitor { guest, title: self.title_of(&meta.id), kind });
            }
        }
        for agent in self.agents.all() {
            let (id, kind) = (self.person_of(&agent.info.id), agent.info.kind);
            let helper = agent.info.parent.is_some();
            let known = !helper && id != agent.info.id;
            if known || (helper && !agent.is_active()) {
                continue;
            }
            let parent = agent.info.parent.as_deref().map(|parent| self.person_of(parent).to_owned());
            let guest = Guest { id: id.to_owned(), parent, team: team(kind), doing: agent_doing(agent) };
            let title = if helper { agent.info.title.clone() } else { self.title_of(id) };
            visitors.push(Visitor { guest, title, kind });
        }
        #[cfg(feature = "dev-tools")]
        visitors.extend(self.dev.crowd());
        visitors
    }

    /// A conversation and the session behind it are one person.
    fn person_of<'a>(&'a self, agent: &'a str) -> &'a str {
        let here = |chat: &&str| self.chats.get(chat).is_some() || self.pane_of(chat).is_some();
        self.chats.of_session(agent).filter(here).unwrap_or(agent)
    }

    fn details(&self, id: &str) -> Details {
        let statuses = self.statuses();
        let (chat, agent) = (self.chats.get(id), statuses.agent(id));
        let meta = chat.map(|chat| &chat.meta).or_else(|| self.chats.metas.iter().find(|meta| meta.id == id));
        let cwd = meta.map(|meta| &meta.cwd).or(agent.map(|agent| &agent.info.cwd));
        let model = meta.map(|meta| meta.choice.model_name()).or_else(|| agent?.model.clone());
        let busy = chat.is_some_and(|chat| chat.state() != State::Idle) || agent.is_some_and(Agent::is_active);
        Details {
            project: cwd.map(|cwd| paths::short_name(cwd)).unwrap_or_default(),
            model: model.unwrap_or_default(),
            activity: statuses.activity(id),
            elapsed: if busy { time::short(statuses.elapsed(id)) } else { String::new() },
            context: agent.map_or(0, |agent| agent.context_tokens),
        }
    }

    /// What agents told each other since the office last looked.
    fn talks(&mut self) -> Vec<Talk> {
        let since = self.heard_until;
        let newest = self.agents.all().filter_map(|agent| agent.feed.front()).map(|(at, _)| *at).max();
        self.heard_until = newest.unwrap_or(since).max(since);
        if self.office_page.was_away() {
            // Too late to show it. It is in the feed of the agent.
            return Vec::new();
        }
        let mut talks = Vec::new();
        for agent in self.agents.all() {
            for (_, entry) in agent.feed.iter().take_while(|(at, _)| *at > since) {
                // Helpers report to their parent when they are done anyway.
                if let Entry::Message { to, text } = entry
                    && to != "parent"
                    && let Some(other) = self.find_by_name(agent, to)
                {
                    let (from, to) = (self.person_of(&agent.info.id).to_owned(), self.person_of(other).to_owned());
                    talks.push(Talk { from, to, text: text.clone() });
                }
            }
        }
        talks
    }

    /// Agents address each other by name, by id, or by what they are.
    fn find_by_name<'a>(&'a self, from: &'a Agent, name: &str) -> Option<&'a str> {
        let session = root(&from.info.id);
        if ["main", "team-lead"].contains(&name) {
            return Some(from.info.parent.as_deref().unwrap_or(session));
        }
        let team = || self.agents.all().filter(|agent| root(&agent.info.id) == session);
        let id = |agent: &&Agent| agent.info.id.rsplit('/').next().is_some_and(|id| id.ends_with(name));
        let called = |agent: &&Agent| agent.info.title == name || agent.info.role.as_deref() == Some(name);
        let found = team().find(id).or_else(|| team().find(called)).or_else(|| self.agents.sessions().find(called));
        found.map(|agent| agent.info.id.as_str())
    }

    /// Prepares a message. The user reads it, changes it and sends it.
    pub(super) fn hand_over(&mut self, from: &str, to: &str) {
        if self.chats.get(to).is_none() && !self.chats.metas.iter().any(|meta| meta.id == to) {
            return self.notify("Work can only be handed to a conversation in LLMDesk.".into());
        }
        let reply = |(_, entry): &(SystemTime, Entry)| match entry {
            Entry::Reply(text) => Some(text.clone()),
            _ => None,
        };
        let last = self.chats.get(from).and_then(last_reply);
        let last = last.or_else(|| self.statuses().agent(from)?.feed.iter().find_map(reply));
        let result = last.map(|text| format!("\n\nThe last result there:\n\n{text}")).unwrap_or_default();
        let text = format!(
            "Please continue the work from “{}” in {}.{result}",
            self.title_of(from),
            self.details(from).project
        );
        self.open_session(to, Place::Tab);
        if let Some(chat) = self.focused_pane().and_then(Pane::chat) {
            chat.view.write(text);
        }
    }

    pub(super) fn ask_to_send_home(&mut self, id: String) {
        if self.chats.get(&id).is_none() && self.pane_of(&id).is_none() {
            let helper = self.agents.get(&id).is_some_and(|agent| agent.info.parent.is_some());
            let reason = if helper { "Helpers stop together with their agent." } else { "It runs in another window." };
            return self.notify(reason.into());
        }
        self.dialog = Some(Dialog {
            title: format!("Stop “{}”?", self.title_of(&id)),
            body:
                "This stops the work in progress and closes the tab. The conversation stays in your list, and you can \
                   continue it at any time."
                    .into(),
            confirm: "Stop",
            danger: true,
            action: Action::SendHomeNow(id),
        });
    }

    pub(super) fn send_home(&mut self, id: &str) {
        self.chats.stop(id);
        if let Some(pane) = self.pane_of(id) {
            self.close_pane(pane);
        }
    }
}

/// The session an agent belongs to.
pub(super) fn root(id: &str) -> &str {
    id.split('/').next().unwrap_or(id)
}

fn team(kind: Kind) -> Team {
    match kind {
        Kind::Antigravity => Team::Gemini,
        Kind::Ollama => Team::Local,
        _ => Team::Claude,
    }
}

fn last_reply(chat: &Conversation) -> Option<String> {
    chat.items.iter().rev().find_map(|item| match item {
        Item::Reply { text, .. } => Some(text.clone()),
        _ => None,
    })
}

fn tool_doing(kind: ToolKind) -> Doing {
    match kind {
        ToolKind::Run => Doing::Running,
        ToolKind::Read | ToolKind::Search => Doing::Reading,
        ToolKind::Web => Doing::Browsing,
        ToolKind::Agent | ToolKind::Plan => Doing::Thinking,
        ToolKind::Edit | ToolKind::Other => Doing::Writing,
    }
}

fn conversation_doing(chat: &Conversation) -> Doing {
    let steps = || chat.items.iter().rev().take_while(|item| !matches!(item, Item::User { .. }));
    match chat.state() {
        State::Waiting => Doing::Waiting,
        State::Working => {
            let running = steps().find_map(|item| match item {
                // Steps of helpers are listed here too, but the helpers are in the office themselves.
                Item::Tool(call) if call.outcome == Outcome::Running && call.parent.is_none() => {
                    Some(tool_doing(call.kind))
                }
                _ => None,
            });
            let writing = matches!(chat.items.last(), Some(Item::Reply { .. }));
            running.unwrap_or(if writing { Doing::Writing } else { Doing::Thinking })
        }
        // How the last answer ended.
        State::Idle => match steps().find(|item| !matches!(item, Item::Done { .. })) {
            Some(Item::Notice { text, error: true }) if text.to_lowercase().contains("limit") => Doing::Asleep,
            Some(Item::Notice { error: true, .. }) => Doing::Failed,
            _ => Doing::Idle,
        },
    }
}

fn agent_doing(agent: &Agent) -> Doing {
    match (&agent.status, agent.tool()) {
        (Status::Waiting(_), _) => Doing::Waiting,
        (Status::Working, Some((tool, ..))) => tool_doing(kind_of(tool)),
        (Status::Working, None) => Doing::Thinking,
        (Status::Idle | Status::Finished, _) => Doing::Idle,
    }
}

#[cfg(test)]
mod tests {
    use std::time::Duration;

    use llmdesk_core::agents::{Agents, Event, Info};

    use super::*;

    /// What a session really reported, and what one sees of it in the office.
    #[test]
    fn a_recorded_session_looks_like_what_happened() {
        let id = || "s".to_owned();
        let at = SystemTime::UNIX_EPOCH + Duration::from_secs(1000);
        let status = |status| Event::Status { id: id(), status, at };
        let start = |call: &str, tool: &str| Event::ToolStarted {
            id: id(),
            call: call.into(),
            tool: tool.into(),
            detail: String::new(),
            at,
        };
        let end = |call: &str| Event::ToolEnded { id: id(), call: call.into(), failed: false };
        let info = Info {
            id: id(),
            parent: None,
            kind: Kind::Claude,
            title: "Test".into(),
            role: None,
            cwd: "C:/".into(),
            started: at,
        };
        let record = [
            (Event::Seen(info), Doing::Idle),
            (status(Status::Working), Doing::Thinking),
            (start("1", "Grep"), Doing::Reading),
            (end("1"), Doing::Thinking),
            (start("2", "Bash"), Doing::Running),
            (start("3", "WebFetch"), Doing::Browsing),
            (end("3"), Doing::Running),
            (status(Status::Waiting(None)), Doing::Waiting),
            (status(Status::Working), Doing::Running),
            (end("2"), Doing::Thinking),
            (start("4", "Edit"), Doing::Writing),
            (status(Status::Idle), Doing::Idle),
        ];
        let mut agents = Agents::default();
        for (number, (event, doing)) in record.into_iter().enumerate() {
            agents.apply(event);
            assert_eq!(agent_doing(agents.get("s").unwrap()), doing, "step {number}");
        }
    }
}
