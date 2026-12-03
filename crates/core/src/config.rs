//! The TOML config file, the single source of truth.

use std::collections::BTreeMap;
use std::fs;
use std::io::{self, Write};
use std::path::{Path, PathBuf};

use serde::{Deserialize, Serialize};

pub const PHOTO_EXTENSIONS: [&str; 6] = ["jpg", "jpeg", "png", "webp", "bmp", "gif"];
pub const VIDEO_EXTENSIONS: [&str; 6] = ["mp4", "mkv", "webm", "mov", "m4v", "avi"];

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Kind {
    Photo,
    Video,
}

impl Kind {
    /// Recognised photo or video extension, ignoring case.
    pub fn from_extension(path: &Path) -> Option<Kind> {
        let ext = path.extension()?;
        if VIDEO_EXTENSIONS.iter().any(|v| ext.eq_ignore_ascii_case(v)) {
            Some(Kind::Video)
        } else if PHOTO_EXTENSIONS.iter().any(|p| ext.eq_ignore_ascii_case(p)) {
            Some(Kind::Photo)
        } else {
            None
        }
    }

    /// Judged by the extension; anything unknown is treated as a photo.
    pub fn of(path: &Path) -> Kind {
        match Self::from_extension(path) {
            Some(Kind::Video) => Kind::Video,
            _ => Kind::Photo,
        }
    }
}

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Fit {
    #[default]
    Fill,
    Fit,
    Stretch,
    Center,
}

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum DecodeMode {
    #[default]
    Auto,
    Integrated,
    Discrete,
    Software,
}

impl DecodeMode {
    pub const ALL: [DecodeMode; 4] = [
        DecodeMode::Auto,
        DecodeMode::Integrated,
        DecodeMode::Discrete,
        DecodeMode::Software,
    ];

