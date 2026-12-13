//! Embedded terminal: a ConPTY session plus an egui widget that rebuilds only changed rows.

mod keys;
mod links;
mod palette;
mod session;
mod view;

pub use palette::{DARK, LIGHT, Scheme};
pub use session::{Session, SpawnOptions};
pub use view::{TerminalView, ViewStats, copy_selection, selected, takes_mouse};
