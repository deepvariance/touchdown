use crate::Refresh;
use crate::symbols::{self, Definition};
use ignore::WalkBuilder;
use serde::{Deserialize, Serialize};
use std::collections::{BTreeMap, HashMap};
use std::fs;
use std::io::{self, Read};
use std::path::{Path, PathBuf};
use std::time::UNIX_EPOCH;

const VERSION: u32 = 2;
pub(crate) const MAX_FILES: usize = 40_000;
const MAX_CODE_BYTES: u64 = 4 * 1024 * 1024;
/// For data and logs, which are long more often than they are useful.
const MAX_OTHER_BYTES: u64 = 512 * 1024;
/// Only generated files define more. `find` still sees the rest: it takes definitions from the file itself.
const MAX_DEFS: usize = 2000;

#[derive(Clone, Debug, Default, Serialize, Deserialize)]
pub struct FileInfo {
    #[serde(rename = "m")]
    modified: u64,
    #[serde(rename = "s")]
    size: u64,
    /// How often other files mention what this file defines.
    #[serde(rename = "u")]
    pub used: u32,
    #[serde(rename = "d", default, skip_serializing_if = "Vec::is_empty")]
    pub defs: Vec<Definition>,
    /// Text that was too long to read.
    #[serde(rename = "x", default, skip_serializing_if = "std::ops::Not::not")]
    too_long: bool,
    /// Hashes of the words in it, sorted. Kept in `words.bin`.
    #[serde(skip)]
    words: Vec<u32>,
}

#[derive(Default, Serialize, Deserialize)]
pub struct Map {
    version: u32,
    files: BTreeMap<String, FileInfo>,
    /// How many files were left out because their name says they hold secrets.
    secret: usize,
    /// Set when the project has more files than the map takes.
    cut: bool,
    /// Set when the saved map is behind this one.
    #[serde(skip)]
    changed: bool,
}

/// FNV-1a: the same on every run, unlike the standard library's hasher.
pub(crate) fn hash64(s: &str) -> u64 {
    s.bytes().fold(0xcbf29ce484222325, |h, b| (h ^ b as u64).wrapping_mul(0x100000001b3))
}

fn word_hash(s: &str) -> u32 {
    let h = hash64(s);
    (h ^ (h >> 32)) as u32
}

/// The words of a text that are worth remembering.
fn words(text: &str) -> Vec<u32> {
    let mut v: Vec<u32> = text
        .split(|c: char| !(c.is_alphanumeric() || c == '_'))
        .filter(|w| w.len() >= 3 && w.len() <= 80 && !w.starts_with(|c: char| c.is_ascii_digit()))
        .map(word_hash)
        .collect();
    v.sort_unstable();
    v.dedup();
    v
}

/// The word other files use for a definition, if it is long enough to mean something.
fn word_of(d: &Definition) -> Option<u32> {
    let word = symbols::short(&d.name).trim_end_matches(['?', '!']);
    (word.len() >= 4).then(|| word_hash(word))
}

/// Files whose contents must never enter the brain or a prompt. Code about secrets is not secret.
fn private(path: &str) -> bool {
    let name = path.rsplit('/').next().unwrap_or(path).to_lowercase();
    let code = symbols::language(Path::new(&name)).is_some_and(|l| !matches!(l, "Markdown" | "Shell"));
    let keys = [".env", ".pem", ".key", ".p12", ".pfx", ".jks", ".keystore"];
    name.starts_with(".env")
        || keys.iter().any(|e| name.ends_with(e))
        || !code
            && (["credential", "secret"].iter().any(|w| name.contains(w))
                || ["id_rsa", "id_ed25519", "id_ecdsa", "id_dsa"].iter().any(|w| name.starts_with(w)))
}

fn walk(root: &Path) -> WalkBuilder {
    let mut w = WalkBuilder::new(root);
    w.require_git(false);
    w
}

/// When the file was changed, and its size.
fn stamp(meta: &fs::Metadata) -> (u64, u64) {
    let time = meta.modified().ok().and_then(|t| t.duration_since(UNIX_EPOCH).ok());
    (time.map_or(0, |t| t.as_nanos() as u64), meta.len())
}

