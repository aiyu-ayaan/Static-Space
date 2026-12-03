//! What the window shows, built without any toolkit so it can be tested.

use std::path::PathBuf;

use static_space_core::config::{Assignment, Config, Fit, Kind};
use static_space_core::layout::bounding_box;
use static_space_core::monitor::{Monitor, Rect};
use static_space_platform::Current;

#[derive(Debug, Clone, PartialEq)]
pub struct Screen {
    pub connector: String,
    pub primary: bool,
    /// Position and size as fractions of the whole layout.
    pub x: f32,
    pub y: f32,
    pub w: f32,
    pub h: f32,
    pub size: (u32, u32),
    pub wallpaper: Option<Assignment>,
    pub status: String,
    pub spanned: bool,
    /// The picture or video frame to draw on the monitor.
    pub backdrop: Option<Backdrop>,
}

#[derive(Debug, Clone, PartialEq)]
pub struct Backdrop {
    pub kind: Kind,
    pub path: PathBuf,
    pub fit: Fit,
    /// Where the picture is fitted, relative to the monitor's top left corner.
    pub area: Rect,
}

pub fn screens(config: &Config, monitors: &[Monitor], system: Option<&Current>) -> Vec<Screen> {
    let Some(all) = layout(monitors) else {
        return Vec::new();
    };
    let part = |from: i32, start: i32, span: u32| (from - start) as f32 / span.max(1) as f32;
    monitors
        .iter()
        .map(|m| {
            let span = config.span.as_ref().filter(|a| a.kind == Kind::Photo);
            let (wallpaper, status) = match span.or_else(|| config.monitor.get(&m.id)) {
                None => (
                    None,
                    if system.is_some() {
                        "System wallpaper"
                    } else {
                        "No wallpaper"
                    },
                ),
                Some(a) => {
                    let status = match (a.path.is_file(), span, a.kind) {
                        (false, _, _) => "File is missing",
                        (true, Some(_), _) => "Spanned across all monitors",
                        (true, None, Kind::Video) => "Video",
                        (true, None, Kind::Photo) => "Photo",
                    };
                    (Some(a.clone()), status)
                }
            };
            let own_area = Rect {
                x: 0,
                y: 0,
                w: m.rect.w,
                h: m.rect.h,
            };
            let whole_layout = Rect {
                x: all.x - m.rect.x,
                y: all.y - m.rect.y,
                ..all
            };
            let backdrop = match (&wallpaper, system) {
                (Some(a), _) => Some(Backdrop {
                    kind: a.kind,
                    path: a.path.clone(),
                    fit: a.fit,
                    area: if span.is_some() {
                        whole_layout
                    } else {
                        own_area
                    },
                }),
                (None, Some(os)) => Some(Backdrop {
                    kind: Kind::Photo,
                    path: os.path.clone(),
                    fit: os.fit,
                    area: if os.spanned { whole_layout } else { own_area },
                }),
                (None, None) => None,
            };
            Screen {
                spanned: span.is_some(),
                backdrop,
                connector: m.connector.clone(),
                primary: m.primary,
                x: part(m.rect.x, all.x, all.w),
                y: part(m.rect.y, all.y, all.h),
                w: m.rect.w as f32 / all.w.max(1) as f32,
                h: m.rect.h as f32 / all.h.max(1) as f32,
                size: (m.rect.w, m.rect.h),
                wallpaper,
                status: status.into(),
            }
        })
        .collect()
}

/// Width over height of the whole layout.
pub fn aspect(monitors: &[Monitor]) -> f32 {
    layout(monitors).map_or(1.0, |r| r.w as f32 / r.h.max(1) as f32)
}

/// Index of the monitor selected when the window opens.
pub fn initial(monitors: &[Monitor]) -> usize {
    monitors.iter().position(|m| m.primary).unwrap_or(0)
}

fn layout(monitors: &[Monitor]) -> Option<Rect> {
    let rects: Vec<Rect> = monitors.iter().map(|m| m.rect).collect();
    bounding_box(&rects)
}

#[cfg(test)]
mod tests {
    use static_space_core::config::Assignment;

    use super::*;

    fn monitor(name: &str, x: i32, w: u32, h: u32, primary: bool) -> Monitor {
        Monitor {
            id: format!("id-{name}"),
            connector: name.into(),
            rect: Rect { x, y: 0, w, h },
            primary,
        }
    }

    fn assigned(config: &mut Config, id: &str, kind: Kind, path: PathBuf) {
        let fit = Fit::Fit;
        config
            .monitor
            .insert(id.into(), Assignment { kind, path, fit });
    }

    #[test]
    fn screens_are_fractions_of_the_layout() {
        let monitors = [
            monitor("A", -100, 100, 200, false),
            monitor("B", 0, 300, 100, true),
        ];
        let got = screens(&Config::default(), &monitors, None);
        assert_eq!((got[0].x, got[0].w, got[0].h), (0.0, 0.25, 1.0));
        assert_eq!((got[1].x, got[1].w, got[1].h), (0.25, 0.75, 0.5));
        assert_eq!(aspect(&monitors), 2.0);
        assert_eq!(aspect(&[]), 1.0);
        assert_eq!(initial(&monitors), 1);
        assert_eq!(initial(&monitors[..1]), 0);
        assert_eq!(initial(&[]), 0);
    }

