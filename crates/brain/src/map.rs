use crate::Refresh;
use crate::symbols::{self, Definition};
use ignore::WalkBuilder;
use serde::{Deserialize, Serialize};
use std::collections::{BTreeMap, HashMap};
use std::fs;
use std::io;
use std::path::Path;
use std::time::UNIX_EPOCH;

const VERSION: u32 = 1;
const MAX_FILES: usize = 40_000;
const MAX_FILE_BYTES: u64 = 512 * 1024;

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
}

#[derive(Default, Serialize, Deserialize)]
pub struct Map {
    version: u32,
    files: BTreeMap<String, FileInfo>,
}

/// FNV-1a: the same on every run, unlike the standard library's hasher.
pub(crate) fn hash64(s: &str) -> u64 {
    s.bytes().fold(0xcbf29ce484222325, |h, b| (h ^ b as u64).wrapping_mul(0x100000001b3))
}

fn word_hash(s: &str) -> u32 {
    let h = hash64(s);
    (h ^ (h >> 32)) as u32
}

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

/// Files whose contents must never enter the brain or a prompt.
fn private(path: &str) -> bool {
    let name = path.rsplit('/').next().unwrap_or(path).to_lowercase();
    name.starts_with(".env")
        || name.contains("credential")
        || name.contains("secret")
        || name.starts_with("id_rsa")
        || [".pem", ".key", ".p12", ".pfx", ".keystore"].iter().any(|e| name.ends_with(e))
}

type Words = HashMap<String, Vec<u32>>;

