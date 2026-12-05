//! The settings window. One worker thread does everything slow, in order.

use std::cell::{Cell, RefCell};
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::rc::Rc;
use std::sync::mpsc::{Receiver, Sender, channel};
use std::thread;
use std::time::{Duration, SystemTime};

use image::RgbImage;
use slint::{
    ComponentHandle, Image, Model, ModelRc, Rgb8Pixel, Rgba8Pixel, SharedPixelBuffer, VecModel,
    Weak,
};
use static_space_core::compose::{
    PREVIEW_SIDE, THUMB_SIDE, Thumb, cache_key, import_thumbnail, load_cached_thumbnail, thumbnail,
    video,
};
use static_space_core::config::{Assignment, Config, DecodeMode, Fit, Kind, Performance};
use static_space_core::layout::placement;
use static_space_platform::Desktop;

#[cfg(unix)]
use crate::actions::picked;
use crate::actions::{
    add_to_library, clear, connected, load, media_in, set, set_all, set_manual_pause,
    set_performance, set_span, text, video_readable,
};
use crate::view::{Screen, aspect, initial, screens};

slint::include_modules!();

type Shared<T> = Rc<RefCell<T>>;

const FITS: [Fit; 4] = [Fit::Fill, Fit::Fit, Fit::Stretch, Fit::Center];
const IDLE_MINUTES: [u32; 4] = [0, 1, 5, 15];
const TEARDOWN_SECS: [u32; 4] = [0, 15, 30, 60];

enum Job {
    Refresh,
    Set(String, PathBuf, Fit),
    SetAll(PathBuf, Fit),
    Span(PathBuf, Fit),
    Remove(String),
    Add(Result<Vec<PathBuf>, String>),
    SetPerformance(Performance),
    ManualPause(bool),
    Quit,
}

struct LibraryEntry {
    path: PathBuf,
    kind: Kind,
    readable: bool,
    thumb: Option<RgbImage>,
}

/// Everything the window shows, in a form that can cross threads.
struct Snapshot {
    screens: Vec<(Screen, Option<Thumb>)>,
    library: Vec<LibraryEntry>,
    performance: Performance,
    has_video: bool,
    aspect: f32,
    initial: usize,
    error: String,
    /// When the config was last written, as read for this snapshot.
    stamp: Option<SystemTime>,
}

