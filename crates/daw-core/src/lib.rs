//! Core data model, musical time, tempo map, parameter descriptors, and undo stack.
//! Zero filesystem or audio I/O lives in this crate.

pub mod ids;
pub mod model;
pub mod params;
pub mod time;
pub mod undo;

pub use ids::*;
pub use model::*;
pub use params::*;
pub use time::*;
pub use undo::*;
