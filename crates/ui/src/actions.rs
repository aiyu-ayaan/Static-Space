//! Changes shared by the command line and the window.

use std::path::{Path, PathBuf};

use static_space_core::compose::{Slot, readable, slots};
use static_space_core::config::{Assignment, Config, Fit, Kind};
use static_space_core::monitor::Monitor;
use static_space_platform::Desktop;

/// Adds the readable files; the others are named in the error.
pub fn add_to_library(config_path: &Path, files: &[PathBuf]) -> Result<(), String> {
    if files.is_empty() {
        return Ok(());
    }
    let mut config = load(config_path)?;
    let mut refused = Vec::new();
    for file in files {
        let path = std::path::absolute(file).map_err(text)?;
        match readable(&path) {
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

pub fn set(
    desktop: &dyn Desktop,
    config_path: &Path,
    connector: &str,
    file: &Path,
    fit: Fit,
) -> Result<(), String> {
    let mut config = load(config_path)?;
    let monitors = connected(desktop)?;
    let id = find(&monitors, connector)?.id.clone();
    let path = std::path::absolute(file).map_err(text)?;
    readable(&path).map_err(|e| format!("{}: {e}", path.display()))?;
    let kind = Kind::Photo;
    config.monitor.insert(id, Assignment { kind, path, fit });
    save(&config, config_path)?;
    desktop.run_at_login().map_err(text)?;
    paint(desktop, &slots(&config, &monitors))
}

pub fn clear(desktop: &dyn Desktop, config_path: &Path, connector: &str) -> Result<(), String> {
    let mut config = load(config_path)?;
    let monitors = connected(desktop)?;
    let id = &find(&monitors, connector)?.id;
    if config.monitor.remove(id).is_none() {
        return Err(format!("nothing is set on {connector}"));
    }
    save(&config, config_path)?;
    paint(desktop, &slots(&config, &monitors))
}

pub fn paint(desktop: &dyn Desktop, slots: &[Slot]) -> Result<(), String> {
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
}
