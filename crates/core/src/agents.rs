//! What every agent is doing right now. Panels and the office both read this one store.

use std::collections::VecDeque;
use std::path::PathBuf;
use std::time::{Duration, SystemTime};

use crate::launch::Kind;
use crate::models::Effort;

/// A session id, or `session/agent` for a subagent.
pub type AgentId = String;

/// Feed length per agent. Older entries are in the transcript.
const FEED: usize = 60;

#[derive(Clone, Debug, PartialEq)]
pub enum Status {
    Idle,
    Working,
    /// Needs the user, with the reason if known.
    Waiting(Option<String>),
    /// A subagent that reported back or was stopped.
    Finished,
}

#[derive(Clone, Debug, PartialEq)]
pub struct Info {
    pub id: AgentId,
    pub parent: Option<AgentId>,
    pub kind: Kind,
    pub title: String,
    /// Type of subagent, such as `Explore`.
    pub role: Option<String>,
    pub cwd: PathBuf,
    pub started: SystemTime,
}

/// Something that really happened. Nothing is ever inferred to look busy.
#[derive(Clone, Debug, PartialEq)]
pub enum Event {
    /// A new agent, or new details about a known one.
    Seen(Info),
    Status {
        id: AgentId,
        status: Status,
        at: SystemTime,
    },
    ToolStarted {
        id: AgentId,
        call: String,
        tool: String,
        detail: String,
        at: SystemTime,
    },
    ToolEnded {
        id: AgentId,
        call: String,
        failed: bool,
    },
    Prompt {
        id: AgentId,
        text: String,
        at: SystemTime,
    },
    Reply {
        id: AgentId,
        text: String,
        at: SystemTime,
    },
    /// One agent spoke to another. `to` is a name as the sender wrote it, not always an id.
    Message {
        from: AgentId,
        to: String,
        text: String,
        at: SystemTime,
    },
    /// Size of the conversation as of the last answer.
    Context {
        id: AgentId,
        model: String,
        effort: Option<Effort>,
        tokens: u64,
    },
    Gone(AgentId),
}

#[derive(Clone, Debug, PartialEq)]
pub enum Entry {
    Tool { call: String, tool: String, detail: String, failed: bool },
    Prompt(String),
    Reply(String),
    Message { to: String, text: String },
}

#[derive(Clone, Debug)]
pub struct Agent {
    pub info: Info,
    pub status: Status,
    /// When the status last changed.
    pub since: SystemTime,
    pub model: Option<String>,
    pub effort: Option<Effort>,
    pub context_tokens: u64,
    /// Newest first.
    pub feed: VecDeque<(SystemTime, Entry)>,
    /// Calls without a result yet, with their start.
    running: Vec<(String, SystemTime)>,
}

impl Agent {
    pub fn is_active(&self) -> bool {
        matches!(self.status, Status::Working | Status::Waiting(_))
    }

    /// The tool in use: name, detail and start.
    pub fn tool(&self) -> Option<(&str, &str, SystemTime)> {
        let (current, started) = self.running.last()?;
        self.feed.iter().find_map(|(_, entry)| match entry {
            Entry::Tool { call, tool, detail, .. } if call == current => Some((&tool[..], &detail[..], *started)),
            _ => None,
        })
    }

    /// One line for lists.
    pub fn activity(&self) -> String {
        match (&self.status, self.tool()) {
            (Status::Waiting(Some(reason)), _) => format!("Needs you: {reason}"),
            (Status::Waiting(None), _) => "Needs you".into(),
            (Status::Idle, _) => "Idle".into(),
            (Status::Finished, _) => "Finished".into(),
            (Status::Working, Some((tool, "", _))) => tool.to_owned(),
            (Status::Working, Some((tool, detail, _))) => format!("{tool}: {detail}"),
            (Status::Working, None) => "Thinking".into(),
        }
    }

