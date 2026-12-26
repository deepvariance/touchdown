//! The program as an editor starts it.

use std::process::{Command, Stdio};

/// Editors append `login` to `touchdown acp`. That must sign in, not wait as a server.
#[test]
fn an_editor_can_sign_in() {
    let home = std::env::temp_dir().join(format!("td-editor-{}", std::process::id()));
    let out = |args: &[&str]| {
        let o = Command::new(env!("CARGO_BIN_EXE_touchdown"))
            .args(args)
            .env("TOUCHDOWN_HOME", &home)
            .stdin(Stdio::null())
            .output()
            .unwrap();
        (o.status.success(), String::from_utf8_lossy(&o.stderr).to_string())
    };
    // Nothing listens on port 1, so signing in fails, and says so.
    let (good, said) = out(&["acp", "login", "ollama", "--url", "http://127.0.0.1:1/v1"]);
    assert!(!good && said.contains("Nothing answers"), "{said}");
    // Without `login` it is still the server, which ends when the editor goes away.
    assert!(out(&["acp"]).0);
    let _ = std::fs::remove_dir_all(&home);
}
