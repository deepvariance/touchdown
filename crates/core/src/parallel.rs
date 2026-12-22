//! Several agents at once. Each works in its own copy of the project (a git worktree); the results
//! are merged one by one, checked together, and only then placed in the user's folder.

use crate::agent::{Agent, Options, Outcome};
use crate::git::{self, run as git};
use crate::router::Router;
use crate::text::one_line;
use crate::ui::{Event, Ui};
use crate::{Result, config};
use std::path::{Path, PathBuf};
use std::sync::Arc;
use touchdown_brain::Brain;
use touchdown_models::Cancel;

#[derive(Debug)]
pub struct Piece {
    pub goal: String,
    pub result: Result<Outcome>,
    /// Set when the work was not merged; the changes are kept on this branch.
    pub left_on: Option<String>,
    pub changed: bool,
}

#[derive(Debug)]
pub struct Report {
    pub pieces: Vec<Piece>,
    /// True when the combined work is in the user's folder.
    pub placed: bool,
    /// Where the combined work is if it could not be placed.
    pub branch: Option<String>,
    pub check: Option<bool>,
}

/// Folders git ignores but tests need; shared by link instead of installed again.
const SHARED: &[&str] = &["node_modules", ".venv"];

struct Place {
    root: PathBuf,
    base: PathBuf,
    folders: Vec<PathBuf>,
    home: PathBuf,
}

