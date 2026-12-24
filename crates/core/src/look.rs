//! A second look at finished work. A fresh conversation gets the request and the change, but not what
//! the first model thought, and writes a few tests. Only a test that runs and fails can send the work
//! back. An opinion never does.

use crate::agent::{Agent, Lead, Options};
use crate::checkpoint::Checkpoints;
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
    /// Each test and what it rests on.
    reasons: Vec<(String, Reason)>,
}

/// What a test rests on. Both kinds can be checked without asking a model.
#[derive(Clone, Debug, PartialEq)]
enum Reason {
    /// These words are in the request.
    Asked(String),
    /// The test passes on the code as it was.
    Worked,
}

/// The project before the work and now, as ids of the undo store.
pub(crate) struct Span<'a> {
    pub undo: &'a Checkpoints,
    pub before: &'a str,
    pub now: &'a str,
}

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
            "A developer asked for this:\n<request>\n{}\n</request>\n\nSomebody made this change for it. It is already in your folder:\n<change>\n{}\n</change>\n\nFind out whether the change really does what was asked. Think about what would show that it is wrong: a case that was forgotten, an edge of the input, something that worked before and is broken now. Then write 2 to 5 small tests for the likeliest mistakes, in one or two NEW test files, with the test tool and in the style of this project.\n- Test only what the request says, or what clearly worked before. Do not test details that the request leaves open, such as exact wording or names it does not give.\n- Do not change any file that exists, and do not fix anything.\n- Every test needs a reason. If you cannot quote the request for it, and it does not protect something that worked before, do not write it.\n- Run your tests. Correct mistakes in the tests themselves. A test that fails because the change is wrong is what you are looking for: leave it failing.\n- End your answer with one line for each test: `Why test_name: \"words copied exactly from the request\"`, or `Why test_name: worked before`. A failing test without a true reason is ignored.\n- After those lines, your last line must be `Run: ` and the command that runs only your new files.",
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
        let reasons = said.as_deref().map(|s| reasons_in(s, &self.lead.request)).unwrap_or_default();
        let good = |c: &String| safety::classify(c, &dir) == safety::Verdict::Allow;
        Ok(match command.filter(good) {
            Some(command) if (1..=5).contains(&files.len()) => Some(Look { files, command, reasons }),
            _ => None,
        })
    }

    /// Runs the tests in a new copy of the work, or with `old`, of the project before it.
    fn run(
        &self,
        look: &Look,
        place: &mut Place,
        name: &str,
        now: &str,
        old: Option<&Span>,
    ) -> Result<Check> {
        let dir = place.add(name, now)?;
        if let Some(s) = old {
            s.undo.turn_back(&dir, s.before, s.now)?;
        }
        for (f, b) in &look.files {
            let full = dir.join(f);
            // Never through a link: it can lead out of the copy.
            let link = |p: &Path| p.starts_with(&dir) && p != dir && p.is_symlink();
            if full.exists() || full.ancestors().any(link) {
                return Err(format!("{f} is in the project already"));
            }
            let made = full.parent().map_or(Ok(()), fs::create_dir_all);
            made.and_then(|_| fs::write(&full, b)).map_err(|e| format!("{f}: {e}"))?;
        }
        let a = self.agent(&dir, &look.command)?;
        a.tools.run_check().ok_or("the tests could not run".into())
    }

    /// Runs the tests on the work, and on the code before it.
    pub fn judge(&self, look: &Look, place: &mut Place, now: &str, old: &Span) -> Result<Seen> {
        let new = self.run(look, place, "with", now, None)?;
        self.cancel.check().map_err(|e| e.message)?;
        // A test that does not even start, or whose name we cannot read, says nothing about the work.
        if new.unknown() || !new.ok && new.failed.is_empty() {
            return Ok(Seen::Nothing("the new tests did not run properly".into()));
        }
        let before = self.run(look, place, "without", now, Some(old))?;
        if new.ok {
            return Ok(Seen::Good(match before.ok {
                false => "new tests pass, and failed on the code as it was".into(),
                true => "new tests pass, but they also pass on the code as it was".into(),
            }));
        }
        // Only a test that rests on something may send the work back.
        let readable = before.ok || !before.failed.is_empty();
        let rests = |f: &String| match look.reason(f) {
            Some(Reason::Asked(_)) => true,
            Some(Reason::Worked) => readable && !before.failed.contains(f),
            None => false,
        };
        let failed: Vec<String> = new.failed.iter().filter(|f| rests(f)).cloned().collect();
        if failed.is_empty() {
            return Ok(Seen::Nothing(format!(
                "{} fails, but nothing in your request asks for it",
                some(&new.failed)
            )));
        }
        let why: String = failed
            .iter()
            .map(|f| match look.reason(f) {
                Some(Reason::Asked(q)) => format!("- {f}: the request says \"{q}\"\n"),
                _ => format!("- {f}: it worked before the change\n"),
            })
            .collect();
        let broke: Vec<String> =
            failed.iter().filter(|_| readable).filter(|f| !before.failed.contains(f)).cloned().collect();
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
        let check = match &self.tools.check {
            Some(_) if self.tools.builds => "The project builds, but somebody",
            Some(_) => "The project's check passes, but somebody",
            None => "Somebody",
        };
        Ok(Seen::Bad(
            failed.clone(),
            format!(
                "(Second look, not written by the user.) {check} who knows only the request and the change wrote tests for it, and these fail: {}.\n\nWhat they rest on:\n{why}{note}\n{files}\nTheir output:\n{}\n\nIf a test shows a real mistake, fix the code. If a test asks for something the user did not ask for, change nothing and say why in one line. The test files are not in the project; do not add them.",
                some(&failed),
                middle_cut(&new.text, 6_000)
            ),
        ))
    }
}

