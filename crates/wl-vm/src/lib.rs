//! The story engine for the Magnetic Windows release of Wonderland.

pub mod state;
pub mod story;
pub mod vm;

pub use state::{Object, World};
pub use story::Story;
pub use vm::{Direction, Event, Exit, IdleState, Input, Outcome, Status, Vm, Window};
