//! A second look at finished work. A fresh conversation gets the request and the change, but not what
//! the first model thought, and writes a few tests. Only a test that runs and fails can send the work
//! back. An opinion never does.

use crate::agent::{Agent, Lead, Options};
use crate::parallel::Place;
use crate::results::Check;
use crate::text::{middle_cut, one_line, some};
use crate::tools::Tools;
use crate::ui::{Answer, Event, Question, Ui};
use crate::{Result, git, safety};
use std::fs;
use std::path::Path;
use std::sync::Arc;
use touchdown_models::{Cancel, Message};

/// Enough to read the change, write the tests and run them.
const STEPS: usize = 25;

/// Tests written for one request. They never go into the project.
pub(crate) struct Look {
    files: Vec<(String, Vec<u8>)>,
    command: String,
}

/// A file as it was before the work: `None` if it did not exist.
pub(crate) type Old = (String, Option<Vec<u8>>);

pub(crate) enum Seen {
    /// Every new test passes. The words say how much that means.
    Good(String),
    /// These words go to the model.
    Bad(Vec<String>, String),
    /// Nothing was learned.
    Nothing(String),
}

/// The screen of the second look: a few words on its own line, and nobody is asked anything.
struct Aside {
    to: Arc<dyn Ui>,
    id: u64,
}

impl Ui for Aside {
    fn event(&self, e: Event) {
        if let Event::ToolStart { title, .. } = e {
            self.to.event(Event::ToolProgress { id: self.id, text: title });
        }
    }
    fn ask(&self, _: &Question) -> Answer {
        Answer::No(Some("nobody can answer during the second look".into()))
    }
}

/// One second look: where it happens and whose rules it follows.
pub(crate) struct Looker<'a> {
    pub tools: &'a Tools,
    pub lead: Lead,
    pub cancel: &'a Cancel,
    pub id: u64,
}

