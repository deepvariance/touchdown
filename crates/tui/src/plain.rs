//! Plain line-by-line output, for `touchdown run`, pipes and logs.

use crate::app::diff_lines;
use crate::picture::{Picture, room};
use crate::style::{accent, clean, dim, red};
use std::io::{IsTerminal, Write};
use std::sync::Mutex;
use touchdown_core::{Answer, Event, Question, Ui};

/// The answer goes to stdout and everything else to stderr, so results can be piped.
#[derive(Default)]
pub struct Plain {
    quiet: bool,
    open: Mutex<bool>,
    /// The names of the helpers.
    crew: Mutex<Vec<String>>,
}

impl Plain {
    pub fn new(quiet: bool) -> Self {
        Plain { quiet, ..Default::default() }
    }

    fn log(&self, s: &str) {
        let mut open = self.open.lock().unwrap();
        if std::mem::take(&mut *open) {
            println!();
        }
        if !self.quiet {
            eprintln!("{s}");
        }
    }
}

impl Ui for Plain {
    fn event(&self, e: Event) {
        match e {
            Event::Text(t) => {
                print!("{}", clean(&t));
                let _ = std::io::stdout().flush();
                *self.open.lock().unwrap() = true;
            }
            Event::TextEnd => {
                if std::mem::take(&mut *self.open.lock().unwrap()) {
                    println!();
                }
            }
            Event::ToolEnd { title, ok, summary, diff, .. } => {
                let mark = if ok { accent("•") } else { red("•") };
                self.log(&format!("{mark} {} {}", clean(&title), dim(&clean(&summary))));
                diff_lines(&diff, 20, 100).iter().for_each(|l| self.log(l));
            }
            Event::Picture { bytes, .. } if !self.quiet && std::io::stderr().is_terminal() => {
                if let (Some(p), Ok((c, r))) = (Picture::read(&bytes), crossterm::terminal::size()) {
                    let size = room(p.shape(), c as usize, r as usize);
                    p.lines(size, 1.0, 0.0).iter().for_each(|l| self.log(&format!("  {l}")));
                }
            }
            Event::Crew(all) => {
                *self.crew.lock().unwrap() = all.into_iter().map(|m| m.name).collect();
                let names = self.crew.lock().unwrap().join(", ");
                self.log(&format!("{} {}", accent("•"), clean(&format!("Agents at work: {names}"))));
            }
            // Only what they did; several answers at once would be unreadable.
            Event::Member(i, e) => {
                if let Event::ToolEnd { title, ok, summary, .. } = *e {
                    let mark = if ok { accent("•") } else { red("•") };
                    let name = self.crew.lock().unwrap().get(i).cloned().unwrap_or_default();
                    let what = clean(&format!("{name}: {title}"));
                    self.log(&format!("  {mark} {what} {}", dim(&clean(&summary))));
                }
            }
            Event::MemberEnd(i, ok, words) => {
                let mark = if ok { accent("✓") } else { red("✗") };
                let name = self.crew.lock().unwrap().get(i).cloned().unwrap_or_default();
                self.log(&format!("  {mark} {}", clean(&format!("{name}: {words}"))));
            }
            Event::Notice(n) | Event::Retry(n) => self.log(&dim(&clean(&n))),
            _ => {}
        }
    }

    fn ask(&self, q: &Question) -> Answer {
        if !std::io::stdin().is_terminal() || !std::io::stderr().is_terminal() {
            return Answer::No(Some("nobody is here to approve this".into()));
        }
        eprintln!("\n{}\n{}\n{}", clean(&q.title), clean(&q.detail), dim(&clean(&q.reason)));
        eprint!("Allow? [y/N] ");
        let mut s = String::new();
        let _ = std::io::stdin().read_line(&mut s);
        if matches!(s.trim().to_lowercase().as_str(), "y" | "yes") { Answer::Yes } else { Answer::No(None) }
    }
}