impl Place {
    fn add(&mut self, name: &str, commit: &str) -> Result<PathBuf> {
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

fn commit_all(dir: &Path, message: &str) -> Result<bool> {
    let mut args = vec!["add", "-A", "--", ".", ":(exclude,glob)**/.env", ":(exclude,glob)**/.env.local"];
    let skip: Vec<String> = SHARED.iter().map(|s| format!(":(exclude){s}")).collect();
    args.extend(skip.iter().map(String::as_str));
    git(dir, &args)?;
    if git(dir, &["diff", "--cached", "--quiet"]).is_ok() {
        return Ok(false);
    }
    git(dir, &["commit", "-q", "-m", message])?;
    Ok(true)
}

fn agent(router: &Arc<Router>, ui: Arc<dyn Ui>, cancel: &Cancel, dir: &Path) -> Result<Agent> {
    Agent::new(router.clone(), ui, cancel.clone(), Options { save: false, ..Options::new(dir) })
}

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
    let home = router.home().0.clone();
    let main_brain = Brain::open(&root, &home).map_err(|e| e.to_string())?;
    let id = format!("{}-{}", crate::session::now(), std::process::id());
    let base = config::user_home().join(".cache/touchdown/parallel").join(&id);
    std::fs::create_dir_all(&base).map_err(|e| e.to_string())?;
    let mut place = Place { root: root.clone(), base, folders: vec![], home: home.clone() };

    let mut dirs = vec![];
    for i in 0..goals.len() {
        let dir = place.add(&format!("{}", i + 1), &start)?;
        let b = Brain::open(&dir, &home).map_err(|e| e.to_string())?;
        for n in main_brain.notes() {
            let _ = b.remember(&n);
        }
        dirs.push(dir);
    }
    // Four at a time: more would mostly wait for rate limits and the computer.
    let next = std::sync::atomic::AtomicUsize::new(0);
    let done: Vec<std::sync::Mutex<Option<Result<Outcome>>>> =
        goals.iter().map(|_| Default::default()).collect();
    std::thread::scope(|s| {
        for _ in 0..goals.len().min(4) {
            s.spawn(|| {
                loop {
                    let i = next.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
                    let Some(goal) = goals.get(i) else { return };
                    let r = if cancel.is_stopped() {
                        Ok(Outcome::Stopped)
                    } else {
                        agent(&router, ui(i), cancel, &dirs[i]).and_then(|mut a| a.turn(goal))
                    };
                    *done[i].lock().unwrap() = Some(r);
                }
            });
        }
    });

    let total = place.add("all", &start)?;
    let mut pieces = vec![];
    let mut merged = 0;
    for (i, goal) in goals.iter().enumerate() {
        let result = done[i].lock().unwrap().take().unwrap_or(Ok(Outcome::Stopped));
        if let Ok(b) = Brain::open(&dirs[i], &home) {
            b.notes().iter().for_each(|n| {
                let _ = main_brain.remember(n);
            });
        }
        let changed = commit_all(&dirs[i], &one_line(goal, 70))?;
        let commit = git(&dirs[i], &["rev-parse", "HEAD"])?;
        let good = matches!(result, Ok(Outcome::Passed | Outcome::Finished));
        let mut left_on = None;
        if changed {
            let in_place = good && merge(&router, ui(i), cancel, &total, &commit, goal)?;
            if in_place {
                merged += 1;
            } else {
                let branch = format!("touchdown/{id}-{}", i + 1);
                git(&root, &["branch", &branch, &commit])?;
                left_on = Some(branch);
            }
        }
        pieces.push(Piece { goal: goal.clone(), result, left_on, changed });
    }
    let mut report = Report { pieces, placed: false, branch: None, check: None };
    if merged == 0 || cancel.is_stopped() && merged == 0 {
        return Ok(report);
    }
    // Pieces that work alone can still break each other.
    let screen = ui(goals.len());
    let mut a = agent(&router, screen.clone(), cancel, &total)?;
    if (merged > 1 || a.tools.check.is_some())
        && let Some((ok, output)) = a.tools.run_check()
    {
        let ok = ok
            || {
                screen.event(Event::Notice("The combined work fails its check. Fixing it.".into()));
                let goal = format!(
                    "Several changes were just merged and the check now fails:\n{output}\n\nFix it while keeping what every change was meant to do:\n- {}",
                    goals.join("\n- ")
                );
                matches!(a.turn(&goal), Ok(Outcome::Passed))
                    && commit_all(&total, "Fix problems after merging").is_ok()
            };
        report.check = Some(ok);
    }
    let commit = git(&total, &["rev-parse", "HEAD"])?;
    let untouched =
        git(&root, &["rev-parse", "HEAD"])? == start && git(&root, &["status", "--porcelain"])?.is_empty();
    if report.check != Some(false) && untouched && git(&root, &["merge", "-q", "--ff-only", &commit]).is_ok()
    {
        report.placed = true;
    } else {
        let branch = format!("touchdown/{id}");
        git(&root, &["branch", &branch, &commit])?;
        report.branch = Some(branch);
    }
    Ok(report)
}

/// Merges one piece. If it conflicts, an agent resolves it; if that fails, nothing is merged.
fn merge(
    router: &Arc<Router>,
    ui: Arc<dyn Ui>,
    cancel: &Cancel,
    total: &Path,
    commit: &str,
    goal: &str,
) -> Result<bool> {
    let before = git(total, &["rev-parse", "HEAD"])?;
    if git(total, &["merge", "-q", "--no-edit", "-m", &format!("Merge: {}", one_line(goal, 60)), commit])
        .is_ok()
    {
        return Ok(true);
    }
    let files = git(total, &["diff", "--name-only", "--diff-filter=U"])?;
    let undo = || {
        let _ = git(total, &["merge", "--abort"]);
        let _ = git(total, &["reset", "-q", "--hard", &before]);
        Ok(false)
    };
    if files.is_empty() || cancel.is_stopped() {
        return undo();
    }
    ui.event(Event::Notice(format!(
        "Two agents changed the same lines in {}. Combining them.",
        files.replace('\n', ", ")
    )));
    let ask = format!(
        "A git merge stopped with conflicts in:\n{files}\n\nThe change being merged was meant to: {goal}\n\nEdit those files so both sides' intentions are kept, and remove every conflict marker. Do not run git commands."
    );
    let solved = agent(router, ui, cancel, total).and_then(|mut a| a.turn(&ask));
    let marked = files.lines().any(|f| {
        std::fs::read_to_string(total.join(f))
            .is_ok_and(|t| t.lines().any(|l| l.starts_with("<<<<<<< ") || l.starts_with(">>>>>>> ")))
    });
    if !matches!(solved, Ok(Outcome::Passed | Outcome::Finished))
        || marked
        || !commit_all(total, &format!("Merge: {}", one_line(goal, 60)))?
    {
        return undo();
    }
    Ok(true)
}
