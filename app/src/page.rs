//! The page behind every screen, as 1.5 draws each theme's, see-through where the video shows.
use crate::Look;
use slint::{Rgba8Pixel, SharedPixelBuffer};

/// The picture is this much smaller than the window: most hold only soft colours, some have shapes with edges.
fn less(l: Look, video: Option<Hole>) -> f32 { if matches!(l, Look::Liquid | Look::Xcube | Look::Game) || video.is_some_and(|v| v.round > 0.0) { 2.0 } else { 4.0 } }

/// Where the video shows. `fade`: how much of its width or height each edge takes to fade into the page (left, right, top, bottom).
/// `tint`: how much white lies on the page there, as on a panel. `round`: a box with corners that round, and no fade.
#[derive(Clone, Copy)]
pub struct Hole { pub x: f32, pub y: f32, pub w: f32, pub h: f32, pub fade: [f32; 4], pub tint: f32, pub round: f32 }
impl Hole {
    /// Live's, in the top right corner.
    pub fn corner(x: f32, w: f32, h: f32) -> Self { Self { x, y: 0.0, w, h, fade: [0.45, 0.0, 0.0, 0.4], tint: 0.0, round: 0.0 } }
    /// A film's picture in the top right corner, under Liquid Glass's page.
    pub fn film(x: f32, w: f32, h: f32) -> Self { Self { x, y: 0.0, w, h, fade: [0.75, 0.0, 0.0, 0.5], tint: 0.0, round: 0.0 } }
    pub fn framed((x, y, w, h): (f32, f32, f32, f32), round: f32) -> Self { Self { x, y, w, h, fade: [0.0; 4], tint: 0.0, round } }
    /// SportsHub's, in its box: faded, or as sharp as this small picture can be.
    pub fn boxed((x, y, w, h): (f32, f32, f32, f32), fade: bool) -> Self { Self { x, y, w, h, fade: if fade { [0.35, 0.1, 0.15, 0.3] } else { [4.0 / w, 4.0 / w, 4.0 / h, 4.0 / h] }, tint: 18.0 / 255.0, round: 0.0 } }
    /// At this point of the window.
    fn seen(&self, x: f32, y: f32) -> f32 {
        if self.round > 0.0 {
            return (inside(x, y, (self.x, self.y, self.w, self.h), self.round) / 2.0 + 0.5).clamp(0.0, 1.0);
        }
        let (across, down) = ((x - self.x) / self.w, (y - self.y) / self.h);
        let edge = |from: f32, fade: f32| if from <= 0.0 { 0.0 } else if fade <= 0.0 { 1.0 } else { (from / fade).min(1.0) };
        edge(across, self.fade[0]) * edge(1.0 - across, self.fade[1]) * edge(down, self.fade[2]) * edge(1.0 - down, self.fade[3])
    }
}

/// How far a point is inside a rectangle with round corners; below 0 outside.
fn inside(x: f32, y: f32, (left, top, w, h): (f32, f32, f32, f32), round: f32) -> f32 {
    let from = |v: f32, half: f32| (v - half).abs() - half + round;
    let (a, b) = (from(x - left, w / 2.0), from(y - top, h / 2.0));
    round - a.max(0.0).hypot(b.max(0.0)) - a.max(b).min(0.0)
}

