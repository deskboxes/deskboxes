//! Deskboxes core: the data model, pure layout operations, persistence formats.
//! No Win32 here; everything is unit-testable (docs/ARCHITECTURE.md §7, §8).

pub mod geom;
pub mod model;
pub mod layout;
pub mod pages;
pub mod select;
pub mod menulook;
pub mod selection;
pub mod snap;
pub mod snapshot;
pub mod persist;
pub mod tidy;
pub mod rules;
pub mod screens;
pub mod find;
pub mod cal;
pub mod deskstyle;
pub mod fast;
pub mod tasks;

pub use geom::*;
pub use model::*;
