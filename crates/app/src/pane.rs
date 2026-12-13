//! What a tab can show: a conversation, a terminal or a file.

use std::path::{Path, PathBuf};
use std::sync::mpsc;
use std::time::{Duration, Instant};

use egui::Context;
use llmdesk_core::agents::Info;
use llmdesk_core::launch::{Kind, Launch};
use llmdesk_core::paths::same_folder;
use llmdesk_core::{claude, paths};
use llmdesk_term::{Session, SpawnOptions, TerminalView};

use crate::chat::ChatView;
use crate::file_view::FileView;

pub enum Pane {
    Chat(Box<ChatPane>),
    Terminal(Box<Terminal>),
    File(Box<FilePane>),
}

pub struct FilePane {
    /// The project it was opened from.
    pub cwd: PathBuf,
    pub view: FileView,
}

pub struct ChatPane {
    /// The conversation or earlier session.
    pub id: String,
    pub kind: Kind,
    pub cwd: PathBuf,
    pub view: ChatView,
}

impl Pane {
    pub fn new(launch: Launch, font_size: f32) -> Self {
        if let Some(path) = launch.file {
            return Self::File(Box::new(FilePane { cwd: launch.cwd, view: FileView::new(path) }));
        }
        if let Some(id) = launch.chat {
            let (kind, cwd) = (launch.kind, launch.cwd);
            return Self::Chat(Box::new(ChatPane { id, kind, cwd, view: ChatView::default() }));
        }
        Self::Terminal(Box::new(Terminal::new(launch, font_size)))
    }

    /// What to save, to open the same again.
    pub fn launch(&self) -> Launch {
        match self {
            Self::Chat(chat) => Launch::chat(&chat.id, chat.kind, &chat.cwd),
            Self::Terminal(terminal) => terminal.launch.clone(),
            Self::File(file) => Launch::file(&file.view.path, &file.cwd),
        }
    }

    pub fn kind(&self) -> Kind {
        match self {
            Self::Chat(chat) => chat.kind,
            Self::Terminal(terminal) => terminal.launch.kind,
            Self::File(_) => Kind::File,
        }
    }

    pub fn cwd(&self) -> &Path {
        match self {
            Self::Chat(chat) => &chat.cwd,
            Self::Terminal(terminal) => &terminal.launch.cwd,
            Self::File(file) => &file.cwd,
        }
    }

    /// The conversation or session inside, if it has one.
    pub fn id(&self) -> Option<&str> {
        match self {
            Self::Chat(chat) => Some(&chat.id),
            Self::Terminal(terminal) => terminal.launch.session.as_deref(),
            Self::File(_) => None,
        }
    }

    pub fn chat(&mut self) -> Option<&mut ChatPane> {
        match self {
            Self::Chat(chat) => Some(chat),
            _ => None,
        }
    }

    pub fn terminal(&mut self) -> Option<&mut Terminal> {
        match self {
            Self::Terminal(terminal) => Some(terminal),
            _ => None,
        }
    }

    pub fn file(&self) -> Option<&FileView> {
        match self {
            Self::File(file) => Some(&file.view),
            _ => None,
        }
    }
}

enum State {
    /// Restored or new, not started yet. Panes start when first shown.
    Waiting,
    Starting(mpsc::Receiver<Result<Session, String>>),
    Running {
        session: Session,
        since: Instant,
    },
    Failed(String),
}

pub struct Terminal {
    pub launch: Launch,
    pub view: TerminalView,
    state: State,
}

impl Terminal {
    pub fn new(launch: Launch, font_size: f32) -> Self {
        let mut view = TerminalView::new(font_size);
        // With an image on the clipboard, agents read it themselves when asked to paste.
        view.paste_image_keys = match launch.kind {
            Kind::Claude => b"\x1bv",
            Kind::Antigravity => b"\x16",
            _ => b"",
        };
        Self { launch, view, state: State::Waiting }
    }

