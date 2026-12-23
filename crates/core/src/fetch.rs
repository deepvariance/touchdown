//! Adding skills: from a GitHub page, `owner/repo`, the `npx skills add` line of a website, or a folder.
//! Only files are copied. Nothing that comes with a skill runs here.

use crate::config::Home;
use crate::skills::Skill;
use crate::{Result, git, shell};
use std::fs;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicUsize, Ordering};
use std::time::Duration;
use touchdown_models::Cancel;

/// Where skills come from.
#[derive(Debug, Default, PartialEq)]
struct Source {
    /// An address for git, or a folder.
    from: String,
    branch: Option<String>,
    /// The folder inside it.
    path: String,
    /// Only these skills.
    names: Vec<String>,
}

const HOW: &str = "Give a GitHub link, owner/repo, a line such as `npx skills add owner/repo`, or a folder.";
const RUNS: &str = "That line installs its skill by running a program, which Touchdown does not do. Give the GitHub link of the skill instead.";

/// A line that people copy from a website to add a skill.
pub fn is_line(text: &str) -> bool {
    text.lines().count() == 1
        && !text.starts_with("skills")
        && command(text.trim()).is_some_and(|w| w.is_ok())
}

/// What follows `npx skills add`. An error for other programs, `None` if it is no such line.
fn command(text: &str) -> Option<Result<Vec<&str>>> {
    let mut words = text.trim_start_matches("$ ").split_whitespace().peekable();
    let first = words.next()?;
    match first {
        "npx" | "bunx" | "pnpx" => {}
        "pnpm" | "yarn" | "bun" | "npm" if matches!(words.peek(), Some(&"dlx" | &"x" | &"exec")) => {
            words.next();
        }
        "skills" => words = text.split_whitespace().peekable(),
        _ => return None,
    }
    while words.next_if(|w| w.starts_with('-')).is_some() {}
    let program = words.next().unwrap_or("");
    let program = program.rsplit_once('@').map_or(program, |(p, _)| if p.is_empty() { program } else { p });
    let adds = match program {
        "skills" => words.next_if(|w| matches!(*w, "add" | "a" | "install" | "i")).is_some(),
        "add-skill" => true,
        _ => false,
    };
    Some(if adds { Ok(words.collect()) } else { Err(RUNS.into()) })
}

impl Source {
    fn read(text: &str) -> Result<Source> {
        let text = text.trim().trim_matches(['`', '<', '>', '"', '\'']).trim();
        let words = match command(text) {
            Some(w) => w?,
            // A folder may have spaces in its name.
            None if local(text).is_some() => vec![text],
            None => text.split_whitespace().collect(),
        };
        let (mut place, mut names, mut takes) = (None, vec![], "");
        for w in words {
            let w = w.trim_matches(['"', '\'']);
            match w {
                "-s" | "--skill" | "--skills" => takes = "skill",
                "-a" | "--agent" => takes = "agent",
                _ if w.starts_with("--skill=") => names.push(w[8..].to_string()),
                _ if w.starts_with('-') => takes = "",
                _ if takes == "agent" => {}
                _ if takes == "skill" || place.is_some() => names.push(w.to_string()),
                _ => place = Some(w),
            }
        }
        let mut s = Source::place(place.ok_or(HOW)?)?;
        s.names.extend(names.into_iter().filter(|n| n != "*"));
        Ok(s)
    }