    /// How long the current step or status has lasted.
    pub fn elapsed(&self) -> Duration {
        let start = self.tool().filter(|_| self.status == Status::Working).map_or(self.since, |(.., at)| at);
        start.elapsed().unwrap_or_default()
    }
}

/// A change of status, for notifications.
#[derive(Clone, Debug, PartialEq)]
pub struct Change {
    pub id: AgentId,
    pub from: Status,
    pub to: Status,
    /// How long the previous status lasted.
    pub after: Duration,
}

#[derive(Default)]
pub struct Agents {
    list: Vec<Agent>,
}

impl Agents {
    pub fn get(&self, id: &str) -> Option<&Agent> {
        self.list.iter().find(|agent| agent.info.id == id)
    }

    pub fn all(&self) -> impl Iterator<Item = &Agent> {
        self.list.iter()
    }

    /// Sessions in a steady order, so rows do not jump while the user aims at them.
    pub fn sessions(&self) -> impl Iterator<Item = &Agent> {
        self.list.iter().filter(|agent| agent.info.parent.is_none())
    }

    pub fn children<'a>(&'a self, id: &'a str) -> impl Iterator<Item = &'a Agent> {
        self.list.iter().filter(move |agent| agent.info.parent.as_deref() == Some(id))
    }

    pub fn any_active(&self) -> bool {
        self.list.iter().any(Agent::is_active)
    }

    /// Repeated and late events are harmless: events from files can arrive out of order.
    pub fn apply(&mut self, event: Event) -> Option<Change> {
        match event {
            Event::Seen(info) => {
                match self.list.iter_mut().find(|agent| agent.info.id == info.id) {
                    Some(agent) => agent.info = info,
                    None => {
                        let at = self.list.partition_point(|agent| agent.info.started <= info.started);
                        let since = info.started;
                        let agent = Agent {
                            info,
                            status: Status::Idle,
                            since,
                            model: None,
                            effort: None,
                            context_tokens: 0,
                            feed: VecDeque::new(),
                            running: Vec::new(),
                        };
                        self.list.insert(at, agent);
                    }
                }
                None
            }
            Event::Gone(id) => {
                self.remove(&id);
                None
            }
            Event::Status { id, status, at } => {
                let agent = self.find(&id)?;
                if agent.status == status {
                    return None;
                }
                if matches!(status, Status::Idle | Status::Finished) {
                    agent.running.clear();
                }
                let from = std::mem::replace(&mut agent.status, status.clone());
                let after = at.duration_since(agent.since).unwrap_or_default();
                agent.since = at;
                Some(Change { id, from, to: status, after })
            }
            Event::ToolStarted { id, call, tool, detail, at } => {
                let agent = self.find(&id)?;
                agent.running.push((call.clone(), at));
                agent.log(at, Entry::Tool { call, tool, detail, failed: false });
                None
            }
            Event::ToolEnded { id, call, failed } => {
                let agent = self.find(&id)?;
                agent.running.retain(|(running, _)| *running != call);
                for (_, entry) in &mut agent.feed {
                    if let Entry::Tool { call: logged, failed: state, .. } = entry
                        && *logged == call
                    {
                        *state = failed;
                    }
                }
                None
            }
            Event::Prompt { id, text, at } => self.find(&id)?.log(at, Entry::Prompt(text)),
            Event::Reply { id, text, at } => self.find(&id)?.log(at, Entry::Reply(text)),
            Event::Message { from, to, text, at } => self.find(&from)?.log(at, Entry::Message { to, text }),
            Event::Context { id, model, effort, tokens } => {
                let agent = self.find(&id)?;
                (agent.model, agent.effort, agent.context_tokens) = (Some(model), effort, tokens);
                None
            }
        }
    }

    fn find(&mut self, id: &str) -> Option<&mut Agent> {
        self.list.iter_mut().find(|agent| agent.info.id == id)
    }

    fn remove(&mut self, id: &str) {
        let children: Vec<AgentId> = self.children(id).map(|child| child.info.id.clone()).collect();
        self.list.retain(|agent| agent.info.id != id);
        children.iter().for_each(|child| self.remove(child));
    }
}

