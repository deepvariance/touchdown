//! Several agents at once. Each works in its own copy of the project (a git worktree); the results
//! are merged one by one, checked together, and only then placed in the user's folder.

use crate::agent::{Agent, Lead, Options, Outcome};
use crate::git::{self, run as git};
use crate::router::Router;
use crate::text::one_line;
use crate::ui::{Answer, Change, Event, Inbox, Member, Question, Ui};
use crate::{Result, config};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::{Arc, Mutex};
use touchdown_brain::Brain;
use touchdown_models::{Cancel, Message};

#[derive(Debug)]
pub struct Piece {
    pub goal: String,
    pub result: Result<Outcome>,
    /// Set when the work was not merged; the changes are kept on this branch.
    pub left_on: Option<String>,
    pub changed: bool,
    /// The last answer of the agent.
    pub said: String,
}

impl Piece {
    /// Whether it went well, and how it ended in a few words.
    pub fn words(&self) -> (bool, String) {
        let (ok, mut text) = match &self.result {
            Ok(Outcome::Passed) => (true, "check passed".to_string()),
            Ok(Outcome::Finished) => (true, "finished".into()),
            Ok(Outcome::Builds) => (true, "it builds".into()),
            Ok(Outcome::Failing) => (false, "its check still fails".into()),
            Ok(Outcome::Stopped) => (false, "stopped".into()),
            Err(e) => (false, e.clone()),
        };
        if let Some(b) = &self.left_on {
            text += &format!("; not merged, kept on {b}");
        } else if !self.changed {
            text += ", no changes";
        }
        (ok && self.left_on.is_none(), text)
    }
}

#[derive(Debug, Default)]
pub struct Report {
    pub pieces: Vec<Piece>,
    /// True when the combined work is in the user's folder.
    pub placed: bool,
    /// Where the combined work is if it could not be placed.
    pub branch: Option<String>,
    /// `None` when there is no check, or when it failed in the same way before.
    pub check: Option<bool>,
    /// The check already failed before the agents started, and nothing new fails.
    pub old_failure: bool,
    /// Why the work was not placed.
    pub why: String,
}

/// Folders git ignores but tests need; shared by link instead of installed again.
const SHARED: &[&str] = &["node_modules", ".venv"];

pub(crate) struct Place {
    root: PathBuf,
    base: PathBuf,
    folders: Vec<PathBuf>,
    home: PathBuf,
    /// Names for this run's branches.
    id: String,
    /// Who makes the commits, for people who have not told git their name.
    me: &'static [&'static str],
}

impl Place {
    pub(crate) fn new(root: &Path, home: &Path) -> Result<Place> {
        static NEXT: AtomicUsize = AtomicUsize::new(0);
        let n = NEXT.fetch_add(1, Ordering::Relaxed);
        let id = format!("{}-{}{n}", crate::session::now(), std::process::id());
        let base = config::user_home().join(".cache/touchdown/parallel").join(&id);
        std::fs::create_dir_all(&base).map_err(|e| e.to_string())?;
        let known =
            git(root, &["config", "user.email"]).is_ok() && git(root, &["config", "user.name"]).is_ok();
        let me: &[&str] =
            if known { &[] } else { &["-c", "user.name=Touchdown", "-c", "user.email=touchdown@localhost"] };
        Ok(Place { root: root.into(), base, folders: vec![], home: home.into(), id, me })
    }

    /// Git, with a name for commits.
    fn git(&self, dir: &Path, args: &[&str]) -> Result<String> {
        git(dir, &[self.me, args].concat())
    }

    fn keep(&self, name: &str, commit: &str) -> Result<String> {
        let branch = format!("touchdown/{}{name}", self.id);
        git(&self.root, &["branch", &branch, commit])?;
        Ok(branch)
    }

