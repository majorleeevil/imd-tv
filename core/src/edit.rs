//! Every change the menus make to channels, categories, favourites' order and the user's own categories.
use crate::{Result, db::{Db, all, each_ids, one, rows::*}, lists::{self, Selection}, model::*, names::countries::matches_language, settings::Settings};
use rusqlite::{Connection, params};

fn run(db: &Db, sql: &str, p: impl rusqlite::Params) -> Result<()> { db.tx(|c| c.execute(sql, p).map(|_| ())) }

pub fn hide_channels(db: &Db, ids: &[i64], hidden: bool) -> Result<()> {
    db.tx(|c| each_ids(c, &format!("UPDATE channel SET hidden = {} WHERE id IN ({{}})", hidden as i64), ids).map(|_| ()))
}
/// Blank goes back to the playlist's name.
pub fn rename_channel(db: &Db, id: i64, name: Option<&str>) -> Result<()> { run(db, "UPDATE channel SET customName = ? WHERE id = ?", params![name.map(str::trim).filter(|n| !n.is_empty()), id]) }
pub fn set_channel_lock(db: &Db, id: i64, on: bool) -> Result<()> { run(db, "UPDATE channel SET parentalLock = ? WHERE id = ?", params![on, id]) }
/// This channel's guide time offset; None = the guide file's.
pub fn set_epg_offset(db: &Db, id: i64, minutes: Option<i64>) -> Result<()> { run(db, "UPDATE channel SET epgOffsetMinutes = ? WHERE id = ?", params![minutes, id]) }
/// Into another of its playlist's categories, remembering the first one it came from; None puts it back there.
pub fn move_to_category(db: &Db, id: i64, category: Option<i64>) -> Result<()> {
    match category {
        Some(cat) => run(db, "UPDATE channel SET movedFrom = coalesce(movedFrom, categoryId, 0), categoryId = ?, sortOrder = NULL WHERE id = ?", params![cat, id]),
        None => run(db, "UPDATE channel SET categoryId = (SELECT id FROM category WHERE id = movedFrom), movedFrom = NULL, sortOrder = NULL WHERE id = ? AND movedFrom IS NOT NULL", [id]),
    }
}

// Channel numbers stay unique within a playlist.

struct Numbered { provider: i64, custom: Option<i64>, number: Option<i64> }
fn numbered(c: &Connection, id: i64) -> rusqlite::Result<Option<Numbered>> {
    one(c, "SELECT providerId, customNumber, number FROM channel WHERE id = ?", [id], |r| Ok(Numbered { provider: r.get(0)?, custom: r.get(1)?, number: r.get(2)? }))
}
/// Other channels of the playlist already showing number `n`: id, shown name, playlist number.
fn holders(c: &Connection, provider: i64, id: i64, n: i64) -> rusqlite::Result<Vec<(i64, String, Option<i64>)>> {
    all(c, "SELECT id, coalesce(customName, name), number FROM channel WHERE providerId = ? AND id != ? AND coalesce(customNumber, number) = ?", [provider, id, n], |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?)))
}
/// Where the holders of `n` go when the channel takes it: its old number, or past the playlist's last one if it had none.
fn swap_target(c: &Connection, ch: &Numbered, n: i64) -> rusqlite::Result<i64> {
    if let Some(old) = ch.custom.or(ch.number).filter(|&o| o != n) { return Ok(old); }
    c.query_row("SELECT coalesce(max(coalesce(customNumber, number)), 0) + 1 FROM channel WHERE providerId = ?", [ch.provider], |r| r.get(0))
}
/// The channel that shows number `n` now, as (id, name), and the number it would move to: to ask before swapping.
pub fn number_holder(db: &Db, id: i64, n: i64) -> Result<Option<(i64, String, i64)>> {
    db.read(|c| {
        let Some(ch) = numbered(c, id)? else { return Ok(None) };
        let Some((holder, name, _)) = holders(c, ch.provider, id, n)?.into_iter().next() else { return Ok(None) };
        Ok(Some((holder, name, swap_target(c, &ch, n)?)))
    })
}
/// Gives the channel number `n`; those holding it move aside.
pub fn change_number(db: &Db, id: i64, n: i64) -> Result<()> {
    db.tx(|c| {
        let Some(ch) = numbered(c, id)? else { return Ok(()) };
        let to = swap_target(c, &ch, n)?;
        let set = |id: i64, v: Option<i64>| c.execute("UPDATE channel SET customNumber = ? WHERE id = ?", params![v, id]).map(|_| ());
        // A number equal to the playlist's own is stored as none, so the channel follows the playlist again.
        for (holder, _, own) in holders(c, ch.provider, id, n)? { set(holder, Some(to).filter(|&t| Some(t) != own))?; }
        set(id, Some(n).filter(|&n| Some(n) != ch.number))
    })
}

