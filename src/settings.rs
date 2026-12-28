//! Simple persisted preferences.
//!
//! Every setting has a safe, usable default so the app works without opening
//! the settings screen. Changes are written atomically and the caller can
//! roll back a failed save to keep the visible value equal to the file.

use std::fs;
use std::io;
use std::path::{Path, PathBuf};

use serde::{Deserialize, Serialize};

pub const DEFAULT_SEND_DELAY_SECS: u32 = 2;
pub const MAX_SEND_DELAY_SECS: u32 = 10;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, Default)]
#[serde(rename_all = "snake_case")]
pub enum WakeWordChoice {
    #[default]
    Default,
    Custom,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, Default)]
#[serde(rename_all = "snake_case")]
pub enum Sensitivity {
    Low,
    #[default]
    Normal,
    High,
}

#[derive(Debug, Clone, Copy, PartialEq)]
pub struct DetectorTuning {
    pub threshold: Option<f32>,
    pub avg_threshold: Option<f32>,
}

impl Sensitivity {
    pub const ALL: &'static [Sensitivity] =
        &[Sensitivity::Low, Sensitivity::Normal, Sensitivity::High];

    /// Maps the plain-language choice to detector score thresholds.
    pub fn tuning(self) -> DetectorTuning {
        match self {
            Sensitivity::Low => DetectorTuning {
                threshold: Some(0.60),
                avg_threshold: Some(0.25),
            },
            Sensitivity::Normal => DetectorTuning {
                threshold: Some(0.50),
                avg_threshold: Some(0.20),
            },
            Sensitivity::High => DetectorTuning {
                threshold: Some(0.42),
                avg_threshold: Some(0.16),
            },
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, Default)]
pub enum MicrophoneChoice {
    #[default]
    SystemDefault,
    Named(String),
}

impl MicrophoneChoice {
    pub fn selected_name(&self) -> Option<&str> {
        match self {
            MicrophoneChoice::SystemDefault => None,
            MicrophoneChoice::Named(name) => Some(name.as_str()),
        }
    }
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct AppSettings {
    pub version: u32,
    pub wake_word: WakeWordChoice,
    pub onboarding_completed: bool,
    pub sensitivity: Sensitivity,
    pub microphone: MicrophoneChoice,
    pub auto_send: bool,
    pub send_delay_secs: u32,
    pub launch_on_startup: bool,
}

impl Default for AppSettings {
    fn default() -> Self {
        Self {
            version: 1,
            wake_word: WakeWordChoice::Default,
            onboarding_completed: false,
            sensitivity: Sensitivity::Normal,
            microphone: MicrophoneChoice::SystemDefault,
            auto_send: false,
            send_delay_secs: DEFAULT_SEND_DELAY_SECS,
            launch_on_startup: false,
        }
    }
}

impl AppSettings {
    pub fn sanitized(mut self) -> Self {
        self.version = 1;
        self.send_delay_secs = self.send_delay_secs.min(MAX_SEND_DELAY_SECS);
        if let MicrophoneChoice::Named(name) = &self.microphone {
            if name.trim().is_empty() {
                self.microphone = MicrophoneChoice::SystemDefault;
            }
        }
        self
    }
}

#[derive(Debug, Clone)]
pub struct SettingsStore {
    dir: PathBuf,
}

impl SettingsStore {
    pub fn new(dir: PathBuf) -> Self {
        Self { dir }
    }

    /// The per-user configuration directory for the current platform.
    pub fn system() -> Self {
        Self::new(default_config_dir())
    }

    pub fn dir(&self) -> &Path {
        &self.dir
    }

    pub fn settings_path(&self) -> PathBuf {
        self.dir.join("settings.json")
    }

    pub fn load(&self) -> AppSettings {
        fs::read_to_string(self.settings_path())
            .ok()
            .and_then(|text| serde_json::from_str::<AppSettings>(&text).ok())
            .unwrap_or_default()
            .sanitized()
    }

    pub fn save(&self, settings: &AppSettings) -> io::Result<()> {
        let normalized = settings.clone().sanitized();
        let bytes = serde_json::to_vec_pretty(&normalized)
            .map_err(|err| io::Error::new(io::ErrorKind::InvalidData, err))?;
        write_atomic(&self.settings_path(), &bytes)
    }

