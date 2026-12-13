//! The models of all providers, and longer jobs with local ones.

use std::collections::{HashMap, HashSet};
use std::path::{Path, PathBuf};
use std::sync::mpsc::{self, Receiver, Sender};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use egui::Context;
use llmdesk_core::chat::{Provider, SlashCommand};
use llmdesk_core::models::{self, Effort, Model};
use llmdesk_core::ollama::{self, Cancel, Catalog, LocalModel, Progress};
use llmdesk_core::{files, hardware};

/// How often the list of local models is read again while it is on screen.
const EVERY: Duration = Duration::from_secs(3);

pub enum JobKind {
    Download,
    Load,
    Unload,
    Prepare,
    Delete,
    Measure,
}

pub struct Job {
    pub kind: JobKind,
    pub model: String,
    pub progress: Progress,
    /// Bytes per second of a download.
    pub speed: f32,
    pub cancel: Cancel,
    sample: (Instant, u64),
}

enum News {
    Local(Result<Vec<LocalModel>, String>),
    Gemini(Result<Vec<Model>, String>),
    Progress(u64, Progress),
    Done(u64, Result<Option<f32>, String>),
}

pub struct Models {
    pub claude: Vec<Model>,
    pub gemini: Vec<Model>,
    pub gemini_problem: Option<String>,
    pub local: Vec<LocalModel>,
    pub local_problem: Option<String>,
    /// The list has been read at least once.
    pub local_known: bool,
    pub jobs: Vec<(u64, Job)>,
    /// What went wrong last.
    pub job_problem: Option<String>,
    /// Measured tokens per second.
    pub speeds: HashMap<String, f32>,
    pub commands: HashMap<Provider, Vec<SlashCommand>>,
    pub graphics: Option<u64>,
    pub memory: Option<u64>,
    catalog: Arc<Mutex<Catalog>>,
    sender: Sender<News>,
    news: Receiver<News>,
    reading: bool,
    read_at: Option<Instant>,
    gemini_asked: bool,
    next_job: u64,
}

impl Models {
    pub fn new() -> Self {
        let (sender, news) = mpsc::channel();
        Self {
            claude: models::claude(),
            gemini: Vec::new(),
            gemini_problem: None,
            local: Vec::new(),
            local_problem: None,
            local_known: false,
            jobs: Vec::new(),
            job_problem: None,
            speeds: HashMap::new(),
            commands: HashMap::new(),
            graphics: hardware::graphics_memory(),
            memory: hardware::main_memory(),
            catalog: Arc::default(),
            sender,
            news,
            reading: false,
            read_at: None,
            gemini_asked: false,
            next_job: 0,
        }
    }

    /// Call while a list of models is on screen. Reads what is missing or old.
    pub fn wanted(&mut self, ctx: &Context) {
        if !self.gemini_asked {
            self.gemini_asked = true;
            let (sender, ctx) = (self.sender.clone(), ctx.clone());
            std::thread::spawn(move || {
                let _ = sender.send(News::Gemini(models::antigravity()));
                ctx.request_repaint();
            });
        }
        if !self.reading && self.read_at.is_none_or(|at| at.elapsed() >= EVERY) {
            self.read_local(ctx);
        }
        ctx.request_repaint_after(EVERY);
    }

    fn read_local(&mut self, ctx: &Context) {
        self.reading = true;
        let (sender, ctx, catalog) = (self.sender.clone(), ctx.clone(), self.catalog.clone());
        std::thread::spawn(move || {
            let list = catalog.lock().unwrap_or_else(|poisoned| poisoned.into_inner()).refresh();
            let _ = sender.send(News::Local(list));
            ctx.request_repaint();
        });
    }

    pub fn poll(&mut self, ctx: &Context) {
        while let Ok(news) = self.news.try_recv() {
            match news {
                News::Local(list) => {
                    (self.reading, self.read_at, self.local_known) = (false, Some(Instant::now()), true);
                    match list {
                        Ok(list) => (self.local, self.local_problem) = (list, None),
                        Err(problem) => (self.local, self.local_problem) = (Vec::new(), Some(problem)),
                    }
                }
                News::Gemini(Ok(list)) => (self.gemini, self.gemini_problem) = (list, None),
                News::Gemini(Err(problem)) => self.gemini_problem = Some(problem),
                News::Progress(id, progress) => {
                    if let Some((_, job)) = self.jobs.iter_mut().find(|(known, _)| *known == id) {
                        let seconds = job.sample.0.elapsed().as_secs_f32();
                        if seconds >= 1.0 {
                            job.speed = progress.completed.saturating_sub(job.sample.1) as f32 / seconds;
                            job.sample = (Instant::now(), progress.completed);
                        }
                        job.progress = progress;
                    }
                }
                News::Done(id, result) => {
                    let Some(at) = self.jobs.iter().position(|(known, _)| *known == id) else { continue };
                    let (_, job) = self.jobs.remove(at);
                    match result {
                        Ok(Some(speed)) => drop(self.speeds.insert(job.model, speed)),
                        Ok(None) => {}
                        Err(problem) if !job.cancel.is_cancelled() => self.job_problem = Some(problem),
                        Err(_) => {}
                    }
                    self.read_local(ctx);
                }
            }
        }
    }

    pub fn busy(&self, model: &str) -> Option<&Job> {
        self.jobs.iter().map(|(_, job)| job).find(|job| job.model == model)
    }

