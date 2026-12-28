//! Read-only discovery of Muse's `shortcuts.json`.

use std::fs;
use std::path::{Path, PathBuf};

use serde_json::Value;

use super::chord::KeyChord;

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum ShortcutStatus {
    /// A usable shortcut was found in exactly one unambiguous form.
    Detected { chord: KeyChord, source: PathBuf },
    /// The user explicitly disabled the lane.
    Disabled,
    /// No Muse package, shortcut file, or lane was found.
    Missing,
    /// The file is not valid JSON or could not be read.
    Corrupt,
    /// The file uses a shape or version this version does not understand.
    Unsupported(String),
    /// The shortcut string is present but not a chord we can send.
    Invalid(String),
    /// Several Muse packages disagree about the shortcut.
    Ambiguous { candidates: Vec<(PathBuf, String)> },
}

impl ShortcutStatus {
    pub fn chord(&self) -> Option<&KeyChord> {
        match self {
            ShortcutStatus::Detected { chord, .. } => Some(chord),
            _ => None,
        }
    }

    pub fn is_usable(&self) -> bool {
        matches!(self, ShortcutStatus::Detected { .. })
    }
}

pub trait ShortcutProvider: Send {
    fn read(&self) -> ShortcutStatus;
}

/// Scans `.../Packages/Facebook.Muse_*/LocalState/shortcuts.json` roots.
///
/// Every root points at a directory that contains `Facebook.Muse_*` package
/// directories (normally `%LOCALAPPDATA%\Packages`). Reading is strictly
/// read-only.
#[derive(Debug, Clone)]
pub struct ShortcutFileProvider {
    package_roots: Vec<PathBuf>,
}

impl ShortcutFileProvider {
    pub fn new(package_roots: Vec<PathBuf>) -> Self {
        Self { package_roots }
    }

    pub fn from_env() -> Self {
        Self::new(default_package_roots())
    }

    pub fn candidates(&self) -> Vec<PathBuf> {
        let mut candidates = Vec::new();
        for root in &self.package_roots {
            let Ok(entries) = fs::read_dir(root) else {
                continue;
            };
            for entry in entries.flatten() {
                let name = entry.file_name();
                let name = name.to_string_lossy();
                if !name.starts_with("Facebook.Muse_") {
                    continue;
                }
                let shortcuts = entry.path().join("LocalState").join("shortcuts.json");
                if shortcuts.is_file() {
                    candidates.push(shortcuts);
                }
            }
        }
        candidates.sort();
        candidates.dedup();
        candidates
    }
}

impl ShortcutProvider for ShortcutFileProvider {
    fn read(&self) -> ShortcutStatus {
        let candidates = self.candidates();
        if candidates.is_empty() {
            return ShortcutStatus::Missing;
        }

        let mut results: Vec<(PathBuf, ShortcutStatus)> = candidates
            .into_iter()
            .map(|path| {
                let status = read_shortcut_file(&path);
                (path, status)
            })
            .collect();

        if results.len() == 1 {
            return results.remove(0).1;
        }

        let detected: Vec<(PathBuf, KeyChord)> = results
            .iter()
            .filter_map(|(path, status)| match status {
                ShortcutStatus::Detected { chord, .. } => Some((path.clone(), *chord)),
                _ => None,
            })
            .collect();

        if detected.len() == results.len() {
            let first_chord = detected[0].1;
            if detected.iter().all(|(_, chord)| *chord == first_chord) {
                return ShortcutStatus::Detected {
                    chord: first_chord,
                    source: detected[0].0.clone(),
                };
            }
        }

        // Any disagreement, including a valid package beside a disabled or
        // broken package, must not guess which lane Muse will use.
        let mut candidates = Vec::new();
        for (path, status) in results {
            let summary = match status {
                ShortcutStatus::Detected { chord, .. } => chord.display(),
                other => format!("{other:?}"),
            };
            candidates.push((path, summary));
        }
        ShortcutStatus::Ambiguous { candidates }
    }
}

pub fn default_package_roots() -> Vec<PathBuf> {
    #[cfg(target_os = "windows")]
    {
        if let Some(local) = std::env::var_os("LOCALAPPDATA") {
            return vec![PathBuf::from(local).join("Packages")];
        }
        if let Some(profile) = std::env::var_os("USERPROFILE") {
            return vec![PathBuf::from(profile)
                .join("AppData")
                .join("Local")
                .join("Packages")];
        }
    }
    Vec::new()
}

pub fn read_shortcut_file(path: &Path) -> ShortcutStatus {
    match fs::read_to_string(path) {
        Ok(contents) => parse_shortcut_document(&contents, path),
        Err(err) if err.kind() == std::io::ErrorKind::NotFound => ShortcutStatus::Missing,
        Err(_) => ShortcutStatus::Corrupt,
    }
}