// Categories.

pub fn rename_category(db: &Db, id: i64, name: &str) -> Result<()> { run(db, "UPDATE category SET customName = ? WHERE id = ?", params![Some(name.trim()).filter(|n| !n.is_empty()), id]) }
pub fn lock_category(db: &Db, id: i64, on: bool) -> Result<()> { run(db, "UPDATE category SET parentalLock = ? WHERE id = ?", params![on, id]) }
pub fn hide_category(db: &Db, id: i64, hidden: bool) -> Result<()> { run(db, "UPDATE category SET hidden = ? WHERE id = ?", params![hidden, id]) }
/// Every category of a kind in these playlists.
pub fn hide_kind(db: &Db, providers: &[i64], kind: Kind, hidden: bool) -> Result<()> {
    db.tx(|c| { for &p in providers { c.execute("UPDATE category SET hidden = ? WHERE providerId = ? AND kind = ?", params![hidden, p, kind])?; } Ok(()) })
}

/// A country a playlist's categories are from (None = none found), its live channels, and whether all its categories are hidden.
#[derive(Clone, Debug, PartialEq)]
pub struct CountryCount { pub country: Option<String>, pub channels: i64, pub hidden: bool }
pub fn country_counts(db: &Db, provider: i64) -> Result<Vec<CountryCount>> {
    db.read(|c| all(c, "SELECT c.country, count(ch.id), min(c.hidden) FROM category c LEFT JOIN channel ch ON ch.categoryId = c.id WHERE c.providerId = ? GROUP BY c.country", [provider],
        |r| Ok(CountryCount { country: r.get(0)?, channels: r.get(1)?, hidden: r.get(2)? })))
}
/// Hides or shows countries (None = "Other", no country found).
pub fn hide_countries(db: &Db, provider: i64, countries: &[Option<&str>], hidden: bool) -> Result<()> {
    db.tx(|c| {
        for country in countries {
            match country {
                Some(x) => c.execute("UPDATE category SET hidden = ? WHERE providerId = ? AND country = ?", params![hidden, provider, x])?,
                // Hides only live ones, shows every kind: films and series are mostly sorted by genre, with no country.
                None => c.execute("UPDATE category SET hidden = ?1 WHERE providerId = ?2 AND country IS NULL AND (kind = 'LIVE' OR NOT ?1)", params![hidden, provider])?,
            };
        }
        Ok(())
    })
}
/// "Match TV language": shows that language's categories (and ones with none detected), hides the rest; `on` false shows all.
/// `keep_hidden`: the language's categories hidden by hand stay so (the playlists other than the one in use).
pub fn match_language(db: &Db, provider: i64, language: &str, on: bool, keep_hidden: bool) -> Result<()> {
    db.tx(|c| {
        for (id, country, hidden) in all(c, "SELECT id, country, hidden FROM category WHERE providerId = ?", [provider], |r| Ok((r.get::<_, i64>(0)?, r.get::<_, Option<String>>(1)?, r.get::<_, bool>(2)?)))? {
            let hide = if matches_language(country.as_deref(), language) { keep_hidden && hidden } else { on };
            if hide != hidden { c.execute("UPDATE category SET hidden = ? WHERE id = ?", params![hide, id])?; }
        }
        Ok(())
    })
}

/// Where an item at `from` lands moved `delta` places in a list of `len`.
fn step(from: usize, delta: i64, len: usize) -> usize { (from as i64).saturating_add(delta).clamp(0, len.saturating_sub(1) as i64) as usize }
fn shift<T>(list: &mut Vec<T>, from: usize, delta: i64) { let to = step(from, delta, list.len()); let x = list.remove(from); list.insert(to, x); }