impl Look {
    /// What a failed test rests on. Test tools put the file, the module or the class before its name,
    /// and the case after it: `test_a.py::T::test_x[1]`, `TestX/empty`. Those are not the test.
    fn reason(&self, failed: &str) -> Option<&Reason> {
        let words = |s: &str| -> Vec<String> {
            let parts = s.split(|c: char| !c.is_alphanumeric() && c != '_');
            parts.filter(|w| !w.is_empty()).map(String::from).collect()
        };
        let case = failed.split('[').next().unwrap_or(failed);
        let go = if failed.starts_with("Test") { failed.split('/').next().unwrap_or(failed) } else { failed };
        let own = [words(failed), words(case), words(go)];
        let of = |name: &str| own.iter().any(|o| o.ends_with(&words(name)));
        self.reasons.iter().find(|(name, _)| of(name)).map(|(_, r)| r)
    }
}

/// The reasons after `Why`. A quote counts only if the request really has it.
fn reasons_in(said: &str, request: &str) -> Vec<(String, Reason)> {
    // Case, line breaks and quotation marks may differ.
    let plain = |s: &str| {
        let s: String = s.chars().map(|c| if c.is_alphanumeric() { c } else { ' ' }).collect();
        s.to_lowercase().split_whitespace().collect::<Vec<_>>().join(" ")
    };
    let request = format!(" {} ", plain(request));
    let reason = |l: &str| {
        let l = l.trim().trim_start_matches(['*', '-', '`', ' ']).strip_prefix("Why ")?;
        let (name, why) = l.split_once(": ")?;
        let name = name.trim_matches(['*', '`', ' ']);
        let why = why.trim().trim_matches(['*', '`', '"', '\u{201c}', '\u{201d}', ' ']);
        let quote = plain(why);
        let reason = match quote.as_str() {
            "worked before" => Reason::Worked,
            // One word is no reason.
            q if q.contains(' ') && request.contains(&format!(" {q} ")) => Reason::Asked(one_line(why, 200)),
            _ => return None,
        };
        name.chars().any(char::is_alphanumeric).then(|| (name.to_string(), reason))
    };
    said.lines().filter_map(reason).collect()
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

    #[test]
    fn a_reason_must_be_true() {
        use super::{Look, Reason, reasons_in};
        let request = "Sort the list by date.\nEmpty lists\nmust stay empty.";
        let said = "Why test_empty: \"empty lists must stay empty\"\n- `Why test_old: worked before`\nWhy test_nan: \"numbers may be NaN\"\nWhy test_word: \"date\"\nRun: `pytest -q`";
        let reasons = reasons_in(said, request);
        assert_eq!(reasons.len(), 2, "{reasons:?}");
        let look = Look { files: vec![], command: String::new(), reasons };
        assert_eq!(
            look.reason("tests/test_a.py::T::test_empty"),
            Some(&Reason::Asked("empty lists must stay empty".into()))
        );
        assert_eq!(look.reason("test_old (t.T.test_old)"), Some(&Reason::Worked));
        assert!(look.reason("test_empty_more").is_none() && look.reason("test_nan").is_none());
        // The name of the file or the class is not the name of the test.
        assert!(look.reason("test_empty.py::test_other").is_none());
        assert!(look.reason("test_old/a_test.py::T::test_other").is_none());
        assert!(look.reason("a.py::test_empty[x-1]").is_some() && look.reason("TestA/test_old").is_some());
    }
}