    /// Applies one change and persists it. A failed save restores the previous
    /// value in memory so the UI can show the original value with an error.
    pub fn try_update<F>(&self, settings: &mut AppSettings, change: F) -> io::Result<()>
    where
        F: FnOnce(&mut AppSettings),
    {
        let previous = settings.clone();
        change(settings);
        *settings = settings.clone().sanitized();
        if let Err(err) = self.save(settings) {
            *settings = previous;
            return Err(err);
        }
        Ok(())
    }
}

pub fn default_config_dir() -> PathBuf {
    let base = if cfg!(target_os = "windows") {
        std::env::var_os("APPDATA")
            .map(PathBuf::from)
            .or_else(|| std::env::var_os("LOCALAPPDATA").map(PathBuf::from))
            .unwrap_or_else(|| PathBuf::from("."))
    } else if cfg!(target_os = "macos") {
        std::env::var_os("HOME")
            .map(PathBuf::from)
            .map(|home| home.join("Library").join("Application Support"))
            .unwrap_or_else(|| PathBuf::from("."))
    } else {
        std::env::var_os("XDG_CONFIG_HOME")
            .map(PathBuf::from)
            .or_else(|| {
                std::env::var_os("HOME")
                    .map(PathBuf::from)
                    .map(|home| home.join(".config"))
            })
            .unwrap_or_else(|| PathBuf::from("."))
    };
    base.join("musePotter")
}

pub(crate) fn write_atomic(path: &Path, bytes: &[u8]) -> io::Result<()> {
    if let Some(parent) = path.parent() {
        fs::create_dir_all(parent)?;
    }
    let file_name = path
        .file_name()
        .and_then(|name| name.to_str())
        .unwrap_or("muse-potter");
    let temp = path.with_file_name(format!(".{file_name}.{}.tmp", std::process::id()));
    fs::write(&temp, bytes)?;
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        let _ = fs::set_permissions(&temp, fs::Permissions::from_mode(0o600));
    }
    #[cfg(windows)]
    {
        use std::os::windows::ffi::OsStrExt;
        use windows_sys::Win32::Storage::FileSystem::{
            MoveFileExW, MOVEFILE_REPLACE_EXISTING, MOVEFILE_WRITE_THROUGH,
        };
        let from: Vec<u16> = temp
            .as_os_str()
            .encode_wide()
            .chain(std::iter::once(0))
            .collect();
        let to: Vec<u16> = path
            .as_os_str()
            .encode_wide()
            .chain(std::iter::once(0))
            .collect();
        // Replace the destination in one operation; unlike remove-then-rename
        // this keeps the old file intact if the replacement fails.
        let replaced = unsafe {
            MoveFileExW(
                from.as_ptr(),
                to.as_ptr(),
                MOVEFILE_REPLACE_EXISTING | MOVEFILE_WRITE_THROUGH,
            )
        };
        if replaced == 0 {
            let err = io::Error::last_os_error();
            let _ = fs::remove_file(&temp);
            return Err(err);
        }
        Ok(())
    }
    #[cfg(not(windows))]
    {
        if let Err(err) = fs::rename(&temp, path) {
            let _ = fs::remove_file(&temp);
            return Err(err);
        }
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use tempfile::tempdir;

    #[test]
    fn defaults_need_no_setup_and_map_sensitivity() {
        let settings = AppSettings::default();
        assert_eq!(settings.wake_word, WakeWordChoice::Default);
        assert_eq!(settings.sensitivity, Sensitivity::Normal);
        assert_eq!(settings.microphone, MicrophoneChoice::SystemDefault);
        assert!(!settings.auto_send);
        assert!(settings.send_delay_secs <= MAX_SEND_DELAY_SECS);

        let low = Sensitivity::Low.tuning();
        let normal = Sensitivity::Normal.tuning();
        let high = Sensitivity::High.tuning();
        assert!(low.threshold.unwrap() > normal.threshold.unwrap());
        assert!(normal.threshold.unwrap() > high.threshold.unwrap());
    }

    #[test]
    fn saves_reloads_and_sanitizes() {
        let dir = tempdir().unwrap();
        let store = SettingsStore::new(dir.path().to_path_buf());
        assert_eq!(store.load(), AppSettings::default());

        let settings = AppSettings {
            wake_word: WakeWordChoice::Custom,
            sensitivity: Sensitivity::High,
            microphone: MicrophoneChoice::Named("USB Mic".to_string()),
            auto_send: true,
            send_delay_secs: 6,
            launch_on_startup: true,
            onboarding_completed: true,
            ..Default::default()
        };
        store.save(&settings).unwrap();
        assert_eq!(store.load(), settings);

        let mut invalid = settings.clone();
        invalid.send_delay_secs = 999;
        invalid.microphone = MicrophoneChoice::Named("   ".to_string());
        store.save(&invalid).unwrap();
        let loaded = store.load();
        assert_eq!(loaded.send_delay_secs, MAX_SEND_DELAY_SECS);
        assert_eq!(loaded.microphone, MicrophoneChoice::SystemDefault);
    }

    #[test]
    fn atomic_write_replaces_existing_file_without_leaving_temp_files() {
        let dir = tempdir().unwrap();
        let path = dir.path().join("settings.json");
        fs::write(&path, b"old").unwrap();
        write_atomic(&path, b"new").unwrap();
        assert_eq!(fs::read(&path).unwrap(), b"new");
        let entries: Vec<String> = fs::read_dir(dir.path())
            .unwrap()
            .map(|entry| entry.unwrap().file_name().to_string_lossy().to_string())
            .collect();
        assert_eq!(entries, vec!["settings.json".to_string()]);
    }

    #[cfg(windows)]
    #[test]
    fn failed_windows_replace_keeps_existing_file_and_content() {
        use std::os::windows::fs::OpenOptionsExt;
        let dir = tempdir().unwrap();
        let path = dir.path().join("settings.json");
        fs::write(&path, b"old").unwrap();
        let locked = fs::OpenOptions::new()
            .read(true)
            .write(true)
            .share_mode(0)
            .open(&path)
            .unwrap();
        assert!(write_atomic(&path, b"new").is_err());
        drop(locked);
        assert_eq!(fs::read(&path).unwrap(), b"old");
        write_atomic(&path, b"new").unwrap();
        assert_eq!(fs::read(&path).unwrap(), b"new");
    }

    #[test]
    fn failed_update_rolls_back_in_memory_and_on_disk() {
        let dir = tempdir().unwrap();
        let store = SettingsStore::new(dir.path().to_path_buf());
        let mut settings = AppSettings::default();
        store.save(&settings).unwrap();

        // A regular file in place of the directory makes saving fail.
        let blocked = SettingsStore::new(dir.path().join("not-a-dir"));
        fs::write(dir.path().join("not-a-dir"), b"x").unwrap();
        assert!(blocked
            .try_update(&mut settings, |value| value.auto_send = true)
            .is_err());
        assert!(!settings.auto_send);
        assert!(!store.load().auto_send);
    }
}
