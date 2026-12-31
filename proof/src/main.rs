mod guide;
mod layout;
mod press;

use std::rc::Rc;

use guide::GuideModel;
use slint::ModelRc;

slint::include_modules!();

/// The value after `name` on the command line.
fn arg(name: &str) -> Option<String> {
    std::env::args().skip_while(|a| a != name).nth(1)
}

fn main() -> Result<(), slint::PlatformError> {
    let window = MainWindow::new()?;
    let guide = Rc::new(GuideModel::default());
    window.set_rows(ModelRc::from(guide.clone()));
    window.on_time_moved(move |from| guide.set_from(from as u32));
    window.on_play(|channel| println!("play {channel}"));
    let _press = arg("--press").map(|steps| press::run(&window, &steps));
    window.run()
}
