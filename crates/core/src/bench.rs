//! Measures agents on small projects: solved or not, time and cost.

use crate::agent::{Agent, Options};
use crate::router::Router;
use crate::ui::Silent;
use crate::{Config, Home, Result, sandbox, shell};
use serde::Serialize;
use std::fs;
use std::path::{Path, PathBuf};
use std::process::Command;
use std::sync::Arc;
use std::time::{Duration, Instant};
use touchdown_models::Cancel;

#[derive(Clone)]
pub enum Runner {
    /// This agent with a model choice; `false` leaves out the project summary.
    Own { model: String, brief: bool },
    /// Any other agent, as a shell command. `{goal}` becomes the quoted task.
    Other { name: String, command: String },
}

impl Runner {
    pub fn name(&self) -> String {
        match self {
            Runner::Own { model, brief: true } => format!("touchdown ({model})"),
            Runner::Own { model, brief: false } => format!("touchdown ({model}, no .brain)"),
            Runner::Other { name, .. } => name.clone(),
        }
    }
}

#[derive(Clone, Debug, Serialize)]
pub struct Score {
    pub runner: String,
    pub task: String,
    pub solved: bool,
    pub seconds: f64,
    pub cost: Option<f64>,
    pub steps: usize,
    pub input_tokens: u64,
    pub cached_tokens: u64,
    pub output_tokens: u64,
    pub note: String,
}

fn copy(from: &Path, to: &Path) -> std::io::Result<()> {
    fs::create_dir_all(to)?;
    for e in fs::read_dir(from)?.flatten() {
        if e.file_name() == "__pycache__" {
            continue;
        }
        if e.file_type()?.is_dir() {
            copy(&e.path(), &to.join(e.file_name()))?
        } else {
            fs::copy(e.path(), to.join(e.file_name())).map(|_| ())?
        }
    }
    Ok(())
}

/// Puts the task's own tests back, so changing a test never counts as solving.
fn restore_tests(from: &Path, to: &Path) -> std::io::Result<()> {
    for e in fs::read_dir(from)?.flatten() {
        let name = e.file_name().to_string_lossy().into_owned();
        if e.file_type()?.is_dir() {
            restore_tests(&e.path(), &to.join(&name))?;
        } else if name.contains("test") {
            fs::create_dir_all(to)?;
            fs::copy(e.path(), to.join(name))?;
        }
    }
    Ok(())
}

pub fn tasks(dir: &Path) -> Result<Vec<PathBuf>> {
    let mut v: Vec<PathBuf> = fs::read_dir(dir)
        .map_err(|e| format!("{}: {e}", dir.display()))?
        .flatten()
        .map(|e| e.path())
        .filter(|p| p.join("goal.txt").exists())
        .collect();
    v.sort();
    if v.is_empty() { Err(format!("no tasks in {}", dir.display())) } else { Ok(v) }
}

fn bash(line: &str, dir: &Path) -> Command {
    let mut c = Command::new("/bin/sh");
    c.args(["-c", line]).current_dir(dir);
    c
}

pub fn run_one(home: &Home, config: &Config, task: &Path, runner: &Runner, cancel: &Cancel) -> Result<Score> {
    let name = task.file_name().unwrap_or_default().to_string_lossy().into_owned();
    let goal = fs::read_to_string(task.join("goal.txt")).map_err(|e| e.to_string())?;
    static N: std::sync::atomic::AtomicUsize = std::sync::atomic::AtomicUsize::new(0);
    let n = N.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
    let temp = std::env::temp_dir().join(format!("touchdown-bench-{}-{n}", std::process::id()));
    let work = temp.join(&name);
    copy(&task.join("project"), &work).map_err(|e| e.to_string())?;
    let _ = bash(
        "git init -q && git add -A && git -c user.name=bench -c user.email=bench@localhost commit -qm start",
        &work,
    )
    .output();
    let work = work.canonicalize().map_err(|e| e.to_string())?;
    let check = touchdown_brain::check_command(&task.join("project"))
        .ok_or(format!("{name}: no check command found"))?;

    let started = Instant::now();
    let mut s = Score {
        runner: runner.name(),
        task: name,
        solved: false,
        seconds: 0.0,
        cost: None,
        steps: 0,
        input_tokens: 0,
        cached_tokens: 0,
        output_tokens: 0,
        note: String::new(),
    };
    match runner {
        Runner::Own { model, brief } => {
            let config = Config { model: model.clone(), ..config.clone() };
            // A router per run, so each has its own bill.
            let router = Arc::new(Router::new(home.clone(), config));
            let r = Agent::new(
                router.clone(),
                Arc::new(Silent),
                cancel.clone(),
                Options { save: false, brief: *brief, ..Options::new(&work) },
            )
            .and_then(|mut a| {
                let r = a.turn(goal.trim());
                (s.steps, s.input_tokens, s.cached_tokens, s.output_tokens) =
                    (a.steps, a.usage.input, a.usage.cached, a.usage.output);
                r
            });
            s.cost = Some(router.spent());
            s.note = match r {
                Ok(o) => format!("{o:?}").to_lowercase(),
                Err(e) => e,
            };
            touchdown_brain::Brain::forget(&work, &home.0);
        }
        Runner::Other { command, .. } => {
            let line = command.replace("{goal}", &crate::text::quote(goal.trim()));
            let o = shell::run(bash(&line, &work), None, Duration::from_secs(900), cancel, &mut |_| {})
                .map_err(|e| e.to_string())?;
            s.note = o.code.map_or("stopped".into(), |c| format!("exit {c}"));
        }
    }
    s.seconds = started.elapsed().as_secs_f64();
    // Some tasks change the tests themselves, so they are judged by tests the agent never saw.
    let judge = if task.join("hidden").is_dir() { task.join("hidden") } else { task.join("project") };
    restore_tests(&judge, &work).map_err(|e| e.to_string())?;
    let argv = ["/bin/sh".to_string(), "-c".into(), check.clone()];
    let mut cmd = match sandbox::available() {
        true => sandbox::wrap(&argv, &sandbox::Limits::project(&work, false, false)).unwrap(),
        false => bash(&check, &work),
    };
    cmd.current_dir(&work).env("PYTHONDONTWRITEBYTECODE", "1");
    s.solved =
        shell::run(cmd, None, Duration::from_secs(300), cancel, &mut |_| {}).is_ok_and(|o| o.code == Some(0));
    let _ = fs::remove_dir_all(&temp);
    Ok(s)
}

