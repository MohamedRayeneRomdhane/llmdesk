//! Embedded terminal: a ConPTY session plus an egui widget that rebuilds only changed rows.

mod keys;
mod palette;
mod session;
mod view;

pub use session::{Session, SpawnOptions};
pub use view::{TerminalView, ViewStats};