pub fn open() -> Result<(), String> {
    let desktop_path = static_space_platform::config_path().map_err(text)?;
    let cache = static_space_platform::cache_dir()
        .map_err(text)?
        .join("thumbnails");
    let app = App::new().map_err(text)?;
    // X11 WM_CLASS: lets GNOME match the window to static-space.desktop and its icon.
    slint::set_xdg_app_id("static-space").map_err(text)?;
    app.set_logo(logo());
    let (jobs, inbox) = channel();
    let pending = Rc::new(Cell::new(0));
    let send = {
        let (jobs, weak, pending) = (jobs.clone(), app.as_weak(), pending.clone());
        move |job| {
            pending.set(pending.get() + 1);
            if let Some(app) = weak.upgrade() {
                app.set_busy(true);
            }
            // The worker lives as long as the window.
            let _ = jobs.send(job);
        }
    };
    let library: Shared<Vec<PathBuf>> = Rc::default();
    // The wallpaper behind each screen, in the same order.
    let paths: Shared<Vec<Option<Assignment>>> = Rc::default();

    app.on_assign({
        let (send, library, weak) = (send.clone(), library.clone(), app.as_weak());
        move |index| {
            let Some(app) = weak.upgrade() else { return };
            let screen = app.get_screens().row_data(app.get_selected() as usize);
            let file = library.borrow().get(index as usize).cloned();
            if let (Some(screen), Some(file)) = (screen, file) {
                let target = app.get_target();
                if target == 2 && Kind::of(&file) == Kind::Video {
                    return;
                }
                let fit = FITS[screen.fit as usize % FITS.len()];
                send(match target {
                    1 => Job::SetAll(file, fit),
                    2 => Job::Span(file, fit),
                    _ => Job::Set(screen.connector.into(), file, fit),
                });
            }
        }
    });
    app.on_set_fit({
        let (send, paths, weak) = (send.clone(), paths.clone(), app.as_weak());
        move |fit| {
            let Some(app) = weak.upgrade() else { return };
            let index = app.get_selected() as usize;
            let screen = app.get_screens().row_data(index);
            let wallpaper = paths.borrow().get(index).cloned().flatten();
            if let (Some(screen), Some(wallpaper)) = (screen, wallpaper) {
                let fit = FITS[fit as usize % FITS.len()];
                if fit != wallpaper.fit {
                    send(if screen.spanned {
                        Job::Span(wallpaper.path, fit)
                    } else {
                        Job::Set(screen.connector.into(), wallpaper.path, fit)
                    });
                }
            }
        }
    });
    app.on_remove({
        let (send, weak) = (send.clone(), app.as_weak());
        move || {
            let Some(app) = weak.upgrade() else { return };
            if let Some(screen) = app.get_screens().row_data(app.get_selected() as usize) {
                send(Job::Remove(screen.connector.into()));
            }
        }
    });
    let pick = {
        let (jobs, weak, pending) = (jobs.clone(), app.as_weak(), pending.clone());
        move |folders: bool| {
            let Some(app) = weak.upgrade() else { return };
            app.set_picking(true);
            pending.set(pending.get() + 1);
            let (jobs, weak) = (jobs.clone(), weak.clone());
            // Its own thread: the dialog stays open as long as the person likes.
            thread::spawn(move || {
                let chosen = choose(folders);
                // A big folder takes a while: show that work has started.
                let _ = weak.upgrade_in_event_loop(|app| {
                    app.set_picking(false);
                    app.set_busy(true);
                });
                let files = match chosen {
                    Ok(found) if folders => media_in(&found),
                    other => other,
                };
                jobs.send(Job::Add(files))
            });
        }
    };
    app.on_add_files({
        let pick = pick.clone();
        move || pick(false)
    });
    app.on_add_folder(move || pick(true));
    app.on_update_performance({
        let (send, weak) = (send.clone(), app.as_weak());
        move |data| {
            if let Some(app) = weak.upgrade() {
                app.set_perf(data.clone());
            }
            send(Job::SetPerformance(performance_from_ui(&data)));
        }
    });
    app.on_toggle_pause_all({
        let (send, weak) = (send.clone(), app.as_weak());
        move || {
            let Some(app) = weak.upgrade() else { return };
            let next = !app.get_manual_paused();
            app.set_manual_paused(next);
            send(Job::ManualPause(next));
        }
    });

    // The config as last shown, to notice changes made elsewhere.
    let seen: Rc<Cell<Option<SystemTime>>> = Rc::default();
    let watch = slint::Timer::default();
    watch.start(slint::TimerMode::Repeated, Duration::from_secs(2), {
        let (send, seen, pending, path) = (
            send.clone(),
            seen.clone(),
            pending.clone(),
            desktop_path.clone(),
        );
        move || {
            let now = stamp(&path);
            if pending.get() == 0 && now != seen.get() {
                seen.set(now);
                send(Job::Refresh);
            }
        }
    });

    // Snapshots arrive on the event loop thread, where the Rc state lives.
    let (results, outbox) = channel::<Snapshot>();
    app.on_snapshot_ready({
        let (weak, pending) = (app.as_weak(), pending.clone());
        move || {
            let Some(app) = weak.upgrade() else { return };
            while let Ok(snapshot) = outbox.try_recv() {
                seen.set(snapshot.stamp);
                pending.set(pending.get() - 1_i32.min(pending.get()));
                app.set_busy(pending.get() > i32::from(app.get_picking()));
                *library.borrow_mut() = snapshot.library.iter().map(|e| e.path.clone()).collect();
                *paths.borrow_mut() = snapshot
                    .screens
                    .iter()
                    .map(|(s, _)| s.wallpaper.clone())
                    .collect();
                show(&app, snapshot);
            }
        }
    });

    let weak = app.as_weak();
    let worker = thread::spawn(move || work(&inbox, &results, &weak, &desktop_path, &cache));
    send(Job::Refresh);
    let result = app.run().map_err(text);
    // Let queued changes finish before the process exits.
    let _ = jobs.send(Job::Quit);
    let _ = worker.join();
    result
}

