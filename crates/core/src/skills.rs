//! Skills: folders with a `SKILL.md` that teach the agent a task. Same format as other agents.

use std::fs;
use std::path::{Path, PathBuf};

#[derive(Clone, Debug, PartialEq)]
pub struct Skill {
    pub name: String,
    pub description: String,
    pub folder: PathBuf,
}

/// Where projects keep skills, including folders used by other agents.
pub const PROJECT_FOLDERS: &[&str] = &[".touchdown/skills", ".agents/skills", ".claude/skills"];

impl Skill {
    fn read(folder: &Path) -> Option<Skill> {
        let text = fs::read_to_string(folder.join("SKILL.md")).ok()?;
        let (head, _) = split(&text);
        let mut name = folder.file_name()?.to_string_lossy().into_owned();
        let mut description = String::new();
        let mut in_description = false;
        for line in head.lines() {
            let value = |v: &str| v.trim().trim_matches(['"', '\'']).to_string();
            if let Some(v) = line.strip_prefix("name:") {
                name = value(v);
                in_description = false;
            } else if let Some(v) = line.strip_prefix("description:") {
                description = value(v).trim_start_matches(['|', '>', '-']).trim().to_string();
                in_description = true;
            } else if in_description && line.starts_with([' ', '\t']) {
                description = format!("{description} {}", line.trim()).trim().to_string();
            } else {
                in_description = false;
            }
        }
        let ok = !name.is_empty() && name.chars().all(|c| c.is_alphanumeric() || "-_:.".contains(c));
        ok.then(|| Skill {
            name,
            description: crate::text::one_line(&description, 300),
            folder: folder.into(),
        })
    }

    pub fn load(&self, args: &str) -> Result<String, String> {
        let text =
            fs::read_to_string(self.folder.join("SKILL.md")).map_err(|e| format!("{}: {e}", self.name))?;
        let (_, body) = split(&text);
        let body = body.replace("$ARGUMENTS", args);
        Ok(format!("Skill `{}`. Its files are in {}.\n\n{}", self.name, self.folder.display(), body.trim()))
    }
}

fn split(text: &str) -> (&str, &str) {
    text.strip_prefix("---")
        .and_then(|t| t.split_once("\n---"))
        .map_or(("", text), |(h, b)| (h, b.split_once('\n').map_or("", |x| x.1)))
}

/// Skills inside `dir`, one folder each, by name.
pub fn find(dir: &Path) -> Vec<Skill> {
    let mut v: Vec<Skill> =
        fs::read_dir(dir).into_iter().flatten().flatten().filter_map(|e| Skill::read(&e.path())).collect();
    v.sort_by(|a, b| a.name.cmp(&b.name));
    v
}

pub fn in_project(root: &Path) -> Vec<Skill> {
    PROJECT_FOLDERS.iter().flat_map(|f| find(&root.join(f))).collect()
}

/// Earlier folders win when two skills share a name.
pub fn merge(lists: Vec<Vec<Skill>>) -> Vec<Skill> {
    let mut out: Vec<Skill> = vec![];
    for s in lists.into_iter().flatten() {
        if !out.iter().any(|o| o.name == s.name) {
            out.push(s);
        }
    }
    out
}
