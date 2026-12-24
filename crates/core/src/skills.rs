//! Skills: folders with a `SKILL.md` that teach the agent a task. Same format as other agents.

use crate::config::Home;
use crate::plugins;
use crate::trust::{Trust, project_extras};
use std::fs;
use std::path::{Path, PathBuf};

#[derive(Clone, Debug, PartialEq)]
pub struct Skill {
    pub name: String,
    pub description: String,
    pub folder: PathBuf,
    /// Only the user starts it, so the model does not hear of it.
    pub by_hand: bool,
}

/// Where projects keep skills, including folders used by other agents.
pub const PROJECT_FOLDERS: &[&str] = &[".touchdown/skills", ".agents/skills", ".claude/skills"];

impl Skill {
    pub(crate) fn read(folder: &Path) -> Option<Skill> {
        let text = fs::read_to_string(folder.join("SKILL.md")).ok()?;
        let (head, _) = split(&text);
        let mut name = folder.file_name()?.to_string_lossy().into_owned();
        let mut description = String::new();
        let mut in_description = false;
        let mut by_hand = false;
        for line in head.lines() {
            let value = |v: &str| v.trim().trim_matches(['"', '\'']).to_string();
            if let Some(v) = line.strip_prefix("name:") {
                name = value(v);
                in_description = false;
            } else if let Some(v) = line.strip_prefix("disable-model-invocation:") {
                by_hand = value(v).eq_ignore_ascii_case("true");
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
        // Some write their name in words: `name: My Skill`.
        let name = name.split_whitespace().collect::<Vec<_>>().join("-");
        let ok = !name.is_empty()
            && !name.starts_with('.')
            && name.len() <= 100
            && name.chars().all(|c| c.is_alphanumeric() || "-_:.".contains(c));
        ok.then(|| Skill {
            name,
            description: crate::text::one_line(&description, 300),
            folder: folder.into(),
            by_hand,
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
    let mut v: Vec<Skill> = fs::read_dir(dir)
        .into_iter()
        .flatten()
        .flatten()
        .filter(|e| !e.file_name().to_string_lossy().starts_with('.'))
        .filter_map(|e| Skill::read(&e.path()))
        .collect();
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

/// The user's own skills, those of accepted plugins, and with `project` those of the project.
pub fn all(home: &Home, root: &Path, project: bool) -> Vec<Skill> {
    let mut lists = vec![find(&home.path("skills"))];
    let plugins = plugins::installed(home);
    lists.extend(plugins.iter().filter(|p| p.accepted).map(|p| find(&p.folder.join("skills"))));
    if project {
        lists.push(in_project(root));
    }
    merge(lists)
}

/// What there is now, `had` being what was in use. Skills that appeared in the project since the user
/// accepted it stay off until they accept again; their names come second.
pub fn now(home: &Home, root: &Path, had: &[Skill]) -> (Vec<Skill>, Vec<String>) {
    let mine = in_project(root);
    if mine.is_empty() || project_extras(root).is_none_or(|x| Trust(home).has(&x.name, &x.print)) {
        return (all(home, root, true), vec![]);
    }
    let (on, off): (Vec<Skill>, Vec<Skill>) = mine.into_iter().partition(|s| had.contains(s));
    (merge(vec![all(home, root, false), on]), off.into_iter().map(|s| s.name).collect())
}
