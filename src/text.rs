//! Plain-language user-facing text.
//!
//! Keep technical names, model terminology, and implementation details out of
//! these strings. A unit test scans them for forbidden jargon.

use crate::audio::AudioFault;
use crate::flow::FlowStatus;
use crate::launcher::shortcuts::ShortcutStatus;
use crate::launcher::EffectiveAccess;
use crate::session::SessionState;

pub const APP_TITLE: &str = "Muse Potter";

pub fn session_state_text(state: SessionState) -> &'static str {
    match state {
        SessionState::Waiting => "呼びかけを待っています",
        SessionState::Listening => "お話を聞いています",
        SessionState::Paused => "一時停止中です",
    }
}

pub fn listening_hint_text() -> &'static str {
    "お話を聞いています。終わるときは「取り消す」を押してください。"
}

pub fn utterance_full_text() -> &'static str {
    "お話が長くなりました。区切ってお話しください。"
}

pub fn privacy_text() -> &'static str {
    "待っている間の声は保存しません。"
}

pub fn flow_status_text(status: FlowStatus) -> &'static str {
    match status {
        FlowStatus::Idle => "呼びかけを待っています",
        FlowStatus::Listening => "お話を聞いています",
        FlowStatus::WaitingForMuse => "Muse を準備しています。お話は受け取りました。",
        FlowStatus::WaitingForUtterance => "Muse の準備ができました。お話をどうぞ。",
        FlowStatus::OpeningQuickAccess => "Muse の小窓を開いています。",
        FlowStatus::Attaching => "Muse の小窓に音声を渡しています。",
        FlowStatus::ReadyToSend => "音声の準備ができました。送信の確認をしています。",
        FlowStatus::Sending => "Muse に送っています。",
        FlowStatus::Sent => "送りました。Muse の小窓で返事を見られます。",
        FlowStatus::Cancelled => "取り消しました。送信していません。",
        FlowStatus::NoSpeech => "お話が聞こえませんでした。送信していません。",
        FlowStatus::UtteranceTimeout => {
            "お話が長くなりました。送信していません。区切ってお話しください。"
        }
        FlowStatus::TempWriteFailed => {
            "音声を一時的に保存できませんでした。送信していません。"
        }
        FlowStatus::MuseLaunchFailed => {
            "Muse を開けませんでした。送信していません。Muse の設定を確認してください。"
        }
        FlowStatus::MuseLaunchTimedOut => {
            "Muse の準備が終わりませんでした。送信していません。Muse を開いてから、もう一度お試しください。"
        }
        FlowStatus::MusePresenceUnavailable => {
            "Muse が動いているか確認できませんでした。送信していません。"
        }
        FlowStatus::QuickAccessFailed => {
            "Muse の小窓を開けませんでした。送信していません。Muse の設定を確認してください。"
        }
        FlowStatus::TargetHasContent => {
            "Muse の小窓に書きかけの内容や添付があります。そのままにしました。"
        }
        FlowStatus::TargetChanged => {
            "Muse の小窓が手前にありませんでした。送信していません。"
        }
        FlowStatus::TargetUnverified => {
            "Muse の小窓の状態を確認できないため、自動では送信しませんでした。"
        }
        FlowStatus::ClipboardUnsafe => {
            "コピーしていた内容を安全に元へ戻せないため、中止しました。"
        }
        FlowStatus::ClipboardConflict => {
            "コピーしていた内容が変わったため、新しいコピーはそのままにしました。送信していません。"
        }
        FlowStatus::ClipboardFailed => {
            "コピーしていた内容を元に戻せませんでした。送信していません。"
        }
        FlowStatus::PasteFailed => {
            "音声を Muse の小窓に渡せませんでした。送信していません。"
        }
        FlowStatus::AttachmentNotConfirmed => {
            "音声が Muse の小窓にあることを確認できませんでした。送信していません。"
        }
        FlowStatus::SendUncertain => {
            "送信できたか確認できませんでした。二重に送らないため、もう一度は送りません。Muse の小窓を確認してください。"
        }
        FlowStatus::AutoSendDisabled => {
            "音声は受け取りました。自動送信は動作確認が終わるまで有効にしていません。"
        }
        FlowStatus::UnsupportedPlatform => {
            "このパソコンでは自動で音声を渡せません。送信していません。"
        }
        FlowStatus::AudioStopped => {
            "マイクが使えなくなりました。送信していません。"
        }
    }
}

pub fn attachment_may_remain_text() -> &'static str {
    "Muse の小窓に音声が残っている場合があります。必要なら取り除いてください。"
}

pub fn clipboard_conflict_kept_text() -> &'static str {
    "新しくコピーした内容はそのままにしています。"
}

