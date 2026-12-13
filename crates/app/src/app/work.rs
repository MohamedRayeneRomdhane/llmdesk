//! Work beside the conversations: copies of projects, several answers at once, scheduled tasks,
//! searching, warnings and the look for new versions. Anything slow runs on its own thread.

use std::collections::{HashMap, HashSet};
use std::path::PathBuf;
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::mpsc::{self, Receiver, TryRecvError};
use std::time::{Duration, Instant, SystemTime};

use egui::Context;
use llmdesk_core::chat::{Choice, Message, Mode, Provider, State, headline};
use llmdesk_core::copies::{self, Copy, Created, Merged};
use llmdesk_core::launch::{Kind, Launch};
use llmdesk_core::schedule::local_now;
use llmdesk_core::search::{self, Found};
use llmdesk_core::store::Node;
use llmdesk_core::{paths, releases};

use super::{Action, App, Dialog, Place};
use crate::command::Item;
use crate::layout::{self, PaneId};
use crate::pane::Pane;

const DAY: Duration = Duration::from_secs(24 * 3600);

#[derive(Default)]
pub struct Work {
    search: Option<Search>,
    /// What was typed last, and when. Searching waits for a pause.
    typed: Option<(String, Instant)>,
    /// By conversation.
    copies: HashMap<String, (&'static str, Receiver<CopyNews>)>,
    /// Copies that go away with their conversation.
    leaving: Vec<Receiver<Result<Option<String>, String>>>,
    update: Option<Looking>,
    tried_update: Option<Instant>,
}

struct Looking {
    answer: Receiver<Result<Option<String>, String>>,
    by_user: bool,
}

struct Search {
    words: String,
    stop: Arc<AtomicBool>,
    pending: Receiver<Found>,
    found: Vec<Found>,
}

impl Drop for Search {
    fn drop(&mut self) {
        self.stop.store(true, Ordering::Relaxed);
    }
}

enum CopyNews {
    /// What to send once the copies are there.
    Created(Result<Vec<Created>, String>, Message, Vec<Choice>),
    Merged(Result<Merged, String>),
    Removed(Copy, Result<Option<String>, String>),
}

/// Where copies of projects live.
pub fn copies_dir() -> PathBuf {
    paths::data_dir().join("copies")
}

fn spawn<T: Send + 'static>(ctx: &Context, work: impl FnOnce() -> T + Send + 'static) -> Receiver<T> {
    let (sender, pending) = mpsc::channel();
    let ctx = ctx.clone();
    std::thread::spawn(move || {
        let _ = sender.send(work());
        ctx.request_repaint();
    });
    pending
}

impl Work {
    /// What happens to the copy of this conversation right now.
    pub fn busy(&self, id: &str) -> Option<&'static str> {
        self.copies.get(id).map(|(what, _)| *what)
    }
}

impl App {
    pub(super) fn poll_work(&mut self, ctx: &Context) {
        self.copy_news(ctx);
        self.start_due_tasks(ctx);
        self.look_for_update(ctx, false);
        self.warn_about_limits(ctx);
    }

    // ---- searching inside conversations ----

    /// Adds what was said in conversations to the open search box.
    pub(super) fn search_inside(&mut self, ctx: &Context) {
        const PAUSE: Duration = Duration::from_millis(250);
        let Some(palette) = self.palette.as_mut().filter(|_| self.palette_deep) else {
            (self.work.search, self.work.typed) = (None, None);
            return;
        };
        let query = palette.query();
        if self.work.typed.as_ref().is_none_or(|(typed, _)| typed != query) {
            self.work.typed = Some((query.to_owned(), Instant::now()));
            self.work.search = None;
            let long_enough = query.chars().count() >= search::SHORTEST;
            palette.set_found(Vec::new(), long_enough);
            ctx.request_repaint_after(PAUSE);
            return;
        }
        let Some((words, since)) = &self.work.typed else { return };
        if words.chars().count() < search::SHORTEST {
            return;
        }
        if self.work.search.is_none() {
            match PAUSE.checked_sub(since.elapsed()) {
                Some(left) if !left.is_zero() => ctx.request_repaint_after(left),
                _ => self.work.search = Some(self.start_search(ctx, words.clone())),
            }
            return;
        }
        let Some(search) = &mut self.work.search else { return };
        let (mut news, mut done) = (false, false);
        loop {
            match search.pending.try_recv() {
                Ok(found) => {
                    search.found.push(found);
                    news = true;
                }
                Err(TryRecvError::Empty) => break,
                Err(TryRecvError::Disconnected) => {
                    done = true;
                    break;
                }
            }
        }
        if news || (done && search.found.is_empty()) {
            let search = self.work.search.as_ref().expect("checked above");
            let items = search.found.iter().map(|found| {
                let id = &found.id;
                let kind = self.kind_of(id);
                let action = Action::OpenFound(id.clone(), search.words.clone(), Place::Tab);
                Item::new(self.title_of(id), &found.excerpt, action).kind(kind).quoted()
            });
            let items = items.collect();
            if let Some(palette) = &mut self.palette {
                palette.set_found(items, !done);
            }
        }
    }