    pub fn as_str(self) -> &'static str {
        match self {
            DecodeMode::Auto => "auto",
            DecodeMode::Integrated => "integrated",
            DecodeMode::Discrete => "discrete",
            DecodeMode::Software => "software",
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct Performance {
    /// Pause a monitor's video when a fullscreen or maximised window covers it.
    pub pause_when_covered: bool,
    /// Pause when the screen is locked or the session is inactive.
    pub pause_on_lock: bool,
    /// Pause while running on battery power.
    pub pause_on_battery: bool,
    /// Pause after this many minutes without input. `0` disables idle pause.
    pub idle_pause_minutes: u32,
    /// Stop the player after a video stays paused for this many seconds. `0` disables teardown.
    pub teardown_grace_secs: u32,
    /// Video decoding path preference.
    pub decode: DecodeMode,
}

impl Default for Performance {
    fn default() -> Self {
        Self {
            pause_when_covered: true,
            pause_on_lock: true,
            pause_on_battery: true,
            idle_pause_minutes: 5,
            teardown_grace_secs: 30,
            decode: DecodeMode::Auto,
        }
    }
}

impl Performance {
    pub fn is_default(&self) -> bool {
        *self == Self::default()
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Assignment {
    pub kind: Kind,
    pub path: PathBuf,
    #[serde(default)]
    pub fit: Fit,
}

#[derive(Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct Config {
    /// Photos and videos the person added in the window. Kept first: TOML wants values before tables.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub library: Vec<PathBuf>,
    /// Power and performance rules for video wallpapers.
    #[serde(default, skip_serializing_if = "Performance::is_default")]
    pub performance: Performance,
    /// One photo stretched over all monitors. Overrides `monitor` while set.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub span: Option<Assignment>,
    #[serde(default)]
    pub monitor: BTreeMap<String, Assignment>,
}

#[derive(Debug, thiserror::Error)]
pub enum ConfigError {
    #[error("cannot read {}: {source}", path.display())]
    Read { path: PathBuf, source: io::Error },
    #[error("invalid config {}: {source}", path.display())]
    Invalid {
        path: PathBuf,
        source: Box<toml::de::Error>,
    },
}

impl Config {
    /// A missing file gives the default config.
    pub fn load(path: &Path) -> Result<Config, ConfigError> {
        let text = match fs::read_to_string(path) {
            Ok(text) => text,
            Err(e) if e.kind() == io::ErrorKind::NotFound => return Ok(Config::default()),
            Err(source) => {
                return Err(ConfigError::Read {
                    path: path.into(),
                    source,
                });
            }
        };
        toml::from_str(&text).map_err(|source| ConfigError::Invalid {
            path: path.into(),
            source: Box::new(source),
        })
    }

    /// Writes a temporary file, then renames it over `path`.
    pub fn save(&self, path: &Path) -> io::Result<()> {
        let text = toml::to_string(self).map_err(io::Error::other)?;
        if let Some(dir) = path.parent() {
            fs::create_dir_all(dir)?;
        }
        let temp = path.with_extension("toml.tmp");
        let mut file = fs::File::create(&temp)?;
        file.write_all(text.as_bytes())?;
        file.sync_all()?;
        fs::rename(temp, path)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn kind_follows_the_extension() {
        assert_eq!(Kind::of(Path::new("/a/clip.MP4")), Kind::Video);
        assert_eq!(Kind::of(Path::new("/a/clip.webm")), Kind::Video);
        assert_eq!(Kind::of(Path::new("/a/photo.jpg")), Kind::Photo);
        assert_eq!(Kind::of(Path::new("/a/mp4")), Kind::Photo);
        assert_eq!(
            Kind::from_extension(Path::new("/a/clip.MKV")),
            Some(Kind::Video)
        );
        assert_eq!(
            Kind::from_extension(Path::new("/a/photo.WEBP")),
            Some(Kind::Photo)
        );
        assert_eq!(Kind::from_extension(Path::new("/a/notes.txt")), None);
        assert_eq!(Kind::from_extension(Path::new("/a/noext")), None);
    }

    #[test]
    fn config_round_trips() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("sub/config.toml");
        let mut config = Config {
            library: vec!["/p/a b.jpg".into()],
            span: Some(Assignment {
                kind: Kind::Photo,
                path: "/p/wide.jpg".into(),
                fit: Fit::Fill,
            }),
            ..Config::default()
        };
        config.monitor.insert(
            "edid:abc".into(),
            Assignment {
                kind: Kind::Photo,
                path: "/p/a b.jpg".into(),
                fit: Fit::Center,
            },
        );
        config.save(&path).unwrap();
        config.save(&path).unwrap();
        assert_eq!(Config::load(&path).unwrap(), config);
        assert_eq!(
            std::fs::read_dir(path.parent().unwrap()).unwrap().count(),
            1
        );
    }

    #[test]
    fn missing_config_is_default() {
        let dir = tempfile::tempdir().unwrap();
        let loaded = Config::load(&dir.path().join("none.toml")).unwrap();
        assert_eq!(loaded, Config::default());
    }

    #[test]
    fn invalid_config_is_an_error() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("config.toml");
        std::fs::write(&path, "monitor = 5").unwrap();
        let error = Config::load(&path).unwrap_err();
        assert!(error.to_string().contains("config.toml"));
        assert_eq!(std::fs::read_to_string(&path).unwrap(), "monitor = 5");
    }

    #[test]
    fn performance_round_trips_and_defaults_when_omitted() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("config.toml");
        let mut config = Config::default();
        config.performance.pause_on_battery = false;
        config.performance.idle_pause_minutes = 15;
        config.performance.teardown_grace_secs = 60;
        config.performance.decode = DecodeMode::Integrated;
        config.save(&path).unwrap();
        assert_eq!(Config::load(&path).unwrap(), config);

        // Omitting [performance] yields defaults.
        std::fs::write(&path, "library = []\n").unwrap();
        assert_eq!(
            Config::load(&path).unwrap().performance,
            Performance::default()
        );
    }
}
