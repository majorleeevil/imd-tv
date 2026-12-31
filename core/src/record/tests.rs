use super::{rules::*, *};
use crate::{db::test_db, http::testing::{Answer, Server}, lists::tests::{ch as channel_row, provider}, source::stream_headers::stream_request};
use std::sync::atomic::AtomicI64;

const NOW: i64 = 1_000_000_000;
const HOUR: i64 = 60 * MIN;
const DAY: i64 = 24 * HOUR;

#[derive(Default)]
struct Fake { db: Option<Arc<Db>>, on: AtomicBool, one: AtomicBool, early: AtomicI64, late: AtomicI64, limit: Mutex<Option<i64>>, slow: AtomicBool, watching: Mutex<Option<i64>>, stops: AtomicU64, said: Mutex<Vec<Prompt>>, guide: Mutex<Vec<Hit>>, now: AtomicI64, folder: PathBuf, runs: bool, base: String }
impl Host for Fake {
    fn settings(&self) -> Choices { Choices { on: self.on.load(Relaxed), folder: self.folder.clone(), early: self.early.load(Relaxed), late: self.late.load(Relaxed), one_download: self.one.load(Relaxed) } }
    fn limit(&self, _: i64) -> Option<i64> { if self.slow.load(Relaxed) { std::thread::sleep(Duration::from_secs(4)); } *lock(&self.limit) }
    fn watching(&self) -> Option<i64> { *lock(&self.watching) }
    fn stop_player(&self) { self.stops.fetch_add(1, Relaxed); }
    fn prompt(&self, p: Prompt) { lock(&self.said).push(p); }
    fn channel(&self, id: i64) -> Option<Channel> { self.db.as_ref()?.read(|c| one(c, "SELECT id, providerId, name FROM channel WHERE id = ?", [id], |r| Ok(Channel { id: r.get(0)?, provider_id: r.get(1)?, name: r.get(2)?, logo: None }))).unwrap() }
    fn open(&self, _: i64, link: &str) -> Result<StreamRequest> { Ok(stream_request(&link.replace("http://s", &self.base), None, None)) }
    fn catch_up(&self, _: i64, _: i64, _: i64) -> Result<Vec<StreamRequest>> { Ok(["/no.ts", "/past.ts"].iter().map(|p| stream_request(&format!("{}{p}", self.base), None, None)).collect()) }
    fn programmes(&self, ch: i64, from: i64, to: i64) -> Result<Vec<Programme>> { Ok(lock(&self.guide).iter().filter(|h| h.channel == ch && h.p.stop > from && h.p.start < to).map(|h| h.p.clone()).collect()) }
    fn airings(&self, r: &RecordRuleRow) -> Result<Vec<Hit>> { Ok(lock(&self.guide).iter().filter(|h| r.any_channel || Some(h.channel) == r.channel_id).cloned().collect()) }
    fn now(&self) -> i64 { match self.now.load(Relaxed) { 0 => now_ms(), n => n } }
    fn runs(&self) -> bool { self.runs }
}
struct T { r: Arc<Recordings<Fake>>, p: i64, one: Channel, two: Channel, _dir: crate::db::tempfile_dir::Dir, folder: tempfile::TempDir }
fn made(runs: bool, base: &str) -> T {
    let (dir, db) = test_db();
    let db = Arc::new(db);
    let p = provider(&db, "P");
    let (a, b) = (channel_row(&db, p, 0, "1"), channel_row(&db, p, 0, "2"));
    let folder = tempfile::tempdir().unwrap();
    let host = Fake { db: Some(db.clone()), on: true.into(), early: 2.into(), late: 5.into(), now: if runs { 0 } else { NOW }.into(), folder: folder.path().join("made/when needed"), runs, base: base.into(), ..Default::default() };
    let r = Recordings::new(db, Arc::new(Http::new()), host);
    let (one, two) = (r.host.channel(a).unwrap(), r.host.channel(b).unwrap());
    T { r, p, one, two, _dir: dir, folder }
}
fn t() -> T { made(false, "") }
fn prog(start: i64, stop: i64, title: &str) -> Programme { Programme { title: title.into(), start, stop, ..Default::default() } }
impl T {
    fn only(&self) -> RecordingRow { let mut l = self.r.all_rows().unwrap(); assert_eq!(l.len(), 1); l.remove(0) }
    fn last(&self) -> Option<Prompt> { lock(&self.r.host.said).last().cloned() }
    fn text(&self) -> String { match self.last() { Some(Prompt::Notice { text, .. }) => text, p => panic!("{p:?}") } }
    fn limit(&self, n: i64) { *lock(&self.r.host.limit) = Some(n); }
    fn watch(&self, p: Option<i64>) { *lock(&self.r.host.watching) = p; }
    fn at(&self, now: i64) { self.r.host.now.store(now, Relaxed); }
    fn started(&self) -> Vec<i64> { let mut l: Vec<i64> = lock(&self.r.running).keys().copied().collect(); l.sort_unstable(); l }
    fn end(&self, id: i64) { lock(&self.r.running).remove(&id); self.r.set(id, Status::Done, None).unwrap(); }
    fn stops(&self) -> u64 { self.r.host.stops.load(Relaxed) }
    fn starts(&self) -> Vec<i64> { let mut l: Vec<i64> = self.r.all_rows().unwrap().iter().filter_map(|r| r.programme_start).collect(); l.sort_unstable(); l }
}

