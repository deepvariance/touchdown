//! Works out how a project checks itself.

use ignore::WalkBuilder;
use std::fs;
use std::path::{Path, PathBuf};

/// The command that tells whether the project works, if one can be recognised.
pub fn check_command(root: &Path) -> Option<String> {
    near_check(root).or_else(|| {
        // Comes last, so that no other tests lose their place. A build says nothing about tests, but in a project
        // of another kind, such as a website with a small tool in Python, it says more than the tests of that tool.
        let wins = is_python(root) || build_command(root).is_none();
        (wins && deep_pytest(root)).then(|| format!("{} -m pytest -q", python_of(root)))
    })
}

/// Whether this folder is a project with tests: not only one that has such a project, or some tests for
/// pytest, somewhere below it.
pub fn is_project(dir: &Path) -> bool {
    let python = || is_python(dir) || python_of(dir) != "python3";
    match near_check(dir) {
        // These can also be a folder of tests inside of a project.
        Some(c) if c.contains(" -m pytest") || c.contains(" -m unittest") => python(),
        Some(_) => true,
        None => python() && deep_pytest(dir),
    }
}

/// Whether the check of this folder only comes from tests somewhere below it, and nothing here says that it is
/// one project.
pub fn is_loose(root: &Path) -> bool {
    near_check(root).is_none() && !is_python(root) && python_of(root) == "python3" && deep_pytest(root)
}

/// Whether nothing in this folder itself can be checked, so that it may only hold projects.
pub fn is_only_a_folder(root: &Path) -> bool {
    near_check(root).is_none()
        && !is_python(root)
        && python_of(root) == "python3"
        && build_command(root).is_none()
}

/// Whether a folder with these files is a project: surely, or if it has a check.
pub fn says_project(names: &[String]) -> Option<bool> {
    let sure = "package.json cargo.toml go.mod pom.xml build.gradle build.gradle.kts package.swift mix.exs \
                composer.json gemfile pubspec.yaml deno.json deno.jsonc build.zig gleam.toml shard.yml foundry.toml \
                elm.json cmakelists.txt pyproject.toml setup.py setup.cfg requirements.txt";
    let maybe = "makefile gnumakefile justfile .justfile taskfile.yml taskfile.yaml gradlew tox.ini pytest.ini \
                 .venv venv env stack.yaml cabal.project";
    let net = |n: &str| is_dotnet(n) || n.ends_with(".sln") || n.ends_with(".slnx");
    let has = |all: &str| names.iter().any(|n| all.split_whitespace().any(|a| n.eq_ignore_ascii_case(a)));
    (has(sure) || names.iter().any(|n| net(n))).then_some(true).or_else(|| has(maybe).then_some(false))
}

