//! Small dependency-free command-line parsing for the app binary.

use std::path::PathBuf;

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Command {
    RunGui {
        wakeword: Option<PathBuf>,
        dev_mode: bool,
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
            "--wakeword" => {
                let value = iter
                    .next()
                    .ok_or_else(|| "--wakeword にはファイルの場所が必要です".to_string())?;
                wakeword = Some(PathBuf::from(value.as_ref()));
            }
            other => return Err(format!("不明なオプションです: {other}")),
        }
    }

    Ok(mode.unwrap_or(Command::RunGui { wakeword, dev_mode }))
}

pub fn help_text() -> &'static str {
    "Muse Potter\n\n\
使い方: muse-potter [オプション]\n\n\
オプション:\n\
  --wakeword <ファイル>       呼びかけの設定ファイルを読み込んで画面を開きます\n\
  --dev                      動作確認用のボタンを表示します\n\
  --check-shortcut           Muse を開くキーを確認します\n\
  --dev-open-quick-access    Muse の小窓を一度だけ開いて確かめます\n\
  --launch-muse              Muse を開きます\n\
  --help                     この説明を表示します\n\
  --version                  版を表示します\n"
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
            }
        );
        assert_eq!(
            parse_args(["muse-potter", "--wakeword", "hey.rpw", "--dev"]).unwrap(),
            Command::RunGui {
                wakeword: Some(PathBuf::from("hey.rpw")),
                dev_mode: true,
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