    fn kind_of(&self, id: &str) -> Kind {
        let meta = self.chats.metas.iter().find(|meta| meta.id == id);
        let session = || Some(self.library.sessions.iter().find(|session| session.id == id)?.kind);
        meta.map(|meta| meta.choice.provider.kind()).or_else(session).unwrap_or(Kind::Claude)
    }

    fn start_search(&self, ctx: &Context, words: String) -> Search {
        let linked: HashSet<&str> = self.chats.metas.iter().flat_map(|meta| meta.sessions()).collect();
        let saved = self.chats.metas.iter().map(|meta| (meta.id.clone(), meta.modified, true));
        // Antigravity keeps its own conversations in a form of its own.
        let others = self.library.sessions.iter().filter(|session| session.kind == Kind::Claude);
        let known: HashSet<&str> = self.chats.metas.iter().map(|meta| meta.id.as_str()).collect();
        let others = others.filter(|one| !linked.contains(one.id.as_str()) && !known.contains(one.id.as_str()));
        let places = saved.chain(others.map(|session| (session.id.clone(), session.modified, false)));
        let places = places.map(|(id, modified, saved)| search::Place { id, modified, saved }).collect();
        let (sender, pending) = mpsc::channel();
        let stop = Arc::new(AtomicBool::new(false));
        let (ctx, stopped, wanted) = (ctx.clone(), stop.clone(), words.clone());
        std::thread::spawn(move || {
            search::search(&wanted, places, &paths::data_dir().join("chats"), &stopped, |found| {
                let _ = sender.send(found);
                ctx.request_repaint();
            });
            drop(sender);
            ctx.request_repaint();
        });
        Search { words, stop, pending, found: Vec::new() }
    }

    pub(super) fn open_found(&mut self, id: &str, words: String, place: Place) {
        self.open_session(id, place);
        if let Some(chat) = self.focused_pane().and_then(Pane::chat) {
            chat.view.find(words);
        }
    }

    // ---- several answers, and copies of the project ----

    /// The first message of a conversation that starts in a copy, with several assistants, or both.
    pub(super) fn begin(&mut self, ctx: &Context, id: &str, message: Message, others: Vec<Choice>, separate: bool) {
        if !separate {
            return self.begin_now(id, &message, others, Vec::new());
        }
        let Some(folder) = self.chats.get(id).map(|chat| chat.meta.cwd.clone()) else { return };
        let (title, count) = (headline(&message.text), others.len() + 1);
        let news = spawn(ctx, move || {
            let mut created: Vec<Created> = Vec::new();
            for _ in 0..count {
                match copies::create(&folder, &copies_dir(), &title) {
                    Ok(one) => created.push(one),
                    Err(problem) => {
                        created.iter().for_each(|one| drop(copies::remove(&one.copy, "")));
                        return CopyNews::Created(Err(problem), message, others);
                    }
                }
            }
            CopyNews::Created(Ok(created), message, others)
        });
        self.work.copies.insert(id.to_owned(), ("Preparing a copy of the project…", news));
    }

