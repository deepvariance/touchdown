//! Undo. Each turn is saved in a separate git store outside the project, so the project's own
//! history is never touched.

use crate::Result;
use serde::{Deserialize, Serialize};
use std::collections::{BTreeMap, BTreeSet};
use std::fs;
use std::path::{Path, PathBuf};
use std::process::Command;
use std::sync::Mutex;

const SKIP: &str = ".env\n.env.*\n.brain\nnode_modules\ntarget/\n.venv\nvenv/\n__pycache__/\ndist/\nbuild/\n.next/\n.gradle/\n*.pem\n*.key\n.DS_Store\n";

pub struct Checkpoints {
    root: PathBuf,
    store: PathBuf,
    /// Git allows one save at a time.
    saving: Mutex<()>,
}

#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct Turn {
    /// The same id as in the conversation, so both can go back together.
    #[serde(default)]
    pub id: String,
    pub before: String,
    pub after: String,
    pub title: String,
}

impl Checkpoints {
    /// `None` when git is missing.
    pub fn open(root: &Path, folder: &Path) -> Option<Checkpoints> {
        let c = Checkpoints { root: root.into(), store: folder.join("undo.git"), saving: Mutex::new(()) };
        if !c.store.join("HEAD").exists() {
            fs::create_dir_all(&c.store).ok()?;
            c.git(&["init", "-q"]).ok()?;
        }
        fs::create_dir_all(c.store.join("info")).ok()?;
        fs::write(c.store.join("info/exclude"), SKIP).ok()?;
        Some(c)
    }

    fn git(&self, args: &[&str]) -> Result<Vec<u8>> {
        let mut cmd = Command::new("git");
        cmd.args(["-c", "core.autocrlf=false", "-c", "core.quotepath=false", "-c", "gc.auto=0"])
            .args(args)
            .current_dir(&self.root)
            .env("GIT_DIR", &self.store)
            .env("GIT_WORK_TREE", &self.root)
            .env("GIT_CONFIG_GLOBAL", "/dev/null")
            .env("GIT_CONFIG_NOSYSTEM", "1")
            .env_remove("GIT_INDEX_FILE");
        let o = cmd.output().map_err(|e| format!("git: {e}"))?;
        if o.status.success() {
            Ok(o.stdout)
        } else {
            Err(String::from_utf8_lossy(&o.stderr).trim().to_string())
        }
    }

    fn text(&self, args: &[&str]) -> Result<String> {
        Ok(String::from_utf8_lossy(&self.git(args)?).trim().to_string())
    }

    /// Saves the project as it is now and returns its id.
    pub fn save(&self) -> Result<String> {
        let _one = self.saving.lock().unwrap();
        self.git(&["add", "-A", "--ignore-errors", "."]).or_else(|e| {
            // One unreadable file should not turn undo off.
            if e.contains("adding files failed") || e.contains("Permission denied") {
                Ok(vec![])
            } else {
                Err(e)
            }
        })?;
        self.text(&["write-tree"])
    }

    fn turns(&self) -> Vec<Turn> {
        let text = fs::read_to_string(self.store.join("turns.jsonl")).unwrap_or_default();
        text.lines().filter_map(|l| serde_json::from_str(l).ok()).collect()
    }

    fn write_turns(&self, turns: &[Turn]) -> Result<()> {
        let lines: Vec<String> = turns.iter().map(|t| serde_json::to_string(t).unwrap()).collect();
        fs::write(self.store.join("turns.jsonl"), lines.join("\n") + "\n").map_err(|e| e.to_string())
    }

    /// Records a finished turn. Returns the changed files.
    pub fn finish(&self, before: &str, id: &str, title: &str) -> Result<Vec<String>> {
        let after = self.save()?;
        if after == before {
            return Ok(vec![]);
        }
        let mut turns = self.turns();
        turns.push(Turn { id: id.into(), before: before.into(), after: after.clone(), title: title.into() });
        let extra = turns.len().saturating_sub(1000);
        self.write_turns(&turns[extra..])?;
        Ok(self.changed(before, &after)?.into_iter().map(|c| c.1).collect())
    }

    /// What the files that changed since `before` contained then. `None` for files that are new.
    pub(crate) fn old_files(&self, before: &str, now: &str) -> Result<Vec<crate::look::Old>> {
        let list = self.changed(before, now)?.into_iter();
        list.map(|(kind, path)| {
            let old = match kind {
                'A' => None,
                _ => Some(self.git(&["cat-file", "blob", &format!("{before}:{path}")])?),
            };
            Ok((path, old))
        })
        .collect()
    }

