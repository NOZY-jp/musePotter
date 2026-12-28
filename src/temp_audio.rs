//! Private temporary WAV files for one utterance.
//!
//! Files are created only when an utterance has been confirmed by VAD, in a
//! per-user temp directory with a session-specific name. The owner decides
//! when Muse has finished reading them; discarding never touches any other
//! file. Startup cleanup removes only this app's orphaned files (dead process
//! or older than the configured age), never unrelated files.

use std::fs::{self, File};
use std::io::{self, BufWriter};
use std::path::{Path, PathBuf};
use std::time::{Duration, SystemTime};

pub const FILE_PREFIX: &str = "musepotter-";

#[cfg(all(unix, not(target_os = "linux")))]
extern "C" {
    #[link_name = "kill"]
    fn unix_kill(pid: i32, sig: i32) -> i32;
}

pub struct TempRecordingStore {
    base_dir: PathBuf,
}

impl TempRecordingStore {
    pub fn new(base_dir: PathBuf) -> io::Result<Self> {
        ensure_private_dir(&base_dir)?;
        Ok(Self { base_dir })
    }

    pub fn in_system_temp() -> io::Result<Self> {
        Self::new(std::env::temp_dir().join("muse-potter"))
    }

    /// Constructs the standard store; directory creation is retried when a
    /// file is created or cleanup runs so a transient problem is reported at
    /// the point of recording rather than blocking app startup.
    pub fn system_path() -> Self {
        Self {
            base_dir: std::env::temp_dir().join("muse-potter"),
        }
    }

    pub fn base_dir(&self) -> &Path {
        &self.base_dir
    }

    pub fn create(&self, session_id: u64) -> io::Result<TempRecording> {
        self.create_with_rate(session_id, 16_000)
    }

