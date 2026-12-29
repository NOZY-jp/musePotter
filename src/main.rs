use std::process::ExitCode;

use muse_potter::app::{self, AppOptions};
use muse_potter::cli::{parse_args, Command};
use muse_potter::launcher::{EffectiveAccess, MuseLauncher};
use muse_potter::text;

fn main() -> ExitCode {
    let command = match parse_args(std::env::args()) {
        Ok(command) => command,
        Err(message) => {
            eprintln!("{message}");
            return ExitCode::from(2);
        }
    };

    match command {
        Command::Help => {
            print!("{}", text::help_text());
            ExitCode::SUCCESS
        }
        Command::Version => {
            println!("{} {}", text::APP_TITLE, env!("CARGO_PKG_VERSION"));
            ExitCode::SUCCESS
        }
        Command::RunGui {
            wakeword,
            dev_mode,
            dev_auto_send,
        } => {
            match app::run(AppOptions {
                wakeword,
                dev_mode,
                dev_auto_send,
            }) {
                Ok(()) => ExitCode::SUCCESS,
                Err(_) => {
                    eprintln!("{}", text::ui_open_failed_text());
                    ExitCode::FAILURE
                }
            }
        }
        Command::CheckShortcut => {
            let mut launcher = MuseLauncher::system();
            launcher.refresh();
            println!("{}", text::shortcut_status_text(launcher.status()));
            if let Some(line) = text::effective_access_text(&launcher.effective_access()) {
                println!("{line}");
            }
            println!("{}", text::shortcut_guidance_text(launcher.status()));
            let usable = matches!(
                launcher.effective_access(),
                EffectiveAccess::Automatic(_) | EffectiveAccess::Manual(_)
            );
            if usable {
                ExitCode::SUCCESS
            } else {
                ExitCode::FAILURE
            }
        }
        Command::DevOpenQuickAccess => {
            let mut launcher = MuseLauncher::system();
            match launcher.open_quick_access() {
                Ok(_) => {
                    println!("{}", text::quick_access_opened_text());
                    ExitCode::SUCCESS
                }
                Err(_) => {
                    println!("{}", text::quick_access_failed_text());
                    ExitCode::FAILURE
                }
            }
        }
        Command::LaunchMuse => match MuseLauncher::system().launch_muse_hatch() {
            Ok(()) => {
                println!("{}", text::muse_opened_text());
                ExitCode::SUCCESS
            }
            Err(_) => {
                println!("{}", text::muse_open_failed_text());
                ExitCode::FAILURE
            }
        },
    }
}
