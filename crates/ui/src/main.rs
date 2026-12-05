//! `static-space`: the settings window, or a command when given arguments.

// No console window behind the settings window; commands borrow the caller's console.
#![cfg_attr(windows, windows_subsystem = "windows")]

use std::io::Write;
use std::path::Path;
use std::process::ExitCode;
use std::time::{Duration, Instant};

use static_space_core::compose::{slots, video};
use static_space_core::config::{Config, Fit};
use static_space_platform::Desktop;

mod actions;
mod view;
mod window;

use actions::{clear, connected, load, set, set_all, set_span, show, text};

const USAGE: &str = "usage:
  static-space                 open the window
  static-space monitors
  static-space set <connector>|all|span <file> [--fit fill|fit|stretch|center]
  static-space clear <connector>
  static-space apply";

fn main() -> ExitCode {
    let args: Vec<String> = std::env::args().skip(1).collect();
    #[cfg(windows)]
    if !args.is_empty() {
        // SAFETY: no pointers; fails harmlessly when started without a console.
        let _ = unsafe {
            windows::Win32::System::Console::AttachConsole(
                windows::Win32::System::Console::ATTACH_PARENT_PROCESS,
            )
        };
    }
    if args.is_empty() {
        return report(window::open());
    }
    let result = static_space_platform::desktop()
        .and_then(|d| Ok((d, static_space_platform::config_path()?)))
        .map_err(|e| e.to_string())
        .and_then(|(desktop, config)| {
            run(&args, desktop.as_ref(), &config, &mut std::io::stdout())
        });
    report(result)
}

fn report(result: Result<(), String>) -> ExitCode {
    match result {
        Ok(()) => ExitCode::SUCCESS,
        Err(message) => {
            eprintln!("static-space: {message}");
            ExitCode::FAILURE
        }
    }
}

fn run(
    args: &[String],
    desktop: &dyn Desktop,
    config_path: &Path,
    out: &mut dyn Write,
) -> Result<(), String> {
    let args: Vec<&str> = args.iter().map(String::as_str).collect();
    match args[..] {
        ["monitors"] => monitors(desktop, config_path, out),
        ["set", target, file] => put(desktop, config_path, target, file, Fit::default()),
        ["set", target, file, "--fit", fit] => {
            put(desktop, config_path, target, file, parse_fit(fit)?)
        }
        ["clear", connector] => clear(desktop, config_path, connector),
        ["apply" | "login"] => {
            let config = load(config_path)?;
            if args[0] == "login" {
                wait_for_files(&config, Duration::from_secs(30));
            }
            let monitors = connected(desktop)?;
            // Never blacken a desktop that has nothing configured for it, e.g. at login.
            if slots(&config, &monitors).iter().all(|s| s.photo.is_none())
                && video(&config, &monitors).is_none()
            {
                return writeln!(out, "nothing to apply").map_err(text);
            }
            desktop.run_at_login().map_err(text)?;
            show(desktop, &config, &monitors, false)
        }
        _ => Err(USAGE.into()),
    }
}

/// At login a drive may not be mounted yet. Gives its files some time to appear.
fn wait_for_files(config: &Config, limit: Duration) {
    let started = Instant::now();
    let missing = || {
        let mut used = config.span.iter().chain(config.monitor.values());
        used.any(|a| !a.path.exists())
    };
    while missing() && started.elapsed() < limit {
        std::thread::sleep(Duration::from_secs(1));
    }
}

fn put(
    desktop: &dyn Desktop,
    config_path: &Path,
    target: &str,
    file: &str,
    fit: Fit,
) -> Result<(), String> {
    let file = Path::new(file);
    match target {
        "all" => set_all(desktop, config_path, file, fit),
        "span" => set_span(desktop, config_path, file, fit),
        connector => set(desktop, config_path, connector, file, fit),
    }
}

fn monitors(desktop: &dyn Desktop, config_path: &Path, out: &mut dyn Write) -> Result<(), String> {
    let config = load(config_path)?;
    for m in connected(desktop)? {
        let r = m.rect;
        let primary = if m.primary { "  primary" } else { "" };
        let photo = config
            .span
            .as_ref()
            .or_else(|| config.monitor.get(&m.id))
            .map(|a| format!("  {}", a.path.display()))
            .unwrap_or_default();
        writeln!(
            out,
            "{}  {}x{}+{}+{}{primary}  {}{photo}",
            m.connector, r.w, r.h, r.x, r.y, m.id
        )
        .map_err(text)?;
    }
    Ok(())
}

fn parse_fit(name: &str) -> Result<Fit, String> {
    match name {
        "fill" => Ok(Fit::Fill),
        "fit" => Ok(Fit::Fit),
        "stretch" => Ok(Fit::Stretch),
        "center" => Ok(Fit::Center),
        _ => Err(USAGE.into()),
    }
}

#[cfg(test)]
pub mod tests {
    use std::cell::{Cell, RefCell};
    use std::path::PathBuf;

    use static_space_core::compose::{Failure, Slot};
    use static_space_core::config::Config;
    use static_space_core::monitor::{Monitor, Rect};
    use static_space_platform::PlatformError;

    use super::*;

    /// Stands in for the real desktop so tests never change the wallpaper.
    #[derive(Default)]
    pub struct Fake {
        pub applied: RefCell<Vec<Vec<Slot>>>,
        login: Cell<bool>,
        pub video: RefCell<Vec<bool>>,
        fail: Option<PathBuf>,
    }

