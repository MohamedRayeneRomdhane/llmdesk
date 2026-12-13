//! All conversations that are open or still working, whether or not a tab shows them.

use std::collections::{BTreeMap, HashMap, HashSet};
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::sync::mpsc::{self, Receiver, TryRecvError};
use std::time::{Duration, Instant, SystemTime};

use egui::Context;
use llmdesk_core::chat::{self, Choice, Conversation, Item, Meta, Provider, State, Store};
use llmdesk_core::history::SessionInfo;
use llmdesk_core::launch::Kind;
use llmdesk_core::usage::Limit;
use llmdesk_core::{claude, files};

type Followed = Receiver<(SystemTime, Vec<Item>)>;

type Imported = Result<Vec<Item>, String>;

pub struct Chats {
    store: Store,
    /// Saved conversations, in no special order.
    pub metas: Vec<Meta>,
    open: BTreeMap<String, Conversation>,
    /// Earlier sessions being read.
    importing: HashMap<String, (SessionInfo, bool, Receiver<Imported>)>,
    problems: HashMap<String, String>,
    /// Finished or asking while the user looked elsewhere.
    pub attention: HashSet<String>,
    following: HashMap<String, (Instant, SystemTime, Option<Followed>)>,
    saved_at: Instant,
    wake: Arc<dyn Fn() + Send + Sync>,
}

/// A conversation changed between idle, working and waiting.
pub struct Moved {
    pub id: String,
    pub to: State,
    /// How long it worked.
    pub after: Duration,
}

