//! Recording by itself: a series (the title is the rule's text) or a keyword (the title has its words).
use super::{Host, Programme, Prompt, Recordings, Status};
use crate::{Result, db::{all, rows::{RecordRuleRow, RecordingRow}}};
use chrono::{Local, NaiveDate, TimeZone};
use regex::Regex;
use std::{collections::{HashMap, HashSet}, sync::{Arc, LazyLock}};

const AHEAD: i64 = 7 * 86_400_000;
const MOVED: i64 = 3 * 3_600_000;
const PER_RULE: usize = 50;
const IN_ALL: usize = 150;

/// A programme in the guide and its channel.
#[derive(Clone, Debug, PartialEq)]
pub struct Hit { pub channel: i64, pub p: Programme }

fn norm(s: &str) -> String { s.to_lowercase().split_whitespace().collect::<Vec<_>>().join(" ") }

/// Which episode this is: by its number, else its description, else only its start (never taken for a repeat). `general`: see [`general_details`].
pub fn episode_key(title: &str, number: Option<&str>, desc: Option<&str>, start: i64, general: &HashSet<String>) -> String {
    let known = [number.filter(|n| n.contains(|c: char| c.is_ascii_digit())), desc].into_iter().flatten().map(norm).find(|s| !s.is_empty() && !general.contains(s));
    format!("{}|{}", norm(title), known.unwrap_or_else(|| format!("@{start}")))
}
/// Numbers and descriptions that don't tell a title's episodes apart. A number: four or more times on one channel, all in one day (a
/// news channel) or with no other number for the title; else it is an episode repeated often. A description ("The latest news."): four
/// or more times on one channel, or on three or more days.
pub fn general_details(hits: &[Hit]) -> HashSet<String> {
    let day = |h: &Hit| -> NaiveDate { Local.timestamp_millis_opt(h.p.start).single().unwrap_or_default().date_naive() };
    type Groups<'a> = HashMap<(String, String), Vec<&'a Hit>>;
    fn groups<'a>(hits: &'a [Hit], of: impl Fn(&Programme) -> Option<&str>) -> Groups<'a> {
        let mut g = Groups::new();
        for h in hits { if let Some(v) = of(&h.p).filter(|v| !v.trim().is_empty()) { g.entry((norm(&h.p.title), norm(v))).or_default().push(h); } }
        g
    }
    fn often<'a>(l: impl Iterator<Item = &'a &'a Hit>) -> bool { let mut n: HashMap<i64, usize> = HashMap::new(); l.for_each(|h| *n.entry(h.channel).or_default() += 1); n.values().any(|&n| n >= 4) }
    let numbers = groups(hits, |p| p.episode_num.as_deref());
    let mut per_title: HashMap<&str, usize> = HashMap::new();
    for k in numbers.keys() { *per_title.entry(&k.0).or_default() += 1; }
    let days = |l: &[&Hit]| l.iter().map(|h| day(h)).collect::<HashSet<_>>();
    let mut out: HashSet<String> = numbers.iter().filter(|(k, l)| if per_title[k.0.as_str()] == 1 { often(l.iter()) } else { days(l).iter().any(|d| often(l.iter().filter(|h| day(h) == *d))) }).map(|(k, _)| k.1.clone()).collect();
    out.extend(groups(hits, |p| p.desc.as_deref()).into_iter().filter(|(_, l)| days(l).len() >= 3 || often(l.iter())).map(|(k, _)| k.1));
    out
}
/// A guide's episode number as people read it: XMLTV's "1.4.0/1", counted from 0, is S2 E5; any other form stays as it is.
pub fn episode_label(num: &str) -> String {
    static NS: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"^\s*(\d*)[^.]*\.\s*(\d*)[^.]*(\..*)?$").unwrap());
    let Some(m) = NS.captures(num) else { return num.into() };
    let part = |i: usize, l: &str| m[i].parse::<i64>().ok().map(|n| format!("{l}{}", n + 1));
    [part(1, "S"), part(2, "E")].into_iter().flatten().collect::<Vec<_>>().join(" ")
}
/// The recordings, waiting or running, that need more channels at once than their login allows (`limit` none = unknown).
pub fn over_limit(rows: &[RecordingRow], limit: impl Fn(i64) -> Option<i64>) -> HashSet<i64> {
    rows.iter().filter(|r| {
        let Some(max) = limit(r.provider_id) else { return false };
        let over: Vec<_> = rows.iter().filter(|o| o.provider_id == r.provider_id && o.scheduled_start < r.scheduled_end && o.scheduled_end > r.scheduled_start).collect();
        over.iter().any(|o| {
            let t = o.scheduled_start.max(r.scheduled_start);
            over.iter().filter(|x| x.scheduled_start <= t && x.scheduled_end > t).map(|x| x.channel_id).collect::<HashSet<_>>().len() as i64 > max
        })
    }).map(|r| r.id).collect()
}
pub fn categories(r: &RecordRuleRow) -> Vec<i64> { r.category_ids.split(',').filter_map(|s| s.parse().ok()).collect() }