pub fn parse_shortcut_document(contents: &str, source: &Path) -> ShortcutStatus {
    let value: Value = match serde_json::from_str(contents) {
        Ok(value) => value,
        Err(_) => return ShortcutStatus::Corrupt,
    };
    let Some(root) = value.as_object() else {
        return ShortcutStatus::Unsupported("root is not an object".to_string());
    };

    match root.get("version") {
        Some(version) if version.as_u64() == Some(1) => {}
        Some(_) => return ShortcutStatus::Unsupported("unknown version".to_string()),
        None => return ShortcutStatus::Unsupported("missing version".to_string()),
    }

    let Some(lanes) = root.get("lanes") else {
        return ShortcutStatus::Missing;
    };
    let Some(lanes) = lanes.as_object() else {
        return ShortcutStatus::Unsupported("lanes is not an object".to_string());
    };
    let Some(quick_access) = lanes.get("quickAccess") else {
        return ShortcutStatus::Missing;
    };

    match parse_quick_access_value(quick_access) {
        ParsedLane::Chord(chord) => ShortcutStatus::Detected {
            chord,
            source: source.to_path_buf(),
        },
        ParsedLane::Disabled => ShortcutStatus::Disabled,
        ParsedLane::Missing => ShortcutStatus::Missing,
        ParsedLane::Invalid(reason) => ShortcutStatus::Invalid(reason),
        ParsedLane::Unsupported(reason) => ShortcutStatus::Unsupported(reason),
    }
}

enum ParsedLane {
    Chord(KeyChord),
    Disabled,
    Missing,
    Invalid(String),
    Unsupported(String),
}

fn parse_quick_access_value(value: &Value) -> ParsedLane {
    match value {
        Value::Null => ParsedLane::Disabled,
        Value::Bool(false) => ParsedLane::Disabled,
        Value::Bool(true) => ParsedLane::Unsupported("boolean shortcut".to_string()),
        Value::String(text) => parse_quick_access_string(text),
        Value::Object(obj) => {
            if obj.get("enabled").and_then(Value::as_bool) == Some(false) {
                return ParsedLane::Disabled;
            }
            for key in ["accelerator", "chord", "keys", "key", "value"] {
                if let Some(Value::String(text)) = obj.get(key) {
                    return parse_quick_access_string(text);
                }
            }
            if obj.is_empty() {
                ParsedLane::Missing
            } else {
                ParsedLane::Unsupported("unknown quickAccess object".to_string())
            }
        }
        _ => ParsedLane::Unsupported("unknown quickAccess value".to_string()),
    }
}