/// The check that this folder names itself, or that its first folders with tests show.
fn near_check(root: &Path) -> Option<String> {
    let has = |f: &str| root.join(f).exists();
    let read = |f: &str| fs::read_to_string(root.join(f)).unwrap_or_default();
    if has("Cargo.toml") {
        // Alone, it leaves out the other packages when the root is one itself. Where the project names
        // `default-members`, it chose which ones count.
        let all = cargo_table(root, "package") && cargo_table(root, "workspace") && !cargo_default(root);
        return Some(if all { "cargo test -q --workspace" } else { "cargo test -q" }.into());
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
        return Some(wrapper(root, "gradlew", "test"));
    }
    if has("pom.xml") {
        // A project with its own Maven wrapper runs its tests without a Maven install.
        if has("mvnw") {
            return Some(wrapper(root, "mvnw", "-q test"));
        }
        return Some("mvn -q test".into());
    }
    if just_target(root, "test") {
        return Some("just test".into());
    }
    if ["Taskfile.yml", "Taskfile.yaml"]
        .iter()
        .find(|f| root.join(f).is_file())
        .is_some_and(|f| has_task_test(&read(f)))
    {
        return Some("task test".into());
    }
    // The tests are programs, and `ctest` alone would run them as they were built last time. The Makefile next
    // to it often has a small `test` of its own.
    let ctest = "cmake --build build && ctest --test-dir build --output-on-failure";
    let listed = read("build/CTestTestfile.cmake");
    if ["add_test(", "subdirs("].iter().any(|t| listed.contains(t)) {
        return Some(ctest.into());
    }
    if make_target(root, "test") {
        return Some("make test".into());
    }
    // These need real tests to be there: the tools say all is well, or fail, when there are none.
    if let Some(net) = dotnet_tests(root) {
        return Some(net);
    }
    if let Some(haskell) = haskell_tests(root) {
        return Some(haskell.into());
    }
    if has("build.sbt") && has_jvm_tests(root) {
        return Some("sbt test".into());
    }
    if let Some(dart) = dart_tests(root) {
        return Some(dart.into());
    }
    if has("gleam.toml") && any_file(&root.join("test"), 8, |n, _| n.ends_with("_test.gleam")) {
        return Some("gleam test".into());
    }
    if has("foundry.toml") && any_file(&root.join("test"), 8, |n, _| n.ends_with(".t.sol")) {
        return Some("forge test".into());
    }
    if has("build.zig") && zig_test_step(&read("build.zig")) {
        return Some("zig build test".into());
    }
    if has("Gemfile") && any_file(&root.join("spec"), 8, |n, _| n.ends_with("_spec.rb")) {
        return Some("bundle exec rspec".into());
    }
    let ruby_test = |n: &str| n.ends_with("_test.rb") || n.starts_with("test_") && n.ends_with(".rb");
    if has("Gemfile") && has("Rakefile") && any_file(&root.join("test"), 8, |n, _| ruby_test(n)) {
        return Some("bundle exec rake test".into());
    }
    if has("shard.yml") && any_file(&root.join("spec"), 8, |n, _| n.ends_with("_spec.cr")) {
        return Some("crystal spec".into());
    }
    if has("elm.json") && any_file(&root.join("tests"), 8, |n, _| n.ends_with(".elm")) {
        let command = if has("node_modules/.bin/elm-test") {
            "node_modules/.bin/elm-test"
        } else {
            "elm-test"
        };
        return Some(command.into());
    }
    // Fortran with fpm: an `fpm.toml` at the top and a `.f90` or `.F90` test under `test`. Files in `src`, `app`
    // and downloaded packages under `build` are not tests, and a `test` in a Makefile or justfile goes first.
    let fortran_test = |n: &str| n.ends_with(".f90") || n.ends_with(".F90");
    if has("fpm.toml") && any_file(&root.join("test"), 8, |n, _| fortran_test(n)) {
        return Some("fpm test".into());
    }
    if has("project.clj")
        && any_file(&root.join("test"), 8, |n, _| n.ends_with("_test.clj") || n.ends_with("_test.cljc"))
    {
        return Some("lein test".into());
    }
    // Busted runs the `_spec.lua` files under `spec`, and a `.busted` file or a `.rockspec` beside it says that
    // the project uses it. A rockspec in a folder of its own says nothing about these tests.
    let rockspec = fs::read_dir(root).is_ok_and(|entries| {
        entries.filter_map(Result::ok).any(|e| {
            e.file_type().is_ok_and(|t| t.is_file()) && e.file_name().to_string_lossy().ends_with(".rockspec")
        })
    });
    if (root.join(".busted").is_file() || rockspec)
        && any_file(&root.join("spec"), 8, |n, _| n.ends_with("_spec.lua"))
    {
        return Some("busted".into());
    }
    if nim_tests(root) {
        return Some("nimble test".into());
    }
    if dune_tests(root) {
        return Some("dune test".into());
    }
    if ["cpanfile", "Makefile.PL", "Build.PL", "dist.ini"].iter().any(|f| root.join(f).is_file())
        && any_file(&root.join("t"), 8, |n, _| n.ends_with(".t"))
    {
        return Some("prove -lr t".into());
    }
    // A `test` script of composer.json knows the project's own options. It needs the packages installed. A broken
    // file counts as no script, so that Pest and PHPUnit are still found below.
    if has("composer.json") && has("vendor/autoload.php") {
        let v: serde_json::Value = serde_json::from_str(&read("composer.json")).unwrap_or_default();
        let listed = match &v["scripts"]["test"] {
            serde_json::Value::String(s) => !s.trim().is_empty(),
            serde_json::Value::Array(a) => !a.is_empty(),
            _ => false,
        };
        if listed {
            return Some("composer test".into());
        }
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
    let deno_files = [read("deno.json"), read("deno.jsonc")];
    if deno_files.iter().any(|text| !text.is_empty()) {
        // The project's own task knows which permissions the tests need. The file may have comments.
        if deno_files.iter().any(|text| deno_has_test_task(text)) {
            return Some("deno task test".into());
        }
        if any_file(root, 8, |n, _| deno_test(n)) {
            return Some("deno test".into());
        }
    }
    if has("build/CTestTestfile.cmake") {
        return Some(ctest.into());
    }
    for dir in ["test", "tests"] {
        if any_file(&root.join(dir), 1, |name, _| name.ends_with(".bats")) {
            return Some(format!("bats {dir}"));
        }
    }
    None
}

/// Whether a `deno.json` or `deno.jsonc` defines a top-level `test` task under `tasks`.
fn deno_has_test_task(text: &str) -> bool {
    let cleaned = strip_jsonc(text.trim_start_matches('\u{feff}'));
    serde_json::from_str::<serde_json::Value>(&cleaned)
        .ok()
        .and_then(|v| v.get("tasks")?.as_object().map(|t| t.contains_key("test")))
        .unwrap_or(false)
}

/// Removes `//` and `/* */` comments and trailing commas outside JSON strings.
fn strip_jsonc(text: &str) -> String {
    let mut no_comments = String::with_capacity(text.len());
    let mut chars = text.chars().peekable();
    let mut in_string = false;
    while let Some(c) = chars.next() {
        if in_string {
            no_comments.push(c);
            if c == '\\' {
                if let Some(escaped) = chars.next() {
                    no_comments.push(escaped);
                }
            } else if c == '"' {
                in_string = false;
            }
            continue;
        }
        if c == '"' {
            in_string = true;
            no_comments.push(c);
        } else if c == '/' && chars.peek() == Some(&'/') {
            chars.next();
            for next in chars.by_ref() {
                if next == '\n' {
                    no_comments.push('\n');
                    break;
                }
            }
        } else if c == '/' && chars.peek() == Some(&'*') {
            chars.next();
            while let Some(next) = chars.next() {
                if next == '*' && chars.peek() == Some(&'/') {
                    chars.next();
                    break;
                }
            }
            no_comments.push(' ');
        } else {
            no_comments.push(c);
        }
    }

    let mut out = String::with_capacity(no_comments.len());
    let mut iter = no_comments.char_indices();
    in_string = false;
    while let Some((idx, c)) = iter.next() {
        if in_string {
            out.push(c);
            if c == '\\' {
                if let Some((_, escaped)) = iter.next() {
                    out.push(escaped);
                }
            } else if c == '"' {
                in_string = false;
            }
            continue;
        }
        if c == '"' {
            in_string = true;
            out.push(c);
        } else if c == ',' && no_comments[idx + 1..].trim_start().starts_with(['}', ']']) {
            continue;
        } else {
            out.push(c);
        }
    }
    out
}

/// Whether the project itself is one in Python, by the files in its root.
pub fn is_python(root: &Path) -> bool {
    let list = |n: &str| n.starts_with("requirements") && n.ends_with(".txt");
    ["pyproject.toml", "setup.py", "setup.cfg"].iter().any(|f| root.join(f).is_file())
        || pytest_settings(root)
        || fs::read_dir(root).into_iter().flatten().flatten().any(|e| list(&e.file_name().to_string_lossy()))
}

/// Whether the `Cargo.toml` in the root has this table, or a table in it.
fn cargo_table(root: &Path, name: &str) -> bool {
    let text = fs::read_to_string(root.join("Cargo.toml")).unwrap_or_default();
    text.lines().any(|l| {
        let l = l.trim().strip_prefix('[').map(str::trim_start).and_then(|l| l.strip_prefix(name));
        l.is_some_and(|rest| rest.trim_start().starts_with([']', '.']))
    })
}

/// Whether the workspace says which of its packages `cargo test` runs.
pub fn cargo_default(root: &Path) -> bool {
    let text = fs::read_to_string(root.join("Cargo.toml")).unwrap_or_default();
    text.lines()
        .any(|l| l.trim().strip_prefix("default-members").is_some_and(|r| r.trim_start().starts_with('=')))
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
    if let Some(t) = ["build", "check"].iter().find(|t| just_target(root, t)) {
        return Some(format!("just {t}"));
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

/// Whether CMake knows tests here, configured or not. A Makefile next to it may leave them out.
pub fn has_cmake_tests(root: &Path) -> bool {
    let text = fs::read_to_string(root.join("CMakeLists.txt")).unwrap_or_default().to_lowercase();
    text.lines()
        .map(str::trim_start)
        .any(|l| ["enable_testing", "add_test", "include(ctest"].iter().any(|w| l.starts_with(w)))
}

/// How to start a project's own wrapper script. A wrapper committed from Windows may not be
/// executable; it is a shell script, so `sh` can still start it. When the mode cannot be
/// read, stay with starting it directly.
fn wrapper(root: &Path, name: &str, args: &str) -> String {
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        let mode = fs::metadata(root.join(name)).map(|m| m.permissions().mode());
        if mode.is_ok_and(|m| m & 0o111 == 0) {
            return format!("sh ./{name} {args}");
        }
    }
    #[cfg(not(unix))]
    let _ = root;
    format!("./{name} {args}")
}

/// Whether a check command runs a Java or Kotlin project's tests with Gradle or Maven.
pub fn is_jvm_check(line: &str) -> bool {
    line.contains("gradlew test")
        || line.starts_with("mvn ")
        || line.starts_with("./mvnw ")
        || line.starts_with("sh ./mvnw ")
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

/// The program that installs the packages of package.json and runs its scripts.
pub fn package_tool(root: &Path) -> &'static str {
    [("pnpm-lock.yaml", "pnpm"), ("yarn.lock", "yarn"), ("bun.lockb", "bun"), ("bun.lock", "bun")]
        .iter()
        .find(|(f, _)| root.join(f).exists())
        .map_or("npm", |x| x.1)
}

/// The file `just` reads in this folder. It accepts `justfile` or `.justfile` with any capitalization, and
/// refuses when more than one exists.
pub fn just_file(root: &Path) -> Option<PathBuf> {
    let entries = fs::read_dir(root).ok()?;
    let mut found = entries.flatten().filter_map(|e| {
        let name = e.file_name();
        let s = name.to_str()?;
        let is_just = s.eq_ignore_ascii_case("justfile") || s.eq_ignore_ascii_case(".justfile");
        let path = e.path();
        (is_just && path.is_file()).then_some(path)
    });
    let path = found.next()?;
    found.next().is_none().then_some(path)
}

fn just_target(root: &Path, target: &str) -> bool {
    just_file(root).and_then(|f| fs::read_to_string(f).ok()).is_some_and(|text| {
        text.lines().any(|line| {
            // Recipes start at column zero. An optional @ suppresses command echo.
            let line = line.strip_prefix('@').unwrap_or(line);
            let Some((head, body)) = line.split_once(':') else { return false };
            if body.trim_start().starts_with('=') {
                return false;
            }
            let mut words = head.split_whitespace();
            words.next() == Some(target)
                && !head.starts_with(char::is_whitespace)
                && words.all(|arg| arg.starts_with('*') || arg.contains('='))
        })
    })
}

fn has_task_test(text: &str) -> bool {
    let mut lines = text.trim_start_matches('\u{feff}').lines().map(str::trim_end);
    let header = |line: &str| {
        let Some((key, value)) = line.split_once(':') else { return false };
        let comment = value.starts_with(char::is_whitespace) && value.trim_start().starts_with('#');
        matches!(key.trim_end(), "tasks" | "'tasks'" | "\"tasks\"") && (value.is_empty() || comment)
    };
    if !lines.any(header) {
        return false;
    }
    // The first task sets the indentation. Deeper keys belong to a task, not to the task list.
    let mut indent = None;
    let mut in_block_task = false;
    for line in lines {
        if line.is_empty() || line.trim_start().starts_with('#') {
            continue;
        }
        let task = line.trim_start_matches(' ');
        let depth = line.len() - task.len();
        let level = *indent.get_or_insert(depth);
        if depth == 0 || depth < level {
            break;
        }
        if depth == level {
            if in_block_task && (task == "-" || task.starts_with("- ") || task.starts_with("-\t")) {
                continue;
            }
            let Some((key, value)) = task.split_once(':') else { break };
            // A colon can also be part of a name like `test:unit`.
            let comment = value.starts_with(char::is_whitespace) && value.trim_start().starts_with('#');
            in_block_task = value.is_empty() || comment;
            if matches!(key.trim_end(), "test" | "'test'" | "\"test\"")
                && (value.is_empty() || value.starts_with(char::is_whitespace))
            {
                return true;
            }
        }
    }
    false
}

/// Whether a Nim package (a `.nimble` file at the top) has tests that `nimble test` runs: a `task test,` in
/// the `.nimble` file, or a `t*.nim` file directly in `tests`. Nimble does not look into deeper folders.
fn nim_tests(root: &Path) -> bool {
    if !any_file(root, 1, |n, _| n.ends_with(".nimble")) {
        return false;
    }
    let task = files(root, 1, |n, _| n.ends_with(".nimble")).any(|f| {
        fs::read_to_string(f)
            .is_ok_and(|text| text.lines().any(|line| line.trim_start().starts_with("task test,")))
    });
    task || any_file(&root.join("tests"), 1, |n, _| n.starts_with('t') && n.ends_with(".nim"))
}

/// Whether an OCaml project (a `dune-project` at the top) has a `dune` file with a test stanza.
fn dune_tests(root: &Path) -> bool {
    if !root.join("dune-project").is_file() {
        return false;
    }
    any_file(root, 8, |name, path| {
        name == "dune" && fs::read_to_string(path).is_ok_and(|text| dune_has_tests(&text))
    })
}

/// Whether a `dune` file sets up tests with `(test`, `(tests` or `(inline_tests`, outside `;` comments
/// and double-quoted strings.
fn dune_has_tests(text: &str) -> bool {
    let mut in_string = false;
    let mut escaped = false;
    let mut in_comment = false;
    let bytes = text.as_bytes();
    let mut i = 0;
    while i < bytes.len() {
        let b = bytes[i];
        if in_comment {
            if b == b'\n' {
                in_comment = false;
            }
            i += 1;
            continue;
        }
        if in_string {
            if escaped {
                escaped = false;
            } else if b == b'\\' {
                escaped = true;
            } else if b == b'"' {
                in_string = false;
            }
            i += 1;
            continue;
        }
        match b {
            b';' => in_comment = true,
            b'"' => in_string = true,
            b'(' => {
                let rest = text[i + 1..].trim_start();
                if ["test", "tests", "inline_tests"].iter().any(|word| {
                    rest.strip_prefix(word).is_some_and(|after| {
                        after.is_empty()
                            || after.starts_with(|c: char| c.is_whitespace() || matches!(c, ')' | '(' | ';'))
                    })
                }) {
                    return true;
                }
            }
            _ => {}
        }
        i += 1;
    }
    false
}

fn haskell_tests(root: &Path) -> Option<&'static str> {
    let command = if root.join("stack.yaml").exists() {
        "stack test"
    } else if root.join("cabal.project").exists() || any_file(root, 1, |n, _| n.ends_with(".cabal")) {
        "cabal test all"
    } else {
        return None;
    };
    let suite = |name: &str, path: &Path| {
        let start = match name {
            "package.yaml" => "tests:",
            n if n.ends_with(".cabal") => "test-suite ",
            _ => return false,
        };
        fs::read_to_string(path)
            .is_ok_and(|text| text.lines().any(|line| line.to_ascii_lowercase().starts_with(start)))
    };
    any_file(root, 8, suite).then_some(command)
}

fn dart_tests(root: &Path) -> Option<&'static str> {
    if !root.join("pubspec.yaml").is_file()
        || !any_file(&root.join("test"), 8, |n, _| n.ends_with("_test.dart"))
    {
        return None;
    }
    let pubspec = fs::read_to_string(root.join("pubspec.yaml")).unwrap_or_default();
    let uses_flutter = pubspec.lines().any(|line| {
        let code = line.split('#').next().unwrap_or("").trim();
        code.strip_prefix("sdk:")
            .is_some_and(|rest| rest.trim().trim_matches(|c| c == '"' || c == '\'') == "flutter")
    });
    Some(if uses_flutter { "flutter test" } else { "dart test" })
}

