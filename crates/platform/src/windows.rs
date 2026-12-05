//! Windows 10 and 11: monitors and per-monitor photos through `IDesktopWallpaper`,
//! login through the `Run` key, and the video daemon through a named pipe.

use std::collections::BTreeSet;
use std::fs;
use std::io::Write;
use std::os::windows::process::CommandExt;
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::time::{SystemTime, UNIX_EPOCH};

use static_space_core::compose::{Failure, Slot, compose};
use static_space_core::config::Fit;
use static_space_core::ipc;
use static_space_core::layout::bounding_box;
use static_space_core::monitor::{Monitor, Rect, assign_ids};
use windows::Win32::System::Com::{
    CLSCTX_ALL, COINIT_APARTMENTTHREADED, CoCreateInstance, CoInitializeEx, CoTaskMemFree,
};
use windows::Win32::System::Registry::{HKEY_CURRENT_USER, REG_SZ, RegSetKeyValueW};
use windows::Win32::UI::HiDpi::{
    DPI_AWARENESS_CONTEXT_PER_MONITOR_AWARE_V2, SetProcessDpiAwarenessContext,
};
use windows::Win32::UI::Shell::{
    DESKTOP_WALLPAPER_POSITION, DWPOS_CENTER, DWPOS_FILL, DWPOS_FIT, DWPOS_SPAN, DWPOS_STRETCH,
    DWPOS_TILE, DesktopWallpaper, IDesktopWallpaper,
};
use windows::core::{HSTRING, PCWSTR, PWSTR};

use crate::{Current, Desktop, PlatformError, dirs, socket_path, window_covers_monitor};

/// Starts a program with no console window and outside the caller's console group.
pub const DETACHED: u32 = 0x0800_0000 | 0x0000_0200; // CREATE_NO_WINDOW | CREATE_NEW_PROCESS_GROUP

pub struct Windows;

pub fn desktop() -> Result<Box<dyn Desktop>, PlatformError> {
    dpi_aware();
    Ok(Box::new(Windows))
}

/// Physical pixels everywhere, so rects match at 150% scaling. Fails harmlessly when
/// the process already chose (Slint's window does).
pub fn dpi_aware() {
    // SAFETY: a process-wide flag with no pointers.
    let _ = unsafe { SetProcessDpiAwarenessContext(DPI_AWARENESS_CONTEXT_PER_MONITOR_AWARE_V2) };
}

fn error(what: &str, e: windows::core::Error) -> PlatformError {
    PlatformError::Desktop(format!("{what}: {e}"))
}

fn wallpaper_api() -> Result<IDesktopWallpaper, PlatformError> {
    // SAFETY: COM is started for this thread (a second call only reports it already is),
    // then the documented class is created.
    unsafe {
        let _ = CoInitializeEx(None, COINIT_APARTMENTTHREADED);
        CoCreateInstance(&DesktopWallpaper, None, CLSCTX_ALL)
            .map_err(|e| error("IDesktopWallpaper", e))
    }
}

/// Takes a string COM allocated.
fn owned(text: PWSTR) -> String {
    // SAFETY: COM returned a terminated string, freed once read.
    unsafe {
        let value = text.to_string().unwrap_or_default();
        CoTaskMemFree(Some(text.0 as _));
        value
    }
}

/// Every attached monitor, with its device path.
fn attached(api: &IDesktopWallpaper) -> Result<Vec<(String, Rect)>, PlatformError> {
    let mut found = Vec::new();
    // SAFETY: plain COM calls on a live object.
    unsafe {
        let count = api
            .GetMonitorDevicePathCount()
            .map_err(|e| error("monitors", e))?;
        for i in 0..count {
            let path = owned(
                api.GetMonitorDevicePathAt(i)
                    .map_err(|e| error("monitors", e))?,
            );
            // Detached monitors are listed too, but have no rectangle.
            let Ok(r) = api.GetMonitorRECT(&HSTRING::from(path.as_str())) else {
                continue;
            };
            let (w, h) = (r.right - r.left, r.bottom - r.top);
            if w > 0 && h > 0 {
                found.push((
                    path,
                    Rect {
                        x: r.left,
                        y: r.top,
                        w: w as u32,
                        h: h as u32,
                    },
                ));
            }
        }
    }
    Ok(found)
}