    impl Desktop for Fake {
        fn monitors(&self) -> Result<Vec<Monitor>, PlatformError> {
            let monitor = |id: &str, connector: &str, x: i32| Monitor {
                id: id.into(),
                connector: connector.into(),
                rect: Rect {
                    x,
                    y: 0,
                    w: 8,
                    h: 8,
                },
                primary: x == 0,
            };
            Ok(vec![
                monitor("edid:1", "DP-0", 0),
                monitor("edid:2", "HDMI-0", 8),
            ])
        }
        fn set_photos(&self, slots: &[Slot]) -> Result<Vec<Failure>, PlatformError> {
            self.applied.borrow_mut().push(slots.to_vec());
            Ok(self
                .fail
                .iter()
                .map(|path| Failure {
                    path: path.clone(),
                    reason: "broken".into(),
                })
                .collect())
        }
        fn sync_video(&self, wanted: bool) -> Result<(), PlatformError> {
            self.video.borrow_mut().push(wanted);
            Ok(())
        }
        fn run_at_login(&self) -> Result<(), PlatformError> {
            self.login.set(true);
            Ok(())
        }
    }

    fn call(fake: &Fake, config: &Path, args: &[&str]) -> Result<String, String> {
        let args: Vec<String> = args.iter().map(|a| a.to_string()).collect();
        let mut out = Vec::new();
        run(&args, fake, config, &mut out)?;
        Ok(String::from_utf8(out).unwrap())
    }

    /// A 1x1 24 bit BMP, so this crate needs no image library.
    pub fn bmp_bytes() -> Vec<u8> {
        let mut bmp =
            b"BM\x3a\0\0\0\0\0\0\0\x36\0\0\0\x28\0\0\0\x01\0\0\0\x01\0\0\0\x01\0\x18\0".to_vec();
        bmp.resize(58, 0);
        bmp
    }

    fn photo(dir: &Path) -> String {
        let path = dir.join("p.bmp");
        std::fs::write(&path, bmp_bytes()).unwrap();
        path.to_string_lossy().into_owned()
    }

    #[test]
    fn set_saves_applies_and_starts_at_login() {
        let dir = tempfile::tempdir().unwrap();
        let config = dir.path().join("config.toml");
        let file = photo(dir.path());
        let fake = Fake::default();
        call(&fake, &config, &["set", "DP-0", &file, "--fit", "center"]).unwrap();
        let saved = Config::load(&config).unwrap();
        assert_eq!(saved.monitor["edid:1"].fit, Fit::Center);
        assert_eq!(
            fake.applied.borrow()[0][0].photo.as_ref().unwrap().1,
            Fit::Center
        );
        assert!(fake.login.get());
        assert!(
            call(&fake, &config, &["monitors"])
                .unwrap()
                .contains("DP-0  8x8+0+0  primary")
        );
        let later = Fake::default();
        call(&later, &config, &["apply"]).unwrap();
        assert!(later.login.get(), "apply writes the login entry too");
        call(&fake, &config, &["clear", "DP-0"]).unwrap();
        assert!(Config::load(&config).unwrap().monitor.is_empty());
        assert_eq!(fake.applied.borrow()[1][0].photo, None);
    }

    #[test]
    fn set_all_and_span_are_commands() {
        let dir = tempfile::tempdir().unwrap();
        let config = dir.path().join("config.toml");
        let file = photo(dir.path());
        call(&Fake::default(), &config, &["set", "all", &file]).unwrap();
        assert_eq!(Config::load(&config).unwrap().monitor.len(), 2);
        call(
            &Fake::default(),
            &config,
            &["set", "span", &file, "--fit", "fit"],
        )
        .unwrap();
        assert_eq!(Config::load(&config).unwrap().span.unwrap().fit, Fit::Fit);
    }

    #[test]
    fn bad_requests_change_nothing() {
        let dir = tempfile::tempdir().unwrap();
        let config = dir.path().join("config.toml");
        let file = photo(dir.path());
        let corrupt = dir.path().join("bad.jpg");
        std::fs::write(&corrupt, "no").unwrap();
        let fake = Fake::default();
        for args in [
            &["set", "DP-9", &file][..],
            &["set", "DP-0", "/no/such.png"],
            &["set", "DP-0", corrupt.to_str().unwrap()],
            &["set", "DP-0", &file, "--fit", "huge"],
            &["set", "DP-0"],
            &["wat"],
            &["clear", "DP-0"],
        ] {
            assert!(call(&fake, &config, args).is_err(), "{args:?}");
        }
        assert!(!config.exists());
        assert!(fake.applied.borrow().is_empty());
    }

    #[test]
    fn invalid_config_is_never_overwritten() {
        let dir = tempfile::tempdir().unwrap();
        let config = dir.path().join("config.toml");
        let file = photo(dir.path());
        std::fs::write(&config, "nonsense =").unwrap();
        let fake = Fake::default();
        for args in [&["set", "DP-0", &file][..], &["clear", "DP-0"], &["apply"]] {
            assert!(call(&fake, &config, args).is_err());
        }
        assert_eq!(std::fs::read_to_string(&config).unwrap(), "nonsense =");
    }

    #[test]
    fn apply_without_a_connected_photo_leaves_desktop_alone() {
        let dir = tempfile::tempdir().unwrap();
        let config = dir.path().join("config.toml");
        let fake = Fake::default();
        call(&fake, &config, &["apply"]).unwrap();
        assert!(fake.applied.borrow().is_empty());
        assert!(!config.exists());
    }

    #[test]
    fn failed_photos_are_named() {
        let dir = tempfile::tempdir().unwrap();
        let config = dir.path().join("config.toml");
        let file = photo(dir.path());
        call(&Fake::default(), &config, &["set", "DP-0", &file]).unwrap();
        let fake = Fake {
            fail: Some("/lost.png".into()),
            ..Fake::default()
        };
        assert!(
            call(&fake, &config, &["apply"])
                .unwrap_err()
                .contains("/lost.png: broken")
        );
    }
}
