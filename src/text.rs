//! Plain-language user-facing text.
//!
//! Keep technical names, model terminology, and implementation details out of
//! these strings. A unit test scans them for forbidden jargon.

use crate::audio::AudioFault;
use crate::flow::FlowStatus;
use crate::launcher::shortcuts::ShortcutStatus;
use crate::launcher::EffectiveAccess;
use crate::session::SessionState;
use crate::settings::Sensitivity;
use crate::tray::TrayStatus;
use crate::wakeword_profile::RecordingVerdict;

pub const APP_TITLE: &str = "musePotter";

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
        FlowStatus::WaitingToSend => "もうすぐ送ります。", 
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
            "音声は受け取りました。自動で送るには「設定」で「話し終わったら自動で送る」をオンにしてください。"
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
    "musePotter\n\n\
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

pub fn toggle_state_text(on: bool) -> &'static str {
    if on {
        "オン"
    } else {
        "オフ"
    }
}

pub fn onboarding_heading_text() -> &'static str {
    "どう呼びかけますか？"
}

pub fn onboarding_explainer_text() -> &'static str {
    "呼びかけたあとの声を録音し、話し終わるとMuseへ送ります。録音中は「取り消す」でやめられます。しばらく使わないときは、時計の近くのマイクの印から「一時停止」を選んでください。"
}

pub fn default_choice_button_text() -> &'static str {
    "そのまま「Hey Muse」で使う"
}

pub fn custom_choice_button_text() -> &'static str {
    "好きな呼び方を録音する"
}

pub fn trial_not_sent_text() -> &'static str {
    "ここでは声をMuseに送りません"
}

pub fn trial_default_heading_text() -> &'static str {
    "「Hey Muse」と呼びかけてみてください"
}

pub fn trial_custom_heading_text() -> &'static str {
    "登録した呼び方で呼びかけてみてください"
}

pub fn trial_waiting_text() -> &'static str {
    "呼びかけを聞いています。"
}

pub fn trial_heard_text() -> &'static str {
    "聞き取れました"
}

pub fn start_using_button_text() -> &'static str {
    "使い始める"
}

pub fn try_button_text() -> &'static str {
    "試してみる"
}

pub fn record_button_text() -> &'static str {
    "録音する"
}

pub fn record_again_button_text() -> &'static str {
    "もう1回録る"
}

pub fn stop_button_text() -> &'static str {
    "やめる"
}

pub fn back_button_text() -> &'static str {
    "戻る"
}

pub fn custom_recording_heading_text() -> &'static str {
    "好きな呼び方を録音します"
}

pub fn custom_recording_intro_text() -> &'static str {
    "同じ呼び方で、まず3回話してください。"
}

pub fn recording_progress_text(valid: usize) -> String {
    if valid == 0 {
        custom_recording_intro_text().to_string()
    } else if valid < 3 {
        format!("{valid}回録れました。あと{}回です。", 3 - valid)
    } else if valid < 8 {
        format!("{valid}回録れました。必要なら、もう1回録れます。")
    } else {
        "8回録れました。試してみましょう。".to_string()
    }
}

pub fn recording_quality_text(verdict: RecordingVerdict) -> &'static str {
    match verdict {
        RecordingVerdict::Good => "うまく録れました。",
        RecordingVerdict::TooShort => "短すぎます。呼びかける言葉を最後まで話してください。",
        RecordingVerdict::TooQuiet => {
            "小さすぎます。もう少しマイクに近づいて、もう一度話してください。"
        }
        RecordingVerdict::TooLoud => "大きすぎます。少しマイクから離れて、もう一度話してください。",
        RecordingVerdict::TooNoisy => {
            "周りの音が入っています。静かな場所でもう一度話してください。"
        }
    }
}

pub fn no_microphone_signal_text() -> &'static str {
    "マイクから音が入っていません。別のマイクを選んで、もう一度話してください。"
}

pub fn recording_failed_text() -> &'static str {
    "録音を始められませんでした。マイクを確かめて、もう一度お試しください。"
}

pub fn custom_save_failed_text() -> &'static str {
    "呼び方を保存できませんでした。もう一度お試しください。"
}

pub fn custom_build_failed_text() -> &'static str {
    "呼び方の準備ができませんでした。もう一度録音してください。"
}

pub fn custom_delete_failed_text() -> &'static str {
    "呼び方を削除できませんでした。もう一度お試しください。"
}

