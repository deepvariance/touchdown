//! Works out how a project checks itself.

use std::fs;
use std::path::Path;

/// The command that tells whether the project works, if one can be recognised.
pub fn check_command(root: &Path) -> Option<String> {
    let has = |f: &str| root.join(f).exists();
    let read = |f: &str| fs::read_to_string(root.join(f)).unwrap_or_default();
    if has("Cargo.toml") {
        return Some("cargo test -q".into());
    }
    if has("go.mod") {
        return Some("go test ./...".into());
    }
    if has("package.json") {
        let v: serde_json::Value = serde_json::from_str(&read("package.json")).unwrap_or_default();
        let test = v["scripts"]["test"].as_str().unwrap_or("");
        if !test.is_empty() && !test.contains("no test specified") {
            let tool = [
                ("pnpm-lock.yaml", "pnpm"),
                ("yarn.lock", "yarn"),
                ("bun.lockb", "bun run"),
                ("bun.lock", "bun run"),
            ]
            .iter()
            .find(|(f, _)| has(f))
            .map_or("npm", |x| x.1);
            return Some(format!("{tool} test"));
        }
    }
    if let Some(python) = python(root) {
        return Some(python);
    }
    if has("Package.swift") {
        return Some("swift test".into());
    }
    if has("mix.exs") {
        return Some("mix test".into());
    }
    if has("gradlew") {
        return Some("./gradlew test".into());
    }
    if has("pom.xml") {
        return Some("mvn -q test".into());
    }
    let make = ["Makefile", "makefile", "GNUmakefile"]
        .iter()
        .any(|f| read(f).lines().any(|l| l.starts_with("test:")));
    make.then(|| "make test".into())
}

fn python(root: &Path) -> Option<String> {
    let mut tests = vec![];
    for dir in ["", "tests", "test"] {
        for e in fs::read_dir(root.join(dir)).into_iter().flatten().flatten() {
            let name = e.file_name().to_string_lossy().into_owned();
            if name.ends_with(".py") && (name.starts_with("test") || name.ends_with("_test.py")) {
                tests.push((dir, e.path()));
            }
        }
    }
    let config = ["pyproject.toml", "setup.cfg", "tox.ini", "pytest.ini"]
        .iter()
        .any(|f| fs::read_to_string(root.join(f)).is_ok_and(|t| t.contains("pytest")));
    let uses = config
        || root.join("conftest.py").exists()
        || tests.iter().take(20).any(|(_, p)| fs::read_to_string(p).is_ok_and(|t| t.contains("pytest")));
    let python = if root.join(".venv/bin/python").exists() { ".venv/bin/python" } else { "python3" };
    let (dir, _) = tests.first()?;
    Some(if uses {
        format!("{python} -m pytest -q")
    } else if dir.is_empty() {
        format!("{python} -m unittest -q")
    } else {
        format!("{python} -m unittest discover -q -s {dir} -t .")
    })
}
