//! The terminal app. It fills the window and gives the terminal back as it was. Nothing here decides anything about code or safety.

mod app;
mod input;
mod logo;
mod markdown;
pub mod picture;
pub mod plain;
mod screen;
pub mod style;
mod worker;

pub use app::App;
pub use worker::describe;

use crossterm::event::{self, DisableBracketedPaste, EnableBracketedPaste, Event as Term};
use crossterm::{execute, terminal};
use std::io::{self, Write};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, mpsc};
use std::time::{Duration, Instant};
use touchdown_core::{Options, Router};
use worker::Msg;

/// Puts the terminal back however the program ends.
struct Raw;

/// The app has the whole window.
static FULL: AtomicBool = AtomicBool::new(false);

impl Raw {
    fn on() -> io::Result<Raw> {
        terminal::enable_raw_mode()?;
        execute!(io::stdout(), EnableBracketedPaste)?;
        let before = std::panic::take_hook();
        std::panic::set_hook(Box::new(move |p| {
            restore();
            before(p);
        }));
        Ok(Raw)
    }
}

fn restore() {
    // After a crash the page is still open; its message must land on the normal one.
    if FULL.swap(false, Ordering::Relaxed) {
        print!("{}", screen::LEAVE);
    }
    let _ = execute!(io::stdout(), DisableBracketedPaste, crossterm::cursor::Show);
    let _ = terminal::disable_raw_mode();
}

impl Drop for Raw {
    fn drop(&mut self) {
        restore();
    }
}

/// Runs the app until the user leaves. `first` is sent as the first message.
pub fn run(router: Arc<Router>, options: Options, first: Option<String>) -> Result<(), String> {
    let _raw = Raw::on().map_err(|e| format!("this terminal cannot be used: {e}"))?;
    let (tx, rx) = mpsc::channel::<Msg>();
    let keys = tx.clone();
    std::thread::spawn(move || {
        while let Ok(e) = event::read() {
            if keys.send(Msg::Term(e)).is_err() {
                return;
            }
        }
    });
    let size = terminal::size().unwrap_or((80, 24));
    let mut app = App::new(io::stdout(), size, router, options, tx);
    FULL.store(true, Ordering::Relaxed);
    app.start(first);
    // Set by the speed test: leaves after the first frame.
    if std::env::var_os("TOUCHDOWN_EXIT_AFTER_DRAW").is_some() {
        return Ok(());
    }
    while !app.quit {
        // Only moving parts need a clock; an idle app sleeps.
        let wait = app.pace();
        match rx.recv_timeout(wait) {
            Ok(m) => {
                app.handle(m);
                // Draw once for a burst of messages, but never let a flood hold back the screen.
                let end = Instant::now() + Duration::from_millis(8);
                while let Ok(m) = rx.try_recv() {
                    app.handle(m);
                    if Instant::now() > end {
                        break;
                    }
                }
            }
            Err(mpsc::RecvTimeoutError::Timeout) => app.tick(),
            Err(mpsc::RecvTimeoutError::Disconnected) => break,
        }
        app.draw();
    }
    FULL.store(false, Ordering::Relaxed);
    app.leave();
    let _ = io::stdout().flush();
    Ok(())
}

pub(crate) type TermEvent = Term;