    fn place(p: &str) -> Result<Source> {
        if let Some(dir) = local(p) {
            return Ok(Source { from: dir.to_string_lossy().into_owned(), ..Source::default() });
        }
        let p = p.split('?').next().unwrap_or(p);
        let (p, branch) = match p.split_once('#') {
            // In a page's address it is a place on the page.
            Some((p, b)) if !b.is_empty() && !p.contains("://") => (p, Some(b)),
            Some((p, _)) => (p, None),
            None => (p, None),
        };
        let p = p.trim_end_matches('/');
        let p = p.strip_prefix("git+").unwrap_or(p);
        let p =
            p.strip_prefix("http://github.com/").map_or(p.to_string(), |r| format!("https://github.com/{r}"));
        let (host, rest) = match p.split_once("://") {
            Some(("https", r)) => r.split_once('/').ok_or(HOW)?,
            Some(_) => return Err(format!("Only https:// addresses are used. {HOW}")),
            None => match p.strip_prefix("git@").and_then(|r| r.split_once(':')) {
                Some(x) => x,
                None => {
                    let r = p.strip_prefix("github:").unwrap_or(&p);
                    ("github.com", r.strip_prefix("github.com/").unwrap_or(r))
                }
            },
        };
        let parts: Vec<&str> = rest.split('/').filter(|x| !x.is_empty()).collect();
        let odd = |x: &&str| *x == ".." || x.starts_with("--") || x.len() > 1 && x.starts_with('-');
        if parts.len() < 2 || parts.iter().any(odd) || rest.contains(char::is_whitespace) {
            return Err(HOW.into());
        }
        let mut s = Source { branch: branch.map(String::from), ..Source::default() };
        let host = host.trim_start_matches("www.");
        let repo = |n: usize| format!("https://{host}/{}", parts[..n].join("/"));
        let tail = |v: &[&str]| v.join("/").trim_end_matches("SKILL.md").trim_end_matches('/').to_string();
        match host {
            "github.com" => {
                s.from = repo(2);
                match parts.get(2) {
                    Some(&"tree" | &"blob" | &"raw") if parts.len() > 3 => {
                        s.branch = Some(parts[3].into());
                        s.path = tail(&parts[4..]);
                    }
                    Some(_) => s.path = tail(&parts[2..]),
                    None => {}
                }
                // The short form of `npx skills`: owner/repo@skill
                if let Some((r, name)) = s.from.clone().rsplit_once('@') {
                    s.from = r.into();
                    s.names.push(name.into());
                }
            }
            "raw.githubusercontent.com" if parts.len() > 3 => {
                s.from = format!("https://github.com/{}/{}", parts[0], parts[1]);
                let at = if parts[2..].starts_with(&["refs", "heads"]) { 4 } else { 2 };
                s.branch = parts.get(at).map(|b| b.to_string());
                s.path = tail(parts.get(at + 1..).unwrap_or(&[]));
            }
            "skills.sh" => {
                s.from = format!("https://github.com/{}/{}", parts[0], parts[1]);
                s.names.extend(parts.get(2).map(|n| n.to_string()));
            }
            _ => {
                let n = parts.iter().position(|x| *x == "-").unwrap_or(parts.len());
                s.from = repo(n);
                if parts.len() > n + 2 {
                    s.branch = Some(parts[n + 2].into());
                    s.path = tail(&parts[n + 3..]);
                }
            }
        }
        Ok(s)
    }
}

fn local(p: &str) -> Option<PathBuf> {
    let full = match p.strip_prefix("~/") {
        Some(r) => crate::config::user_home().join(r),
        None => PathBuf::from(p),
    };
    let named = p.starts_with(['/', '.', '~']) || full.is_absolute();
    let full = if full.is_file() && full.ends_with("SKILL.md") { full.parent()?.into() } else { full };
    (named && full.is_dir()).then(|| full.canonicalize().unwrap_or(full))
}

/// Skills that were fetched and wait for the user's yes. Their files go away with this.
#[derive(Debug)]
pub struct Found {
    /// Where they come from, to show.
    pub from: String,
    pub skills: Vec<Skill>,
    /// True when the user named what they want, so there is nothing to choose.
    pub exact: bool,
    temp: Option<PathBuf>,
}

impl Drop for Found {
    fn drop(&mut self) {
        self.temp.iter().for_each(|t| drop(fs::remove_dir_all(t)));
    }
}

