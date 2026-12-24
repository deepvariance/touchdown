//! `.brain`: what the agent knows about a project, kept on the user's computer.
//!
//! - `map.json` and `words.bin`: files, definitions and which files mention them. Rebuilt from the code.
//! - `notes.md`: decisions, habits and lessons, in plain text the user can edit.
//! - `sessions/`: past conversations (written by `core`).
//!
//! The real code always wins: the map is refreshed before use, and answers quote live lines.

mod detect;
mod map;
mod symbols;

pub use detect::{build_command, check_command, has_jvm_tests};
pub use map::{FileInfo, Map};
pub use symbols::{Definition, language};

use std::fs;
use std::io;
use std::path::{Path, PathBuf};

const NOTES_HEADER: &str =
    "# Project notes\n\nThe agent reads these at the start of a session. Edit or delete anything.\n\n";

pub struct Brain {
    root: PathBuf,
    dir: PathBuf,
    map: Map,
    /// Set when a `.brain` that this computer did not make was found and ignored.
    pub ignored_foreign: bool,
}

#[derive(Debug, Default, Clone, Copy, PartialEq)]
pub struct Refresh {
    pub files: usize,
    pub updated: usize,
}

impl Brain {
    /// Opens or creates the brain for `root`. `home` holds one random mark per project; a `.brain`
    /// without the matching mark came from somewhere else and is never read.
    pub fn open(root: &Path, home: &Path) -> io::Result<Brain> {
        let root = root.canonicalize()?;
        let private = private_dir(&root, home);
        let local = root.join(".brain");
        let mark = fs::read_to_string(private.join("mark")).ok();
        let is_link = fs::symlink_metadata(&local).is_ok_and(|m| m.file_type().is_symlink());
        let ours = !is_link && mark.is_some() && fs::read_to_string(local.join("mark")).ok() == mark;
        let foreign = !ours && (is_link || local.exists());
        let dir = if foreign { private.join("brain") } else { local };
        if !ours {
            fs::create_dir_all(&dir)?;
            fs::create_dir_all(&private)?;
            if !foreign {
                let new = random_mark();
                fs::write(private.join("mark"), &new)?;
                fs::write(dir.join("mark"), &new)?;
            }
            // Keeps the whole folder out of git, whatever the project's own rules say.
            fs::write(dir.join(".gitignore"), "*\n")?;
        }
        if !dir.join("notes.md").exists() {
            fs::write(dir.join("notes.md"), NOTES_HEADER)?;
        }
        let map = Map::load(&dir);
        Ok(Brain { root, dir, map, ignored_foreign: foreign })
    }

    /// Drops the record of a temporary project. Its folder is left alone.
    pub fn forget(root: &Path, home: &Path) {
        let _ = fs::remove_dir_all(private_dir(root, home));
    }

    pub fn dir(&self) -> &Path {
        &self.dir
    }

    pub fn map(&self) -> &Map {
        &self.map
    }

    /// Re-reads only files that changed since last time.
    pub fn refresh(&mut self) -> io::Result<Refresh> {
        self.map.refresh(&self.root, &self.dir, map::MAX_FILES)
    }

    /// Reads one file again after an edit, so `tests_for` knows about it. `path` is relative to the root.
    /// Much cheaper than a refresh; nothing is written until the next one.
    pub fn touch(&mut self, path: &str) {
        self.map.touch(&self.root, path)
    }

    /// Where `name` is defined and used, checked against the files as they are now.
    pub fn find(&self, name: &str) -> String {
        self.map.find(&self.root, name)
    }

    /// Test files that use something this file defines, closest first. At most five. A Rust file with
    /// tests inside comes first itself. Right as of the last `refresh` or `touch`.
    pub fn tests_for(&self, path: &str) -> Vec<String> {
        self.map.tests_for(&self.root, path)
    }

    pub fn notes(&self) -> Vec<String> {
        let text = fs::read_to_string(self.dir.join("notes.md")).unwrap_or_default();
        text.lines().filter_map(|l| l.strip_prefix("- ")).map(|l| l.trim().to_string()).collect()
    }