/// Gives decode buffers back to the system; glibc would otherwise keep them.
fn release_memory() {
    #[cfg(all(target_os = "linux", target_env = "gnu"))]
    {
        unsafe extern "C" {
            safe fn malloc_trim(pad: usize) -> i32;
        }
        malloc_trim(0);
    }
}

fn work(
    inbox: &Receiver<Job>,
    results: &Sender<Snapshot>,
    app: &Weak<App>,
    config_path: &Path,
    cache: &Path,
) {
    let desktop = static_space_platform::desktop().map_err(text);
    for job in inbox {
        let done = match (&desktop, job) {
            (_, Job::Quit) => break,
            (Err(e), _) => Err(e.clone()),
            (Ok(_), Job::Refresh) => Ok(()),
            (Ok(d), Job::Set(connector, file, fit)) => {
                set(d.as_ref(), config_path, &connector, &file, fit)
            }
            (Ok(d), Job::SetAll(file, fit)) => set_all(d.as_ref(), config_path, &file, fit),
            (Ok(d), Job::Span(file, fit)) => set_span(d.as_ref(), config_path, &file, fit),
            (Ok(d), Job::Remove(connector)) => clear(d.as_ref(), config_path, &connector),
            (Ok(_), Job::Add(files)) => files.and_then(|f| add_to_library(config_path, &f)),
            (Ok(d), Job::SetPerformance(perf)) => set_performance(d.as_ref(), config_path, perf),
            (Ok(d), Job::ManualPause(paused)) => set_manual_pause(d.as_ref(), paused).map(drop),
        };
        let desktop = desktop.as_ref().ok().map(|d| d.as_ref());
        let mut snapshot = read(desktop, config_path, cache);
        if let Err(e) = done {
            eprintln!("static-space: {e}");
            snapshot.error = e;
        }
        if results.send(snapshot).is_err() {
            break;
        }
        // Fails only once the window is gone.
        let _ = app.upgrade_in_event_loop(|app| app.invoke_snapshot_ready());
        release_memory();
    }
}

/// When `path` was last written; `None` while it does not exist.
fn stamp(path: &Path) -> Option<SystemTime> {
    std::fs::metadata(path).and_then(|m| m.modified()).ok()
}

fn read(desktop: Option<&dyn Desktop>, config_path: &Path, cache: &Path) -> Snapshot {
    let mut error = String::new();
    let config_stamp = stamp(config_path);
    let config = load(config_path).unwrap_or_else(|e| {
        error = e;
        Config::default()
    });
    let monitors = match desktop.map(connected) {
        Some(Ok(monitors)) => monitors,
        Some(Err(e)) => {
            error = e;
            Vec::new()
        }
        None => Vec::new(),
    };
    let system = desktop.and_then(Desktop::current_wallpaper);
    let has_video = video(&config, &monitors).is_some();
    let performance = config.performance.clone();
    Snapshot {
        stamp: config_stamp,
        screens: screens(&config, &monitors, system.as_ref())
            .into_iter()
            .map(|s| {
                let thumb = s
                    .backdrop
                    .as_ref()
                    .and_then(|b| media_thumbnail(&b.path, b.kind, cache, PREVIEW_SIDE));
                (s, thumb)
            })
            .collect(),
        library: config
            .library
            .iter()
            .map(|p| {
                let kind = Kind::of(p);
                match kind {
                    Kind::Photo => {
                        let thumb = thumbnail(p, cache, THUMB_SIDE).ok().map(|t| t.image);
                        LibraryEntry {
                            path: p.clone(),
                            kind,
                            readable: thumb.is_some(),
                            thumb,
                        }
                    }
                    Kind::Video => {
                        let readable = video_readable(p).is_ok();
                        let thumb = if readable {
                            video_thumbnail(p, cache, THUMB_SIDE).map(|t| t.image)
                        } else {
                            None
                        };
                        LibraryEntry {
                            path: p.clone(),
                            kind,
                            readable,
                            thumb,
                        }
                    }
                }
            })
            .collect(),
        performance,
        has_video,
        aspect: aspect(&monitors),
        initial: initial(&monitors),
        error,
    }
}

