//! `touchdown run --json`: one JSON object per line on stdout, for scripts and CI.

use serde_json::{Value, json};
use std::collections::HashMap;
use std::io::Write;
use std::sync::Mutex;
use std::time::Instant;
use touchdown_core::ui::{Member, Status};
use touchdown_core::{Answer, Event, Outcome, Question, Ui};
use touchdown_tui::plain::Plain;

pub fn line(v: &Value) {
    // A reader that went away is not our error.
    let mut out = std::io::stdout().lock();
    let _ = writeln!(out, "{v}").and_then(|_| out.flush());
}

#[derive(Default)]
struct State {
    text: String,
    last: String,
    running: HashMap<u64, (Instant, String, Option<String>)>,
    crew: Vec<String>,
}

#[derive(Default)]
pub struct Json(Mutex<State>);

impl Json {
    /// The last thing the agent said.
    pub fn answer(&self) -> String {
        self.0.lock().unwrap().last.clone()
    }
}

impl Ui for Json {
    fn event(&self, e: Event) {
        let mut s = self.0.lock().unwrap();
        match e {
            Event::Text(t) => s.text += &t,
            Event::TextEnd => {
                let text = std::mem::take(&mut s.text).trim().to_string();
                if !text.is_empty() {
                    line(&json!({"type": "text", "text": text}));
                    s.last = text;
                }
            }
            // The answer starts again from its beginning.
            Event::Retry(why) => {
                s.text.clear();
                line(&json!({"type": "notice", "text": why}));
            }
            Event::ToolStart { id, name, path, .. } => {
                s.running.insert(id, (Instant::now(), name, path));
            }
            Event::ToolEnd { id, title, ok, summary, .. } => {
                let (since, name, path) =
                    s.running.remove(&id).unwrap_or((Instant::now(), String::new(), None));
                line(&json!({"type": "tool", "name": name, "title": title, "path": path, "ok": ok,
                             "summary": summary, "seconds": seconds(since)}));
            }
            Event::Crew(all) => {
                s.crew = all.iter().map(|m| m.name.clone()).collect();
                let of =
                    |m: &Member| json!({"type": "agent", "name": m.name, "state": "started", "task": m.task});
                all.iter().for_each(|m| line(&of(m)));
            }
            Event::MemberEnd(i, ok, words) => line(
                &json!({"type": "agent", "name": s.crew.get(i), "state": "ended", "ok": ok, "summary": words}),
            ),
            Event::Notice(n) => line(&json!({"type": "notice", "text": n})),
            _ => {}
        }
    }

    fn ask(&self, q: &Question) -> Answer {
        Plain::default().ask(q)
    }
}

pub fn seconds(since: Instant) -> f64 {
    (since.elapsed().as_secs_f64() * 1000.0).round() / 1000.0
}

pub fn start(s: &Status, folder: &std::path::Path) {
    line(&json!({"type": "start", "version": env!("CARGO_PKG_VERSION"), "session": s.session,
                 "model": s.model, "folder": folder}));
}

pub fn result(
    r: &Result<Outcome, String>,
    answer: &str,
    s: &Status,
    steps: usize,
    since: Instant,
    files: &[String],
) {
    let outcome = match r {
        Ok(Outcome::Passed) => "passed",
        Ok(Outcome::Finished) => "finished",
        Ok(Outcome::Failing) => "failing",
        Ok(Outcome::Stopped) => "stopped",
        Err(_) => "error",
    };
    let cost = s.price_known.then(|| (s.spent * 1e6).round() / 1e6);
    line(&json!({
        "type": "result", "outcome": outcome, "text": answer, "error": r.as_ref().err(),
        "files": files, "session": s.session, "model": s.model, "steps": steps, "seconds": seconds(since),
        "cost_usd": cost, "tokens": {"input": s.input, "cached": s.cached, "output": s.output},
    }));
}
