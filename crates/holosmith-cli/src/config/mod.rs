//! The CLI's config module: the shared rules from `holosmith-core`, plus the editor the CLI runs.

mod editor;

pub use editor::{Editor, EditorError};
pub use holosmith_core::config::*;
