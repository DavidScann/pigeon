//! What every app of Pigeon works out of the answers of the core, before anything is drawn: what a row says, which
//! photos belong together, who comes first, which colors can be read. It knows no window and no system, and asks nothing
//! of the network itself. An app draws what is here and adds only what its own system has.

pub mod data;
pub mod lines;
pub mod look;
pub mod read;
pub mod recent;
pub mod stories;
pub mod when;
