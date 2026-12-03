//! `static-space`: the settings window, or a command when given arguments.

use std::io::Write;
use std::path::Path;
use std::process::ExitCode;

use static_space_core::compose::slots;
use static_space_core::config::Fit;
use static_space_platform::Desktop;

mod actions;
mod view;
mod window;

use actions::{clear, connected, load, paint, set, text};

const USAGE: &str = "usage:
  static-space                 open the window
  static-space monitors
  static-space set <connector> <file> [--fit fill|fit|stretch|center]
  static-space clear <connector>
  static-space apply";

fn main() -> ExitCode {
    let args: Vec<String> = std::env::args().skip(1).collect();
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
        ["set", connector, file] => set(
            desktop,
            config_path,
            connector,
            Path::new(file),
            Fit::default(),
        ),
        ["set", connector, file, "--fit", fit] => set(
            desktop,
            config_path,
            connector,
            Path::new(file),
            parse_fit(fit)?,
        ),
        ["clear", connector] => clear(desktop, config_path, connector),
        ["apply"] => {
            let config = load(config_path)?;
            let slots = slots(&config, &connected(desktop)?);
            // Never blacken a desktop that has nothing configured for it, e.g. at login.
            if slots.iter().all(|s| s.photo.is_none()) {
                return writeln!(out, "nothing to apply").map_err(text);
            }
            desktop.run_at_login().map_err(text)?;
            paint(desktop, &slots)
        }
        _ => Err(USAGE.into()),
    }
}

fn monitors(desktop: &dyn Desktop, config_path: &Path, out: &mut dyn Write) -> Result<(), String> {
    let config = load(config_path)?;
    for m in connected(desktop)? {
        let r = m.rect;
        let primary = if m.primary { "  primary" } else { "" };
        let photo = config
            .monitor
            .get(&m.id)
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
    struct Fake {
        applied: RefCell<Vec<Vec<Slot>>>,
        login: Cell<bool>,
        fail: Option<PathBuf>,
    }

    impl Desktop for Fake {
        fn monitors(&self) -> Result<Vec<Monitor>, PlatformError> {
            Ok(vec![Monitor {
                id: "edid:1".into(),
                connector: "DP-0".into(),
                rect: Rect {
                    x: 0,
                    y: 0,
                    w: 8,
                    h: 8,
                },
                primary: true,
            }])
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
