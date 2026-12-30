pub mod adapter;
pub mod ask;
pub mod confine;
mod dialog_text;
pub mod landing;
mod limits;
pub mod pane;
pub mod plan;
pub mod subagents;
mod tail;
#[cfg(any(windows, test))]
pub mod termhost;
pub mod tmux;
pub mod transcript;
mod typing;
pub mod winsettings;

pub use adapter::{AdapterConfig, ClaudeCodeEngine};
