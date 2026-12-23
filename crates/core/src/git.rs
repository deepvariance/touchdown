//! Git for our own use. A project's own settings can name programs that git starts, so a project
//! that somebody else made could run anything. Those settings are switched off or refused here.

use crate::Result;
use std::path::Path;
use std::process::Command;

/// Switched off for every call. `core.fsmonitor` and hooks run even for `git status`.
const OFF: &[&str] = &[
    "core.hooksPath=/dev/null",
    "core.fsmonitor=false",
    "core.pager=cat",
    "core.editor=true",
    "core.sshCommand=false",
    "core.askPass=",
    "commit.gpgSign=false",
    "tag.gpgSign=false",
    "gpg.program=false",
    "diff.external=",
    // Looking inside a submodule starts git there, with that folder's settings.
    "diff.ignoreSubmodules=dirty",
    "submodule.recurse=false",
    "protocol.ext.allow=never",
    "maintenance.auto=false",
    "gc.auto=0",
];

pub fn command(dir: &Path) -> Command {
    let mut c = Command::new("git");
    OFF.iter().for_each(|o| {
        c.args(["-c", o]);
    });
    c.current_dir(dir).env("GIT_TERMINAL_PROMPT", "0").env_remove("GIT_DIR").env_remove("GIT_WORK_TREE");
    c
}

pub fn run(dir: &Path, args: &[&str]) -> Result<String> {
    Ok(String::from_utf8_lossy(&bytes(command(dir).args(args))?).trim().to_string())
}

/// The exact output, for file contents and patches.
pub fn bytes(c: &mut Command) -> Result<Vec<u8>> {
    let o = c.output().map_err(|e| format!("git: {e}"))?;
    let text = |b: &[u8]| String::from_utf8_lossy(b).trim().to_string();
    match o.status.success() {
        true => Ok(o.stdout),
        false => Err(format!("{}\n{}", text(&o.stderr), text(&o.stdout)).trim().to_string()),
    }
}

/// The branch a project is on, read without starting git.
pub fn branch(root: &Path) -> Option<String> {
    let head = std::fs::read_to_string(root.join(".git/HEAD")).ok()?;
    head.trim().strip_prefix("ref: refs/heads/").map(String::from)
}

/// Settings that run a program under a name the project chooses, so they cannot be listed in `OFF`.
fn starts_a_program(key: &str, value: &str) -> bool {
    let k = key.to_lowercase();
    let last = k.rsplit('.').next().unwrap_or("");
    let named = k.starts_with("filter.") && matches!(last, "clean" | "smudge" | "process")
        || k.starts_with("merge.") && last == "driver"
        || k.starts_with("diff.") && matches!(last, "command" | "textconv");
    // What `git lfs install` writes, word for word, is known and harmless.
    let lfs = ["git-lfs clean -- %f", "git-lfs smudge -- %f", "git-lfs filter-process"];
    named && !value.is_empty() && !lfs.contains(&value)
}

/// Refuses a project whose own settings would start programs. The user's global settings are fine.
pub fn check_settings(dir: &Path) -> Result<()> {
    let o = command(dir)
        .args(["config", "--list", "--show-scope", "--includes", "-z"])
        .output()
        .map_err(|e| format!("git: {e}"))?;
    if !o.status.success() {
        return Err(format!("git settings could not be read: {}", String::from_utf8_lossy(&o.stderr).trim()));
    }
    let text = String::from_utf8_lossy(&o.stdout).into_owned();
    let parts: Vec<&str> = text.split('\0').collect();
    for [scope, entry] in parts.as_chunks::<2>().0 {
        let (key, value) = entry.split_once('\n').unwrap_or((entry, ""));
        if matches!(*scope, "local" | "worktree") && starts_a_program(key, value) {
            return Err(format!(
                "This project's git settings start a program (`{key}` runs `{value}`), so Touchdown will not use git here. If you know it is safe, move the setting to your own settings with `git config --global`, and remove it with `git config --local --unset {key}`."
            ));
        }
    }
    Ok(())
}
