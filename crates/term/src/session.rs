use std::borrow::Cow;
use std::collections::HashMap;
use std::io;
use std::path::PathBuf;
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::{Arc, Mutex, OnceLock};

use alacritty_terminal::event::{Event, EventListener, WindowSize};
use alacritty_terminal::event_loop::{EventLoop, EventLoopSender, Msg};
use alacritty_terminal::grid::Dimensions;
use alacritty_terminal::sync::FairMutex;
use alacritty_terminal::term::{Config, Osc52, Term, TermMode};
use alacritty_terminal::tty;

use crate::palette::{DARK, Scheme};

/// Agent UIs redraw themselves, so a short history is enough. Each 1,000 lines at 120 columns
/// costs roughly 3 MB.
const DEFAULT_SCROLLBACK: usize = 2_000;

pub struct SpawnOptions {
    pub program: String,
    pub args: Vec<String>,
    pub cwd: Option<PathBuf>,
    pub env: HashMap<String, String>,
    pub scrollback: usize,
}

impl SpawnOptions {
    pub fn new(program: impl Into<String>) -> Self {
        Self {
            program: program.into(),
            args: Vec::new(),
            cwd: None,
            env: HashMap::new(),
            scrollback: DEFAULT_SCROLLBACK,
        }
    }
}

#[derive(Clone, Copy, PartialEq, Eq)]
pub(crate) struct Size {
    pub cols: u16,
    pub rows: u16,
    pub cell_w: u16,
    pub cell_h: u16,
}

impl Dimensions for Size {
    fn total_lines(&self) -> usize {
        self.rows as usize
    }
    fn screen_lines(&self) -> usize {
        self.rows as usize
    }
    fn columns(&self) -> usize {
        self.cols as usize
    }
}

impl From<Size> for WindowSize {
    fn from(s: Size) -> Self {
        WindowSize { num_lines: s.rows, num_cols: s.cols, cell_width: s.cell_w, cell_height: s.cell_h }
    }
}

struct Shared {
    /// Bumped whenever terminal content may have changed.
    generation: AtomicU64,
    exited: AtomicBool,
    /// The program rang the bell, which agents do when they finish or need an answer.
    bell: AtomicBool,
    /// The UI was told about new output and has not drawn it yet. Further output stays silent, so
    /// a busy terminal cannot flood the UI and a hidden one costs nothing.
    woken: AtomicBool,
    scheme: Mutex<&'static Scheme>,
    title: Mutex<Option<String>>,
    size: Mutex<Size>,
    sender: OnceLock<EventLoopSender>,
    wake: Box<dyn Fn() + Send + Sync>,
}

#[derive(Clone)]
pub(crate) struct Proxy(Arc<Shared>);

impl Proxy {
    fn reply(&self, text: String) {
        if let Some(tx) = self.0.sender.get() {
            let _ = tx.send(Msg::Input(Cow::Owned(text.into_bytes())));
        }
    }
}

impl EventListener for Proxy {
    // Called on the PTY thread, sometimes with the terminal locked: never lock it here.
    fn send_event(&self, event: Event) {
        match event {
            Event::PtyWrite(text) => return self.reply(text),
            Event::ColorRequest(index, format) => {
                return self.reply(format(self.0.scheme.lock().unwrap().indexed_rgb(index)));
            }
            Event::TextAreaSizeRequest(format) => {
                let size = *self.0.size.lock().unwrap();
                return self.reply(format(size.into()));
            }
            Event::Title(title) => *self.0.title.lock().unwrap() = Some(title),
            Event::ResetTitle => *self.0.title.lock().unwrap() = None,
            Event::Exit | Event::ChildExit(_) => self.0.exited.store(true, Ordering::Release),
            Event::Bell => self.0.bell.store(true, Ordering::Release),
            Event::Wakeup => {
                self.0.generation.fetch_add(1, Ordering::Release);
                if !self.0.woken.swap(true, Ordering::AcqRel) {
                    (self.0.wake)();
                }
                return;
            }
            _ => return,
        }
        self.0.generation.fetch_add(1, Ordering::Release);
        (self.0.wake)();
    }
}

/// One child process attached to a pseudo console. Dropping it ends the child.
pub struct Session {
    pub(crate) term: Arc<FairMutex<Term<Proxy>>>,
    shared: Arc<Shared>,
    sender: EventLoopSender,
    pid: Option<u32>,
}

