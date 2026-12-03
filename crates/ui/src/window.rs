//! The settings window. One worker thread does everything slow, in order.

use std::cell::{Cell, RefCell};
use std::path::{Path, PathBuf};
use std::process::Command;
use std::rc::Rc;
use std::sync::mpsc::{Receiver, Sender, channel};
use std::thread;

use image::RgbImage;
use slint::{ComponentHandle, Image, Model, ModelRc, Rgb8Pixel, SharedPixelBuffer, VecModel, Weak};
use static_space_core::compose::{PREVIEW_SIDE, THUMB_SIDE, Thumb, thumbnail};
use static_space_core::config::{Config, Fit};
use static_space_core::layout::placement;
use static_space_platform::Desktop;

use crate::actions::{
    add_to_library, clear, connected, load, photos_in, picked, set, set_all, set_span, text,
};
use crate::view::{Screen, aspect, initial, screens};

slint::include_modules!();

type Shared<T> = Rc<RefCell<T>>;

const FITS: [Fit; 4] = [Fit::Fill, Fit::Fit, Fit::Stretch, Fit::Center];

enum Job {
    Refresh,
    Set(String, PathBuf, Fit),
    SetAll(PathBuf, Fit),
    Span(PathBuf, Fit),
    Remove(String),
    Add(Result<Vec<PathBuf>, String>),
    Quit,
}

/// Everything the window shows, in a form that can cross threads.
struct Snapshot {
    screens: Vec<(Screen, Option<Thumb>)>,
    library: Vec<(PathBuf, Option<RgbImage>)>,
    aspect: f32,
    initial: usize,
    error: String,
}

pub fn open() -> Result<(), String> {
    let desktop_path = static_space_platform::config_path().map_err(text)?;
    let cache = static_space_platform::cache_dir()
        .map_err(text)?
        .join("thumbnails");
    let app = App::new().map_err(text)?;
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
    // The photo behind each screen, in the same order.
    let paths: Shared<Vec<Option<(PathBuf, Fit)>>> = Rc::default();

    app.on_assign({
        let (send, library, weak) = (send.clone(), library.clone(), app.as_weak());
        move |index| {
            let Some(app) = weak.upgrade() else { return };
            let screen = app.get_screens().row_data(app.get_selected() as usize);
            let file = library.borrow().get(index as usize).cloned();
            if let (Some(screen), Some(file)) = (screen, file) {
                let fit = FITS[screen.fit as usize % FITS.len()];
                send(match app.get_target() {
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
            let photo = paths.borrow().get(index).cloned().flatten();
            if let (Some(screen), Some((file, old))) = (screen, photo) {
                let fit = FITS[fit as usize % FITS.len()];
                if fit != old {
                    send(if screen.spanned {
                        Job::Span(file, fit)
                    } else {
                        Job::Set(screen.connector.into(), file, fit)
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
                    Ok(found) if folders => photos_in(&found),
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

    // Snapshots arrive on the event loop thread, where the Rc state lives.
    let (results, outbox) = channel::<Snapshot>();
    app.on_snapshot_ready({
        let (weak, pending) = (app.as_weak(), pending.clone());
        move || {
            let Some(app) = weak.upgrade() else { return };
            while let Ok(snapshot) = outbox.try_recv() {
                pending.set(pending.get() - 1_i32.min(pending.get()));
                app.set_busy(pending.get() > i32::from(app.get_picking()));
                *library.borrow_mut() = snapshot.library.iter().map(|(p, _)| p.clone()).collect();
                *paths.borrow_mut() = snapshot
                    .screens
                    .iter()
                    .map(|(s, _)| s.photo.clone())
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

fn read(desktop: Option<&dyn Desktop>, config_path: &Path, cache: &Path) -> Snapshot {
    let mut error = String::new();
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
    Snapshot {
        screens: screens(&config, &monitors, system.as_ref())
            .into_iter()
            .map(|s| {
                let thumb = s
                    .backdrop
                    .as_ref()
                    .and_then(|b| thumbnail(&b.path, cache, PREVIEW_SIDE).ok());
                (s, thumb)
            })
            .collect(),
        library: config
            .library
            .iter()
            .map(|p| {
                (
                    p.clone(),
                    thumbnail(p, cache, THUMB_SIDE).ok().map(|t| t.image),
                )
            })
            .collect(),
        aspect: aspect(&monitors),
        initial: initial(&monitors),
        error,
    }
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
        .map(|(path, thumb)| Item {
            name: file_name(&path).into(),
            path: path.to_string_lossy().into_owned().into(),
            readable: thumb.is_some(),
            thumb: thumb.map(|t| picture(&t)).unwrap_or_default(),
        })
        .collect();
    app.set_aspect(snapshot.aspect);
    app.set_screens(refresh(app.get_screens(), screens));
    app.set_library(refresh(app.get_library(), library));
    app.set_error(snapshot.error.into());
    app.set_loaded(true);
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
    let fit = s.photo.as_ref().map_or(Fit::default(), |(_, fit)| *fit);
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
            .photo
            .as_ref()
            .map(|(p, _)| file_name(p))
            .unwrap_or_default()
            .into(),
        path: s
            .photo
            .as_ref()
            .map(|(p, _)| p.to_string_lossy().into_owned())
            .unwrap_or_default()
            .into(),
        fit: FITS.iter().position(|f| *f == fit).unwrap_or(0) as i32,
        has_photo: s.photo.is_some(),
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

fn choose(folders: bool) -> Result<Vec<PathBuf>, String> {
    let kind: &[&str] = if folders {
        &["--directory", "--title=Add folders"]
    } else {
        &[
            "--title=Add files",
            "--file-filter=Photos | *.jpg *.jpeg *.png *.webp *.bmp *.gif *.JPG *.JPEG *.PNG",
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

#[cfg(test)]
mod tests {
    use super::*;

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
}