/// `u`: one of 1.5's units. `blades`: Xcube 360's stacks at the left and right of the open one, none where a page fills the window.
/// `bg`: the theme's colours, from the top left corner to the bottom right.
pub struct Ground<'a> { pub look: Look, pub bg: &'a [[f32; 4]], pub dark: bool, pub sports: bool, pub u: f32, pub blades: Option<(usize, usize)> }
type Rgb = [f32; 3];
const WHITE: Rgb = [255.0; 3];
fn mix(a: Rgb, b: Rgb, t: f32) -> Rgb { [0, 1, 2].map(|i| a[i] + (b[i] - a[i]) * t) }
impl Ground<'_> {
    /// `t` of the way through the colours.
    fn along(&self, t: f32) -> Rgb {
        let n = self.bg.len() - 1;
        let at = (t * n as f32).clamp(0.0, n as f32);
        let i = (at as usize).min(n - 1);
        let c = |i: usize| [self.bg[i][0], self.bg[i][1], self.bg[i][2]];
        mix(c(i), c(i + 1), at - i as f32)
    }
    /// The page at (x, y) of a window of (w, h); `px`: how wide one of the picture's own points is.
    fn at(&self, x: f32, y: f32, w: f32, h: f32, px: f32) -> Rgb {
        let corner = |x: f32, y: f32| (x * w + y * h) / (w * w + h * h);
        let c = match self.look {
            Look::Friend | Look::Teletext => return self.along(0.0),
            // From the top right corner to the bottom left.
            Look::Q => return self.along(corner(w - x, y)),
            // SportsHub's white words can't lie on Retro's pale sky.
            Look::Retro if self.sports => return self.along(corner(x, y)),
            Look::Retro => return [(0.18, 0.78, 0.35), (0.72, 0.25, 0.3), (0.88, 0.85, 0.28)].into_iter().fold(self.along(y / h), |c, (cx, cy, r)| mix(c, WHITE, 0.6 * (1.0 - (x - w * cx).hypot(y - h * cy) / (w * r)).max(0.0))),
            Look::Xcube => return self.bladed(x, y, w, h, px),
            // From the bottom left corner to the top right.
            Look::Game => return self.along(corner(x, h - y)),
            _ => self.along(corner(x, y)),
        };
        if self.look == Look::Liquid {
            let night = |v: u32| { let c = [(v >> 16) as f32, (v >> 8 & 255) as f32, (v & 255) as f32]; if self.dark { c.map(|v| v * 0.25) } else { c } };
            // How much of the point the shape covers.
            let over = |c: Rgb, inside: f32, v: u32| mix(c, night(v), (inside / px + 0.5).clamp(0.0, 1.0));
            let ball = |r: f32, cx: f32, cy: f32| r * h - (x - cx * w).hypot(y - cy * h);
            let c = over(c, ball(0.34, 0.82, 0.2), 0xFF5FA2);
            let c = over(c, ball(0.22, 0.12, 0.82), 0xFFB347);
            let c = over(c, ball(0.28, 0.55, 0.95), 0x3D8BFF);
            let (rx, ry) = (0.11 * w, 0.09 * h);
            let c = over(c, (1.0 - ((x - 0.41 * w) / rx).hypot((y - 0.14 * h) / ry)) * rx.min(ry), 0x7FF0E0);
            return if self.dark { c } else { c.map(|v| v * 0.88) };
        }
        // And a glow near the top right.
        let far = (x - w * 0.85).hypot(y - h * 0.1) / (w * 0.68);
        mix(c, [120.0, 160.0, 255.0], 0.35 * (1.0 - far).max(0.0))
    }
}

/// XcubeFrame.kt: the green blade between silver ones.
impl Ground<'_> {
    fn bladed(&self, x: f32, y: f32, w: f32, h: f32, px: f32) -> Rgb {
        const RIM: Rgb = [143.0, 148.0, 153.0];
        let u = self.u;
        let (edge, blade, top, round) = (22.0 * u, 34.0 * u, 6.0 * u, 26.0 * u);
        let silver = |t: f32| mix([232.0, 234.0, 236.0], [184.0, 188.0, 192.0], t);
        let over = |c: Rgb, v: Rgb, inside: f32| mix(c, v, (inside / px + 0.5).clamp(0.0, 1.0));
        let line = |c: Rgb, v: Rgb, inside: f32, wide: f32| over(c, v, wide / 2.0 - inside.abs());
        let mut c = [218.0, 221.0, 224.0];
        let (left, right) = self.blades.unwrap_or_default();
        let at = |i: usize, from_right: bool| if from_right { w - edge - blade * (right - i) as f32 - blade } else { edge + blade * i as f32 };
        for (x0, turned) in (0..left).map(|i| (at(i, false), false)).chain((0..right).rev().map(|i| (at(i, true), true))) {
            if x < x0 - 2.0 * u || x > x0 + 2.0 * blade + 2.0 * u { continue; }
            let d = inside(x, y, (x0, top, 2.0 * blade, h - 2.0 * top), round);
            let t = ((x - x0) / (2.0 * blade)).clamp(0.0, 1.0);
            c = line(over(c, silver(if turned { 1.0 - t } else { t }), d), RIM, d, 1.5 * u);
        }
        let (x0, wide) = if self.blades.is_some() { (edge + blade * left as f32, w - 2.0 * edge - blade * (left + right) as f32) } else { (0.0, w) };
        let mut green = self.along(y / h);
        for (cx, cy, r) in [(0.3, 0.35, 0.25), (0.7, 0.6, 0.3), (0.5, 0.9, 0.2)] { green = mix(green, WHITE, 0.25 * (1.0 - (x - x0 - wide * cx).hypot(y - h * cy) / (wide * r)).max(0.0)); }
        if self.blades.is_none() { return green; }
        let d = inside(x, y, (x0, top, wide, h - 2.0 * top), round);
        c = line(over(c, green, d), RIM, d, 1.5 * u);
        let shine = line(c, WHITE, d - 2.0 * u, u);
        mix(c, shine, 0.6)
    }
}