    /// Starts the program if needed. Creating a pseudo console takes around 100 ms, so it
    /// happens on another thread.
    pub fn ensure_started(&mut self, ctx: &Context) {
        if let State::Starting(result) = &self.state {
            match result.try_recv() {
                Ok(Ok(session)) => {
                    self.launch.started = true;
                    self.state = State::Running { session, since: Instant::now() };
                }
                Ok(Err(error)) => self.state = State::Failed(error),
                Err(mpsc::TryRecvError::Empty) => {}
                Err(mpsc::TryRecvError::Disconnected) => self.state = State::Failed("Starting was interrupted.".into()),
            }
        }
        if !matches!(self.state, State::Waiting) {
            return;
        }
        let (tx, result) = mpsc::channel();
        let (launch, ctx) = (self.launch.clone(), ctx.clone());
        std::thread::spawn(move || {
            let wake = ctx.clone();
            let session = launch.command().and_then(|command| {
                let mut options = SpawnOptions::new(command.program);
                options.args = command.args;
                options.cwd = Some(launch.cwd);
                Session::spawn(options, move || wake.request_repaint()).map_err(|e| e.to_string())
            });
            // If the pane was closed meanwhile, the session is dropped here, which ends the program.
            let _ = tx.send(session);
            ctx.request_repaint();
        });
        self.state = State::Starting(result);
    }

    /// Keeps up with Claude when the user clears the conversation or opens another one in it.
    pub fn follow_session(&mut self) {
        if self.launch.kind == Kind::Claude
            && let Some(id) = self.session().and_then(Session::pid).and_then(claude::session_of)
        {
            self.launch.session = Some(id);
        }
    }

    /// Antigravity does not say which conversation a window shows. A new conversation in the same
    /// folder, begun after this pane started, is taken to be this pane's.
    pub fn adopt(&mut self, agent: &Info) -> bool {
        let State::Running { since, .. } = &self.state else { return false };
        let age = agent.started.elapsed().unwrap_or_default();
        let fits = agent.kind == Kind::Antigravity && agent.parent.is_none() && age < since.elapsed();
        let mine = self.launch.kind == agent.kind && self.launch.session.is_none();
        let adopt = fits && mine && same_folder(&agent.cwd, &self.launch.cwd);
        if adopt {
            self.launch.session = Some(agent.id.clone());
        }
        adopt
    }

    pub fn restart(&mut self) {
        self.state = State::Waiting;
    }

    pub fn session(&self) -> Option<&Session> {
        match &self.state {
            State::Running { session, .. } => Some(session),
            _ => None,
        }
    }

    pub fn view_and_session(&mut self) -> (&mut TerminalView, Option<&Session>) {
        match &self.state {
            State::Running { session, .. } => (&mut self.view, Some(session)),
            _ => (&mut self.view, None),
        }
    }

    pub fn error(&self) -> Option<&str> {
        match &self.state {
            State::Failed(error) => Some(error),
            _ => None,
        }
    }

    pub fn has_ended(&self) -> bool {
        self.session().is_some_and(Session::has_exited)
    }

    /// Typing `exit` closes a shell. One that ended right away probably has something to say.
    pub fn should_close(&self) -> bool {
        match &self.state {
            State::Running { session, since } => {
                !self.launch.kind.is_agent() && session.has_exited() && since.elapsed() > Duration::from_secs(3)
            }
            _ => false,
        }
    }

    /// Closing this pane would interrupt an agent.
    pub fn is_working_agent(&self) -> bool {
        self.launch.kind.is_agent() && self.session().is_some_and(|session| !session.has_exited())
    }

    /// The title an agent gave its terminal. Shells only report their program or folder.
    pub fn own_title(&self) -> Option<String> {
        let title = self.session().filter(|_| self.launch.kind.is_agent())?.title()?;
        let title = clean_title(&title);
        let generic = title.is_empty() || title == self.launch.kind.label() || title.ends_with(".exe");
        (!generic).then(|| title.to_owned())
    }

    pub fn default_title(&self) -> String {
        format!("{} · {}", self.launch.kind.label(), paths::short_name(&self.launch.cwd))
    }
}

/// Agents put a status symbol in front of their title. LLMDesk shows its own marker instead.
fn clean_title(title: &str) -> &str {
    title.trim_start_matches(|c: char| !c.is_alphanumeric() && !"([{\"'/~".contains(c)).trim_end()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn status_symbols_are_removed_from_titles() {
        assert_eq!(clean_title("✳ Fix the login page"), "Fix the login page");
        assert_eq!(clean_title("⠂ Working"), "Working");
        assert_eq!(clean_title("(draft) plan"), "(draft) plan");
    }

    #[test]
    fn unstarted_panes_are_named_after_their_folder() {
        let pane = Terminal::new(Launch::new(Kind::PowerShell, "projects/shop"), 14.0);
        assert_eq!(pane.default_title(), "PowerShell · shop");
        assert!(!pane.is_working_agent() && !pane.should_close());
    }
}