/// Whether a `build.zig` defines a `test` step, not commented out and not one with another name.
/// Comments and white space are removed first, so a call split over several lines still matches.
fn zig_test_step(text: &str) -> bool {
    let code: String = text
        .lines()
        .filter_map(|line| line.split("//").next())
        .collect::<String>()
        .split_whitespace()
        .collect();
    code.contains(".step(\"test\",")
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

/// The list of packages for pip that names pytest, such as `requirements.txt`.
pub fn pytest_list(root: &Path) -> Option<String> {
    let mut found = vec![];
    for dir in ["", "requirements/"] {
        for e in fs::read_dir(root.join(dir)).into_iter().flatten().flatten() {
            let name = e.file_name().to_string_lossy().into_owned();
            if name.ends_with(".txt")
                && (!dir.is_empty() || name.contains("requirements"))
                && fs::read_to_string(e.path())
                    .is_ok_and(|t| t.lines().any(|l| l.trim_start().to_lowercase().starts_with("pytest")))
            {
                found.push(format!("{dir}{name}"));
            }
        }
    }
    found.into_iter().min()
}

fn python(root: &Path) -> Option<String> {
    let (python, dir, uses) = python_tests(root)?;
    let plain = |t: &String| t.lines().any(only_pytest);
    Some(match uses {
        Pytest::Named => format!("{python} -m pytest -q"),
        Pytest::NotNamed(tests) if pytest_list(root).is_some() || tests.iter().any(plain) => {
            format!("{python} -m pytest -q")
        }
        Pytest::NotNamed(_) => unittest(python, dir),
    })
}

/// Only pytest runs plain functions and classes without a base. Unittest passes over them in silence.
fn only_pytest(l: &str) -> bool {
    l.starts_with("def test_")
        || l.starts_with("async def test_")
        || l.starts_with("class Test") && !l.contains('(')
}

/// For a project whose check needs pytest: what runs a part of its tests without it. `None` when its settings
/// or tests name pytest, because then a failure without pytest proves nothing.
pub fn without_pytest(root: &Path) -> Option<String> {
    let (python, dir, uses) = python_tests(root)?;
    matches!(uses, Pytest::NotNamed(_)).then(|| unittest(python, dir))
}

fn unittest(python: &str, dir: &str) -> String {
    match dir {
        "" => format!("{python} -m unittest -q"),
        _ => format!("{python} -m unittest discover -q -s {dir} -t ."),
    }
}

enum Pytest {
    /// In its settings or its tests.
    Named,
    /// With the text of the tests.
    NotNamed(Vec<String>),
}

/// The Python to use, the first folder with tests, and whether they need pytest.
fn python_tests(root: &Path) -> Option<(&'static str, &'static str, Pytest)> {
    let mut tests = vec![];
    for dir in ["", "tests", "test"] {
        for e in fs::read_dir(root.join(dir)).into_iter().flatten().flatten() {
            let name = e.file_name().to_string_lossy().into_owned();
            if name.ends_with(".py") && (name.starts_with("test") || name.ends_with("_test.py")) {
                tests.push((dir, e.path()));
            }
        }
    }
    let (dir, _) = *tests.first()?;
    let config = pytest_settings(root);
    let texts: Vec<String> = tests.iter().take(20).filter_map(|(_, p)| fs::read_to_string(p).ok()).collect();
    let named = config || root.join("conftest.py").exists() || texts.iter().any(|t| t.contains("pytest"));
    let uses = if named { Pytest::Named } else { Pytest::NotNamed(texts) };
    Some((python_of(root), dir, uses))
}

/// The Python of the project's own environment, or else the first one on the path.
fn python_of(root: &Path) -> &'static str {
    let own = [".venv/bin/python", "venv/bin/python"].into_iter().find(|p| root.join(p).exists());
    // This name can also be a folder of the project itself.
    let env = || (root.join("env/pyvenv.cfg").is_file()).then_some("env/bin/python");
    own.or_else(env).unwrap_or("python3")
}