/// Gamestation's three ribbons (WaveBackground.kt): where each begins and ends down one column, `x` 0 to 1 across. Both edges are the same kind of curve.
fn waves(x: f32) -> [(f32, f32, f32, Rgb); 3] {
    let curve = |t: f32, [a, b, c, d]: [f32; 4]| { let s = 1.0 - t; s * s * s * a + 3.0 * s * s * t * b + 3.0 * s * t * t * c + t * t * t * d };
    let (mut lo, mut hi) = (0.0, 1.0);
    for _ in 0..12 { let t = (lo + hi) / 2.0; if curve(t, [0.0, 0.3, 0.6, 1.0]) < x { lo = t } else { hi = t } }
    let mut i = 0.0;
    [(0.42, 0.10, 0x55, [153.0, 217.0, 255.0]), (0.48, 0.14, 0x33, [153.0, 217.0, 255.0]), (0.55, 0.07, 0x22, WHITE)].map(|(y, t, a, c)| {
        let from = y - 0.12 + i * 0.03;
        i += 1.0;
        (curve(lo, [from, y - 0.25, y + 0.15, y - 0.05]), curve(lo, [from + t * 1.4, y - 0.25 + t * 1.6, y + 0.15 + t, y - 0.05 + t]), a as f32 / 255.0, c)
    })
}
/// And its sparkles: x, y (0 to 1), size, how bright. The same ones every time.
fn sparkles() -> Vec<(f32, f32, f32, f32)> {
    let mut seed = 7u32;
    let mut next = || { seed = seed.wrapping_mul(1_664_525).wrapping_add(1_013_904_223); (seed >> 8) as f32 / 16_777_216.0 };
    (0..40).map(|_| (next(), 0.2 + next() * 0.6, 1.0 + next() * 2.0, 0.25 + next() * 0.5)).collect()
}

/// Multiplied by how solid each point is.
pub fn pixels((w, h): (f32, f32), ground: &Ground, video: Option<Hole>) -> SharedPixelBuffer<Rgba8Pixel> { drawn((w, h), ground, video, less(ground.look, video)) }
fn drawn((w, h): (f32, f32), ground: &Ground, video: Option<Hole>, less: f32) -> SharedPixelBuffer<Rgba8Pixel> {
    let n = |v: f32| (v / less).round().max(1.0) as u32;
    let mut out = SharedPixelBuffer::new(n(w), n(h));
    let wide = out.width() as usize;
    let (w, h) = (out.width() as f32 * less, out.height() as f32 * less);
    let game = ground.look == Look::Game;
    let ribbons: Vec<_> = if game { (0..wide).map(|i| waves((i as f32 + 0.5) / wide as f32)).collect() } else { vec![] };
    let dots = if game { sparkles() } else { vec![] };
    for (i, p) in out.make_mut_slice().iter_mut().enumerate() {
        let (x, y) = (((i % wide) as f32 + 0.5) * less, ((i / wide) as f32 + 0.5) * less);
        let mut c = ground.at(x, y, w, h, less);
        if game {
            for (from, to, a, v) in ribbons[i % wide] { c = mix(c, v, a * ((y - from * h).min(to * h - y) / less + 0.5).clamp(0.0, 1.0)); }
            for (dx, dy, r, a) in &dots { let far = y - dy * h; if far.abs() < 6.0 { c = mix(c, WHITE, a * ((r - far.hypot(x - dx * w)) / less + 0.5).clamp(0.0, 1.0)); } }
        }
        let seen = video.map_or(0.0, |v| v.seen(x, y));
        // Whole outside the video: the panel's own tint is there.
        let c = match video { Some(v) if seen > 0.0 => mix(c, WHITE, v.tint), _ => c };
        let a = 1.0 - seen;
        *p = Rgba8Pixel { r: (c[0] * a).round() as u8, g: (c[1] * a).round() as u8, b: (c[2] * a).round() as u8, a: (255.0 * a).round() as u8 };
    }
    out
}

