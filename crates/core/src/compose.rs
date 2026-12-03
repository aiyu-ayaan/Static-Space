//! Stitches one photo per monitor into the image GNOME spans over all of them.

use std::path::{Path, PathBuf};
use std::time::UNIX_EPOCH;

use image::imageops::{self, FilterType};
use image::{DynamicImage, ImageDecoder, ImageReader, RgbImage};
use sha2::{Digest, Sha256};

use crate::config::{Config, Fit, Kind};
use crate::layout::{bounding_box, placement};
use crate::monitor::{Monitor, Rect};

/// X11 cannot address a larger screen.
const MAX_SIDE: u32 = 32_767;
/// Longest side of a library tile.
pub const THUMB_SIDE: u32 = 480;
/// Longest side of the picture drawn on a monitor in the window.
pub const PREVIEW_SIDE: u32 = 1280;

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Slot {
    pub rect: Rect,
    pub photo: Option<(PathBuf, Fit)>,
}

#[derive(Debug)]
pub struct Failure {
    pub path: PathBuf,
    pub reason: String,
}

#[derive(Debug, thiserror::Error)]
pub enum ComposeError {
    #[error("no monitors")]
    NoMonitors,
    #[error("monitor layout {0}x{1} is too large")]
    TooLarge(u32, u32),
}

/// One slot per connected monitor. Entries for other monitors are ignored.
pub fn slots(config: &Config, monitors: &[Monitor]) -> Vec<Slot> {
    if let Some(span) = config.span.as_ref().filter(|a| a.kind == Kind::Photo) {
        let rects: Vec<Rect> = monitors.iter().map(|m| m.rect).collect();
        return bounding_box(&rects)
            .map(|rect| Slot {
                rect,
                photo: Some((span.path.clone(), span.fit)),
            })
            .into_iter()
            .collect();
    }
    monitors
        .iter()
        .map(|monitor| Slot {
            rect: monitor.rect,
            photo: config
                .monitor
                .get(&monitor.id)
                .filter(|a| a.kind == Kind::Photo)
                .map(|a| (a.path.clone(), a.fit)),
        })
        .collect()
}

/// A connected monitor assigned a video wallpaper.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct VideoSlot {
    pub monitor_id: String,
    pub rect: Rect,
    pub path: PathBuf,
    pub fit: Fit,
}

/// All connected monitors with a video. A photo that spans hides them.
pub fn videos(config: &Config, monitors: &[Monitor]) -> Vec<VideoSlot> {
    if config.span.as_ref().is_some_and(|a| a.kind == Kind::Photo) {
        return Vec::new();
    }
    monitors
        .iter()
        .filter_map(|m| {
            let a = config.monitor.get(&m.id)?;
            (a.kind == Kind::Video).then(|| VideoSlot {
                monitor_id: m.id.clone(),
                rect: m.rect,
                path: a.path.clone(),
                fit: a.fit,
            })
        })
        .collect()
}

/// The first connected monitor with a video. A photo that spans hides it.
pub fn video(config: &Config, monitors: &[Monitor]) -> Option<(Rect, PathBuf, Fit)> {
    videos(config, monitors)
        .into_iter()
        .next()
        .map(|v| (v.rect, v.path, v.fit))
}

/// Unreadable photos leave their monitor black and are listed in the result.
pub fn compose(slots: &[Slot]) -> Result<(RgbImage, Vec<Failure>), ComposeError> {
    let rects: Vec<Rect> = slots.iter().map(|s| s.rect).collect();
    let all = bounding_box(&rects).ok_or(ComposeError::NoMonitors)?;
    if all.w > MAX_SIDE || all.h > MAX_SIDE {
        return Err(ComposeError::TooLarge(all.w, all.h));
    }
    let mut canvas = RgbImage::new(all.w, all.h);
    let mut failures = Vec::new();
    // The last photo decoded: monitors sharing one pay for it once.
    let mut last: Option<(&Path, RgbImage)> = None;
    for slot in slots {
        let Some((path, fit)) = &slot.photo else {
            continue;
        };
        let photo = match last.take() {
            Some((previous, photo)) if previous == path => Ok(photo),
            _ => load(path),
        };
        match photo {
            Ok(photo) => {
                let x = i64::from(slot.rect.x) - i64::from(all.x);
                let y = i64::from(slot.rect.y) - i64::from(all.y);
                draw(
                    &mut canvas,
                    &photo,
                    (x, y),
                    (slot.rect.w, slot.rect.h),
                    *fit,
                );
                last = Some((path, photo));
            }
            Err(error) => failures.push(Failure {
                path: path.clone(),
                reason: error.to_string(),
            }),
        }
    }
    Ok((canvas, failures))
}