    fn begin_now(&mut self, id: &str, message: &Message, others: Vec<Choice>, created: Vec<Created>) {
        let several = !others.is_empty();
        let mut created = created.into_iter();
        let Some(chat) = self.chats.get_mut(id) else {
            // The tab was closed while the copies were made. They are still empty.
            let empty: Vec<Copy> = created.map(|one| one.copy).collect();
            std::thread::spawn(move || empty.iter().for_each(|copy| drop(copies::remove(copy, ""))));
            return;
        };
        let folder = chat.meta.cwd.clone();
        let mut panes = Vec::new();
        let title = headline(&message.text);
        let choices: Vec<Choice> = std::iter::once(chat.meta.choice.clone()).chain(others).collect();
        for (index, mut choice) in choices.into_iter().enumerate() {
            let copy = created.next();
            if several && copy.is_none() {
                choice.mode = Mode::Plan;
            }
            let name = self.models.name(choice.provider, choice.model.as_deref());
            let id = if index == 0 { id.to_owned() } else { self.chats.create(folder.clone(), choice.clone()) };
            let Some(chat) = self.chats.get_mut(&id) else { continue };
            chat.meta.choice = choice;
            if let Some(Created { copy, cwd, left_out }) = copy {
                (chat.meta.cwd, chat.meta.copy) = (cwd, Some(copy));
                if index == 0 && left_out > 0 {
                    let files = if left_out == 1 { "1 file".into() } else { format!("{left_out} files") };
                    self.notify(format!("The copy starts from your last commit. Changes in {files} are not in it."));
                }
            }
            let Some(chat) = self.chats.get_mut(&id) else { continue };
            if several {
                chat.meta.title = format!("{name}: {title}");
            }
            chat.send(message.clone());
            let (kind, cwd) = (chat.meta.choice.provider.kind(), chat.meta.cwd.clone());
            match self.pane_of(&id) {
                Some(pane) => panes.push(pane),
                None if index > 0 => panes.push(self.add_pane(Launch::chat(&id, kind, &cwd))),
                None => {}
            }
        }
        if several {
            self.place_beside(&panes);
        }
        self.save_workspace();
    }

    /// Puts the other panes beside the first one, which is already in a tab.
    fn place_beside(&mut self, panes: &[PaneId]) {
        let Some(first) = panes.first() else { return };
        let tabs = self.spaces.iter_mut().flat_map(|space| &mut space.tabs);
        for tab in tabs.filter(|tab| layout::panes(&tab.layout).contains(first)) {
            if matches!(tab.layout, Node::Pane(_)) {
                tab.layout = layout::side_by_side(panes);
            } else {
                for pane in panes[1..].iter().rev() {
                    layout::split(&mut tab.layout, *first, *pane, llmdesk_core::store::Axis::Row);
                }
            }
        }
    }

    pub(super) fn merge_copy(&mut self, ctx: &Context, id: &str) {
        let title = self.title_of(id);
        let Some(copy) = self.chats.get(id).filter(|_| self.work.busy(id).is_none()).and_then(|c| c.meta.copy.clone())
        else {
            return;
        };
        let news = spawn(ctx, move || CopyNews::Merged(copies::merge(&copy, &title)));
        self.work.copies.insert(id.to_owned(), ("Merging…", news));
    }

    pub(super) fn ask_to_remove_copy(&mut self, id: &str) {
        let Some(copy) = self.chats.get(id).and_then(|chat| chat.meta.copy.as_ref()) else { return };
        self.dialog = Some(Dialog {
            title: "Leave and remove the copy?".into(),
            body: format!(
                "The conversation goes on in {}. Work that is not merged yet stays in the branch {}. Files that Git \
                 ignores, such as build results, are deleted with the copy.",
                paths::short_name(&copy.origin),
                copy.branch
            ),
            confirm: "Remove",
            danger: true,
            action: Action::RemoveCopyNow(id.to_owned()),
        });
    }

    pub(super) fn remove_copy(&mut self, ctx: &Context, id: &str) {
        let title = self.title_of(id);
        let idle = self.work.busy(id).is_none();
        let Some(chat) = self.chats.get_mut(id).filter(|chat| idle && chat.state() == State::Idle) else { return };
        let Some(copy) = chat.meta.copy.clone() else { return };
        // Its program works in that folder, and others may too.
        let root = copy.root.clone();
        let engines: Vec<_> = self.chats.in_copy(&root).filter_map(|chat| chat.let_go()).collect();
        let news = spawn(ctx, move || {
            drop(engines);
            let result = copies::remove(&copy, &title);
            CopyNews::Removed(copy, result)
        });
        self.work.copies.insert(id.to_owned(), ("Removing the copy…", news));
    }

