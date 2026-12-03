//! GNOME on X11: monitors through RandR, wallpaper through `gsettings`.

use std::ffi::OsString;
use std::fs;
use std::io::Write;
use std::os::unix::ffi::OsStringExt;
use std::os::unix::net::UnixStream;
use std::os::unix::process::CommandExt;
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::time::{SystemTime, UNIX_EPOCH};

use directories::BaseDirs;
use static_space_core::compose::{Failure, Slot, compose};
use static_space_core::config::Fit;
use static_space_core::ipc;
use static_space_core::monitor::{Monitor, Rect, assign_ids};
use x11rb::connection::Connection;
use x11rb::protocol::randr::ConnectionExt as _;
use x11rb::protocol::xproto::{AtomEnum, ConnectionExt as _};

use crate::{Current, Desktop, PlatformError, dirs, file_uri, socket_path};

pub struct Gnome;

impl Desktop for Gnome {
    fn current_wallpaper(&self) -> Option<Current> {
        const BACKGROUND: &str = "org.gnome.desktop.background";
        let dark = read_setting("org.gnome.desktop.interface", "color-scheme")
            .is_some_and(|s| s.contains("dark"));
        let key = if dark {
            "picture-uri-dark"
        } else {
            "picture-uri"
        };
        current(
            &read_setting(BACKGROUND, "picture-options")?,
            &read_setting(BACKGROUND, key)?,
        )
    }

    fn monitors(&self) -> Result<Vec<Monitor>, PlatformError> {
        read_monitors().map_err(|e| PlatformError::Monitors(e.to_string()))
    }

    fn set_photos(&self, slots: &[Slot]) -> Result<Vec<Failure>, PlatformError> {
        stitch(dirs()?.data_dir(), slots, gsettings)
    }

    fn sync_video(&self, wanted: bool) -> Result<(), PlatformError> {
        if self.send_video_command(ipc::RELOAD)? {
            return Ok(());
        }
        if !wanted {
            return Ok(());
        }
        let program = std::env::current_exe()?.with_file_name("static-spaced");
        let cache = dirs()?.cache_dir().to_path_buf();
        fs::create_dir_all(&cache)?;
        Command::new(&program)
            .stdin(Stdio::null())
            .stdout(Stdio::null())
            .stderr(fs::File::create(cache.join("daemon.log"))?)
            // Its own group, so closing the terminal leaves the wallpaper.
            .process_group(0)
            .spawn()
            .map_err(|e| {
                PlatformError::Desktop(format!("cannot start {}: {e}", program.display()))
            })?;
        Ok(())
    }

    fn send_video_command(&self, command: &str) -> Result<bool, PlatformError> {
        if let Ok(mut daemon) = UnixStream::connect(socket_path()?) {
            writeln!(daemon, "{command}")?;
            return Ok(true);
        }
        Ok(false)
    }

    fn run_at_login(&self) -> Result<(), PlatformError> {
        let base = BaseDirs::new().ok_or(PlatformError::NoHome)?;
        let dir = base.config_dir().join("autostart");
        fs::create_dir_all(&dir)?;
        let entry = autostart_entry(&std::env::current_exe()?);
        fs::write(dir.join("static-space.desktop"), entry)?;
        Ok(())
    }
}

/// Reads the values as `gsettings get` prints them.
fn current(options: &str, uri: &str) -> Option<Current> {
    let unquote = |s: &str| s.trim().trim_matches('\'').to_owned();
    let (fit, spanned) = match unquote(options).as_str() {
        "none" => return None,
        "scaled" => (Fit::Fit, false),
        "stretched" => (Fit::Stretch, false),
        // Tiled looks closest to centred in a small preview.
        "centered" | "wallpaper" => (Fit::Center, false),
        "spanned" => (Fit::Fill, true),
        _ => (Fit::Fill, false),
    };
    let escaped = unquote(uri);
    let path = unescape(escaped.strip_prefix("file://")?);
    Some(Current { path, fit, spanned })
}