fn media_thumbnail(path: &Path, kind: Kind, cache: &Path, side: u32) -> Option<Thumb> {
    match kind {
        Kind::Photo => thumbnail(path, cache, side).ok(),
        Kind::Video => video_thumbnail(path, cache, side),
    }
}

/// Extracts one preview frame from a video and caches it beside photo thumbnails.
/// Returns `None` if no thumbnailer is installed or the clip cannot be decoded;
/// the UI still allows selecting the video with a lightweight placeholder.
fn video_thumbnail(path: &Path, cache: &Path, side: u32) -> Option<Thumb> {
    if let Some(cached) = load_cached_thumbnail(path, cache, side) {
        return Some(cached);
    }
    video_readable(path).ok()?;
    let key = cache_key(path, side).ok()?;
    let _ = std::fs::create_dir_all(cache);
    let temp = cache.join(format!("{key}.tmp.png"));
    let extracted = extract_video_frame(path, &temp, side);
    let thumb = if extracted {
        import_thumbnail(path, &temp, cache, side).ok()
    } else {
        None
    };
    let _ = std::fs::remove_file(&temp);
    thumb
}

/// A helper program that opens no console window on Windows.
fn quiet(command: &mut Command) -> &mut Command {
    #[cfg(windows)]
    std::os::windows::process::CommandExt::creation_flags(command, 0x0800_0000); // CREATE_NO_WINDOW
    command
}

fn extract_video_frame(video: &Path, out: &Path, side: u32) -> bool {
    let side_arg = side.to_string();
    if quiet(&mut Command::new("ffmpegthumbnailer"))
        .arg("-i")
        .arg(video)
        .arg("-o")
        .arg(out)
        .args(["-s", &side_arg, "-q", "8"])
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .status()
        .is_ok_and(|s| s.success())
        && out.is_file()
    {
        return true;
    }
    let scale = format!("scale={side}:{side}:force_original_aspect_ratio=decrease");
    quiet(&mut Command::new("ffmpeg"))
        .args(["-v", "error", "-nostdin", "-y", "-i"])
        .arg(video)
        .args(["-frames:v", "1", "-vf", &scale])
        .arg(out)
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .status()
        .is_ok_and(|s| s.success())
        && out.is_file()
}

fn show(app: &App, snapshot: Snapshot) {
    if !app.get_loaded() {
        app.set_selected(snapshot.initial as i32);
        if snapshot.screens.iter().any(|(s, _)| s.spanned) {
            app.set_target(2);
        }
    }
    let screens: Vec<ScreenData> = snapshot
        .screens
        .into_iter()
        .map(|(s, thumb)| screen_data(s, thumb))
        .collect();
    let library: Vec<Item> = snapshot
        .library
        .into_iter()
        .map(|entry| Item {
            name: file_name(&entry.path).into(),
            path: entry.path.to_string_lossy().into_owned().into(),
            is_video: entry.kind == Kind::Video,
            readable: entry.readable,
            has_thumb: entry.thumb.is_some(),
            thumb: entry.thumb.map(|t| picture(&t)).unwrap_or_default(),
        })
        .collect();
    app.set_aspect(snapshot.aspect);
    app.set_screens(refresh(app.get_screens(), screens));
    app.set_library(refresh(app.get_library(), library));
    app.set_perf(performance_to_ui(&snapshot.performance));
    app.set_has_video(snapshot.has_video);
    if !snapshot.has_video {
        app.set_manual_paused(false);
    }
    app.set_error(snapshot.error.into());
    app.set_loaded(true);
}

fn nearest_index(values: &[u32], value: u32) -> i32 {
    values
        .iter()
        .enumerate()
        .min_by_key(|(_, v)| v.abs_diff(value))
        .map_or(0, |(idx, _)| idx as i32)
}

fn performance_to_ui(perf: &Performance) -> PerformanceData {
    PerformanceData {
        pause_when_covered: perf.pause_when_covered,
        pause_on_lock: perf.pause_on_lock,
        pause_on_battery: perf.pause_on_battery,
        idle_choice: nearest_index(&IDLE_MINUTES, perf.idle_pause_minutes),
        teardown_choice: nearest_index(&TEARDOWN_SECS, perf.teardown_grace_secs),
        decode_choice: DecodeMode::ALL
            .iter()
            .position(|d| *d == perf.decode)
            .unwrap_or(0) as i32,
    }
}