    /// The project as it is now, with everything that is not committed yet, as a commit of its own.
    /// The user's branch and index stay as they are.
    pub(crate) fn snapshot(&self) -> Result<String> {
        let index = self.base.join("index");
        // Starting from the user's index saves reading every file again. The copy keeps its time: git
        // reads a file again if it is not older than the index, and would else miss an edit of the same
        // length in the same second.
        let from = self.root.join(git(&self.root, &["rev-parse", "--git-path", "index"])?);
        let kept = std::fs::metadata(&from).and_then(|m| m.modified()).and_then(|time| {
            std::fs::copy(&from, &index)?;
            std::fs::File::options().write(true).open(&index)?.set_modified(time)
        });
        if kept.is_err() {
            let _ = std::fs::remove_file(&index);
        }
        let run = |args: &[&str]| {
            let out =
                git::bytes(git::command(&self.root).env("GIT_INDEX_FILE", &index).args(self.me).args(args))?;
            Ok::<_, String>(String::from_utf8_lossy(&out).trim().to_string())
        };
        let skip = not_shared();
        run(&[&["add", "-A", "--", "."], &skip.iter().map(String::as_str).collect::<Vec<_>>()[..]].concat())?;
        let tree = run(&["write-tree"])?;
        let head = git(&self.root, &["rev-parse", "-q", "--verify", "HEAD"]).ok();
        match head {
            Some(h) if git(&self.root, &["rev-parse", &format!("{h}^{{tree}}")])? == tree => Ok(h),
            Some(h) => run(&["commit-tree", &tree, "-p", &h, "-m", "Before the helpers"]),
            None => run(&["commit-tree", &tree, "-m", "Before the helpers"]),
        }
    }

    pub(crate) fn add(&mut self, name: &str, commit: &str) -> Result<PathBuf> {
        let dir = self.base.join(name);
        git(&self.root, &["worktree", "add", "-q", "--detach", &dir.to_string_lossy(), commit])?;
        self.folders.push(dir.clone());
        let dir = dir.canonicalize().map_err(|e| e.to_string())?;
        #[cfg(unix)]
        for s in SHARED.iter().filter(|s| self.root.join(s).is_dir() && !dir.join(s).exists()) {
            let _ = std::os::unix::fs::symlink(self.root.join(s), dir.join(s));
        }
        Ok(dir)
    }
}

impl Drop for Place {
    fn drop(&mut self) {
        for f in &self.folders {
            if let Ok(real) = f.canonicalize() {
                Brain::forget(&real, &self.home);
            }
            let _ = git(&self.root, &["worktree", "remove", "--force", &f.to_string_lossy()]);
        }
        let _ = std::fs::remove_dir_all(&self.base);
        let _ = git(&self.root, &["worktree", "prune"]);
    }
}

/// What never goes into a commit: secrets, and folders that are only linked.
fn not_shared() -> Vec<String> {
    let secrets = [":(exclude,glob)**/.env", ":(exclude,glob)**/.env.local"].map(String::from);
    secrets.into_iter().chain(SHARED.iter().map(|s| format!(":(exclude){s}"))).collect()
}

fn commit_all(place: &Place, dir: &Path, message: &str) -> Result<bool> {
    let skip = not_shared();
    git(
        dir,
        &[&["add", "-A", "--", "."], &skip.iter().map(String::as_str).collect::<Vec<_>>()[..]].concat(),
    )?;
    if git(dir, &["diff", "--cached", "--quiet"]).is_ok() {
        return Ok(false);
    }
    place.git(dir, &["commit", "-q", "-m", message])?;
    Ok(true)
}

pub struct Goal {
    /// One or two words.
    pub name: String,
    pub task: String,
}

/// Whether two tasks look so alike that they may be the same job: nearly the same words, or a file of
/// code that both name.
pub(crate) fn alike(a: &str, b: &str) -> bool {
    use std::collections::BTreeSet;
    let words = |t: &str| -> BTreeSet<String> {
        let end = |c: char| !c.is_alphanumeric();
        t.split_whitespace().map(|w| w.trim_matches(end).to_lowercase()).filter(|w| !w.is_empty()).collect()
    };
    let (a, b) = (words(a), words(b));
    let both: Vec<&String> = a.intersection(&b).collect();
    let file = |w: &str| {
        let p = Path::new(w);
        let short =
            |e: &std::ffi::OsStr| e.len() <= 5 && e.to_string_lossy().starts_with(char::is_alphabetic);
        p.extension().is_some_and(short) && !crate::tools::is_prose(p)
    };
    let all = a.union(&b).count();
    a == b || both.iter().any(|w| file(w)) || all >= 6 && both.len() * 10 >= all * 6
}