fn unescape(text: &str) -> PathBuf {
    let mut bytes = Vec::with_capacity(text.len());
    let mut rest = text.as_bytes();
    while let Some((&first, tail)) = rest.split_first() {
        let hex = tail
            .get(..2)
            .filter(|_| first == b'%')
            .and_then(|h| std::str::from_utf8(h).ok())
            .and_then(|h| u8::from_str_radix(h, 16).ok());
        bytes.push(hex.unwrap_or(first));
        rest = &tail[if hex.is_some() { 2 } else { 0 }..];
    }
    OsString::from_vec(bytes).into()
}

fn read_setting(schema: &str, key: &str) -> Option<String> {
    let output = Command::new("gsettings")
        .args(["get", schema, key])
        .output()
        .ok()
        .filter(|o| o.status.success())?;
    String::from_utf8(output.stdout).ok()
}

fn read_monitors() -> Result<Vec<Monitor>, Box<dyn std::error::Error>> {
    let (conn, screen) = x11rb::connect(None)?;
    let root = conn.setup().roots[screen].root;
    conn.randr_query_version(1, 5)?.reply()?;
    let edid_atom = conn.intern_atom(false, b"EDID")?.reply()?.atom;
    let mut raw = Vec::new();
    let mut found = Vec::new();
    for info in conn.randr_get_monitors(root, true)?.reply()?.monitors {
        let name = conn.get_atom_name(info.name)?.reply()?.name;
        let connector = String::from_utf8_lossy(&name).into_owned();
        let edid = match info.outputs.first() {
            Some(&output) => Some(
                conn.randr_get_output_property(
                    output,
                    edid_atom,
                    AtomEnum::ANY,
                    0,
                    256,
                    false,
                    false,
                )?
                .reply()?
                .data,
            ),
            None => None,
        };
        let rect = Rect {
            x: info.x.into(),
            y: info.y.into(),
            w: info.width.into(),
            h: info.height.into(),
        };
        raw.push((connector, edid));
        found.push((rect, info.primary));
    }
    Ok(assign_ids(&raw)
        .into_iter()
        .zip(raw)
        .zip(found)
        .map(|((id, (connector, _)), (rect, primary))| Monitor {
            id,
            connector,
            rect,
            primary,
        })
        .collect())
}

fn gsettings(key: &str, value: &str) -> Result<(), PlatformError> {
    let status = Command::new("gsettings")
        .args(["set", "org.gnome.desktop.background", key, value])
        .status()?;
    if status.success() {
        Ok(())
    } else {
        Err(PlatformError::Desktop(format!(
            "gsettings set {key}: {status}"
        )))
    }
}

/// Writes the stitched image under `dir`, points the desktop at it, then drops older ones.
fn stitch(
    dir: &Path,
    slots: &[Slot],
    mut set: impl FnMut(&str, &str) -> Result<(), PlatformError>,
) -> Result<Vec<Failure>, PlatformError> {
    let (image, failures) = compose(slots)?;
    let photos = slots.iter().filter(|s| s.photo.is_some()).count();
    if photos > 0 && failures.len() == photos {
        return Ok(failures);
    }
    fs::create_dir_all(dir)?;
    let millis = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .unwrap_or_default()
        .as_millis();
    // A new name every time, because GNOME caches the image by URI.
    let name = format!("wallpaper-{millis}.png");
    let path = dir.join(&name);
    image
        .save(&path)
        .map_err(|e| PlatformError::Desktop(format!("cannot write {}: {e}", path.display())))?;
    let uri = file_uri(&path);
    set("picture-options", "spanned")?;
    set("picture-uri", &uri)?;
    set("picture-uri-dark", &uri)?;
    for entry in fs::read_dir(dir)? {
        let entry = entry?;
        let other = entry.file_name();
        let other = other.to_string_lossy();
        if other != name && other.starts_with("wallpaper-") && other.ends_with(".png") {
            fs::remove_file(entry.path())?;
        }
    }
    Ok(failures)
}

