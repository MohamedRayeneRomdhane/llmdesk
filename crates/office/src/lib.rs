//! A small office that shows what the agents really do. Paints into memory and knows nothing about
//! windows or graphics cards.

mod canvas;
mod furniture;
mod people;
mod room;
mod scene;
mod sim;

pub use canvas::Canvas;
pub use people::Team;
pub use room::{LAMPS, LEAST, MOST, TILE};
pub use scene::{Area, Label, Office, Switches, Thing};
pub use sim::{Bubble, Doing, Dropped, Guest, Person, Sim};
