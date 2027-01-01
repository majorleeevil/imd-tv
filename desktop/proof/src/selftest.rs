//! `--selftest`: drives the window by itself for about a minute and a half, then prints the report.

use std::cell::{Cell, RefCell};
use std::io::{Read, Write};
use std::net::TcpStream;
use std::process::ExitCode;
use std::rc::Rc;
use std::task::{Poll, Waker};
use std::time::{Duration, Instant};

use slint::{ComponentHandle, Timer};

use crate::guide::CHANNELS;
use crate::report::{Report, moving, p95};
use crate::video::{self, Player};
use crate::{MainWindow, Mode};

/// What has been drawn so far.
#[derive(Default)]
pub struct Frames {
    pub first: Option<Instant>,
    last: Option<Instant>,
    /// Milliseconds between frames since this was last cleared.
    gaps: Vec<f32>,
    pub drawn: u32,
    pub pictures: u32,
}

impl Frames {
    pub fn add(&mut self, picture: bool) {
        let now = Instant::now();
        self.first.get_or_insert(now);
        if let Some(last) = self.last.replace(now) {
            self.gaps.push((now - last).as_secs_f32() * 1000.0);
        }
        self.drawn += 1;
        self.pictures += picture as u32;
    }
}

async fn sleep(ms: u64) {
    let state = Rc::new((Cell::new(false), RefCell::new(None::<Waker>)));
    let s = state.clone();
    Timer::single_shot(Duration::from_millis(ms), move || {
        s.0.set(true);
        if let Some(w) = s.1.take() {
            w.wake();
        }
    });
    std::future::poll_fn(|cx| {
        if state.0.get() {
            return Poll::Ready(());
        }
        *state.1.borrow_mut() = Some(cx.waker().clone());
        Poll::Pending
    })
    .await
}

/// Memory in use including files shared with other programs, in MB.
fn memory_with_shared() -> u64 {
    memory_stats::memory_stats().map_or(0, |m| m.physical_mem as u64 / (1 << 20))
}

/// This program's own memory in MB, as task managers show it. The graphics driver's files are shared with every other program.
fn memory() -> u64 {
    // shortcut: Linux only; elsewhere shared files count too, so the limits are stricter there. Upgrade if Windows fails on them.
    let Ok(maps) = std::fs::read_to_string("/proc/self/smaps_rollup") else { return memory_with_shared() };
    let kb: u64 = maps.lines().filter(|l| l.starts_with("Private_")).filter_map(|l| l.split_whitespace().nth(1)?.parse::<u64>().ok()).sum();
    kb / 1024
}

/// A number from the stream server's /stats; `path` can also be /reset.
fn server(base: &str, path: &str, field: &str) -> Result<u32, String> {
    let host = base.trim_start_matches("http://").trim_end_matches('/');
    let mut body = String::new();
    TcpStream::connect(host)
        .and_then(|mut s| {
            s.set_read_timeout(Some(Duration::from_secs(5)))?;
            write!(s, "GET {path} HTTP/1.0\r\n\r\n")?;
            s.read_to_string(&mut body)
        })
        .map_err(|e| format!("no test streams at {base}: {e}"))?;
    let rest = body.split(&format!("\"{field}\": ")).nth(1).unwrap_or("0");
    Ok(rest.split(|c: char| !c.is_ascii_digit()).next().unwrap_or("0").parse().unwrap_or(0))
}

struct Test {
    window: MainWindow,
    player: Player,
    base: String,
    frames: Rc<RefCell<Frames>>,
}

impl Test {
    fn reset(&self) -> Result<(), String> {
        server(&self.base, "/reset", "").map(|_| ())
    }

    /// Waits for a picture of `channel`; false if none came in time.
    async fn picture(&self, channel: i32, limit_ms: u64) -> bool {
        let asked = Instant::now();
        let url = format!("{}/ch/{channel}", self.base);
        while self.player.text("path").as_ref() != Some(&url) || self.player.text("time-pos").is_none() {
            if asked.elapsed().as_millis() >= limit_ms as u128 {
                return false;
            }
            sleep(10).await;
        }
        let before = self.frames.borrow().pictures;
        while asked.elapsed().as_millis() < limit_ms as u128 {
            sleep(20).await;
            if self.frames.borrow().pictures > before {
                return true;
            }
        }
        false
    }

    /// Whether the window really shows a moving picture where the video belongs.
    async fn moving(&self) -> bool {
        let mut lines = Vec::new();
        for _ in 0..2 {
            video::look();
            sleep(300).await;
            lines.push(video::looked());
        }
        moving(&lines[0], &lines[1])
    }

    /// Scrolls `rows` rows in `ms`, and returns the time between frames.
    async fn scroll(&self, rows: f32, ms: u64) -> Vec<f32> {
        let (start, from) = (Instant::now(), self.window.get_guide_y());
        self.frames.borrow_mut().gaps.clear();
        while start.elapsed().as_millis() < ms as u128 {
            let part = start.elapsed().as_secs_f32() * 1000.0 / ms as f32;
            self.window.set_guide_y(from - rows * 48.0 * part.min(1.0));
            sleep(4).await;
        }
        std::mem::take(&mut self.frames.borrow_mut().gaps)
    }

