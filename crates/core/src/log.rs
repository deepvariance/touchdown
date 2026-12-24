//! Where the time and money of each request went. One line per request, only on the user's computer,
//! without anything that was said.

use serde::{Deserialize, Serialize};
use std::io::Write;
use std::path::Path;

const FILE: &str = "turns.jsonl";
const KEEP: usize = 1000;

#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Entry {
    /// Seconds since 1970.
    pub time: u64,
    pub model: String,
    /// `passed`, `finished`, `failing`, `stopped` or `error`.
    pub outcome: String,
    pub seconds: f64,
    /// Parts of `seconds`. The rest is Touchdown itself, and waiting for answers.
    pub model_seconds: f64,
    pub tool_seconds: f64,
    pub check_seconds: f64,
    /// Answers of the main model.
    pub calls: u32,
    pub input: u64,
    pub cached: u64,
    pub output: u64,
    /// Everything this request cost, also helpers, reviews and pictures.
    pub cost: f64,
    pub edits: u32,
    pub failed_edits: u32,
    pub checks: u32,
    /// Why text that a provider had kept was paid in full again.
    pub cache_lost: Vec<String>,
}

pub fn add(brain: &Path, e: &Entry) {
    let path = brain.join(FILE);
    let mut all = std::fs::read_to_string(&path).unwrap_or_default();
    let Ok(line) = serde_json::to_string(e) else { return };
    // A log is never worth an error message.
    let _ = if all.lines().count() >= KEEP * 2 {
        let old: Vec<&str> = all.lines().collect();
        all = old[old.len() - KEEP..].join("\n") + "\n" + &line + "\n";
        std::fs::write(&path, all)
    } else {
        let file = std::fs::OpenOptions::new().append(true).create(true).open(&path);
        file.and_then(|mut f| f.write_all((line + "\n").as_bytes()))
    };
}

pub fn read(brain: &Path) -> Vec<Entry> {
    let text = std::fs::read_to_string(brain.join(FILE)).unwrap_or_default();
    text.lines().filter_map(|l| serde_json::from_str(l).ok()).collect()
}

/// How often the cache was lost, and why.
fn lost(all: &[Entry]) -> String {
    let mut why: std::collections::BTreeMap<&str, usize> = Default::default();
    all.iter().flat_map(|e| &e.cache_lost).for_each(|w| *why.entry(w).or_default() += 1);
    let list: Vec<String> = why.iter().map(|(w, n)| format!("{w} {n}")).collect();
    if list.is_empty() { "never".into() } else { list.join(", ") }
}

/// What `touchdown stats` shows.
pub fn table(all: &[Entry]) -> String {
    let sum = |f: &dyn Fn(&Entry) -> f64| all.iter().map(f).sum::<f64>();
    let share =
        |part: f64, of: f64| if of > 0.0 { format!("{:.0}%", part / of * 100.0) } else { "–".into() };
    let middle = |f: &dyn Fn(&Entry) -> f64| {
        let mut v: Vec<f64> = all.iter().map(f).collect();
        v.sort_by(f64::total_cmp);
        v.get(v.len() / 2).copied().unwrap_or(0.0)
    };
    let time = sum(&|e| e.seconds);
    let count = |o: &str| all.iter().filter(|e| e.outcome == o).count();
    let dollars = touchdown_models::catalog::dollars;
    let rows = [
        (
            "Requests",
            format!(
                "{} ({} with a passing check, {} still failing)",
                all.len(),
                count("passed"),
                count("failing")
            ),
        ),
        ("Time", format!("{time:.0}s in all, {:.1}s for the middle one", middle(&|e| e.seconds))),
        ("  model", share(sum(&|e| e.model_seconds), time)),
        ("  tools", share(sum(&|e| e.tool_seconds), time)),
        ("  checks", share(sum(&|e| e.check_seconds), time)),
        (
            "Cost",
            format!(
                "{} in all, {} for the middle one",
                dollars(sum(&|e| e.cost)),
                dollars(middle(&|e| e.cost))
            ),
        ),
        (
            "Model calls",
            format!("{:.1} for each request", sum(&|e| e.calls as f64) / all.len().max(1) as f64),
        ),
        ("Input from cache", share(sum(&|e| e.cached as f64), sum(&|e| e.input as f64))),
        ("Cache lost", lost(all)),
        ("Edits that failed", share(sum(&|e| e.failed_edits as f64), sum(&|e| e.edits as f64))),
    ];
    rows.iter().map(|(k, v)| format!("{k:<18} {v}\n")).collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn keeps_a_bounded_log_and_adds_it_up() {
        let d = std::env::temp_dir().join(format!("td-log-{}", std::process::id()));
        std::fs::create_dir_all(&d).unwrap();
        let e = Entry {
            outcome: "passed".into(),
            seconds: 10.0,
            model_seconds: 5.0,
            input: 100,
            cached: 80,
            calls: 4,
            ..Entry::default()
        };
        let line = serde_json::to_string(&e).unwrap() + "\n";
        std::fs::write(d.join(FILE), line.repeat(KEEP * 2) + "broken\n").unwrap();
        add(&d, &e);
        let all = read(&d);
        assert_eq!(all.len(), KEEP);
        let t = table(&all);
        assert!(t.contains("50%") && t.contains("80%") && t.contains("4.0 for each"), "{t}");
        assert!(table(&[]).contains("Requests"));
        std::fs::remove_dir_all(&d).unwrap();
    }
}