pub fn wakeword_setup_failed_text() -> &'static str {
    "呼びかけの設定を読み込めませんでした。ファイルを確かめてください。"
}

pub fn ui_open_failed_text() -> &'static str {
    "画面を開けませんでした。"
}

pub fn muse_opened_text() -> &'static str {
    "Muse を開きました。"
}

pub fn muse_open_failed_text() -> &'static str {
    "Muse を開けませんでした。Muse の設定を確認してください。"
}

pub fn cli_missing_wakeword_text() -> &'static str {
    "--wakeword にはファイルの場所が必要です"
}

pub fn cli_unknown_option_text(option: &str) -> String {
    format!("不明なオプションです: {option}")
}

pub fn help_text() -> &'static str {
    "Muse Potter\n\n\
使い方: muse-potter [オプション]\n\n\
オプション:\n\
  --wakeword <ファイル>       呼びかけの設定ファイルを読み込んで画面を開きます\n\
  --dev                      動作確認用のボタンを表示します\n\
  --dev-auto-send            動作確認用に自動送信を有効にします\n\
  --check-shortcut           Muse を開くキーを確認します\n\
  --dev-open-quick-access    Muse の小窓を一度だけ開いて確かめます\n\
  --launch-muse              Muse を開きます\n\
  --help                     この説明を表示します\n\
  --version                  版を表示します\n"
}

pub fn closing_quick_access_text() -> &'static str {
    "Muse の小窓を閉じたことにする"
}

pub fn quick_access_open_status_text() -> &'static str {
    "Muse の小窓を開いています。"
}

pub fn no_wakeword_text() -> &'static str {
    "呼びかけの準備がまだできていません。"
}

pub fn shortcut_status_text(status: &ShortcutStatus) -> &'static str {
    match status {
        ShortcutStatus::Detected { .. } => "Muse を開くキーを自動で見つけました",
        ShortcutStatus::Disabled => "Muse を開くキーが無効になっています",
        ShortcutStatus::Missing
        | ShortcutStatus::Corrupt
        | ShortcutStatus::Unsupported(_)
        | ShortcutStatus::Invalid(_)
        | ShortcutStatus::Ambiguous { .. } => "Muse を開くキーを自動で見つけられませんでした",
    }
}

pub fn shortcut_guidance_text(status: &ShortcutStatus) -> &'static str {
    match status {
        ShortcutStatus::Detected { .. } => "このキーで Muse の小窓を開けます。",
        ShortcutStatus::Disabled => {
            "Muse 側で無効になっているため、こちらからは開きません。Muse の設定を確認してください。"
        }
        ShortcutStatus::Missing
        | ShortcutStatus::Corrupt
        | ShortcutStatus::Unsupported(_)
        | ShortcutStatus::Invalid(_)
        | ShortcutStatus::Ambiguous { .. } => {
            "Muse の設定でキーを押し直して覚えさせるか、Muse を開いてから使ってください。"
        }
    }
}

pub fn effective_access_text(access: &EffectiveAccess) -> Option<String> {
    match access {
        EffectiveAccess::Automatic(chord) => Some(format!("Muse を開くキー: {}", chord.display())),
        EffectiveAccess::Manual(chord) => Some(format!(
            "押し直して覚えたキーで開きます: {}",
            chord.display()
        )),
        EffectiveAccess::Disabled | EffectiveAccess::Unavailable => None,
    }
}

pub fn audio_fault_text(fault: &AudioFault) -> &'static str {
    match fault {
        AudioFault::NoInputDevice => {
            "使えるマイクが見つかりません。マイクをつないでから、もう一度開いてください。"
        }
        AudioFault::PermissionDenied => {
            "マイクを使う許可が必要です。パソコンの設定で許可してから、もう一度開いてください。"
        }
        AudioFault::Unavailable => {
            "マイクを準備できませんでした。ほかのアプリが使っていないか確認してください。"
        }
        AudioFault::Disconnected => {
            "マイクとの接続が切れました。マイクをつなぎ直してから、もう一度開いてください。"
        }
        AudioFault::UnsupportedFormat(_) => {
            "このマイクでは音声を受け取れませんでした。別のマイクを試してください。"
        }
        AudioFault::Backend(_) => "マイクを準備できませんでした。マイクの設定を確認してください。",
        AudioFault::StartupTimeout => {
            "マイクの準備に時間がかかっています。もう一度開いてください。"
        }
    }
}

pub fn audio_overflow_text() -> &'static str {
    "音声を処理しきれませんでした。少し待ってから、もう一度呼びかけてください。"
}

