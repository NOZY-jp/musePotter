//! musePotter - cross-platform wake-word launcher for Muse.
//!
//! Modules separate the app shell, session state, audio capture/pipeline,
//! wake-word detection, Muse launcher integration, and OS-specific backends.

pub mod app;
pub mod attach;
pub mod audio;
pub mod autostart;
pub mod cli;
pub mod flow;
pub mod fonts;
pub mod launcher;
pub mod onboarding;
pub mod session;
pub mod settings;
pub mod temp_audio;
pub mod text;
pub mod tray;
pub mod ui;
pub mod wakeword;
pub mod wakeword_profile;
