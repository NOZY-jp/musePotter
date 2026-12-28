//! Small dependency-free command-line parsing for the app binary.

use std::path::PathBuf;

use crate::text;

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Command {
    RunGui {
        wakeword: Option<PathBuf>,
        dev_mode: bool,
        dev_auto_send: bool,
    },
    CheckShortcut,
    DevOpenQuickAccess,
    LaunchMuse,
    Help,
    Version,
}

pub fn parse_args<I, S>(args: I) -> Result<Command, String>
where
    I: IntoIterator<Item = S>,
    S: AsRef<str>,
{
    let mut iter = args.into_iter().skip(1).peekable();
    let mut wakeword: Option<PathBuf> = None;
    let mut dev_mode = false;
    let mut dev_auto_send = false;
    let mut mode: Option<Command> = None;

    while let Some(arg) = iter.next() {
        let arg = arg.as_ref();
        match arg {
            "--help" | "-h" => return Ok(Command::Help),
            "--version" | "-V" => return Ok(Command::Version),
            "--check-shortcut" => mode = Some(Command::CheckShortcut),
            "--dev-open-quick-access" => mode = Some(Command::DevOpenQuickAccess),
            "--launch-muse" => mode = Some(Command::LaunchMuse),
            "--dev" => dev_mode = true,
            "--dev-auto-send" => dev_auto_send = true,
            "--wakeword" => {
                let value = iter
                    .next()
                    .ok_or_else(|| text::cli_missing_wakeword_text().to_string())?;
                wakeword = Some(PathBuf::from(value.as_ref()));
            }
            other => return Err(text::cli_unknown_option_text(other)),
        }
    }

    Ok(mode.unwrap_or(Command::RunGui {
        wakeword,
        dev_mode,
        dev_auto_send,
    }))
}

pub fn help_text() -> &'static str {
    text::help_text()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parses_gui_defaults_and_options() {
        assert_eq!(
            parse_args(["muse-potter"]).unwrap(),
            Command::RunGui {
                wakeword: None,
                dev_mode: false,
                dev_auto_send: false,
            }
        );
        assert_eq!(
            parse_args(["muse-potter", "--wakeword", "hey.rpw", "--dev"]).unwrap(),
            Command::RunGui {
                wakeword: Some(PathBuf::from("hey.rpw")),
                dev_mode: true,
                dev_auto_send: false,
            }
        );
        assert_eq!(
            parse_args(["muse-potter", "--dev-auto-send"]).unwrap(),
            Command::RunGui {
                wakeword: None,
                dev_mode: false,
                dev_auto_send: true,
            }
        );
        assert_eq!(
            parse_args(["muse-potter", "--check-shortcut"]).unwrap(),
            Command::CheckShortcut
        );
        assert_eq!(
            parse_args(["muse-potter", "--dev-open-quick-access"]).unwrap(),
            Command::DevOpenQuickAccess
        );
    }

    #[test]
    fn rejects_unknown_and_missing_values() {
        assert!(parse_args(["muse-potter", "--nope"]).is_err());
        assert!(parse_args(["muse-potter", "--wakeword"]).is_err());
    }
}
