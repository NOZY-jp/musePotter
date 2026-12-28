//! musePotter - cross-platform wake-word launcher for Muse.
//!
//! Modules separate the app shell, session state, audio capture/pipeline,
//! wake-word detection, Muse launcher integration, and OS-specific backends.

pub mod app;
pub mod attach;
pub mod audio;
pub mod cli;
pub mod flow;
pub mod fonts;
pub mod launcher;
pub mod session;
pub mod temp_audio;
pub mod text;
pub mod wakeword;