    pub fn start(&mut self, ctx: &Context, kind: JobKind, model: &str) {
        if self.busy(model).is_some() {
            return;
        }
        self.job_problem = None;
        self.next_job += 1;
        let (id, sender, ctx, name) = (self.next_job, self.sender.clone(), ctx.clone(), model.to_owned());
        let cancel = Cancel::default();
        let run: Box<dyn FnOnce() -> Result<Option<f32>, String> + Send> = match kind {
            JobKind::Download => {
                let (sender, ctx, cancel) = (sender.clone(), ctx.clone(), cancel.clone());
                Box::new(move || {
                    let mut last = Instant::now();
                    ollama::pull(&name, &cancel, |progress| {
                        // Progress arrives far more often than anyone can read.
                        if last.elapsed() > Duration::from_millis(250) || progress.total == 0 {
                            last = Instant::now();
                            let _ = sender.send(News::Progress(id, progress));
                            ctx.request_repaint();
                        }
                    })
                    .map(|()| None)
                })
            }
            JobKind::Load => Box::new(move || ollama::load(&name).map(|()| None)),
            JobKind::Unload => Box::new(move || ollama::unload(&name).map(|()| None)),
            JobKind::Delete => Box::new(move || ollama::delete(&name).map(|()| None)),
            JobKind::Measure => Box::new(move || ollama::measure(&name).map(Some)),
            JobKind::Prepare => {
                let model = self.local.iter().find(|local| local.name == model).cloned();
                Box::new(move || ollama::prepare(&model.ok_or("The model is gone.")?).map(|_| None))
            }
        };
        std::thread::spawn(move || {
            let _ = sender.send(News::Done(id, run()));
            ctx.request_repaint();
        });
        let sample = (Instant::now(), 0);
        let job = Job { kind, model: model.to_owned(), progress: Progress::default(), speed: 0.0, cancel, sample };
        self.jobs.push((id, job));
    }

    /// Effort levels of a model, empty when it has no such setting.
    pub fn efforts(&self, provider: Provider, model: Option<&str>) -> Vec<Effort> {
        let of = |list: &[Model]| {
            let found = model.and_then(|id| list.iter().find(|model| model.id == id));
            found.or(list.first()).map(|model| model.efforts.clone()).unwrap_or_default()
        };
        match provider {
            Provider::Claude => of(&self.claude),
            Provider::Antigravity => of(&self.gemini),
            Provider::Local => {
                let found = self.local.iter().find(|local| Some(local.name.as_str()) == model);
                found.map(|local| local.thinking.clone()).unwrap_or_default()
            }
        }
    }

    pub fn name(&self, provider: Provider, model: Option<&str>) -> String {
        let list = match provider {
            Provider::Claude => &self.claude,
            Provider::Antigravity => &self.gemini,
            Provider::Local => return model.unwrap_or("Choose a model").trim_end_matches(":latest").to_owned(),
        };
        let found = model.and_then(|id| list.iter().find(|model| model.id == id));
        match (found, model) {
            (Some(found), _) => found.name.clone(),
            (None, Some(model)) => models::display_name(model),
            (None, None) => format!("{} default", provider.label()),
        }
    }

    /// How well a local model fits this computer.
    pub fn fit(&self, size: u64) -> Fit {
        // The conversation and the driver need room too.
        let usable = |memory: Option<u64>, share: f64| memory.map(|memory| (memory as f64 * share) as u64);
        match (usable(self.graphics, 0.85), usable(self.memory, 0.75)) {
            (Some(graphics), _) if size <= graphics => Fit::Fast,
            (graphics, Some(memory)) if size <= memory + graphics.unwrap_or(0) => Fit::Slow,
            (None, None) => Fit::Fast,
            _ => Fit::TooLarge,
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Fit {
    Fast,
    /// Runs partly on the processor.
    Slow,
    TooLarge,
}

/// The files of projects, for finding them by name.
#[derive(Default)]
pub struct FileIndex {
    lists: HashMap<PathBuf, (Instant, Arc<Vec<String>>)>,
    reading: HashSet<PathBuf>,
    pending: Vec<Receiver<(PathBuf, Vec<String>)>>,
}

impl FileIndex {
    /// The known list, which may be empty or a little old while a new one is read.
    pub fn of(&mut self, ctx: &Context, root: &Path) -> Arc<Vec<String>> {
        let lists = &mut self.lists;
        let reading = &mut self.reading;
        self.pending.retain(|pending| match pending.try_recv() {
            Ok((root, list)) => {
                reading.remove(&root);
                lists.insert(root, (Instant::now(), Arc::new(list)));
                false
            }
            Err(mpsc::TryRecvError::Empty) => true,
            Err(mpsc::TryRecvError::Disconnected) => false,
        });
        let known = self.lists.get(root);
        let old = known.is_none_or(|(at, _)| at.elapsed() > Duration::from_secs(20));
        let list = known.map(|(_, list)| list.clone()).unwrap_or_default();
        if old && self.reading.insert(root.to_owned()) {
            let (sender, pending) = mpsc::channel();
            let (root, ctx) = (root.to_owned(), ctx.clone());
            std::thread::spawn(move || {
                let list = files::list(&root);
                let _ = sender.send((root, list));
                ctx.request_repaint();
            });
            self.pending.push(pending);
        }
        list
    }
}