fn parse_quick_access_string(text: &str) -> ParsedLane {
    let trimmed = text.trim();
    if trimmed.is_empty() {
        return ParsedLane::Disabled;
    }
    match trimmed.to_ascii_lowercase().as_str() {
        "none" | "disabled" | "off" => ParsedLane::Disabled,
        _ => match KeyChord::parse(trimmed) {
            Ok(chord) => ParsedLane::Chord(chord),
            Err(err) => ParsedLane::Invalid(err.to_string()),
        },
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::fs;
    use tempfile::tempdir;

    fn write_muse_shortcut(root: &Path, package_name: &str, contents: &str) -> PathBuf {
        let local_state = root.join(package_name).join("LocalState");
        fs::create_dir_all(&local_state).unwrap();
        let path = local_state.join("shortcuts.json");
        fs::write(&path, contents).unwrap();
        path
    }

    fn single_provider(root: &Path, contents: Option<&str>) -> ShortcutFileProvider {
        if let Some(contents) = contents {
            write_muse_shortcut(root, "Facebook.Muse_test", contents);
        }
        ShortcutFileProvider::new(vec![root.to_path_buf()])
    }

    #[test]
    fn parses_current_muse_file_shape() {
        let dir = tempdir().unwrap();
        let provider = single_provider(
            dir.path(),
            Some(r#"{"version":1,"lanes":{"quickAccess":"ctrlAltSpace"},"chords":{}}"#),
        );
        let status = provider.read();
        let chord = status.chord().unwrap();
        assert!(chord.modifiers.ctrl && chord.modifiers.alt);
        assert_eq!(chord.display(), "Ctrl+Alt+Space");
        assert!(matches!(status, ShortcutStatus::Detected { .. }));
    }

    #[test]
    fn follows_shortcut_changes_without_restart() {
        let dir = tempdir().unwrap();
        let provider = single_provider(
            dir.path(),
            Some(r#"{"version":1,"lanes":{"quickAccess":"ctrlAltSpace"}}"#),
        );
        assert_eq!(provider.read().chord().unwrap().display(), "Ctrl+Alt+Space");

        let path = dir
            .path()
            .join("Facebook.Muse_test")
            .join("LocalState")
            .join("shortcuts.json");
        fs::write(
            &path,
            r#"{"version":1,"lanes":{"quickAccess":"shiftAltK"}}"#,
        )
        .unwrap();
        assert_eq!(provider.read().chord().unwrap().display(), "Alt+Shift+K");
    }

    #[test]
    fn missing_file_or_lane_is_not_usable() {
        let dir = tempdir().unwrap();
        let provider = single_provider(dir.path(), None);
        assert_eq!(provider.read(), ShortcutStatus::Missing);

        let dir = tempdir().unwrap();
        let provider = single_provider(dir.path(), Some(r#"{"version":1,"lanes":{}}"#));
        assert_eq!(provider.read(), ShortcutStatus::Missing);
    }

    #[test]
    fn corrupt_json_is_not_usable() {
        let dir = tempdir().unwrap();
        let provider = single_provider(dir.path(), Some("{not json"));
        assert_eq!(provider.read(), ShortcutStatus::Corrupt);
    }

    #[test]
    fn unknown_format_is_not_usable() {
        let dir = tempdir().unwrap();
        let provider = single_provider(
            dir.path(),
            Some(r#"{"version":99,"lanes":{"quickAccess":"ctrlAltSpace"}}"#),
        );
        assert!(matches!(provider.read(), ShortcutStatus::Unsupported(_)));

        let dir = tempdir().unwrap();
        let provider = single_provider(
            dir.path(),
            Some(r#"{"version":1,"lanes":{"quickAccess":{"mystery":true}}}"#),
        );
        assert!(matches!(provider.read(), ShortcutStatus::Unsupported(_)));

        let dir = tempdir().unwrap();
        let provider = single_provider(dir.path(), Some(r#"{"version":1}"#));
        assert_eq!(provider.read(), ShortcutStatus::Missing);
    }

    #[test]
    fn disabled_values_are_not_usable() {
        for document in [
            r#"{"version":1,"lanes":{"quickAccess":null}}"#,
            r#"{"version":1,"lanes":{"quickAccess":false}}"#,
            r#"{"version":1,"lanes":{"quickAccess":""}}"#,
            r#"{"version":1,"lanes":{"quickAccess":"none"}}"#,
            r#"{"version":1,"lanes":{"quickAccess":"disabled"}}"#,
            r#"{"version":1,"lanes":{"quickAccess":{"enabled":false,"chord":"ctrlAltSpace"}}}"#,
        ] {
            let dir = tempdir().unwrap();
            let provider = single_provider(dir.path(), Some(document));
            assert_eq!(provider.read(), ShortcutStatus::Disabled, "{document}");
        }
    }

    #[test]
    fn invalid_chord_is_not_usable() {
        let dir = tempdir().unwrap();
        let provider = single_provider(
            dir.path(),
            Some(r#"{"version":1,"lanes":{"quickAccess":"ctrl+NotAKey"}}"#),
        );
        assert!(matches!(provider.read(), ShortcutStatus::Invalid(_)));
    }

    #[test]
    fn multiple_candidate_packages_must_agree() {
        let dir = tempdir().unwrap();
        write_muse_shortcut(
            dir.path(),
            "Facebook.Muse_aaa",
            r#"{"version":1,"lanes":{"quickAccess":"ctrlAltSpace"}}"#,
        );
        write_muse_shortcut(
            dir.path(),
            "Facebook.Muse_bbb",
            r#"{"version":1,"lanes":{"quickAccess":"ctrlAltSpace"}}"#,
        );
        let provider = ShortcutFileProvider::new(vec![dir.path().to_path_buf()]);
        assert!(provider.read().is_usable());

        let dir = tempdir().unwrap();
        write_muse_shortcut(
            dir.path(),
            "Facebook.Muse_aaa",
            r#"{"version":1,"lanes":{"quickAccess":"ctrlAltSpace"}}"#,
        );
        write_muse_shortcut(
            dir.path(),
            "Facebook.Muse_bbb",
            r#"{"version":1,"lanes":{"quickAccess":"ctrlShiftK"}}"#,
        );
        let provider = ShortcutFileProvider::new(vec![dir.path().to_path_buf()]);
        assert!(matches!(provider.read(), ShortcutStatus::Ambiguous { .. }));
    }

    #[test]
    fn ignores_unrelated_package_directories() {
        let dir = tempdir().unwrap();
        write_muse_shortcut(
            dir.path(),
            "Facebook.Muse_real",
            r#"{"version":1,"lanes":{"quickAccess":"ctrlAltSpace"}}"#,
        );
        fs::create_dir_all(dir.path().join("Other.App_123")).unwrap();
        let provider = ShortcutFileProvider::new(vec![dir.path().to_path_buf()]);
        assert!(provider.read().is_usable());
    }
}