/// Moves a category among its playlist's of the same kind, numbering them 0, 1, 2… `visible_only`: a step passes hidden ones by
/// (the guide); else they count (the settings page, which lists them).
pub fn move_category(db: &Db, id: i64, delta: i64, visible_only: bool) -> Result<()> {
    db.tx(|c| {
        let mut l = all(c, "SELECT id, hidden, sortOrder FROM category WHERE (providerId, kind) = (SELECT providerId, kind FROM category WHERE id = ?) ORDER BY sortOrder, name", [id],
            |r| Ok((r.get::<_, i64>(0)?, r.get::<_, bool>(1)?, r.get::<_, i64>(2)?)))?;
        let Some(from) = l.iter().position(|x| x.0 == id) else { return Ok(()) };
        let mut delta = delta;
        if visible_only {
            let shown: Vec<usize> = (0..l.len()).filter(|&i| !l[i].1 || i == from).collect();
            let at = shown.iter().position(|&i| i == from).unwrap_or(0);
            delta = shown[step(at, delta, shown.len())] as i64 - from as i64;
        }
        shift(&mut l, from, delta);
        for (i, x) in l.iter().enumerate().filter(|(i, x)| x.2 != *i as i64) { c.execute("UPDATE category SET sortOrder = ? WHERE id = ?", [i as i64, x.0])?; }
        Ok(())
    })
}

/// Numbers the category's channels (hidden ones too) 0, 1, 2… in guide order, then moves one `delta` places.
pub fn move_channel(db: &Db, category: i64, channel: i64, delta: i64) -> Result<()> {
    let mut ids: Vec<i64> = lists::manage_channels(db, category, &Settings::default())?.iter().map(|c| c.id).collect();
    let Some(from) = ids.iter().position(|&x| x == channel) else { return Ok(()) };
    shift(&mut ids, from, delta);
    save_order(db, Selection::Category(category), &ids.into_iter().map(|id| (0, id)).collect::<Vec<_>>())
}

/// Saves an entry's own order of (playlist, channel); Favourites span playlists.
pub(crate) fn save_order(db: &Db, sel: Selection, order: &[(i64, i64)]) -> Result<()> {
    db.tx(|c| {
        for (n, &(provider, id)) in order.iter().enumerate() {
            let n = n as i64;
            match sel {
                Selection::Favourites => c.execute("UPDATE favourite SET sortOrder = ? WHERE providerId = ? AND kind = 'LIVE' AND itemId = ?", [n, provider, id])?,
                Selection::Group(g) => c.execute("UPDATE custom_group_channel SET sortOrder = ? WHERE groupId = ? AND channelId = ?", [n, g, id])?,
                Selection::Category(_) => c.execute("UPDATE channel SET sortOrder = ? WHERE id = ?", [n, id])?,
                _ => 0,
            };
        }
        Ok(())
    })
}

/// A channel moved in the guide's list (an entry sorted by hand).
pub fn move_in(db: &Db, active: i64, sel: Selection, channel: i64, delta: i64, s: &Settings) -> Result<()> {
    let shown = lists::channels(db, active, sel, s, None)?;
    let Some(from) = shown.iter().position(|c| c.id == channel) else { return Ok(()) };
    match sel {
        // The category also holds hidden channels: land on the place of the channel it was moved to.
        Selection::Category(cat) => {
            let target = shown[step(from, delta, shown.len())].id;
            let all = lists::manage_channels(db, cat, s)?;
            let at = |id| all.iter().position(|c| c.id == id).unwrap_or(0) as i64;
            move_channel(db, cat, channel, at(target) - at(channel))
        }
        Selection::Favourites | Selection::Group(_) => {
            let mut order: Vec<(i64, i64)> = shown.iter().map(|c| (c.provider_id, c.id)).collect();
            shift(&mut order, from, delta);
            save_order(db, sel, &order)
        }
        _ => Ok(()),
    }
}