/// Got nothing, or only a part because something went wrong: a later repeat is worth recording.
fn incomplete(r: &RecordingRow) -> bool { matches!(r.status, Status::Failed | Status::Missed | Status::Skipped) || r.status == Status::Stopped && r.reason.is_some() }

impl<H: Host> Recordings<H> {
    pub fn rules(&self) -> Result<Vec<RecordRuleRow>> { self.db.read(|c| all(c, "SELECT * FROM record_rule ORDER BY text COLLATE NOCASE", [], RecordRuleRow::from_row)) }

    pub fn save_rule(self: &Arc<Self>, rule: RecordRuleRow) -> Result<()> {
        let mut r = rule;
        // A series picked on a channel of a Dispatcharr server with a key becomes the server's own; keywords stay here.
        if let Some(ch) = r.channel_id.filter(|_| !r.keyword) { match self.server_series(ch, &r.text) { Ok(on) => r.server = on, Err(e) => { self.host.prompt(Prompt::Notice { text: e, leave: false }); return Ok(()); } } }
        {
            let _one = super::lock(&self.ruling);
            if r.id != 0 { self.forget_waiting(r.id)?; } // changed: what it had waiting is worked out again
            else if self.rules()?.into_iter().any(|x| RecordRuleRow { id: 0, ..x } == r) { return Ok(()); }
            let id = self.db.tx(|c| r.insert(c))?;
            if r.id == 0 { r.id = id; }
        }
        self.apply_rules()?;
        let n = if r.server { self.sync_server(r.provider_id)?; self.all_rows()?.into_iter().filter(|x| x.server_id.is_some() && x.provider_id == r.provider_id && x.status == Status::Scheduled && norm(&x.title) == norm(&r.text)).count() }
            else { self.with(&[Status::Scheduled])?.into_iter().filter(|x| x.rule_id == Some(r.id)).count() };
        self.host.prompt(Prompt::Notice { text: format!("{}: new episodes will be recorded. Scheduled now: {n}", r.text), leave: false });
        Ok(())
    }
    pub fn delete_rule(&self, id: i64) -> Result<()> {
        if let Some(r) = self.rules()?.into_iter().find(|r| r.id == id && r.server) { self.remove_server_series(&r); }
        let _one = super::lock(&self.ruling);
        self.forget_waiting(id)?;
        self.db.tx(|c| c.execute("DELETE FROM record_rule WHERE id = ?", [id]).map(|_| ()))
    }
    fn forget_waiting(&self, rule: i64) -> Result<()> { for r in self.with(&[Status::Scheduled])? { if r.rule_id == Some(rule) { self.forget(r.id)?; } } Ok(()) }