/// The page out of focus, for what lies under a glass panel: a small picture, blurred three times over.
pub fn soft(size: (f32, f32), ground: &Ground) -> SharedPixelBuffer<Rgba8Pixel> {
    const R: i32 = 3;
    let mut out = drawn(size, ground, None, 8.0);
    let (w, h) = (out.width() as i32, out.height() as i32);
    for down in [false, true].repeat(3) {
        let from = out.clone();
        let from = from.as_slice();
        for (i, p) in out.make_mut_slice().iter_mut().enumerate() {
            let (x, y) = (i as i32 % w, i as i32 / w);
            let mut sum = [0u32; 3];
            for k in -R..=R {
                let (x, y) = if down { (x, (y + k).clamp(0, h - 1)) } else { ((x + k).clamp(0, w - 1), y) };
                let c = from[(y * w + x) as usize];
                sum = [sum[0] + c.r as u32, sum[1] + c.g as u32, sum[2] + c.b as u32];
            }
            let [r, g, b] = sum.map(|v| (v / (2 * R as u32 + 1)) as u8);
            *p = Rgba8Pixel { r, g, b, a: 255 };
        }
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;
    const BLUE: Ground = Ground { look: Look::Glass, bg: &[[10.0, 23.0, 83.0, 1.0], [26.0, 57.0, 166.0, 1.0], [52.0, 89.0, 202.0, 1.0]], dark: false, sports: false, u: 1.0, blades: None };
    fn at(p: &SharedPixelBuffer<Rgba8Pixel>, x: u32, y: u32) -> [u8; 4] { let p = p.as_slice()[(y * p.width() + x) as usize]; [p.r, p.g, p.b, p.a] }

    #[test] fn the_page_runs_from_dark_to_light() {
        let p = pixels((1920.0, 1080.0), &BLUE, None);
        assert_eq!((p.width(), p.height()), (480, 270));
        assert!(p.as_slice().iter().all(|p| p.a == 255));
        let near = |a: [u8; 4], b: [u8; 3]| a.iter().zip(b).all(|(a, b)| a.abs_diff(b) < 4);
        assert!(near(at(&p, 0, 0), [0x0A, 0x17, 0x53]), "{:?}", at(&p, 0, 0));
        // 1.5's own picture, at the bottom right.
        assert!(near(at(&p, 479, 269), [0x37, 0x5D, 0xCD]), "{:?}", at(&p, 479, 269));
    }
    #[test] fn the_video_shows_and_fades() {
        let p = pixels((1920.0, 1080.0), &BLUE, Some(Hole::corner(860.0, 1060.0, 600.0)));
        assert_eq!(at(&p, 470, 20)[3], 0, "the picture itself");
        assert_eq!((at(&p, 214, 20)[3], at(&p, 470, 150)[3]), (255, 255), "beside and under it");
        assert!(at(&p, 216, 20)[3] > 240 && at(&p, 470, 149)[3] > 240, "no hard edge");
        let middle = at(&p, 275, 20);
        assert!((90..165).contains(&middle[3]) && middle[2] <= middle[3], "{middle:?}");
    }
    #[test] fn a_box_shows_the_video_inside_it_only() {
        let at_hole = |fade| pixels((1920.0, 1080.0), &BLUE, Some(Hole::boxed((1000.0, 200.0, 640.0, 360.0), fade)));
        let (soft, hard) = (at_hole(true), at_hole(false));
        for p in [&soft, &hard] {
            assert_eq!((at(p, 340, 90)[3], at(p, 248, 90)[3], at(p, 412, 90)[3], at(p, 340, 48)[3], at(p, 340, 142)[3]), (0, 255, 255, 255, 255));
        }
        assert!(at(&soft, 270, 90)[3] > 100 && at(&hard, 270, 90)[3] == 0, "only one is faded");
    }
    #[test] fn a_frame_has_round_corners() {
        let p = pixels((1920.0, 1080.0), &BLUE, Some(Hole::framed((1000.0, 200.0, 640.0, 360.0), 20.0)));
        assert_eq!([(660, 190), (501, 190), (660, 101), (501, 101), (498, 190), (818, 278)].map(|(x, y)| at(&p, x, y)[3]), [0, 0, 0, 255, 255, 255]);
    }
    #[test] fn each_theme_has_its_own() {
        let of = |look, dark| { let mut s = imd_core::settings::Settings::default(); s.set("theme", crate::look::THEMES.iter().find(|t| t.2 == look).unwrap().0); (look, crate::look::colours(&s).bg, dark) };
        let draw = |(look, bg, dark): &(Look, Vec<[f32; 4]>, bool)| pixels((1920.0, 1080.0), &Ground { look: *look, bg, dark: *dark, sports: false, u: 2.0, blades: Some((1, 5)) }, None);
        let flat = draw(&of(Look::Friend, false));
        assert_eq!(at(&flat, 0, 0), at(&flat, 479, 269));
        assert_eq!(at(&draw(&of(Look::Teletext, false)), 200, 20), [0, 0, 0, 255]);
        let q = draw(&of(Look::Q, false));
        assert!(at(&q, 479, 0)[2] > at(&q, 0, 269)[2] + 30, "light at the top right");
        let glass = of(Look::Liquid, false);
        let day = draw(&glass);
        assert_eq!((day.width(), at(&day, 787, 108)), (960, [224, 84, 143, 255]), "in the pink ball");
        assert!(at(&draw(&of(Look::Liquid, true)), 787, 108)[0] < 70);
        // Across the pink ball's edge: a step in the page itself, none under a panel.
        let g = Ground { look: glass.0, bg: &glass.1, dark: false, sports: false, u: 1.0, blades: None };
        let soft = soft((1920.0, 1080.0), &g);
        let jump = |p: &SharedPixelBuffer<Rgba8Pixel>| (1..p.width()).map(|x| at(p, x, p.height() / 5)[0].abs_diff(at(p, x - 1, p.height() / 5)[0])).max().unwrap();
        assert!(jump(&day) > 4 * jump(&soft), "{} {}", jump(&day), jump(&soft));
    }
    #[test] fn the_last_three_have_their_shapes() {
        let of = |id: &str, sports| { let mut s = imd_core::settings::Settings::default(); s.set("theme", id); let c = crate::look::colours(&s); let c = if sports { c.dark_page() } else { c.bg }; pixels((1920.0, 1080.0), &Ground { look: crate::look::look(&s), bg: &c, dark: false, sports, u: 2.0, blades: Some((1, 5)) }, None) };
        let sky = of("CELESTIAL_RETRO", false);
        assert!(at(&sky, 86, 210)[0] > at(&sky, 240, 10)[0].saturating_add(30), "a cloud");
        assert!(at(&of("CELESTIAL_RETRO", true), 86, 210)[0] < 200);
        let x = of("XCUBE_180", false);
        let green = |p: [u8; 4]| p[1] > p[0] && p[1] as i32 > p[2] as i32 + 40;
        // One blade at the left ends at 112 of 1920, five at the right begin at 1536; the picture is half as wide.
        assert_eq!([30, 50, 62, 760, 775, 900].map(|i| green(at(&x, i, 270))), [false, false, true, true, false, false]);
        assert!(!green(at(&x, 57, 7)), "its corner is round");
        let wave = of("GAMESTATION", false);
        let step = (1..540).map(|y| at(&wave, 700, y)[1].abs_diff(at(&wave, 700, y - 1)[1])).max().unwrap();
        assert!(step > 15, "a ribbon's edge: {step}");
    }
    #[test] fn no_window_is_no_trouble() { assert_eq!(pixels((0.0, 0.0), &BLUE, Some(Hole::corner(0.0, 0.0, 0.0))).width(), 1); }
}
