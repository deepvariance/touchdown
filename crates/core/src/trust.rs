//! Remembers which projects may start their own programs and add skills.
//! The answer is tied to the exact contents, so a later change asks again.

use crate::config::Home;
use crate::{Result, hooks, mcp, skills};
use std::collections::BTreeMap;
use std::fs;
use std::hash::Hasher;
use std::path::Path;

/// Stable content hash of files and folders.
pub fn fingerprint(paths: &[&Path]) -> String {
    #[allow(deprecated)]
    let mut hashers = [std::hash::SipHasher::new_with_keys(1, 2), std::hash::SipHasher::new_with_keys(3, 4)];
    fn add(p: &Path, base: &Path, put: &mut dyn FnMut(&[u8])) {
        put(p.strip_prefix(base).unwrap_or(p).to_string_lossy().as_bytes());
        if p.is_dir() {
            let mut list: Vec<_> =
                fs::read_dir(p).into_iter().flatten().flatten().map(|e| e.path()).collect();
            list.sort();
            for e in list.iter().filter(|e| !e.ends_with(".git") && !e.ends_with("__pycache__")) {
                add(e, base, put);
            }
        } else if let Ok(b) = fs::read(p) {
            put(&(b.len() as u64).to_le_bytes());
            put(&b);
        }
    }
    for p in paths.iter().filter(|p| p.exists()) {
        add(p, p, &mut |b| hashers.iter_mut().for_each(|h| h.write(b)));
    }
    hashers.iter().map(|h| format!("{:016x}", h.finish())).collect()
}

/// A short, stable folder name for a path.
pub fn fingerprint_text(s: &str) -> String {
    #[allow(deprecated)]
    let mut h = std::hash::SipHasher::new_with_keys(5, 6);
    h.write(s.as_bytes());
    format!("{:016x}", h.finish())
}

pub struct Trust<'a>(pub &'a Home);

impl Trust<'_> {
    fn all(&self) -> BTreeMap<String, String> {
        fs::read(self.0.path("trust.json"))
            .ok()
            .and_then(|b| serde_json::from_slice(&b).ok())
            .unwrap_or_default()
    }

    pub fn has(&self, name: &str, print: &str) -> bool {
        self.all().get(name).is_some_and(|p| p == print)
    }

    pub fn set(&self, name: &str, print: Option<&str>) -> Result<()> {
        let mut all = self.all();
        match print {
            Some(p) => all.insert(name.into(), p.into()),
            None => all.remove(name),
        };
        self.0.write_private("trust.json", &serde_json::to_string_pretty(&all).unwrap())
    }
}

/// The name under which the user allowed the project's check to run although nothing contains it.
/// It goes with the text of the command.
pub fn open_check(root: &Path) -> String {
    format!("open-check:{}", root.display())
}

/// Files whose text goes into the agent's own instructions.
pub const INSTRUCTIONS: &[&str] = &["AGENTS.md", "CLAUDE.md"];

/// What a project would add to the agent, for the user to accept or not.
pub struct ProjectExtras {
    pub name: String,
    pub print: String,
    pub summary: Vec<String>,
}

pub fn project_extras(root: &Path) -> Option<ProjectExtras> {
    extras_of(root, root)
}

/// The same for a copy of the project, under the name of the folder it was copied from.
pub fn extras_of(root: &Path, base: &Path) -> Option<ProjectExtras> {
    let mut summary = vec![];
    for s in mcp::read(&root.join(".mcp.json")).unwrap_or_default() {
        summary.push(s.summary());
    }
    // A file with a mistake is reported when the session starts.
    for h in hooks::read(&root.join(".touchdown/hooks.json"), true).unwrap_or_default() {
        summary.push(format!("run `{}` at {} (inside the sandbox)", h.line(), h.event));
    }
    for s in skills::in_project(root) {
        summary.push(format!("use the skill \"{}\"", s.name));
    }
    for f in INSTRUCTIONS.iter().filter(|f| root.join(f).is_file()) {
        summary.push(format!("give the agent the instructions in {f}"));
    }
    if summary.is_empty() {
        return None;
    }
    let mut paths = vec![root.join(".mcp.json"), root.join(".touchdown")];
    paths.extend(skills::PROJECT_FOLDERS.iter().chain(INSTRUCTIONS).map(|f| root.join(f)));
    let refs: Vec<&Path> = paths.iter().map(|p| p.as_path()).collect();
    Some(ProjectExtras { name: format!("project:{}", base.display()), print: fingerprint(&refs), summary })
}