/// The text of a file, empty if it is not text, and whether it was too long to read.
fn read_text(path: &Path) -> io::Result<(String, bool)> {
    let mut file = fs::File::open(path)?;
    let max = if symbols::language(path).is_some() { MAX_CODE_BYTES } else { MAX_OTHER_BYTES };
    let long = file.metadata()?.len() > max;
    let mut bytes = vec![];
    if long {
        file.take(1024).read_to_end(&mut bytes)?;
    } else {
        file.read_to_end(&mut bytes)?;
    }
    let text = !bytes[..bytes.len().min(1024)].contains(&0);
    let keep = text && !long;
    Ok((if keep { String::from_utf8_lossy(&bytes).into_owned() } else { String::new() }, text && long))
}

fn read_file(root: &Path, path: &str, (modified, size): (u64, u64)) -> FileInfo {
    let full = root.join(path);
    let (text, too_long) = read_text(&full).unwrap_or_default();
    let mut defs = symbols::definitions(&full, &text);
    defs.truncate(MAX_DEFS);
    let lock = path.ends_with(".lock") || path.ends_with("lock.json");
    let words = if lock { vec![] } else { words(&text) };
    FileInfo { modified, size, used: 0, defs, too_long, words }
}

impl Map {
    pub(crate) fn load(dir: &Path) -> Map {
        fs::read(dir.join("map.json"))
            .ok()
            .and_then(|b| serde_json::from_slice::<Map>(&b).ok())
            .filter(|m| m.version == VERSION)
            .and_then(|m| m.with_words(dir))
            .unwrap_or(Map { version: VERSION, ..Map::default() })
    }

    /// Adds the words. None if they are missing or belong to another map: files without words would
    /// silently be hidden from `find`.
    fn with_words(mut self, dir: &Path) -> Option<Map> {
        let bytes = fs::read(dir.join("words.bin")).ok()?;
        let mut nums = bytes.as_chunks::<4>().0.iter().map(|c| u32::from_le_bytes(*c));
        // Same order as `files`; the first number proves both files belong together.
        if nums.next()? as usize != self.files.len() {
            return None;
        }
        for f in self.files.values_mut() {
            let n = nums.next()? as usize;
            f.words = nums.by_ref().take(n).collect();
            if f.words.len() != n {
                return None;
            }
        }
        Some(self)
    }

    pub fn len(&self) -> usize {
        self.files.len()
    }

    pub fn is_empty(&self) -> bool {
        self.files.is_empty()
    }

    pub fn paths(&self) -> impl Iterator<Item = &str> {
        self.files.keys().map(String::as_str)
    }

    /// When the newest file was changed, in seconds since 1970.
    pub fn newest(&self) -> u64 {
        self.files.values().map(|f| f.modified).max().unwrap_or(0) / 1_000_000_000
    }

    pub fn has_code(&self) -> bool {
        !self.languages().is_empty()
    }

    pub(crate) fn languages(&self) -> Vec<(&'static str, usize)> {
        let mut n: HashMap<&'static str, usize> = HashMap::new();
        for p in self.files.keys() {
            if let Some(l) = symbols::language(Path::new(p)).filter(|l| *l != "Markdown") {
                *n.entry(l).or_default() += 1;
            }
        }
        let mut v: Vec<_> = n.into_iter().collect();
        v.sort_by(|a, b| b.1.cmp(&a.1).then(a.0.cmp(b.0)));
        v
    }

    /// Files with definitions, most used first.
    pub(crate) fn ranked(&self) -> Vec<(&str, &FileInfo)> {
        let mut v: Vec<_> = self.files.iter().map(|(p, f)| (p.as_str(), f)).collect();
        let weight = |p: &str, f: &FileInfo| {
            let test = p.contains("test") || p.contains("spec");
            let doc = p.ends_with(".md");
            f.used as i64 * if test || doc { 0 } else { 1 } - doc as i64
        };
        v.sort_by(|a, b| weight(b.0, b.1).cmp(&weight(a.0, a.1)).then(a.0.cmp(b.0)));
        v
    }

    fn save(&self, dir: &Path) -> io::Result<()> {
        let mut bin = (self.files.len() as u32).to_le_bytes().to_vec();
        for f in self.files.values() {
            bin.extend_from_slice(&(f.words.len() as u32).to_le_bytes());
            f.words.iter().for_each(|w| bin.extend_from_slice(&w.to_le_bytes()));
        }
        for (name, bytes) in [("words.bin", bin), ("map.json", serde_json::to_vec(self)?)] {
            // Written beside and renamed, so a crash never leaves half a file.
            let tmp = dir.join(format!("{name}.{}.tmp", std::process::id()));
            fs::write(&tmp, bytes)?;
            fs::rename(&tmp, dir.join(name))?;
        }
        Ok(())
    }