/// Checks a photo decodes before it replaces a working one.
pub fn readable(path: &Path) -> Result<(), String> {
    load(path).map(drop).map_err(|e| e.to_string())
}

pub struct Thumb {
    pub image: RgbImage,
    /// Size of the original, after EXIF rotation.
    pub source: (u32, u32),
}

/// Stable cache key for `path` at `side`, invalidated when size or mtime changes.
pub fn cache_key(path: &Path, side: u32) -> Result<String, String> {
    let meta = std::fs::metadata(path).map_err(|e| e.to_string())?;
    let mut hash = Sha256::new();
    hash.update(path.as_os_str().as_encoded_bytes());
    hash.update(side.to_le_bytes());
    hash.update(meta.len().to_le_bytes());
    if let Ok(age) = meta.modified().map(|m| m.duration_since(UNIX_EPOCH)) {
        hash.update(age.unwrap_or_default().as_nanos().to_le_bytes());
    }
    Ok(hash.finalize()[..16]
        .iter()
        .map(|byte| format!("{byte:02x}"))
        .collect())
}

/// Returns a previously cached thumbnail if `path` has not changed.
pub fn load_cached_thumbnail(path: &Path, cache: &Path, side: u32) -> Option<Thumb> {
    let key = cache_key(path, side).ok()?;
    load_cached_by_key(cache, &key)
}

fn load_cached_by_key(cache: &Path, key: &str) -> Option<Thumb> {
    let png = cache.join(format!("{key}.png"));
    let size = cache.join(format!("{key}.size"));
    let (Ok(image), Ok(text)) = (load(&png), std::fs::read_to_string(&size)) else {
        return None;
    };
    let (w, h) = text.split_once(' ')?;
    let (w, h) = (w.parse().ok()?, h.parse().ok()?);
    Some(Thumb {
        image,
        source: (w, h),
    })
}

/// Scales an already-decoded image file (such as an extracted video frame) and
/// caches it under `source_path`'s key.
pub fn import_thumbnail(
    source_path: &Path,
    frame_path: &Path,
    cache: &Path,
    side: u32,
) -> Result<Thumb, String> {
    let key = cache_key(source_path, side)?;
    scale_and_cache(frame_path, cache, &key, side)
}

/// A small copy of a photo, kept in `cache` until the file changes.
pub fn thumbnail(path: &Path, cache: &Path, side: u32) -> Result<Thumb, String> {
    let key = cache_key(path, side)?;
    if let Some(cached) = load_cached_by_key(cache, &key) {
        return Ok(cached);
    }
    scale_and_cache(path, cache, &key, side)
}

fn scale_and_cache(image_path: &Path, cache: &Path, key: &str, side: u32) -> Result<Thumb, String> {
    let full = load(image_path).map_err(|e| e.to_string())?;
    let source = full.dimensions();
    let small = placement(source, (side, side), Fit::Fit);
    let image = if source.0.max(source.1) <= side {
        full
    } else {
        imageops::thumbnail(&full, small.w, small.h)
    };
    let png = cache.join(format!("{key}.png"));
    let size = cache.join(format!("{key}.size"));
    // A cache that cannot be written only costs speed.
    let _ = std::fs::create_dir_all(cache)
        .map_err(image::ImageError::IoError)
        .and_then(|()| image.save(&png))
        .map(|()| std::fs::write(size, format!("{} {}", source.0, source.1)));
    Ok(Thumb { image, source })
}

/// A cheap check that a file starts like a photo. `readable` decodes it all.
pub fn recognised(path: &Path) -> Result<(), String> {
    ImageReader::open(path)
        .and_then(ImageReader::with_guessed_format)
        .map_err(image::ImageError::IoError)
        .and_then(ImageReader::into_dimensions)
        .map(drop)
        .map_err(|e| e.to_string())
}