    /// After the conversation is deleted, unless another one still works there.
    pub(super) fn drop_copy_of(&mut self, ctx: &Context, copy: Copy, title: String) {
        let used = |meta: &llmdesk_core::chat::Meta| meta.copy.as_ref().is_some_and(|one| one.root == copy.root);
        if self.chats.metas.iter().any(used) || self.chats.open().any(|chat| used(&chat.meta)) {
            return;
        }
        self.work.leaving.push(spawn(ctx, move || copies::remove(&copy, &title)));
    }

    fn copy_news(&mut self, ctx: &Context) {
        let mut left = Vec::new();
        self.work.leaving.retain(|pending| match pending.try_recv() {
            Ok(result) => {
                left.push(result);
                false
            }
            Err(error) => error == TryRecvError::Empty,
        });
        left.into_iter().for_each(|result| self.say_removed(result));

        let mut news = Vec::new();
        self.work.copies.retain(|id, (_, pending)| match pending.try_recv() {
            Ok(one) => {
                news.push((id.clone(), one));
                false
            }
            Err(error) => error == TryRecvError::Empty,
        });
        for (id, one) in news {
            match one {
                CopyNews::Created(Ok(created), message, others) => self.begin_now(&id, &message, others, created),
                CopyNews::Created(Err(problem), message, _) => {
                    let pane = self.pane_of(&id).and_then(|pane| self.panes.get_mut(&pane)).and_then(Pane::chat);
                    if let Some(chat) = pane {
                        chat.view.take_back(message);
                    }
                    self.notify(problem);
                }
                CopyNews::Merged(result) => {
                    self.tree.outdated();
                    self.say_merged(&id, result);
                }
                CopyNews::Removed(copy, result) => {
                    if result.is_ok() {
                        for chat in self.chats.in_copy(&copy.root) {
                            chat.meta.leave_copy();
                            // What there was to review went with the copy.
                            chat.keep(None);
                        }
                        self.chats.save_all();
                        self.lists.outdated();
                        self.save_workspace();
                    }
                    self.say_removed(result);
                }
            }
            ctx.request_repaint();
        }
    }

    fn say_merged(&mut self, id: &str, result: Result<Merged, String>) {
        let project = self.chats.get(id).map(|chat| paths::short_name(chat.meta.project())).unwrap_or_default();
        let text = match result {
            Ok(Merged::Done(1)) => format!("Merged 1 file into {project}."),
            Ok(Merged::Done(files)) => format!("Merged {files} files into {project}."),
            Ok(Merged::Nothing) => "There is nothing new to merge.".into(),
            Ok(Merged::Conflict { into, files }) => {
                let files = files.iter().map(|file| format!("`{file}`")).collect::<Vec<_>>().join(", ");
                let pane = self.pane_of(id).and_then(|pane| self.panes.get_mut(&pane)).and_then(Pane::chat);
                if let Some(chat) = pane {
                    chat.view.add(&format!(
                        "Merge the branch `{into}` into this one and resolve the conflicts in {files}. Keep what both \
                         sides wanted, and check that it still works."
                    ));
                }
                "Nothing was merged, because the same lines changed in the project too. Send the prepared message to \
                 let the assistant sort it out, then merge again."
                    .into()
            }
            Err(problem) => problem,
        };
        self.notify(text);
    }

    fn say_removed(&mut self, result: Result<Option<String>, String>) {
        match result {
            Ok(None) => {}
            Ok(Some(branch)) => self.notify(format!("The work that is not merged stays in the branch {branch}.")),
            Err(problem) => self.notify(problem),
        }
    }

    // ---- scheduled tasks ----

    fn start_due_tasks(&mut self, ctx: &Context) {
        // A second window must not do everything twice.
        if self.tasks.is_empty() || !self.store.is_primary() {
            return;
        }
        let now = local_now();
        let due: Vec<String> = self.tasks.iter().filter(|task| task.is_due(now)).map(|task| task.id.clone()).collect();
        due.iter().for_each(|id| self.run_task(id));
        if let Some(next) = self.tasks.iter().filter_map(|task| task.next(now)).min() {
            // Clocks of all time zones change their minute at the same moment.
            let seconds = SystemTime::UNIX_EPOCH.elapsed().unwrap_or_default().as_secs() % 60;
            let left = (next - now).max(1) as u64 * 60 - seconds;
            ctx.request_repaint_after(Duration::from_secs(left.min(3600)) + Duration::from_millis(50));
        }
    }

