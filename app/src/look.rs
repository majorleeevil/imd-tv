//! Appearance: 1.5's choices for its glass themes, turned into what the screens draw with.
use crate::{Page, TabLook, Theme, live::put, ui::App};
use imd_core::settings::Settings;
use slint::{Color, ComponentHandle, ModelRc, VecModel};
use std::rc::Rc;

type Rgb = [f32; 3];
const BLACK: Rgb = [0.0; 3];
const WHITE: Rgb = [255.0; 3];
fn mix(a: Rgb, b: Rgb, t: f32) -> Rgb { [0, 1, 2].map(|i| a[i] + (b[i] - a[i]) * t) }
fn rgb(v: u32) -> Rgb { [(v >> 16 & 255) as f32, (v >> 8 & 255) as f32, (v & 255) as f32] }
fn solid(c: Rgb, alpha: f32) -> Color { Color::from_argb_u8((alpha * 255.0).round() as u8, c[0].round() as u8, c[1].round() as u8, c[2].round() as u8) }

/// Name in backups, name shown, and Celestial Glass's three colours from dark to light.
pub const COLOURS: [(&str, &str, [u32; 3]); 7] = [
    ("DEFAULT", "Default", [0x0A1753, 0x1A39A6, 0x3459CA]), ("PURPLE", "Purple", [0x22104F, 0x4B21A0, 0x6E45C8]), ("TEAL", "Teal", [0x06323A, 0x0D6F7A, 0x1C9AA0]),
    ("GREEN", "Green", [0x0A3318, 0x1A6E35, 0x2F9752]), ("RED", "Red", [0x420A12, 0x8C1A2A, 0xB43544]), ("GRAPHITE", "Graphite", [0x12151C, 0x29303B, 0x444E5E]), ("CUSTOM", "Custom", [0x0A1753, 0x1A39A6, 0x3459CA]),
];
/// "#E5A00D" or "e5a00d".
pub fn hex(s: &str) -> Option<u32> { let s = s.trim().trim_start_matches('#'); (s.len() == 6 && s.is_ascii()).then(|| u32::from_str_radix(s, 16).ok()).flatten() }
/// Accent, background, text and accent text as typed; none = the theme's own.
pub fn custom(s: &Settings) -> [Option<u32>; 4] { let l: Vec<_> = s.word("customColours").split(',').map(hex).collect(); [0, 1, 2, 3].map(|i| l.get(i).copied().flatten()) }

/// The page's three colours from dark to light, darkened for the dark mode: the darkest by less, or it would read as black.
pub fn page(s: &Settings) -> [Rgb; 3] {
    let dark = s.on("themeDark");
    let pull = |c: Rgb, by: f32| if dark { mix(c, BLACK, by) } else { c };
    if s.word("themeColour") == "CUSTOM" && let Some(b) = custom(s)[1] { let b = pull(rgb(b), 0.75); return [mix(b, BLACK, 0.55), b, mix(b, WHITE, 0.15)]; }
    let [d, m, l] = COLOURS.iter().find(|c| c.0 == s.word("themeColour")).unwrap_or(&COLOURS[0]).2.map(rgb);
    [pull(d, 0.5), pull(m, 0.75), pull(l, 0.75)]
}

pub fn title_scale(size: &str) -> f32 { match size { "MEDIUM" => 0.85, "SMALL" => 0.72, _ => 1.0 } }
fn text_scale(size: &str) -> f32 { match size { "XLARGE" => 1.2, "LARGE" => 1.1, "SMALL" => 0.88, _ => 1.0 } }
fn width_scale(size: &str) -> f32 { match size { "SMALL" => 0.8, "LARGE" => 1.5, "XLARGE" => 2.0, _ => 1.0 } }
fn logo_scale(size: &str) -> f32 { match size { "SMALL" => 0.7, "LARGE" => 1.35, "XLARGE" => 1.8, _ => 1.0 } }