pub enum Slot<'a> {
    Ready(&'a mut Conversation),
    Reading,
    Problem(&'a str),
    /// Nobody knows this conversation.
    Unknown,
}

impl Chats {
    pub fn new(ctx: &Context, folder: PathBuf) -> Self {
        let store = Store::open(folder);
        let ctx = ctx.clone();
        Self {
            metas: store.list(),
            store,
            open: BTreeMap::new(),
            importing: HashMap::new(),
            problems: HashMap::new(),
            attention: HashSet::new(),
            following: HashMap::new(),
            saved_at: Instant::now(),
            wake: Arc::new(move || ctx.request_repaint()),
        }
    }

    pub fn create(&mut self, cwd: PathBuf, choice: Choice) -> String {
        let chat = Conversation::new(cwd, choice, self.wake.clone());
        let id = chat.meta.id.clone();
        self.open.insert(id.clone(), chat);
        id
    }

    /// A copy up to an item, with none of the providers' own memory.
    pub fn branch(&mut self, id: &str, items: usize) -> Option<String> {
        let mut branch = self.open.get(id)?.branch(items);
        self.store.save(&mut branch);
        let id = branch.meta.id.clone();
        self.open.insert(id.clone(), branch);
        Some(id)
    }

    /// A copy for the user, while another window goes on with the original.
    pub fn copy(&mut self, id: &str) -> Option<String> {
        let copy = self.open.get(id)?.copy();
        let id = copy.meta.id.clone();
        self.open.insert(id.clone(), copy);
        Some(id)
    }

    /// The conversation, read from disk if needed.
    pub fn slot(&mut self, id: &str, sessions: &[SessionInfo]) -> Slot<'_> {
        if !self.open.contains_key(id) {
            if self.problems.contains_key(id) {
                return Slot::Problem(&self.problems[id]);
            }
            if self.importing.contains_key(id) {
                return Slot::Reading;
            }
            if let Some((meta, items)) = self.store.load(id) {
                self.open.insert(id.to_owned(), Conversation::with(meta, items, self.wake.clone()));
            } else if let Some(session) = sessions.iter().find(|session| session.id == id) {
                self.import(session.clone());
                return Slot::Reading;
            } else {
                return Slot::Unknown;
            }
        }
        Slot::Ready(self.open.get_mut(id).expect("inserted above"))
    }

    fn import(&mut self, session: SessionInfo) {
        let (sender, pending) = mpsc::channel();
        let (info, wake) = (session.clone(), self.wake.clone());
        let shared = session.kind == Kind::Claude && claude::is_open(&session.id);
        std::thread::spawn(move || {
            let _ = sender.send(chat::import(&info));
            wake();
        });
        self.importing.insert(session.id.clone(), (session, shared, pending));
    }

    pub fn get(&self, id: &str) -> Option<&Conversation> {
        self.open.get(id)
    }

    pub fn get_mut(&mut self, id: &str) -> Option<&mut Conversation> {
        self.open.get_mut(id)
    }

    pub fn open(&self) -> impl Iterator<Item = &Conversation> {
        self.open.values()
    }

    /// All that work in this copy of a project.
    pub fn in_copy<'a>(&'a mut self, root: &'a Path) -> impl Iterator<Item = &'a mut Conversation> {
        let here = |chat: &&mut Conversation| chat.meta.copy.as_ref().is_some_and(|copy| copy.root == *root);
        self.open.values_mut().filter(here)
    }

    /// The conversation that a provider's session belongs to.
    pub fn of_session(&self, session: &str) -> Option<&str> {
        let open = self.open.values().find(|chat| !chat.items.is_empty() && chat.sessions().any(|id| id == session));
        if let Some(chat) = open {
            return Some(&chat.meta.id);
        }
        let saved = self.metas.iter().find(|meta| meta.sessions().any(|id| id == session));
        saved.map(|meta| meta.id.as_str())
    }

    /// The tab is gone. Work in progress goes on, anything else leaves memory.
    pub fn close(&mut self, id: &str) {
        self.problems.remove(id);
        self.following.remove(id);
        if self.open.get(id).is_some_and(|chat| chat.state() == State::Idle) {
            self.save(id);
            if let Some(chat) = self.open.remove(id) {
                // Ending its program can take a moment.
                std::thread::spawn(move || drop(chat));
            }
        }
    }

    /// Ends the work at once. What was said so far stays.
    pub fn stop(&mut self, id: &str) {
        self.save(id);
        if let Some(chat) = self.open.remove(id) {
            std::thread::spawn(move || drop(chat));
        }
    }

    /// Ends its program, so that the session can go on in a terminal.
    pub fn release(&mut self, id: &str) {
        self.save(id);
        // Dropped right here, because the other program starts next.
        self.open.remove(id);
    }

    /// Plan limits that came along with answers.
    pub fn take_limits(&mut self) -> Vec<(Provider, Vec<Limit>)> {
        let fresh = self.open.values_mut().filter(|chat| !chat.limits.is_empty());
        fresh.map(|chat| (chat.meta.choice.provider, std::mem::take(&mut chat.limits))).collect()
    }

    pub fn delete(&mut self, id: &str) {
        if let Some(chat) = self.open.remove(id) {
            std::thread::spawn(move || drop(chat));
        }
        self.metas.retain(|meta| meta.id != id);
        self.attention.remove(id);
        self.store.delete(id);
    }

    pub fn save(&mut self, id: &str) {
        let Some(chat) = self.open.get_mut(id) else { return };
        if chat.is_unsaved() {
            match self.metas.iter_mut().find(|meta| meta.id == id) {
                Some(meta) => meta.clone_from(&chat.meta),
                None if !chat.items.is_empty() => self.metas.push(chat.meta.clone()),
                None => {}
            }
            self.store.save(chat);
        }
    }

    pub fn save_all(&mut self) {
        let ids: Vec<String> = self.open.keys().cloned().collect();
        ids.iter().for_each(|id| self.save(id));
    }

    pub fn poll(&mut self, ctx: &Context, shown: &HashSet<String>) -> Vec<Moved> {
        let wake = self.wake.clone();
        self.importing.retain(|id, (session, shared, pending)| match pending.try_recv() {
            Ok(Ok(items)) => {
                let chat = Conversation::adopt(session, items, *shared, wake.clone());
                self.open.insert(id.clone(), chat);
                false
            }
            Ok(Err(problem)) => {
                self.problems.insert(id.clone(), problem);
                false
            }
            Err(TryRecvError::Empty) => true,
            Err(TryRecvError::Disconnected) => {
                self.problems.insert(id.clone(), "Reading this session failed.".into());
                false
            }
        });

        let mut moved = Vec::new();
        let mut running = false;
        for (id, chat) in &mut self.open {
            let (before, worked) = (chat.state(), chat.elapsed());
            chat.poll();
            running |= chat.has_engine();
            let to = chat.state();
            if to != before {
                moved.push(Moved { id: id.clone(), to, after: worked });
            }
        }
        for change in &moved {
            self.save(&change.id);
            if change.to != State::Working && !shown.contains(&change.id) {
                self.attention.insert(change.id.clone());
            }
        }
        self.attention.retain(|id| !shown.contains(id));
        if self.saved_at.elapsed() > Duration::from_secs(15) {
            self.saved_at = Instant::now();
            self.save_all();
        }
        if running {
            // Programs without work end after a while, which has to be noticed.
            ctx.request_repaint_after(Duration::from_secs(60));
        }
        self.follow(ctx, shown);
        moved
    }

    /// Keeps sessions up to date that another window is writing to.
    fn follow(&mut self, ctx: &Context, shown: &HashSet<String>) {
        const EVERY: Duration = Duration::from_secs(2);
        for id in shown {
            let Some(chat) = self.open.get_mut(id).filter(|chat| chat.will_fork() && chat.state() == State::Idle)
            else {
                continue;
            };
            let info = SessionInfo {
                kind: chat.meta.choice.provider.kind(),
                id: id.clone(),
                title: chat.meta.title.clone(),
                cwd: chat.meta.cwd.clone(),
                modified: chat.meta.modified,
            };
            let entry = self.following.entry(id.clone()).or_insert((Instant::now(), SystemTime::UNIX_EPOCH, None));
            if let Some(Ok((at, items))) = entry.2.as_ref().map(Receiver::try_recv) {
                (entry.1, entry.2) = (at, None);
                chat.follow(items);
            }
            if entry.0.elapsed() >= EVERY {
                entry.0 = Instant::now();
                let (sender, pending) = mpsc::channel();
                let (known, wake) = (entry.1, self.wake.clone());
                std::thread::spawn(move || {
                    let path = claude::transcript(&claude::projects_dir(), &info.id);
                    let Some(at) = path.and_then(|path| files::modified(&path)).filter(|at| *at != known) else {
                        return;
                    };
                    if let Ok(items) = chat::import(&info) {
                        let _ = sender.send((at, items));
                        wake();
                    }
                });
                entry.2 = Some(pending);
            }
            ctx.request_repaint_after(EVERY);
        }
    }
}