    pub(super) fn run_task(&mut self, id: &str) {
        let Some(task) = self.tasks.iter_mut().find(|task| task.id == id) else { return };
        task.since = local_now();
        let name = headline(&task.prompt);
        let running = task.last_chat.as_ref().and_then(|chat| self.chats.get(chat));
        let busy = running.is_some_and(|chat| chat.state() != State::Idle);
        let text = if busy {
            format!("“{name}” is still running from last time.")
        } else if !task.cwd.is_dir() {
            format!("“{name}” could not start, because the folder {} is gone.", task.cwd.display())
        } else {
            let chat = self.chats.create(task.cwd.clone(), task.choice.clone());
            (task.last, task.last_chat) = (Some(SystemTime::now()), Some(chat.clone()));
            let message = Message { text: task.prompt.clone(), files: Vec::new() };
            if let Some(chat) = self.chats.get_mut(&chat) {
                chat.send(message);
            }
            format!("Started “{name}”. You find it in the list on the left.")
        };
        self.notify(text);
        self.save_tasks();
    }

    pub(super) fn save_tasks(&mut self) {
        let result = self.store.save_tasks(&self.tasks);
        self.report(result, "Your scheduled tasks could not be saved");
    }

    pub(super) fn save_prompts(&mut self) {
        let result = self.store.save_prompts(&self.prompts);
        self.report(result, "Your prompts could not be saved");
    }

    // ---- limits and versions ----

    fn warn_about_limits(&mut self, ctx: &Context) {
        // Without a way to say it, it waits until the user is back.
        if !self.settings.usage_warnings || !(self.had_focus || self.settings.notifications) {
            return;
        }
        let warnings = self.meters.warnings(&mut self.settings.warned);
        if warnings.is_empty() {
            return;
        }
        self.save_settings();
        let text = warnings.join("\n");
        if !self.had_focus {
            self.notifier.show(ctx, "Plan limit", &text, None);
        }
        self.notify(text);
    }

    /// Once a day if the user wants that, or right now for `by_user`.
    pub(super) fn look_for_update(&mut self, ctx: &Context, by_user: bool) {
        if let Some(looking) = &self.work.update {
            let by_user = by_user || looking.by_user;
            match looking.answer.try_recv() {
                Ok(answer) => {
                    self.work.update = None;
                    self.heard_about_update(answer, by_user);
                }
                Err(TryRecvError::Empty) => {}
                Err(TryRecvError::Disconnected) => self.work.update = None,
            }
            return;
        }
        let old = |at: SystemTime| at.elapsed().is_ok_and(|ago| ago > DAY);
        let due = self.settings.check_updates
            && self.settings.updates_checked.is_none_or(old)
            // Without a connection, it is tried again later.
            && self.work.tried_update.is_none_or(|at| at.elapsed() > Duration::from_secs(3600));
        if due || by_user {
            self.work.tried_update = Some(Instant::now());
            self.work.update = Some(Looking { answer: spawn(ctx, releases::newer), by_user });
        }
    }

    fn heard_about_update(&mut self, answer: Result<Option<String>, String>, by_user: bool) {
        match answer {
            Ok(version) => {
                let news = version.is_some() && version != self.settings.newer_version;
                let text = match &version {
                    Some(version) => format!("LLMDesk {version} is there. You can get it from the Settings page."),
                    None => "You have the newest version.".into(),
                };
                self.change_settings(|s| (s.newer_version, s.updates_checked) = (version, Some(SystemTime::now())));
                if news || by_user {
                    self.notify(text);
                }
            }
            Err(problem) if by_user => self.notify(problem),
            Err(_) => {}
        }
    }

    /// The choice for new tasks. A plain local model cannot work with files, but it can answer.
    pub(super) fn task_choice(&self) -> Choice {
        let choice = self.settings.choice.clone();
        if choice.provider == Provider::Local && choice.model.is_none() { Choice::default() } else { choice }
    }
}