#[test] fn the_gate() {
    assert_eq!([gate(None, 9, 0), gate(Some(2), 1, 1), gate(Some(1), 1, 1), gate(Some(1), 1, 0), gate(Some(1), 2, 1)], [Gate::Go, Gate::Go, Gate::Ask, Gate::NoFree, Gate::NoFree]);
}
#[test] fn free_space_in_words() { assert_eq!([free_text(None), free_text(Some(3_800_000_000)), free_text(Some(2_000_000_000))], ["Free space unknown", "About 3.8 GB free ≈ 1 h 54 min HD", "About 2.0 GB free ≈ 1 h HD"]); }

#[test] fn record_now_ends_with_the_programme_or_after_four_hours() {
    let t = t();
    t.r.record_now(&t.one, Some(&prog(NOW - 10 * MIN, NOW + 20 * MIN, "News"))).unwrap();
    let r = t.only();
    assert_eq!((r.scheduled_start, r.scheduled_end, r.title.as_str(), r.programme_start), (NOW, NOW + 25 * MIN, "News", None));
    assert_eq!((t.started(), t.text()), (vec![r.id], "Recording News".into()));
    let t = self::t();
    t.r.record_now(&t.one, None).unwrap();
    assert_eq!((t.only().scheduled_end, t.only().title), (NOW + 240 * MIN, "Live recording".into()));
}
#[test] fn record_now_asks_before_watching_stops() {
    let t = t(); t.limit(1); t.watch(Some(t.p));
    t.r.record_now(&t.one, None).unwrap();
    let Some(Prompt::StopsWatching { row, .. }) = t.last() else { panic!() };
    assert!(t.started().is_empty() && t.r.all_rows().unwrap().is_empty());
    t.r.record_instead(*row).unwrap();
    assert_eq!((t.stops(), t.started().len()), (1, 1));
    // Something on another playlist doesn't count.
    let t = self::t(); t.limit(1); t.watch(Some(999));
    t.r.record_now(&t.one, None).unwrap();
    assert_eq!((t.stops(), t.started().len()), (0, 1));
}
#[test] fn scheduling_adds_the_minutes_and_says_when_it_overlaps() {
    let t = t(); t.limit(1);
    t.r.schedule(&t.one, &prog(NOW + 60 * MIN, NOW + 90 * MIN, "Film")).unwrap();
    let r = t.only();
    assert_eq!((r.scheduled_start, r.scheduled_end, r.programme_start), (NOW + 58 * MIN, NOW + 95 * MIN, Some(NOW + 60 * MIN)));
    assert_eq!(t.last(), Some(Prompt::Scheduled { title: "Film".into(), start: NOW + 60 * MIN, over: false }));
    // The same channel right after: one connection, both whole.
    t.r.schedule(&t.one, &prog(NOW + 90 * MIN, NOW + 120 * MIN, "B")).unwrap();
    assert!(matches!(t.last(), Some(Prompt::Scheduled { over: false, .. })));
    t.r.schedule(&t.two, &prog(NOW + 60 * MIN, NOW + 90 * MIN, "C")).unwrap();
    assert!(matches!(t.last(), Some(Prompt::Scheduled { over: true, .. })));
    assert_eq!(t.r.marks().unwrap(), [(t.one.id, NOW + 60 * MIN), (t.one.id, NOW + 90 * MIN), (t.two.id, NOW + 60 * MIN)].into());
}
#[test] fn the_warning_and_its_two_answers() {
    for keep in [true, false] {
        let t = t(); t.limit(1); t.watch(Some(t.p));
        t.r.schedule(&t.one, &prog(NOW + 10 * MIN, NOW + 30 * MIN, "News")).unwrap();
        let id = t.only().id;
        t.at(NOW + 6 * MIN); t.r.tick().unwrap();
        assert!(matches!(t.last(), Some(Prompt::Scheduled { .. })));
        t.at(NOW + 7 * MIN); t.r.tick().unwrap(); t.r.tick().unwrap();
        assert_eq!(lock(&t.r.host.said)[1..], [Prompt::StartsSoon { id, title: "News".into(), channel: "1".into(), deadline: NOW + 8 * MIN }]);
        if keep { t.r.keep_watching(id).unwrap(); }
        t.at(NOW + 8 * MIN); t.r.tick().unwrap();
        if keep { assert_eq!((t.only().status, t.only().reason.as_deref(), t.stops(), t.started()), (Status::Skipped, Some("Skipped — you were watching"), 0, vec![])); }
        else { assert_eq!((t.stops(), t.started()), (1, vec![id])); assert!(matches!(t.last(), Some(Prompt::Notice { leave: true, .. }))); t.r.tick().unwrap(); assert_eq!(t.stops(), 1); }
    }
    // With a connection to spare nothing is asked.
    let t = t(); t.limit(2); t.watch(Some(t.p));
    t.r.schedule(&t.one, &prog(NOW + 3 * MIN, NOW + 30 * MIN, "News")).unwrap();
    t.at(NOW + 30_000); t.r.tick().unwrap(); t.at(NOW + MIN); t.r.tick().unwrap();
    assert_eq!((lock(&t.r.host.said).len(), t.stops(), t.started().len()), (1, 0, 1));
}
#[test] fn a_slow_provider_does_not_hold_up_the_start() {
    let t = t(); t.limit(1); t.r.schedule(&t.one, &prog(NOW, NOW + 30 * MIN, "News")).unwrap(); // its limit is known now
    t.watch(Some(t.p)); t.r.host.slow.store(true, Relaxed);
    t.r.tick().unwrap();
    assert_eq!((t.stops(), t.started().len()), (1, 1));
}
#[test] fn what_cannot_start_says_why() {
    let t = t(); t.limit(1);
    t.r.schedule(&t.one, &prog(NOW + 10 * MIN, NOW + 30 * MIN, "A")).unwrap();
    t.r.schedule(&t.two, &prog(NOW + 10 * MIN, NOW + 30 * MIN, "B")).unwrap();
    t.r.schedule(&t.one, &prog(NOW + 10 * MIN, NOW + 30 * MIN, "C")).unwrap(); // shares A's connection
    t.at(NOW + 9 * MIN); t.r.tick().unwrap();
    let of = |n: &str| t.r.all_rows().unwrap().into_iter().find(|r| r.title == n).unwrap();
    assert_eq!((of("B").status, of("B").reason.as_deref()), (Status::Failed, Some("No free connection")));
    assert_eq!(t.started(), [of("A").id, of("C").id]);
    // Its channel is gone; the computer slept through one; one was cut off.
    let t = self::t();
    t.r.schedule(&t.one, &prog(NOW + 10 * MIN, NOW + 30 * MIN, "A")).unwrap();
    t.r.schedule(&t.two, &prog(NOW + 10 * MIN, NOW + 20 * MIN, "B")).unwrap();
    t.r.db.tx(|c| c.execute("DELETE FROM channel WHERE id = ?", [t.one.id])).unwrap();
    t.at(NOW + 26 * MIN); t.r.tick().unwrap();
    let of = |n: &str| t.r.all_rows().unwrap().into_iter().find(|r| r.title == n).unwrap();
    assert_eq!((of("A").reason.as_deref(), of("B").status), (Some(GONE), Status::Missed));
    t.r.set(of("A").id, Status::Recording, None).unwrap();
    t.r.closing.store(true, Relaxed); t.r.begin().unwrap();
    assert_eq!((of("A").status, of("A").reason.as_deref(), of("A").actual_end), (Status::Stopped, Some(CLOSED), Some(NOW + 26 * MIN)));
}
#[test] fn watching_what_a_recording_needs() {
    let t = t(); t.limit(1); t.r.learn_limit(t.p);
    assert!(!t.r.blocks(t.p));
    t.r.record_now(&t.one, Some(&prog(NOW, NOW + 30 * MIN, "Match"))).unwrap();
    let id = t.only().id;
    assert!(t.r.blocks(t.p) && !t.r.blocks(999));
    assert_eq!(t.last(), Some(Prompt::StopToWatch { title: "Match".into(), ids: vec![id] }));
    t.r.keep_recording();
    assert!(t.r.blocks(t.p));
    assert_eq!(t.text(), "Recording Match is using your only connection");
    // Stopped, it lets go a moment later.
    let r = t.r.clone();
    let end = std::thread::spawn(move || { while !lock(&r.running)[&id].stop.load(Relaxed) { std::thread::sleep(Duration::from_millis(10)); } lock(&r.running).remove(&id); r.ended.notify_all(); });
    t.r.stop_to_watch(&[id]); end.join().unwrap();
    assert!(!t.r.blocks(t.p));
    let t = self::t(); t.limit(2); t.r.learn_limit(t.p);
    t.r.record_now(&t.one, None).unwrap();
    assert!(!t.r.blocks(t.p));
}
#[test] fn cancelling_times_and_switching_off() {
    let t = t();
    t.r.schedule(&t.one, &prog(NOW + 60 * MIN, NOW + 90 * MIN, "A")).unwrap();
    let r = t.only();
    t.r.retime(&r, NOW - 5, NOW + 70 * MIN).unwrap();
    assert_eq!((t.only().scheduled_start, t.only().scheduled_end), (NOW, NOW + 70 * MIN));
    t.r.retime(&r, NOW + 9 * MIN, NOW + 8 * MIN).unwrap();
    assert_eq!(t.only().scheduled_start, NOW);
    t.r.cancel(r.id).unwrap();
    assert!(t.r.all_rows().unwrap().is_empty());
    t.r.schedule(&t.one, &prog(NOW + 60 * MIN, NOW + 90 * MIN, "A")).unwrap(); t.r.record_now(&t.two, None).unwrap();
    t.r.turn_off().unwrap();
    assert_eq!((t.only().title.as_str(), lock(&t.r.running).values().all(|l| l.stop.load(Relaxed))), ("Live recording", true));
}
#[test] fn downloads_one_at_a_time_never_stop_what_plays() {
    let t = t(); t.limit(1); t.r.host.one.store(true, Relaxed);
    for n in 1..=3 { t.r.download(t.p, "Series", &format!("E{n}"), None, None, &format!("http://s/{n}.mkv")).unwrap(); }
    let first = t.started();
    assert_eq!((first.len(), t.text()), (1, "E3 downloads after the one running now".into()));
    t.r.next_download().unwrap(); assert_eq!(t.started(), first);
    t.end(first[0]); t.watch(Some(t.p)); t.r.next_download().unwrap();
    assert_eq!((t.started().len(), t.stops()), (0, 0));
    t.watch(None); t.r.next_download().unwrap();
    assert_eq!(t.r.get(t.started()[0]).unwrap().unwrap().title, "E2");
    let t = self::t();
    for n in 1..=3 { t.r.download(t.p, "Series", &format!("E{n}"), None, None, "http://s/1.mkv").unwrap(); }
    assert_eq!(t.started().len(), 3);
}