/// A task may name files by their full path. An agent must find them in its own copy.
fn moved(task: &str, from: &Path, to: &Path) -> String {
    let (from, to) = (from.display().to_string(), to.display().to_string());
    let task = task.replace(&from, &to);
    // The same folder, as macOS also calls it.
    match from.strip_prefix("/private") {
        Some(short) if !to.contains(short) => task.replace(short, &to),
        _ => task,
    }
}

/// One run of several agents, whoever started it.
struct Work<'a> {
    router: &'a Arc<Router>,
    /// The screen of each agent. The one after the last is for combining.
    ui: &'a (dyn Fn(usize) -> Arc<dyn Ui> + Sync),
    cancel: &'a Cancel,
    /// The project folder of the user.
    home: &'a Path,
    /// What each agent is told, and a line for its commit.
    tasks: Vec<(String, String)>,
    reach: Vec<(Inbox, Cancel)>,
    options: &'a (dyn Fn(usize, &Path) -> Options + Sync),
    /// How many may work at the same time.
    most: usize,
    /// Called when the copies are ready, before the agents start.
    begin: &'a (dyn Fn(&[PathBuf]) + Sync),
    end: &'a (dyn Fn(usize, &Piece) + Sync),
}

impl Work<'_> {
    fn agent(&self, i: usize, cancel: &Cancel, dir: &Path) -> Result<Agent> {
        Agent::new(self.router.clone(), (self.ui)(i), cancel.clone(), (self.options)(i, dir))
    }

    /// Lets one agent do its task.
    fn one(&self, i: usize, dir: &Path) -> Piece {
        let (inbox, cancel) = &self.reach[i];
        let mut said = String::new();
        let result = if cancel.is_stopped() {
            Ok(Outcome::Stopped)
        } else {
            self.agent(i, cancel, dir).and_then(|mut a| {
                a.inbox = inbox.clone();
                let mut r = a.turn(&moved(&self.tasks[i].0, self.home, dir));
                // Typed in the last moment, after the agent had stopped reading.
                loop {
                    let late: Vec<String> = inbox.lock().unwrap().drain(..).collect();
                    if late.is_empty() || !matches!(r, Ok(o) if o != Outcome::Stopped) {
                        break;
                    }
                    a.tools.ui.event(Event::Steered(late.join("\n")));
                    r = a.turn(&late.join("\n"));
                }
                let last = a.history().iter().rev().find_map(|m| match m {
                    Message::Assistant { text, .. } if !text.trim().is_empty() => {
                        Some(text.trim().to_string())
                    }
                    _ => None,
                });
                said = last.unwrap_or_default();
                r
            })
        };
        let changed = git(dir, &["status", "--porcelain"]).is_ok_and(|s| !s.is_empty());
        Piece { goal: self.tasks[i].1.clone(), result, left_on: None, changed, said }
    }

    /// All agents do their work from `start`, and what is good is merged. Returns the merged commit.
    fn run(&self, place: &mut Place, start: &str) -> Result<(Report, Option<String>, PathBuf)> {
        let main = Brain::open(&place.root, &place.home).map_err(|e| e.to_string())?;
        let n = self.tasks.len();
        let mut dirs = vec![];
        for i in 0..n {
            let dir = place.add(&format!("{}", i + 1), start)?;
            let b = Brain::open(&dir, &place.home).map_err(|e| e.to_string())?;
            for note in main.notes() {
                let _ = b.remember(&note);
            }
            dirs.push(dir);
        }
        let total = place.add("all", start)?;
        (self.begin)(&dirs);

        let next = AtomicUsize::new(0);
        let done: Vec<Mutex<Option<Piece>>> = (0..n).map(|_| Default::default()).collect();
        std::thread::scope(|s| {
            for _ in 0..n.min(self.most) {
                s.spawn(|| {
                    loop {
                        let i = next.fetch_add(1, Ordering::Relaxed);
                        let Some(dir) = dirs.get(i) else { return };
                        let p = self.one(i, dir);
                        (self.end)(i, &p);
                        *done[i].lock().unwrap() = Some(p);
                    }
                });
            }
        });

        let mut report = Report::default();
        let mut merged = vec![];
        for (i, dir) in dirs.iter().enumerate() {
            let mut p = done[i].lock().unwrap().take().ok_or("an agent crashed")?;
            if let Ok(b) = Brain::open(dir, &place.home) {
                b.notes().iter().for_each(|note| drop(main.remember(note)));
            }
            p.changed = commit_all(place, dir, &self.tasks[i].1)?;
            if p.changed {
                let commit = git(dir, &["rev-parse", "HEAD"])?;
                let good = p.result.as_ref().is_ok_and(|o| o.is_good()) && !self.cancel.is_stopped();
                if good && self.merge(place, &total, &commit, &self.tasks[i].1)? {
                    merged.push(p.result.clone());
                } else {
                    p.left_on = Some(place.keep(&format!("-{}", i + 1), &commit)?);
                    (self.end)(i, &p);
                }
            }
            report.pieces.push(p);
        }
        if merged.is_empty() {
            return Ok((report, None, total));
        }
        // Pieces that work alone can still break each other. One alone was already checked as it is.
        if matches!(merged[..], [Ok(Outcome::Passed | Outcome::Builds)]) {
            report.check = Some(true);
        } else {
            let mut a = self.agent(n, self.cancel, &total)?;
            if let Some(check) = a.tools.run_check() {
                let (unknown, mut ok, output) = (check.unknown(), check.ok, check.text);
                let mut old = None;
                if unknown {
                    a.tools.ui.event(Event::Notice(
                        "The check did not run to its end, so the combined work is not tested.".into(),
                    ));
                } else if !ok {
                    old = self.failed_before(place, start)?;
                    report.old_failure = nothing_new(&old, &output);
                }
                if !ok && !unknown && !report.old_failure {
                    a.tools.ui.event(Event::Notice("The combined work fails its check. Fixing it.".into()));
                    let goals: Vec<&str> = self.tasks.iter().map(|t| t.0.as_str()).collect();
                    let leave = match &old {
                        Some(old) if !old.is_empty() => {
                            format!(
                                "\n\nThese failed before the changes, so leave them alone: {}",
                                old.join(", ")
                            )
                        }
                        _ => String::new(),
                    };
                    let ask = format!(
                        "Several changes were just merged and the check now fails:\n{output}{leave}\n\nFix it while keeping what every change was meant to do:\n- {}",
                        goals.join("\n- ")
                    );
                    let done = a.turn(&ask);
                    commit_all(place, &total, "Fix problems after merging")?;
                    ok = matches!(done, Ok(Outcome::Passed | Outcome::Builds));
                    if !ok && old.is_some() && matches!(done, Ok(Outcome::Failing | Outcome::Finished)) {
                        report.old_failure = a.tools.run_check().is_some_and(|c| nothing_new(&old, &c.text));
                    }
                }
                report.check = (!report.old_failure && !unknown).then_some(ok);
            }
        }
        let commit = git(&total, &["rev-parse", "HEAD"])?;
        Ok((report, Some(commit), total))
    }

    /// Runs the check on the project as it was. The names of what failed, or `None` if it passed.
    fn failed_before(&self, place: &mut Place, start: &str) -> Result<Option<Vec<String>>> {
        let dir = place.add("before", start)?;
        let a = Agent::new(
            self.router.clone(),
            Arc::new(Silent),
            self.cancel.clone(),
            (self.options)(usize::MAX, &dir),
        )?;
        let old = a.tools.run_check().filter(|c| !c.ok && !c.unknown());
        Ok(old.map(|c| c.failed))
    }

    /// Merges one piece. If it conflicts, an agent resolves it; if that fails, nothing is merged.
    fn merge(&self, place: &Place, total: &Path, commit: &str, title: &str) -> Result<bool> {
        let before = git(total, &["rev-parse", "HEAD"])?;
        let message = format!("Merge: {}", one_line(title, 60));
        if place.git(total, &["merge", "-q", "--no-edit", "-m", &message, commit]).is_ok() {
            return Ok(true);
        }
        let files = git(total, &["diff", "--name-only", "--diff-filter=U"])?;
        let undo = || {
            let _ = git(total, &["merge", "--abort"]);
            let _ = git(total, &["reset", "-q", "--hard", &before]);
            Ok(false)
        };
        if files.is_empty() || self.cancel.is_stopped() {
            return undo();
        }
        let last = self.tasks.len();
        (self.ui)(last).event(Event::Notice(format!(
            "Two agents changed the same lines in {}. Combining them.",
            files.replace('\n', ", ")
        )));
        let ask = format!(
            "A git merge stopped with conflicts in:\n{files}\n\nThe change being merged was meant to: {title}\n\nEdit those files so both sides' intentions are kept, and remove every conflict marker. Do not run git commands."
        );
        let solved = self.agent(last, self.cancel, total).and_then(|mut a| a.turn(&ask));
        let marked = files.lines().any(|f| {
            std::fs::read_to_string(total.join(f))
                .is_ok_and(|t| t.lines().any(|l| l.starts_with("<<<<<<< ") || l.starts_with(">>>>>>> ")))
        });
        if !solved.is_ok_and(|o| o.is_good()) || marked || !commit_all(place, total, &message)? {
            return undo();
        }
        Ok(true)
    }
}