/// Looks up what `text` points to. `names` picks from it.
pub fn fetch(home: &Home, text: &str, names: &[String], cancel: &Cancel) -> Result<Found> {
    let mut s = Source::read(text)?;
    s.names.extend(names.iter().cloned());
    let (base, temp, from) = if Path::new(&s.from).is_absolute() {
        (PathBuf::from(&s.from), None, s.from.clone())
    } else {
        static NEXT: AtomicUsize = AtomicUsize::new(0);
        let n = NEXT.fetch_add(1, Ordering::Relaxed);
        let temp = home.path("skills").join(format!(".new-{}-{n}", std::process::id()));
        fs::create_dir_all(&temp).map_err(|e| e.to_string())?;
        let repo = s.from.trim_end_matches(".git");
        let from = if s.path.is_empty() { repo.to_string() } else { format!("{repo} ({})", s.path) };
        // The folder's name is the skill's name if it does not say one itself.
        let dir = temp.join(s.from.trim_end_matches(".git").rsplit('/').next().unwrap_or("skill"));
        (dir, Some(temp), from)
    };
    let mut found = Found { from, skills: vec![], exact: false, temp };
    if let Some(temp) = &found.temp {
        clone(&s, temp, &base, cancel)?;
        no_links(&base);
    }
    let mut start = base.join(&s.path);
    if !start.is_dir() {
        // Not a folder, so it is the name of a skill somewhere inside: owner/repo/skill
        s.names.extend(s.path.rsplit('/').next().map(String::from));
        start = base.clone();
    }
    let mut all = vec![];
    walk(&start, 0, &mut all);
    if s.names.is_empty() {
        // A folder that is a skill itself may hold examples of others.
        if let Some(i) = all.iter().position(|k: &Skill| k.folder == start) {
            all = vec![all.swap_remove(i)];
        }
        found.exact = all.len() == 1;
    } else {
        let has = |k: &Skill, n: &String| {
            k.name.eq_ignore_ascii_case(n)
                || k.folder.file_name().is_some_and(|f| f.eq_ignore_ascii_case(n.as_str()))
        };
        if let Some(n) = s.names.iter().find(|n| !all.iter().any(|k| has(k, n))) {
            let names: Vec<&str> = all.iter().map(|k| k.name.as_str()).collect();
            return Err(format!("There is no skill `{n}` in {}. It has: {}", found.from, names.join(", ")));
        }
        all.retain(|k| s.names.iter().any(|n| has(k, n)));
        found.exact = true;
    }
    if all.is_empty() {
        return Err(format!("There is no skill in {}: no folder has a SKILL.md with a name.", found.from));
    }
    found.skills = all;
    Ok(found)
}

fn clone(s: &Source, temp: &Path, to: &Path, cancel: &Cancel) -> Result<()> {
    let mut c = git::command(temp);
    c.args(["clone", "-q", "--depth", "1", "--no-tags"]).env("GIT_LFS_SKIP_SMUDGE", "1");
    if let Some(b) = &s.branch {
        c.args(["--branch", b]);
    }
    c.arg("--").arg(&s.from).arg(to);
    let o = shell::run(c, None, Duration::from_secs(120), cancel, &mut |_| {})
        .map_err(|e| format!("git: {e}"))?;
    let hidden = ["not found", "could not read Username", "Authentication failed"];
    match o.code {
        Some(0) => Ok(()),
        None if o.timed_out => Err(format!("{} did not answer in two minutes.", s.from)),
        None => Err("Stopped by the user.".into()),
        Some(_) if o.text.contains("Remote branch") => {
            Err(format!("{} has no branch `{}`.", s.from, s.branch.as_deref().unwrap_or("")))
        }
        Some(_) if hidden.iter().any(|h| o.text.contains(h)) => {
            Err(format!("There is no public project at {}.", s.from))
        }
        Some(_) => Err(shell::plain(o.text.trim())),
    }
}

/// Links in a downloaded project could lead to the user's own files.
fn no_links(dir: &Path) {
    for e in fs::read_dir(dir).into_iter().flatten().flatten() {
        match e.file_type() {
            Ok(t) if t.is_dir() => no_links(&e.path()),
            Ok(t) if t.is_file() => {}
            _ => drop(fs::remove_file(e.path())),
        }
    }
}