    pub(crate) fn refresh(&mut self, root: &Path, dir: &Path, max_files: usize) -> io::Result<Refresh> {
        let mut found: BTreeMap<String, (u64, u64)> = BTreeMap::new();
        let (mut secret, mut cut) = (0, false);
        for entry in walk(root).build().flatten() {
            if !entry.file_type().is_some_and(|t| t.is_file()) {
                continue;
            }
            let Ok(rel) = entry.path().strip_prefix(root) else { continue };
            let rel = rel.to_string_lossy().replace('\\', "/");
            let Ok(meta) = entry.metadata() else { continue };
            if private(&rel) {
                secret += 1;
                continue;
            }
            if found.len() >= max_files {
                cut = true;
                break;
            }
            found.insert(rel, stamp(&meta));
        }
        let stale: Vec<&String> = found
            .iter()
            .filter(|(p, s)| self.files.get(*p).is_none_or(|f| (f.modified, f.size) != **s))
            .map(|(p, _)| p)
            .collect();
        let gone = self.files.keys().any(|p| !found.contains_key(p));
        let done = Refresh { files: found.len(), updated: stale.len() };
        self.changed |= !stale.is_empty() || gone || (secret, cut) != (self.secret, self.cut);
        if !self.changed && dir.join("words.bin").exists() {
            return Ok(done);
        }
        (self.secret, self.cut) = (secret, cut);

        let cores = std::thread::available_parallelism().map_or(4, |n| n.get()).min(8);
        let found = &found;
        let read: Vec<_> = std::thread::scope(|s| {
            let jobs: Vec<_> = stale
                .chunks(stale.len().div_ceil(cores).max(1))
                .map(|chunk| {
                    s.spawn(move || {
                        chunk
                            .iter()
                            .map(|p| ((*p).clone(), read_file(root, p, found[*p])))
                            .collect::<Vec<_>>()
                    })
                })
                .collect();
            jobs.into_iter().flat_map(|j| j.join().unwrap_or_default()).collect()
        });
        self.files.extend(read);
        self.files.retain(|p, _| found.contains_key(p));
        self.rank();
        self.save(dir)?;
        self.changed = false;
        Ok(done)
    }

    /// Reads one file again, in memory only. The next refresh ranks and saves.
    pub(crate) fn touch(&mut self, root: &Path, path: &str) {
        let full: PathBuf = root.join(path).components().collect();
        let Ok(rel) = full.strip_prefix(root) else { return };
        let rel = rel.to_string_lossy().replace('\\', "/");
        let old = self.files.get(&rel).map(|f| f.used);
        let meta = fs::symlink_metadata(&full).ok().filter(|m| m.is_file());
        match meta.filter(|_| old.is_some() || !private(&rel) && listed(root, &full)) {
            Some(meta) => {
                let file = read_file(root, &rel, stamp(&meta));
                self.files.insert(rel, FileInfo { used: old.unwrap_or(0), ..file });
            }
            None if old.is_some() => drop(self.files.remove(&rel)),
            None => return,
        }
        self.changed = true;
    }

    fn rank(&mut self) {
        let mut count: HashMap<u32, u32> = HashMap::new();
        for d in self.files.values().flat_map(|f| &f.defs) {
            count.extend(word_of(d).map(|h| (h, 0)));
        }
        for w in self.files.values().flat_map(|f| &f.words) {
            if let Some(n) = count.get_mut(w) {
                *n += 1;
            }
        }
        for f in self.files.values_mut() {
            let mut names: Vec<u32> = f.defs.iter().filter_map(word_of).collect();
            names.sort_unstable();
            names.dedup();
            // A name used almost everywhere (`new`, `main`) says little, so each one counts up to 20.
            f.used = names.iter().filter_map(|h| count.get(h)).map(|n| n.saturating_sub(1).min(20)).sum();
        }
    }

