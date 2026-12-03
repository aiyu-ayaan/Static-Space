//! Where monitors and photos go.

use crate::config::Fit;
use crate::monitor::Rect;

/// The smallest rectangle holding all of `rects`.
pub fn bounding_box(rects: &[Rect]) -> Option<Rect> {
    let x = rects.iter().map(|r| r.x).min()?;
    let y = rects.iter().map(|r| r.y).min()?;
    let right = rects
        .iter()
        .map(|r| i64::from(r.x) + i64::from(r.w))
        .max()?;
    let bottom = rects
        .iter()
        .map(|r| i64::from(r.y) + i64::from(r.h))
        .max()?;
    let span = |end: i64, start: i32| u32::try_from(end - i64::from(start)).unwrap_or(u32::MAX);
    Some(Rect {
        x,
        y,
        w: span(right, x),
        h: span(bottom, y),
    })
}

/// Size and position of a photo relative to the monitor's top left corner.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Placement {
    pub w: u32,
    pub h: u32,
    pub x: i64,
    pub y: i64,
}

pub fn placement(src: (u32, u32), dst: (u32, u32), fit: Fit) -> Placement {
    let sx = f64::from(dst.0) / f64::from(src.0.max(1));
    let sy = f64::from(dst.1) / f64::from(src.1.max(1));
    let scaled = |scale: f64| {
        let side = |s: u32| (f64::from(s) * scale).round().max(1.0) as u32;
        (side(src.0), side(src.1))
    };
    let (w, h) = match fit {
        Fit::Fill => scaled(sx.max(sy)),
        Fit::Fit => scaled(sx.min(sy)),
        Fit::Stretch => dst,
        Fit::Center => src,
    };
    Placement {
        w,
        h,
        x: (i64::from(dst.0) - i64::from(w)) / 2,
        y: (i64::from(dst.1) - i64::from(h)) / 2,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn rect(x: i32, y: i32, w: u32, h: u32) -> Rect {
        Rect { x, y, w, h }
    }

    fn near(got: Placement, w: u32, h: u32, x: i64, y: i64) {
        assert!(
            got.w.abs_diff(w) <= 1
                && got.h.abs_diff(h) <= 1
                && got.x.abs_diff(x) <= 1
                && got.y.abs_diff(y) <= 1,
            "{got:?}"
        );
    }

    #[test]
    fn bounding_box_of_dev_layout() {
        let rects = [
            rect(1080, 360, 2560, 1440),
            rect(0, 0, 1080, 1920),
            rect(3640, 360, 1920, 1080),
        ];
        assert_eq!(bounding_box(&rects), Some(rect(0, 0, 5560, 1920)));
        assert_eq!(bounding_box(&[]), None);
    }

    #[test]
    fn bounding_box_with_negative_origin() {
        let rects = [rect(-1920, 0, 1920, 1080), rect(0, 0, 1920, 1080)];
        assert_eq!(bounding_box(&rects), Some(rect(-1920, 0, 3840, 1080)));
    }

    #[test]
    fn fill_crops_landscape_into_portrait() {
        let got = placement((1920, 1080), (1080, 1920), Fit::Fill);
        near(got, 3413, 1920, -1166, 0);
    }

    #[test]
    fn fit_letterboxes() {
        let got = placement((1920, 1080), (1080, 1920), Fit::Fit);
        near(got, 1080, 608, 0, 656);
    }

    #[test]
    fn stretch_and_center() {
        near(placement((10, 20), (100, 50), Fit::Stretch), 100, 50, 0, 0);
        near(placement((10, 20), (100, 50), Fit::Center), 10, 20, 45, 15);
    }
}