/// Decodes a photo and applies its EXIF rotation.
fn load(path: &Path) -> image::ImageResult<RgbImage> {
    let mut decoder = ImageReader::open(path)?
        .with_guessed_format()?
        .into_decoder()?;
    let orientation = decoder.orientation()?;
    let mut photo = DynamicImage::from_decoder(decoder)?;
    photo.apply_orientation(orientation);
    Ok(photo.into_rgb8())
}

/// Crops to the visible part before resizing, so a panorama costs no extra memory.
fn draw(canvas: &mut RgbImage, photo: &RgbImage, at: (i64, i64), dst: (u32, u32), fit: Fit) {
    let p = placement(photo.dimensions(), dst, fit);
    // (offset on the monitor, visible length, source offset, source length)
    let axis = |start: i64, size: u32, limit: u32, source: u32| {
        let from = start.max(0);
        let to = (start + i64::from(size)).min(i64::from(limit));
        let scale = f64::from(source) / f64::from(size);
        let offset = (((from - start) as f64 * scale).round() as u32).min(source - 1);
        let length = (((to - from) as f64 * scale).round() as u32).clamp(1, source - offset);
        (from, (to - from).max(0) as u32, offset, length)
    };
    let (x, w, sx, sw) = axis(p.x, p.w, dst.0, photo.width());
    let (y, h, sy, sh) = axis(p.y, p.h, dst.1, photo.height());
    if w == 0 || h == 0 {
        return;
    }
    let crop = imageops::crop_imm(photo, sx, sy, sw, sh).to_image();
    let scaled = if crop.dimensions() == (w, h) {
        crop
    } else {
        imageops::resize(&crop, w, h, FilterType::Lanczos3)
    };
    imageops::replace(canvas, &scaled, at.0 + x, at.1 + y);
}

#[cfg(test)]
mod tests {
    use std::path::Path;

    use image::{ImageEncoder, Rgb, codecs::jpeg::JpegEncoder};

    use super::*;
    use crate::config::Assignment;

    const RED: Rgb<u8> = Rgb([255, 0, 0]);
    const BLUE: Rgb<u8> = Rgb([0, 0, 255]);
    const BLACK: Rgb<u8> = Rgb([0, 0, 0]);

    fn slot(x: i32, y: i32, w: u32, h: u32, photo: Option<(&Path, Fit)>) -> Slot {
        Slot {
            rect: Rect { x, y, w, h },
            photo: photo.map(|(p, f)| (p.into(), f)),
        }
    }

    fn solid(path: &Path, w: u32, h: u32, colour: Rgb<u8>) {
        RgbImage::from_pixel(w, h, colour).save(path).unwrap();
    }

    #[test]
    fn video_skips_unplugged_monitors_and_photo_spans() {
        let rect = Rect {
            x: 5,
            y: 0,
            w: 8,
            h: 8,
        };
        let monitors = [Monitor {
            id: "here".into(),
            connector: "DP-0".into(),
            rect,
            primary: true,
        }];
        let assigned = |kind, path: &str| crate::config::Assignment {
            kind,
            path: path.into(),
            fit: Fit::Fit,
        };
        let mut config = Config::default();
        config
            .monitor
            .insert("gone".into(), assigned(Kind::Video, "/a.mp4"));
        assert_eq!(video(&config, &monitors), None);
        config
            .monitor
            .insert("here".into(), assigned(Kind::Video, "/b.mp4"));
        assert_eq!(
            video(&config, &monitors),
            Some((rect, "/b.mp4".into(), Fit::Fit))
        );
        config.span = Some(assigned(Kind::Photo, "/wide.jpg"));
        assert_eq!(video(&config, &monitors), None);
    }

    #[test]
    fn gaps_and_empty_slots_are_black() {
        let dir = tempfile::tempdir().unwrap();
        let red = dir.path().join("red.png");
        solid(&red, 4, 4, RED);
        let (out, failures) = compose(&[
            slot(-10, 0, 10, 10, Some((&red, Fit::Fill))),
            slot(5, 5, 10, 10, None),
        ])
        .unwrap();
        assert!(failures.is_empty());
        assert_eq!(out.dimensions(), (25, 15));
        assert_eq!(*out.get_pixel(0, 0), RED);
        assert_eq!(*out.get_pixel(9, 9), RED);
        assert_eq!(*out.get_pixel(12, 2), BLACK);
        assert_eq!(*out.get_pixel(20, 10), BLACK);
        assert_eq!(*out.get_pixel(0, 12), BLACK);
    }