/// Whether everything that fails now also failed before. If the names cannot be read, a check that
/// failed before says nothing about the new work, so it is not held against it.
fn nothing_new(old: &Option<Vec<String>>, output: &str) -> bool {
    let Some(old) = old else { return false };
    let now = crate::results::read(false, output).failed;
    if old.is_empty() || now.is_empty() {
        old.is_empty() == now.is_empty()
    } else {
        now.iter().all(|n| old.contains(n))
    }
}

struct Silent;

impl Ui for Silent {
    fn event(&self, _: Event) {}
    fn ask(&self, _: &Question) -> Answer {
        Answer::No(None)
    }
}

/// Separate tasks from the command line. The result becomes new commits on the user's branch.
pub fn run(
    router: Arc<Router>,
    ui: &(dyn Fn(usize) -> Arc<dyn Ui> + Sync),
    cancel: &Cancel,
    dir: &Path,
    goals: &[String],
) -> Result<Report> {
    let root = config::project_root(dir)?;
    git::check_settings(&root)?;
    let start = git(&root, &["rev-parse", "HEAD"])
        .map_err(|_| "Parallel work needs a git project with at least one commit.")?;
    if !git(&root, &["status", "--porcelain"])?.is_empty() {
        return Err("Commit or stash your changes first, so the agents' work can be merged safely.".into());
    }
    let mut place = Place::new(&root, &router.home().0)?;
    let work = Work {
        router: &router,
        ui,
        cancel,
        home: &root,
        tasks: goals.iter().map(|g| (g.clone(), one_line(g, 70))).collect(),
        reach: goals.iter().map(|_| (Inbox::default(), cancel.part())).collect(),
        options: &|_, dir| Options { save: false, base: Some(root.clone()), ..Options::new(dir) },
        // More would mostly wait for rate limits and the computer.
        most: 4,
        begin: &|_| {},
        end: &|_, _| {},
    };
    let (mut report, commit, _) = work.run(&mut place, &start)?;
    let Some(commit) = commit else { return Ok(report) };
    let untouched =
        git(&root, &["rev-parse", "HEAD"])? == start && git(&root, &["status", "--porcelain"])?.is_empty();
    if report.check != Some(false) && untouched && git(&root, &["merge", "-q", "--ff-only", &commit]).is_ok()
    {
        report.placed = true;
    } else {
        report.branch = Some(place.keep("", &commit)?);
    }
    Ok(report)
}