// --- Series and keywords ---

fn rules_t() -> T { let t = t(); t.r.host.early.store(0, Relaxed); t.r.host.late.store(0, Relaxed); t }
fn hit(c: &Channel, at: i64, title: &str, ep: Option<&str>, desc: Option<&str>) -> Hit { Hit { channel: c.id, p: Programme { title: title.into(), desc: desc.map(Into::into), episode_num: ep.map(Into::into), start: NOW + at, stop: NOW + at + 30 * MIN } } }
fn show(c: &Channel, at: i64, ep: &str) -> Hit { hit(c, at, "Show", Some(ep), None) }
impl T {
    fn series(&self, any: bool) -> RecordRuleRow { RecordRuleRow { provider_id: self.p, text: "Show".into(), channel_id: Some(self.one.id), any_channel: any, ..Default::default() } }
    fn guide(&self, l: Vec<Hit>) { *lock(&self.r.host.guide) = l; }
}

#[test] fn each_episode_once_and_only_the_exact_title() {
    let t = rules_t();
    t.guide(vec![show(&t.one, HOUR, "S1 E1"), show(&t.one, 5 * HOUR, "S1 E1"), show(&t.one, DAY, "S1 E2"), hit(&t.one, 2 * HOUR, "Show Extra", Some("1"), None), show(&t.two, HOUR, "S1 E3")]);
    t.r.save_rule(t.series(false)).unwrap();
    assert_eq!(t.text(), "Show: new episodes will be recorded. Scheduled now: 2");
    t.r.apply_rules().unwrap(); t.r.save_rule(t.series(false)).unwrap();
    assert_eq!((t.starts(), t.r.rules().unwrap().len()), (vec![NOW + HOUR, NOW + DAY], 1));
    // Changed to any channel, it is worked out again.
    let rule = t.r.rules().unwrap().remove(0);
    t.r.save_rule(RecordRuleRow { any_channel: true, ..rule }).unwrap();
    assert_eq!((t.starts().len(), t.r.rules().unwrap().len()), (3, 1));
}
#[test] fn cancelled_stays_away_and_failed_is_tried_again() {
    let t = rules_t();
    t.guide(vec![show(&t.one, HOUR, "1"), show(&t.one, 5 * HOUR, "1"), show(&t.one, 2 * HOUR, "2"), show(&t.one, 6 * HOUR, "2")]);
    t.r.save_rule(t.series(false)).unwrap();
    let l = t.r.all_rows().unwrap();
    t.r.cancel(l[0].id).unwrap(); t.r.set(l[1].id, Status::Failed, Some("x")).unwrap();
    t.r.apply_rules().unwrap();
    assert_eq!(t.starts(), [NOW + 2 * HOUR, NOW + 6 * HOUR]);
}
#[test] fn a_deleted_episode_does_not_come_back_and_a_deleted_rule_clears_what_waits() {
    let t = rules_t();
    t.guide(vec![show(&t.one, HOUR, "1"), show(&t.one, 5 * HOUR, "1"), show(&t.one, 7 * HOUR, "2")]);
    t.r.save_rule(t.series(false)).unwrap();
    let id = t.r.all_rows().unwrap()[0].id;
    t.r.set(id, Status::Done, None).unwrap(); t.r.delete(id).unwrap(); t.r.apply_rules().unwrap();
    assert_eq!(t.starts(), [NOW + 7 * HOUR]);
    t.r.set(t.only().id, Status::Done, None).unwrap();
    lock(&t.r.host.guide).push(show(&t.one, 9 * HOUR, "3"));
    t.r.apply_rules().unwrap(); t.r.delete_rule(t.r.rules().unwrap()[0].id).unwrap();
    assert_eq!(t.only().status, Status::Done);
    t.r.delete(t.only().id).unwrap(); // its rule is gone
}
#[test] fn any_channel_prefers_the_one_that_fits() {
    let t = rules_t(); t.limit(1);
    t.guide(vec![show(&t.two, HOUR, "1"), show(&t.one, HOUR, "1"), show(&t.two, 3 * HOUR, "2"), show(&t.two, 5 * HOUR, "2")]);
    t.r.add(&t.one, &hit(&t.one, 3 * HOUR, "Film", None, None).p, None).unwrap();
    t.r.save_rule(t.series(true)).unwrap();
    let l = t.r.all_rows().unwrap();
    assert_eq!(l.iter().map(|r| (r.channel_id.unwrap(), r.programme_start.unwrap() - NOW)).collect::<Vec<_>>(), [(t.one.id, HOUR), (t.one.id, 3 * HOUR), (t.two.id, 5 * HOUR)]);
    assert!(t.r.over(&l).is_empty());
}
#[test] fn a_moved_programme_takes_its_recording_along() {
    let t = rules_t();
    t.guide(vec![hit(&t.one, 4 * HOUR, "Show", None, Some("Ep"))]); t.r.save_rule(t.series(false)).unwrap();
    t.guide(vec![hit(&t.one, 5 * HOUR, "Show", None, Some("Ep"))]); t.r.apply_rules().unwrap();
    assert_eq!((t.only().scheduled_start, t.only().scheduled_end), (NOW + 5 * HOUR, NOW + 5 * HOUR + 30 * MIN));
}
#[test] fn what_is_a_repeat_and_what_is_not() {
    let n = |l: fn(&T) -> Vec<Hit>| { let t = rules_t(); t.guide(l(&t)); t.r.save_rule(t.series(false)).unwrap(); t.r.all_rows().unwrap().into_iter().map(|r| r.episode_num.unwrap()).collect::<Vec<_>>() };
    // A news channel all day; a daily programme with one number for all.
    assert_eq!(n(|t| (1..=5).map(|i| hit(&t.one, i * HOUR, "Show", Some(".139."), Some("Round-up."))).collect()).len(), 5);
    assert_eq!(n(|t| (0..5).map(|i| show(&t.one, HOUR + i * DAY, "1")).collect()).len(), 5);
    // One shown every day of the week, beside a new one each day.
    assert_eq!(n(|t| (0..5).map(|i| show(&t.one, HOUR + i * DAY, "S1 E1")).chain((1..=3).map(|i| show(&t.one, 3 * HOUR + i * DAY, &format!("S1 E{}", i + 1)))).collect()), ["S1 E1", "S1 E2", "S1 E3", "S1 E4"]);
    let p = |day: i64, d: &str| hit(&Channel::default(), day * DAY, "News", None, Some(d));
    let g = general_details(&[p(1, "The latest."), p(2, "The latest."), p(3, "The latest."), p(1, "Special"), p(2, "Special")]);
    assert_eq!(g, ["the latest.".to_string()].into());
    assert_ne!(episode_key("News", None, Some("The latest."), 1, &g), episode_key("News", None, Some("The latest."), 2, &g));
    assert_eq!(episode_key("News", None, Some("Special"), 1, &g), episode_key("news ", None, Some("special"), 2, &g));
}
#[test] fn over_the_limit_counts_channels_at_one_moment() {
    let r = |id, from, to| RecordingRow { id, provider_id: 1, channel_id: Some(id), scheduled_start: from, scheduled_end: to, ..Default::default() };
    let l = [r(1, 0, 10), r(2, 5, 15), r(3, 12, 20), r(4, 30, 40)];
    assert_eq!(over_limit(&l, |_| Some(1)), [1, 2, 3].into());
    assert!(over_limit(&l, |_| Some(2)).is_empty() && over_limit(&l, |_| None).is_empty()); // 1 and 3 never run together
}
#[test] fn episode_numbers_as_people_write_them() { assert_eq!(["1.4.0/1", ".139.", "2..", "S01E02", "12", ".."].map(episode_label), ["S2 E5", "E140", "S3", "S01E02", "12", ""]); }

