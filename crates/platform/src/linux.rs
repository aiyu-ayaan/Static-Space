//! GNOME on X11: monitors through RandR, wallpaper through `gsettings`.

use std::fs;
use std::path::Path;
use std::process::Command;
use std::time::{SystemTime, UNIX_EPOCH};

use directories::BaseDirs;
use static_space_core::compose::{Failure, Slot, compose};
use static_space_core::monitor::{Monitor, Rect, assign_ids};
use x11rb::connection::Connection;
use x11rb::protocol::randr::ConnectionExt as _;
use x11rb::protocol::xproto::{AtomEnum, ConnectionExt as _};

use crate::{Desktop, PlatformError, dirs, file_uri};

pub struct Gnome;

impl Desktop for Gnome {
    fn monitors(&self) -> Result<Vec<Monitor>, PlatformError> {
        read_monitors().map_err(|e| PlatformError::Monitors(e.to_string()))
    }

    fn set_photos(&self, slots: &[Slot]) -> Result<Vec<Failure>, PlatformError> {
        stitch(dirs()?.data_dir(), slots, gsettings)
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
    format!("[Desktop Entry]\nType=Application\nName=Static-Space\nExec=\"{quoted}\" apply\n")
}

#[cfg(test)]
mod tests {
    use static_space_core::config::Fit;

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
            entry.contains("\nExec=\"/a b/\\\\$x%%/static-space\" apply\n"),
            "{entry}"
        );
    }
}
