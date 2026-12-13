use std::collections::VecDeque;
use std::path::PathBuf;
use std::time::{Duration, Instant};

use egui::{Context, Event, Key, Modifiers, PointerButton, Pos2, RawInput, ScreenshotCallback, ViewportCommand, pos2};

/// One step per line, `#` starts a comment:
/// `wait MS`, `key Ctrl+Shift+T`, `type TEXT`, `move X Y`, `click X Y`, `rightclick X Y`, `ctrlclick X Y`,
/// `drag X1 Y1 X2 Y2`, `wheel LINES`, `expect TEXT` (in a visible terminal), `shot FILE`,
/// `stats` (memory, and time per frame since the last one), `blur`, `focus`, `notify` (about the first running session), `close`.
pub struct Script {
    steps: VecDeque<String>,
    /// Input for the coming frames, one batch per frame.
    queue: VecDeque<Vec<Event>>,
    pointer: Pos2,
    modifiers: Modifiers,
    sent: Modifiers,
    focused: bool,
    pub notify: bool,
    resume_at: Instant,
    expecting: Option<(String, Instant)>,
    frames: Vec<f32>,
}

impl Script {
    pub fn load(path: &str) -> Self {
        let text = std::fs::read_to_string(path).expect("the script can be read");
        let steps = text.lines().map(str::trim).filter(|l| !l.is_empty() && !l.starts_with('#'));
        Self {
            steps: steps.map(str::to_owned).collect(),
            queue: VecDeque::new(),
            pointer: Pos2::ZERO,
            modifiers: Modifiers::NONE,
            sent: Modifiers::NONE,
            focused: true,
            notify: false,
            resume_at: Instant::now() + Duration::from_millis(500),
            expecting: None,
            frames: Vec::new(),
        }
    }

    pub fn inject(&mut self, _ctx: &Context, input: &mut RawInput) {
        input.focused = self.focused;
        // Any event makes the window paint again, so there must be none without a reason.
        let sent = std::mem::replace(&mut self.sent, self.modifiers);
        input.events = if sent == self.modifiers { Vec::new() } else { vec![Event::ModifiersChanged(self.modifiers)] };
        input.events.extend(self.queue.pop_front().unwrap_or_default());
    }

    pub fn after_frame(&mut self, ctx: &Context, cpu: Option<f32>, visible_text: impl Fn() -> String) {
        self.frames.extend(cpu.map(|seconds| seconds * 1000.0));
        if !self.queue.is_empty() {
            return ctx.request_repaint();
        }
        self.modifiers = Modifiers::NONE;
        if let Some((text, since)) = &self.expecting {
            if visible_text().contains(text.as_str()) {
                println!("ok: saw {text:?} after {} ms", since.elapsed().as_millis());
            } else if since.elapsed() > Duration::from_secs(30) {
                println!("FAILED: never saw {text:?} in:\n{}", visible_text());
            } else {
                return ctx.request_repaint_after(Duration::from_millis(50));
            }
            self.expecting = None;
        }
        let left = self.resume_at.saturating_duration_since(Instant::now());
        if !left.is_zero() {
            return ctx.request_repaint_after(left);
        }
        if let Some(step) = self.steps.pop_front() {
            self.run(ctx, &step);
            ctx.request_repaint();
        }
    }