/// Whether the settings of the project name pytest.
fn pytest_settings(root: &Path) -> bool {
    ["pyproject.toml", "setup.cfg", "tox.ini", "pytest.ini"]
        .iter()
        .any(|f| fs::read_to_string(root.join(f)).is_ok_and(|t| t.contains("pytest")))
}

/// Whether a folder of this name holds the code of others, or what a build made.
pub fn is_foreign(name: &str) -> bool {
    NOT_OURS.contains(&name)
}

const NOT_OURS: &[&str] = &[
    "node_modules",
    "site-packages",
    "dist-packages",
    "venv",
    "env",
    "virtualenv",
    "vendor",
    "vendored",
    "_vendor",
    "_vendored",
    "third_party",
    "third-party",
    "thirdparty",
    "3rdparty",
    "extern",
    "external",
    "externals",
    "deps",
    "build",
    "dist",
    "target",
    "__pycache__",
];

/// How many files and folders are looked at. Projects without a check pay for this at every start.
const MOST_SEEN: usize = 20_000;

/// Whether there are tests for pytest anywhere below the root that belong to the project. What git ignores
/// and hidden folders do not count. Unittest finds tests in deeper folders only if each one is a package, and
/// says that all is well when it finds none, so its tests alone are no reason for a check here.
fn deep_pytest(root: &Path) -> bool {
    let ours = |e: &ignore::DirEntry| {
        let folder = e.depth() > 0 && e.file_type().is_some_and(|t| t.is_dir());
        // Another repository, or an environment for Python with a name of its own.
        let foreign = || [".git", "pyvenv.cfg", "conda-meta"].iter().any(|f| e.path().join(f).exists());
        !folder || !NOT_OURS.contains(&&*e.file_name().to_string_lossy()) && !foreign()
    };
    // Where tests usually are comes first, so that the limit rarely matters.
    let place = |n: &std::ffi::OsStr| {
        let n = n.to_string_lossy();
        (!(n == "conftest.py" || n.starts_with("test")), n != "src")
    };
    let all = WalkBuilder::new(root)
        .require_git(false)
        .max_depth(Some(12))
        .sort_by_file_name(move |a, b| place(a).cmp(&place(b)).then_with(|| a.cmp(b)))
        .filter_entry(ours)
        .build();
    let mut named = pytest_settings(root) || pytest_list(root).is_some();
    let (mut tests, mut read) = (false, 0);
    for e in all.take(MOST_SEEN).flatten().filter(|e| e.file_type().is_some_and(|t| t.is_file())) {
        let name = e.file_name().to_string_lossy();
        // The names that pytest itself looks for.
        let test = name.ends_with("_test.py") || name.starts_with("test_") && name.ends_with(".py");
        if name == "conftest.py" {
            named = true;
        } else if test && read < 200 && e.metadata().is_ok_and(|m| m.len() < 1 << 20) {
            read += 1;
            let text = fs::read_to_string(e.path()).unwrap_or_default();
            // Pytest ends with an error when a file with such a name has no tests.
            tests |= text
                .lines()
                .map(str::trim_start)
                .any(|l| ["def test", "async def test", "class Test"].iter().any(|t| l.starts_with(t)));
            named |= text.contains("pytest") || text.lines().any(only_pytest);
        }
        if tests && named {
            return true;
        }
    }
    false
}