    /// Turns the rules into scheduled recordings: after each guide update, at the start and when a rule is saved.
    pub fn apply_rules(&self) -> Result<()> {
        let _one = super::lock(&self.ruling);
        if !self.host.settings().on { return Ok(()); }
        self.follow_guide()?;
        let mut rules = self.rules()?;
        rules.sort_by_key(|r| r.id);
        for r in rules.iter().filter(|r| !r.server) { self.schedule_rule(r)?; }
        Ok(())
    }
    fn schedule_rule(&self, rule: &RecordRuleRow) -> Result<()> {
        let now = self.host.now();
        let mut hits = self.host.airings(rule)?;
        hits.retain(|h| h.p.start > now && h.p.start < now + AHEAD && (rule.keyword || norm(&h.p.title) == norm(&rule.text)));
        if hits.is_empty() { return Ok(()); }
        self.learn_limit(rule.provider_id);
        let general = general_details(&hits);
        let seen: HashSet<String> = self.db.read(|c| all(c, "SELECT episode FROM record_seen WHERE ruleId = ?", [rule.id], |r| r.get(0)))?.into_iter().collect();
        let mut rows = self.with(Status::ALL)?;
        let taken: HashSet<String> = rows.iter().filter(|r| !incomplete(r)).map(|r| r.episode_key.clone().unwrap_or_else(|| episode_key(&r.title, r.episode_num.as_deref(), r.description.as_deref(), r.programme_start.unwrap_or(r.scheduled_start), &general))).collect();
        let waits = |r: &&RecordingRow| r.status == Status::Scheduled;
        let mut room = PER_RULE.saturating_sub(rows.iter().filter(waits).filter(|r| r.rule_id == Some(rule.id)).count()).min(IN_ALL.saturating_sub(rows.iter().filter(waits).filter(|r| r.rule_id.is_some()).count()));
        let mut episodes: Vec<(String, Vec<Hit>)> = vec![];
        for h in hits { let k = episode_key(&h.p.title, h.p.episode_num.as_deref(), h.p.desc.as_deref(), h.p.start, &general); match episodes.iter_mut().find(|e| e.0 == k) { Some(e) => e.1.push(h), None => episodes.push((k, vec![h])) } }
        for (key, mut l) in episodes {
            // shortcut: the rest wait for a later run, which comes with every guide update.
            if room == 0 { break; }
            if taken.contains(&key) || seen.contains(&key) { continue; }
            l.retain(|h| !rows.iter().any(|r| r.channel_id == Some(h.channel) && r.programme_start == Some(h.p.start)));
            l.sort_by_key(|h| (h.p.start, Some(h.channel) != rule.channel_id));
            let waiting: Vec<_> = rows.iter().filter(|r| matches!(r.status, Status::Scheduled | Status::Recording)).cloned().collect();
            let fits = |h: &&Hit| self.host.channel(h.channel).is_some_and(|ch| { let mut l = waiting.clone(); l.push(RecordingRow { id: -1, ..self.planned(&ch, &h.p) }); !over_limit(&l, |p| self.stored_limit(p)).contains(&-1) });
            let Some(pick) = l.iter().find(fits).or(l.first()) else { continue };
            let Some(ch) = self.host.channel(pick.channel) else { continue };
            rows.push(self.add(&ch, &pick.p, Some((rule.id, key)))?);
            room -= 1;
        }
        Ok(())
    }
    /// A waiting recording whose programme moved in the guide (same channel and episode, up to three hours) moves with it.
    fn follow_guide(&self) -> Result<()> {
        let rows = self.with(&[Status::Scheduled])?;
        for r in &rows {
            let (Some(at), Some(ch)) = (r.programme_start, r.channel_id) else { continue };
            let mut same = self.host.programmes(ch, at - MOVED, at + MOVED)?;
            same.retain(|p| p.title == r.title && p.desc == r.description && p.episode_num == r.episode_num);
            if same.is_empty() || same.iter().any(|p| p.start == at) { continue; }
            let to = same.iter().filter(|p| p.start > self.host.now() && (p.start - at).abs() <= MOVED && !rows.iter().any(|o| o.channel_id == r.channel_id && o.programme_start == Some(p.start))).min_by_key(|p| (p.start - at).abs());
            if let Some(p) = to { let s = self.host.settings(); self.retime(&RecordingRow { programme_start: Some(p.start), ..r.clone() }, p.start - s.early * 60_000, p.stop + s.late * 60_000)?; }
        }
        Ok(())
    }
}