/// Helpers that an agent started. Their work goes into the project folder like the agent's own edits.
pub struct Crew<'a> {
    pub router: &'a Arc<Router>,
    pub ui: &'a Arc<dyn Ui>,
    pub cancel: &'a Cancel,
    pub root: &'a Path,
    pub check: &'a str,
    pub goals: &'a [Goal],
    pub lead: Lead,
    /// The call of `start_agents`, to report progress on.
    pub id: u64,
    pub may_change: &'a dyn Fn(&str) -> bool,
}

pub fn crew(c: Crew) -> Result<Report> {
    git::check_settings(c.root)?;
    let mut place = Place::new(c.root, &c.router.home().0)?;
    let start = place.snapshot()?;
    let n = c.goals.len();
    let reach: Vec<(Inbox, Cancel)> = (0..n).map(|_| (Inbox::default(), c.cancel.part())).collect();
    let tasks = c.goals.iter().enumerate().map(|(i, g)| {
        let others: Vec<String> = c.goals.iter().enumerate().filter(|(j, _)| *j != i)
            .map(|(_, o)| format!("- {}: {}", o.name, one_line(&o.task, 200))).collect();
        let text = format!(
            "{}\n\n(You are one of {n} agents that work at the same time, each in its own copy of the project. The user asked: \"{}\"\nDo only the task above, no more than the user asked for, and stop as soon as it works. The others do these parts, so do not touch them:\n{}\nTheir work is missing in your copy: run only the tests of your own part. The whole project is tested when everything is combined.\nWhen you are done, say in two or three lines what you did.)",
            g.task,
            one_line(&c.lead.request, 1000),
            others.join("\n")
        );
        (text, one_line(&format!("{}: {}", g.name, g.task), 70))
    });
    let work = Work {
        router: c.router,
        ui: &|i| match c.goals.get(i) {
            Some(g) => Arc::new(Lane { to: c.ui.clone(), at: i, name: g.name.clone() }),
            None => Arc::new(Combining { to: c.ui.clone(), id: c.id }),
        },
        cancel: c.cancel,
        home: c.root,
        tasks: tasks.collect(),
        reach: reach.clone(),
        // The tests of the whole project cannot pass while the other parts are missing. A helper runs the
        // tests of its own part; the full check runs once, on everything together.
        options: &|i, dir| Options {
            save: false,
            check: Some(if i < n { String::new() } else { c.check.into() }),
            from: Some(c.lead.clone()),
            base: Some(c.root.into()),
            ..Options::new(dir)
        },
        most: n,
        begin: &|dirs| {
            let members = c.goals.iter().zip(dirs).zip(&reach).map(|((g, d), (inbox, cancel))| Member {
                name: g.name.clone(),
                task: g.task.clone(),
                root: d.clone(),
                inbox: inbox.clone(),
                cancel: cancel.clone(),
            });
            c.ui.event(Event::Crew(members.collect()));
        },
        end: &|i, p| {
            let (ok, text) = p.words();
            c.ui.event(Event::MemberEnd(i, ok, text));
        },
    };
    let (mut report, commit, total) = work.run(&mut place, &start)?;
    let Some(commit) = commit else { return Ok(report) };
    let list = git::bytes(git::command(c.root).args([
        "diff",
        "--name-only",
        "--no-renames",
        "-z",
        &start,
        &commit,
    ]))?;
    let files: Vec<String> =
        String::from_utf8_lossy(&list).split('\0').filter(|f| !f.is_empty()).map(String::from).collect();
    report.why = if report.check == Some(false) {
        "the check fails on it".into()
    } else if let Some(f) = files.iter().find(|f| !(c.may_change)(f)) {
        format!("it changes {f}, which is protected")
    } else if let Err(e) = put(&place, &start, &commit) {
        format!("it does not fit files that changed meanwhile ({})", one_line(&e, 200))
    } else {
        report.placed = true;
        for f in files.iter().take(200) {
            let old =
                git::bytes(git::command(c.root).args(["cat-file", "blob", &format!("{start}:{f}")])).ok();
            let new = std::fs::read(total.join(f)).unwrap_or_default();
            // Pictures and other binary files have nothing to compare.
            let (Ok(old), Ok(new)) = (old.map(String::from_utf8).transpose(), String::from_utf8(new)) else {
                continue;
            };
            c.ui.event(Event::Changed(Arc::new(Change { path: c.root.join(f), old, new })));
        }
        return Ok(report);
    };
    report.branch = Some(place.keep("", &commit)?);
    Ok(report)
}