/// How much higher the guide starts under a smaller header, in 1.5's units.
pub fn shift(header: &str) -> f32 { match header { "MEDIUM" => 70.0, "SMALL" => 130.0, _ => 0.0 } }
/// The room for rows on 1.5's screen, at the large header.
const ROOM: f32 = 222.0;
/// The numbers of rows offered: 5 to 9, more of them under a smaller header.
pub fn rows_offered(header: &str) -> Vec<i64> { let f = (ROOM + shift(header)) / ROOM; ((5.0 * f).round() as i64..=(9.0 * f).round() as i64).collect() }
/// From one row to the next, so that as many as picked fill the room under the times.
pub fn row_height(s: &Settings) -> f32 {
    let offered = rows_offered(s.word("headerSize"));
    let n = s.num("guideRows").clamp(offered[0], offered[offered.len() - 1]);
    // Five at the large header: 40, as the guide has always been here.
    ((ROOM - 22.0 + shift(s.word("headerSize"))) / n as f32).min(48.0)
}
/// Another header: the rows keep their place among those offered.
pub fn set_header(s: &mut Settings, to: &str) {
    let was = rows_offered(s.word("headerSize"));
    let at = was.iter().position(|n| *n == s.num("guideRows")).unwrap_or(0);
    let now = rows_offered(to);
    s.set("guideRows", now[(at as f32 * (now.len() - 1) as f32 / (was.len() - 1) as f32).round() as usize]);
    s.set("headerSize", to);
}

/// 1.5's names for the tabs, what they say, and the page here; Recordings is kept in its place.
pub const TABS: [(&str, &str, Option<Page>); 8] = [("HOME", "Home", Some(Page::Home)), ("LIVE", "Live", Some(Page::Live)), ("MOVIES", "Movies", Some(Page::Movies)), ("SERIES", "Series", Some(Page::Series)),
    ("RECORDINGS", "Recordings", None), ("SPORTS", "SportsHub", Some(Page::Sports)), ("SEARCH", "Search", Some(Page::Search)), ("SETTINGS", "Settings", Some(Page::Settings))];
/// Every tab's place in [`TABS`], in the order picked; one the order doesn't name goes right after the one before it.
pub fn order(s: &Settings) -> Vec<usize> {
    let mut out: Vec<usize> = vec![];
    for n in s.words("topMenuOrder") { if let Some(i) = TABS.iter().position(|t| t.0 == n) && !out.contains(&i) { out.push(i); } }
    for i in 0..TABS.len() { if !out.contains(&i) { let at = if i == 0 { 0 } else { out.iter().position(|&x| x == i - 1).map_or(0, |p| p + 1) }; out.insert(at, i); } }
    out
}
pub fn tab_name(s: &Settings, i: usize) -> String { s.names("topMenuNames").get(TABS[i].0).and_then(|v| v.as_str()).filter(|n| !n.is_empty()).unwrap_or(TABS[i].1).into() }
/// The pages the bar shows, in order.
pub fn tabs(s: &Settings) -> Vec<(usize, Page)> {
    let hidden = s.words("topMenuHidden");
    order(s).into_iter().filter_map(|i| Some((i, TABS[i].2?))).filter(|(i, p)| match p { Page::Settings => true, Page::Home => s.on("homeOn"), Page::Movies | Page::Series if !s.vod_tabs => false, Page::Sports if !s.sports_tab => false, _ => !hidden.iter().any(|h| h == TABS[*i].0) }).collect()
}

