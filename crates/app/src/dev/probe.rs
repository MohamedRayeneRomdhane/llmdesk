//! Self-measurement. Expects the first tab to run `cmd.exe`.
//!
//! Steps: start-up time, idle cost, key-to-paint latency, then a burst of output.

use std::path::PathBuf;
use std::sync::Mutex;
use std::sync::atomic::Ordering;
use std::time::{Duration, Instant};

use llmdesk_term::{Session, ViewStats};

use super::PAINTING;

const SETTLE: Duration = Duration::from_secs(3);
const IDLE: Duration = Duration::from_secs(10);
const KEYS: usize = 60;
const KEY_GAP: Duration = Duration::from_millis(60);
const LOST: Duration = Duration::from_millis(500);

static MARKS: Mutex<Vec<(&'static str, f64)>> = Mutex::new(Vec::new());

/// Records how long after process creation a start-up stage was reached.
pub fn mark(name: &'static str) {
    MARKS.lock().unwrap().push((name, process::age().as_secs_f64() * 1e3));
}

enum Step {
    Settle(Instant),
    Idle { since: Instant, cpu: Duration, frames: u64 },
    Keys { sent: Option<(Instant, u64)>, next: Instant },
    Flood { since: Instant, cpu: Duration, frames: u64 },
    Done,
}

pub struct Probe {
    path: PathBuf,
    step: Step,
    frames: u64,
    terminal_ready: bool,
    report: Vec<(&'static str, f64)>,
    latencies: Vec<f64>,
    flood_frames: Vec<f64>,
}

impl Probe {
    pub fn new(path: PathBuf) -> Self {
        Self {
            path,
            step: Step::Settle(Instant::now()),
            frames: 0,
            terminal_ready: false,
            report: Vec::new(),
            latencies: Vec::new(),
            flood_frames: Vec::new(),
        }
    }

    pub fn frame(&mut self, ctx: &egui::Context, session: Option<&Session>, stats: ViewStats, cpu_usage: Option<f32>) {
        self.frames += 1;
        // Time to a painted window, then to a terminal that shows its first output.
        if self.frames == 2 {
            mark("startup_ms");
        }
        let Some(session) = session else {
            if self.frames < 2 {
                ctx.request_repaint();
            }
            return;
        };
        if !self.terminal_ready && stats.rows_rebuilt > 0 && !session.screen_text().trim().is_empty() {
            self.terminal_ready = true;
            mark("terminal_ready_ms");
        }
        let now = Instant::now();
        match &mut self.step {
            Step::Settle(since) => {
                let left = SETTLE.saturating_sub(since.elapsed());
                if self.frames < 2 {
                    ctx.request_repaint();
                } else if left.is_zero() {
                    self.report.append(&mut MARKS.lock().unwrap());
                    PAINTING.store(false, Ordering::Relaxed);
                    self.step = Step::Idle { since: now, cpu: process::cpu_time(), frames: self.frames };
                    ctx.request_repaint_after(IDLE);
                } else {
                    ctx.request_repaint_after(left);
                }
            }
            Step::Idle { since, cpu, frames } => {
                let left = IDLE.saturating_sub(since.elapsed());
                if !left.is_zero() {
                    return ctx.request_repaint_after(left);
                }
                PAINTING.store(true, Ordering::Relaxed);
                let wall = since.elapsed().as_secs_f64();
                self.report.push(("idle_cpu_percent_of_machine", process::percent(process::cpu_time() - *cpu, wall)));
                // The frame that ends the wait is the probe's own.
                self.report.push(("idle_frames", (self.frames - *frames - 1) as f64));
                let (private, working) = process::memory_mb();
                self.report.push(("idle_private_mb", private));
                self.report.push(("idle_working_set_mb", working));
                self.step = Step::Keys { sent: None, next: now };
                ctx.request_repaint();
            }
            Step::Keys { sent, next } => {
                if let Some((at, generation)) = sent
                    && stats.generation != *generation
                    && stats.rows_rebuilt > 0
                {
                    self.latencies.push(at.elapsed().as_secs_f64() * 1e3);
                    *sent = None;
                    *next = now + KEY_GAP;
                } else if sent.is_some_and(|(at, _)| at.elapsed() > LOST) {
                    // Its picture came together with that of something else.
                    *sent = None;
                }
                if self.latencies.len() == KEYS {
                    session.write(
                        b"\x1bcls & for /L %i in (1,1,12000) do @echo %i the quick brown fox jumps over\r".to_vec(),
                    );
                    self.step = Step::Flood { since: now, cpu: process::cpu_time(), frames: self.frames };
                } else if sent.is_none() && now >= *next {
                    *sent = Some((now, stats.generation));
                    session.write(b"x".to_vec());
                    ctx.request_repaint_after(LOST);
                } else if sent.is_none() {
                    ctx.request_repaint_after(*next - now);
                }
            }
            Step::Flood { since, cpu, frames } => {
                if let Some(usage) = cpu_usage {
                    self.flood_frames.push(usage as f64 * 1e3);
                }
                let wall = since.elapsed();
                if session.screen_text().contains("12000 the quick") || wall > Duration::from_secs(40) {
                    let used = process::cpu_time() - *cpu;
                    self.report.push(("flood_seconds", wall.as_secs_f64()));
                    self.report.push(("flood_fps", (self.frames - *frames) as f64 / wall.as_secs_f64()));
                    self.report.push(("flood_cpu_percent_of_machine", process::percent(used, wall.as_secs_f64())));
                    self.finish();
                    self.step = Step::Done;
                } else {
                    ctx.request_repaint_after(Duration::from_millis(50));
                }
            }
            Step::Done => {}
        }
    }

    fn finish(&mut self) {
        for (name, values) in [("key_to_paint_ms", &mut self.latencies), ("frame_cpu_ms", &mut self.flood_frames)] {
            values.sort_by(f64::total_cmp);
            let at = |q: f64| values.get(((values.len() as f64 - 1.0) * q) as usize).copied().unwrap_or(f64::NAN);
            let (p50, p95) = (at(0.5), at(0.95));
            self.report.push(if name == "frame_cpu_ms" { ("frame_cpu_p50_ms", p50) } else { ("key_p50_ms", p50) });
            self.report.push(if name == "frame_cpu_ms" { ("frame_cpu_p95_ms", p95) } else { ("key_p95_ms", p95) });
        }
        self.report.push(("end_private_mb", process::memory_mb().0));
        let body: Vec<String> = self.report.iter().map(|(k, v)| format!("  \"{k}\": {v:.3}")).collect();
        if let Err(error) = std::fs::write(&self.path, format!("{{\n{}\n}}\n", body.join(",\n"))) {
            eprintln!("cannot write {}: {error}", self.path.display());
        }
    }
}

#[cfg(windows)]
pub mod process {
    use std::mem::{size_of, zeroed};
    use std::time::Duration;

    use windows_sys::Win32::Foundation::FILETIME;
    use windows_sys::Win32::System::ProcessStatus::{
        GetProcessMemoryInfo, PROCESS_MEMORY_COUNTERS, PROCESS_MEMORY_COUNTERS_EX,
    };
    use windows_sys::Win32::System::SystemInformation::GetSystemTimePreciseAsFileTime;
    use windows_sys::Win32::System::Threading::{GetCurrentProcess, GetProcessTimes};

    fn duration(t: FILETIME) -> Duration {
        Duration::from_nanos((((t.dwHighDateTime as u64) << 32) | t.dwLowDateTime as u64) * 100)
    }

    /// Creation, kernel and user times.
    fn times() -> [Duration; 3] {
        // SAFETY: all pointers are valid for the duration of the call; the pseudo handle needs no close.
        unsafe {
            let [mut created, mut exited, mut kernel, mut user]: [FILETIME; 4] = zeroed();
            GetProcessTimes(GetCurrentProcess(), &mut created, &mut exited, &mut kernel, &mut user);
            [duration(created), duration(kernel), duration(user)]
        }
    }

    /// Time since Windows created this process, so loading the executable is included.
    pub fn age() -> Duration {
        // SAFETY: writes one FILETIME to a valid pointer.
        let now = unsafe {
            let mut now: FILETIME = zeroed();
            GetSystemTimePreciseAsFileTime(&mut now);
            duration(now)
        };
        now.saturating_sub(times()[0])
    }

    pub fn cpu_time() -> Duration {
        let [_, kernel, user] = times();
        kernel + user
    }

    /// Same scale as Task Manager: 100 means every logical processor is busy.
    pub fn percent(cpu: Duration, wall: f64) -> f64 {
        let processors = std::thread::available_parallelism().map_or(1, |n| n.get());
        cpu.as_secs_f64() / wall / processors as f64 * 100.0
    }

    /// Private bytes and working set.
    pub fn memory_mb() -> (f64, f64) {
        // SAFETY: the EX struct extends the base struct and its size is passed along.
        unsafe {
            let mut counters: PROCESS_MEMORY_COUNTERS_EX = zeroed();
            let size = size_of::<PROCESS_MEMORY_COUNTERS_EX>() as u32;
            GetProcessMemoryInfo(GetCurrentProcess(), (&raw mut counters).cast::<PROCESS_MEMORY_COUNTERS>(), size);
            let mb = |bytes: usize| bytes as f64 / 1_048_576.0;
            (mb(counters.PrivateUsage), mb(counters.WorkingSetSize))
        }
    }
}

#[cfg(not(windows))]
pub mod process {
    use std::time::Duration;

    pub fn age() -> Duration {
        Duration::ZERO
    }
    pub fn cpu_time() -> Duration {
        Duration::ZERO
    }
    pub fn percent(_: Duration, _: f64) -> f64 {
        f64::NAN
    }
    pub fn memory_mb() -> (f64, f64) {
        (f64::NAN, f64::NAN)
    }
}
