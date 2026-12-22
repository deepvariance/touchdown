//! What a run of the project's tests says: how many passed, and which failed.

use crate::Result;
use regex::Regex;
use serde::{Deserialize, Serialize};
use std::path::Path;
use std::sync::OnceLock;

#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Checked {
    pub ok: bool,
    /// Unknown for tools whose output we cannot read.
    pub passed: Option<u32>,
    /// Names, as the test tool writes them. May be empty although something failed.
    pub failed: Vec<String>,
    /// Seconds since 1970.
    pub time: u64,
}

fn number(re: &'static str, text: &str, cell: &'static OnceLock<Regex>) -> Option<u32> {
    let re = cell.get_or_init(|| Regex::new(re).expect("built-in pattern"));
    let mut found = re.captures_iter(text).filter_map(|c| c.get(1)?.as_str().parse::<u32>().ok()).peekable();
    found.peek()?;
    Some(found.sum())
}

/// How many passed, in the words of the common tools.
fn passed(text: &str) -> Option<u32> {
    static CARGO: OnceLock<Regex> = OnceLock::new();
    static JEST: OnceLock<Regex> = OnceLock::new();
    static NODE: OnceLock<Regex> = OnceLock::new();
    static PYTEST: OnceLock<Regex> = OnceLock::new();
    static UNITTEST: OnceLock<Regex> = OnceLock::new();
    static BROKEN: OnceLock<Regex> = OnceLock::new();
    number(r"(?m)^test result: .*?\b(\d+) passed;", text, &CARGO)
        .or_else(|| number(r"(?m)^\s*Tests:?\s+.*?\b(\d+) passed", text, &JEST))
        .or_else(|| number(r"(?m)^(?:#|ℹ) pass (\d+)", text, &NODE))
        .or_else(|| number(r"(?m)^=*\s*(?:\d+ \w+, )*(\d+) passed\b.* in [\d.]+s", text, &PYTEST))
        .or_else(|| {
            let ran = number(r"(?m)^Ran (\d+) tests? in", text, &UNITTEST)?;
            Some(ran - number(r"(?:failures|errors|skipped)=(\d+)", text, &BROKEN).unwrap_or(0).min(ran))
        })
}

fn failed(text: &str) -> Vec<String> {
    static LINE: OnceLock<Regex> = OnceLock::new();
    let re = LINE.get_or_init(|| {
        Regex::new(concat!(
            r"^(?:(?:FAILED|ERROR) (?P<pytest>\S+?::.+?)(?: - .*)?",
            r"|(?:FAIL|ERROR): (?P<unittest>\S+) \(.*\).*",
            r"|\s*--- FAIL: (?P<go>\S+) \(.*",
            r"|test (?P<cargo>\S+) (?:- should panic )?\.\.\. FAILED",
            r"|(?P<quiet>\S+) --- FAILED",
            r"|\s*● (?P<jest>\S.* › .+)",
            r"|\s*FAIL\s+(?P<vitest>\S+ > .+?)",
            r"|\s*not ok \d+ - (?P<tap>.+?)(?: # .*)?)\s*$"
        ))
        .expect("built-in pattern")
    });
    let mut out: Vec<String> = vec![];
    for c in text.lines().filter_map(|l| re.captures(l)) {
        let Some(name) = c.iter().skip(1).flatten().next() else { continue };
        let name = name.as_str().trim().to_string();
        if !out.contains(&name) && out.len() < 200 {
            out.push(name);
        }
    }
    // Go repeats the outer test of a failing part.
    let all = out.clone();
    out.retain(|n| !all.iter().any(|o| o.strip_prefix(n.as_str()).is_some_and(|r| r.starts_with('/'))));
    out
}

/// The exit code decides; the text only adds details.
pub fn read(ok: bool, text: &str) -> Checked {
    let failed = if ok { vec![] } else { failed(text) };
    Checked { ok, passed: passed(text), failed, time: crate::session::now() }
}

/// `tests/test_a.py::TestLogin::test_logout[1]` is `logout[1]` in a list where room is short.
pub fn short(name: &str) -> &str {
    let last = [" › ", " > ", "::"].iter().fold(name, |n, s| n.rsplit(s).next().unwrap_or(n));
    let bare = last.strip_prefix("test_").or_else(|| last.strip_prefix("Test")).unwrap_or(last);
    if bare.is_empty() { last } else { bare }
}

const FILE: &str = "last_check.json";

impl Checked {
    pub fn load(brain: &Path) -> Option<Checked> {
        serde_json::from_slice(&std::fs::read(brain.join(FILE)).ok()?).ok()
    }

    pub fn save(&self, brain: &Path) -> Result<()> {
        let text = serde_json::to_vec(self).map_err(|e| e.to_string())?;
        std::fs::write(brain.join(FILE), text).map_err(|e| e.to_string())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn reads_the_common_test_tools() {
        for (name, text, n, bad) in [
            (
                "pytest",
                "..F\nFAILED tests/test_a.py::test_logout - assert 1 == 2\nERROR tests/test_b.py::T::test_x[a b]\n1 failed, 12 passed, 1 error in 0.12s\n",
                Some(12),
                vec!["tests/test_a.py::test_logout", "tests/test_b.py::T::test_x[a b]"],
            ),
            ("pytest, all bad", "FAILED a.py::test_x\n1 failed in 0.02s\n", None, vec!["a.py::test_x"]),
            (
                "unittest",
                "FAIL: test_a (m.C.test_a)\n---\nRan 5 tests in 0.1s\n\nFAILED (failures=1, errors=1)\n",
                Some(3),
                vec!["test_a"],
            ),
            (
                "cargo",
                "test a::ok ... ok\ntest a::bad ... FAILED\ntest result: FAILED. 3 passed; 1 failed; 0 ignored\ntest result: ok. 4 passed; 0 failed;\n",
                Some(7),
                vec!["a::bad"],
            ),
            ("cargo -q", "a::bad --- FAILED\n", None, vec!["a::bad"]),
            (
                "go",
                "--- FAIL: TestA (0.00s)\n    --- FAIL: TestA/big (0.00s)\nFAIL\nFAIL\tx 0.1s\n",
                None,
                vec!["TestA/big"],
            ),
            (
                "jest",
                "  ● login › sends mail\n\nTests:       1 failed, 13 passed, 14 total\n",
                Some(13),
                vec!["login › sends mail"],
            ),
            (
                "vitest",
                " FAIL  src/a.test.ts > login > sends mail\n      Tests  1 failed | 13 passed (14)\n",
                Some(13),
                vec!["src/a.test.ts > login > sends mail"],
            ),
            ("node", "not ok 2 - adds\n# pass 3\n# fail 1\n", Some(3), vec!["adds"]),
            ("other", "BUILD FAILED\nmake: *** [test] Error 1\n", None, vec![]),
        ] {
            let c = read(false, text);
            assert_eq!((c.passed, c.failed), (n, bad.iter().map(|s| s.to_string()).collect()), "{name}");
        }
        assert!(read(true, "FAILED a.py::test_x\n").failed.is_empty());
        assert_eq!(short("tests/test_a.py::T::test_logout[1]"), "logout[1]");
        assert_eq!(short("login › sends mail"), "sends mail");
        assert_eq!((short("a::bad"), short("TestA/big"), short("test_")), ("bad", "A/big", "test_"));
    }
}