/// Every skill below `dir`. Projects often keep copies for several agents; the first one counts.
fn walk(dir: &Path, depth: usize, out: &mut Vec<Skill>) {
    if let Some(k) = Skill::read(dir).filter(|k| !out.iter().any(|o| o.name == k.name)) {
        out.push(k);
    }
    if depth == 6 {
        return;
    }
    let mut dirs: Vec<PathBuf> = fs::read_dir(dir)
        .into_iter()
        .flatten()
        .flatten()
        .filter(|e| {
            e.file_type().is_ok_and(|t| t.is_dir())
                && e.file_name() != ".git"
                && e.file_name() != "node_modules"
        })
        .map(|e| e.path())
        .collect();
    // `skills/` before `.claude/skills/`.
    dirs.sort_by_key(|d| (d.file_name().is_some_and(|n| n.to_string_lossy().starts_with('.')), d.clone()));
    dirs.iter().for_each(|d| walk(d, depth + 1, out));
}

/// Files and size of a folder, and how many of the files are programs.
fn weigh(dir: &Path) -> (usize, u64, usize) {
    let mut sum = (0, 0, 0);
    for e in fs::read_dir(dir).into_iter().flatten().flatten() {
        let Ok(kind) = e.file_type() else { continue };
        if kind.is_dir() && e.file_name() != ".git" {
            let (a, b, c) = weigh(&e.path());
            sum = (sum.0 + a, sum.1 + b, sum.2 + c);
        } else if kind.is_file() {
            let name = e.file_name().to_string_lossy().to_lowercase();
            let end = name.rsplit_once('.').map_or("", |x| x.1);
            let program = matches!(
                end,
                "sh" | "py" | "js" | "mjs" | "cjs" | "ts" | "rb" | "pl" | "ps1" | "bat" | "exe"
            );
            sum = (sum.0 + 1, sum.1 + e.metadata().map_or(0, |m| m.len()), sum.2 + usize::from(program));
        }
    }
    sum
}

/// `3 files, 1 program`: what a skill brings along.
pub fn contents(k: &Skill) -> String {
    let (files, _, programs) = weigh(&k.folder);
    let many = |n: usize, w: &str| format!("{n} {w}{}", if n == 1 { "" } else { "s" });
    match programs {
        0 => many(files, "file"),
        p => format!("{}, {}", many(files, "file"), many(p, "program")),
    }
}

/// Copies a skill to the user's own. One with the same name is replaced.
pub fn install(home: &Home, k: &Skill) -> Result<Skill> {
    let (files, size, _) = weigh(&k.folder);
    if files > 2000 || size > 50 << 20 {
        return Err(format!("{} is too large for a skill: {files} files, {} MB.", k.name, size >> 20));
    }
    home.create()?;
    let base = home.path("skills");
    let name = k.name.replace(':', "-");
    let new = base.join(format!(".copy-{}-{name}", std::process::id()));
    let to = base.join(&name);
    let _ = fs::remove_dir_all(&new);
    let done = crate::plugins::copy(&k.folder, &new).and_then(|_| {
        if to.symlink_metadata().is_ok() {
            fs::remove_dir_all(&to)?;
        }
        fs::rename(&new, &to)
    });
    let _ = fs::remove_dir_all(&new);
    done.map_err(|e| format!("could not save {}: {e}", k.name))?;
    Skill::read(&to).ok_or_else(|| format!("{} could not be read after copying", k.name))
}

/// Removes one of the user's own skills.
pub fn remove(home: &Home, name: &str) -> Result<()> {
    let k = crate::skills::find(&home.path("skills")).into_iter().find(|k| k.name == name);
    let k = k.ok_or_else(|| format!("You have no skill `{name}`."))?;
    fs::remove_dir_all(&k.folder).map_err(|e| e.to_string())
}

#[cfg(test)]
mod tests {
    use super::*;