pub fn quick_access_opened_text() -> &'static str {
    "Muse の小窓を開きました。"
}

pub fn quick_access_failed_text() -> &'static str {
    "Muse の小窓を開けませんでした。Muse の設定を確認してください。"
}

pub fn pause_button_text() -> &'static str {
    "一時停止"
}

pub fn resume_button_text() -> &'static str {
    "再開"
}

pub fn cancel_button_text() -> &'static str {
    "取り消す"
}

pub fn dev_open_button_text() -> &'static str {
    "Muse の小窓を開いて確かめる"
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::launcher::chord::KeyChord;
    use std::path::PathBuf;

    const FORBIDDEN_JARGON: &[&str] = &[
        "Rustpotter",
        "MFCC",
        "DTW",
        "Reference",
        "Model",
        "VAD",
        "しきい値",
        "閾値",
        "Whisper",
        "JSON",
        "API",
        "hatch://",
        "CPAL",
        "egui",
        "eframe",
        "バッファ",
        "ストリーム",
        "デバイス",
        "WAV",
    ];

    fn all_user_strings() -> Vec<String> {
        let statuses = [
            ShortcutStatus::Detected {
                chord: KeyChord::parse("ctrlAltSpace").unwrap(),
                source: PathBuf::from("shortcuts.json"),
            },
            ShortcutStatus::Disabled,
            ShortcutStatus::Missing,
            ShortcutStatus::Corrupt,
            ShortcutStatus::Unsupported("x".to_string()),
            ShortcutStatus::Invalid("x".to_string()),
            ShortcutStatus::Ambiguous { candidates: vec![] },
        ];
        let mut strings: Vec<String> = vec![
            APP_TITLE.to_string(),
            session_state_text(SessionState::Waiting).to_string(),
            session_state_text(SessionState::Listening).to_string(),
            session_state_text(SessionState::Paused).to_string(),
            listening_hint_text().to_string(),
            utterance_full_text().to_string(),
            privacy_text().to_string(),
            closing_quick_access_text().to_string(),
            quick_access_open_status_text().to_string(),
            no_wakeword_text().to_string(),
            audio_fault_text(&AudioFault::NoInputDevice).to_string(),
            audio_fault_text(&AudioFault::PermissionDenied).to_string(),
            audio_fault_text(&AudioFault::Unavailable).to_string(),
            audio_fault_text(&AudioFault::Disconnected).to_string(),
            audio_fault_text(&AudioFault::UnsupportedFormat("x".to_string())).to_string(),
            audio_fault_text(&AudioFault::Backend("x".to_string())).to_string(),
            audio_fault_text(&AudioFault::StartupTimeout).to_string(),
            audio_overflow_text().to_string(),
            quick_access_opened_text().to_string(),
            quick_access_failed_text().to_string(),
            pause_button_text().to_string(),
            resume_button_text().to_string(),
            cancel_button_text().to_string(),
            dev_open_button_text().to_string(),
            attachment_may_remain_text().to_string(),
            clipboard_conflict_kept_text().to_string(),
            wakeword_setup_failed_text().to_string(),
            ui_open_failed_text().to_string(),
            muse_opened_text().to_string(),
            muse_open_failed_text().to_string(),
            cli_missing_wakeword_text().to_string(),
            cli_unknown_option_text("--x").to_string(),
            help_text().to_string(),
        ];
        for status in FlowStatus::ALL {
            strings.push(flow_status_text(*status).to_string());
        }
        for status in &statuses {
            strings.push(shortcut_status_text(status).to_string());
            strings.push(shortcut_guidance_text(status).to_string());
        }
        strings.push(
            effective_access_text(&EffectiveAccess::Automatic(
                KeyChord::parse("ctrlAltSpace").unwrap(),
            ))
            .unwrap(),
        );
        strings.push(
            effective_access_text(&EffectiveAccess::Manual(KeyChord::parse("shiftK").unwrap()))
                .unwrap(),
        );
        strings
    }

    #[test]
    fn user_text_contains_no_technical_jargon() {
        for text in all_user_strings() {
            for term in FORBIDDEN_JARGON {
                assert!(
                    !text
                        .to_ascii_lowercase()
                        .contains(&term.to_ascii_lowercase()),
                    "user-facing text {text:?} contains jargon {term:?}"
                );
            }
        }
    }

    #[test]
    fn user_text_is_japanese_and_non_empty() {
        for text in all_user_strings() {
            assert!(!text.trim().is_empty());
            if text == APP_TITLE {
                continue;
            }
            assert!(
                text.chars().any(|c| ('\u{3000}'..='\u{9fff}').contains(&c)),
                "expected Japanese text: {text:?}"
            );
        }
    }
}