impl Agent {
    fn log(&mut self, at: SystemTime, entry: Entry) -> Option<Change> {
        self.feed.push_front((at, entry));
        self.feed.truncate(FEED);
        None
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const START: SystemTime = SystemTime::UNIX_EPOCH;

    fn at(seconds: u64) -> SystemTime {
        START + Duration::from_secs(seconds)
    }

    fn seen(id: &str, parent: Option<&str>, started: u64) -> Event {
        Event::Seen(Info {
            id: id.into(),
            parent: parent.map(Into::into),
            kind: Kind::Claude,
            title: id.into(),
            role: None,
            cwd: PathBuf::new(),
            started: at(started),
        })
    }

    fn status(id: &str, status: Status, seconds: u64) -> Event {
        Event::Status { id: id.into(), status, at: at(seconds) }
    }

    fn tool(call: &str, name: &str) -> Event {
        let (id, call, tool) = ("s".into(), call.into(), name.into());
        Event::ToolStarted { id, call, tool, detail: "x".into(), at: at(5) }
    }

    fn ended(call: &str, failed: bool) -> Event {
        Event::ToolEnded { id: "s".into(), call: call.into(), failed }
    }

    #[test]
    fn shows_the_newest_unfinished_tool() {
        let mut agents = Agents::default();
        agents.apply(seen("s", None, 0));
        agents.apply(status("s", Status::Working, 1));
        assert_eq!(agents.get("s").unwrap().activity(), "Thinking");
        agents.apply(tool("1", "Read"));
        agents.apply(tool("2", "Bash"));
        assert_eq!(agents.get("s").unwrap().activity(), "Bash: x");
        agents.apply(ended("2", true));
        assert_eq!(agents.get("s").unwrap().activity(), "Read: x");
        agents.apply(status("s", Status::Idle, 9));
        agents.apply(status("s", Status::Working, 10));
        // An interrupted tool never gets a result. Going idle must clear it.
        assert_eq!(agents.get("s").unwrap().activity(), "Thinking");
        let failed = |(_, entry): &&(SystemTime, Entry)| matches!(entry, Entry::Tool { failed: true, .. });
        assert_eq!(agents.get("s").unwrap().feed.iter().filter(failed).count(), 1);
    }

    #[test]
    fn reports_each_status_change_once() {
        let mut agents = Agents::default();
        agents.apply(seen("s", None, 0));
        agents.apply(status("s", Status::Working, 10));
        let change = agents.apply(status("s", Status::Idle, 70)).unwrap();
        assert_eq!((change.from, change.to, change.after.as_secs()), (Status::Working, Status::Idle, 60));
        assert_eq!(agents.apply(status("s", Status::Idle, 71)), None);
        assert_eq!(agents.apply(status("unknown", Status::Idle, 71)), None);
    }

    #[test]
    fn a_session_leaves_with_its_whole_team() {
        let mut agents = Agents::default();
        for event in [seen("a", None, 0), seen("a/1", Some("a"), 1), seen("a/2", Some("a/1"), 2), seen("b", None, 3)] {
            agents.apply(event);
        }
        assert_eq!(agents.children("a").count(), 1);
        agents.apply(Event::Gone("a".into()));
        assert_eq!(agents.list.len(), 1);
        assert_eq!(agents.sessions().next().unwrap().info.id, "b");
    }

    #[test]
    fn feeds_stay_small_and_new_details_keep_history() {
        let mut agents = Agents::default();
        agents.apply(seen("s", None, 0));
        for i in 0..500 {
            agents.apply(Event::Reply { id: "s".into(), text: i.to_string(), at: at(i) });
        }
        agents.apply(seen("s", None, 0));
        let feed = &agents.get("s").unwrap().feed;
        assert_eq!((feed.len(), &feed[0].1), (FEED, &Entry::Reply("499".into())));
    }
}