impl Map {
    pub(crate) fn load(dir: &Path) -> Map {
        fs::read(dir.join("map.json"))
            .ok()
            .and_then(|b| serde_json::from_slice::<Map>(&b).ok())
            .filter(|m| m.version == VERSION)
            .unwrap_or(Map { version: VERSION, files: BTreeMap::new() })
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

    fn load_words(&self, dir: &Path) -> Words {
        let Ok(bytes) = fs::read(dir.join("words.bin")) else { return Words::new() };
        let mut nums = bytes.as_chunks::<4>().0.iter().map(|c| u32::from_le_bytes(*c));
        let mut out = Words::new();
        // Same order as `files`; the first number proves both files belong together.
        if nums.next() != Some(self.files.len() as u32) {
            return out;
        }
        for path in self.files.keys() {
            let Some(n) = nums.next() else { return Words::new() };
            out.insert(path.clone(), nums.by_ref().take(n as usize).collect());
        }
        out
    }

    fn save(&self, dir: &Path, words: &Words) -> io::Result<()> {
        let mut bin = (self.files.len() as u32).to_le_bytes().to_vec();
        for path in self.files.keys() {
            let list = words.get(path).map_or(&[][..], Vec::as_slice);
            bin.extend_from_slice(&(list.len() as u32).to_le_bytes());
            list.iter().for_each(|w| bin.extend_from_slice(&w.to_le_bytes()));
        }
        for (name, bytes) in [("words.bin", bin), ("map.json", serde_json::to_vec(self)?)] {
            // Written beside and renamed, so a crash never leaves half a file.
            let tmp = dir.join(format!("{name}.{}.tmp", std::process::id()));
            fs::write(&tmp, bytes)?;
            fs::rename(&tmp, dir.join(name))?;
        }
        Ok(())
    }

    pub(crate) fn refresh(&mut self, root: &Path, dir: &Path) -> io::Result<Refresh> {
        let mut found: BTreeMap<String, (u64, u64)> = BTreeMap::new();
        for entry in WalkBuilder::new(root).require_git(false).build().flatten() {
            if !entry.file_type().is_some_and(|t| t.is_file()) {
                continue;
            }
            let Ok(rel) = entry.path().strip_prefix(root) else { continue };
            let rel = rel.to_string_lossy().replace('\\', "/");
            let Ok(meta) = entry.metadata() else { continue };
            if private(&rel) {
                continue;
            }
            let time = meta.modified().ok().and_then(|t| t.duration_since(UNIX_EPOCH).ok());
            found.insert(rel, (time.map_or(0, |t| t.as_nanos() as u64), meta.len()));
            if found.len() >= MAX_FILES {
                break;
            }
        }
        let stale: Vec<&String> = found
            .iter()
            .filter(|(p, (m, s))| self.files.get(*p).is_none_or(|f| f.modified != *m || f.size != *s))
            .map(|(p, _)| p)
            .collect();
        let gone = self.files.keys().any(|p| !found.contains_key(p));
        let done = Refresh { files: found.len(), updated: stale.len() };
        if stale.is_empty() && !gone && dir.join("words.bin").exists() {
            return Ok(done);
        }
        let mut words = self.load_words(dir);
        // Words that went missing would silently hide files from `find`.
        let stale: Vec<&String> =
            if words.len() == self.files.len() { stale } else { found.keys().collect() };

        let cores = std::thread::available_parallelism().map_or(4, |n| n.get()).min(8);
        let parsed: Vec<_> = std::thread::scope(|s| {
            let jobs: Vec<_> = stale
                .chunks(stale.len().div_ceil(cores).max(1))
                .map(|chunk| {
                    s.spawn(move || {
                        chunk
                            .iter()
                            .map(|p| {
                                let path = root.join(p);
                                let small = fs::metadata(&path).is_ok_and(|m| m.len() <= MAX_FILE_BYTES);
                                let text = small.then(|| fs::read(&path).ok()).flatten();
                                let text = text.filter(|b| !b[..b.len().min(1024)].contains(&0));
                                let text = text
                                    .map(|b| String::from_utf8_lossy(&b).into_owned())
                                    .unwrap_or_default();
                                ((*p).clone(), symbols::definitions(&path, &text), words_of(p, &text))
                            })
                            .collect::<Vec<_>>()
                    })
                })
                .collect();
            jobs.into_iter().flat_map(|j| j.join().unwrap_or_default()).collect()
        });
        for (path, defs, w) in parsed {
            let (modified, size) = found[&path];
            words.insert(path.clone(), w);
            self.files.insert(path, FileInfo { modified, size, used: 0, defs });
        }
        self.files.retain(|p, _| found.contains_key(p));
        words.retain(|p, _| found.contains_key(p));
        self.rank(&words);
        self.save(dir, &words)?;
        Ok(done)
    }

    fn rank(&mut self, words: &Words) {
        let mut count: HashMap<u32, u32> = HashMap::new();
        for f in self.files.values() {
            for d in f.defs.iter().filter(|d| d.name.len() >= 4) {
                count.insert(word_hash(&d.name), 0);
            }
        }
        for w in words.values().flatten() {
            if let Some(n) = count.get_mut(w) {
                *n += 1;
            }
        }
        for f in self.files.values_mut() {
            let mut names: Vec<u32> = f.defs.iter().map(|d| word_hash(&d.name)).collect();
            names.sort_unstable();
            names.dedup();
            // A name used almost everywhere (`new`, `main`) says little, so each one counts up to 20.
            f.used = names.iter().filter_map(|h| count.get(h)).map(|n| n.saturating_sub(1).min(20)).sum();
        }
    }

    pub(crate) fn tests_for(&self, dir: &Path, path: &str) -> Vec<String> {
        let Some(file) = self.files.get(path).filter(|_| !is_test(path)) else { return vec![] };
        let tests: Vec<&String> = self.files.keys().filter(|p| is_test(p)).collect();
        if tests.is_empty() || file.defs.is_empty() {
            return vec![];
        }
        let words = self.load_words(dir);
        // A name that many files define (`new`, `main`, `Config`) does not point to one of them.
        let own: Vec<u32> = file
            .defs
            .iter()
            .filter(|d| d.name.len() >= 4)
            .filter(|d| {
                let has = |f: &&FileInfo| f.defs.iter().any(|x| x.name == d.name);
                self.files.values().filter(has).take(2).count() == 1
            })
            .map(|d| word_hash(&d.name))
            .collect();
        let stem = |p: &str| {
            let name = p.rsplit('/').next().unwrap_or(p).split('.').next().unwrap_or("").to_lowercase();
            ["test_", "_test", "_spec", "tests", "test"].iter().fold(name, |n, x| n.replace(x, ""))
        };
        let mine = stem(path);
        let mut v: Vec<(usize, &String)> = tests
            .into_iter()
            .filter_map(|t| {
                let w = words.get(t)?;
                let hits = own.iter().filter(|h| w.binary_search(h).is_ok()).count();
                let named = !mine.is_empty() && stem(t) == mine;
                (hits > 0 || named).then_some((hits + if named { 1000 } else { 0 }, t))
            })
            .collect();
        v.sort_by(|a, b| b.0.cmp(&a.0).then(a.1.cmp(b.1)));
        v.into_iter().take(5).map(|x| x.1.clone()).collect()
    }

    pub(crate) fn find(&self, root: &Path, dir: &Path, name: &str) -> String {
        let name = name.rsplit(['.', ':']).next().unwrap_or(name).trim_end_matches("()").trim();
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
        let words = self.load_words(dir);
        let hash = word_hash(name);
        let short = name.len() < 3;
        let mut defined = vec![];
        let mut used = vec![];
        for (path, f) in &self.files {
            let known = f.defs.iter().any(|d| d.name == name);
            if !(known || short || words.get(path).is_some_and(|w| w.binary_search(&hash).is_ok())) {
                continue;
            }
            // Read the file as it is now, so an answer is never stale.
            let Ok(text) = fs::read_to_string(root.join(path)) else { continue };
            let defs = symbols::definitions(Path::new(path), &text);
            for (n, line) in text.lines().enumerate().filter(|(_, l)| mentions(l)) {
                let shown: String = line.trim().chars().take(160).collect();
                let entry = format!("{path}:{}: {shown}", n + 1);
                if defs.iter().any(|d| d.line as usize == n + 1 && d.name == name) {
                    defined.push(entry);
                } else {
                    used.push(entry);
                }
            }
        }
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
            return match near.is_empty() {
                true => format!("`{name}` was not found."),
                false => format!("`{name}` was not found. Similar names:\n{}", near.join("\n")),
            };
        }
        let list = |title: &str, v: &[String], max: usize| match v.len() {
            0 => String::new(),
            n if n > max => format!("{title} ({n}, first {max}):\n{}\n", v[..max].join("\n")),
            _ => format!("{title}:\n{}\n", v.join("\n")),
        };
        list("Defined", &defined, 20) + &list("Used", &used, 60)
    }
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

fn words_of(path: &str, text: &str) -> Vec<u32> {
    if path.ends_with(".lock") || path.ends_with("lock.json") { vec![] } else { words(text) }
}