    #[test]
    fn oversized_photos_do_not_bleed_and_are_cropped_centrally() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("thirds.png");
        RgbImage::from_fn(
            30,
            10,
            |x, _| if (10..20).contains(&x) { BLUE } else { RED },
        )
        .save(&path)
        .unwrap();
        for fit in [Fit::Fill, Fit::Center] {
            let (out, _) = compose(&[
                slot(0, 0, 10, 10, Some((&path, fit))),
                slot(10, 0, 10, 10, None),
            ])
            .unwrap();
            assert_eq!(*out.get_pixel(5, 5), BLUE, "{fit:?}");
            assert_eq!(*out.get_pixel(12, 5), BLACK, "{fit:?}");
        }
    }

    #[test]
    fn missing_photo_is_reported_and_others_drawn() {
        let dir = tempfile::tempdir().unwrap();
        let red = dir.path().join("red.png");
        solid(&red, 4, 4, RED);
        let corrupt = dir.path().join("bad.jpg");
        std::fs::write(&corrupt, b"not a photo").unwrap();
        let missing = dir.path().join("gone.png");
        let (out, failures) = compose(&[
            slot(0, 0, 4, 4, Some((&missing, Fit::Fill))),
            slot(4, 0, 4, 4, Some((&red, Fit::Fill))),
            slot(8, 0, 4, 4, Some((&corrupt, Fit::Fill))),
        ])
        .unwrap();
        let failed: Vec<_> = failures.iter().map(|f| f.path.clone()).collect();
        assert_eq!(failed, [missing, corrupt]);
        assert_eq!(*out.get_pixel(5, 1), RED);
        assert_eq!(*out.get_pixel(1, 1), BLACK);
    }

    #[test]
    fn exif_rotated_photo_is_upright() {
        // Stored 32x16, left red and right blue; orientation 6 means rotate 90 clockwise.
        let stored = RgbImage::from_fn(32, 16, |x, _| if x < 16 { RED } else { BLUE });
        let mut jpeg = Vec::new();
        JpegEncoder::new_with_quality(&mut jpeg, 100)
            .write_image(&stored, 32, 16, image::ExtendedColorType::Rgb8)
            .unwrap();
        let exif = b"\xff\xe1\x00\x22Exif\0\0MM\0\x2a\0\0\0\x08\0\x01\
                     \x01\x12\0\x03\0\0\0\x01\0\x06\0\0\0\0\0\0";
        jpeg.splice(2..2, exif.iter().copied());
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("phone.jpg");
        std::fs::write(&path, jpeg).unwrap();
        let (out, failures) = compose(&[slot(0, 0, 16, 32, Some((&path, Fit::Stretch)))]).unwrap();
        assert!(failures.is_empty());
        let top = out.get_pixel(8, 4);
        let bottom = out.get_pixel(8, 27);
        assert!(top[0] > 200 && top[2] < 60, "{top:?}");
        assert!(bottom[2] > 200 && bottom[0] < 60, "{bottom:?}");
    }

    #[test]
    fn unusable_layouts_are_errors() {
        assert!(matches!(compose(&[]), Err(ComposeError::NoMonitors)));
        let far = [slot(0, 0, 10, 10, None), slot(1_000_000, 0, 10, 10, None)];
        assert!(matches!(compose(&far), Err(ComposeError::TooLarge(..))));
    }

    #[test]
    fn unplugged_monitors_are_skipped() {
        let mut config = Config::default();
        for (id, kind) in [
            ("a", Kind::Photo),
            ("b", Kind::Video),
            ("gone", Kind::Photo),
        ] {
            config.monitor.insert(
                id.into(),
                Assignment {
                    kind,
                    path: id.into(),
                    fit: Fit::Fit,
                },
            );
        }
        let monitors = ["a", "b", "c"].map(|id| Monitor {
            id: id.into(),
            connector: id.into(),
            rect: Rect {
                x: 0,
                y: 0,
                w: 1,
                h: 1,
            },
            primary: false,
        });
        let photos: Vec<_> = slots(&config, &monitors)
            .into_iter()
            .map(|s| s.photo)
            .collect();
        assert_eq!(photos, [Some(("a".into(), Fit::Fit)), None, None]);
        assert_eq!(config.monitor.len(), 3);
    }

    #[test]
    fn thumbnail_is_small_and_cached() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("wide.png");
        let cache = dir.path().join("cache");
        solid(&path, 1000, 500, RED);
        let first = thumbnail(&path, &cache, THUMB_SIDE).unwrap();
        assert_eq!(first.image.dimensions(), (480, 240));
        assert_eq!(first.source, (1000, 500));
        // Prove the second call reads the cache: change what is cached.
        let cached = std::fs::read_dir(&cache)
            .unwrap()
            .map(|e| e.unwrap().path())
            .find(|p| p.extension().is_some_and(|e| e == "png"))
            .unwrap();
        solid(&cached, 480, 240, BLUE);
        let second = thumbnail(&path, &cache, THUMB_SIDE).unwrap();
        assert_eq!(*second.image.get_pixel(0, 0), BLUE);
        assert_eq!(second.source, (1000, 500));
        // A changed file gets a new thumbnail.
        solid(&path, 100, 100, RED);
        assert_eq!(
            thumbnail(&path, &cache, THUMB_SIDE).unwrap().source,
            (100, 100)
        );
    }

    #[test]
    fn thumbnail_of_a_missing_or_corrupt_file_is_an_error() {
        let dir = tempfile::tempdir().unwrap();
        let corrupt = dir.path().join("bad.png");
        std::fs::write(&corrupt, "no").unwrap();
        let cache = dir.path().join("cache");
        assert!(thumbnail(&corrupt, &cache, THUMB_SIDE).is_err());
        assert!(thumbnail(&dir.path().join("gone.png"), &cache, THUMB_SIDE).is_err());
    }

    #[test]
    fn a_spanned_photo_gets_one_slot_over_the_whole_layout() {
        let mut config = Config {
            span: Some(Assignment {
                kind: Kind::Photo,
                path: "wide".into(),
                fit: Fit::Center,
            }),
            ..Config::default()
        };
        let monitors = [(0, 10), (10, 30)].map(|(x, w)| Monitor {
            id: "m".into(),
            connector: "m".into(),
            rect: Rect { x, y: 0, w, h: 5 },
            primary: false,
        });
        assert_eq!(
            slots(&config, &monitors),
            [slot(0, 0, 40, 5, Some((Path::new("wide"), Fit::Center)))]
        );
        assert!(slots(&config, &[]).is_empty());
        config.span = None;
        assert_eq!(slots(&config, &monitors).len(), 2);
    }

    #[test]
    fn a_preview_keeps_more_detail_than_a_library_tile() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("big.png");
        RgbImage::new(2000, 1000).save(&path).unwrap();
        let cache = dir.path().join("cache");
        let tile = thumbnail(&path, &cache, THUMB_SIDE).unwrap();
        let preview = thumbnail(&path, &cache, PREVIEW_SIDE).unwrap();
        assert_eq!(tile.image.dimensions(), (480, 240));
        assert_eq!(preview.image.dimensions(), (1280, 640));
    }

    #[test]
    fn imported_thumbnail_caches_under_source_and_invalidates_on_change() {
        let dir = tempfile::tempdir().unwrap();
        let video = dir.path().join("clip.mp4");
        let frame = dir.path().join("frame.png");
        let cache = dir.path().join("cache");
        std::fs::write(&video, "v1").unwrap();
        solid(&frame, 960, 540, RED);

        assert!(load_cached_thumbnail(&video, &cache, THUMB_SIDE).is_none());
        let imported = import_thumbnail(&video, &frame, &cache, THUMB_SIDE).unwrap();
        assert_eq!(imported.image.dimensions(), (480, 270));
        assert_eq!(imported.source, (960, 540));

        let cached = load_cached_thumbnail(&video, &cache, THUMB_SIDE).unwrap();
        assert_eq!(cached.image.dimensions(), (480, 270));
        assert_eq!(*cached.image.get_pixel(0, 0), RED);

        // Changing the source file invalidates the cached entry.
        std::fs::write(&video, "v2-longer").unwrap();
        assert!(load_cached_thumbnail(&video, &cache, THUMB_SIDE).is_none());
    }
}