impl Desktop for Windows {
    fn current_wallpaper(&self) -> Option<Current> {
        let api = wallpaper_api().ok()?;
        // SAFETY: plain COM calls; a null monitor asks for the one shared by all.
        let (path, position) = unsafe {
            let path = owned(api.GetWallpaper(PCWSTR::null()).ok()?);
            (path, api.GetPosition().ok()?)
        };
        let (fit, spanned) = position_fit(position)?;
        (!path.is_empty()).then(|| Current {
            path: path.into(),
            fit,
            spanned,
        })
    }

    fn monitors(&self) -> Result<Vec<Monitor>, PlatformError> {
        let found = attached(&wallpaper_api()?)?;
        // shortcut: the device path stands in for the EDID; it already names the model and
        // the port, so twins differ. Read the EDID from the registry if paths prove unstable.
        let raw: Vec<(String, Option<Vec<u8>>)> = found
            .iter()
            .enumerate()
            .map(|(i, (path, _))| (format!("DISPLAY{}", i + 1), Some(path.as_bytes().to_vec())))
            .collect();
        Ok(assign_ids(&raw)
            .into_iter()
            .zip(raw)
            .zip(found)
            .map(|((id, (connector, _)), (_, rect))| Monitor {
                id,
                connector,
                rect,
                primary: rect.x == 0 && rect.y == 0,
            })
            .collect())
    }

    fn set_photos(&self, slots: &[Slot]) -> Result<Vec<Failure>, PlatformError> {
        let (image, failures) = compose(slots)?;
        let photos = slots.iter().filter(|s| s.photo.is_some()).count();
        if photos > 0 && failures.len() == photos {
            return Ok(failures);
        }
        let rects: Vec<Rect> = slots.iter().map(|s| s.rect).collect();
        let Some(all) = bounding_box(&rects) else {
            return Ok(failures);
        };
        let api = wallpaper_api()?;
        let dir = dirs()?.data_dir().to_path_buf();
        fs::create_dir_all(&dir)?;
        let millis = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .unwrap_or_default()
            .as_millis();
        let mut keep = BTreeSet::new();
        for (index, (device, rect)) in attached(&api)?.into_iter().enumerate() {
            let device = HSTRING::from(device.as_str());
            let shown = slots
                .iter()
                .any(|s| s.photo.is_some() && window_covers_monitor(s.rect, rect));
            if !shown {
                // Left alone: keep the file it shows.
                // SAFETY: a plain COM call.
                if let Ok(path) = unsafe { api.GetWallpaper(&device) } {
                    keep.insert(PathBuf::from(owned(path)));
                }
                continue;
            }
            let Some((x, y)) = crop_origin(all, rect) else {
                continue;
            };
            let part = image::imageops::crop_imm(&image, x, y, rect.w, rect.h).to_image();
            // A new name every time, so Windows does not show a cached copy.
            let path = dir.join(format!("wallpaper-{index}-{millis}.png"));
            part.save(&path).map_err(|e| {
                PlatformError::Desktop(format!("cannot write {}: {e}", path.display()))
            })?;
            // SAFETY: plain COM calls with terminated strings.
            unsafe {
                api.SetWallpaper(&device, &HSTRING::from(path.as_os_str()))
                    .map_err(|e| error("SetWallpaper", e))?;
            }
            keep.insert(path);
        }
        // Each image is exactly its monitor's size, so fill shows it pixel for pixel.
        // SAFETY: a plain COM call.
        unsafe { api.SetPosition(DWPOS_FILL) }.map_err(|e| error("SetPosition", e))?;
        for entry in fs::read_dir(&dir)?.flatten() {
            let name = entry.file_name();
            let name = name.to_string_lossy();
            if name.starts_with("wallpaper-")
                && name.ends_with(".png")
                && !keep.contains(&entry.path())
            {
                let _ = fs::remove_file(entry.path());
            }
        }
        Ok(failures)
    }