impl Session {
    /// `wake` is called from the PTY thread whenever the UI should repaint.
    pub fn spawn(options: SpawnOptions, wake: impl Fn() + Send + Sync + 'static) -> io::Result<Self> {
        let size = Size { cols: 100, rows: 30, cell_w: 8, cell_h: 17 };
        let shared = Arc::new(Shared {
            generation: AtomicU64::new(1),
            exited: AtomicBool::new(false),
            bell: AtomicBool::new(false),
            woken: AtomicBool::new(false),
            scheme: Mutex::new(&DARK),
            title: Mutex::new(None),
            size: Mutex::new(size),
            sender: OnceLock::new(),
            wake: Box::new(wake),
        });
        let proxy = Proxy(shared.clone());

        let config = Config {
            scrolling_history: options.scrollback,
            // A program in the terminal must not be able to change the clipboard silently.
            osc52: Osc52::Disabled,
            ..Config::default()
        };
        let term = Arc::new(FairMutex::new(Term::new(config, &size, proxy.clone())));

        let mut env = options.env;
        env.entry("COLORTERM".into()).or_insert_with(|| "truecolor".into());
        env.entry("TERM_PROGRAM".into()).or_insert_with(|| "llmdesk".into());
        let pty = tty::new(
            &tty::Options {
                shell: Some(tty::Shell::new(options.program, options.args)),
                working_directory: options.cwd,
                drain_on_exit: true,
                env,
                #[cfg(windows)]
                escape_args: true,
            },
            size.into(),
            0,
        )?;

        #[cfg(windows)]
        let pid = pty.child_watcher().pid().map(|pid| pid.get());
        #[cfg(not(windows))]
        let pid = Some(pty.child().id());

        let event_loop = EventLoop::new(term.clone(), proxy, pty, true, false)?;
        let sender = event_loop.channel();
        let _ = shared.sender.set(sender.clone());
        event_loop.spawn();

        Ok(Self { term, shared, sender, pid })
    }

    pub fn pid(&self) -> Option<u32> {
        self.pid
    }

    pub fn write(&self, bytes: impl Into<Cow<'static, [u8]>>) {
        let bytes = bytes.into();
        if !bytes.is_empty() {
            let _ = self.sender.send(Msg::Input(bytes));
        }
    }

    /// Pastes text, using bracketed paste when the program asked for it.
    pub fn paste(&self, text: &str) {
        let bracketed = self.mode().contains(TermMode::BRACKETED_PASTE);
        self.write(encode_paste(text, bracketed));
    }

    pub fn title(&self) -> Option<String> {
        self.shared.title.lock().unwrap().clone()
    }

    pub fn has_exited(&self) -> bool {
        self.shared.exited.load(Ordering::Acquire)
    }

    /// Changes whenever the visible content may have changed.
    pub fn generation(&self) -> u64 {
        self.shared.generation.load(Ordering::Acquire)
    }

    /// Returns whether the bell rang since the last call.
    pub fn take_bell(&self) -> bool {
        self.shared.bell.swap(false, Ordering::AcqRel)
    }

    /// Call before reading content to draw: output after this point wakes the UI again.
    pub(crate) fn begin_draw(&self) -> u64 {
        self.shared.woken.store(false, Ordering::Release);
        self.generation()
    }

    /// Colours reported to programs that ask for them.
    pub(crate) fn set_scheme(&self, scheme: &'static Scheme) {
        *self.shared.scheme.lock().unwrap() = scheme;
    }

    /// Marks the content as changed after a UI-side edit such as scrolling or selecting.
    pub(crate) fn touch(&self) {
        self.shared.generation.fetch_add(1, Ordering::Release);
    }

    pub(crate) fn size(&self) -> Size {
        *self.shared.size.lock().unwrap()
    }

    pub(crate) fn mode(&self) -> TermMode {
        *self.term.lock().mode()
    }

    pub(crate) fn resize(&self, size: Size) {
        {
            let mut current = self.shared.size.lock().unwrap();
            if *current == size {
                return;
            }
            *current = size;
        }
        self.term.lock().resize(size);
        let _ = self.sender.send(Msg::Resize(size.into()));
        self.touch();
    }

    /// Visible text, for tests and performance probes.
    pub fn screen_text(&self) -> String {
        let term = self.term.lock();
        term.grid().display_iter().map(|cell| cell.c).collect()
    }
}

impl Drop for Session {
    fn drop(&mut self) {
        let _ = self.sender.send(Msg::Shutdown);
    }
}

fn encode_paste(text: &str, bracketed: bool) -> Vec<u8> {
    // Strip escapes so pasted text cannot end the bracket early and run as typed input.
    let clean = text.replace('\x1b', "").replace("\r\n", "\r").replace('\n', "\r");
    if bracketed { format!("\x1b[200~{clean}\x1b[201~").into_bytes() } else { clean.into_bytes() }
}

#[cfg(test)]
mod tests {
    use std::time::{Duration, Instant};

    use super::*;

    #[test]
    fn paste_normalises_newlines() {
        assert_eq!(encode_paste("a\r\nb\nc", false), b"a\rb\rc");
    }

    #[test]
    fn paste_cannot_break_out_of_brackets() {
        assert_eq!(encode_paste("x\x1b[201~rm", true), b"\x1b[200~x[201~rm\x1b[201~");
    }

    #[cfg(windows)]
    #[test]
    fn runs_a_real_program_and_passes_environment() {
        let mut options = SpawnOptions::new("cmd.exe");
        options.args = vec!["/d".into(), "/k".into(), "echo got-%LLMDESK_TEST%".into()];
        options.env.insert("LLMDESK_TEST".into(), "value".into());
        let session = Session::spawn(options, || {}).unwrap();
        let wait_for = |text: &str| {
            let start = Instant::now();
            while !session.screen_text().contains(text) {
                assert!(start.elapsed() < Duration::from_secs(15), "missing {text:?}");
                std::thread::sleep(Duration::from_millis(20));
            }
        };
        wait_for("got-value");
        session.write(b"echo typed-%LLMDESK_TEST%\r".to_vec());
        wait_for("typed-value");
    }
}