fn performance_from_ui(data: &PerformanceData) -> Performance {
    Performance {
        pause_when_covered: data.pause_when_covered,
        pause_on_lock: data.pause_on_lock,
        pause_on_battery: data.pause_on_battery,
        idle_pause_minutes: IDLE_MINUTES[data.idle_choice as usize % IDLE_MINUTES.len()],
        teardown_grace_secs: TEARDOWN_SECS[data.teardown_choice as usize % TEARDOWN_SECS.len()],
        decode: DecodeMode::ALL[data.decode_choice as usize % DecodeMode::ALL.len()],
    }
}

/// Updates rows in place while their number holds. A new model would rebuild
/// every element and throw the keyboard focus back to the start.
fn refresh<T: Clone + 'static>(old: ModelRc<T>, rows: Vec<T>) -> ModelRc<T> {
    if old.row_count() != rows.len() {
        return ModelRc::new(VecModel::from(rows));
    }
    for (index, row) in rows.into_iter().enumerate() {
        old.set_row_data(index, row);
    }
    old
}

fn screen_data(s: Screen, thumb: Option<Thumb>) -> ScreenData {
    let fit = s.wallpaper.as_ref().map_or(Fit::default(), |w| w.fit);
    let mut data = ScreenData {
        connector: s.connector.into(),
        primary: s.primary,
        x: s.x,
        y: s.y,
        w: s.w,
        h: s.h,
        resolution: format!("{} × {}", s.size.0, s.size.1).into(),
        status: s.status.into(),
        file: s
            .wallpaper
            .as_ref()
            .map(|w| file_name(&w.path))
            .unwrap_or_default()
            .into(),
        path: s
            .wallpaper
            .as_ref()
            .map(|w| w.path.to_string_lossy().into_owned())
            .unwrap_or_default()
            .into(),
        fit: FITS.iter().position(|f| *f == fit).unwrap_or(0) as i32,
        has_wallpaper: s.wallpaper.is_some(),
        is_video: s.wallpaper.as_ref().is_some_and(|w| w.kind == Kind::Video),
        spanned: s.spanned,
        ..ScreenData::default()
    };
    if let (Some(thumb), Some(backdrop)) = (thumb, s.backdrop) {
        let area = backdrop.area;
        let p = placement(thumb.source, (area.w, area.h), backdrop.fit);
        data.has_preview = true;
        data.px = (p.x + i64::from(area.x)) as f32 / s.size.0.max(1) as f32;
        data.py = (p.y + i64::from(area.y)) as f32 / s.size.1.max(1) as f32;
        data.pw = p.w as f32 / s.size.0.max(1) as f32;
        data.ph = p.h as f32 / s.size.1.max(1) as f32;
        data.preview = picture(&thumb.image);
    }
    data
}

fn picture(image: &RgbImage) -> Image {
    let buffer = SharedPixelBuffer::<Rgb8Pixel>::clone_from_slice(
        image.as_raw(),
        image.width(),
        image.height(),
    );
    Image::from_rgb8(buffer)
}

fn file_name(path: &Path) -> String {
    path.file_name()
        .unwrap_or(path.as_os_str())
        .to_string_lossy()
        .into_owned()
}

