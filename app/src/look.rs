//! Appearance: 1.5's themes and choices, turned into what the screens draw with.
use crate::tr::tr;
use crate::{Grid, Look, Page, TabLook, Theme, live::put, ui::App};
use imd_core::settings::Settings;
use slint::{Color, ComponentHandle, ModelRc, VecModel};
use std::rc::Rc;

/// Red, green, blue and how solid, 0 to 255 and 0 to 1.
type Paint = [f32; 4];
const BLACK: Paint = [0.0, 0.0, 0.0, 1.0];
const WHITE: Paint = [255.0, 255.0, 255.0, 1.0];
pub fn mix(a: Paint, b: Paint, t: f32) -> Paint { [0, 1, 2, 3].map(|i| a[i] + (b[i] - a[i]) * t) }
/// 0xAARRGGBB, as 1.5 writes them.
pub const fn argb(v: u32) -> Paint { [(v >> 16 & 255) as f32, (v >> 8 & 255) as f32, (v & 255) as f32, (v >> 24) as f32 / 255.0] }
const fn rgb(v: u32) -> Paint { argb(0xFF000000 | v) }
fn see(c: Paint, alpha: f32) -> Paint { [c[0], c[1], c[2], alpha] }
fn colour(c: Paint) -> Color { Color::from_argb_u8((c[3] * 255.0).round() as u8, c[0].round() as u8, c[1].round() as u8, c[2].round() as u8) }
/// How light a colour looks, 0 to 1.
fn light(c: Paint) -> f32 { let l = |v: f32| { let v = v / 255.0; if v <= 0.04045 { v / 12.92 } else { ((v + 0.055) / 1.055).powf(2.4) } }; 0.2126 * l(c[0]) + 0.7152 * l(c[1]) + 0.0722 * l(c[2]) }

/// 1.5's themes, in its order: name in backups, name shown.
pub const THEMES: [(&str, &str, Look); 10] = [("CELESTIAL_GLASS", "Celestial Glass", Look::Glass), ("CELESTIAL_STREAM", "Celestial Stream", Look::Stream), ("CELESTIAL_Q", "Celestial Q", Look::Q), ("CELESTIAL_PLUS", "Celestial +", Look::Plus),
    ("CELESTIAL_RETRO", "Celestial Retro", Look::Retro), ("TV_FRIEND", "TV Friend", Look::Friend), ("TELETEXT", "Teletext", Look::Teletext), ("LIQUID_GLASS", "Liquid Glass", Look::Liquid), ("XCUBE_180", "Xcube 360", Look::Xcube), ("GAMESTATION", "Gamestation", Look::Game)];
fn theme(s: &Settings) -> usize { THEMES.iter().position(|t| t.0 == s.word("theme")).unwrap_or(0) }
pub fn look(s: &Settings) -> Look { THEMES[theme(s)].2 }
pub fn theme_name(s: &Settings) -> &'static str { THEMES[theme(s)].1 }
/// The themes with a Home page. Celestial Q has its own in 1.5, with fewer rows; here it is the others'.
pub fn has_home(l: Look) -> bool { matches!(l, Look::Glass | Look::Stream | Look::Liquid | Look::Friend | Look::Q) }
/// Glass and its kin: rows, header size, a docked list.
pub fn glassy(l: Look) -> bool { matches!(l, Look::Glass | Look::Stream | Look::Liquid) }
/// Those that take a colour; the others are theirs by design.
pub fn colourable(l: Look) -> bool { glassy(l) || matches!(l, Look::Game | Look::Friend) }
/// Another theme: this one's colour, mode, rows, header and fade are kept for when it is back.
pub fn set_theme(s: &mut Settings, to: &str) {
    const KEPT: [&str; 5] = ["themeColour", "themeDark", "guideRows", "headerSize", "previewFade"];
    let was = THEMES[theme(s)].0;
    if was == to { return; }
    let mut looks = s.names("themeLooks");
    looks.insert(was.into(), format!("{};{};{};{};{}", s.word("themeColour"), s.on("themeDark"), s.num("guideRows"), s.word("headerSize"), s.on("previewFade")).into());
    let v: Vec<String> = looks.remove(to).and_then(|v| v.as_str().map(|v| v.split(';').map(Into::into).collect())).unwrap_or_default();
    s.set("themeLooks", looks);
    s.set("theme", to);
    s.reset(&KEPT);
    for (k, v) in KEPT.iter().zip(v) {
        match *k { "themeDark" | "previewFade" => if let Ok(b) = v.parse::<bool>() { s.set(k, b) }, "guideRows" => if let Ok(n) = v.parse::<i64>() { s.set(k, n) }, _ => s.set(k, v) }
    }
}