    async fn run(&self, started: Instant) -> Result<(Report, Vec<String>), String> {
        let mut other = Vec::new();
        let w = &self.window;
        self.reset()?;
        sleep(3000).await;
        let startup_ms = self.frames.borrow().first.map_or(u64::MAX, |f| (f - started).as_millis() as u64);
        let guide_mb = memory();
        println!("memory, guide     {} MB counting files shared with other programs", memory_with_shared());
        let before = self.frames.borrow().drawn;
        sleep(5000).await;
        let idle_frames = self.frames.borrow().drawn - before;

        w.invoke_play(0);
        if !self.picture(0, 10_000).await {
            return Err("no picture from the first channel".into());
        }
        sleep(5000).await;
        println!("memory, video     {} MB counting files shared with other programs", memory_with_shared());
        let (video_mb, hwdec) = (memory(), self.player.text("hwdec-current").unwrap_or_default());
        for round in 0..5 {
            for mode in [Mode::Overlay, Mode::Full, Mode::Preview] {
                w.set_mode(mode);
                sleep(250).await;
                if round == 0 && !self.moving().await {
                    other.push(format!("no moving picture in the window ({mode:?})"));
                }
            }
        }
        let mode_connections = server(&self.base, "/stats", "total")?;

        w.set_mode(Mode::Overlay);
        sleep(500).await;
        let before = self.frames.borrow().pictures;
        let gaps = self.scroll(2000.0, 10_000).await;
        let scroll_pictures = self.frames.borrow().pictures - before;
        let dropped = self.player.number("frame-drop-count").unwrap_or(-1);

        self.reset()?;
        let (mut zap10_mb, mut slow, mut times) = (0, 0, Vec::new());
        for n in 1..=50 {
            let asked = Instant::now();
            w.invoke_play(n);
            slow += !self.picture(n, 3000).await as u32;
            times.push(asked.elapsed().as_secs_f32() * 1000.0);
            sleep(200).await;
            if n % 10 == 0 {
                println!("memory, {n} changes {} MB", memory());
            }
            if n == 10 {
                zap10_mb = memory();
            }
        }
        let zap50_mb = memory();
        println!("channel change    {:.0} ms (95%)", p95(&times));
        if slow > 0 {
            other.push(format!("{slow} of 50 channel changes showed no picture within 3 s"));
        }

        for n in 100..120 {
            w.invoke_play(n);
            sleep(50).await;
        }
        let shown = self.picture(119, 5000).await;
        sleep(500).await;
        if !shown || !self.player.text("path").unwrap_or_default().ends_with("/ch/119") {
            other.push("after 20 quick channel changes the last one isn't playing".into());
        }
        let max_open = server(&self.base, "/stats", "max_open")?;

        w.set_guide_y(0.0);
        w.invoke_play(-1);
        let asked = Instant::now();
        sleep(1000).await;
        let while_dead = self.scroll(200.0, 1000).await.len();
        if while_dead < 20 {
            other.push(format!("only {while_dead} frames in a second while a channel doesn't answer"));
        }
        while w.get_message().is_empty() && asked.elapsed().as_secs() < 20 {
            sleep(200).await;
        }
        if w.get_message() != "Can't play this channel" {
            other.push("no message for a channel that doesn't answer".into());
        }

        if video::errors() > 0 {
            other.push(format!("{} drawing errors", video::errors()));
        }

        // The end of the list can be reached.
        w.set_guide_y(-(CHANNELS as f32) * 48.0 + 400.0);
        sleep(300).await;
        let report = Report {
            startup_ms, guide_mb, idle_frames, video_mb, zap10_mb, zap50_mb, dropped, hwdec, max_open, mode_connections,
            scroll_pictures,
            scroll_p95_ms: p95(&gaps),
            scroll_worst_ms: gaps.iter().copied().fold(0.0, f32::max),
        };
        Ok((report, other))
    }
}

pub fn run(window: &MainWindow, player: &Player, base: &str, started: Instant, frames: Rc<RefCell<Frames>>, code: Rc<Cell<ExitCode>>) {
    let test = Test { window: window.clone_strong(), player: player.clone(), base: base.into(), frames };
    slint::spawn_local(async move {
        let failures = match test.run(started).await {
            Ok((report, other)) => {
                report.print();
                [report.failures(), other].concat()
            }
            Err(e) => vec![e],
        };
        for f in &failures {
            println!("FAILED: {f}");
        }
        println!("{}", if failures.is_empty() { "PASSED" } else { "NOT PASSED" });
        code.set(ExitCode::from(!failures.is_empty() as u8));
        let _ = slint::quit_event_loop();
    })
    .expect("the event loop runs");
}