// --- Making them, from a real server ---

/// Waits for the recording to end.
fn done(t: &T, id: i64) -> RecordingRow { for _ in 0..400 { if !lock(&t.r.running).contains_key(&id) { return t.r.get(id).unwrap().unwrap(); } std::thread::sleep(Duration::from_millis(25)); } panic!("it never ended") }
fn runs(f: impl Fn(&str, &str) -> Answer + Send + Sync + 'static) -> (T, Server) { let s = Server::new(f); (made(true, &s.base), s) }

#[test] fn a_live_recording_has_its_file_details_and_row() {
    let (t, s) = runs(|_, _| { std::thread::sleep(Duration::from_millis(20)); vec![7; 300_000].into() });
    let now = now_ms();
    t.r.record_now(&t.one, Some(&Programme { desc: Some("d".into()), ..prog(now - 1000, now + 1500 - 5 * MIN, "A/B") })).unwrap();
    let id = t.only().id;
    assert_eq!((t.r.live_channels(), t.only().status), ([(t.one.id, id)].into(), Status::Recording));
    let r = done(&t, id);
    assert_eq!((r.status, r.reason.clone()), (Status::Done, None));
    let file = PathBuf::from(r.location.clone().unwrap());
    assert!(file.starts_with(t.folder.path()) && file.file_name().unwrap().to_str().unwrap().starts_with("1 - A B - "));
    assert!(r.bytes >= 300_000 && std::fs::metadata(&file).unwrap().len() == r.bytes as u64, "{}", r.bytes);
    let i: names::Info = serde_json::from_slice(&std::fs::read(names::info_name(file.to_str().unwrap())).unwrap()).unwrap();
    assert_eq!((i.title.as_str(), i.description.as_deref()), ("A/B", Some("d")));
    assert!(s.seen.lock().unwrap().iter().all(|p| p == "/1"));
    // Without its row, as one a TV box saved there.
    t.r.forget(id).unwrap();
    let l = t.r.list().unwrap();
    assert!(l.len() == 1 && l[0].id < 0 && l[0].title == "A/B" && playable(&l[0]));
    t.r.save(&r).unwrap(); assert_eq!(t.r.list().unwrap().len(), 1);
    t.r.delete(id).unwrap();
    assert!(!file.exists() && t.r.list().unwrap().is_empty() && std::fs::read_dir(file.parent().unwrap()).unwrap().next().is_none());
}
#[test] fn stopped_by_hand_or_by_the_app_closing() {
    let (t, _s) = runs(|_, _| { std::thread::sleep(Duration::from_millis(20)); vec![7; 300_000].into() });
    for quit in [false, true] {
        t.r.record_now(&t.one, None).unwrap();
        let id = t.r.all_rows().unwrap()[0].id;
        std::thread::sleep(Duration::from_millis(600));
        if quit { t.r.quit(); } else { t.r.stop(id).unwrap(); }
        let r = done(&t, id);
        assert_eq!((r.status, r.reason.as_deref(), r.bytes > 0), (Status::Stopped, quit.then_some(CLOSED), true));
    }
}
#[test] fn the_past_takes_the_second_link_and_a_refusal_leaves_no_file() {
    let (t, _s) = runs(|p, _| if p == "/past.ts" { vec![3; 1000].into() } else { Answer::status(404) });
    t.r.record_past(&t.one, &prog(NOW, NOW + 5, "Old")).unwrap();
    let r = done(&t, t.only().id);
    assert_eq!((r.status, r.bytes, from_past(&r)), (Status::Done, 1000, true));
    t.r.record_now(&t.one, None).unwrap();
    let id = t.r.all_rows().unwrap().into_iter().find(|r| r.title == "Live recording").unwrap().id;
    let r = done(&t, id);
    assert_eq!((r.status, r.reason.as_deref(), r.location), (Status::Failed, Some("Failed — the channel didn't start (HTTP 404)"), None));
    assert_eq!(t.text(), "Live recording: Failed — the channel didn't start (HTTP 404)");
    assert_eq!(std::fs::read_dir(t.r.host.settings().folder).unwrap().count(), 2);
}
#[test] fn a_server_that_is_still_busy_is_asked_again() {
    let n = AtomicU64::new(0);
    let (t, _s) = runs(move |_, _| if n.fetch_add(1, Relaxed) == 0 { Answer::status(409) } else { std::thread::sleep(Duration::from_millis(20)); vec![1; 5000].into() });
    let now = now_ms();
    t.r.record_now(&t.one, Some(&prog(now, now + 2500 - 5 * MIN, "A"))).unwrap();
    let r = done(&t, t.only().id);
    assert!(r.status == Status::Done && r.bytes > 0, "{r:?}");
}
#[test] fn a_broken_download_goes_on_in_its_file() {
    let (t, _s) = runs(|_, h| match h.to_lowercase().split("range: bytes=").nth(1).and_then(|r| r.split('-').next()?.parse::<usize>().ok()) { Some(n) => Answer { status: 206, ..Answer::from((n..5000).map(|i| (i % 251) as u8).collect::<Vec<_>>()) }, None => (0..5000).map(|i| (i % 251) as u8).collect::<Vec<_>>().into() });
    t.r.download(t.p, "Series", "E1", None, None, "http://s/film.mkv").unwrap();
    let r = done(&t, t.only().id);
    let file = r.location.clone().unwrap();
    assert!(r.status == Status::Done && file.ends_with(".mkv"));
    let whole = std::fs::read(&file).unwrap();
    // As if it had broken off part-way.
    std::fs::OpenOptions::new().write(true).open(&file).unwrap().set_len(1234).unwrap();
    t.r.db.tx(|c| c.execute("UPDATE recording SET status = 'STOPPED', bytes = 1234", [])).unwrap();
    t.r.resume(r.id).unwrap();
    assert_eq!((done(&t, r.id).status, std::fs::read(&file).unwrap()), (Status::Done, whole));
}

