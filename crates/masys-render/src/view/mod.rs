//! Pure text/line construction: turns domain-shaped data (`Finding`,
//! `Overview`) into styled ratatui `Line`s. No `Frame`, no layout -
//! `render.rs` decides where these go, not what they say.

mod finding;
mod format;
mod io;
mod journal;
mod nix;
mod overview;
mod package;
mod proc;
mod proc_detail;
mod timer;
mod unit;

// Moved to masys-view so a finding's `Presentation` can build its own
// tail. Re-exported because the mockup's units read as a renderer fact
// and every caller already spells them `masys_render::view::`.
pub use masys_view::format::{human_bytes, human_duration};

pub use finding::*;
pub use format::*;
pub use io::*;
pub use journal::*;
pub use nix::*;
pub use overview::*;
pub use package::*;
pub use proc::*;
pub use proc_detail::*;
pub use timer::*;
pub use unit::*;