#[cfg(windows)]
fn choose(folders: bool) -> Result<Vec<PathBuf>, String> {
    use windows::Win32::Foundation::ERROR_CANCELLED;
    use windows::Win32::System::Com::{
        CLSCTX_INPROC_SERVER, COINIT_APARTMENTTHREADED, CoCreateInstance, CoInitializeEx,
        CoTaskMemFree,
    };
    use windows::Win32::UI::Shell::Common::COMDLG_FILTERSPEC;
    use windows::Win32::UI::Shell::{
        FOS_ALLOWMULTISELECT, FOS_FORCEFILESYSTEM, FOS_PICKFOLDERS, FileOpenDialog,
        IFileOpenDialog, SIGDN_FILESYSPATH,
    };
    use windows::core::{HRESULT, w};

    let text = |e: windows::core::Error| format!("the file dialog failed: {e}");
    // SAFETY: COM calls on this thread's own objects; strings COM returns are freed once read.
    unsafe {
        let _ = CoInitializeEx(None, COINIT_APARTMENTTHREADED);
        let dialog: IFileOpenDialog =
            CoCreateInstance(&FileOpenDialog, None, CLSCTX_INPROC_SERVER).map_err(text)?;
        let mut options =
            dialog.GetOptions().map_err(text)? | FOS_ALLOWMULTISELECT | FOS_FORCEFILESYSTEM;
        if folders {
            options |= FOS_PICKFOLDERS;
            dialog.SetTitle(w!("Add folders")).map_err(text)?;
        } else {
            dialog.SetTitle(w!("Add files")).map_err(text)?;
            dialog
                .SetFileTypes(&[
                    COMDLG_FILTERSPEC {
                        pszName: w!("Photos & videos"),
                        pszSpec: w!("*.jpg;*.jpeg;*.png;*.webp;*.bmp;*.gif;*.mp4;*.mkv;*.webm;*.mov;*.m4v;*.avi"),
                    },
                    COMDLG_FILTERSPEC {
                        pszName: w!("Photos"),
                        pszSpec: w!("*.jpg;*.jpeg;*.png;*.webp;*.bmp;*.gif"),
                    },
                    COMDLG_FILTERSPEC {
                        pszName: w!("Videos"),
                        pszSpec: w!("*.mp4;*.mkv;*.webm;*.mov;*.m4v;*.avi"),
                    },
                ])
                .map_err(text)?;
        }
        dialog.SetOptions(options).map_err(text)?;
        match dialog.Show(None) {
            Err(e) if e.code() == HRESULT::from_win32(ERROR_CANCELLED.0) => return Ok(Vec::new()),
            other => other.map_err(text)?,
        }
        let items = dialog.GetResults().map_err(text)?;
        let mut chosen = Vec::new();
        for i in 0..items.GetCount().map_err(text)? {
            let name = items
                .GetItemAt(i)
                .and_then(|item| item.GetDisplayName(SIGDN_FILESYSPATH))
                .map_err(text)?;
            chosen.push(PathBuf::from(name.to_string().unwrap_or_default()));
            CoTaskMemFree(Some(name.0 as _));
        }
        Ok(chosen)
    }
}

#[cfg(unix)]
fn choose(folders: bool) -> Result<Vec<PathBuf>, String> {
    let kind: &[&str] = if folders {
        &["--directory", "--title=Add folders"]
    } else {
        &[
            "--title=Add files",
            "--file-filter=Photos & videos | *.jpg *.jpeg *.png *.webp *.bmp *.gif *.JPG *.JPEG *.PNG *.WEBP *.BMP *.GIF *.mp4 *.mkv *.webm *.mov *.m4v *.avi *.MP4 *.MKV *.WEBM *.MOV *.M4V *.AVI",
            "--file-filter=Photos | *.jpg *.jpeg *.png *.webp *.bmp *.gif *.JPG *.JPEG *.PNG *.WEBP *.BMP *.GIF",
            "--file-filter=Videos | *.mp4 *.mkv *.webm *.mov *.m4v *.avi *.MP4 *.MKV *.WEBM *.MOV *.M4V *.AVI",
        ]
    };
    let output = Command::new("zenity")
        .args(["--file-selection", "--multiple", "--separator=\n"])
        .args(kind)
        .output()
        .map_err(|e| format!("cannot open the file dialog (zenity): {e}"))?;
    match output.status.code() {
        // 1 is cancel; zenity then prints nothing.
        Some(0 | 1) => Ok(picked(&output.stdout)),
        _ => Err(format!("the file dialog failed: {}", output.status)),
    }
}