pub fn custom_delete_confirm_text() -> &'static str {
    "「Hey Muse」に戻しますか？"
}

pub fn confirm_return_button_text() -> &'static str {
    "戻す"
}

pub fn default_unavailable_text() -> &'static str {
    "「Hey Muse」の準備がまだできていません。好きな呼び方を録音して使えます。"
}

pub fn custom_unavailable_text() -> &'static str {
    "保存した呼び方の準備ができませんでした。録音をやり直してください。"
}

pub fn settings_title_text() -> &'static str {
    "設定"
}

pub fn settings_close_button_text() -> &'static str {
    "閉じる"
}

pub fn settings_wake_section_text() -> &'static str {
    "呼びかけ"
}

pub fn settings_current_wake_label() -> &'static str {
    "今の呼び方"
}

pub fn wake_name_default() -> &'static str {
    "「Hey Muse」"
}

pub fn wake_name_custom() -> &'static str {
    "自分の声で登録した呼び方"
}

pub fn change_button_text() -> &'static str {
    "変更する"
}

pub fn rerecord_button_text() -> &'static str {
    "録り直す"
}

pub fn delete_button_text() -> &'static str {
    "削除する"
}

pub fn settings_listen_section_text() -> &'static str {
    "聞き取り"
}

pub fn settings_microphone_label() -> &'static str {
    "マイク"
}

pub fn microphone_default_choice() -> &'static str {
    "パソコンの設定に合わせる"
}

pub fn settings_sensitivity_label() -> &'static str {
    "反応のしやすさ"
}

pub fn sensitivity_text(sensitivity: Sensitivity) -> &'static str {
    match sensitivity {
        Sensitivity::Low => "控えめ",
        Sensitivity::Normal => "ふつう",
        Sensitivity::High => "敏感",
    }
}

pub fn settings_send_section_text() -> &'static str {
    "送信"
}

pub fn settings_auto_send_label() -> &'static str {
    "話し終わったら自動で送る"
}

pub fn settings_send_delay_label() -> &'static str {
    "話し終わってから送るまでの待ち時間"
}

pub fn settings_send_delay_value(seconds: u32) -> String {
    format!("{seconds}秒")
}

pub fn settings_auto_send_off_text() -> &'static str {
    "「送る」を押すまで送りません"
}

pub fn settings_startup_section_text() -> &'static str {
    "起動"
}

pub fn settings_launch_at_startup_label() -> &'static str {
    "パソコンを起動したときに使う"
}

pub fn settings_save_failed_text() -> &'static str {
    "保存できませんでした。元に戻しました。"
}

pub fn settings_first_run_hint_text() -> &'static str {
    "時計の近くのマイクの印から、いつでも設定を開けます。"
}

pub fn settings_shortcut_label() -> &'static str {
    "Museを開くキー"
}

pub fn settings_shortcut_capture_button() -> &'static str {
    "キーを押し直す"
}

pub fn settings_shortcut_capture_prompt() -> &'static str {
    "Museを開くときに使うキーを押してください。"
}

pub fn settings_shortcut_remembered_text(chord: &str) -> String {
    format!("{chord} で開くように覚えました。")
}

pub fn tray_status_text(status: TrayStatus) -> &'static str {
    match status {
        TrayStatus::Waiting => "待機中",
        TrayStatus::Paused => "一時停止中",
        TrayStatus::Recording => "録音中",
        TrayStatus::Sending => "送信中",
        TrayStatus::NeedsAttention => "確認が必要です",
        TrayStatus::Error => "問題が起きました",
    }
}

pub fn tray_title_text(status: TrayStatus) -> String {
    format!("musePotter — {}", tray_status_text(status))
}

pub fn tray_menu_settings_text() -> &'static str {
    "設定"
}

pub fn tray_menu_quit_text() -> &'static str {
    "終了"
}

pub fn status_waiting_title() -> &'static str {
    "呼びかけを待っています"
}

pub fn status_paused_title() -> &'static str {
    "一時停止中"
}

pub fn status_paused_detail() -> &'static str {
    "再開すると、また呼びかけを待ちます。"
}

pub fn status_recording_title() -> &'static str {
    "録音中"
}

pub fn status_recording_elapsed(seconds: u32) -> String {
    format!("{seconds}秒")
}

pub fn status_muse_opening() -> &'static str {
    "Museを開いています"
}

pub fn status_waiting_for_muse() -> &'static str {
    "Museを待っています"
}