/// Name in backups, name shown, Celestial Glass's three colours from dark to light, and Liquid Glass's two.
pub const COLOURS: [(&str, &str, [u32; 3], [u32; 2]); 7] = [
    ("DEFAULT", "Default", [0x0A1753, 0x1A39A6, 0x3459CA], [0x0FB5BA, 0x7A3CF0]), ("PURPLE", "Purple", [0x22104F, 0x4B21A0, 0x6E45C8], [0x9B3CF0, 0xF03C9B]), ("TEAL", "Teal", [0x06323A, 0x0D6F7A, 0x1C9AA0], [0x0FB5BA, 0x0F5FBA]),
    ("GREEN", "Green", [0x0A3318, 0x1A6E35, 0x2F9752], [0x2FBF71, 0x0F9AB5]), ("RED", "Red", [0x420A12, 0x8C1A2A, 0xB43544], [0xF0563C, 0xB03CF0]), ("GRAPHITE", "Graphite", [0x12151C, 0x29303B, 0x444E5E], [0x5A6478, 0x262B38]),
    ("CUSTOM", "Custom", [0x0A1753, 0x1A39A6, 0x3459CA], [0x0FB5BA, 0x7A3CF0]),
];
/// "#E5A00D" or "e5a00d".
pub fn hex(s: &str) -> Option<u32> { let s = s.trim().trim_start_matches('#'); (s.len() == 6 && s.is_ascii()).then(|| u32::from_str_radix(s, 16).ok()).flatten() }
/// Accent, background, text and accent text as typed; none = the theme's own.
pub fn custom(s: &Settings) -> [Option<u32>; 4] { let l: Vec<_> = s.word("customColours").split(',').map(hex).collect(); [0, 1, 2, 3].map(|i| l.get(i).copied().flatten()) }

/// One theme's colours (Themes.kt): `bg` the page's from its top left corner, `film` the page behind films, series and Settings.
#[derive(Clone, Debug, PartialEq)]
pub struct Colours { pub bg: Vec<Paint>, panel: Paint, cell: Paint, dim: Paint, focus: Paint, on_focus: Paint, accent: Paint, text: Paint, muted: Paint, film: Paint, card: Paint }

impl Colours { /// What lies behind SportsHub where the page itself is pale.
    pub fn dark_page(&self) -> Vec<Paint> { vec![self.film, self.cell] } }

/// How far Theme Mode › Dark takes a colour to black. The darkest by less, or it would read as black.
const PULL: f32 = 0.75;
const PULL_DEEP: f32 = 0.5;