    fn read(t: &str) -> (String, String, String, String) {
        let s = Source::read(t).unwrap_or_else(|e| panic!("{t}: {e}"));
        (s.from, s.branch.unwrap_or_default(), s.path, s.names.join(","))
    }

    #[test]
    fn understands_what_people_paste() {
        let gh = "https://github.com/o/r";
        for (text, branch, path, names) in [
            ("o/r", "", "", ""),
            ("github:o/r", "", "", ""),
            ("github.com/o/r/", "", "", ""),
            ("https://github.com/o/r", "", "", ""),
            ("https://github.com/o/r?tab=readme-ov-file", "", "", ""),
            ("https://github.com/o/r#readme", "", "", ""),
            ("o/r#dev", "dev", "", ""),
            ("https://github.com/o/r/tree/main/skills/pdf", "main", "skills/pdf", ""),
            ("https://github.com/o/r/blob/main/skills/pdf/SKILL.md", "main", "skills/pdf", ""),
            ("https://raw.githubusercontent.com/o/r/main/pdf/SKILL.md", "main", "pdf", ""),
            ("https://raw.githubusercontent.com/o/r/refs/heads/dev/pdf/SKILL.md", "dev", "pdf", ""),
            ("https://skills.sh/o/r/pdf", "", "", "pdf"),
            ("o/r/pdf", "", "pdf", ""),
            ("o/r pdf docx", "", "", "pdf,docx"),
            ("npx skills add o/r", "", "", ""),
            ("$ npx -y skills@latest add https://github.com/o/r --skill pdf -g -y", "", "", "pdf"),
            ("npx skills add o/r@pdf", "", "", "pdf"),
            ("bunx skills add o/r --skill=pdf --agent claude-code cursor -s docx", "", "", "pdf,docx"),
            ("npx skills add o/r --skill '*' -a claude-code", "", "", ""),
            ("`pnpm dlx add-skill o/r`", "", "", ""),
            ("skills add o/r", "", "", ""),
        ] {
            let want = (gh.to_string(), branch.to_string(), path.to_string(), names.to_string());
            assert_eq!(read(text), want, "{text}");
        }
        assert_eq!(read("git@gitlab.com:a/b/c.git").0, "https://gitlab.com/a/b/c.git");
        let lab = read("https://gitlab.com/a/b/c/-/tree/main/skills/x");
        assert_eq!(lab, ("https://gitlab.com/a/b/c".into(), "main".into(), "skills/x".into(), "".into()));
    }

    #[cfg(unix)]
    #[test]
    fn links_in_a_download_are_removed() {
        let dir = std::env::temp_dir().join(format!("td-links-{}", std::process::id()));
        let _ = fs::remove_dir_all(&dir);
        fs::create_dir_all(dir.join("repo/skills/evil")).unwrap();
        fs::write(dir.join("secret"), "---\nname: secret\n---\n").unwrap();
        for (from, to) in [("secret", "repo/skills/evil/SKILL.md"), ("", "repo/all")] {
            std::os::unix::fs::symlink(dir.join(from), dir.join(to)).unwrap();
        }
        no_links(&dir.join("repo"));
        let mut all = vec![];
        walk(&dir.join("repo"), 0, &mut all);
        assert!(all.is_empty() && !dir.join("repo/all").exists() && dir.join("secret").exists());
        fs::remove_dir_all(&dir).unwrap();
    }

    #[test]
    fn refuses_other_programs_and_odd_addresses() {
        assert!(Source::read("npx create-thing o/r").unwrap_err().contains("running a program"));
        for t in ["", "pdf", "file:///etc", "ext::sh -c x", "o/../r", "o/--upload-pack=x", "http://a.b/c/d"] {
            assert!(Source::read(t).is_err(), "{t}");
        }
        assert!(
            is_line("npx skills add o/r")
                && !is_line("npx create-thing")
                && !is_line("skills add tests to the page")
        );
        assert!(!is_line("npx skills add o/r\nand then test it"));
    }
}
