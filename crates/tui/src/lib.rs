//! The terminal app. It fills the window and gives the terminal back as it was. Nothing here decides anything about code or safety.

mod app;
mod goal;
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
use style::Ground;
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

/// Asks the terminal for its background colour. Must run before anything else reads the keyboard.
fn ground(theme: &str) -> Ground {
    use std::os::fd::AsRawFd;
    match theme {
        "dark" => return Ground::Dark,
        "light" => return Ground::Light,
        _ => {}
    }
    // Some terminals say it in the environment, as `text;background`.
    let told = std::env::var("COLORFGBG").ok().and_then(|v| v.rsplit(';').next()?.parse::<u8>().ok());
    let told = told.map_or(Ground::Unknown, |n| if n == 7 || n == 15 { Ground::Light } else { Ground::Dark });
    // From far away the answer could come too late and end up in the text box.
    if std::env::var_os("SSH_TTY").is_some() || std::env::var_os("SSH_CONNECTION").is_some() {
        return told;
    }
    // Every terminal answers the second question, so nobody waits for one that ignores the first.
    print!("\x1b]11;?\x07\x1b[c");
    let _ = io::stdout().flush();
    let fd = io::stdin().as_raw_fd();
    let (mut answer, end) = (vec![], Instant::now() + Duration::from_millis(300));
    loop {
        let left = end.saturating_duration_since(Instant::now()).as_millis() as i32;
        let mut p = libc::pollfd { fd, events: libc::POLLIN, revents: 0 };
        // One byte at a time, straight from the terminal: a buffer would swallow what is typed next.
        if left == 0 || unsafe { libc::poll(&mut p, 1, left) } < 1 {
            break;
        }
        let mut b = [0u8; 1];
        let n = unsafe { libc::read(fd, b.as_mut_ptr().cast(), 1) };
        if n < 1 {
            break;
        }
        answer.push(b[0]);
        if b[0] == b'c' && String::from_utf8_lossy(&answer).contains("\x1b[?") {
            break;
        }
    }
    brightness(&String::from_utf8_lossy(&answer)).unwrap_or(told)
}

/// Reads `rgb:1c1c/1c1c/1c1c` out of the terminal's answer.
fn brightness(answer: &str) -> Option<Ground> {
    let parts: Vec<f64> = answer
        .split_once("rgb:")?
        .1
        .split(|c: char| !c.is_ascii_hexdigit() && c != '/')
        .next()?
        .split('/')
        .filter_map(|h| Some(u32::from_str_radix(h, 16).ok()? as f64 / (16f64.powi(h.len() as i32) - 1.0)))
        .collect();
    let [r, g, b] = parts[..] else { return None };
    Some(if 0.299 * r + 0.587 * g + 0.114 * b > 0.5 { Ground::Light } else { Ground::Dark })
}

/// Runs the app until the user leaves. `first` is sent as the first message.
pub fn run(router: Arc<Router>, options: Options, first: Option<String>) -> Result<(), String> {
    let _raw = Raw::on().map_err(|e| format!("this terminal cannot be used: {e}"))?;
    style::set_ground(ground(&router.config.read().unwrap().theme));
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

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn reads_the_background() {
        assert_eq!(brightness("\x1b]11;rgb:1c1c/1c1c/2424\x07\x1b[?62c"), Some(Ground::Dark));
        assert_eq!(brightness("\x1b]11;rgb:ff/ff/f0\x1b\\\x1b[?1;2c"), Some(Ground::Light));
        assert_eq!(brightness("\x1b[?62;c"), None);
    }
}
