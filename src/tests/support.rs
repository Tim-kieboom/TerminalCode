//! Helpers the app-level tests share: sending a key to an [`App`], and drawing it to a string.

use std::time::{Duration, Instant};

use crossterm::event::{Event as InputEvent, KeyCode, KeyEvent, KeyModifiers};
use ratatui::Terminal;
use ratatui::backend::TestBackend;
use tokio::sync::mpsc;

use crate::app::App;
use crate::components::prepare_and_render;
use crate::event::Event;

/// How long a test waits for something the app was asked to do on another thread.
const PATIENCE: Duration = Duration::from_secs(10);

/// The next event of the app, or `None` when its senders are gone. Fails the test when none comes
/// in ten seconds, instead of waiting for ever: the app keeps a sender, so the channel does not
/// close by itself.
pub(super) fn next_event(events: &mut mpsc::Receiver<Event>) -> Option<Event> {
    let deadline = Instant::now() + PATIENCE;
    loop {
        match events.try_recv() {
            Ok(event) => return Some(event),
            Err(mpsc::error::TryRecvError::Disconnected) => return None,
            Err(mpsc::error::TryRecvError::Empty) => {
                assert!(
                    Instant::now() < deadline,
                    "no event from the app in {PATIENCE:?}"
                );
                std::thread::sleep(Duration::from_millis(2));
            }
        }
    }
}

/// A key press with `modifiers`, as the terminal delivers it.
pub(super) fn key(code: KeyCode, modifiers: KeyModifiers) -> InputEvent {
    InputEvent::Key(KeyEvent::new(code, modifiers))
}

/// Presses `code` with no modifiers.
pub(super) fn press(app: &mut App, code: KeyCode) {
    app.handle_input(key(code, KeyModifiers::NONE));
}

/// Types `text`, one character at a time.
pub(super) fn type_str(app: &mut App, text: &str) {
    for c in text.chars() {
        press(app, KeyCode::Char(c));
    }
}

/// The app drawn on a 100 by 30 screen, as text.
pub(super) fn screen(app: &mut App) -> String {
    let mut terminal = Terminal::new(TestBackend::new(100, 30)).unwrap();
    terminal
        .draw(|frame| prepare_and_render(frame, app.state_mut()))
        .unwrap();
    terminal.backend().to_string()
}