    pub(crate) fn tests_for(&self, root: &Path, path: &str) -> Vec<String> {
        let Some(file) = self.files.get(path).filter(|_| !is_test(path)) else { return vec![] };
        // Each name with the number of files that define it. A name that many files define (`new`,
        // `main`, `Config`) does not point to one of them.
        let mut own: Vec<(u32, u32)> = file.defs.iter().filter_map(word_of).map(|h| (h, 0)).collect();
        own.sort_unstable();
        own.dedup();
        for f in self.files.values() {
            let place = |h: u32| own.binary_search_by_key(&h, |o| o.0).ok();
            let mut here: Vec<usize> = f.defs.iter().filter_map(word_of).filter_map(place).collect();
            here.sort_unstable();
            here.dedup();
            here.into_iter().for_each(|i| own[i].1 += 1);
        }
        own.retain(|o| o.1 == 1);
        let stem = |p: &str| {
            let name = p.rsplit('/').next().unwrap_or(p).split('.').next().unwrap_or("").to_lowercase();
            ["test_", "_test", "_spec", "tests", "test"].iter().fold(name, |n, x| n.replace(x, ""))
        };
        let mine = stem(path);
        let mut v: Vec<(usize, &String)> = self
            .files
            .iter()
            .filter(|(p, _)| !file.defs.is_empty() && is_test(p))
            .filter_map(|(t, f)| {
                let hits = own.iter().filter(|o| f.words.binary_search(&o.0).is_ok()).count();
                let named = !mine.is_empty() && stem(t) == mine;
                (hits > 0 || named).then_some((hits + if named { 1000 } else { 0 }, t))
            })
            .collect();
        v.sort_by(|a, b| b.0.cmp(&a.0).then(a.1.cmp(b.1)));
        let inside = path.ends_with(".rs")
            && fs::read_to_string(root.join(path))
                .is_ok_and(|t| t.lines().any(|l| l.trim_start().starts_with("#[cfg(test)]")));
        let itself = inside.then(|| path.to_string());
        itself.into_iter().chain(v.into_iter().map(|x| x.1.clone())).take(5).collect()
    }

    /// One line about files that `find` did not see. `nothing` is true when there were no uses either.
    fn not_covered(&self, nothing: bool) -> String {
        // Without a known language there are no definitions to miss, only uses.
        let matters = |p: &str| nothing || symbols::language(Path::new(p)).is_some();
        let long: Vec<&str> =
            self.files.iter().filter(|(p, f)| f.too_long && matters(p)).map(|(p, _)| p.as_str()).collect();
        let mut v = vec![];
        if self.cut {
            v.push(format!("anything beyond the first {} files", self.files.len()));
        }
        if !long.is_empty() {
            let more = if long.len() > 3 { ", …" } else { "" };
            let names = long[..long.len().min(3)].join(", ");
            v.push(format!("{} too large to read ({names}{more})", count(long.len())));
        }
        if nothing && self.secret > 0 {
            v.push(format!("{} named like a store of secrets", count(self.secret)));
        }
        if v.is_empty() { String::new() } else { format!("\nThis did not cover {}.", v.join("; ")) }
    }

    pub(crate) fn find(&self, root: &Path, name: &str) -> String {
        let asked = name.trim().trim_end_matches("()");
        let name = symbols::short(asked);
        if name.is_empty() {
            return "Give a name to look for.".into();
        }
        let is_word = |c: char| c.is_alphanumeric() || c == '_';
        let mentions = |line: &str| {
            line.match_indices(name).any(|(i, _)| {
                !line[..i].chars().next_back().is_some_and(is_word)
                    && !line[i + name.len()..].chars().next().is_some_and(is_word)
            })
        };
        let same = |d: &Definition| {
            let short = symbols::short(&d.name);
            short == name || short.trim_end_matches(['?', '!']) == name
        };
        // `btn-primary` and `valid?` are remembered by the words in them. Without any, look everywhere.
        let parts = words(name);
        let mut defined = vec![];
        let mut used = vec![];
        for (path, f) in &self.files {
            if !parts.iter().all(|h| f.words.binary_search(h).is_ok()) {
                continue;
            }
            // Read the file as it is now, so an answer is never stale.
            let Ok((text, _)) = read_text(&root.join(path)) else { continue };
            let defs = symbols::definitions(Path::new(path), &text);
            for (n, line) in text.lines().enumerate().filter(|(_, l)| mentions(l)) {
                let shown: String = line.trim().chars().take(160).collect();
                let entry = format!("{path}:{}: {shown}", n + 1);
                let first = defs.partition_point(|d| d.line as usize <= n);
                let here = defs[first..].iter().take_while(|d| d.line as usize == n + 1);
                match here.filter(|d| same(d)).map(|d| d.name != asked).min() {
                    Some(other) => defined.push((other, entry)),
                    None => used.push(entry),
                }
            }
        }
        // `Foo::bar` before `Baz::bar` when the full name was asked for.
        defined.sort_by_key(|d| d.0);
        let defined: Vec<String> = defined.into_iter().map(|d| d.1).collect();
        if defined.is_empty() && used.is_empty() {
            let low = name.to_lowercase();
            let near: Vec<_> = self
                .files
                .iter()
                .flat_map(|(p, f)| f.defs.iter().map(move |d| (p, d)))
                .filter(|(_, d)| d.name.to_lowercase().contains(&low))
                .take(10)
                .map(|(p, d)| format!("{p}:{}: {}", d.line, d.name))
                .collect();
            let similar = match near.is_empty() {
                true => String::new(),
                false => format!(" Similar names:\n{}", near.join("\n")),
            };
            return format!("`{name}` was not found.{similar}{}", self.not_covered(true));
        }
        let list = |title: &str, v: &[String], max: usize| match v.len() {
            0 => String::new(),
            n if n > max => format!("{title} ({n}, first {max}):\n{}\n", v[..max].join("\n")),
            _ => format!("{title}:\n{}\n", v.join("\n")),
        };
        let missing = if defined.is_empty() { self.not_covered(false) } else { String::new() };
        list("Defined", &defined, 20) + &list("Used", &used, 60) + missing.trim_start()
    }
}