pub(crate) fn set_sort_stored(db: &Db, sel: Selection, by: SortBy) -> Result<()> {
    match sel {
        Selection::Group(id) => run(db, "UPDATE custom_group SET sortBy = ? WHERE id = ?", params![by, id]),
        Selection::Category(id) => run(db, "UPDATE category SET sortBy = ? WHERE id = ?", params![by, id]),
        _ => Ok(()),
    }
}
fn set_mode(db: &Db, sel: Selection, by: SortBy, s: &mut Settings) -> Result<()> {
    if sel == Selection::Favourites { s.favourites_sort_by = Some(by); Ok(()) } else { set_sort_stored(db, sel, by) }
}
/// The entry's channels in its order `by`, hidden ones of a category too, so one shown again keeps its place.
fn ordered(db: &Db, active: i64, sel: Selection, by: SortBy, s: &Settings) -> Result<Vec<(i64, i64)>> {
    let mut l = match sel {
        Selection::Category(id) => lists::manage_channels(db, id, s)?,
        Selection::Favourites | Selection::Group(_) => {
            let by_hand = Settings { favourites_sort_by: Some(SortBy::Manual), hide_header_channels: false, number_per_category: false, ..s.clone() };
            let mut l = lists::channels(db, active, sel, &by_hand, None)?;
            if let Selection::Group(id) = sel { // as stored, whatever the group's sort says
                let at: Vec<i64> = db.read(|c| all(c, "SELECT channelId FROM custom_group_channel WHERE groupId = ? ORDER BY sortOrder", [id], |r| r.get(0)))?;
                l.sort_by_key(|c| at.iter().position(|&x| x == c.id));
            }
            l
        }
        _ => vec![],
    };
    lists::sort(&mut l, by);
    Ok(l.into_iter().map(|c| (c.provider_id, c.id)).collect())
}
/// Sort by. Switching to Manual keeps the order now shown, so nothing jumps. Save the settings afterwards.
pub fn set_sort(db: &Db, active: i64, sel: Selection, by: SortBy, s: &mut Settings) -> Result<()> {
    let was = lists::sort_of(db, active, sel, s)?;
    if by == SortBy::Manual && was != SortBy::Manual { save_order(db, sel, &ordered(db, active, sel, was, s)?)?; }
    set_mode(db, sel, by, s)
}
/// Sort A–Z once: saved as the entry's own order, so channels can still be moved after.
pub fn sort_once(db: &Db, active: i64, sel: Selection, s: &mut Settings) -> Result<()> {
    save_order(db, sel, &ordered(db, active, sel, SortBy::Az, s)?)?;
    set_mode(db, sel, SortBy::Manual, s)
}

// The user's own categories.