fn base(l: Look) -> Colours {
    let c = |bg: &[u32], [panel, cell, dim, focus, on_focus, accent, text, muted, film, card]: [u32; 10]| Colours { bg: bg.iter().map(|v| argb(*v)).collect(), panel: argb(panel), cell: argb(cell), dim: argb(dim), focus: argb(focus), on_focus: argb(on_focus), accent: argb(accent), text: argb(text), muted: argb(muted), film: argb(film), card: argb(card) };
    match l {
        Look::Glass | Look::Stream => c(&[0xFF0A1753, 0xFF1A39A6, 0xFF3459CA], [0xF0071040, 0x8C3F63CF, 0x59365ABD, 0xFFEEF3FF, 0xFF0A1753, 0xFFE5A00D, 0xFFFFFFFF, 0x9EFFFFFF, 0xFF0A1440, 0xFF16245E]),
        Look::Plus => c(&[0xFF2C64D8, 0xFF3F7BEA], [0xFF1A3696, 0xFF2550C8, 0xFF2F5BD4, 0xFFF2C94C, 0xFF0A1A5C, 0xFFE5A00D, 0xFFFFFFFF, 0xB3FFFFFF, 0xFF173A9E, 0xFF2550C8]),
        Look::Retro => c(&[0xFFB9D3F2, 0xFFE6F0FB], [0xFF15257A, 0xFF1F3FBF, 0xFF2546C8, 0xFFFFCC33, 0xFF15257A, 0xFFE5A00D, 0xFFFFFFFF, 0xFF8FA6D9, 0xFF15257A, 0xFF1F3FBF]),
        Look::Liquid => c(&[0xFF0FB5BA, 0xFF7A3CF0], [0x2EFFFFFF, 0x26FFFFFF, 0x1AFFFFFF, 0xE6FFFFFF, 0xFF1A1440, 0xFFFFB347, 0xFFFFFFFF, 0xB3FFFFFF, 0xFF2A2A6A, 0x26FFFFFF]),
        Look::Xcube => c(&[0xFF2E8B1E, 0xFF5DBB3A, 0xFF7BD34A], [0xCC1F6A14, 0x00000000, 0x26FFFFFF, 0xFFE8F5D8, 0xFF1A3A0E, 0xFFE9D58A, 0xFFFFFFFF, 0xCCFFFFFF, 0xFF2E8B1E, 0x33FFFFFF]),
        Look::Teletext => c(&[0xFF000000, 0xFF000000], [0xFF000000, 0xFF0000AA, 0xFF00005A, 0xFFFFFF00, 0xFF000000, 0xFF00FFFF, 0xFFFFFFFF, 0xFF00FFFF, 0xFF000000, 0xFF0000AA]),
        Look::Friend => friend(c(&[], [0, 0, 0, 0xFFEEF3FF, 0, 0xFF8FA2FF, 0xFFFFFFFF, 0xFFB4B9D9, 0, 0]), rgb(0x0A1753), rgb(0x1A39A6), rgb(0x3459CA)),
        Look::Q => c(&[0xFF1A63D6, 0xFF0C3FA8], [0xFF0B3A9C, 0x00000000, 0xFF3B7FE6, 0xFFEEF3FF, 0xFF0C3FA8, 0xFF7FC4FF, 0xFFFFFFFF, 0xCCFFFFFF, 0xFF1450C2, 0xFF1F5ACB]),
        Look::Game => c(&[0xFF0B2A5A, 0xFF0E5C8C], [0xF00B2A5A, 0x26FFFFFF, 0x14FFFFFF, 0xFFFFFFFF, 0xFF0B2A5A, 0xFF99D9FF, 0xFFFFFFFF, 0x8CFFFFFF, 0xFF0B2A5A, 0x26FFFFFF]),
    }
}
/// TV Friend from a dark, middle and light colour: a flat page between the first two, its rows lighter.
fn friend(t: Colours, d: Paint, m: Paint, l: Paint) -> Colours {
    let page = mix(d, m, 0.4);
    let cell = mix(mix(page, l, 0.35), WHITE, 0.07);
    Colours { bg: vec![page, mix(d, m, 0.55)], panel: page, cell, dim: mix(mix(page, l, 0.25), WHITE, 0.05), on_focus: d, film: page, card: cell, ..t }
}
/// Celestial Glass's from its three.
fn glass(t: Colours, d: Paint, m: Paint, l: Paint) -> Colours {
    Colours { cell: see(mix(l, WHITE, 0.08), 0.55), dim: see(l, 0.35), panel: see(mix(d, BLACK, 0.25), 0.94), film: mix(d, BLACK, 0.1), card: mix(d, m, 0.35), bg: vec![d, m, l], ..t }
}

