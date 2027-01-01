//! Where the video goes in the window.

/// In pixels, with y from the bottom as OpenGL counts.
#[derive(Clone, Copy, PartialEq, Debug)]
pub struct Rect {
    pub x: i32,
    pub y: i32,
    pub w: i32,
    pub h: i32,
}

/// `hole` is the preview (x, y, w, h) in Slint lengths with y from the top; None = the whole window. None back = nothing to draw.
pub fn video_rect(window: (u32, u32), hole: Option<(f32, f32, f32, f32)>, scale: f32) -> Option<Rect> {
    let (win_w, win_h) = (window.0 as i32, window.1 as i32);
    let (left, top, right, bottom) = match hole {
        None => (0, 0, win_w, win_h),
        Some((x, y, w, h)) => {
            let px = |v: f32, max: i32| ((v * scale).round() as i32).clamp(0, max);
            (px(x, win_w), px(y, win_h), px(x + w, win_w), px(y + h, win_h))
        }
    };
    (right > left && bottom > top).then_some(Rect { x: left, y: win_h - bottom, w: right - left, h: bottom - top })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn no_hole_fills_the_window() {
        assert_eq!(video_rect((1920, 1080), None, 1.0), Some(Rect { x: 0, y: 0, w: 1920, h: 1080 }));
    }

    #[test]
    fn hole_is_scaled_and_flipped() {
        assert_eq!(video_rect((1920, 1080), Some((10.0, 20.0, 480.0, 270.0)), 1.5), Some(Rect { x: 15, y: 645, w: 720, h: 405 }));
    }

    #[test]
    fn hole_is_cut_to_a_small_window() {
        assert_eq!(video_rect((300, 200), Some((0.0, 0.0, 480.0, 270.0)), 1.0), Some(Rect { x: 0, y: 0, w: 300, h: 200 }));
    }

    #[test]
    fn minimised_draws_nothing() {
        assert_eq!(video_rect((0, 0), None, 1.0), None);
        assert_eq!(video_rect((800, 600), Some((0.0, 0.0, 0.0, 0.0)), 1.0), None);
    }
}
