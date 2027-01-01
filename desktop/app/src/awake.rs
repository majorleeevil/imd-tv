//! Keeps the computer and its screen from sleeping while something plays.
use std::{cell::RefCell, sync::mpsc::{Sender, channel}};

/// What was asked last, and the thread that holds it: Windows ties it to the thread that asked.
#[derive(Default)]
pub struct Awake(RefCell<(Option<bool>, Option<Sender<Option<bool>>>)>);
impl Awake {
    /// `on`: false = the screen may go dark (a recording), none = nothing goes on.
    pub fn set(&self, on: Option<bool>) {
        let mut s = self.0.borrow_mut();
        if std::mem::replace(&mut s.0, on) == on { return; }
        let _ = s.1.get_or_insert_with(|| {
            let (to, from) = channel();
            let _ = std::thread::Builder::new().name("awake".into()).spawn(move || {
                let mut held = None;
                while let Ok(on) = from.recv() {
                    held = if let Some(screen) = on { keepawake::Builder::default().display(screen).idle(true).reason("Playing").app_name("IMD TV").app_reverse_domain("org.imdtv.desktop").create().inspect_err(|e| log::warn!("the screen may go to sleep: {e}")).ok() } else { None };
                }
                drop(held);
            });
            to
        }).send(on);
    }
}