fn count(n: usize) -> String {
    if n == 1 { "1 file".into() } else { format!("{n} files") }
}

/// Whether the usual walk, with its rules for ignored files, reaches this file.
fn listed(root: &Path, file: &Path) -> bool {
    let target = file.to_path_buf();
    walk(root).filter_entry(move |e| target.starts_with(e.path())).build().flatten().any(|e| e.path() == file)
}

/// The usual names of test files: `test_x.py`, `x_test.go`, `x.spec.ts`, `tests/x.rs`, `XTest.java`.
fn is_test(path: &str) -> bool {
    if symbols::language(Path::new(path)).is_none_or(|l| l == "Markdown") {
        return false;
    }
    let (folders, name) = path.rsplit_once('/').unwrap_or(("", path));
    let low = name.to_lowercase();
    let stem = name.split('.').next().unwrap_or("");
    folders.split('/').any(|f| matches!(f, "tests" | "test" | "__tests__" | "spec"))
        || low.starts_with("test_")
        || low.contains(".test.")
        || low.contains(".spec.")
        || ["_test", "_spec", "Test", "Tests"].iter().any(|e| stem.ends_with(e))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn says_what_was_left_out() {
        let d = std::env::temp_dir().join(format!("touchdown-map-{}", std::process::id()));
        let _ = fs::remove_dir_all(&d);
        fs::create_dir_all(d.join("p")).unwrap();
        let p = d.join("p");
        for i in 0..4 {
            fs::write(p.join(format!("f{i}.py")), format!("def func_{i}(): pass\n")).unwrap();
        }
        let mut m = Map::load(&d);
        m.refresh(&p, &d, 3).unwrap();
        assert!(m.find(&p, "nowhere").ends_with("did not cover anything beyond the first 3 files."));
        m.refresh(&p, &d, 4).unwrap();
        assert_eq!(m.find(&p, "nowhere"), "`nowhere` was not found.");
        assert_eq!(Map::load(&d).len(), 4);
        // A map of an older version, or words that do not fit, are read again and not trusted.
        let text = fs::read_to_string(d.join("map.json")).unwrap();
        fs::write(d.join("map.json"), text.replace("\"version\":2", "\"version\":1")).unwrap();
        assert!(Map::load(&d).is_empty());
        fs::write(d.join("map.json"), text).unwrap();
        let words = fs::read(d.join("words.bin")).unwrap();
        fs::write(d.join("words.bin"), &words[..words.len() - 4]).unwrap();
        assert!(Map::load(&d).is_empty());
    }

    #[test]
    fn secret_files_and_code_about_secrets() {
        for p in [
            ".env",
            "a/.env.local",
            "prod.env",
            "a.pem",
            "secrets.json",
            "a/credentials.json",
            "secrets.yaml",
            "client_secret.txt",
            "id_rsa",
            "id_ed25519",
            "secrets.sh",
            "credentials",
        ] {
            assert!(private(p), "{p}");
        }
        for p in ["secrets_manager.py", "src/credentials.ts", "SecretStore.java", "id_rsa.go", "main.rs"] {
            assert!(!private(p), "{p}");
        }
    }
}
