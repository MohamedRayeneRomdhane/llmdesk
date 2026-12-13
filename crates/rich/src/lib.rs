//! Text as assistants write it: Markdown with highlighted code and formulas.
//!
//! Parsing and layout happen when text changes. Drawing an unchanged document only looks up what
//! egui already laid out, so long conversations scroll smoothly.

pub mod code;
mod document;
mod math;
mod parse;

use egui::{Color32, FontFamily, FontId};

pub use document::{Document, Part};

/// Colours and sizes. Compared by address, so keep one per theme.
#[derive(Debug, PartialEq)]
pub struct Palette {
    pub text: Color32,
    pub dim: Color32,
    pub link: Color32,
    pub line: Color32,
    /// Behind code.
    pub well: Color32,
    pub keyword: Color32,
    pub string: Color32,
    pub number: Color32,
    pub comment: Color32,
    pub function: Color32,
    pub type_name: Color32,
}

#[derive(Clone, Copy)]
pub struct Style {
    pub palette: &'static Palette,
    pub size: f32,
}

impl Style {
    fn is_same(&self, other: &Self) -> bool {
        std::ptr::eq(self.palette, other.palette) && self.size == other.size
    }
}

/// Names of the font families this crate expects besides egui's own two.
pub const BOLD: &str = "bold";
pub const ICONS: &str = "icons";

pub fn bold(size: f32) -> FontId {
    FontId::new(size, FontFamily::Name(BOLD.into()))
}

pub fn icon(size: f32) -> FontId {
    FontId::new(size, FontFamily::Name(ICONS.into()))
}

const COPY: &str = "\u{e8c8}";
const CHECK: &str = "\u{e73e}";