/// A new one, at the end of the playlist's.
pub fn create_group(db: &Db, provider: i64, name: &str) -> Result<i64> {
    db.tx(|c| {
        let sort_order = c.query_row("SELECT coalesce(max(sortOrder) + 1, 0) FROM custom_group WHERE providerId = ?", [provider], |r| r.get(0))?;
        CustomGroupRow { provider_id: provider, name: name.trim().into(), sort_order, ..Default::default() }.insert(c)
    })
}
pub fn rename_group(db: &Db, id: i64, name: &str) -> Result<()> { run(db, "UPDATE custom_group SET name = ? WHERE id = ?", params![name.trim(), id]) }
pub fn delete_group(db: &Db, id: i64) -> Result<()> { run(db, "DELETE FROM custom_group WHERE id = ?", [id]) }
pub fn place_group(db: &Db, id: i64, placement: GroupPlacement) -> Result<()> { run(db, "UPDATE custom_group SET placement = ? WHERE id = ?", params![placement, id]) }
/// Appends; a channel already in it keeps its place.
pub fn add_to_group(db: &Db, group: i64, channel: i64) -> Result<()> { db.tx(|c| append(c, group, channel)) }
fn append(c: &Connection, group: i64, channel: i64) -> rusqlite::Result<()> {
    c.prepare_cached("INSERT OR IGNORE INTO custom_group_channel(groupId, channelId, sortOrder) SELECT ?1, ?2, coalesce(max(sortOrder) + 1, 0) FROM custom_group_channel WHERE groupId = ?1")?.execute([group, channel]).map(|_| ())
}
pub fn remove_from_group(db: &Db, group: i64, channel: i64) -> Result<()> { run(db, "DELETE FROM custom_group_channel WHERE groupId = ? AND channelId = ?", [group, channel]) }
/// Copies every channel a category shows, in its order, into `group`, or a new one called `name`. Gives the group.
pub fn copy_category(db: &Db, category: i64, group: Option<i64>, name: &str, s: &Settings) -> Result<i64> {
    let Some(provider) = db.read(|c| one(c, "SELECT providerId FROM category WHERE id = ?", [category], |r| r.get::<_, i64>(0)))? else { return Err(crate::Error::data("That category is gone")) };
    let shown: Vec<i64> = lists::manage_channels(db, category, s)?.iter().filter(|c| !c.hidden).map(|c| c.id).collect();
    let g = match group { Some(g) => g, None => create_group(db, provider, name)? };
    db.tx(|c| { for &id in &shown { append(c, g, id)?; } Ok(()) })?;
    Ok(g)
}
/// Moves one of the user's categories a step among those shown in the list, whichever playlist they are from; past the first
/// or last of its part of the list it goes on to the next part.
pub fn move_group(db: &Db, active: i64, id: i64, delta: i64, s: &Settings) -> Result<()> {
    let mut l = lists::groups(db, active, s)?;
    l.sort_by_key(|g| match g.placement { GroupPlacement::Top => 0, GroupPlacement::Normal => 1, GroupPlacement::Bottom => 2 }); // the list's order
    let n = lists::group_counts(db)?;
    if !move_among(&mut l, id, delta, |g| n.get(&g).is_some_and(|&n| n > 0)) { return Ok(()); }
    db.tx(|c| { for (i, g) in l.iter().enumerate() { c.execute("UPDATE custom_group SET sortOrder = ?, placement = ? WHERE id = ?", params![i as i64, g.placement, g.id])?; } Ok(()) })
}
/// `list` with `id` moved `delta` steps among those of its part that are `shown`; false when it can't move.
fn move_among(list: &mut Vec<CustomGroupRow>, id: i64, delta: i64, shown: impl Fn(i64) -> bool) -> bool {
    let Some(from) = list.iter().position(|g| g.id == id) else { return false };
    let part = list[from].placement;
    let peers: Vec<usize> = (0..list.len()).filter(|&i| i == from || list[i].placement == part && shown(list[i].id)).collect();
    let at = peers.iter().position(|&i| i == from).unwrap_or(0) as i64;
    if delta != 0 && (0..peers.len() as i64).contains(&(at + delta)) {
        let to = peers[(at + delta) as usize];
        let g = list.remove(from);
        list.insert(to, g); // past the one it lands on, whichever way it goes
        return true;
    }
    // The list's order, which the enum's isn't.
    let order = [GroupPlacement::Top, GroupPlacement::Normal, GroupPlacement::Bottom];
    let i = order.iter().position(|&p| p == part).unwrap_or(1) as i64 + delta.signum();
    match order.get(i as usize) { Some(&p) if p != part => { list[from].placement = p; true } _ => false }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{db::test_db, lists::tests::{add, cat, cat_of, ch, provider, row}, sync::tests::{Fake, chan, channel, live, run as sync}};

    fn order(db: &Db, p: i64) -> Vec<String> { shown(db, p, Kind::Live) }
    fn shown(db: &Db, p: i64, k: Kind) -> Vec<String> { lists::categories(db, p, k).unwrap().into_iter().filter(|c| !c.hidden).map(|c| c.remote_id).collect() }
    fn id(db: &Db, p: i64, k: Kind, r: &str) -> i64 { lists::categories(db, p, k).unwrap().into_iter().find(|c| c.remote_id == r).unwrap().id }

    // CategoryRepositoryTest
    #[test] fn move_renumbers_and_clamps() {
        let (_d, db) = test_db(); let p = provider(&db, "p");
        for (r, o) in [("c1", 0), ("c2", 0), ("c3", 5)] { cat_of(&db, p, Kind::Live, r, o, false); }
        cat_of(&db, p, Kind::Movie, "m", 0, false);
        let mv = |r: &str, d| move_category(&db, id(&db, p, Kind::Live, r), d, false).unwrap();
        mv("c3", -1); assert_eq!(order(&db, p), ["c1", "c3", "c2"]);
        mv("c1", -5); assert_eq!(order(&db, p), ["c1", "c3", "c2"]);
        mv("c1", 9); assert_eq!(order(&db, p), ["c3", "c2", "c1"]);
        assert_eq!(lists::categories(&db, p, Kind::Live).unwrap().iter().map(|c| c.sort_order).collect::<Vec<_>>(), [0, 1, 2]);
    }
    #[test] fn hidden_and_order_survive_sync() {
        let (_d, db) = test_db(); let p = provider(&db, "p");
        let src = Fake { live_cats: vec![live("1", "A"), live("2", "B"), live("3", "C")], channels: vec![Channel { category_remote_id: Some("1".into()), ..channel("x", "X") }], ..Default::default() };
        sync(&db, p, &src);
        hide_category(&db, id(&db, p, Kind::Live, "2"), true).unwrap();
        move_category(&db, id(&db, p, Kind::Live, "3"), -2, false).unwrap();
        sync(&db, p, &src);
        assert_eq!(order(&db, p), ["3", "1"]);
    }
    #[test] fn a_guide_step_passes_hidden_categories_by() {
        let (_d, db) = test_db(); let p = provider(&db, "p");
        for (r, o, h) in [("a", 0, false), ("h", 1, true), ("b", 2, false)] { cat_of(&db, p, Kind::Live, r, o, h); }
        move_category(&db, id(&db, p, Kind::Live, "b"), -1, true).unwrap();
        assert_eq!(order(&db, p), ["b", "a"]);
    }
    #[test] fn match_language_hides_others_and_off_shows_all() {
        let (_d, db) = test_db(); let p = provider(&db, "p");
        for (kind, r, country) in [(Kind::Live, "gb", Some("GB")), (Kind::Live, "sa", Some("SA")), (Kind::Series, "en", Some("lang:English")), (Kind::Series, "tr", Some("lang:Turkish")), (Kind::Movie, "none", None)] {
            db.tx(|c| CategoryRow { provider_id: p, kind, remote_id: r.into(), name: r.into(), country: country.map(Into::into), ..Default::default() }.insert(c)).unwrap();
        }
        match_language(&db, p, "English", true, false).unwrap();
        assert_eq!((shown(&db, p, Kind::Live), shown(&db, p, Kind::Series), shown(&db, p, Kind::Movie)), (vec!["gb".into()], vec!["en".into()], vec!["none".into()]));
        hide_category(&db, id(&db, p, Kind::Live, "gb"), true).unwrap();
        match_language(&db, p, "English", true, true).unwrap();
        assert!(shown(&db, p, Kind::Live).is_empty()); // hidden by hand
        match_language(&db, p, "English", false, false).unwrap();
        assert_eq!(shown(&db, p, Kind::Series), ["en", "tr"]);
        assert_eq!(shown(&db, p, Kind::Live).len(), 2);
    }
    #[test] fn move_channel_renumbers_keeps_hidden_and_survives_sync() {
        let (_d, db) = test_db(); let p = provider(&db, "p");
        let n = |r: &str, number| Channel { number: Some(number), ..channel(r, &r.to_uppercase()) };
        let mut src = Fake { live_cats: vec![live("5", "A")], channels: vec![n("a", 1), n("b", 2), n("c", 3)], ..Default::default() };
        sync(&db, p, &src);
        let cat = id(&db, p, Kind::Live, "5");
        let of = |r| chan(&db, p, r).unwrap().id;
        hide_channels(&db, &[of("b")], true).unwrap();
        let names = |hidden: bool| lists::manage_channels(&db, cat, &Settings::default()).unwrap().into_iter().filter(|c| hidden || !c.hidden).map(|c| c.raw_name.to_lowercase()).collect::<Vec<_>>();
        let up = || move_channel(&db, cat, of("c"), -1).unwrap();
        up(); assert_eq!(names(true), ["a", "c", "b"]);
        up(); assert_eq!(names(true), ["c", "a", "b"]);
        up(); assert_eq!(names(false), ["c", "a"]); // clamped at the top
        // A new channel from the provider goes after the placed ones.
        src.channels.push(n("d", 0));
        sync(&db, p, &src);
        assert_eq!(names(true), ["c", "a", "b", "d"]);
    }

    // CategoryDaoTest
    #[test] fn hide_one_and_show_all() {
        let (_d, db) = test_db(); let p = provider(&db, "p");
        for (r, o) in [("b", 1), ("a", 0)] { cat(&db, p, r, o); }
        cat_of(&db, p, Kind::Movie, "m", 0, true);
        assert_eq!(order(&db, p), ["a", "b"]);
        hide_category(&db, id(&db, p, Kind::Live, "a"), true).unwrap();
        assert_eq!((order(&db, p), lists::categories(&db, p, Kind::Live).unwrap().len()), (vec!["b".to_string()], 2));
        hide_kind(&db, &[p], Kind::Live, false).unwrap();
        assert_eq!((order(&db, p), shown(&db, p, Kind::Movie)), (vec!["a".to_string(), "b".into()], vec![]));
    }
    #[test] fn hide_by_country_across_kinds() {
        let (_d, db) = test_db(); let p = provider(&db, "p");
        for (kind, r, country) in [(Kind::Live, "l1", Some("GB")), (Kind::Movie, "m1", Some("GB")), (Kind::Live, "l2", Some("US")), (Kind::Live, "l3", None), (Kind::Series, "s1", None)] {
            db.tx(|c| CategoryRow { provider_id: p, kind, remote_id: r.into(), name: r.into(), country: country.map(Into::into), ..Default::default() }.insert(c)).unwrap();
        }
        hide_countries(&db, p, &[Some("GB")], true).unwrap();
        assert_eq!((order(&db, p), shown(&db, p, Kind::Movie)), (vec!["l2".to_string(), "l3".into()], vec![]));
        hide_countries(&db, p, &[None], true).unwrap();
        assert_eq!((order(&db, p), shown(&db, p, Kind::Series)), (vec!["l2".to_string()], vec!["s1".to_string()]), "series by genre stay");
        hide_kind(&db, &[p], Kind::Series, true).unwrap();
        hide_countries(&db, p, &[None], false).unwrap();
        assert_eq!((order(&db, p), shown(&db, p, Kind::Series)), (vec!["l2".to_string(), "l3".into()], vec!["s1".to_string()]), "shown again");
        let c = country_counts(&db, p).unwrap();
        assert_eq!(c.iter().map(|c| (c.country.as_deref(), c.hidden)).collect::<Vec<_>>(), [(None, false), (Some("GB"), true), (Some("US"), false)]);
    }

    // ChangeNumberTest
    #[test] fn taking_a_used_number_swaps_and_no_number_moves_past_the_end() {
        let (_d, db) = test_db(); let p = provider(&db, "p");
        let mk = |r, number| add(&db, ChannelRow { number, ..row(p, 0, r) });
        let (a, b, c) = (mk("a", Some(1)), mk("b", Some(389)), mk("c", None));
        let get = |r| chan(&db, p, r).unwrap();
        let shown = |r| get(r).custom_number.or(get(r).number);
        assert_eq!(number_holder(&db, b, 1).unwrap(), Some((a, "a".into(), 389)));
        change_number(&db, b, 1).unwrap(); // swap: b → 1, a → 389
        assert_eq!((shown("b"), shown("a")), (Some(1), Some(389)));
        change_number(&db, b, 389).unwrap(); // back again: both on their playlist numbers, stored as none
        assert_eq!((get("a").custom_number, get("b").custom_number), (None, None));
        change_number(&db, c, 1).unwrap(); // c had no number: a moves past the last one
        assert_eq!((shown("c"), shown("a")), (Some(1), Some(390)));
    }

    // ChannelOrderTest
    #[test] fn group_members_follow_saved_order() {
        let (_d, db) = test_db(); let p = provider(&db, "p");
        let [a, b, c] = ["1", "2", "3"].map(|r| ch(&db, p, 0, r));
        let g = create_group(&db, p, "Mine").unwrap();
        for x in [a, b, c] { add_to_group(&db, g, x).unwrap(); }
        set_sort_stored(&db, Selection::Group(g), SortBy::Manual).unwrap();
        save_order(&db, Selection::Group(g), &[(p, c), (p, a), (p, b)]).unwrap();
        let ids = || lists::channels(&db, p, Selection::Group(g), &Settings::default(), None).unwrap().iter().map(|c| c.id).collect::<Vec<_>>();
        assert_eq!(ids(), [c, a, b]);
        move_in(&db, p, Selection::Group(g), c, 1, &Settings::default()).unwrap();
        assert_eq!(ids(), [a, c, b]);
        remove_from_group(&db, g, c).unwrap();
        assert_eq!(ids(), [a, b]);
    }
    #[test] fn sorting_by_hand_keeps_what_was_shown_and_a_to_z_once_saves_it() {
        let (_d, db) = test_db(); let p = provider(&db, "p"); let c = cat(&db, p, "c", 0);
        let [z, e, a] = [("Zed", 1), ("Éclair", 2), ("apple", 3)].map(|(r, n)| add(&db, ChannelRow { number: Some(n), ..row(p, c, r) }));
        let mut s = Settings::default();
        let ids = |sel, s: &Settings| lists::channels(&db, p, sel, s, None).unwrap().iter().map(|c| c.id).collect::<Vec<_>>();
        let sel = Selection::Category(c);
        set_sort(&db, p, sel, SortBy::Az, &mut s).unwrap();
        assert_eq!(ids(sel, &s), [a, e, z]);
        set_sort(&db, p, sel, SortBy::Manual, &mut s).unwrap();
        assert_eq!(ids(sel, &s), [a, e, z]);
        move_in(&db, p, sel, z, -2, &s).unwrap();
        assert_eq!(ids(sel, &s), [z, a, e]);
        for x in [z, a] { lists::set_favourite(&db, p, Kind::Live, x, true).unwrap(); }
        sort_once(&db, p, Selection::Favourites, &mut s).unwrap();
        assert_eq!((s.favourites_sort_by, ids(Selection::Favourites, &s)), (Some(SortBy::Manual), vec![a, z]));
    }
    #[test] fn a_channel_moves_category_and_back_and_is_renamed_and_locked() {
        let (_d, db) = test_db(); let p = provider(&db, "p"); let (one, two) = (cat(&db, p, "1", 0), cat(&db, p, "2", 1));
        let x = ch(&db, p, one, "x");
        let get = || chan(&db, p, "x").unwrap();
        move_to_category(&db, x, Some(two)).unwrap(); move_to_category(&db, x, Some(two)).unwrap();
        assert_eq!((get().category_id, get().moved_from), (Some(two), Some(one)));
        move_to_category(&db, x, None).unwrap();
        assert_eq!((get().category_id, get().moved_from), (Some(one), None));
        rename_channel(&db, x, Some(" News ")).unwrap(); set_channel_lock(&db, x, true).unwrap(); set_epg_offset(&db, x, Some(60)).unwrap(); rename_category(&db, one, "Mine").unwrap();
        assert_eq!((get().custom_name.as_deref(), get().parental_lock, get().epg_offset_minutes), (Some("News"), true, Some(60)));
        rename_channel(&db, x, Some("  ")).unwrap();
        assert_eq!(get().custom_name, None);
        let g = copy_category(&db, one, None, "Copy", &Settings::default()).unwrap();
        assert_eq!(lists::groups_of(&db, x).unwrap(), [g]);
        rename_group(&db, g, "Other").unwrap();
        assert_eq!(lists::groups(&db, p, &Settings::default()).unwrap()[0].name, "Other");
        delete_group(&db, g).unwrap();
        assert!(lists::groups_of(&db, x).unwrap().is_empty());
    }
    #[test] fn a_lone_group_moves_on_to_the_next_part_of_the_list() {
        let (_d, db) = test_db(); let p = provider(&db, "p"); let x = ch(&db, p, 0, "x");
        let s = Settings::default();
        let [a, b, empty] = ["a", "b", "e"].map(|n| create_group(&db, p, n).unwrap());
        for g in [a, b] { add_to_group(&db, g, x).unwrap(); }
        let now = || lists::groups(&db, p, &s).unwrap().into_iter().filter(|g| g.id != empty).map(|g| (g.id, g.placement)).collect::<Vec<_>>();
        use GroupPlacement::{Bottom, Normal, Top};
        move_group(&db, p, b, -1, &s).unwrap(); assert_eq!(now(), [(b, Normal), (a, Normal)]);
        move_group(&db, p, b, -1, &s).unwrap(); assert_eq!(now(), [(b, Top), (a, Normal)]);
        move_group(&db, p, b, -1, &s).unwrap(); assert_eq!(now(), [(b, Top), (a, Normal)]);
        move_group(&db, p, a, 1, &s).unwrap(); assert_eq!(now(), [(b, Top), (a, Bottom)]);
    }
}