fn autostart_entry(exe: &Path) -> String {
    // Two layers of the desktop entry spec: quoted Exec argument, then string value.
    let mut quoted = String::new();
    for c in exe.to_string_lossy().chars() {
        match c {
            '"' | '`' | '$' => quoted.push_str("\\\\"),
            '\\' => quoted.push_str("\\\\\\"),
            '%' => quoted.push('%'),
            _ => {}
        }
        quoted.push(c);
    }
    format!("[Desktop Entry]\nType=Application\nName=Static-Space\nExec=\"{quoted}\" login\n")
}

#[cfg(test)]
mod tests {
    use super::*;

    fn slot(photo: &Path) -> Slot {
        Slot {
            rect: Rect {
                x: 0,
                y: 0,
                w: 8,
                h: 8,
            },
            photo: Some((photo.into(), Fit::Fill)),
        }
    }

    #[test]
    fn stitch_points_desktop_at_new_file_and_drops_old_ones() {
        let dir = tempfile::tempdir().unwrap();
        let photo = dir.path().join("photo.png");
        image::RgbImage::new(4, 4).save(&photo).unwrap();
        let data = dir.path().join("data");
        fs::create_dir(&data).unwrap();
        fs::write(data.join("wallpaper-1.png"), "old").unwrap();
        fs::write(data.join("keep.png"), "other").unwrap();
        let mut sets = Vec::new();
        let failures = stitch(&data, &[slot(&photo)], |k, v| {
            sets.push((k.to_owned(), v.to_owned()));
            Ok(())
        })
        .unwrap();
        assert!(failures.is_empty());
        let keys: Vec<_> = sets.iter().map(|(k, _)| k.as_str()).collect();
        assert_eq!(keys, ["picture-options", "picture-uri", "picture-uri-dark"]);
        assert_eq!(sets[0].1, "spanned");
        assert!(sets[1].1.contains("/wallpaper-"));
        assert_eq!(sets[1].1, sets[2].1);
        let mut names: Vec<_> = fs::read_dir(&data)
            .unwrap()
            .map(|e| e.unwrap().file_name().into_string().unwrap())
            .collect();
        names.sort();
        assert_eq!(names.len(), 2, "{names:?}");
        assert!(sets[1].1.ends_with(&names[1]) && names[0] == "keep.png");
    }

    #[test]
    fn stitch_leaves_desktop_untouched_when_every_photo_fails() {
        let dir = tempfile::tempdir().unwrap();
        let mut touched = false;
        let failures = stitch(dir.path(), &[slot(&dir.path().join("gone.png"))], |_, _| {
            touched = true;
            Ok(())
        })
        .unwrap();
        assert_eq!(failures.len(), 1);
        assert!(!touched);
        assert_eq!(fs::read_dir(dir.path()).unwrap().count(), 0);
    }

    #[test]
    fn autostart_entry_quotes_the_path() {
        let entry = autostart_entry(Path::new("/a b/$x%/static-space"));
        assert!(
            entry.contains("\nExec=\"/a b/\\\\$x%%/static-space\" login\n"),
            "{entry}"
        );
    }

    #[test]
    fn current_wallpaper_is_read_from_gsettings_output() {
        let got = current("'zoom'\n", "'file:///a%20b/%C3%A9.png'\n").unwrap();
        assert_eq!(got.path, Path::new("/a b/é.png"));
        assert_eq!((got.fit, got.spanned), (Fit::Fill, false));
        assert!(current("'spanned'", "'file:///a'").unwrap().spanned);
        for (name, fit) in [
            ("'scaled'", Fit::Fit),
            ("'stretched'", Fit::Stretch),
            ("'centered'", Fit::Center),
        ] {
            assert_eq!(current(name, "'file:///a'").unwrap().fit, fit);
        }
        assert_eq!(current("'none'", "'file:///a'"), None);
        assert_eq!(current("'zoom'", "''"), None);
        assert_eq!(current("'zoom'", "'https://x/y.png'"), None);
        assert_eq!(
            current("'zoom'", "'file:///bad%zz%2'").unwrap().path,
            Path::new("/bad%zz%2")
        );
    }
}