/// Brings the difference between two commits into the project folder: all of it or nothing.
/// Files that the user changed elsewhere in the meantime stay as they are.
fn put(place: &Place, start: &str, commit: &str) -> Result<()> {
    let patch = place.base.join("patch");
    let args =
        ["diff", "--binary", "--full-index", "--no-renames", "--no-color", "--no-ext-diff", "--no-textconv"];
    let text = git::bytes(git::command(&place.root).args(args).args([start, commit]))?;
    if text.is_empty() {
        return Ok(());
    }
    std::fs::write(&patch, text).map_err(|e| e.to_string())?;
    git(&place.root, &["apply", "--whitespace=nowarn", &patch.to_string_lossy()]).map(drop)
}

/// A helper's screen: passes everything on, marked with its place.
struct Lane {
    to: Arc<dyn Ui>,
    at: usize,
    name: String,
}

impl Ui for Lane {
    fn event(&self, e: Event) {
        self.to.event(Event::Member(self.at, Box::new(e)));
    }
    fn ask(&self, q: &Question) -> Answer {
        let title = format!("{}: {}", self.name, q.title);
        self.to.ask(&Question { title, from: Some(self.at), ..q.clone() })
    }
}

/// The screen for putting the pieces together: a few words on the line of the call.
struct Combining {
    to: Arc<dyn Ui>,
    id: u64,
}