fn colours_of(l: Look, colour: &str, dark: bool, own: [Option<u32>; 4]) -> Colours {
    let base = base(l);
    if colour == "CUSTOM" { return with_custom(l, colours_of(l, "DEFAULT", dark, own), own, dark); }
    let picked = COLOURS.iter().find(|c| c.0 == colour).unwrap_or(&COLOURS[0]);
    let usual = picked.0 == "DEFAULT";
    if usual && !dark { return base; }
    let pull = |c: Paint, by: f32| if dark { mix(c, BLACK, by) } else { c };
    let [d, m, h] = [(0, PULL_DEEP), (1, PULL), (2, PULL)].map(|(i, by)| pull(rgb(picked.2[i]), by));
    match l {
        Look::Glass | Look::Stream => Colours { on_focus: d, ..glass(base, d, m, h) },
        Look::Friend => friend(base, d, m, h),
        // Dark: films fade into this, and the light one's indigo would be a bright band.
        Look::Liquid => { let bg: Vec<_> = picked.3.iter().map(|c| pull(rgb(*c), PULL)).collect(); Colours { film: if dark { mix(bg[0], bg[1], 0.5) } else { base.film }, bg, ..base } }
        Look::Game => { let [d, m] = if usual { [0x0B2A5A, 0x0E5C8C] } else { [picked.2[0], picked.2[1]] }.map(|c| pull(rgb(c), PULL)); Colours { bg: vec![d, m], panel: see(d, 0.94), on_focus: d, film: d, ..base } }
        Look::Q => Colours { bg: base.bg.iter().map(|c| pull(*c, PULL)).collect(), panel: pull(base.panel, PULL), dim: pull(base.dim, 0.4), on_focus: pull(base.on_focus, 0.5), film: pull(base.film, PULL), card: pull(base.card, 0.6), ..base },
        _ => base,
    }
}
/// The colours typed, over the theme's own.
fn with_custom(l: Look, mut t: Colours, [accent, page, text, ink]: [Option<u32>; 4], dark: bool) -> Colours {
    if let Some(b) = page {
        let b = if dark { mix(rgb(b), BLACK, PULL) } else { rgb(b) };
        let (d, h) = (mix(b, BLACK, 0.55), mix(b, WHITE, 0.15));
        t = match l {
            Look::Glass | Look::Stream => glass(t, d, b, h),
            Look::Friend => friend(t, d, b, h),
            Look::Liquid => Colours { bg: vec![b, mix(b, BLACK, 0.45)], film: d, ..t },
            _ => { let d = mix(b, BLACK, 0.45); Colours { bg: vec![d, b], panel: see(d, 0.94), film: d, ..t } }
        };
    }
    if let Some(c) = accent { (t.focus, t.accent) = (rgb(c), rgb(c)); }
    if let Some(c) = ink { t.on_focus = rgb(c); }
    if let Some(c) = text { (t.text, t.muted) = (rgb(c), see(rgb(c), 0.62)); }
    t
}
pub fn colours(s: &Settings) -> Colours { colours_of(look(s), s.word("themeColour"), s.on("themeDark"), custom(s)) }
/// Behind menus and questions: navy, or the darkest of the page's own once those were changed.
fn menu(l: Look, c: &Colours) -> Paint { if c.bg == base(l).bg { rgb(0x101A3A) } else { mix(*c.bg.iter().min_by(|a, b| light(**a).total_cmp(&light(**b))).unwrap_or(&BLACK), BLACK, 0.4) } }
/// The logo with dark letters: on pages where white ones can't be read.
fn dark_logo(l: Look, c: &Colours) -> bool {
    matches!(l, Look::Liquid | Look::Retro) && light(c.bg[0]) > 0.1 || l != Look::Retro && [c.bg[0], c.bg[c.bg.len() / 2]].iter().any(|c| light(*c) > 0.5)
}

/// How a theme draws the guide's rows (GridStyle), in 1.5's units.
fn grid(l: Look, rows: i64) -> Grid {
    let g = Grid { gap: 4.0, name: 195.0, minute: 5.9, weight: 500, round: true, lit: colour(argb(0x8C7891AA)), lit_ink: colour(WHITE), head: colour(WHITE), hour: Color::default(), ..Default::default() };
    let on = |lit: u32, ink: u32| (colour(rgb(lit)), colour(rgb(ink)));
    match l {
        Look::Glass | Look::Stream | Look::Game => Grid { gap: if rows > 5 { 2.0 } else { 4.0 }, ..g },
        Look::Liquid => Grid { gap: if rows > 5 { 2.0 } else { 4.0 }, minute: 5.75, lit: colour(argb(0x59FFFFFF)), ..g },
        Look::Friend => Grid { gap: 6.0, name: 230.0, lit: colour(argb(0x40FFFFFF)), ..g },
        Look::Xcube => { let (lit, lit_ink) = on(0xE8F5D8, 0x1A3A0E); Grid { gap: 0.0, name: 200.0, minute: 6.0, rules: true, round: false, lit, lit_ink, ..g } }
        Look::Plus => { let (lit, lit_ink) = on(0xF2C94C, 0x0A1A5C); Grid { gap: 3.0, name: 215.0, minute: 7.75, weight: 600, boxed: true, first: true, arrows: true, round: false, lit, lit_ink, ..g } }
        Look::Retro => { let (lit, lit_ink) = on(0xFFCC33, 0x15257A); Grid { gap: 3.0, name: 180.0, minute: 7.5, weight: 700, boxed: true, first: true, arrows: true, round: false, lit, lit_ink, head: lit_ink, hour: lit_ink, ..g } }
        Look::Teletext => { let (lit, lit_ink) = on(0xFFFF00, 0); Grid { gap: 2.0, name: 200.0, minute: 6.0, boxed: true, first: true, round: false, lit, lit_ink, head: lit, hour: lit, ..g } }
        Look::Q => Grid { gap: 0.0, name: 188.0, minute: 5.2, rules: true, sky: true, round: false, lit: colour(rgb(0x0A1C6B)), ..g },
    }
}
/// Each theme's own lettering; the TV's usual one is Roboto.
fn font(l: Look, picked: &str) -> &'static str {
    match l { Look::Teletext => "Bedstead", _ if picked == "DOSIS" => "Dosis", Look::Glass | Look::Stream | Look::Liquid | Look::Friend | Look::Q => "Inter", _ => "Roboto" }
}

