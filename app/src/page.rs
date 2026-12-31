//! The page behind every screen, as 1.5's Celestial Glass draws it, see-through where the video shows.
use slint::{Rgba8Pixel, SharedPixelBuffer};

/// The picture is this much smaller than the window: it holds only soft colours.
const LESS: f32 = 4.0;

/// Where the video shows. `fade`: how much of its width or height each edge takes to fade into the page (left, right, top, bottom).
/// `tint`: how much white lies on the page there, as on a panel.
#[derive(Clone, Copy)]
pub struct Hole { pub x: f32, pub y: f32, pub w: f32, pub h: f32, pub fade: [f32; 4], pub tint: f32 }
impl Hole {
    /// Live's, in the top right corner.
    pub fn corner(x: f32, w: f32, h: f32) -> Self { Self { x, y: 0.0, w, h, fade: [0.45, 0.0, 0.0, 0.4], tint: 0.0 } }
    /// Live's as a framed box.
    pub fn framed(at: (f32, f32, f32, f32)) -> Self { Self { tint: 0.0, ..Self::boxed(at, false) } }
    /// SportsHub's, in its box: faded, or as sharp as this small picture can be.
    pub fn boxed((x, y, w, h): (f32, f32, f32, f32), fade: bool) -> Self { Self { x, y, w, h, fade: if fade { [0.35, 0.1, 0.15, 0.3] } else { [LESS / w, LESS / w, LESS / h, LESS / h] }, tint: 18.0 / 255.0 } }
    fn seen(&self, x: f32, y: f32) -> f32 {
        let (across, down) = ((x * LESS - self.x) / self.w, (y * LESS - self.y) / self.h);
        let edge = |from: f32, fade: f32| if from <= 0.0 { 0.0 } else if fade <= 0.0 { 1.0 } else { (from / fade).min(1.0) };
        edge(across, self.fade[0]) * edge(1.0 - across, self.fade[1]) * edge(down, self.fade[2]) * edge(1.0 - down, self.fade[3])
    }
}

/// `colours`: the theme's three, from the top left corner to the bottom right. They are multiplied by how solid they are.
pub fn pixels((w, h): (f32, f32), [deep, mid, light]: [[f32; 3]; 3], video: Option<Hole>) -> SharedPixelBuffer<Rgba8Pixel> {
    let n = |v: f32| (v / LESS).round().max(1.0) as u32;
    let mut out = SharedPixelBuffer::new(n(w), n(h));
    let (across, down) = (out.width() as f32, out.height() as f32);
    let mix = |a: [f32; 3], b: [f32; 3], t: f32| [0, 1, 2].map(|i| a[i] + (b[i] - a[i]) * t);
    // And a glow near the top right.
    let glow = [120.0, 160.0, 255.0];
    let wide = out.width() as usize;
    for (i, p) in out.make_mut_slice().iter_mut().enumerate() {
        let (x, y) = ((i % wide) as f32 + 0.5, (i / wide) as f32 + 0.5);
        let t = 2.0 * (x * across + y * down) / (across * across + down * down);
        let c = if t < 1.0 { mix(deep, mid, t) } else { mix(mid, light, t - 1.0) };
        let far = (x - across * 0.85).hypot(y - down * 0.1) / (across * 0.68);
        let c = mix(c, glow, 0.35 * (1.0 - far).max(0.0));
        let seen = video.map_or(0.0, |v| v.seen(x, y));
        // Whole outside the video: the panel's own tint is there.
        let c = match video { Some(v) if seen > 0.0 => mix(c, [255.0; 3], v.tint), _ => c };
        let a = 1.0 - seen;
        *p = Rgba8Pixel { r: (c[0] * a).round() as u8, g: (c[1] * a).round() as u8, b: (c[2] * a).round() as u8, a: (255.0 * a).round() as u8 };
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;
    const BLUE: [[f32; 3]; 3] = [[10.0, 23.0, 83.0], [26.0, 57.0, 166.0], [52.0, 89.0, 202.0]];
    fn at(p: &SharedPixelBuffer<Rgba8Pixel>, x: u32, y: u32) -> [u8; 4] { let p = p.as_slice()[(y * p.width() + x) as usize]; [p.r, p.g, p.b, p.a] }

    #[test] fn the_page_runs_from_dark_to_light() {
        let p = pixels((1920.0, 1080.0), BLUE, None);
        assert_eq!((p.width(), p.height()), (480, 270));
        assert!(p.as_slice().iter().all(|p| p.a == 255));
        let near = |a: [u8; 4], b: [u8; 3]| a.iter().zip(b).all(|(a, b)| a.abs_diff(b) < 4);
        assert!(near(at(&p, 0, 0), [0x0A, 0x17, 0x53]), "{:?}", at(&p, 0, 0));
        // 1.5's own picture, at the bottom right.
        assert!(near(at(&p, 479, 269), [0x37, 0x5D, 0xCD]), "{:?}", at(&p, 479, 269));
    }
    #[test] fn the_video_shows_and_fades() {
        let p = pixels((1920.0, 1080.0), BLUE, Some(Hole::corner(860.0, 1060.0, 600.0)));
        assert_eq!(at(&p, 470, 20)[3], 0, "the picture itself");
        assert_eq!((at(&p, 214, 20)[3], at(&p, 470, 150)[3]), (255, 255), "beside and under it");
        assert!(at(&p, 216, 20)[3] > 240 && at(&p, 470, 149)[3] > 240, "no hard edge");
        let middle = at(&p, 275, 20);
        assert!((90..165).contains(&middle[3]) && middle[2] <= middle[3], "{middle:?}");
    }
    #[test] fn a_box_shows_the_video_inside_it_only() {
        let at_hole = |fade| pixels((1920.0, 1080.0), BLUE, Some(Hole::boxed((1000.0, 200.0, 640.0, 360.0), fade)));
        let (soft, hard) = (at_hole(true), at_hole(false));
        for p in [&soft, &hard] {
            assert_eq!((at(p, 340, 90)[3], at(p, 248, 90)[3], at(p, 412, 90)[3], at(p, 340, 48)[3], at(p, 340, 142)[3]), (0, 255, 255, 255, 255));
        }
        assert!(at(&soft, 270, 90)[3] > 100 && at(&hard, 270, 90)[3] == 0, "only one is faded");
    }
    #[test] fn no_window_is_no_trouble() { assert_eq!(pixels((0.0, 0.0), BLUE, Some(Hole::corner(0.0, 0.0, 0.0))).width(), 1); }
}