    fn run_at_login(&self) -> Result<(), PlatformError> {
        let command = login_command(&std::env::current_exe()?);
        let data: Vec<u16> = command.encode_utf16().chain([0]).collect();
        // SAFETY: a terminated UTF-16 string and its size in bytes.
        let status = unsafe {
            RegSetKeyValueW(
                HKEY_CURRENT_USER,
                &HSTRING::from(r"Software\Microsoft\Windows\CurrentVersion\Run"),
                &HSTRING::from("Static-Space"),
                REG_SZ.0,
                Some(data.as_ptr().cast()),
                (data.len() * 2) as u32,
            )
        };
        if status.is_ok() {
            Ok(())
        } else {
            Err(PlatformError::Desktop(format!("Run key: {status:?}")))
        }
    }

    fn sync_video(&self, wanted: bool) -> Result<(), PlatformError> {
        if self.send_video_command(ipc::RELOAD)? || !wanted {
            return Ok(());
        }
        let program = sibling("static-spaced")?;
        let cache = dirs()?.cache_dir().to_path_buf();
        fs::create_dir_all(&cache)?;
        Command::new(&program)
            .stdin(Stdio::null())
            .stdout(Stdio::null())
            .stderr(fs::File::create(cache.join("daemon.log"))?)
            .creation_flags(DETACHED)
            .spawn()
            .map_err(|e| {
                PlatformError::Desktop(format!("cannot start {}: {e}", program.display()))
            })?;
        Ok(())
    }

    fn send_video_command(&self, command: &str) -> Result<bool, PlatformError> {
        // A pipe opens like a file; it fails when no daemon listens.
        match fs::OpenOptions::new().write(true).open(socket_path()?) {
            Ok(mut daemon) => {
                writeln!(daemon, "{command}")?;
                Ok(true)
            }
            Err(_) => Ok(false),
        }
    }
}

/// Another program of this install, next to the running one.
pub fn sibling(name: &str) -> Result<PathBuf, PlatformError> {
    Ok(std::env::current_exe()?.with_file_name(format!("{name}.exe")))
}

/// What the `Run` key starts at login.
fn login_command(exe: &Path) -> String {
    format!("\"{}\" login", exe.display())
}

/// Where `monitor` starts inside an image covering `all`.
fn crop_origin(all: Rect, monitor: Rect) -> Option<(u32, u32)> {
    let x = u32::try_from(i64::from(monitor.x) - i64::from(all.x)).ok()?;
    let y = u32::try_from(i64::from(monitor.y) - i64::from(all.y)).ok()?;
    (u64::from(x) + u64::from(monitor.w) <= u64::from(all.w)
        && u64::from(y) + u64::from(monitor.h) <= u64::from(all.h))
    .then_some((x, y))
}

fn position_fit(position: DESKTOP_WALLPAPER_POSITION) -> Option<(Fit, bool)> {
    Some(match position {
        DWPOS_FIT => (Fit::Fit, false),
        DWPOS_STRETCH => (Fit::Stretch, false),
        // Tiled looks closest to centred in a small preview.
        DWPOS_CENTER | DWPOS_TILE => (Fit::Center, false),
        DWPOS_SPAN => (Fit::Fill, true),
        DWPOS_FILL => (Fit::Fill, false),
        _ => return None,
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    fn rect(x: i32, y: i32, w: u32, h: u32) -> Rect {
        Rect { x, y, w, h }
    }

    #[test]
    fn crop_origin_handles_negative_coordinates() {
        let all = rect(-1920, -200, 4480, 1440);
        assert_eq!(crop_origin(all, rect(-1920, 0, 1920, 1080)), Some((0, 200)));
        assert_eq!(crop_origin(all, rect(0, -200, 2560, 1440)), Some((1920, 0)));
        assert_eq!(crop_origin(all, rect(2600, 0, 1920, 1080)), None);
    }

    #[test]
    fn login_command_quotes_the_path() {
        assert_eq!(
            login_command(Path::new(r"C:\Program Files\S\static-space.exe")),
            r#""C:\Program Files\S\static-space.exe" login"#
        );
    }

    #[test]
    fn positions_map_to_fits() {
        assert_eq!(position_fit(DWPOS_SPAN), Some((Fit::Fill, true)));
        assert_eq!(position_fit(DWPOS_FIT), Some((Fit::Fit, false)));
        assert_eq!(position_fit(DWPOS_TILE), Some((Fit::Center, false)));
    }
}
