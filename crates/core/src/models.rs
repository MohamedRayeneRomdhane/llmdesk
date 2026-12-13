//! Models and thinking effort of the cloud providers.

use serde::{Deserialize, Serialize};

use crate::launch::Kind;
use crate::{antigravity, process};

/// How long a model may think. Local models often only know on and off.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Effort {
    Off,
    On,
    Low,
    Medium,
    High,
    XHigh,
    Max,
}

impl Effort {
    pub const LEVELS: [Self; 5] = [Self::Low, Self::Medium, Self::High, Self::XHigh, Self::Max];
    const ALL: [Self; 7] = [Self::Off, Self::On, Self::Low, Self::Medium, Self::High, Self::XHigh, Self::Max];

    /// As the command line tools spell it.
    pub fn id(self) -> &'static str {
        match self {
            Self::Off => "off",
            Self::On => "on",
            Self::Low => "low",
            Self::Medium => "medium",
            Self::High => "high",
            Self::XHigh => "xhigh",
            Self::Max => "max",
        }
    }

    pub fn label(self) -> &'static str {
        match self {
            Self::Off => "Off",
            Self::On => "On",
            Self::Low => "Low",
            Self::Medium => "Medium",
            Self::High => "High",
            Self::XHigh => "Extra high",
            Self::Max => "Maximum",
        }
    }

    pub fn parse(id: &str) -> Option<Self> {
        Self::ALL.into_iter().find(|effort| effort.id() == id)
    }
}

#[derive(Clone, Debug, PartialEq)]
pub struct Model {
    /// What the provider's tool accepts, without the effort.
    pub id: String,
    pub name: String,
    /// Empty when the model has no such setting.
    pub efforts: Vec<Effort>,
}

/// Claude Code has no command that lists models. These names always mean the newest of each family,
/// and all of them support every effort level.
pub fn claude() -> Vec<Model> {
    let model = |id: &str, name: &str| Model { id: id.into(), name: name.into(), efforts: Effort::LEVELS.into() };
    vec![model("fable", "Fable"), model("opus", "Opus"), model("sonnet", "Sonnet"), model("haiku", "Haiku")]
}

/// Asks `agy`, which takes a moment. Only after the user finished its setup.
pub fn antigravity() -> Result<Vec<Model>, String> {
    if !antigravity::is_set_up() {
        return Err("Open Antigravity once and finish its setup to choose a model.".into());
    }
    let program = Kind::Antigravity.program().ok_or("Antigravity was not found.")?;
    let output = process::quiet(&program).arg("models").output().map_err(|error| error.to_string())?;
    let models = parse_antigravity(&String::from_utf8_lossy(&output.stdout));
    if models.is_empty() { Err("Antigravity did not list any models.".into()) } else { Ok(models) }
}

/// Lines of `id<TAB>name`, where the effort is part of both.
fn parse_antigravity(text: &str) -> Vec<Model> {
    group_efforts(text.lines().filter_map(|line| line.trim().split_once('\t')))
}

/// Joins models that differ only in their effort. Takes ids and names.
pub fn group_efforts<'a>(list: impl Iterator<Item = (&'a str, &'a str)>) -> Vec<Model> {
    let mut models: Vec<Model> = Vec::new();
    for (id, name) in list {
        let (id, effort) = split_effort(id);
        let name = if effort.is_some() { name.split(" (").next().unwrap_or(name) } else { name };
        match models.iter_mut().find(|model| model.id == id) {
            Some(model) => model.efforts.extend(effort),
            None => models.push(Model { id: id.into(), name: name.into(), efforts: effort.into_iter().collect() }),
        }
    }
    models.iter_mut().for_each(|model| model.efforts.sort());
    models
}

/// `gemini-4-hydrogen-high` is the model `gemini-4-hydrogen` with high effort.
pub fn split_effort(id: &str) -> (&str, Option<Effort>) {
    match id.rsplit_once('-').and_then(|(model, effort)| Some((model, Effort::parse(effort)?))) {
        Some((model, effort)) => (model, Some(effort)),
        None => (id, None),
    }
}

/// `claude-opus-5-5` becomes "Opus 5.5". Names of unknown shape stay as they are.
pub fn display_name(id: &str) -> String {
    let words: Vec<&str> = match id.strip_prefix("claude-") {
        // The last part can be a release date.
        Some(rest) => rest.split('-').filter(|part| part.len() < 8 || part.parse::<u32>().is_err()).collect(),
        None if id.starts_with("gemini-") => split_effort(id).0.split('-').collect(),
        None => return claude().into_iter().find(|model| model.id == id).map_or_else(|| id.to_owned(), |m| m.name),
    };
    let mut name = String::new();
    let mut after_number = false;
    for word in words {
        let number = word.starts_with(|c: char| c.is_ascii_digit());
        let mut letters = word.chars();
        let first = letters.next().map(|c| c.to_ascii_uppercase());
        if !name.is_empty() {
            name.push(if number && after_number { '.' } else { ' ' });
        }
        name.extend(first);
        name.push_str(letters.as_str());
        after_number = number;
    }
    name
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn names_are_readable() {
        assert_eq!(display_name("claude-opus-5-5"), "Opus 5.5");
        assert_eq!(display_name("claude-haiku-4-5-20251001"), "Haiku 4.5");
        assert_eq!(display_name("gemini-4-hydrogen-xhigh"), "Gemini 4 Hydrogen");
        assert_eq!(display_name("qwen3:0.6b"), "qwen3:0.6b");
        assert_eq!(display_name("opus"), "Opus");
    }

    #[test]
    fn antigravity_models_are_grouped_by_effort() {
        let text = "Fetching available models...\ngemini-4-high\tGemini 4 (High)\ngemini-4-xhigh\tGemini 4 (XHigh)\n\
                    gemini-4-low\tGemini 4 (Low)\nother\tOther (Preview)\n";
        let models = parse_antigravity(text);
        assert_eq!(models.len(), 2);
        assert_eq!((models[0].id.as_str(), models[0].name.as_str()), ("gemini-4", "Gemini 4"));
        assert_eq!(models[0].efforts, [Effort::Low, Effort::High, Effort::XHigh]);
        assert_eq!((models[1].name.as_str(), models[1].efforts.len()), ("Other (Preview)", 0));
    }
}