    pub fn create_with_rate(&self, session_id: u64, sample_rate: u32) -> io::Result<TempRecording> {
        ensure_private_dir(&self.base_dir)?;
        let file_name = format!("{}{}-{}.wav", FILE_PREFIX, std::process::id(), session_id);
        let path = self.base_dir.join(file_name);
        let spec = hound::WavSpec {
            channels: 1,
            sample_rate: sample_rate.max(1),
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

    /// Removes a single file previously created by this store. Paths outside
    /// the store's own naming scheme are refused.
    pub fn remove_owned(&self, path: &Path) -> io::Result<()> {
        let Some(parent) = path.parent() else {
            return Err(io::Error::new(
                io::ErrorKind::InvalidInput,
                "file is outside the temporary recording store",
            ));
        };
        if parent != self.base_dir {
            return Err(io::Error::new(
                io::ErrorKind::InvalidInput,
                "file is outside the temporary recording store",
            ));
        }
        let Some(name) = path.file_name().and_then(|name| name.to_str()) else {
            return Err(io::Error::new(
                io::ErrorKind::InvalidInput,
                "invalid temporary recording name",
            ));
        };
        if !name.starts_with(FILE_PREFIX) || !name.ends_with(".wav") {
            return Err(io::Error::new(
                io::ErrorKind::InvalidInput,
                "not a temporary recording file",
            ));
        }
        match fs::remove_file(path) {
            Ok(()) => Ok(()),
            Err(err) if err.kind() == io::ErrorKind::NotFound => Ok(()),
            Err(err) => Err(err),
        }
    }

    /// Removes only files this app created for other processes/runs. Files
    /// from dead processes are removed immediately (next-startup recovery);
    /// files from live processes are left alone until `max_age` elapses.
    pub fn cleanup_stale(&self, max_age: Duration) -> io::Result<usize> {
        let entries = match fs::read_dir(&self.base_dir) {
            Ok(entries) => entries,
            Err(err) if err.kind() == io::ErrorKind::NotFound => return Ok(0),
            Err(err) => return Err(err),
        };
        let current_pid_prefix = format!("{}{}-", FILE_PREFIX, std::process::id());
        let mut removed = 0usize;
        for entry in entries {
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
            let alive = parse_pid(&name).map(pid_is_alive).unwrap_or(false);
            if alive {
                let is_old = match metadata.modified() {
                    Ok(modified) => SystemTime::now()
                        .duration_since(modified)
                        .map(|age| age >= max_age)
                        .unwrap_or(true),
                    Err(_) => true,
                };
                if !is_old {
                    continue;
                }
            }
            if fs::remove_file(entry.path()).is_ok() {
                removed += 1;
            }
        }
        Ok(removed)
    }
}

fn ensure_private_dir(base_dir: &Path) -> io::Result<()> {
    fs::create_dir_all(base_dir)?;
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        let _ = fs::set_permissions(base_dir, fs::Permissions::from_mode(0o700));
    }
    Ok(())
}

fn parse_pid(file_name: &str) -> Option<u32> {
    let rest = file_name.strip_prefix(FILE_PREFIX)?;
    let pid = rest.split('-').next()?;
    pid.parse().ok()
}

fn pid_is_alive(pid: u32) -> bool {
    #[cfg(target_os = "windows")]
    {
        use windows_sys::Win32::Foundation::{CloseHandle, GetLastError, ERROR_ACCESS_DENIED};
        use windows_sys::Win32::System::Threading::{
            OpenProcess, PROCESS_QUERY_LIMITED_INFORMATION,
        };
        if pid == 0 {
            return false;
        }
        // SAFETY: OpenProcess only queries a process handle; no pointers are
        // dereferenced and a non-null handle is closed immediately.
        unsafe {
            let handle = OpenProcess(PROCESS_QUERY_LIMITED_INFORMATION, 0, pid);
            if !handle.is_null() {
                CloseHandle(handle);
                true
            } else {
                // Access denied can mean a live process with a different
                // privilege level; treat it as alive so its WAV is not
                // removed while it is still recording.
                GetLastError() == ERROR_ACCESS_DENIED
            }
        }
    }
    #[cfg(target_os = "linux")]
    {
        pid != 0 && Path::new("/proc").join(pid.to_string()).exists()
    }
    #[cfg(all(unix, not(target_os = "linux")))]
    {
        if pid == 0 || pid > i32::MAX as u32 {
            return false;
        }
        // POSIX signal 0 checks for existence/permission without delivering
        // a signal. EPERM (1) means the process exists; ESRCH means absent.
        let result = unsafe { unix_kill(pid as i32, 0) };
        if result == 0 {
            true
        } else {
            std::io::Error::last_os_error().raw_os_error() == Some(1)
        }
    }
    #[cfg(not(any(unix, target_os = "windows")))]
    {
        let _ = pid;
        true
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
    pub fn finish_owned(mut self) -> io::Result<TempAudioFile> {
        if let Some(writer) = self.writer.take() {
            if let Err(error) = writer.finalize() {
                let _ = fs::remove_file(&self.path);
                return Err(io::Error::other(error.to_string()));
            }
        }
        Ok(TempAudioFile {
            path: self.path.clone(),
        })
    }

    pub fn finish(self) -> io::Result<PathBuf> {
        self.finish_owned().map(|file| file.path)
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

/// A finalized temporary WAV owned by a single session. It stays on disk
/// until the owner explicitly removes it after Muse has finished reading it.
pub struct TempAudioFile {
    path: PathBuf,
}

impl TempAudioFile {
    pub fn path(&self) -> &Path {
        &self.path
    }

    pub fn into_path(self) -> PathBuf {
        self.path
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
    fn finishes_wav_for_later_deletion_with_source_rate() {
        let dir = tempdir().unwrap();
        let store = TempRecordingStore::new(dir.path().to_path_buf()).unwrap();
        let mut recording = store.create_with_rate(9, 48_000).unwrap();
        recording.write_samples(&[0.25, -0.25]).unwrap();
        let file = recording.finish_owned().unwrap();
        let path = file.path().to_path_buf();
        assert!(path.exists());
        let reader = hound::WavReader::open(&path).unwrap();
        assert_eq!(reader.spec().sample_rate, 48_000);
        assert_eq!(reader.spec().channels, 1);
        store.remove_owned(&path).unwrap();
        assert!(!path.exists());
    }

    #[test]
    fn remove_owned_refuses_unrelated_or_outside_paths() {
        let dir = tempdir().unwrap();
        let store = TempRecordingStore::new(dir.path().join("private")).unwrap();
        let unrelated = dir.path().join("musepotter-1-1.wav");
        fs::write(&unrelated, b"keep").unwrap();
        assert!(store.remove_owned(&unrelated).is_err());
        assert!(unrelated.exists());

        let inside_other = dir.path().join("private").join("important.wav");
        fs::write(&inside_other, b"keep").unwrap();
        assert!(store.remove_owned(&inside_other).is_err());
        assert!(inside_other.exists());
    }

    #[test]
    fn cleanup_removes_only_orphaned_app_files() {
        let dir = tempdir().unwrap();
        let store = TempRecordingStore::new(dir.path().to_path_buf()).unwrap();
        let active = store.create(1).unwrap();
        let active_path = active.path().to_path_buf();

        // A PID that cannot exist (and is not this process) is treated as an
        // abandoned run and removed even with a long max_age.
        let orphan = dir.path().join("musepotter-4294967295-1.wav");
        let unrelated = dir.path().join("important.wav");
        let notes = dir.path().join("notes.txt");
        fs::write(&orphan, b"old").unwrap();
        fs::write(&unrelated, b"keep").unwrap();
        fs::write(&notes, b"keep").unwrap();

        let removed = store.cleanup_stale(Duration::from_secs(3600)).unwrap();
        assert_eq!(removed, 1);
        assert!(!orphan.exists());
        assert!(active_path.exists());
        assert!(unrelated.exists());
        assert!(notes.exists());
        active.discard().unwrap();
    }
}
