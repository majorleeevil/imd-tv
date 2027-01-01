mod guide;
mod layout;
mod press;
mod report;
mod selftest;
mod status;
mod video;

use std::cell::{Cell as StdCell, RefCell};
use std::process::ExitCode;
use std::rc::Rc;
use std::time::{Duration, Instant};

use guide::GuideModel;
use selftest::Frames;
use slint::{ComponentHandle, ModelRc, Timer, TimerMode};
use video::{FrameKind, Player};

slint::include_modules!();

const NO_OPENGL: &str = "IMD TV needs OpenGL, and this computer's graphics driver doesn't offer it.";

/// The value after `name` on the command line.
fn arg(name: &str) -> Option<String> {
    std::env::args().skip_while(|a| a != name).nth(1)
}

fn run(started: Instant) -> Result<ExitCode, String> {
    let no_opengl = |e: String| format!("{NO_OPENGL}\n({e})");
    slint::BackendSelector::new().require_opengl().select().map_err(|e| no_opengl(e.to_string()))?;
    let window = MainWindow::new().map_err(|e| no_opengl(e.to_string()))?;
    let player = Player::new()?;
    let base = arg("--streams").unwrap_or("http://127.0.0.1:8099".into());

    let guide = Rc::new(GuideModel::default());
    window.set_rows(ModelRc::from(guide.clone()));
    window.on_time_moved(move |from| guide.set_from(from as u32));
    // When the channel was asked for, its address, and whether it has started.
    let playing = Rc::new(RefCell::new(None::<(Instant, String, bool)>));
    let (weak, p, now, b) = (window.as_weak(), player.clone(), playing.clone(), base.clone());
    window.on_play(move |channel| {
        // A channel below 0 is one that never answers.
        let url = if channel < 0 { format!("{b}/dead") } else { format!("{b}/ch/{channel}") };
        p.play(&url);
        *now.borrow_mut() = Some((Instant::now(), url, false));
        if let Some(window) = weak.upgrade() {
            window.set_video(true);
            window.window().request_redraw();
        }
    });
    let (weak, p) = (window.as_weak(), player.clone());
    let status = Timer::default();
    status.start(TimerMode::Repeated, Duration::from_millis(500), move || {
        let (Some(window), Some((since, url, started))) = (weak.upgrade(), &mut *playing.borrow_mut()) else { return };
        // Asked of mpv, not taken from the pictures drawn: the last channel's can still arrive after a change.
        *started |= p.text("path").as_ref() == Some(url) && p.text("time-pos").is_some();
        let idle = p.text("idle-active").as_deref() == Some("yes");
        let bad = status::cant_play(idle, since.elapsed().as_secs_f32(), *started);
        window.set_message(if bad { "Can't play this channel" } else { "" }.into());
    });

    let frames = Rc::new(RefCell::new(Frames::default()));
    let failed = Rc::new(RefCell::new(None));
    let (f, seen) = (failed.clone(), frames.clone());
    let on_frame = move |kind| seen.borrow_mut().add(matches!(kind, FrameKind::Video));
    video::attach(&window, &player, on_frame, move |e| {
        *f.borrow_mut() = Some(e);
        let _ = slint::quit_event_loop();
    })
    .map_err(no_opengl)?;

    // Played before the window has drawn anything, as an app that opens on the last channel would.
    if let Some(channel) = arg("--channel").and_then(|c| c.parse().ok()) {
        window.invoke_play(channel);
    }
    let _press = arg("--press").map(|steps| press::run(&window, &steps));
    let weak = window.as_weak();
    if let Some(s) = arg("--close-after").and_then(|s| s.parse().ok()) {
        Timer::single_shot(Duration::from_secs(s), move || {
            if let Some(window) = weak.upgrade() {
                let _ = window.hide();
            }
        });
    }
    // Closing the window part way isn't a pass.
    let test = std::env::args().any(|a| a == "--selftest");
    let code = Rc::new(StdCell::new(ExitCode::from(test as u8)));
    if test {
        selftest::run(&window, &player, &base, started, frames, code.clone());
    }
    window.run().map_err(|e| no_opengl(e.to_string()))?;
    player.stop();
    match failed.take() {
        Some(e) => Err(no_opengl(e)),
        None => Ok(code.get()),
    }
}

/// glibc gives every one of mpv's threads its own store of memory and keeps what each has held: 449 MB after 80 channels, against 237 MB with two.
#[cfg(all(target_os = "linux", target_env = "gnu"))]
fn share_memory() {
    unsafe extern "C" { fn mallopt(param: i32, value: i32) -> i32; }
    const M_ARENA_MAX: i32 = -8;
    // SAFETY: called first in main, before any other thread exists.
    unsafe { mallopt(M_ARENA_MAX, 2) };
}

fn main() -> ExitCode {
    #[cfg(all(target_os = "linux", target_env = "gnu"))]
    share_memory();
    match run(Instant::now()) {
        Ok(code) => code,
        Err(e) => {
            eprintln!("{e}");
            ExitCode::from(2)
        }
    }
}
