//! Works out how a project checks itself.

use ignore::WalkBuilder;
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
            let tool = package_tool(root);
            let tool = if tool == "bun" { "bun run" } else { tool };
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
    if make_target(root, "test") {
        return Some("make test".into());
    }
    // These need real tests to be there: the tools say all is well, or fail, when there are none.
    if let Some(net) = dotnet_tests(root) {
        return Some(net);
    }
    if has("Gemfile") && any_file(&root.join("spec"), 8, |n, _| n.ends_with("_spec.rb")) {
        return Some("bundle exec rspec".into());
    }
    let ruby_test = |n: &str| n.ends_with("_test.rb") || n.starts_with("test_") && n.ends_with(".rb");
    if has("Gemfile") && has("Rakefile") && any_file(&root.join("test"), 8, |n, _| ruby_test(n)) {
        return Some("bundle exec rake test".into());
    }
    // Pest brings PHPUnit along, which does not understand Pest's tests.
    if has("vendor/bin/pest") && has("tests") {
        return Some("vendor/bin/pest".into());
    }
    if has("vendor/bin/phpunit") {
        if ["phpunit.xml", "phpunit.xml.dist", "phpunit.dist.xml"].iter().any(|f| has(f)) {
            return Some("vendor/bin/phpunit".into());
        }
        if has("tests") {
            return Some("vendor/bin/phpunit tests".into());
        }
    }
    let deno_test = |n: &str| {
        let stem = n.rsplit_once('.').filter(|x| ["ts", "tsx", "js", "jsx", "mjs", "mts"].contains(&x.1));
        stem.is_some_and(|(s, _)| s == "test" || s.ends_with("_test") || s.ends_with(".test"))
    };
    let deno = read("deno.json") + &read("deno.jsonc");
    if !deno.is_empty() {
        // The project's own task knows which permissions the tests need. The file may have comments.
        let tasks = deno.split_once("\"tasks\"").and_then(|(_, t)| Some(t.split_once('}')?.0));
        if tasks.is_some_and(|t| t.contains("\"test\"")) {
            return Some("deno task test".into());
        }
        if any_file(root, 8, |n, _| deno_test(n)) {
            return Some("deno test".into());
        }
    }
    // The tests are programs, and `ctest` alone would run them as they were built last time.
    has("build/CTestTestfile.cmake")
        .then(|| "cmake --build build && ctest --test-dir build --output-on-failure".into())
}

/// A build or type check, for projects where `check_command` finds no tests.
pub fn build_command(root: &Path) -> Option<String> {
    let has = |f: &str| root.join(f).exists();
    let text = fs::read_to_string(root.join("package.json")).unwrap_or_default();
    let package: serde_json::Value = serde_json::from_str(&text).unwrap_or_default();
    for name in ["typecheck", "type-check", "check-types", "build"] {
        // A script that keeps watching never ends.
        let usable =
            |s: &&str| !s.trim().is_empty() && !s.split_whitespace().any(|w| w == "--watch" || w == "-w");
        if package["scripts"][name].as_str().filter(usable).is_some() {
            return Some(format!("{} run {name}", package_tool(root)));
        }
    }
    if has("tsconfig.json") && has("node_modules/.bin/tsc") {
        return Some("node_modules/.bin/tsc --noEmit".into());
    }
    if has("Cargo.toml") {
        return Some("cargo check -q".into());
    }
    if has("go.mod") {
        return Some("go build ./...".into());
    }
    if let Some(t) = ["build", "check"].iter().find(|t| make_target(root, t)) {
        return Some(format!("make {t}"));
    }
    let (solutions, projects) = dotnet(root);
    // With several, the tool wants to hear which one.
    if solutions + projects == 1 {
        return Some("dotnet build".into());
    }
    has("build/CMakeCache.txt").then(|| "cmake --build build".into())
}

/// Whether a Java or Kotlin project has any tests. Its tools say nothing when it has none.
pub fn has_jvm_tests(root: &Path) -> bool {
    any_file(root, 20, |n, p| {
        let code = [".java", ".kt", ".groovy", ".scala"].iter().any(|e| n.ends_with(e));
        // `src/test`, `src/commonTest`, `src/integrationTest`.
        let folder = |d: &std::ffi::OsStr| d.to_string_lossy().to_lowercase().ends_with("test");
        let inner = p.strip_prefix(root).ok().and_then(Path::parent);
        code && inner.is_some_and(|d| d.iter().any(folder))
    })
}

fn is_dotnet(name: &str) -> bool {
    [".csproj", ".fsproj", ".vbproj"].iter().any(|e| name.ends_with(e))
}

/// The solutions and the projects right in the root.
fn dotnet(root: &Path) -> (usize, usize) {
    let count = |fits: &dyn Fn(&str) -> bool| files(root, 1, |n, _| fits(n)).count();
    (count(&|n| n.ends_with(".sln") || n.ends_with(".slnx")), count(&is_dotnet))
}

fn dotnet_tests(root: &Path) -> Option<String> {
    let test = |n: &str, p: &Path| {
        is_dotnet(n)
            && fs::read_to_string(p).is_ok_and(|t| t.contains("Test.Sdk") || t.contains("MSTest.Sdk"))
    };
    let mut tests: Vec<String> = files(root, 5, test)
        .filter_map(|p| Some(p.strip_prefix(root).ok()?.to_string_lossy().into_owned()))
        .collect();
    tests.sort();
    let (solutions, projects) = dotnet(root);
    let in_root = tests.iter().any(|t| !t.contains('/'));
    match (tests.len(), solutions, projects) {
        (0, ..) | (_, 0, 0) => None,
        (_, 1, 0) => Some("dotnet test".into()),
        (1, 0, 1) if in_root => Some("dotnet test".into()),
        // Without a name it would test only the project in the root, or not know which one is meant.
        _ => Some(
            tests
                .iter()
                .map(|t| match t.contains(' ') {
                    true => format!("dotnet test \"{t}\""),
                    false => format!("dotnet test {t}"),
                })
                .collect::<Vec<_>>()
                .join(" && "),
        ),
    }
}

fn package_tool(root: &Path) -> &'static str {
    [("pnpm-lock.yaml", "pnpm"), ("yarn.lock", "yarn"), ("bun.lockb", "bun"), ("bun.lock", "bun")]
        .iter()
        .find(|(f, _)| root.join(f).exists())
        .map_or("npm", |x| x.1)
}

fn make_target(root: &Path, target: &str) -> bool {
    // `build := x` sets a variable.
    let is = |l: &str| {
        let rest = l.strip_prefix(target).and_then(|r| r.trim_start().strip_prefix(':'));
        rest.is_some_and(|r| !r.trim_start_matches(':').starts_with('='))
    };
    ["Makefile", "makefile", "GNUmakefile"]
        .iter()
        .any(|f| fs::read_to_string(root.join(f)).is_ok_and(|t| t.lines().any(is)))
}

/// Whether a file that is not ignored, at most `depth` folders deep, has a fitting name and path.
fn any_file(dir: &Path, depth: usize, fits: impl Fn(&str, &Path) -> bool) -> bool {
    files(dir, depth, fits).next().is_some()
}

fn files(
    dir: &Path,
    depth: usize,
    fits: impl Fn(&str, &Path) -> bool,
) -> impl Iterator<Item = std::path::PathBuf> {
    let all = WalkBuilder::new(dir).require_git(false).max_depth(Some(depth)).build().flatten();
    all.filter(move |e| {
        e.file_type().is_some_and(|t| t.is_file()) && fits(&e.file_name().to_string_lossy(), e.path())
    })
    .map(|e| e.into_path())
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
