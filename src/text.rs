//! Plain-language user-facing text.
//!
//! Keep technical names, model terminology, and implementation details out of
//! these strings. A unit test scans them for forbidden jargon.

use crate::audio::AudioFault;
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
        ];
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