// --- Dispatcharr's own ---

#[test] fn a_dispatcharr_playlist_with_a_key_records_on_its_server() {
    let s = Server::new(|p, h| match p {
        "/api/channels/channels/" => r#"[{"id":12,"uuid":"2","tvg_id":"t1"}]"#.into(),
        "/api/channels/recordings/" if h.starts_with("POST") => { assert!(h.contains("X-API-Key: k1") || h.contains("x-api-key: k1")); assert!(h.contains(r#""channel":12"#) && h.contains("start_time")); r#"{"id":44}"#.into() }
        "/api/channels/recordings/" => r#"{"results":[{"id":7,"channel":12,"start_time":"2030-01-01T10:00:00Z","end_time":"2030-01-01T11:00:00Z","custom_properties":{"program":{"title":"Match"}}},{"id":8,"channel":99,"start_time":"2020-01-01T10:00:00Z","end_time":"2020-01-01T11:00:00Z","custom_properties":{"status":"interrupted","channel_name":"X"}}]}"#.into(),
        "/api/channels/recordings/7/" => Answer::status(500),
        "/api/channels/series-rules/" => { assert!(h.contains(r#""tvg_id":"t1""#)); "{}".into() }
        _ => "{}".into(),
    });
    let t = t();
    let key = |k: &str| { let mut p = t.r.db.provider(t.p).unwrap().unwrap(); (p.r#type, p.url, p.password) = (ProviderType::Dispatcharr, s.base.clone(), Some(k.into())); t.r.db.save_provider(&p).unwrap(); };
    use crate::model::ProviderType;
    key("k1");
    // Its link ends in the uuid "2"; channel 1 isn't on the server.
    t.r.record_now(&t.two, None).unwrap();
    let r = t.only();
    assert_eq!((r.server_id, r.status, r.location.unwrap(), t.started()), (Some(44), Status::Recording, format!("{}/api/channels/recordings/44/file/", s.base), vec![]));
    assert_eq!(t.r.server_headers(&t.only()), [("X-API-Key".to_string(), "k1".to_string())]);
    t.r.schedule(&t.one, &prog(NOW + HOUR, NOW + 2 * HOUR, "A")).unwrap();
    assert_eq!((t.text(), t.r.all_rows().unwrap().len()), ("Can't reach the Dispatcharr server".into(), 1));
    // Made to match the server's list: 44 isn't on it.
    t.r.sync_servers().unwrap();
    let of = |i: i64| t.r.all_rows().unwrap().into_iter().find(|r| r.server_id == Some(i)).unwrap();
    assert_eq!((of(44).status, of(44).location), (Status::Stopped, None));
    assert_eq!((of(7).status, of(7).channel_id, of(7).title.as_str()), (Status::Scheduled, Some(t.two.id), "Match"));
    assert_eq!((of(8).reason.as_deref(), of(8).channel_name.as_str()), (Some("Stopped on the server"), "X"));
    t.r.delete(of(7).id).unwrap(); assert_eq!(of(7).title, "Match"); // the server couldn't
    t.r.delete(of(8).id).unwrap(); assert_eq!(t.r.all_rows().unwrap().len(), 2);
    t.r.save_rule(RecordRuleRow { provider_id: t.p, text: "Match".into(), channel_id: Some(t.two.id), ..Default::default() }).unwrap();
    assert!(t.r.rules().unwrap()[0].server);
    assert!(s.seen.lock().unwrap().iter().any(|p| p.ends_with("/series-rules/evaluate/")));
    // Without a key: here.
    key(""); t.r.sync_servers().unwrap();
    assert!(t.r.all_rows().unwrap().is_empty());
    t.r.record_now(&t.two, None).unwrap();
    assert_eq!((t.only().server_id, t.started().len()), (None, 1));
}
#[test] fn a_refused_key_records_here() {
    let s = Server::new(|_, _| Answer::status(401));
    let t = t();
    let mut p = t.r.db.provider(t.p).unwrap().unwrap(); (p.r#type, p.url, p.password) = (crate::model::ProviderType::Dispatcharr, s.base.clone(), Some("k".into())); t.r.db.save_provider(&p).unwrap();
    t.r.record_now(&t.one, None).unwrap();
    assert_eq!((t.only().server_id, t.started().len(), s.seen.lock().unwrap().len()), (None, 1, 1));
    t.r.record_now(&t.two, None).unwrap();
    assert_eq!(s.seen.lock().unwrap().len(), 1); // not asked again
}
