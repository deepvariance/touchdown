//! Runs a program with a time limit and bounded output.

use std::io::{Read, Write};
use std::process::{Command, Stdio};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};
use touchdown_models::Cancel;

const KEEP_START: usize = 12_000;
const KEEP_END: usize = 24_000;

pub struct Output {
    pub text: String,
    /// `None` when it was stopped.
    pub code: Option<i32>,
    pub timed_out: bool,
    pub took: Duration,
}

#[derive(Default)]
struct Kept {
    start: Vec<u8>,
    end: Vec<u8>,
    dropped: usize,
}

impl Kept {
    fn push(&mut self, mut b: &[u8]) {
        let room = KEEP_START.saturating_sub(self.start.len()).min(b.len());
        self.start.extend_from_slice(&b[..room]);
        b = &b[room..];
        self.end.extend_from_slice(b);
        if self.end.len() > KEEP_END * 2 {
            let cut = self.end.len() - KEEP_END;
            self.end.drain(..cut);
            self.dropped += cut;
        }
    }

    fn text(&self) -> String {
        let cut = self.end.len().saturating_sub(KEEP_END);
        let (start, end) = (String::from_utf8_lossy(&self.start), String::from_utf8_lossy(&self.end[cut..]));
        match self.dropped + cut {
            0 => format!("{start}{end}"),
            n => format!("{start}\n… {n} characters left out …\n{end}"),
        }
    }
}

/// Runs `cmd` in its own process group, so stopping it also stops what it started.
pub fn run(
    mut cmd: Command,
    stdin: Option<Vec<u8>>,
    timeout: Duration,
    cancel: &Cancel,
    on_line: &mut dyn FnMut(&str),
) -> std::io::Result<Output> {
    let started = Instant::now();
    let (mut reader, writer) = std::io::pipe()?;
    cmd.stdout(writer.try_clone()?).stderr(writer);
    cmd.stdin(if stdin.is_some() { Stdio::piped() } else { Stdio::null() });
    #[cfg(unix)]
    std::os::unix::process::CommandExt::process_group(&mut cmd, 0);
    let mut child = cmd.spawn()?;
    // Holds the write end of the pipe; the reader would never finish otherwise.
    drop(cmd);
    if let (Some(bytes), Some(mut pipe)) = (stdin, child.stdin.take()) {
        std::thread::spawn(move || pipe.write_all(&bytes));
    }
    let kept = Arc::new(Mutex::new(Kept::default()));
    let sink = kept.clone();
    let reading = std::thread::spawn(move || {
        let mut buf = [0; 16 * 1024];
        while let Ok(n @ 1..) = reader.read(&mut buf) {
            sink.lock().unwrap().push(&buf[..n]);
        }
    });
    let mut timed_out = false;
    let mut shown = Instant::now();
    let mut pause = 1;
    let code = loop {
        if let Some(status) = child.try_wait()? {
            break status.code();
        }
        timed_out = started.elapsed() > timeout;
        if timed_out || cancel.is_stopped() {
            stop(child.id());
            let _ = child.kill();
            let _ = child.wait();
            break None;
        }
        if shown.elapsed() > Duration::from_millis(300) {
            shown = Instant::now();
            let text = {
                let k = kept.lock().unwrap();
                String::from_utf8_lossy(if k.end.is_empty() { &k.start } else { &k.end }).into_owned()
            };
            if let Some(l) = text.lines().rev().find(|l| !l.trim().is_empty()) {
                on_line(l);
            }
        }
        std::thread::sleep(Duration::from_millis(pause));
        pause = (pause * 2).min(25);
    };
    // A background program may still hold the pipe; give it a moment to say something.
    let wait = Instant::now();
    while !reading.is_finished() && wait.elapsed() < Duration::from_millis(300) {
        std::thread::sleep(Duration::from_millis(2));
    }
    // Also when nothing holds the pipe: a program that writes to a file would go on unseen.
    stop(child.id());
    let text = kept.lock().unwrap().text();
    Ok(Output { text, code, timed_out, took: started.elapsed() })
}

fn stop(group: u32) {
    #[cfg(unix)]
    unsafe {
        libc::killpg(group as i32, libc::SIGKILL);
    }
    #[cfg(not(unix))]
    let _ = group;
}

/// Removes colours and progress-bar rewrites, which only cost tokens.
pub fn plain(text: &str) -> String {
    let mut out = String::with_capacity(text.len());
    let mut chars = text.chars().peekable();
    while let Some(c) = chars.next() {
        match c {
            '\x1b' => match chars.next() {
                Some('[') => while chars.next().is_some_and(|c| !('@'..='~').contains(&c)) {},
                Some(']') => while chars.next().is_some_and(|c| c != '\x07' && c != '\\') {},
                _ => {}
            },
            '\r' if chars.peek() == Some(&'\n') => {}
            '\r' => out.truncate(out.rfind('\n').map_or(0, |i| i + 1)),
            '\n' | '\t' => out.push(c),
            c if c.is_control() => {}
            c => out.push(c),
        }
    }
    out
}

#[cfg(all(test, unix))]
mod tests {
    use super::*;

    fn sh(s: &str, ms: u64) -> Output {
        let mut c = Command::new("sh");
        c.args(["-c", s]);
        run(c, None, Duration::from_millis(ms), &Cancel::default(), &mut |_| {}).unwrap()
    }

    #[test]
    fn collects_limits_and_stops() {
        let o = sh("echo a; echo b >&2; exit 3", 5000);
        assert_eq!((o.text.as_str(), o.code), ("a\nb\n", Some(3)));
        let o = sh("sleep 5", 200);
        assert!(o.timed_out && o.took < Duration::from_secs(2));
        let o = sh("yes | head -c 1000000", 5000);
        assert!(o.text.len() < 40_000 && o.text.contains("left out"));
        let o = sh("sleep 30 & echo started", 5000);
        assert!(o.text.contains("started") && o.took < Duration::from_secs(2));
        assert_eq!(plain("\x1b[31mred\x1b[0m\n10%\r20%\rdone\r\n"), "red\ndone\n");
    }
}
