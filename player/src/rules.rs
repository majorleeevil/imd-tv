//! What to do when a stream ends, fails or freezes, as 1.5 does it. Times are given in, so this can be tested without a player.
use std::time::Duration;

/// Longer than a normal wait for data in the middle of a live stream.
const FROZEN: Duration = Duration::from_secs(5);
/// Longer than a slow provider takes to start.
const NO_START: Duration = Duration::from_secs(12);
/// Two freezes this close together: the stream is bad, not the moment.
const AGAIN: Duration = Duration::from_secs(60);
/// A film this many seconds from its end is over.
const SHORT: f64 = 10.0;
const TRIES: u32 = 3;

#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Next { Wait, Reopen(Duration), Ended, GiveUp }

/// One stream's story, from when it was asked for. `now` counts from any fixed moment.
#[derive(Clone, Debug)]
pub struct Rules { live: bool, tries: u32, opened: Duration, started: bool, at: f64, moved: Duration, froze: Option<Duration>, cut: Option<f64> }

impl Rules {
    pub fn new(live: bool, now: Duration) -> Self { Self { live, tries: 0, opened: now, started: false, at: 0.0, moved: now, froze: None, cut: None } }
    /// Opened again after a [`Next::Reopen`].
    pub fn reopened(&mut self, now: Duration) { (self.opened, self.moved, self.started) = (now, now, false); }
    /// The stream ended without an error, at `at` of `length` seconds (0: not known). A server that breaks off
    /// looks the same as the end, and in a .ts it is: only the likes of .mkv and .mp4 say how long they are.
    pub fn ended(&mut self, at: f64, length: f64) -> Next {
        if !self.started { return self.failed(false); }
        if self.live { return Next::Reopen(Duration::ZERO); }
        if length <= 0.0 || at + SHORT >= length { return Next::Ended; }
        // Twice at the same place: there is no more.
        if self.cut.replace(at).is_some_and(|c| (at - c).abs() < SHORT) { return Next::GiveUp; }
        self.failed(false)
    }
    /// `gone`: the server says there is no such stream, so asking again is no use.
    pub fn failed(&mut self, gone: bool) -> Next {
        if gone || self.tries >= TRIES { return Next::GiveUp; }
        self.tries += 1;
        Next::Reopen(Duration::from_secs(1 << (self.tries - 1)))
    }
    /// Asked every second or so. `at`: where playing is, in seconds, none before the first picture. `held`: paused on purpose.
    pub fn tick(&mut self, at: Option<f64>, held: bool, now: Duration) -> Next {
        if let Some(at) = at { if !self.started || at != self.at { (self.started, self.at, self.moved, self.tries) = (true, at, now, 0); } }
        if held { self.moved = now; }
        if !self.live || held { return Next::Wait; }
        if !self.started { return if now - self.opened >= NO_START { Next::GiveUp } else { Next::Wait }; }
        if now - self.moved < FROZEN { return Next::Wait; }
        self.moved = now;
        match self.froze.replace(now) { Some(t) if now - t < AGAIN => Next::GiveUp, _ => Next::Reopen(Duration::ZERO) }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    fn s(n: u64) -> Duration { Duration::from_secs(n) }

    #[test] fn a_failing_stream_is_tried_three_more_times_and_playing_starts_the_count_again() {
        let mut r = Rules::new(true, s(0));
        for wait in [1, 2, 4] { assert_eq!(r.failed(false), Next::Reopen(s(wait))); r.reopened(s(1)); }
        assert_eq!(r.failed(false), Next::GiveUp);
        let mut r = Rules::new(true, s(0));
        assert_eq!(r.failed(false), Next::Reopen(s(1)));
        r.reopened(s(1));
        assert_eq!(r.tick(Some(0.5), false, s(2)), Next::Wait);
        assert_eq!(r.failed(false), Next::Reopen(s(1)));
    }
    #[test] fn one_the_server_does_not_know_is_given_up_at_once() { assert_eq!(Rules::new(true, s(0)).failed(true), Next::GiveUp) }
    #[test] fn a_live_stream_that_ends_is_opened_again_and_a_film_is_over() {
        let mut r = Rules::new(true, s(0));
        r.tick(Some(1.0), false, s(1));
        assert_eq!(r.ended(1.0, 0.0), Next::Reopen(s(0))); // the provider's usual cut
        r.reopened(s(100));
        assert_eq!(r.ended(1.0, 0.0), Next::Reopen(s(1))); // never played: like a failure
        let mut film = Rules::new(false, s(0));
        film.tick(Some(1.0), false, s(1));
        assert_eq!(film.ended(1.0, 9.0), Next::Ended);
        assert_eq!(Rules::new(false, s(0)).ended(0.0, 0.0), Next::Reopen(s(1)));
    }
    #[test] fn a_film_that_breaks_off_is_tried_again_until_it_stops_at_the_same_place() {
        let mut r = Rules::new(false, s(0));
        for at in [100.0, 900.0] { r.tick(Some(at), false, s(1)); assert_eq!(r.ended(at, 5400.0), Next::Reopen(s(1))); r.reopened(s(2)); }
        r.tick(Some(901.0), false, s(3));
        assert_eq!(r.ended(901.0, 5400.0), Next::GiveUp);
        r.tick(Some(5395.0), false, s(4));
        assert_eq!(r.ended(5395.0, 5400.0), Next::Ended);
        r.tick(Some(10.0), false, s(4));
        assert_eq!(r.ended(10.0, 0.0), Next::Ended); // its length isn't known
    }
    #[test] fn a_live_stream_that_stands_still_is_opened_again() {
        let mut r = Rules::new(true, s(0));
        assert_eq!(r.tick(None, false, s(11)), Next::Wait);
        assert_eq!(r.tick(Some(1.0), false, s(11)), Next::Wait);
        assert_eq!(r.tick(Some(1.0), false, s(15)), Next::Wait);
        assert_eq!(r.tick(Some(1.0), false, s(16)), Next::Reopen(s(0)));
        r.reopened(s(16));
        assert_eq!(r.tick(None, false, s(27)), Next::Wait); // starting again gets the longer time
        assert_eq!(r.tick(Some(1.0), false, s(27)), Next::Wait);
        assert_eq!(r.tick(Some(1.0), false, s(32)), Next::GiveUp); // twice within a minute
    }
    #[test] fn one_that_never_starts_is_given_up_and_a_paused_one_is_left_alone() {
        assert_eq!(Rules::new(true, s(0)).tick(None, false, s(12)), Next::GiveUp);
        let mut r = Rules::new(true, s(0));
        r.tick(Some(1.0), false, s(1));
        assert_eq!(r.tick(Some(1.0), true, s(50)), Next::Wait);
        assert_eq!(r.tick(Some(1.0), false, s(54)), Next::Wait); // the wait starts when it plays again
        assert_eq!(r.tick(Some(1.0), false, s(55)), Next::Reopen(s(0)));
    }
    #[test] fn a_film_may_take_its_time() {
        let mut r = Rules::new(false, s(0));
        r.tick(Some(1.0), false, s(1));
        assert_eq!(r.tick(Some(1.0), false, s(40)), Next::Wait);
        assert_eq!(Rules::new(false, s(0)).tick(None, false, s(40)), Next::Wait);
    }
}
