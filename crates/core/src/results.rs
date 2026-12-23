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
    /// Failed once and passed when the same code was tested again.
    pub flaky: Vec<String>,
    /// The files that were tested, as an id of the undo store. Known only for runs that failed.
    pub tree: Option<String>,
}

/// What the agent learns from one run of the project's check.
#[derive(Debug, Default)]
pub struct Check {
    pub ok: bool,
    /// It was stopped at the time limit, so nobody knows whether it would pass.
    pub timed_out: bool,
    pub text: String,
    /// What running it again showed about a failure, for the model.
    pub hint: String,
    pub failed: Vec<String>,
}

/// The same check for these tests only, where the test tool can do that and the command is a plain one.
pub fn only(line: &str, failed: &[String]) -> Option<String> {
    static PYTEST: OnceLock<Regex> = OnceLock::new();
    let line = line.trim();
    if failed.is_empty() || failed.len() > 50 || line.contains(|c: char| ";&|<>$`#()\\\n".contains(c)) {
        return None;
    }
    let names = |f: &dyn Fn(&str) -> String| failed.iter().map(|n| f(n)).collect::<Vec<_>>();
    if PYTEST.get_or_init(|| Regex::new(r"^(\S*python[\d.]* -m )?pytest\b").unwrap()).is_match(line) {
        return Some(format!("{line} {}", names(&|n| crate::text::quote(n)).join(" ")));
    }
    let words: Vec<&str> = line.split_whitespace().collect();
    match words[..] {
        ["cargo", "test", ..] if !words.contains(&"--") => {
            Some(format!("{line} -- --exact {}", names(&|n| crate::text::quote(n)).join(" ")))
        }
        ["go", "test", ..] if !words.iter().any(|w| w.trim_start_matches('-').starts_with("run")) => {
            let mut tests = names(&|n| regex::escape(n.split('/').next().unwrap_or(n)));
            tests.dedup();
            Some(format!("{line} -count=1 -run {}", crate::text::quote(&format!("^({})$", tests.join("|")))))
        }
        _ => None,
    }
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
    Checked { ok, passed: passed(text), failed, time: crate::session::now(), ..Checked::default() }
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
    fn runs_only_the_tests_that_failed() {
        let one = |line: &str, n: &str| only(line, &[n.to_string()]);
        let id = "tests/test_a.py::test_x[a b]";
        assert_eq!(
            one(".venv/bin/python -m pytest -q", id).unwrap(),
            format!(".venv/bin/python -m pytest -q {}", crate::text::quote(id))
        );
        assert_eq!(
            one("cargo test -q", "a::bad").unwrap(),
            format!("cargo test -q -- --exact {}", crate::text::quote("a::bad"))
        );
        assert_eq!(
            one("go test ./...", "TestA/big").unwrap(),
            format!("go test ./... -count=1 -run {}", crate::text::quote("^(TestA)$"))
        );
        // Where that is not sure to work, the whole check runs instead.
        for line in ["npm test", "pytest && ruff check", "cargo test -- --nocapture", "go test -run A ./..."]
        {
            assert_eq!(one(line, "a"), None, "{line}");
        }
        assert_eq!(only("pytest", &[]), None);
    }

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