    #[test]
    fn status_is_in_words() {
        let dir = tempfile::tempdir().unwrap();
        let there = dir.path().join("p.png");
        let clip = dir.path().join("v.mp4");
        std::fs::write(&there, "x").unwrap();
        std::fs::write(&clip, "x").unwrap();
        let monitors = ["a", "b", "c", "d", "e"].map(|n| monitor(n, 0, 1, 1, false));
        let mut config = Config::default();
        assigned(&mut config, "id-a", Kind::Photo, there.clone());
        assigned(&mut config, "id-b", Kind::Photo, dir.path().join("gone"));
        assigned(&mut config, "id-c", Kind::Video, clip.clone());
        assigned(
            &mut config,
            "id-d",
            Kind::Video,
            dir.path().join("gone.mp4"),
        );
        let got = screens(&config, &monitors, None);
        let words: Vec<_> = got.iter().map(|s| s.status.as_str()).collect();
        assert_eq!(
            words,
            [
                "Photo",
                "File is missing",
                "Video",
                "File is missing",
                "No wallpaper"
            ]
        );
        assert_eq!(
            got[0].wallpaper,
            Some(Assignment {
                kind: Kind::Photo,
                path: there,
                fit: Fit::Fit,
            })
        );
        assert_eq!(
            got[2].wallpaper,
            Some(Assignment {
                kind: Kind::Video,
                path: clip.clone(),
                fit: Fit::Fit,
            })
        );
        assert_eq!(got[2].backdrop.as_ref().unwrap().kind, Kind::Video);
        assert_eq!(got[2].backdrop.as_ref().unwrap().path, clip);
    }

    #[test]
    fn monitors_without_a_wallpaper_show_the_system_wallpaper_but_videos_do_not() {
        let monitors = [
            monitor("A", 0, 100, 200, false),
            monitor("B", 100, 300, 100, true),
            monitor("C", 400, 100, 100, false),
        ];
        let dir = tempfile::tempdir().unwrap();
        let clip = dir.path().join("loop.mp4");
        std::fs::write(&clip, "x").unwrap();
        let mut config = Config::default();
        assigned(&mut config, "id-B", Kind::Photo, "/own.png".into());
        assigned(&mut config, "id-C", Kind::Video, clip.clone());
        let mut system = Current {
            path: "/os.png".into(),
            fit: Fit::Fill,
            spanned: true,
        };
        let got = screens(&config, &monitors, Some(&system));
        assert_eq!(got[0].status, "System wallpaper");
        assert_eq!(got[0].wallpaper, None);
        let area = |x, w, h| Rect { x, y: 0, w, h };
        let os = got[0].backdrop.clone().unwrap();
        assert_eq!(
            (os.kind, os.path.as_path(), os.area),
            (Kind::Photo, "/os.png".as_ref(), area(0, 500, 200))
        );
        let own = got[1].backdrop.clone().unwrap();
        assert_eq!(
            (own.kind, own.path.as_path(), own.area),
            (Kind::Photo, "/own.png".as_ref(), area(0, 300, 100))
        );
        let vid = got[2].backdrop.clone().unwrap();
        assert_eq!(got[2].status, "Video");
        assert_eq!(
            (vid.kind, vid.path.as_path(), vid.area),
            (Kind::Video, clip.as_path(), area(0, 100, 100))
        );
        // Spanned: the second monitor looks at the same picture from further right.
        let both = screens(&Config::default(), &monitors[..2], Some(&system));
        assert_eq!(both[1].backdrop.clone().unwrap().area, area(-100, 400, 200));
        system.spanned = false;
        let each = screens(&Config::default(), &monitors[..2], Some(&system));
        assert_eq!(each[1].backdrop.clone().unwrap().area, area(0, 300, 100));
        assert_eq!(
            screens(&Config::default(), &monitors[..2], None)[0].backdrop,
            None
        );
    }

    #[test]
    fn a_spanned_photo_shows_across_every_monitor() {
        let monitors = [
            monitor("A", 0, 100, 200, false),
            monitor("B", 100, 300, 100, true),
        ];
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("wide.png");
        std::fs::write(&path, "x").unwrap();
        let mut config = Config::default();
        assigned(&mut config, "id-A", Kind::Video, "/own.mp4".into());
        config.span = Some(Assignment {
            kind: Kind::Photo,
            path: path.clone(),
            fit: Fit::Fill,
        });
        let got = screens(&config, &monitors, None);
        for screen in &got {
            assert_eq!(screen.status, "Spanned across all monitors");
            assert!(screen.spanned);
            assert_eq!(
                screen.wallpaper,
                Some(Assignment {
                    kind: Kind::Photo,
                    path: path.clone(),
                    fit: Fit::Fill,
                })
            );
        }
        let area = got[1].backdrop.clone().unwrap().area;
        assert_eq!((area.x, area.w, area.h), (-100, 400, 200));
    }
}
