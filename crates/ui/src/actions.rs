//! Changes shared by the command line and the window.

use std::path::{Path, PathBuf};

use static_space_core::compose::{Slot, readable, recognised, slots, video};
use static_space_core::config::{Assignment, Config, Fit, Kind, Performance};
use static_space_core::ipc;
use static_space_core::monitor::Monitor;
use static_space_platform::Desktop;

/// Checks a video file opens and is non-empty; the player does the full decode.
pub fn video_readable(path: &Path) -> Result<(), String> {
    std::fs::File::open(path)
        .and_then(|f| f.metadata())
        .map_err(|e| e.to_string())
        .and_then(|m| {
            (m.is_file() && m.len() > 0)
                .then_some(())
                .ok_or_else(|| "not a video file".into())
        })
}

/// Adds the readable photos and videos; the others are named in the error.
pub fn add_to_library(config_path: &Path, files: &[PathBuf]) -> Result<(), String> {
    if files.is_empty() {
        return Ok(());
    }
    let mut config = load(config_path)?;
    let mut refused = Vec::new();
    for file in files {
        let path = std::path::absolute(file).map_err(text)?;
        let check = match Kind::of(&path) {
            Kind::Photo => recognised(&path),
            Kind::Video => video_readable(&path),
        };
        match check {
            Err(e) => refused.push(format!("{}: {e}", path.display())),
            Ok(()) if !config.library.contains(&path) => config.library.push(path),
            Ok(()) => {}
        }
    }
    save(&config, config_path)?;
    if refused.is_empty() {
        Ok(())
    } else {
        Err(format!("some files were not added\n{}", refused.join("\n")))
    }
}

/// Every photo or video in the folders and the folders below them. Other files
/// are left out; links to folders are not followed.
pub fn media_in(folders: &[PathBuf]) -> Result<Vec<PathBuf>, String> {
    let mut found = Vec::new();
    let mut waiting = folders.to_vec();
    while let Some(folder) = waiting.pop() {
        let entries =
            std::fs::read_dir(&folder).map_err(|e| format!("{}: {e}", folder.display()))?;
        for entry in entries {
            let entry = entry.map_err(text)?;
            let path = entry.path();
            if entry.file_type().map_err(text)?.is_dir() {
                waiting.push(path);
            } else if Kind::from_extension(&path).is_some() && path.is_file() {
                found.push(path);
            }
        }
    }
    found.sort();
    Ok(found)
}

/// The files `zenity` printed, one per line. Nothing when it was cancelled.
pub fn picked(output: &[u8]) -> Vec<PathBuf> {
    output
        .split(|&byte| byte == b'\n')
        .filter(|line| !line.is_empty())
        .map(path_from)
        .collect()
}

#[cfg(unix)]
fn path_from(bytes: &[u8]) -> PathBuf {
    use std::os::unix::ffi::OsStrExt;
    std::ffi::OsStr::from_bytes(bytes).into()
}

#[cfg(not(unix))]
fn path_from(bytes: &[u8]) -> PathBuf {
    String::from_utf8_lossy(bytes).into_owned().into()
}

/// A photo on one monitor.
pub fn set(
    desktop: &dyn Desktop,
    config_path: &Path,
    connector: &str,
    file: &Path,
    fit: Fit,
) -> Result<(), String> {
    change(
        desktop,
        config_path,
        file,
        fit,
        |config, monitors, photo| {
            let id = find(monitors, connector)?.id.clone();
            // Leaving a span: monitors with nothing of their own keep that picture.
            if let Some(span) = config.span.take() {
                for m in monitors {
                    config.monitor.entry(m.id.clone()).or_insert(span.clone());
                }
            }
            config.monitor.insert(id, photo);
            Ok(())
        },
    )
}

/// The same photo on every connected monitor.
pub fn set_all(
    desktop: &dyn Desktop,
    config_path: &Path,
    file: &Path,
    fit: Fit,
) -> Result<(), String> {
    change(
        desktop,
        config_path,
        file,
        fit,
        |config, monitors, photo| {
            config.span = None;
            for m in monitors {
                config.monitor.insert(m.id.clone(), photo.clone());
            }
            Ok(())
        },
    )
}

