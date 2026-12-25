//! Session state, keymap and outline building for masys.

pub mod app;
pub mod buffer;
pub mod filter;
pub mod io_buffer;
pub mod jump;
pub mod key;
pub mod keymap;
pub mod log_buffer;
pub mod nix_buffer;
pub mod packages_buffer;
pub mod procs;
pub(crate) mod reading;
pub mod status;
pub mod systemd_buffer;
pub mod transient;

pub use app::{Aftermath, App, Flow};
pub use buffer::Buffer;
pub use key::{Key, KeyCode};
