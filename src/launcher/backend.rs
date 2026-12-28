//! Platform backends for opening Muse and sending detected shortcut chords.

use std::process::Command;

use thiserror::Error;

use super::chord::{Key, KeyChord};

pub const HATCH_URI: &str = "hatch://";

#[derive(Debug, Error, Clone, PartialEq, Eq)]
pub enum LaunchError {
    #[error("shortcut is disabled")]
    ShortcutDisabled,
    #[error("shortcut is unavailable")]
    ShortcutUnavailable(String),
    #[error("quick access is already open")]
    AlreadyOpen,
    #[error("could not send shortcut: {0}")]
    KeySend(String),
    #[error("could not open Muse: {0}")]
    UriOpen(String),
    #[error("could not check whether Muse is running")]
    PresenceUnavailable,
    #[error("not supported on this platform: {0}")]
    UnsupportedPlatform(&'static str),
}

pub trait KeySender: Send {
    fn send_chord(&self, chord: &KeyChord) -> Result<(), LaunchError>;
}

pub trait UriOpener: Send {
    fn open_uri(&self, uri: &str) -> Result<(), LaunchError>;
}

#[derive(Debug, Default)]
pub struct SystemKeySender;

impl KeySender for SystemKeySender {
    fn send_chord(&self, chord: &KeyChord) -> Result<(), LaunchError> {
        #[cfg(target_os = "windows")]
        {
            windows_send_chord(chord)
        }
        #[cfg(not(target_os = "windows"))]
        {
            let _ = chord;
            Err(LaunchError::UnsupportedPlatform("sending shortcut keys"))
        }
    }
}

#[derive(Debug, Default)]
pub struct SystemUriOpener;

impl UriOpener for SystemUriOpener {
    fn open_uri(&self, uri: &str) -> Result<(), LaunchError> {
        #[cfg(target_os = "windows")]
        {
            let mut command = Command::new("cmd");
            command.args(["/C", "start", "", uri]);
            use std::os::windows::process::CommandExt;
            const CREATE_NO_WINDOW: u32 = 0x0800_0000;
            command.creation_flags(CREATE_NO_WINDOW);
            command
                .spawn()
                .map(|_| ())
                .map_err(|err| LaunchError::UriOpen(err.to_string()))
        }
        #[cfg(target_os = "macos")]
        {
            Command::new("open")
                .arg(uri)
                .spawn()
                .map(|_| ())
                .map_err(|err| LaunchError::UriOpen(err.to_string()))
        }
        #[cfg(all(unix, not(target_os = "macos")))]
        {
            Command::new("xdg-open")
                .arg(uri)
                .spawn()
                .map(|_| ())
                .map_err(|err| LaunchError::UriOpen(err.to_string()))
        }
        #[cfg(not(any(target_os = "windows", target_os = "macos", unix)))]
        {
            let _ = uri;
            Err(LaunchError::UnsupportedPlatform("opening a link"))
        }
    }
}

/// Maps our key model to Windows virtual-key codes.
///
/// Kept platform independent so the mapping can be unit-tested everywhere.
pub fn virtual_key_code(key: Key) -> Option<u16> {
    Some(match key {
        Key::Letter(c) => c.to_ascii_uppercase() as u16,
        Key::Digit(c) => c as u16,
        Key::Space => 0x20,
        Key::Enter => 0x0D,
        Key::Tab => 0x09,
        Key::Escape => 0x1B,
        Key::Backspace => 0x08,
        Key::Delete => 0x2E,
        Key::F(n) => {
            if (1..=24).contains(&n) {
                0x70 + (n as u16 - 1)
            } else {
                return None;
            }
        }
        Key::ArrowLeft => 0x25,
        Key::ArrowUp => 0x26,
        Key::ArrowRight => 0x27,
        Key::ArrowDown => 0x28,
        Key::Home => 0x24,
        Key::End => 0x23,
        Key::PageUp => 0x21,
        Key::PageDown => 0x22,
        Key::Minus => 0xBD,
        Key::Equal => 0xBB,
        Key::Comma => 0xBC,
        Key::Period => 0xBE,
        Key::Slash => 0xBF,
        Key::Semicolon => 0xBA,
        Key::Quote => 0xDE,
        Key::BracketLeft => 0xDB,
        Key::BracketRight => 0xDD,
        Key::Backslash => 0xDC,
        Key::Grave => 0xC0,
    })
}

pub fn modifier_virtual_keys(modifiers: &super::chord::Modifiers) -> Vec<u16> {
    let mut keys = Vec::new();
    if modifiers.ctrl {
        keys.push(0x11); // VK_CONTROL
    }
    if modifiers.alt {
        keys.push(0x12); // VK_MENU
    }
    if modifiers.shift {
        keys.push(0x10); // VK_SHIFT
    }
    if modifiers.meta {
        keys.push(0x5B); // VK_LWIN
    }
    keys
}

#[cfg(target_os = "windows")]
fn windows_send_chord(chord: &KeyChord) -> Result<(), LaunchError> {
    use windows_sys::Win32::UI::Input::KeyboardAndMouse::{
        SendInput, INPUT, INPUT_0, INPUT_KEYBOARD, KEYBDINPUT, KEYEVENTF_KEYUP,
    };

    let key = virtual_key_code(chord.key)
        .ok_or_else(|| LaunchError::KeySend("unknown key code".to_string()))?;
    let modifiers = modifier_virtual_keys(&chord.modifiers);

    fn key_input(vk: u16, key_up: bool) -> INPUT {
        INPUT {
            r#type: INPUT_KEYBOARD,
            Anonymous: INPUT_0 {
                ki: KEYBDINPUT {
                    wVk: vk,
                    wScan: 0,
                    dwFlags: if key_up { KEYEVENTF_KEYUP } else { 0 },
                    time: 0,
                    dwExtraInfo: 0,
                },
            },
        }
    }

    let mut inputs: Vec<INPUT> = Vec::with_capacity((modifiers.len() * 2) + 2);
    for vk in &modifiers {
        inputs.push(key_input(*vk, false));
    }
    inputs.push(key_input(key, false));
    inputs.push(key_input(key, true));
    for vk in modifiers.iter().rev() {
        inputs.push(key_input(*vk, true));
    }

    let sent = unsafe {
        SendInput(
            inputs.len() as u32,
            inputs.as_ptr(),
            std::mem::size_of::<INPUT>() as i32,
        )
    };
    if sent != inputs.len() as u32 {
        return Err(LaunchError::KeySend(
            "the system did not accept the keys".to_string(),
        ));
    }

    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::launcher::chord::KeyChord;

    #[test]
    fn maps_current_shortcut_to_windows_keys() {
        let chord = KeyChord::parse("ctrlAltSpace").unwrap();
        assert_eq!(modifier_virtual_keys(&chord.modifiers), vec![0x11, 0x12]);
        assert_eq!(virtual_key_code(chord.key), Some(0x20));
    }

    #[test]
    fn maps_letters_digits_and_unknown_function_keys() {
        assert_eq!(virtual_key_code(Key::Letter('k')), Some(0x4B));
        assert_eq!(virtual_key_code(Key::Digit('7')), Some(0x37));
        assert_eq!(virtual_key_code(Key::F(1)), Some(0x70));
        assert_eq!(virtual_key_code(Key::F(24)), Some(0x87));
        assert_eq!(virtual_key_code(Key::F(25)), None);
    }
}
