//! Operating system calls: monitors and the desktop wallpaper.

use std::path::{Path, PathBuf};

use directories::ProjectDirs;
use static_space_core::compose::{ComposeError, Failure, Slot};
use static_space_core::config::Fit;
use static_space_core::monitor::Monitor;

#[cfg(target_os = "linux")]
mod linux;
#[cfg(target_os = "linux")]
mod linux_video;
#[cfg(not(target_os = "linux"))]
mod windows;

#[cfg(target_os = "linux")]
pub use linux_video::VideoWindow;

#[derive(Debug, thiserror::Error)]
pub enum PlatformError {
    #[error("{0} is not supported yet")]
    Unsupported(&'static str),
    #[error("cannot read the monitors: {0}")]
    Monitors(String),
    #[error("cannot set the wallpaper: {0}")]
    Desktop(String),
    #[error("no home directory")]
    NoHome,
    #[error(transparent)]
    Compose(#[from] ComposeError),
    #[error(transparent)]
    Io(#[from] std::io::Error),
}

/// The wallpaper the operating system shows now.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Current {
    pub path: PathBuf,
    pub fit: Fit,
    /// One image over all monitors instead of one copy on each.
    pub spanned: bool,
}

pub trait Desktop {
    /// `None` when there is no picture, or it cannot be asked for.
    fn current_wallpaper(&self) -> Option<Current> {
        None
    }
    fn monitors(&self) -> Result<Vec<Monitor>, PlatformError>;
    /// If every photo fails, the desktop is left untouched.
    fn set_photos(&self, slots: &[Slot]) -> Result<Vec<Failure>, PlatformError>;
    /// Runs `static-space apply` at every login.
    fn run_at_login(&self) -> Result<(), PlatformError>;
    /// Tells a running video daemon the config changed, and starts one when
    /// `wanted` and none runs.
    fn sync_video(&self, wanted: bool) -> Result<(), PlatformError>;
}

pub fn desktop() -> Result<Box<dyn Desktop>, PlatformError> {
    #[cfg(target_os = "linux")]
    return Ok(Box::new(linux::Gnome));
    #[cfg(not(target_os = "linux"))]
    windows::desktop()
}

pub fn config_path() -> Result<PathBuf, PlatformError> {
    Ok(dirs()?.config_dir().join("config.toml"))
}

/// Where the daemon listens.
pub fn socket_path() -> Result<PathBuf, PlatformError> {
    let base = directories::BaseDirs::new().ok_or(PlatformError::NoHome)?;
    let dir = base.runtime_dir().ok_or(PlatformError::Unsupported(
        "a session without XDG_RUNTIME_DIR",
    ))?;
    Ok(dir.join("static-space.sock"))
}

/// Where thumbnails are kept.
pub fn cache_dir() -> Result<PathBuf, PlatformError> {
    Ok(dirs()?.cache_dir().into())
}

fn dirs() -> Result<ProjectDirs, PlatformError> {
    ProjectDirs::from("", "", "static-space").ok_or(PlatformError::NoHome)
}

/// A `file://` URI with everything but unreserved bytes and `/` escaped.
pub fn file_uri(path: &Path) -> String {
    let mut uri = String::from("file://");
    for &byte in path.as_os_str().as_encoded_bytes() {
        if byte.is_ascii_alphanumeric() || b"/-._~".contains(&byte) {
            uri.push(byte.into());
        } else {
            uri.push_str(&format!("%{byte:02X}"));
        }
    }
    uri
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn file_uri_escapes() {
        assert_eq!(
            file_uri(Path::new("/a b/#1%.png")),
            "file:///a%20b/%231%25.png"
        );
        assert_eq!(file_uri(Path::new("/é")), "file:///%C3%A9");
    }
}