pub fn title_scale(size: &str) -> f32 { match size { "MEDIUM" => 0.85, "SMALL" => 0.72, _ => 1.0 } }
fn text_scale(size: &str) -> f32 { match size { "XLARGE" => 1.2, "LARGE" => 1.1, "SMALL" => 0.88, _ => 1.0 } }
fn width_scale(size: &str) -> f32 { match size { "SMALL" => 0.8, "LARGE" => 1.5, "XLARGE" => 2.0, _ => 1.0 } }
fn logo_scale(size: &str) -> f32 { match size { "SMALL" => 0.7, "LARGE" => 1.35, "XLARGE" => 1.8, _ => 1.0 } }

/// How much higher the guide starts under a smaller header, in 1.5's units.
pub fn shift(header: &str) -> f32 { match header { "MEDIUM" => 70.0, "SMALL" => 130.0, _ => 0.0 } }
/// The room for the times and the rows on 1.5's screen, at the large header.
fn room(l: Look) -> f32 { if l == Look::Liquid { 194.0 } else { 222.0 } }
/// The numbers of rows offered: 5 to 9, more of them under a smaller header.
pub fn rows_offered(l: Look, header: &str) -> Vec<i64> { let f = (room(l) + shift(header)) / room(l); ((5.0 * f).round() as i64..=(9.0 * f).round() as i64).collect() }
fn rows(s: &Settings) -> i64 { let o = rows_offered(look(s), s.word("headerSize")); s.num("guideRows").clamp(o[0], o[o.len() - 1]) }
/// From one row to the next. Glass and its kin: so that as many as picked fill the room under the times. The others' own.
pub fn row_height(s: &Settings) -> f32 {
    match look(s) {
        Look::Friend => 41.0, Look::Plus => 33.0, Look::Retro => 30.0, Look::Teletext => 35.0, Look::Q => 36.0, Look::Xcube => 30.0, Look::Game => 46.0,
        // Five at the large header: 40, as the guide has always been here. Liquid's panel takes some of the room.
        l => ((room(l) - if l == Look::Liquid { 47.0 } else { 22.0 } + shift(s.word("headerSize"))) / rows(s) as f32).min(48.0),
    }
}
/// Another header: the rows keep their place among those offered.
pub fn set_header(s: &mut Settings, to: &str) {
    let l = look(s);
    let was = rows_offered(l, s.word("headerSize"));
    let at = was.iter().position(|n| *n == s.num("guideRows")).unwrap_or(0);
    let now = rows_offered(l, to);
    s.set("guideRows", now[(at as f32 * (now.len() - 1) as f32 / (was.len() - 1) as f32).round() as usize]);
    s.set("headerSize", to);
}

/// 1.5's names for the tabs, what they say, and the page here.
pub const TABS: [(&str, &str, Page); 8] = [("HOME", "Home", Page::Home), ("LIVE", "Live", Page::Live), ("MOVIES", "Movies", Page::Movies), ("SERIES", "Series", Page::Series),
    ("RECORDINGS", "Recordings", Page::Recordings), ("SPORTS", "SportsHub", Page::Sports), ("SEARCH", "Search", Page::Search), ("SETTINGS", "Settings", Page::Settings)];
