//! `--press Down,g,Wheel`: sends keys and wheel turns through Slint's own input, then prints where the guide is.

use std::time::Duration;

use slint::platform::{Key, PointerEventButton, WindowEvent};
use slint::{ComponentHandle, LogicalPosition, LogicalSize, SharedString};

use crate::MainWindow;

fn send(window: &MainWindow, name: &str) {
    let position = LogicalPosition::new(600.0, 500.0);
    let w = window.window();
    let key = |k: Key| SharedString::from(char::from(k));
    let text = match name {
        "Up" => key(Key::UpArrow),
        "Down" => key(Key::DownArrow),
        "Left" => key(Key::LeftArrow),
        "Right" => key(Key::RightArrow),
        "PageUp" => key(Key::PageUp),
        "PageDown" => key(Key::PageDown),
        "Enter" => key(Key::Return),
        "Esc" => key(Key::Escape),
        "Wheel" | "ShiftWheel" => {
            let shift = key(Key::Shift);
            if name == "ShiftWheel" {
                w.dispatch_event(WindowEvent::KeyPressed { text: shift.clone() });
            }
            w.dispatch_event(WindowEvent::PointerMoved { position });
            w.dispatch_event(WindowEvent::PointerScrolled { position, delta_x: 0.0, delta_y: -96.0 });
            if name == "ShiftWheel" {
                w.dispatch_event(WindowEvent::KeyReleased { text: shift });
            }
            return;
        }
        "Click" => {
            w.dispatch_event(WindowEvent::PointerMoved { position });
            w.dispatch_event(WindowEvent::PointerPressed { position, button: PointerEventButton::Left });
            w.dispatch_event(WindowEvent::PointerReleased { position, button: PointerEventButton::Left });
            return;
        }
        "Min" => return w.set_minimized(true),
        "Restore" => return w.set_minimized(false),
        "Tiny" => return w.set_size(LogicalSize::new(60.0, 40.0)),
        "Big" => return w.set_size(LogicalSize::new(1500.0, 900.0)),
        other => other.into(),
    };
    w.dispatch_event(WindowEvent::KeyPressed { text: text.clone() });
    w.dispatch_event(WindowEvent::KeyReleased { text });
}

/// One step every 300 ms, starting after a second; the caller keeps the timer.
pub fn run(window: &MainWindow, steps: &str) -> slint::Timer {
    let mut steps: std::collections::VecDeque<String> = steps.split(',').map(String::from).collect();
    let weak = window.as_weak();
    let timer = slint::Timer::default();
    timer.start(slint::TimerMode::Repeated, Duration::from_millis(300), move || {
        let (Some(window), Some(step)) = (weak.upgrade(), steps.pop_front()) else { return };
        send(&window, &step);
        println!("{step}: channel {} from {} y {} {:?}", window.get_current(), window.get_from_min(), window.get_guide_y(), window.get_mode());
    });
    timer
}
