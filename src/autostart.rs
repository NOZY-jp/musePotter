//! Optional start-at-login entry written only when the user turns the switch on.
//!
//! No background service is installed and no existing startup entry is
//! modified; the app owns one clearly named file and removes only that file.

use std::fs;
use std::io;
use std::path::{Path, PathBuf};

pub fn set_enabled(enabled: bool) -> io::Result<()> {
    let path = entry_path()?;
    if enabled {
        let exe = std::env::current_exe()?;
        if let Some(parent) = path.parent() {
            fs::create_dir_all(parent)?;
        }
        fs::write(&path, entry_contents(&exe))?;
    } else {
        match fs::remove_file(&path) {
            Ok(()) => {}
            Err(err) if err.kind() == io::ErrorKind::NotFound => {}
            Err(err) => return Err(err),
        }
    }
    Ok(())
}

#[cfg(target_os = "windows")]
fn entry_path() -> io::Result<PathBuf> {
    let appdata = std::env::var_os("APPDATA")
        .ok_or_else(|| io::Error::new(io::ErrorKind::NotFound, "APPDATA is not set"))?;
    Ok(PathBuf::from(appdata)
        .join("Microsoft")
        .join("Windows")
        .join("Start Menu")
        .join("Programs")
        .join("Startup")
        .join("musePotter.cmd"))
}

#[cfg(target_os = "windows")]
fn entry_contents(exe: &Path) -> Vec<u8> {
    format!("@echo off\r\nstart \"\" \"{}\"\r\n", exe.display()).into_bytes()
}

#[cfg(target_os = "macos")]
fn entry_path() -> io::Result<PathBuf> {
    let home = std::env::var_os("HOME")
        .ok_or_else(|| io::Error::new(io::ErrorKind::NotFound, "HOME is not set"))?;
    Ok(PathBuf::from(home)
        .join("Library")
        .join("LaunchAgents")
        .join("com.musepotter.app.plist"))
}

#[cfg(target_os = "macos")]
fn entry_contents(exe: &Path) -> Vec<u8> {
    let exe = exe.display().to_string();
    format!(
        "<?xml version=\"1.0\" encoding=\"UTF-8\"?>\n\
<!DOCTYPE plist PUBLIC \"-//Apple//DTD PLIST 1.0//EN\" \"http://www.apple.com/DTDs/PropertyList-1.0.dtd\">\n\
<plist version=\"1.0\"><dict>\n\
  <key>Label</key><string>com.musepotter.app</string>\n\
  <key>ProgramArguments</key><array><string>{exe}</string></array>\n\
  <key>RunAtLoad</key><true/>\n\
</dict></plist>\n"
    )
    .into_bytes()
}

#[cfg(all(unix, not(target_os = "macos")))]
fn entry_path() -> io::Result<PathBuf> {
    let base = std::env::var_os("XDG_CONFIG_HOME")
        .map(PathBuf::from)
        .or_else(|| std::env::var_os("HOME").map(|home| PathBuf::from(home).join(".config")))
        .ok_or_else(|| io::Error::new(io::ErrorKind::NotFound, "HOME is not set"))?;
    Ok(base.join("autostart").join("muse-potter.desktop"))
}

#[cfg(all(unix, not(target_os = "macos")))]
fn entry_contents(exe: &Path) -> Vec<u8> {
    format!(
        "[Desktop Entry]\n\
Type=Application\n\
Name=musePotter\n\
Exec=\"{}\"\n\
X-GNOME-Autostart-enabled=true\n",
        exe.display()
    )
    .into_bytes()
}