    /// Adds one note with today's date, unless it already has one. Returns false if the note is there.
    pub fn remember(&self, note: &str) -> io::Result<bool> {
        let note = note.split_whitespace().collect::<Vec<_>>().join(" ");
        let fact = undated(&note);
        let same =
            |a: &str| undated(a).trim_end_matches('.').eq_ignore_ascii_case(fact.trim_end_matches('.'));
        if note.is_empty() || self.notes().iter().any(|n| same(n)) {
            return Ok(false);
        }
        let path = self.dir.join("notes.md");
        let mut text = fs::read_to_string(&path).unwrap_or_else(|_| NOTES_HEADER.into());
        if !text.ends_with('\n') {
            text.push('\n');
        }
        let date = if fact.len() == note.len() { format!(" ({})", today()) } else { String::new() };
        text += &format!("- {note}{date}\n");
        fs::write(path, text)?;
        Ok(true)
    }

    /// The short summary given to models. Stable for the same project state, so it can be cached.
    pub fn brief(&self, max_chars: usize) -> String {
        let mut out = String::new();
        let langs = self.map.languages();
        if !langs.is_empty() {
            let list: Vec<_> = langs.iter().take(4).map(|(l, n)| format!("{l} ({n} files)")).collect();
            out += &format!("Languages: {}\n", list.join(", "));
        }
        let notes = self.notes();
        if !notes.is_empty() {
            out += "Notes from earlier sessions (may be out of date; the code is right if they differ):\n";
            let mut kept = vec![];
            let mut room = max_chars / 3;
            for n in notes.iter().rev() {
                if n.len() + 3 > room {
                    break;
                }
                room -= n.len() + 3;
                kept.push(format!("- {n}\n"));
            }
            if kept.len() < notes.len() {
                out += &format!("(older notes left out: {})\n", notes.len() - kept.len());
            }
            out.extend(kept.into_iter().rev());
        }
        out += "Files, most used first, with what they define:\n";
        for (path, f) in self.map.ranked() {
            let mut line = path.to_string();
            let mut sep = ": ";
            for d in f.defs.iter().take(12) {
                if line.len() + d.name.len() > 180 {
                    line += ", …";
                    break;
                }
                line += sep;
                line += &d.name;
                sep = ", ";
            }
            if out.len() + line.len() + 1 > max_chars {
                out += &format!(
                    "({} files in total; use find_symbol, search or list_files for the rest)\n",
                    self.map.len()
                );
                break;
            }
            out += &line;
            out.push('\n');
        }
        out
    }
}

fn private_dir(root: &Path, home: &Path) -> PathBuf {
    home.join("brains").join(format!("{:016x}", map::hash64(&root.to_string_lossy())))
}

/// The note without ` (2026-12-24)` at its end.
fn undated(note: &str) -> &str {
    let date = |d: &str| {
        d.len() == 10
            && d.bytes()
                .enumerate()
                .all(|(i, b)| if i == 4 || i == 7 { b == b'-' } else { b.is_ascii_digit() })
    };
    match note.strip_suffix(')').and_then(|n| n.rsplit_once(" (")) {
        Some((fact, d)) if date(d) => fact.trim_end(),
        _ => note,
    }
}

fn today() -> String {
    let now = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH);
    date(now.map_or(0, |d| d.as_secs() / 86400))
}

/// The date so many days after 1 January 1970. Years are counted from March, so that the leap day
/// comes last; 400 years always have 146097 days.
fn date(days: u64) -> String {
    let days = days + 719468;
    let (era, day) = (days / 146097, days % 146097);
    let year = (day - day / 1460 + day / 36524 - day / 146096) / 365;
    let day = day - (365 * year + year / 4 - year / 100);
    let m = (5 * day + 2) / 153;
    let (month, day) = (if m < 10 { m + 3 } else { m - 9 }, day - (153 * m + 2) / 5 + 1);
    format!("{:04}-{month:02}-{day:02}", era * 400 + year + (month <= 2) as u64)
}

fn random_mark() -> String {
    use std::hash::{BuildHasher, Hasher, RandomState};
    let part = || RandomState::new().build_hasher().finish();
    format!("{:016x}{:016x}", part(), part())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn dates() {
        for (days, want) in
            [(0, "1970-01-01"), (11016, "2000-02-29"), (11017, "2000-03-01"), (20818, "2026-12-31")]
        {
            assert_eq!(date(days), want);
        }
        assert_eq!(undated("Use tabs. (2026-12-24)"), "Use tabs.");
        for n in ["Use tabs (not spaces)", "Use tabs (2026/12/24)", "(2026-12-24)"] {
            assert_eq!(undated(n), n);
        }
    }
}