/// The app icon, for the window and the sidebar.
fn logo() -> Image {
    let png = include_bytes!("../../../assets/brand/icons/static-space-128.png");
    let rgba = image::load_from_memory_with_format(png, image::ImageFormat::Png)
        .expect("the bundled icon is a valid PNG")
        .into_rgba8();
    let buffer = SharedPixelBuffer::<Rgba8Pixel>::clone_from_slice(
        rgba.as_raw(),
        rgba.width(),
        rgba.height(),
    );
    Image::from_rgba8(buffer)
}

#[cfg(test)]
mod tests {
    use static_space_core::monitor::Rect;

    use super::*;
    use crate::view::Backdrop;

    #[test]
    fn stamp_changes_when_the_config_is_written() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("config.toml");
        assert_eq!(stamp(&path), None);
        std::fs::write(&path, "a").unwrap();
        let first = stamp(&path).unwrap();
        let later = first + Duration::from_secs(5);
        std::fs::File::options()
            .write(true)
            .open(&path)
            .unwrap()
            .set_modified(later)
            .unwrap();
        assert_eq!(stamp(&path), Some(later));
    }

    #[test]
    fn refresh_keeps_the_model_while_the_row_count_holds() {
        let first = refresh(ModelRc::default(), vec![1, 2]);
        let same = refresh(first.clone(), vec![3, 4]);
        assert!(same == first);
        assert_eq!(same.iter().collect::<Vec<_>>(), [3, 4]);
        let grown = refresh(first.clone(), vec![5, 6, 7]);
        assert!(grown != first);
        assert_eq!(grown.row_count(), 3);
    }

    #[test]
    fn screen_data_exposes_video_assignment_and_preview() {
        let path = PathBuf::from("/clips/ocean.mp4");
        let screen = Screen {
            connector: "DP-0".into(),
            primary: true,
            x: 0.0,
            y: 0.0,
            w: 1.0,
            h: 1.0,
            size: (1920, 1080),
            wallpaper: Some(Assignment {
                kind: Kind::Video,
                path: path.clone(),
                fit: Fit::Stretch,
            }),
            status: "Video".into(),
            spanned: false,
            backdrop: Some(Backdrop {
                kind: Kind::Video,
                path: path.clone(),
                fit: Fit::Stretch,
                area: Rect {
                    x: 0,
                    y: 0,
                    w: 1920,
                    h: 1080,
                },
            }),
        };
        let without_thumb = screen_data(screen.clone(), None);
        assert!(without_thumb.has_wallpaper);
        assert!(without_thumb.is_video);
        assert!(!without_thumb.has_preview);
        assert_eq!(without_thumb.file.as_str(), "ocean.mp4");
        assert_eq!(without_thumb.path.as_str(), "/clips/ocean.mp4");
        assert_eq!(without_thumb.fit, 2);

        let thumb = Thumb {
            image: RgbImage::new(16, 9),
            source: (16, 9),
        };
        let with_thumb = screen_data(screen, Some(thumb));
        assert!(with_thumb.has_preview);
        assert!(with_thumb.is_video);
        assert_eq!((with_thumb.pw, with_thumb.ph), (1.0, 1.0));
    }

    #[test]
    fn video_thumbnail_cleans_up_temp_file_on_unreadable_stub() {
        let dir = tempfile::tempdir().unwrap();
        let fake_video = dir.path().join("stub.mp4");
        let cache = dir.path().join("cache");
        std::fs::write(&fake_video, "not real video bytes").unwrap();
        assert!(video_thumbnail(&fake_video, &cache, THUMB_SIDE).is_none());
        let leftovers: Vec<_> = std::fs::read_dir(&cache)
            .unwrap()
            .map(|e| e.unwrap().path())
            .collect();
        assert!(leftovers.is_empty(), "leftovers: {leftovers:?}");
    }

    #[test]
    fn performance_ui_conversion_round_trips() {
        let perf = Performance {
            pause_when_covered: false,
            pause_on_lock: true,
            pause_on_battery: false,
            idle_pause_minutes: 15,
            teardown_grace_secs: 60,
            decode: DecodeMode::Integrated,
        };
        let ui = performance_to_ui(&perf);
        assert_eq!(ui.idle_choice, 3);
        assert_eq!(ui.teardown_choice, 3);
        assert_eq!(ui.decode_choice, 1);
        assert_eq!(performance_from_ui(&ui), perf);
    }
}