    /// Files that lost or altered lines since `before`, or are gone. Pure additions do not count.
    pub(crate) fn altered(&self, before: &str, now: &str) -> Result<Vec<String>> {
        let out = self.git(&["diff", "--numstat", "-z", "--no-renames", before, now])?;
        let text = String::from_utf8_lossy(&out).into_owned();
        let lines = text.split('\0').filter_map(|l| {
            let mut parts = l.splitn(3, '\t');
            let (_, minus, path) = (parts.next()?, parts.next()?, parts.next()?);
            (minus != "0").then(|| path.to_string())
        });
        Ok(lines.collect())
    }

    /// The difference as text, for a model to read.
    pub(crate) fn patch(&self, before: &str, now: &str) -> Result<String> {
        let out = self.git(&["diff", "--no-color", "--no-ext-diff", "--no-textconv", before, now])?;
        Ok(String::from_utf8_lossy(&out).into_owned())
    }

    /// Puts these files back to how they were at `then`. Returns the ones that were different.
    pub(crate) fn put_back(&self, then: &str, only: &BTreeSet<String>) -> Result<Vec<String>> {
        let now = self.save()?;
        let mut done = vec![];
        for (kind, path) in self.changed(then, &now)?.into_iter().filter(|c| only.contains(&c.1)) {
            match kind {
                'A' => fs::remove_file(self.root.join(&path)).map_err(|e| format!("{path}: {e}"))?,
                _ => drop(self.git(&["checkout", then, "--", &path])?),
            }
            done.push(path);
        }
        Ok(done)
    }

    pub(crate) fn changed(&self, a: &str, b: &str) -> Result<Vec<(char, String)>> {
        let out = self.git(&["diff-tree", "-r", "-z", "--no-renames", "--name-status", a, b])?;
        let text = String::from_utf8_lossy(&out).into_owned();
        let parts: Vec<&str> = text.split('\0').filter(|s| !s.is_empty()).collect();
        Ok(parts
            .as_chunks::<2>()
            .0
            .iter()
            .map(|p| (p[0].chars().next().unwrap_or('M'), p[1].to_string()))
            .collect())
    }

    /// Takes back the last turn. Files the user edited since then are never overwritten.
    pub fn undo(&self) -> Result<(String, Vec<String>)> {
        let turn = self.turns().pop().ok_or("There is nothing to undo.")?;
        let now = self.save()?;
        let files = self.take_back(std::slice::from_ref(&turn), &now)?;
        let mut turns = self.turns();
        turns.pop();
        self.write_turns(&turns)?;
        Ok((turn.title, files))
    }

    /// Takes back all of these turns together. `undo` brings the files forward again.
    pub fn rewind(&self, ids: &[String]) -> Result<Vec<String>> {
        let (mut back, kept): (Vec<Turn>, Vec<Turn>) =
            self.turns().into_iter().partition(|t| !t.id.is_empty() && ids.contains(&t.id));
        if back.is_empty() {
            return Ok(vec![]);
        }
        let now = self.save()?;
        let files = self.take_back(&back, &now)?;
        self.write_turns(&kept)?;
        let title = format!("going back before \"{}\"", back.remove(0).title);
        self.finish(&now, "", &title)?;
        Ok(files)
    }

    /// Puts files back to how they were before the first of `turns` (oldest first) that changed them.
    /// All or nothing: one file that somebody else edited in between stops everything.
    fn take_back(&self, turns: &[Turn], now: &str) -> Result<Vec<String>> {
        let mut first: BTreeMap<String, (char, String)> = BTreeMap::new();
        let mut clash = BTreeSet::new();
        for (i, t) in turns.iter().enumerate() {
            for (kind, path) in self.changed(&t.before, &t.after)? {
                first.entry(path).or_insert((kind, t.before.clone()));
            }
            let next = turns.get(i + 1).map_or(now, |n| n.before.as_str());
            let between = self.changed(&t.after, next)?;
            clash.extend(between.into_iter().map(|c| c.1).filter(|p| first.contains_key(p)));
        }
        if !clash.is_empty() {
            return Err(format!(
                "Nothing was undone: these files were edited after the agent finished, and undoing would lose that: {}",
                clash.into_iter().collect::<Vec<_>>().join(", ")
            ));
        }
        for (path, (kind, before)) in &first {
            let full = self.root.join(path);
            if *kind == 'A' {
                match fs::remove_file(&full) {
                    Err(e) if e.kind() != std::io::ErrorKind::NotFound => return Err(format!("{path}: {e}")),
                    _ => {}
                }
                // Leaves no empty folders behind.
                let mut dir = full.parent();
                while let Some(d) = dir.filter(|d| *d != self.root && fs::remove_dir(d).is_ok()) {
                    dir = d.parent();
                }
            } else {
                self.git(&["checkout", before, "--", path])?;
            }
        }
        Ok(first.into_keys().collect())
    }
}