/// One photo stretched across all monitors.
pub fn set_span(
    desktop: &dyn Desktop,
    config_path: &Path,
    file: &Path,
    fit: Fit,
) -> Result<(), String> {
    change(desktop, config_path, file, fit, |config, _, photo| {
        if photo.kind == Kind::Video {
            return Err("a video cannot span monitors".into());
        }
        config.span = Some(photo);
        Ok(())
    })
}

fn change(
    desktop: &dyn Desktop,
    config_path: &Path,
    file: &Path,
    fit: Fit,
    edit: impl FnOnce(&mut Config, &[Monitor], Assignment) -> Result<(), String>,
) -> Result<(), String> {
    let mut config = load(config_path)?;
    let monitors = connected(desktop)?;
    let path = std::path::absolute(file).map_err(text)?;
    let kind = Kind::of(&path);
    match kind {
        Kind::Photo => readable(&path),
        Kind::Video => video_readable(&path),
    }
    .map_err(|e| format!("{}: {e}", path.display()))?;
    edit(&mut config, &monitors, Assignment { kind, path, fit })?;
    save(&config, config_path)?;
    desktop.run_at_login().map_err(text)?;
    show(desktop, &config, &monitors, false)
}

pub fn clear(desktop: &dyn Desktop, config_path: &Path, connector: &str) -> Result<(), String> {
    let mut config = load(config_path)?;
    let monitors = connected(desktop)?;
    let id = &find(&monitors, connector)?.id;
    // While spanned there is one photo to remove; the others come back.
    let removed = match config.span.take() {
        Some(span) => span,
        None => config
            .monitor
            .remove(id)
            .ok_or_else(|| format!("nothing is set on {connector}"))?,
    };
    save(&config, config_path)?;
    show(desktop, &config, &monitors, removed.kind == Kind::Photo)
}

/// Saves performance/power rules and notifies a running video daemon to reload.
pub fn set_performance(
    desktop: &dyn Desktop,
    config_path: &Path,
    performance: Performance,
) -> Result<(), String> {
    let mut config = load(config_path)?;
    config.performance = performance;
    save(&config, config_path)?;
    let wanted = desktop
        .monitors()
        .ok()
        .is_some_and(|monitors| video(&config, &monitors).is_some());
    desktop.sync_video(wanted).map_err(text)
}

/// Sends a manual pause or resume command to a running video daemon.
pub fn set_manual_pause(desktop: &dyn Desktop, paused: bool) -> Result<bool, String> {
    let cmd = if paused {
        ipc::PAUSE_ALL
    } else {
        ipc::RESUME_ALL
    };
    desktop.send_video_command(cmd).map_err(text)
}

/// Puts the config on screen. With no photo anywhere the system wallpaper is
/// left alone, unless a photo was just removed.
pub fn show(
    desktop: &dyn Desktop,
    config: &Config,
    monitors: &[Monitor],
    removed_photo: bool,
) -> Result<(), String> {
    desktop
        .sync_video(video(config, monitors).is_some())
        .map_err(text)?;
    let mut slots = slots(config, monitors);
    if !removed_photo && slots.iter().all(|s| s.photo.is_none()) {
        return Ok(());
    }
    if let Ok(cache) = static_space_platform::cache_dir() {
        static_space_platform::fill_stills(&cache, config, monitors, &mut slots);
    }
    paint(desktop, &slots)
}

fn paint(desktop: &dyn Desktop, slots: &[Slot]) -> Result<(), String> {
    let failures = desktop.set_photos(slots).map_err(text)?;
    if failures.is_empty() {
        return Ok(());
    }
    let lines: Vec<String> = failures
        .iter()
        .map(|f| format!("{}: {}", f.path.display(), f.reason))
        .collect();
    Err(format!("some photos were not shown\n{}", lines.join("\n")))
}

pub fn connected(desktop: &dyn Desktop) -> Result<Vec<Monitor>, String> {
    desktop.monitors().map_err(text)
}

fn find<'a>(monitors: &'a [Monitor], connector: &str) -> Result<&'a Monitor, String> {
    monitors
        .iter()
        .find(|m| m.connector == connector)
        .ok_or_else(|| format!("no monitor {connector}; see `static-space monitors`"))
}

pub fn load(path: &Path) -> Result<Config, String> {
    Config::load(path).map_err(text)
}

fn save(config: &Config, path: &Path) -> Result<(), String> {
    config
        .save(path)
        .map_err(|e| format!("cannot write {}: {e}", path.display()))
}

