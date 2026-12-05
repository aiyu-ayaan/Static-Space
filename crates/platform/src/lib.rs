//! Operating system calls: monitors and the desktop wallpaper.

use std::path::{Path, PathBuf};

use directories::ProjectDirs;
use static_space_core::compose::{ComposeError, Failure, Slot};
use static_space_core::config::{Config, Fit, Kind};
use static_space_core::monitor::{Monitor, Rect};

#[cfg(target_os = "linux")]
mod linux;
#[cfg(target_os = "linux")]
pub mod linux_signals;
#[cfg(target_os = "linux")]
mod linux_video;
#[cfg(windows)]
pub mod windows;
#[cfg(windows)]
pub mod windows_signals;
#[cfg(windows)]
mod windows_video;

/// The daemon's signal watchers, with the same names on every system.
#[cfg(target_os = "linux")]
pub use linux_signals as signals;
#[cfg(target_os = "linux")]
pub use linux_video::VideoWindow;
#[cfg(windows)]
pub use windows_signals as signals;
#[cfg(windows)]
pub use windows_video::VideoWindow;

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
    /// Sends one IPC command line to a running video daemon. Returns `Ok(true)`
    /// if the daemon was reachable.
    fn send_video_command(&self, _command: &str) -> Result<bool, PlatformError> {
        Ok(false)
    }
}

pub fn desktop() -> Result<Box<dyn Desktop>, PlatformError> {
    #[cfg(target_os = "linux")]
    return Ok(Box::new(linux::Gnome));
    #[cfg(windows)]
    return windows::desktop();
    #[cfg(not(any(target_os = "linux", windows)))]
    Err(PlatformError::Unsupported("this operating system"))
}

pub fn config_path() -> Result<PathBuf, PlatformError> {
    Ok(dirs()?.config_dir().join("config.toml"))
}

/// The daemon's named pipe: one per user, named after the config directory.
#[cfg(windows)]
pub fn socket_path() -> Result<PathBuf, PlatformError> {
    let config = dirs()?.config_dir().to_path_buf();
    let hash = fnv1a_64(config.as_os_str().as_encoded_bytes());
    Ok(format!(r"\\.\pipe\static-space-{hash:016x}").into())
}

/// Where the daemon listens. Isolated per custom `XDG_CONFIG_HOME` so test runs
/// never hijack the user's running daemon socket.
#[cfg(not(windows))]
pub fn socket_path() -> Result<PathBuf, PlatformError> {
    let base = directories::BaseDirs::new().ok_or(PlatformError::NoHome)?;
    let dir = base.runtime_dir().ok_or(PlatformError::Unsupported(
        "a session without XDG_RUNTIME_DIR",
    ))?;
    let name = match std::env::var_os("XDG_CONFIG_HOME") {
        Some(custom)
            if !custom.is_empty() && Path::new(&custom) != base.home_dir().join(".config") =>
        {
            format!(
                "static-space-{:016x}.sock",
                fnv1a_64(custom.as_encoded_bytes())
            )
        }
        _ => "static-space.sock".into(),
    };
    Ok(dir.join(name))
}

fn fnv1a_64(bytes: &[u8]) -> u64 {
    let mut hash: u64 = 0xcbf2_9ce4_8422_2325;
    for &b in bytes {
        hash ^= u64::from(b);
        hash = hash.wrapping_mul(0x0100_0000_01b3);
    }
    hash
}

/// Where thumbnails are kept.
pub fn cache_dir() -> Result<PathBuf, PlatformError> {
    Ok(dirs()?.cache_dir().into())
}

/// Where the last frame of `video` on `monitor_id` is kept.
pub fn still_file(cache: &Path, monitor_id: &str, video: &Path) -> PathBuf {
    let safe: String = monitor_id
        .chars()
        .map(|c| if c.is_ascii_alphanumeric() { c } else { '_' })
        .collect();
    let hash = fnv1a_64(video.as_os_str().as_encoded_bytes());
    cache.join("stills").join(format!("{safe}-{hash:016x}.png"))
}

/// Gives video monitors their last frame, so the wallpaper below is not black.
pub fn fill_stills(cache: &Path, config: &Config, monitors: &[Monitor], slots: &mut [Slot]) {
    if slots.len() != monitors.len() || config.span.is_some() {
        return;
    }
    for (monitor, slot) in monitors.iter().zip(slots) {
        if let Some(a) = config.monitor.get(&monitor.id)
            && a.kind == Kind::Video
        {
            let still = still_file(cache, &monitor.id, &a.path);
            if still.is_file() {
                slot.photo = Some((still, a.fit));
            }
        }
    }
}

/// True when `window` covers at least half of `monitor`'s area.
pub fn window_covers_monitor(window: Rect, monitor: Rect) -> bool {
    let left = i64::from(window.x).max(i64::from(monitor.x));
    let top = i64::from(window.y).max(i64::from(monitor.y));
    let right = (i64::from(window.x) + i64::from(window.w))
        .min(i64::from(monitor.x) + i64::from(monitor.w));
    let bottom = (i64::from(window.y) + i64::from(window.h))
        .min(i64::from(monitor.y) + i64::from(monitor.h));
    if right <= left || bottom <= top {
        return false;
    }
    let overlap = (right - left) * (bottom - top);
    let monitor_area = i64::from(monitor.w) * i64::from(monitor.h);
    monitor_area > 0 && overlap * 2 >= monitor_area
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
    fn stills_fill_only_the_video_they_were_taken_from() {
        let dir = tempfile::tempdir().unwrap();
        let rect = static_space_core::monitor::Rect {
            x: 0,
            y: 0,
            w: 8,
            h: 8,
        };
        let monitors = [Monitor {
            id: "edid:1".into(),
            connector: "DP-0".into(),
            rect,
            primary: true,
        }];
        let mut config = Config::default();
        let mut set = |path: &str| {
            config.monitor.insert(
                "edid:1".into(),
                static_space_core::config::Assignment {
                    kind: Kind::Video,
                    path: path.into(),
                    fit: Fit::Fill,
                },
            );
            let mut slots = [Slot { rect, photo: None }];
            fill_stills(dir.path(), &config, &monitors, &mut slots);
            slots[0].photo.is_some()
        };
        let still = still_file(dir.path(), "edid:1", Path::new("/a.mp4"));
        std::fs::create_dir_all(still.parent().unwrap()).unwrap();
        std::fs::write(still, "x").unwrap();
        assert!(set("/a.mp4"));
        assert!(!set("/b.mp4"));
    }

    #[test]
    fn file_uri_escapes() {
        assert_eq!(
            file_uri(Path::new("/a b/#1%.png")),
            "file:///a%20b/%231%25.png"
        );
        assert_eq!(file_uri(Path::new("/é")), "file:///%C3%A9");
    }
}
