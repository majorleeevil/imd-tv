mod guide;
mod layout;
mod press;
mod video;

use std::process::ExitCode;
use std::rc::Rc;

use guide::GuideModel;
use slint::ModelRc;
use video::Player;

slint::include_modules!();

const NO_OPENGL: &str = "IMD TV needs OpenGL, and this computer's graphics driver doesn't offer it.";

/// The value after `name` on the command line.
fn arg(name: &str) -> Option<String> {
    std::env::args().skip_while(|a| a != name).nth(1)
}

fn run() -> Result<(), String> {
    let no_opengl = |e: String| format!("{NO_OPENGL}\n({e})");
    slint::BackendSelector::new().require_opengl().select().map_err(|e| no_opengl(e.to_string()))?;
    let window = MainWindow::new().map_err(|e| no_opengl(e.to_string()))?;
    let player = Player::new()?;
    let base = arg("--streams").unwrap_or("http://127.0.0.1:8099".into());

    let guide = Rc::new(GuideModel::default());
    window.set_rows(ModelRc::from(guide.clone()));
    window.on_time_moved(move |from| guide.set_from(from as u32));
    let p = player.clone();
    window.on_play(move |channel| p.play(&format!("{base}/ch/{channel}")));

    let failed = Rc::new(std::cell::RefCell::new(None));
    let f = failed.clone();
    video::attach(&window, &player, |_| {}, move |e| {
        *f.borrow_mut() = Some(e);
        let _ = slint::quit_event_loop();
    })
    .map_err(no_opengl)?;

    // Played before the window has drawn anything, as an app that opens on the last channel would.
    if let Some(channel) = arg("--channel").and_then(|c| c.parse().ok()) {
        window.invoke_play(channel);
    }
    let _press = arg("--press").map(|steps| press::run(&window, &steps));
    window.run().map_err(|e| no_opengl(e.to_string()))?;
    player.stop();
    match failed.take() {
        Some(e) => Err(no_opengl(e)),
        None => Ok(()),
    }
}

fn main() -> ExitCode {
    match run() {
        Ok(()) => ExitCode::SUCCESS,
        Err(e) => {
            eprintln!("{e}");
            ExitCode::from(2)
        }
    }
}