/// Every tab's place in [`TABS`], in the order picked; one the order doesn't name goes right after the one before it.
pub fn order(s: &Settings) -> Vec<usize> {
    let mut out: Vec<usize> = vec![];
    for n in s.words("topMenuOrder") { if let Some(i) = TABS.iter().position(|t| t.0 == n) && !out.contains(&i) { out.push(i); } }
    for i in 0..TABS.len() { if !out.contains(&i) { let at = if i == 0 { 0 } else { out.iter().position(|&x| x == i - 1).map_or(0, |p| p + 1) }; out.insert(at, i); } }
    out
}
/// Celestial Q calls Live what its box does.
pub fn tab_name(s: &Settings, i: usize) -> String {
    let usual = if TABS[i].0 == "LIVE" && look(s) == Look::Q { "TV Guide" } else { TABS[i].1 };
    s.names("topMenuNames").get(TABS[i].0).and_then(|v| v.as_str()).filter(|n| !n.is_empty()).unwrap_or(usual).into()
}
/// The pages the bar shows, in order.
pub fn tabs(s: &Settings) -> Vec<(usize, Page)> {
    let hidden = s.words("topMenuHidden");
    order(s).into_iter().map(|i| (i, TABS[i].2)).filter(|(i, p)| match p { Page::Settings => true, Page::Sports | Page::Recordings if s.on("simpleMode") => false, Page::Home => s.on("homeOn") && has_home(look(s)), Page::Movies | Page::Series if !s.vod_tabs => false, Page::Sports if !s.sports_tab => false, Page::Recordings if !s.on("recordingOn") => false, _ => !hidden.iter().any(|h| h == TABS[*i].0) }).collect()
}

/// Channel Tiles are Glass's and its kin's.
pub fn tiled(s: &Settings) -> bool { s.on("channelTiles") && glassy(look(s)) }
pub fn apply(a: &Rc<App>) {
    let (w, s) = (a.win(), a.settings());
    let t = w.global::<Theme>();
    let (l, c) = (look(&s), colours(&s));
    let own = if s.word("themeColour") == "CUSTOM" { custom(&s) } else { [None; 4] };
    t.set_look(l);
    t.set_font(font(l, s.word("appFont")).into());
    let mut g = grid(l, rows(&s));
    if g.hour == Color::default() { g.hour = colour(c.muted); }
    t.set_grid(g);
    t.set_deep(colour(c.bg[0]));
    t.set_light(colour(c.bg[c.bg.len() - 1]));
    t.set_panel(colour(if l == Look::Liquid && s.on("themeDark") { argb(0x3DFFFFFF) } else { c.panel }));
    t.set_cell(colour(c.cell));
    t.set_cell_dim(colour(c.dim));
    t.set_film(colour(c.film));
    if l != Look::Game { w.set_cross(false); }
    t.set_ground(if matches!(l, Look::Liquid | Look::Xcube) { Color::default() } else { colour(c.film) });
    t.set_card(colour(c.card));
    t.set_menu(colour(menu(l, &c)));
    t.set_accent(colour(c.accent));
    t.set_focus(colour(c.focus));
    t.set_on_focus(colour(c.on_focus));
    // Teletext's is its yellow everywhere.
    t.set_mark(colour(if l == Look::Teletext { c.focus } else { own[0].map_or(WHITE, rgb) }));
    t.set_on_mark(colour(own[3].map_or(if own[0].is_some() { c.on_focus } else { BLACK }, rgb)));
    t.set_text(colour(c.text));
    t.set_muted(colour(c.muted));
    t.set_dark_logo(dark_logo(l, &c));
    t.set_title_k(title_scale(s.word("titleSize")));
    t.set_film_k(title_scale(s.word("vodTitleSize")));
    t.set_guide_k(text_scale(s.word("epgTextSize")));
    t.set_name_k(width_scale(s.word("channelWidth")));
    t.set_logo_k(logo_scale(s.word("logoSize")));
    t.set_scroll_wait(s.num("descScrollSec") * 1000);
    t.set_logo_even(s.on("logoEven"));
    t.set_logo_left(s.on("logoLeft"));
    t.set_row(row_height(&s));
    t.set_wrapped(s.on("multiLineGuide"));
    t.set_mark_playing(s.on("markPlaying"));
    t.set_live_tag(s.on("showLiveBadge"));
    let header = if glassy(l) { s.word("headerSize") } else { "LARGE" };
    w.set_header_size(match header { "MEDIUM" => 1, "SMALL" => 2, _ => 0 });
    w.set_header_shift(shift(header));
    w.set_tiled(tiled(&s));
    w.set_preview_fade(s.on("previewFade"));
    w.set_menu_dim(s.word("topMenuDim") == "STRONG");
    w.set_nav_hints(s.on("showNavHints"));
    w.set_menu_hides(s.on("autoHideMenu"));
    let style = s.word("topMenuStyle");
    let l: Vec<TabLook> = tabs(&s).into_iter().map(|(i, page)| TabLook { page, name: tr(&tab_name(&s, i)).into(), icon: style != "NAME", named: style != "ICON" && (style == "NAME" || !matches!(page, Page::Search | Page::Settings)) }).collect();
    thread_local! { static SHOWN: Rc<VecModel<TabLook>> = Default::default(); }
    SHOWN.with(|m| { put(m, l); w.set_tabs(ModelRc::from(m.clone())); });
    crate::page(&w);
    a.vod.sized(a);
}