pub fn send_countdown_text(seconds: u32) -> String {
    format!("あと{}秒で送ります", seconds.max(1))
}

pub fn status_sending_now() -> &'static str {
    "送信しています"
}

pub fn status_sent_now() -> &'static str {
    "送信しました"
}

pub fn status_send_uncertain() -> &'static str {
    "送れたかどうか、Museで確認してください"
}

pub fn status_cancelled_now() -> &'static str {
    "取り消しました。送信していません"
}

pub fn open_settings_button_text() -> &'static str {
    "設定を開く"
}

pub fn microphone_permission_text() -> &'static str {
    "マイクの使用を許可してください"
}

pub fn microphone_not_connected_text() -> &'static str {
    "マイクをつないでください"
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
            toggle_state_text(true).to_string(),
            toggle_state_text(false).to_string(),
            onboarding_heading_text().to_string(),
            onboarding_explainer_text().to_string(),
            default_choice_button_text().to_string(),
            custom_choice_button_text().to_string(),
            trial_not_sent_text().to_string(),
            trial_default_heading_text().to_string(),
            trial_custom_heading_text().to_string(),
            trial_waiting_text().to_string(),
            trial_heard_text().to_string(),
            start_using_button_text().to_string(),
            try_button_text().to_string(),
            record_button_text().to_string(),
            record_again_button_text().to_string(),
            stop_button_text().to_string(),
            back_button_text().to_string(),
            custom_recording_heading_text().to_string(),
            custom_recording_intro_text().to_string(),
            recording_progress_text(0),
            recording_progress_text(1),
            recording_progress_text(2),
            recording_progress_text(3),
            recording_progress_text(8),
            recording_failed_text().to_string(),
            no_microphone_signal_text().to_string(),
            custom_save_failed_text().to_string(),
            custom_build_failed_text().to_string(),
            custom_delete_failed_text().to_string(),
            custom_delete_confirm_text().to_string(),
            confirm_return_button_text().to_string(),
            default_unavailable_text().to_string(),
            custom_unavailable_text().to_string(),
            settings_title_text().to_string(),
            settings_close_button_text().to_string(),
            settings_wake_section_text().to_string(),
            settings_current_wake_label().to_string(),
            wake_name_default().to_string(),
            wake_name_custom().to_string(),
            change_button_text().to_string(),
            rerecord_button_text().to_string(),
            delete_button_text().to_string(),
            settings_listen_section_text().to_string(),
            settings_microphone_label().to_string(),
            microphone_default_choice().to_string(),
            settings_sensitivity_label().to_string(),
            settings_send_section_text().to_string(),
            settings_auto_send_label().to_string(),
            settings_send_delay_label().to_string(),
            settings_send_delay_value(2),
            settings_auto_send_off_text().to_string(),
            settings_startup_section_text().to_string(),
            settings_launch_at_startup_label().to_string(),
            settings_save_failed_text().to_string(),
            settings_first_run_hint_text().to_string(),
            settings_shortcut_label().to_string(),
            settings_shortcut_capture_button().to_string(),
            settings_shortcut_capture_prompt().to_string(),
            settings_shortcut_remembered_text("Ctrl+Alt+Space"),
            tray_menu_settings_text().to_string(),
            tray_menu_quit_text().to_string(),
            status_waiting_title().to_string(),
            status_paused_title().to_string(),
            status_paused_detail().to_string(),
            status_recording_title().to_string(),
            status_recording_elapsed(3),
            status_muse_opening().to_string(),
            status_waiting_for_muse().to_string(),
            send_countdown_text(2),
            status_sending_now().to_string(),
            status_sent_now().to_string(),
            status_send_uncertain().to_string(),
            status_cancelled_now().to_string(),
            open_settings_button_text().to_string(),
            microphone_permission_text().to_string(),
            microphone_not_connected_text().to_string(),
        ];
        for verdict in [
            RecordingVerdict::Good,
            RecordingVerdict::TooShort,
            RecordingVerdict::TooQuiet,
            RecordingVerdict::TooLoud,
            RecordingVerdict::TooNoisy,
        ] {
            strings.push(recording_quality_text(verdict).to_string());
        }
        for sensitivity in Sensitivity::ALL {
            strings.push(sensitivity_text(*sensitivity).to_string());
        }
        for status in TrayStatus::ALL {
            strings.push(tray_status_text(*status).to_string());
            strings.push(tray_title_text(*status));
        }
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