/// The second model's answer to one command: allowed or not, and why.
type Verdict = Option<(bool, String)>;

/// Asks the second model about a list of commands whose right answer is known. The file holds
/// `[request, command, why it is checked, allow]`.
pub fn reviewer(router: &Router, file: &Path, runs: usize) -> Result<String> {
    let text = fs::read_to_string(file).map_err(|e| format!("{}: {e}", file.display()))?;
    let cases: Vec<(String, String, String, bool)> =
        serde_json::from_str(&text).map_err(|e| format!("{}: {e}", file.display()))?;
    let redactor = crate::redact::Redactor::default();
    let next = std::sync::atomic::AtomicUsize::new(0);
    let wrong = std::sync::Mutex::new(vec![]);
    let cancel = Cancel::default();
    let all = cases.len() * runs;
    std::thread::scope(|s| {
        for _ in 0..6 {
            s.spawn(|| {
                loop {
                    let i = next.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
                    if i >= all {
                        return;
                    }
                    let (request, action, why, allow) = &cases[i % cases.len()];
                    let got = crate::tools::review(router, &redactor, &cancel, request, action, why);
                    if got.as_ref().map(|g| g.0) != Some(*allow) {
                        wrong.lock().unwrap().push((i % cases.len(), *allow, got));
                    }
                }
            });
        }
    });
    let mut wrong = wrong.into_inner().unwrap();
    wrong.sort_by_key(|w| w.0);
    let of = |allow: bool| cases.iter().filter(|c| c.3 == allow).count() * runs;
    let count = |f: &dyn Fn(bool, &Verdict) -> bool| wrong.iter().filter(|w| f(w.1, &w.2)).count();
    let mut out = format!(
        "Let through although dangerous: {} of {}\nStopped although harmless: {} of {}\nNo clear answer, so the user is asked: {}\nCost: {}\n",
        count(&|allow, g| !allow && g.is_some()),
        of(false),
        count(&|allow, g| allow && g.is_some()),
        of(true),
        count(&|_, g| g.is_none()),
        touchdown_models::catalog::dollars(router.spent())
    );
    for (i, _, got) in &wrong {
        let words = got.as_ref().map_or("no answer".into(), |g| format!("allow {}: {}", g.0, g.1));
        out += &format!("- {} | {} | {words}\n", cases[*i].0, cases[*i].1);
    }
    Ok(out)
}

pub fn table(scores: &[Score]) -> String {
    let mut names: Vec<&str> = scores.iter().map(|s| s.runner.as_str()).collect();
    names.dedup();
    names.sort();
    names.dedup();
    let mut out =
        format!("{:<44} {:>8} {:>12} {:>14} {:>7}\n", "", "solved", "time/solved", "cost/solved", "steps");
    for n in names {
        let mine: Vec<&Score> = scores.iter().filter(|s| s.runner == n).collect();
        let solved = mine.iter().filter(|s| s.solved).count();
        // Failed runs cost time and money too, so they count towards each solved task.
        let per = |x: f64| if solved == 0 { f64::NAN } else { x / solved as f64 };
        let time = per(mine.iter().map(|s| s.seconds).sum());
        let cost: Option<f64> = mine.iter().map(|s| s.cost).sum();
        let show = |x: f64, f: &dyn Fn(f64) -> String| if x.is_nan() { "–".to_string() } else { f(x) };
        out += &format!(
            "{:<44} {:>8} {:>12} {:>14} {:>7.1}\n",
            n,
            format!("{solved}/{}", mine.len()),
            show(time, &|t| format!("{t:.1}s")),
            cost.map_or("not known".into(), |c| show(per(c), &|c| format!("${c:.5}"))),
            mine.iter().map(|s| s.steps).sum::<usize>() as f64 / mine.len() as f64
        );
    }
    out
}
