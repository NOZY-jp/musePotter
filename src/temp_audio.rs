//! Foundation for private temporary WAV files.
//!
//! This module creates session-specific WAV files in a per-user temp directory
//! and can discard them explicitly or clean up stale files from earlier runs.
//! It never persists waiting audio; callers only create a file after a wake
//! event and decide when it is safe to remove it.

use std::fs::{self, File};
use std::io::{self, BufWriter};
use std::path::{Path, PathBuf};
use std::time::{Duration, SystemTime};

pub const FILE_PREFIX: &str = "musepotter-";

pub struct TempRecordingStore {
    base_dir: PathBuf,
}

impl TempRecordingStore {
    pub fn new(base_dir: PathBuf) -> io::Result<Self> {
        fs::create_dir_all(&base_dir)?;
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            let _ = fs::set_permissions(&base_dir, fs::Permissions::from_mode(0o700));
        }
        Ok(Self { base_dir })
    }

    pub fn in_system_temp() -> io::Result<Self> {
        Self::new(std::env::temp_dir().join("muse-potter"))
    }

    pub fn base_dir(&self) -> &Path {
        &self.base_dir
    }

    pub fn create(&self, session_id: u64) -> io::Result<TempRecording> {
        let file_name = format!("{}{}-{}.wav", FILE_PREFIX, std::process::id(), session_id);
        let path = self.base_dir.join(file_name);
        let spec = hound::WavSpec {
            channels: 1,
            sample_rate: 16_000,
            bits_per_sample: 16,
            sample_format: hound::SampleFormat::Int,
        };
        let file = File::create(&path)?;
        let writer = hound::WavWriter::new(BufWriter::new(file), spec)
            .map_err(|err| io::Error::other(err.to_string()))?;
        Ok(TempRecording {
            path,
            writer: Some(writer),
        })
    }

    /// Removes only files this app created for other processes/runs. Active
    /// files of the current process and all unrelated files are left alone.
    pub fn cleanup_stale(&self, max_age: Duration) -> io::Result<usize> {
        let current_pid_prefix = format!("{}{}-", FILE_PREFIX, std::process::id());
        let mut removed = 0usize;
        for entry in fs::read_dir(&self.base_dir)? {
            let entry = entry?;
            let name = entry.file_name();
            let name = name.to_string_lossy();
            if !name.starts_with(FILE_PREFIX) || !name.ends_with(".wav") {
                continue;
            }
            if name.starts_with(&current_pid_prefix) {
                continue;
            }
            let metadata = match entry.metadata() {
                Ok(metadata) => metadata,
                Err(_) => continue,
            };
            if !metadata.is_file() {
                continue;
            }
            let is_old = match metadata.modified() {
                Ok(modified) => SystemTime::now()
                    .duration_since(modified)
                    .map(|age| age >= max_age)
                    .unwrap_or(true),
                Err(_) => true,
            };
            if is_old && fs::remove_file(entry.path()).is_ok() {
                removed += 1;
            }
        }
        Ok(removed)
    }
}

pub struct TempRecording {
    path: PathBuf,
    writer: Option<hound::WavWriter<BufWriter<File>>>,
}

impl TempRecording {
    pub fn path(&self) -> &Path {
        &self.path
    }

    pub fn write_samples(&mut self, samples: &[f32]) -> io::Result<()> {
        let writer = self
            .writer
            .as_mut()
            .ok_or_else(|| io::Error::other("recording is already closed"))?;
        for &sample in samples {
            let value = (sample.clamp(-1.0, 1.0) * i16::MAX as f32) as i16;
            writer
                .write_sample(value)
                .map_err(|err| io::Error::other(err.to_string()))?;
        }
        Ok(())
    }

    /// Finalizes the WAV and keeps it for the caller (for example until Muse
    /// has finished reading it).
    pub fn finish(mut self) -> io::Result<PathBuf> {
        if let Some(writer) = self.writer.take() {
            writer
                .finalize()
                .map_err(|err| io::Error::other(err.to_string()))?;
        }
        Ok(self.path.clone())
    }

    /// Discards only this session's file.
    pub fn discard(mut self) -> io::Result<()> {
        drop(self.writer.take());
        match fs::remove_file(&self.path) {
            Ok(()) => Ok(()),
            Err(err) if err.kind() == io::ErrorKind::NotFound => Ok(()),
            Err(err) => Err(err),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use tempfile::tempdir;

    #[test]
    fn creates_and_discards_only_its_own_session_file() {
        let dir = tempdir().unwrap();
        let store = TempRecordingStore::new(dir.path().join("private")).unwrap();
        let mut recording = store.create(7).unwrap();
        recording.write_samples(&[0.0, 0.5, -0.5]).unwrap();
        let path = recording.path().to_path_buf();
        assert!(path.exists());
        recording.discard().unwrap();
        assert!(!path.exists());
    }

    #[test]
    fn finishes_wav_for_later_deletion() {
        let dir = tempdir().unwrap();
        let store = TempRecordingStore::new(dir.path().to_path_buf()).unwrap();
        let mut recording = store.create(9).unwrap();
        recording.write_samples(&[0.25, -0.25]).unwrap();
        let path = recording.finish().unwrap();
        assert!(path.exists());
        let reader = hound::WavReader::open(&path).unwrap();
        assert_eq!(reader.spec().sample_rate, 16_000);
        assert_eq!(reader.spec().channels, 1);
        fs::remove_file(path).unwrap();
    }

    #[test]
    fn cleanup_removes_only_stale_app_files() {
        let dir = tempdir().unwrap();
        let store = TempRecordingStore::new(dir.path().to_path_buf()).unwrap();
        let active = store.create(1).unwrap();
        let active_path = active.path().to_path_buf();

        let orphan = dir.path().join("musepotter-999999-1.wav");
        let unrelated = dir.path().join("important.wav");
        let notes = dir.path().join("notes.txt");
        fs::write(&orphan, b"old").unwrap();
        fs::write(&unrelated, b"keep").unwrap();
        fs::write(&notes, b"keep").unwrap();

        let removed = store.cleanup_stale(Duration::ZERO).unwrap();
        assert_eq!(removed, 1);
        assert!(!orphan.exists());
        assert!(active_path.exists());
        assert!(unrelated.exists());
        assert!(notes.exists());
        active.discard().unwrap();
    }
}