    fn run(&mut self, ctx: &Context, step: &str) {
        let (name, rest) = step.split_once(' ').unwrap_or((step, ""));
        let numbers: Vec<f32> = rest.split_whitespace().filter_map(|n| n.parse().ok()).collect();
        let at = |i: usize| pos2(numbers[i], numbers[i + 1]);
        match name {
            "wait" => self.resume_at = Instant::now() + Duration::from_millis(numbers[0] as u64),
            "key" => self.key(rest),
            "type" => rest.chars().for_each(|c| self.queue.push_back(vec![Event::Text(c.into())])),
            "move" => self.move_to(at(0)),
            "click" => self.click(at(0), PointerButton::Primary),
            "ctrlclick" => {
                self.modifiers = Modifiers::CTRL | Modifiers::COMMAND;
                self.click(at(0), PointerButton::Primary);
            }
            "rightclick" => self.click(at(0), PointerButton::Secondary),
            "drag" => {
                self.move_to(at(0));
                self.button(PointerButton::Primary, true);
                (1..=8).for_each(|i| self.move_to(at(0).lerp(at(2), i as f32 / 8.0)));
                self.button(PointerButton::Primary, false);
            }
            "wheel" => self.queue.push_back(vec![Event::MouseWheel {
                unit: egui::MouseWheelUnit::Line,
                delta: egui::vec2(0.0, numbers[0]),
                phase: egui::TouchPhase::Move,
                source: egui::MouseWheelSource::Wheel,
                modifiers: Modifiers::NONE,
            }]),
            "expect" => self.expecting = Some((rest.to_owned(), Instant::now())),
            "shot" => {
                let path = PathBuf::from(rest);
                let save = move |image: std::sync::Arc<egui::ColorImage>| save_png(&path, &image);
                ctx.send_viewport_cmd(ViewportCommand::Screenshot(ScreenshotCallback::new(save)));
                self.resume_at = Instant::now() + Duration::from_millis(200);
            }
            "stats" => {
                let mut frames = std::mem::take(&mut self.frames);
                frames.sort_by(f32::total_cmp);
                let at = |share: f32| frames.get((frames.len() as f32 * share) as usize).copied().unwrap_or_default();
                let (half, most, worst) = (at(0.5), at(0.95), frames.last().copied().unwrap_or_default());
                let memory = super::probe::process::memory_mb().0;
                println!("stats: {memory:.0} MB, {} frames, {half:.2} / {most:.2} / {worst:.2} ms", frames.len());
            }
            "notify" => self.notify = true,
            "blur" => self.focused = false,
            "focus" => self.focused = true,
            "close" => ctx.send_viewport_cmd(ViewportCommand::Close),
            other => panic!("unknown step {other:?}"),
        }
    }

    fn key(&mut self, combo: &str) {
        let mut parts: Vec<&str> = combo.split('+').collect();
        let key = Key::from_name(parts.pop().unwrap()).unwrap_or_else(|| panic!("unknown key in {combo:?}"));
        for part in parts {
            self.modifiers |= match part {
                "Ctrl" => Modifiers::CTRL | Modifiers::COMMAND,
                "Shift" => Modifiers::SHIFT,
                "Alt" => Modifiers::ALT,
                other => panic!("unknown modifier {other:?}"),
            };
        }
        let modifiers = self.modifiers;
        let event = |pressed| Event::Key { key, physical_key: None, pressed, repeat: false, modifiers };
        self.queue.extend([vec![event(true)], vec![event(false)]]);
    }

    fn move_to(&mut self, pos: Pos2) {
        self.pointer = pos;
        self.queue.push_back(vec![Event::PointerMoved(pos)]);
    }

    fn button(&mut self, button: PointerButton, pressed: bool) {
        let (pos, modifiers) = (self.pointer, Modifiers::NONE);
        self.queue.push_back(vec![Event::PointerButton { pos, button, pressed, modifiers }]);
    }

    fn click(&mut self, pos: Pos2, button: PointerButton) {
        self.move_to(pos);
        self.button(button, true);
        self.button(button, false);
    }
}

fn save_png(path: &PathBuf, image: &egui::ColorImage) {
    let file = std::fs::File::create(path).expect("the screenshot can be written");
    let mut encoder = png::Encoder::new(file, image.width() as u32, image.height() as u32);
    encoder.set_color(png::ColorType::Rgba);
    let mut writer = encoder.write_header().unwrap();
    writer.write_image_data(image.as_raw()).unwrap();
    println!("shot: {}", path.display());
}