pub fn text(error: impl std::fmt::Display) -> String {
    error.to_string()
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::tests::Fake;

    fn photo(dir: &Path) -> PathBuf {
        let path = dir.join("p.bmp");
        std::fs::write(&path, crate::tests::bmp_bytes()).unwrap();
        path
    }

    #[test]
    fn add_to_library_keeps_good_files() {
        let dir = tempfile::tempdir().unwrap();
        let config = dir.path().join("config.toml");
        let good = photo(dir.path());
        let bad = dir.path().join("bad.png");
        std::fs::write(&bad, "no").unwrap();
        let files = [good.clone(), bad, good.clone()];
        let error = add_to_library(&config, &files).unwrap_err();
        assert!(error.contains("bad.png"), "{error}");
        assert!(add_to_library(&config, &files[2..]).is_ok());
        assert_eq!(load(&config).unwrap().library, [good]);
    }

    #[test]
    fn add_to_library_never_overwrites_invalid_config() {
        let dir = tempfile::tempdir().unwrap();
        let config = dir.path().join("config.toml");
        std::fs::write(&config, "nonsense =").unwrap();
        assert!(add_to_library(&config, &[photo(dir.path())]).is_err());
        assert_eq!(std::fs::read_to_string(&config).unwrap(), "nonsense =");
    }

    #[test]
    fn cancelled_dialog_adds_nothing() {
        let dir = tempfile::tempdir().unwrap();
        let config = dir.path().join("config.toml");
        assert!(picked(b"").is_empty());
        assert!(picked(b"\n").is_empty());
        assert_eq!(
            picked(b"/a b/c|d.png\n/e.jpg\n"),
            [PathBuf::from("/a b/c|d.png"), "/e.jpg".into()]
        );
        add_to_library(&config, &[]).unwrap();
        assert!(!config.exists());
    }

    #[test]
    fn a_photo_can_go_on_every_monitor_or_span_them() {
        let dir = tempfile::tempdir().unwrap();
        let config = dir.path().join("config.toml");
        let file = photo(dir.path());
        let other = dir.path().join("q.bmp");
        std::fs::write(&other, crate::tests::bmp_bytes()).unwrap();
        let fake = Fake::default();

        set_all(&fake, &config, &file, Fit::Fit).unwrap();
        let saved = load(&config).unwrap();
        assert_eq!(saved.monitor.len(), 2);
        assert!(
            saved
                .monitor
                .values()
                .all(|a| a.path == file && a.fit == Fit::Fit)
        );

        set_span(&fake, &config, &other, Fit::Fill).unwrap();
        assert_eq!(load(&config).unwrap().span.unwrap().path, other);
        assert_eq!(fake.applied.borrow().last().unwrap().len(), 1);

        // Setting one monitor ends the span; the others keep what they had.
        set(&fake, &config, "DP-0", &file, Fit::Center).unwrap();
        let saved = load(&config).unwrap();
        assert_eq!(saved.span, None);
        assert_eq!(saved.monitor["edid:2"].fit, Fit::Fit);

        set_span(&fake, &config, &other, Fit::Fill).unwrap();
        clear(&fake, &config, "HDMI-0").unwrap();
        let saved = load(&config).unwrap();
        assert_eq!(saved.span, None);
        assert_eq!(
            saved.monitor.len(),
            2,
            "clearing a span keeps per monitor photos"
        );
    }

    #[test]
    fn leaving_a_span_does_not_blacken_monitors_without_a_photo() {
        let dir = tempfile::tempdir().unwrap();
        let config = dir.path().join("config.toml");
        let file = photo(dir.path());
        let fake = Fake::default();
        set_span(&fake, &config, &file, Fit::Fill).unwrap();
        set(&fake, &config, "DP-0", &file, Fit::Center).unwrap();
        assert_eq!(load(&config).unwrap().monitor["edid:2"].fit, Fit::Fill);
    }

    fn clip(dir: &Path) -> PathBuf {
        let path = dir.join("clip.mp4");
        std::fs::write(&path, "frames").unwrap();
        path
    }

    #[test]
    fn a_video_starts_the_daemon_and_leaves_the_wallpaper_alone() {
        let dir = tempfile::tempdir().unwrap();
        let config = dir.path().join("config.toml");
        let fake = Fake::default();
        set(&fake, &config, "DP-0", &clip(dir.path()), Fit::Fill).unwrap();
        assert_eq!(load(&config).unwrap().monitor["edid:1"].kind, Kind::Video);
        assert_eq!(*fake.video.borrow(), [true]);
        assert!(fake.applied.borrow().is_empty());
        clear(&fake, &config, "DP-0").unwrap();
        assert_eq!(*fake.video.borrow(), [true, false]);
        assert!(fake.applied.borrow().is_empty());
    }

    #[test]
    fn replacing_the_last_video_tells_the_daemon() {
        let dir = tempfile::tempdir().unwrap();
        let config = dir.path().join("config.toml");
        let fake = Fake::default();
        set(&fake, &config, "DP-0", &clip(dir.path()), Fit::Fill).unwrap();
        set(&fake, &config, "DP-0", &photo(dir.path()), Fit::Fill).unwrap();
        assert_eq!(*fake.video.borrow(), [true, false]);
        assert_eq!(fake.applied.borrow().len(), 1);
    }

    #[test]
    fn a_video_cannot_span() {
        let dir = tempfile::tempdir().unwrap();
        let config = dir.path().join("config.toml");
        let fake = Fake::default();
        let error = set_span(&fake, &config, &clip(dir.path()), Fit::Fill).unwrap_err();
        assert!(error.contains("span"), "{error}");
        let empty = dir.path().join("empty.mp4");
        std::fs::write(&empty, "").unwrap();
        assert!(set(&fake, &config, "DP-0", &empty, Fit::Fill).is_err());
        assert!(!config.exists());
        assert!(fake.video.borrow().is_empty());
    }

    #[test]
    fn add_to_library_accepts_videos_and_refuses_empty_videos() {
        let dir = tempfile::tempdir().unwrap();
        let config = dir.path().join("config.toml");
        let vid = clip(dir.path());
        let empty = dir.path().join("empty.mp4");
        std::fs::write(&empty, "").unwrap();
        let error = add_to_library(&config, &[vid.clone(), empty]).unwrap_err();
        assert!(error.contains("empty.mp4"), "{error}");
        assert_eq!(load(&config).unwrap().library, [vid]);
    }

    #[test]
    fn replacing_video_via_set_all_or_span_stops_the_daemon() {
        let dir = tempfile::tempdir().unwrap();
        let config = dir.path().join("config.toml");
        let fake = Fake::default();
        set(&fake, &config, "DP-0", &clip(dir.path()), Fit::Fill).unwrap();
        set_all(&fake, &config, &photo(dir.path()), Fit::Fill).unwrap();
        assert_eq!(*fake.video.borrow(), [true, false]);

        set(&fake, &config, "DP-0", &clip(dir.path()), Fit::Fill).unwrap();
        set_span(&fake, &config, &photo(dir.path()), Fit::Fill).unwrap();
        assert_eq!(*fake.video.borrow(), [true, false, true, false]);
    }

    #[test]
    fn a_folder_gives_every_photo_and_video_in_it_and_below() {
        let dir = tempfile::tempdir().unwrap();
        let nested = dir.path().join("New");
        std::fs::create_dir(&nested).unwrap();
        for name in [
            "b.png",
            "a.JPG",
            "clip.mp4",
            "notes.txt",
            "New/c.webp",
            "New/d.MKV",
        ] {
            std::fs::write(dir.path().join(name), "x").unwrap();
        }
        #[cfg(unix)]
        std::os::unix::fs::symlink(dir.path(), nested.join("loop")).unwrap();
        assert_eq!(
            media_in(&[dir.path().to_path_buf()]).unwrap(),
            ["New/c.webp", "New/d.MKV", "a.JPG", "b.png", "clip.mp4"].map(|n| dir.path().join(n))
        );
        assert!(media_in(&[dir.path().join("gone")]).is_err());
    }

    #[test]
    fn set_performance_saves_and_notifies_daemon() {
        let dir = tempfile::tempdir().unwrap();
        let config = dir.path().join("config.toml");
        let fake = Fake::default();
        let perf = Performance {
            pause_when_covered: false,
            pause_on_lock: true,
            pause_on_battery: false,
            idle_pause_minutes: 15,
            teardown_grace_secs: 60,
            decode: static_space_core::config::DecodeMode::Discrete,
        };
        set_performance(&fake, &config, perf.clone()).unwrap();
        assert_eq!(load(&config).unwrap().performance, perf);
        assert_eq!(*fake.video.borrow(), [false]);
    }
}