pub fn apply(a: &Rc<App>) {
    let (w, s) = (a.win(), a.settings());
    let t = w.global::<Theme>();
    let [d, m, l] = page(&s);
    let (accent, _, text, ink) = { let c = custom(&s); if s.word("themeColour") == "CUSTOM" { (c[0], c[1], c[2], c[3]) } else { (None, None, None, None) } };
    let usual = [d, m, l] == COLOURS[0].2.map(rgb);
    t.set_deep(solid(d, 1.0));
    t.set_light(solid(l, 1.0));
    t.set_panel(if usual { Color::from_argb_encoded(0xF0071040) } else { solid(mix(d, BLACK, 0.25), 0.94) });
    t.set_cell(if usual { Color::from_argb_encoded(0x8C3F63CF) } else { solid(mix(l, WHITE, 0.08), 0.55) });
    t.set_cell_dim(if usual { Color::from_argb_encoded(0x59365ABD) } else { solid(l, 0.35) });
    t.set_film(if usual { Color::from_argb_encoded(0xFF091440) } else { solid(mix(d, BLACK, 0.1), 1.0) });
    t.set_card(if usual { Color::from_argb_encoded(0xFF16245E) } else { solid(mix(d, m, 0.35), 1.0) });
    t.set_menu(if usual { Color::from_argb_encoded(0xFF101A3A) } else { solid(mix(d, BLACK, 0.4), 1.0) });
    t.set_accent(solid(rgb(accent.unwrap_or(0xE5A00D)), 1.0));
    t.set_focus(solid(rgb(accent.unwrap_or(0xEEF3FF)), 1.0));
    t.set_on_focus(ink.map_or(solid(d, 1.0), |c| solid(rgb(c), 1.0)));
    t.set_mark(solid(rgb(accent.unwrap_or(0xFFFFFF)), 1.0));
    t.set_on_mark(ink.map(|c| solid(rgb(c), 1.0)).unwrap_or(if accent.is_some() { solid(d, 1.0) } else { solid(BLACK, 1.0) }));
    t.set_text(solid(rgb(text.unwrap_or(0xFFFFFF)), 1.0));
    t.set_muted(solid(rgb(text.unwrap_or(0xFFFFFF)), 0.62));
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
    w.set_header_size(match s.word("headerSize") { "MEDIUM" => 1, "SMALL" => 2, _ => 0 });
    w.set_header_shift(shift(s.word("headerSize")));
    w.set_preview_fade(s.on("previewFade"));
    w.set_menu_dim(s.word("topMenuDim") == "STRONG");
    w.set_menu_hides(s.on("autoHideMenu"));
    let style = s.word("topMenuStyle");
    let l: Vec<TabLook> = tabs(&s).into_iter().map(|(i, page)| TabLook { page, name: tab_name(&s, i).into(), icon: style != "NAME", named: style != "ICON" && (style == "NAME" || !matches!(page, Page::Search | Page::Settings)) }).collect();
    thread_local! { static SHOWN: Rc<VecModel<TabLook>> = Default::default(); }
    SHOWN.with(|m| { put(m, l); w.set_tabs(ModelRc::from(m.clone())); });
    crate::page(&w);
}

/// The date beside the clock.
pub fn date(t: chrono::DateTime<chrono::Local>, format: &str) -> String {
    let f = match format { "MD" => "%a %-m/%-d", "DMY" => "%a %d/%m/%y", "MDY" => "%a %m/%d/%y", "D_MON" => "%a %-d %b", "MON_D" => "%a %b %-d", "D_MON_Y" => "%a %-d %b %Y", "ISO" => "%a %Y-%m-%d", "FULL" => "%A %-d %B %Y", _ => "%a %-d/%-m" };
    t.format(f).to_string()
}

#[cfg(test)]
mod tests {
    use super::*;
    fn with(l: &[(&str, serde_json::Value)]) -> Settings { let mut s = Settings::default(); for (k, v) in l { s.set(k, v.clone()); } s }

    #[test] fn the_usual_rows_are_the_guide_s_own_and_a_smaller_header_offers_more() {
        assert_eq!(row_height(&Settings::default()), 40.0);
        assert_eq!((rows_offered("LARGE"), rows_offered("MEDIUM"), rows_offered("SMALL")), ((5..=9).collect(), (7..=12).collect(), (8..=14).collect::<Vec<i64>>()));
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
    #[test] fn colours_are_read_and_darkened() {
        assert_eq!((hex("#E5A00D"), hex("e5a00d"), hex("red"), hex("ééé")), (Some(0xE5A00D), Some(0xE5A00D), None, None));
        assert_eq!(page(&Settings::default())[0], [10.0, 23.0, 83.0]);
        assert_eq!(page(&with(&[("themeColour", "GREEN".into()), ("themeDark", true.into())]))[0], [5.0, 25.5, 12.0]);
        let own = with(&[("themeColour", "CUSTOM".into()), ("customColours", ",101010,,".into())]);
        assert_eq!((page(&own)[1], custom(&own)[0]), ([16.0; 3], None));
        assert_eq!(page(&with(&[("themeColour", "CUSTOM".into())])), page(&Settings::default()));
    }
    #[test] fn dates_as_picked() {
        use chrono::TimeZone;
        let t = chrono::Local.with_ymd_and_hms(2026, 3, 4, 12, 0, 0).unwrap();
        assert_eq!(["DM", "MD", "DMY", "MON_D", "ISO", "FULL", "NEW"].map(|f| date(t, f)), ["Wed 4/3", "Wed 3/4", "Wed 04/03/26", "Wed Mar 4", "Wed 2026-03-04", "Wednesday 4 March 2026", "Wed 4/3"]);
    }
}