impl Ui for Combining {
    fn event(&self, e: Event) {
        let text = match e {
            Event::Checked(_) => return self.to.event(e),
            Event::ToolStart { title, .. } => format!("Combining: {title}"),
            Event::Notice(n) => n,
            _ => return,
        };
        self.to.event(Event::ToolProgress { id: self.id, text });
    }
    fn ask(&self, q: &Question) -> Answer {
        self.to.ask(&Question { title: format!("Combining: {}", q.title), ..q.clone() })
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn tasks_that_may_be_the_same_job() {
        assert!(alike("Fix the login.", "fix the login"));
        assert!(alike("Write tests for src/login.py", "Clean up the errors in `src/login.py`."));
        assert!(alike(
            "Add a dark theme to the settings page of the app",
            "Add a dark theme to the settings page and the app"
        ));
        assert!(!alike("Write tests for src/login.py", "Write tests for src/search.py"));
        assert!(!alike("Build the page, see README.md", "Write the server, see README.md"));
        assert!(!alike("left job", "right job"));
    }

    #[test]
    fn an_edit_in_the_same_second_is_in_the_snapshot() {
        let dir = std::env::temp_dir().join(format!("td-snapshot-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let g = |args: &[&str]| git(&dir, args).unwrap();
        let then = std::time::SystemTime::now() - std::time::Duration::from_secs(60);
        let at = |f: &str| {
            std::fs::File::options().write(true).open(dir.join(f)).unwrap().set_modified(then).unwrap()
        };
        g(&["init", "-q"]);
        g(&["config", "core.trustctime", "false"]);
        std::fs::write(dir.join("a.py"), "a - b").unwrap();
        at("a.py");
        let mut place = Place::new(&dir, &dir.join("home")).unwrap();
        g(&["add", "a.py"]);
        place.git(&dir, &["commit", "-qm", "start"]).unwrap();
        // The same length and the same time: only the time of the index tells git to look again.
        std::fs::write(dir.join("a.py"), "a + b").unwrap();
        at("a.py");
        at(".git/index");
        let commit = place.snapshot().unwrap();
        let copy = place.add("x", &commit).unwrap();
        assert_eq!(std::fs::read_to_string(copy.join("a.py")).unwrap(), "a + b");
        drop(place);
        std::fs::remove_dir_all(&dir).unwrap();
    }
}