impl Looker<'_> {
    fn agent(&self, dir: &Path, check: &str) -> Result<Agent> {
        let o = Options {
            save: false,
            check: Some(check.into()),
            from: Some(self.lead.clone()),
            base: Some(self.tools.root.clone()),
            steps: STEPS,
            ..Options::new(dir)
        };
        let ui = Arc::new(Aside { to: self.tools.ui.clone(), id: self.id });
        Agent::new(self.tools.router.clone(), ui, self.cancel.clone(), o)
    }

    /// Lets a fresh conversation write the tests. `None` if it wrote none that can be used.
    pub fn write(&self, place: &mut Place, now: &str, change: &str) -> Result<Option<Look>> {
        let dir = place.add("look", now)?;
        let mut a = self.agent(&dir, "")?;
        let ask = format!(
            "A developer asked for this:\n<request>\n{}\n</request>\n\nSomebody made this change for it. It is already in your folder:\n<change>\n{}\n</change>\n\nFind out whether the change really does what was asked. Think about what would show that it is wrong: a case that was forgotten, an edge of the input, something that worked before and is broken now. Then write 2 to 5 small tests for the likeliest mistakes, in one or two NEW test files, with the test tool and in the style of this project.\n- Test only what the request says, or what clearly worked before. Do not test details that the request leaves open, such as exact wording or names it does not give.\n- Do not change any file that exists, and do not fix anything.\n- Run your tests. Correct mistakes in the tests themselves. A test that fails because the change is wrong is what you are looking for: leave it failing.\n- Your last line must be `Run: ` and the command that runs only your new files.",
            one_line(&self.lead.request, 6000),
            middle_cut(change, 40_000)
        );
        a.turn(&ask)?;
        self.cancel.check().map_err(|e| e.message)?;
        let said = a.history().iter().rev().find_map(|m| match m {
            Message::Assistant { text, .. } if !text.trim().is_empty() => Some(text.clone()),
            _ => None,
        });
        let command = said.as_deref().and_then(command_in);
        let new = git::bytes(git::command(&dir).args(["ls-files", "--others", "--exclude-standard", "-z"]))?;
        let mut files = vec![];
        for f in String::from_utf8_lossy(&new).split('\0').filter(|f| !f.is_empty()) {
            let full = dir.join(f);
            // Links and what a test run leaves behind are no tests.
            let plain = fs::symlink_metadata(&full).is_ok_and(|m| m.is_file() && m.len() < 100_000);
            if plain && crate::results::is_test(f) && !f.contains("__pycache__") {
                files.push((f.to_string(), fs::read(&full).map_err(|e| e.to_string())?));
            }
        }
        let good = |c: &String| safety::classify(c, &dir) == safety::Verdict::Allow;
        Ok(match command.filter(good) {
            Some(command) if (1..=5).contains(&files.len()) => Some(Look { files, command }),
            _ => None,
        })
    }

    fn run(&self, look: &Look, place: &mut Place, name: &str, now: &str, old: &[Old]) -> Result<Check> {
        let dir = place.add(name, now)?;
        let put = |f: &str, b: &[u8]| {
            let full = dir.join(f);
            let made = full.parent().map_or(Ok(()), fs::create_dir_all);
            made.and_then(|_| fs::write(&full, b)).map_err(|e| format!("{f}: {e}"))
        };
        for (f, was) in old {
            match was {
                Some(b) => put(f, b)?,
                None => drop(fs::remove_file(dir.join(f))),
            }
        }
        for (f, b) in &look.files {
            if dir.join(f).exists() {
                return Err(format!("{f} is in the project already"));
            }
            put(f, b)?;
        }
        let a = self.agent(&dir, &look.command)?;
        a.tools.run_check().ok_or("the tests could not run".into())
    }

    /// Runs the tests on the work, and on the code before it.
    pub fn judge(&self, look: &Look, place: &mut Place, now: &str, old: &[Old]) -> Result<Seen> {
        let new = self.run(look, place, "with", now, &[])?;
        self.cancel.check().map_err(|e| e.message)?;
        // A test that does not even start, or whose name we cannot read, says nothing about the work.
        if new.timed_out || !new.ok && new.failed.is_empty() {
            return Ok(Seen::Nothing("the new tests did not run properly".into()));
        }
        let before = self.run(look, place, "without", now, old)?;
        if new.ok {
            return Ok(Seen::Good(match before.ok {
                false => "new tests pass, and failed on the code as it was".into(),
                true => "new tests pass, but they also pass on the code as it was".into(),
            }));
        }
        let broke: Vec<String> = new
            .failed
            .iter()
            .filter(|_| before.ok || !before.failed.is_empty())
            .filter(|f| !before.failed.contains(f))
            .cloned()
            .collect();
        let files: String = look
            .files
            .iter()
            .map(|(f, b)| {
                format!("<file path=\"{f}\">\n{}\n</file>\n", middle_cut(&String::from_utf8_lossy(b), 8_000))
            })
            .collect();
        let note = match broke.is_empty() {
            true => String::new(),
            false => format!(
                "\nThese passed on the code before your change, so the change broke something: {}.\n",
                some(&broke)
            ),
        };
        Ok(Seen::Bad(
            new.failed.clone(),
            format!(
                "(Second look, not written by the user.) The project's check passes, but somebody who knows only the request and the change wrote tests for it, and these fail: {}.\n{note}\n{files}\nTheir output:\n{}\n\nIf a test shows a real mistake, fix the code. If a test asks for something the user did not ask for, change nothing and say why in one line. The test files are not in the project; do not add them.",
                some(&new.failed),
                middle_cut(&new.text, 6_000)
            ),
        ))
    }
}

/// The command in the last line that begins with `Run:`.
fn command_in(said: &str) -> Option<String> {
    let line = said.lines().rev().find_map(|l| {
        let l = l.trim().trim_start_matches(['*', '-', ' ']);
        l.strip_prefix("Run:").map(|r| r.trim_matches(['*', '`', ' ']).to_string())
    })?;
    (!line.is_empty()).then_some(line)
}

#[cfg(test)]
mod tests {
    #[test]
    fn finds_the_command() {
        let c = |s: &str| super::command_in(s);
        assert_eq!(c("Two tests.\n\nRun: `pytest -q test_new.py`").unwrap(), "pytest -q test_new.py");
        assert_eq!(c("**Run:** `go test ./a`\n").unwrap(), "go test ./a");
        assert_eq!((c("I ran it."), c("Run:")), (None, None));
    }
}