/// The date beside the clock.
pub fn date(t: chrono::DateTime<chrono::Local>, format: &str) -> String {
    let f = match format { "MD" => "%a %-m/%-d", "DMY" => "%a %d/%m/%y", "MDY" => "%a %m/%d/%y", "D_MON" => "%a %-d %b", "MON_D" => "%a %b %-d", "D_MON_Y" => "%a %-d %b %Y", "ISO" => "%a %Y-%m-%d", "FULL" => "%A %-d %B %Y", _ => "%a %-d/%-m" };
    crate::tr::date(&t, f)
}

#[cfg(test)]
mod tests {
    use super::*;
    fn with(l: &[(&str, serde_json::Value)]) -> Settings { let mut s = Settings::default(); for (k, v) in l { s.set(k, v.clone()); } s }

    #[test] fn the_usual_rows_are_the_guide_s_own_and_a_smaller_header_offers_more() {
        assert_eq!(row_height(&Settings::default()), 40.0);
        let offered = |h| rows_offered(Look::Glass, h);
        assert_eq!((offered("LARGE"), offered("MEDIUM"), offered("SMALL")), ((5..=9).collect(), (7..=12).collect(), (8..=14).collect::<Vec<i64>>()));
        let mut s = with(&[("guideRows", 9.into())]);
        set_header(&mut s, "SMALL");
        assert_eq!((s.num("guideRows"), s.word("headerSize")), (14, "SMALL"));
        set_header(&mut s, "LARGE");
        assert_eq!(s.num("guideRows"), 9);
        // A box's number that this header doesn't have.
        assert_eq!(row_height(&with(&[("guideRows", 400.into())])), 200.0 / 9.0);
    }
    #[test] fn tabs_follow_the_order_and_what_is_hidden() {
        let shown = |s: &Settings| tabs(s).into_iter().map(|t| TABS[t.0].0).collect::<Vec<_>>().join(" ");
        assert_eq!(shown(&Settings::default()), "HOME LIVE MOVIES SERIES SPORTS SEARCH SETTINGS");
        assert_eq!(shown(&with(&[("topMenuOrder", serde_json::json!(["SPORTS", "NEW", "LIVE", "SPORTS"]))])), "HOME SPORTS SEARCH SETTINGS LIVE MOVIES SERIES");
        // Settings can't be hidden, or nobody could bring the others back.
        assert_eq!(shown(&with(&[("topMenuHidden", serde_json::json!(["SETTINGS", "SEARCH"]))])), "HOME LIVE MOVIES SERIES SPORTS SETTINGS");
        assert_eq!(shown(&Settings { vod_tabs: false, sports_tab: false, ..with(&[("homeOn", false.into())]) }), "LIVE SEARCH SETTINGS");
        assert_eq!((tab_name(&with(&[("topMenuNames", serde_json::json!({"LIVE": "Telly"}))]), 1), tab_name(&with(&[("topMenuNames", serde_json::json!({"LIVE": ""}))]), 1)), ("Telly".into(), "Live".into()));
    }
    const ALL: [Look; 10] = [Look::Glass, Look::Stream, Look::Q, Look::Plus, Look::Retro, Look::Friend, Look::Teletext, Look::Liquid, Look::Xcube, Look::Game];
    const NONE: [Option<u32>; 4] = [None; 4];
    #[test] fn colours_are_read_and_darkened() {
        assert_eq!((hex("#E5A00D"), hex("e5a00d"), hex("red"), hex("ééé")), (Some(0xE5A00D), Some(0xE5A00D), None, None));
        assert_eq!(colours(&Settings::default()).bg[0], rgb(0x0A1753));
        assert_eq!(colours(&with(&[("themeColour", "GREEN".into()), ("themeDark", true.into())])).bg[0], [5.0, 25.5, 12.0, 1.0]);
        let own = with(&[("themeColour", "CUSTOM".into()), ("customColours", ",101010,,".into())]);
        assert_eq!((colours(&own).bg[1], custom(&own)[0]), (rgb(0x101010), None));
        assert_eq!(colours(&with(&[("themeColour", "CUSTOM".into())])), colours(&Settings::default()));
    }
    /// 1.5's ThemesTest.
    #[test] fn themes_take_the_colours_that_1_5_gives_them() {
        for l in ALL {
            let usual = base(l);
            assert!(usual.bg.len() >= 2);
            assert_eq!(menu(l, &usual), rgb(0x101A3A));
            for c in COLOURS.iter().filter(|c| !matches!(c.0, "DEFAULT" | "CUSTOM")) {
                let (day, night) = (colours_of(l, c.0, false, NONE), colours_of(l, c.0, true, NONE));
                assert_eq!(day.bg != usual.bg, colourable(l), "{l:?} {}", c.0);
                assert_eq!(menu(l, &day) != rgb(0x101A3A), colourable(l));
                let sum = |c: &Colours| c.bg.iter().map(|c| c[0] + c[1] + c[2]).sum::<f32>();
                if colourable(l) || l == Look::Q { assert!(sum(&night) < sum(&day) && night.bg.iter().all(|c| c[3] == 1.0)); } else { assert_eq!(day, night); }
                assert_eq!(dark_logo(l, &day), matches!(l, Look::Liquid | Look::Retro), "{l:?} {}", c.0);
                assert!(l == Look::Retro || !dark_logo(l, &night));
            }
        }
        assert_eq!(colours_of(Look::Game, "CUSTOM", false, NONE), base(Look::Game));
        let own = colours_of(Look::Game, "CUSTOM", false, [Some(0xE5A00D), Some(0x6A1020), None, None]);
        assert_eq!((own.focus, own.bg[1]), (rgb(0xE5A00D), rgb(0x6A1020)));
        assert!(!dark_logo(Look::Liquid, &colours_of(Look::Liquid, "CUSTOM", false, [None, Some(0x101010), None, None])));
        for l in ALL.into_iter().filter(|l| colourable(*l)) { assert!(menu(l, &colours_of(l, "CUSTOM", false, [None, Some(0xFFFFFF), None, None]))[0] < 0.45 * 255.0, "white words on {l:?}'s menus"); }
        assert_eq!(base(Look::Friend).on_focus, base(Look::Glass).on_focus);
    }
    #[test] fn each_theme_keeps_its_own_choices() {
        let mut s = with(&[("theme", "NEWER".into()), ("themeColour", "RED".into()), ("guideRows", 7.into()), ("previewFade", false.into())]);
        assert_eq!(theme_name(&s), "Celestial Glass");
        set_theme(&mut s, "LIQUID_GLASS");
        assert_eq!((look(&s), s.word("themeColour"), s.num("guideRows"), s.on("previewFade")), (Look::Liquid, "DEFAULT", 5, true));
        s.set("themeDark", true);
        set_theme(&mut s, "CELESTIAL_GLASS");
        assert_eq!((s.word("themeColour"), s.on("themeDark"), s.num("guideRows"), s.on("previewFade")), ("RED", false, 7, false));
        assert_eq!(s.names("themeLooks").into_iter().collect::<Vec<_>>(), [("LIQUID_GLASS".into(), "DEFAULT;true;5;LARGE;true".into())]);
        set_theme(&mut s, "TELETEXT");
        assert!(!tabs(&s).iter().any(|t| t.1 == Page::Home), "no Home page there");
        assert_eq!((font(look(&s), "DOSIS"), font(Look::Plus, "DOSIS"), font(Look::Plus, "")), ("Bedstead", "Dosis", "Roboto"));
    }
    #[test] fn dates_as_picked() {
        use chrono::TimeZone;
        let t = chrono::Local.with_ymd_and_hms(2026, 3, 4, 12, 0, 0).unwrap();
        assert_eq!(["DM", "MD", "DMY", "MON_D", "ISO", "FULL", "NEW"].map(|f| date(t, f)), ["Wed 4/3", "Wed 3/4", "Wed 04/03/26", "Wed Mar 4", "Wed 2026-03-04", "Wednesday 4 March 2026", "Wed 4/3"]);
    }
}
