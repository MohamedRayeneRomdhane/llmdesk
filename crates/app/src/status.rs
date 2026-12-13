//! What every conversation and session is doing, in one place for all lists.

use std::time::Duration;

use egui::{Painter, Pos2, Stroke, vec2};
use llmdesk_core::agents::{Agent, Agents, Status};
use llmdesk_core::chat::State;
use llmdesk_core::launch::Kind;

use crate::chats::Chats;
use crate::theme::Theme;
use crate::widgets::{kind_icon, symbol};

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Badge {
    None,
    /// Open in another window or a terminal, doing nothing.
    Open,
    Working,
    /// Needs the user.
    Waiting,
    /// Finished while the user looked elsewhere.
    Ready,
}

#[derive(Clone, Copy)]
pub struct Statuses<'a> {
    pub chats: &'a Chats,
    pub agents: &'a Agents,
}

impl<'a> Statuses<'a> {
    pub fn badge(&self, id: &str) -> Badge {
        let chat = self.chats.get(id).map(|chat| chat.state()).filter(|state| *state != State::Idle);
        match (chat, self.agents.get(id).map(|agent| &agent.status)) {
            (Some(State::Waiting), _) | (None, Some(Status::Waiting(_))) => Badge::Waiting,
            (Some(_), _) | (None, Some(Status::Working)) => Badge::Working,
            _ if self.chats.attention.contains(id) => Badge::Ready,
            (None, Some(Status::Idle)) => Badge::Open,
            _ => Badge::None,
        }
    }

    /// The running agent behind a conversation or session.
    pub fn agent(&self, id: &str) -> Option<&'a Agent> {
        let linked = || self.chats.get(id)?.sessions().find_map(|session| self.agents.get(session));
        self.agents.get(id).or_else(linked)
    }

    /// How long the current step or status has lasted.
    pub fn elapsed(&self, id: &str) -> Duration {
        match self.chats.get(id).filter(|chat| chat.state() != State::Idle) {
            Some(chat) => chat.elapsed(),
            None => self.agents.get(id).map(Agent::elapsed).unwrap_or_default(),
        }
    }

    pub fn activity(&self, id: &str) -> String {
        match self.chats.get(id) {
            Some(chat) => chat.activity(),
            None => self.agents.get(id).map(Agent::activity).unwrap_or_default(),
        }
    }

    /// Subagents at work.
    pub fn helpers(&self, id: &str) -> usize {
        fn count(agents: &Agents, id: &str) -> usize {
            agents.children(id).map(|child| usize::from(child.is_active()) + count(agents, &child.info.id)).sum()
        }
        self.agent(id).map_or(0, |agent| count(self.agents, &agent.info.id))
    }
}

/// The provider's symbol with its status in the corner. Shape and colour both tell the status, so
/// it does not depend on colour vision.
pub fn kind_badge(painter: &Painter, center: Pos2, kind: Kind, badge: Badge, behind: egui::Color32, theme: &Theme) {
    symbol(painter, center, kind_icon(kind), 14.0, theme.kind(kind));
    let corner = center + vec2(6.0, 5.0);
    if badge != Badge::None {
        painter.circle_filled(corner, 5.5, behind);
    }
    match badge {
        Badge::None => {}
        Badge::Open => {
            painter.circle_stroke(corner, 2.8, Stroke::new(1.4, theme.dim));
        }
        Badge::Working => {
            painter.circle_filled(corner, 3.8, theme.kind(Kind::Antigravity));
        }
        Badge::Ready => {
            painter.circle_filled(corner, 4.6, theme.good);
            let stroke = Stroke::new(1.3, behind);
            painter.line_segment([corner + vec2(-2.0, 0.1), corner + vec2(-0.5, 1.6)], stroke);
            painter.line_segment([corner + vec2(-0.5, 1.6), corner + vec2(2.1, -1.5)], stroke);
        }
        Badge::Waiting => {
            painter.circle_filled(corner, 4.8, theme.accent);
            painter.vline(corner.x, corner.y - 2.8..=corner.y + 0.6, Stroke::new(1.5, behind));
            painter.circle_filled(corner + vec2(0.0, 2.4), 0.9, behind);
        }
    }
}
