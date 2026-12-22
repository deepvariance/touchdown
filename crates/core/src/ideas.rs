//! What to offer when the app opens. Only things that are true for this folder, found without a model.

use crate::results::Checked;
use crate::session::{Saved, now};
use crate::{Result, git};
use std::path::{Path, PathBuf};
use touchdown_brain::Brain;

#[derive(Clone, Debug, PartialEq)]
pub enum Act {
    /// Send this to the agent.
    Say(String),
    /// Put this in the text box for the user to finish.
    Write(String),
    /// Run the project's check.
    Check,
    Resume(String),
    Diff,
    Undo,
}

#[derive(Clone, Debug, PartialEq)]
pub struct Idea {
    pub label: String,
    pub note: String,
    pub act: Act,
}

impl Idea {
    pub fn new(label: impl Into<String>, act: Act) -> Idea {
        Idea { label: label.into(), note: String::new(), act }
    }
    fn say(label: &str, text: &str) -> Idea {
        Idea::new(label, Act::Say(text.into()))
    }
}

/// What is known about a project without asking git.
pub struct Facts {
    pub root: PathBuf,
    pub files: usize,
    pub code: bool,
    pub check: Option<String>,
    pub last: Option<Checked>,
    /// Files changed after the last check, so its result may be wrong by now.
    pub stale: bool,
    pub sessions: Vec<(String, u64, String)>,
}

impl Facts {
    pub fn new(root: &Path, brain: &Brain, check: Option<String>, sessions: &[Saved]) -> Facts {
        let last = Checked::load(brain.dir()).filter(|_| check.is_some());
        Facts {
            root: root.into(),
            files: brain.map().len(),
            code: brain.map().has_code(),
            check,
            stale: last.as_ref().is_some_and(|l| brain.map().newest() > l.time),
            last,
            sessions: sessions.iter().map(|s| (s.id.clone(), s.time, s.title.clone())).collect(),
        }
    }

    /// At most three, the most useful first.
    pub fn ideas(&self) -> Vec<Idea> {
        let mut v = vec![];
        if self.files == 0 {
            for (label, start) in [
                ("Build a website", "Build a website about "),
                ("Build a small app", "Build an app that "),
                ("Build a command-line tool", "Build a command-line tool that "),
            ] {
                v.push(Idea::new(label, Act::Write(start.into())));
            }
            return v;
        }
        if let Some(l) = self.last.as_ref().filter(|l| !l.ok) {
            v.push(match (self.stale, l.failed.len()) {
                (true, _) => Idea::new("Run the tests again", Act::Check),
                (_, 0) => Idea::say("Fix the failing check", "Run the project's check and fix what fails."),
                (_, 1) => {
                    Idea::say("Fix the failing test", &format!("Fix the failing test {}.", l.failed[0]))
                }
                (_, n) => Idea::say(
                    &format!("Fix the {n} failing tests"),
                    &format!("Fix the failing tests: {}.", l.failed[..n.min(20)].join(", ")),
                ),
            });
        }
        match changed(&self.root).unwrap_or(0) {
            0 => {}
            n => v.push(Idea {
                note: if n == 1 { "1 file".into() } else { format!("{n} files") },
                ..Idea::say(
                    "Review my changes",
                    "Review my changes that are not committed yet. Look for mistakes and things that are missing. Change nothing.",
                )
            }),
        }
        // Older ones are found with /resume.
        if let Some((id, time, title)) =
            self.sessions.first().filter(|s| now().saturating_sub(s.1) < 14 * 86_400)
        {
            let label = format!("Continue: {title}");
            v.push(Idea { note: ago(*time), ..Idea::new(label, Act::Resume(id.clone())) });
        }
        match self.code {
            true => {
                if self.check.is_none() {
                    v.push(Idea::say(
                        "Add the first tests",
                        "This project has no tests yet. Add a few for its most important parts, with the usual tool for its language, and run them.",
                    ));
                }
                if self.check.is_some() && self.last.is_none() {
                    v.push(Idea::new("Run the tests", Act::Check));
                }
                v.push(Idea::say(
                    "Explain this project",
                    "Explain this project briefly: what it does, how it is built and where to start reading. Change nothing.",
                ));
            }
            false => v.push(Idea::say(
                "Summarise these files",
                "Summarise the documents in this folder briefly. Change nothing.",
            )),
        }
        v.truncate(3);
        v
    }
}

/// How many files have changes that are not committed.
fn changed(root: &Path) -> Result<usize> {
    if !root.join(".git").exists() {
        return Ok(0);
    }
    git::check_settings(root)?;
    Ok(git::run(root, &["status", "--porcelain", "--no-renames"])?.lines().filter(|l| !l.is_empty()).count())
}

pub fn ago(t: u64) -> String {
    let (n, what) = match now().saturating_sub(t) {
        0..60 => return "just now".into(),
        s @ 60..3600 => (s / 60, "minute"),
        s @ 3600..86400 => (s / 3600, "hour"),
        s => (s / 86400, "day"),
    };
    format!("{n} {what}{} ago", if n == 1 { "" } else { "s" })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn offers_only_what_is_true() {
        let root = std::env::temp_dir().join(format!("td-ideas-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&root);
        std::fs::create_dir_all(&root).unwrap();
        let facts = |files, code| Facts {
            root: root.clone(),
            files,
            code,
            check: None,
            last: None,
            stale: false,
            sessions: vec![],
        };
        let labels = |f: &Facts| f.ideas().into_iter().map(|i| i.label).collect::<Vec<_>>();
        assert_eq!(labels(&facts(0, false))[0], "Build a website");
        assert_eq!(labels(&facts(3, false)), ["Summarise these files"]);
        assert_eq!(labels(&facts(3, true)), ["Add the first tests", "Explain this project"]);
        let mut f = facts(3, true);
        f.check = Some("pytest".into());
        assert_eq!(labels(&f), ["Run the tests", "Explain this project"]);
        let failed = vec!["a::x".to_string(), "a::y".to_string()];
        f.last = Some(Checked { failed, ..Default::default() });
        f.sessions = vec![("1-2".into(), now() - 7300, "dark mode".into())];
        assert_eq!(labels(&f), ["Fix the 2 failing tests", "Continue: dark mode", "Explain this project"]);
        assert_eq!(f.ideas()[1].note, "2 hours ago");
        f.stale = true;
        assert_eq!(f.ideas()[0].act, Act::Check);
        f.sessions[0].1 = 5;
        f.last.as_mut().unwrap().ok = true;
        std::fs::write(root.join("a.py"), "x").unwrap();
        assert_eq!(labels(&f), ["Explain this project"]);
        if git::run(&root, &["init", "-q"]).is_ok() {
            assert_eq!(labels(&f)[0], "Review my changes");
            assert_eq!(f.ideas()[0].note, "1 file");
        }
    }
}
