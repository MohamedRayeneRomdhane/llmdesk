//! A plain conversation with a model in Ollama.

use std::sync::{Arc, Mutex};

use serde_json::{Value, json};

use super::{Answer, Engine, Event, Message, Outbox, Request, Start, read_image};
use crate::models::Effort;
use crate::ollama::{self, Cancel};
use crate::paths;

/// Files up to this size become part of the message.
const LARGEST_FILE: u64 = 200 * 1024;

pub struct Local {
    model: String,
    think: Option<Value>,
    messages: Arc<Mutex<Vec<Value>>>,
    running: Option<Cancel>,
    out: Outbox,
}

impl Local {
    /// `history` holds what was said before: whether the user said it, and the text.
    pub fn start(options: &Start, history: Vec<(bool, String)>, out: Outbox) -> Result<Self, String> {
        let model = options.choice.model.clone().ok_or("Choose a local model first.")?;
        let think = options.choice.effort.map(|effort| match effort {
            Effort::Off => json!(false),
            Effort::On => json!(true),
            level => json!(level.id()),
        });
        let message = |(user, text): (bool, String)| json!({"role": role(user), "content": text});
        let messages = Arc::new(Mutex::new(history.into_iter().map(message).collect()));
        out.send(Event::Model(model.clone()));
        Ok(Self { model, think, messages, running: None, out })
    }
}

fn role(user: bool) -> &'static str {
    if user { "user" } else { "assistant" }
}

impl Engine for Local {
    fn send(&mut self, message: Message) {
        let mut words = message.text;
        let mut images = Vec::new();
        for file in &message.files {
            let name = paths::short_name(file);
            if let Some((_, data)) = read_image(file) {
                images.push(data);
                continue;
            }
            let small = std::fs::metadata(file).is_ok_and(|meta| meta.len() <= LARGEST_FILE);
            match small.then(|| std::fs::read_to_string(file).ok()).flatten() {
                Some(text) => words += &format!("\n\nFile {name}:\n```\n{text}\n```"),
                None => {
                    let error =
                        format!("{name} is too large or not a text file, so a local model cannot read it here.");
                    return self.out.send(Event::Done { tokens: 0, error: Some(error) });
                }
            }
        }
        let mut message = json!({"role": role(true), "content": words});
        if !images.is_empty() {
            message["images"] = json!(images);
        }
        let body = {
            let mut messages = self.messages.lock().unwrap();
            messages.push(message);
            let mut body = json!({"model": self.model, "messages": *messages});
            if let Some(think) = &self.think {
                body["think"] = think.clone();
            }
            body
        };

        let cancel = Cancel::default();
        self.running = Some(cancel.clone());
        let (messages, out, model) = (self.messages.clone(), self.out.clone(), self.model.clone());
        std::thread::spawn(move || {
            let (mut answer, mut tokens, mut used) = (String::new(), 0, 0);
            let mut thinking = false;
            let result = ollama::chat(&body, &cancel, |piece| {
                if !piece.message.thinking.is_empty() {
                    thinking = true;
                    out.send(Event::Thinking(piece.message.thinking));
                }
                if !piece.message.content.is_empty() {
                    if std::mem::take(&mut thinking) {
                        out.send(Event::TextEnd);
                    }
                    answer += &piece.message.content;
                    out.send(Event::Text(piece.message.content));
                }
                (tokens, used) = (piece.eval_count, piece.prompt_eval_count + piece.eval_count);
            });
            messages.lock().unwrap().push(json!({"role": role(false), "content": answer}));
            if used > 0 {
                let size = ollama::loaded_context(&model).unwrap_or_default();
                out.send(Event::Context { used, size: size.into() });
            }
            let error = result.err().filter(|_| !cancel.is_cancelled());
            out.send(Event::Done { tokens, error });
        });
    }

    fn answer(&mut self, _request: &Request, _answer: Answer) {}

    fn interrupt(&mut self) {
        if let Some(running) = self.running.take() {
            running.cancel();
        }
    }
}

impl Drop for Local {
    fn drop(&mut self) {
        self.interrupt();
    }
}
