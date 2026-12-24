//! The promises in docs/promises.md. Each has a test here, so that breaking one breaks the build.

mod common;
use common::*;
use serde_json::json;
use std::collections::BTreeSet;
use std::fs;
use std::path::Path;
use std::time::Duration;
use touchdown_core::{Agent, Event, Options, Outcome, ui::Silent};
use touchdown_models::Cancel;
use touchdown_models::fake::Answer as Reply;

/// Promise 1. Nothing keeps running.
#[test]
fn programs_that_a_command_leaves_behind_are_stopped() {
    let left = "(sleep 1; echo x > left.txt) >/dev/null 2>&1 & nohup sh -c 'sleep 1; echo x > left2.txt' >/dev/null 2>&1 & echo started";
    let b = Bed::script(
        &[("a.txt", "x")],
        vec![Reply::call("shell", json!({"command": left})), Reply::text("ok")],
    );
    b.agent().turn("start it").unwrap();
    assert!(b.tool_results()[0].contains("started"));
    std::thread::sleep(Duration::from_millis(1800));
    assert!(!b.project.join("left.txt").exists() && !b.project.join("left2.txt").exists());
}

fn sources(dir: &Path, out: &mut Vec<(String, String)>) {
    for e in fs::read_dir(dir).unwrap().flatten() {
        let p = e.path();
        if p.is_dir() {
            sources(&p, out);
        } else if p.extension().is_some_and(|x| x == "rs") && !p.ends_with("fake.rs") {
            let text = fs::read_to_string(&p).unwrap();
            let code = text.split("#[cfg(test)]").next().unwrap().to_string();
            out.push((p.display().to_string(), code));
        }
    }
}

/// Promise 2. No data collection: these are all the places on the internet that the program knows. Every one is
/// used only for something the user set up or asked for.
#[test]
fn the_program_knows_only_these_addresses() {
    let allowed: BTreeSet<&str> = ALLOWED.iter().copied().collect();
    let mut all = vec![];
    for c in fs::read_dir(Path::new(env!("CARGO_MANIFEST_DIR")).join("..")).unwrap().flatten() {
        sources(&c.path().join("src"), &mut all);
    }
    assert!(all.len() > 30);
    let re = regex::Regex::new(r"https?://([A-Za-z0-9.-]+)").unwrap();
    for (file, code) in &all {
        for line in code.lines().filter(|l| !l.trim_start().starts_with("//")) {
            for c in re.captures_iter(line) {
                let host = c[1].trim_end_matches('.');
                assert!(allowed.contains(host), "{file} names a new address: {host}");
            }
        }
    }
}

const ALLOWED: &[&str] = &[
    "127.0.0.1",
    "aistudio.google.com",
    "api-dashboard.search.brave.com",
    "api.anthropic.com",
    "api.deepseek.com",
    "api.exa.ai",
    "api.groq.com",
    "api.mistral.ai",
    "api.openai.com",
    "api.search.brave.com",
    "api.tavily.com",
    "api.tensorfactory.ai",
    "api.x.ai",
    "app.tavily.com",
    "auth.openai.com",
    "chatgpt.com",
    "console.anthropic.com",
    "console.groq.com",
    "console.mistral.ai",
    "console.x.ai",
    "dashboard.exa.ai",
    "generativelanguage.googleapis.com",
    "github.com",
    "localhost",
    "models.example.com",
    "openrouter.ai",
    "platform.deepseek.com",
    "platform.openai.com",
    "tensorfactory.ai",
];

/// Promise 3. No identity in web requests.
#[test]
fn a_web_page_learns_nothing_about_the_user() {
    let (page, seen) = site("<p>hello</p>");
    let b = Bed::script(
        &[("a.txt", "x")],
        vec![Reply::call("read_web", json!({"url": page})), Reply::text("ok")],
    );
    git(&b.project, &["config", "user.name", "Robin Example"]);
    git(&b.project, &["config", "user.email", "robin@private.example"]);
    b.agent().turn(&format!("read {page}")).unwrap();
    let sent = seen.lock().unwrap().join("\n").to_lowercase();
    assert!(sent.starts_with("get / "), "{sent}");
    let names: BTreeSet<&str> = sent.lines().skip(1).filter_map(|l| l.split_once(':')).map(|x| x.0).collect();
    let plain = ["accept", "accept-encoding", "host", "user-agent"];
    assert!(names.iter().all(|n| plain.contains(n)), "{names:?}");
    let agent = sent.lines().find(|l| l.starts_with("user-agent")).unwrap();
    assert_eq!(agent, concat!("user-agent: touchdown/", env!("CARGO_PKG_VERSION")));
    // The model is not told either, so it cannot pass it on.
    let told = b.chats()[0].to_string();
    assert!(!told.contains("Robin Example") && !told.contains("robin@private"));
}

/// Promise 4. A question to the user is answered by the user, or not at all.
#[test]
fn nobody_answers_for_the_user() {
    let push =
        || vec![Reply::call("shell", json!({"command": "git push origin main"})), Reply::text("Not pushed.")];
    let b = Bed::script(&[("a.txt", "x")], push());
    // As in a script, where nobody can be asked.
    let mut a = Agent::new(
        b.router.clone(),
        std::sync::Arc::new(Silent),
        Cancel::default(),
        Options::new(&b.project),
    )
    .unwrap();
    assert_eq!(a.turn("push it").unwrap(), Outcome::Finished);
    assert!(b.tool_results()[0].contains("said no"), "{:?}", b.tool_results());
    // And the second model is never asked in the user's place.
    assert_eq!(b.chats().len(), 2);
    let b = Bed::script(&[("a.txt", "x")], push());
    b.agent().turn("push it").unwrap();
    assert_eq!(b.ui.asked.lock().unwrap().len(), 1);
    assert_eq!(b.chats().len(), 2);
}

/// Promise 5. No ads: the model is never told to mention a product, and nothing is added to commits.
#[test]
fn no_advertising() {
    let commit = "git add a.txt && git commit -q -m 'Change a'";
    let b = Bed::script(
        &[("a.txt", "x")],
        vec![Reply::call("shell", json!({"command": commit})), Reply::text("ok")],
    );
    b.agent().turn("commit it").unwrap();
    assert_eq!(git(&b.project, &["log", "-1", "--format=%an|%B"]).trim(), "t|Change a");
    let told = b.chats()[0].to_string().to_lowercase();
    for word in ["co-authored", "generated with", "tensorfactory.ai", "upgrade", "sponsor"] {
        assert!(!told.contains(word), "{word}");
    }
    let said = b.ui.events.lock().unwrap();
    assert!(!said.iter().any(|e| matches!(e, Event::Notice(n) if n.contains("http"))));
}
