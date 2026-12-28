//! Parsing and representing Muse shortcut chords.
//!
//! Muse stores shortcut lanes as strings such as `ctrlAltSpace`. The parser is
//! intentionally permissive about separators and casing while rejecting
//! anything it does not understand so callers can fail safely.

use thiserror::Error;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub struct Modifiers {
    pub ctrl: bool,
    pub alt: bool,
    pub shift: bool,
    pub meta: bool,
}

impl Modifiers {
    pub fn is_empty(&self) -> bool {
        !self.ctrl && !self.alt && !self.shift && !self.meta
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Key {
    Letter(char),
    Digit(char),
    Space,
    Enter,
    Tab,
    Escape,
    Backspace,
    Delete,
    F(u8),
    ArrowUp,
    ArrowDown,
    ArrowLeft,
    ArrowRight,
    Home,
    End,
    PageUp,
    PageDown,
    Minus,
    Equal,
    Comma,
    Period,
    Slash,
    Semicolon,
    Quote,
    BracketLeft,
    BracketRight,
    Backslash,
    Grave,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct KeyChord {
    pub modifiers: Modifiers,
    pub key: Key,
}

#[derive(Debug, Error, Clone, PartialEq, Eq)]
pub enum ChordParseError {
    #[error("empty shortcut")]
    Empty,
    #[error("shortcut has no key")]
    MissingKey,
    #[error("unknown key")]
    UnknownKey,
}

const MODIFIER_WORDS: &[(&str, ModifierKind)] = &[
    ("control", ModifierKind::Ctrl),
    ("ctrl", ModifierKind::Ctrl),
    ("option", ModifierKind::Alt),
    ("alt", ModifierKind::Alt),
    ("shift", ModifierKind::Shift),
    ("command", ModifierKind::Meta),
    ("cmd", ModifierKind::Meta),
    ("meta", ModifierKind::Meta),
    ("super", ModifierKind::Meta),
    ("windows", ModifierKind::Meta),
    ("win", ModifierKind::Meta),
];

#[derive(Debug, Clone, Copy)]
enum ModifierKind {
    Ctrl,
    Alt,
    Shift,
    Meta,
}

impl ModifierKind {
    fn apply(self, modifiers: &mut Modifiers) {
        match self {
            ModifierKind::Ctrl => modifiers.ctrl = true,
            ModifierKind::Alt => modifiers.alt = true,
            ModifierKind::Shift => modifiers.shift = true,
            ModifierKind::Meta => modifiers.meta = true,
        }
    }
}

fn is_separator(c: char) -> bool {
    matches!(c, '+' | '-' | '_' | ' ' | '\t')
}

impl KeyChord {
    pub fn parse(input: &str) -> Result<Self, ChordParseError> {
        let mut rest = input.trim();
        if rest.is_empty() {
            return Err(ChordParseError::Empty);
        }

        let mut modifiers = Modifiers::default();
        loop {
            rest = rest.trim_start_matches(is_separator);
            if rest.is_empty() {
                return Err(ChordParseError::MissingKey);
            }

            let lower = rest.to_ascii_lowercase();
            let mut matched = None;
            for (word, kind) in MODIFIER_WORDS {
                if lower.starts_with(word) {
                    let after = &rest[word.len()..];
                    let boundary = after.chars().next().map_or(true, |c| {
                        c.is_ascii_uppercase() || c.is_ascii_digit() || is_separator(c)
                    });
                    if boundary {
                        matched = Some((word.len(), *kind));
                        break;
                    }
                }
            }

            if let Some((len, kind)) = matched {
                kind.apply(&mut modifiers);
                rest = &rest[len..];
            } else {
                break;
            }
        }

        let key_part = rest.trim_matches(is_separator);
        if key_part.is_empty() {
            return Err(ChordParseError::MissingKey);
        }
        let key = parse_key(key_part)?;
        Ok(Self { modifiers, key })
    }

    pub fn display(&self) -> String {
        let mut parts = Vec::new();
        if self.modifiers.ctrl {
            parts.push("Ctrl".to_string());
        }
        if self.modifiers.alt {
            parts.push("Alt".to_string());
        }
        if self.modifiers.shift {
            parts.push("Shift".to_string());
        }
        if self.modifiers.meta {
            parts.push("Meta".to_string());
        }
        parts.push(key_display(self.key));
        parts.join("+")
    }
}

fn parse_key(raw: &str) -> Result<Key, ChordParseError> {
    let lowered = raw.to_ascii_lowercase();
    match lowered.as_str() {
        "-" | "minus" => return Ok(Key::Minus),
        "=" | "equal" | "equals" | "plus" => return Ok(Key::Equal),
        "," | "comma" => return Ok(Key::Comma),
        "." | "period" | "dot" => return Ok(Key::Period),
        "/" | "slash" => return Ok(Key::Slash),
        ";" | "semicolon" => return Ok(Key::Semicolon),
        "'" | "quote" | "apostrophe" => return Ok(Key::Quote),
        "[" | "leftbracket" | "bracketleft" => return Ok(Key::BracketLeft),
        "]" | "rightbracket" | "bracketright" => return Ok(Key::BracketRight),
        "\\" | "backslash" => return Ok(Key::Backslash),
        "`" | "grave" | "backtick" => return Ok(Key::Grave),
        _ => {}
    }

    let compact: String = raw.chars().filter(|c| !is_separator(*c)).collect();
    let compact_lower = compact.to_ascii_lowercase();
    if compact.len() == 1 {
        let c = compact.chars().next().unwrap();
        if c.is_ascii_alphabetic() {
            return Ok(Key::Letter(c.to_ascii_uppercase()));
        }
        if c.is_ascii_digit() {
            return Ok(Key::Digit(c));
        }
        return Err(ChordParseError::UnknownKey);
    }

    match compact_lower.as_str() {
        "space" | "spacebar" | "spacekey" => Ok(Key::Space),
        "enter" | "return" => Ok(Key::Enter),
        "tab" => Ok(Key::Tab),
        "esc" | "escape" => Ok(Key::Escape),
        "backspace" | "bksp" => Ok(Key::Backspace),
        "delete" | "del" => Ok(Key::Delete),
        "up" | "arrowup" => Ok(Key::ArrowUp),
        "down" | "arrowdown" => Ok(Key::ArrowDown),
        "left" | "arrowleft" => Ok(Key::ArrowLeft),
        "right" | "arrowright" => Ok(Key::ArrowRight),
        "home" => Ok(Key::Home),
        "end" => Ok(Key::End),
        "pageup" | "pgup" => Ok(Key::PageUp),
        "pagedown" | "pgdn" => Ok(Key::PageDown),
        other => {
            if let Some(number) = other.strip_prefix('f') {
                if let Ok(n) = number.parse::<u8>() {
                    if (1..=24).contains(&n) {
                        return Ok(Key::F(n));
                    }
                }
            }
            Err(ChordParseError::UnknownKey)
        }
    }
}

fn key_display(key: Key) -> String {
    match key {
        Key::Letter(c) => c.to_string(),
        Key::Digit(c) => c.to_string(),
        Key::Space => "Space".to_string(),
        Key::Enter => "Enter".to_string(),
        Key::Tab => "Tab".to_string(),
        Key::Escape => "Esc".to_string(),
        Key::Backspace => "Backspace".to_string(),
        Key::Delete => "Delete".to_string(),
        Key::F(n) => format!("F{n}"),
        Key::ArrowUp => "Up".to_string(),
        Key::ArrowDown => "Down".to_string(),
        Key::ArrowLeft => "Left".to_string(),
        Key::ArrowRight => "Right".to_string(),
        Key::Home => "Home".to_string(),
        Key::End => "End".to_string(),
        Key::PageUp => "PageUp".to_string(),
        Key::PageDown => "PageDown".to_string(),
        Key::Minus => "-".to_string(),
        Key::Equal => "=".to_string(),
        Key::Comma => ",".to_string(),
        Key::Period => ".".to_string(),
        Key::Slash => "/".to_string(),
        Key::Semicolon => ";".to_string(),
        Key::Quote => "'".to_string(),
        Key::BracketLeft => "[".to_string(),
        Key::BracketRight => "]".to_string(),
        Key::Backslash => "\\".to_string(),
        Key::Grave => "`".to_string(),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parses_current_muse_shortcut() {
        let chord = KeyChord::parse("ctrlAltSpace").unwrap();
        assert_eq!(
            chord,
            KeyChord {
                modifiers: Modifiers {
                    ctrl: true,
                    alt: true,
                    ..Modifiers::default()
                },
                key: Key::Space,
            }
        );
        assert_eq!(chord.display(), "Ctrl+Alt+Space");
    }

    #[test]
    fn accepts_common_spellings() {
        let cases = [
            "ctrlAltSpace",
            "Ctrl+Alt+Space",
            "control_alt_space",
            "ctrl-alt-space",
            "ALT + CTRL + SPACE",
        ];
        for case in cases {
            let chord = KeyChord::parse(case).unwrap();
            assert!(chord.modifiers.ctrl, "{case}");
            assert!(chord.modifiers.alt, "{case}");
            assert_eq!(chord.key, Key::Space, "{case}");
        }
    }

    #[test]
    fn parses_letters_digits_and_function_keys() {
        let chord = KeyChord::parse("shift+ctrl+k").unwrap();
        assert!(chord.modifiers.ctrl && chord.modifiers.shift && !chord.modifiers.alt);
        assert_eq!(chord.key, Key::Letter('K'));

        let chord = KeyChord::parse("cmd+option+7").unwrap();
        assert!(chord.modifiers.meta && chord.modifiers.alt);
        assert_eq!(chord.key, Key::Digit('7'));

        let chord = KeyChord::parse("ctrl+F12").unwrap();
        assert_eq!(chord.key, Key::F(12));
    }

    #[test]
    fn parses_modifier_followed_by_digit() {
        for (raw, ctrl, alt, shift, digit) in [
            ("ctrlAlt1", true, true, false, '1'),
            ("ctrlShift2", true, false, true, '2'),
        ] {
            let chord = KeyChord::parse(raw).unwrap();
            assert_eq!(chord.modifiers.ctrl, ctrl, "{raw}");
            assert_eq!(chord.modifiers.alt, alt, "{raw}");
            assert_eq!(chord.modifiers.shift, shift, "{raw}");
            assert_eq!(chord.key, Key::Digit(digit), "{raw}");
        }
    }

    #[test]
    fn rejects_empty_and_unknown() {
        assert_eq!(KeyChord::parse(""), Err(ChordParseError::Empty));
        assert_eq!(KeyChord::parse("ctrl+"), Err(ChordParseError::MissingKey));
        assert_eq!(
            KeyChord::parse("ctrl+NotAKey"),
            Err(ChordParseError::UnknownKey)
        );
        assert_eq!(KeyChord::parse("F25"), Err(ChordParseError::UnknownKey));
    }
}
