//! Hooks: the user's own programs that run at fixed moments. Each gets one JSON object on stdin and may
//! answer with another. The format is the one of the Agent Plugins specification.

use crate::sandbox::{self, Limits};
use crate::shell;
use crate::text::{head, one_line};
use regex::Regex;
use serde_json::{Value, json};
use std::path::{Path, PathBuf};
use std::process::Command;
use std::sync::Mutex;
use std::time::Duration;
use touchdown_models::Cancel;

pub const EVENTS: &[&str] = &["SessionStart", "UserPromptSubmit", "PreToolUse", "PostToolUse", "Stop"];

#[derive(Clone, Debug)]
pub struct Hook {
    pub event: String,
    /// Only for these tools.
    matcher: Option<Regex>,
    pub argv: Vec<String>,
    folder: PathBuf,
    /// A project's hooks never leave the sandbox. The user's own do.
    boxed: bool,
}

impl Hook {
    pub fn line(&self) -> String {
        self.argv.join(" ")
    }
}

/// What the hooks of one moment said together.
#[derive(Debug, Default, PartialEq)]
pub struct Said {
    pub context: String,
    /// The step must not happen.
    pub deny: Option<String>,
    /// The agent should go on working.
    pub go_on: Option<String>,
    /// Programs that failed, for the user to see.
    pub failed: Vec<String>,
}

/// Reads `hooks.json`. `boxed` for hooks that came with a project.
pub fn read(path: &Path, boxed: bool) -> crate::Result<Vec<Hook>> {
    let Ok(text) = std::fs::read_to_string(path) else { return Ok(vec![]) };
    let wrong = |m: String| format!("{} has a mistake: {m}", path.display());
    let v: Value = serde_json::from_str(&text).map_err(|e| wrong(e.to_string()))?;
    let folder = path.parent().unwrap_or(Path::new("/"));
    let root = folder.to_string_lossy();
    let mut out = vec![];
    for (event, list) in v["hooks"].as_object().into_iter().flatten() {
        if !EVENTS.contains(&event.as_str()) {
            return Err(wrong(format!("there is no moment called `{event}`. Known: {}", EVENTS.join(", "))));
        }
        for h in list.as_array().into_iter().flatten() {
            let command =
                h["command"].as_str().ok_or_else(|| wrong(format!("a {event} hook has no `command`")))?;
            let fill = |s: &str| s.replace("${PLUGIN_ROOT}", &root);
            let command = fill(command);
            let local = folder.join(&command);
            let command =
                if command.contains('/') && local.is_file() { local.display().to_string() } else { command };
            let mut argv = vec![command];
            argv.extend(h["args"].as_array().into_iter().flatten().filter_map(|a| a.as_str()).map(fill));
            let matcher = match h["matcher"].as_str().filter(|m| !m.is_empty() && *m != "*") {
                Some(m) => Some(Regex::new(&format!("^(?:{m})$")).map_err(|e| wrong(e.to_string()))?),
                None => None,
            };
            out.push(Hook { event: event.clone(), matcher, argv, folder: folder.into(), boxed });
        }
    }
    Ok(out)
}

#[derive(Default)]
pub struct Hooks {
    pub list: Vec<Hook>,
    pub session: Mutex<String>,
    pub root: PathBuf,
}

impl Hooks {
    pub fn has(&self, event: &str) -> bool {
        self.list.iter().any(|h| h.event == event)
    }

    /// Runs every hook of this moment, one after the other, and stops at the first refusal.
    pub fn run(&self, event: &str, more: Value, cancel: &Cancel) -> Said {
        let mut said = Said::default();
        let tool = more["tool_name"].as_str().unwrap_or("").to_string();
        let mut input =
            json!({"hook_event_name": event, "session_id": *self.session.lock().unwrap(), "cwd": self.root});
        if let (Some(i), Value::Object(m)) = (input.as_object_mut(), more) {
            i.extend(m);
        }
        let input = input.to_string();
        for h in self.list.iter().filter(|h| h.event == event) {
            if h.matcher.as_ref().is_some_and(|m| !m.is_match(&tool)) {
                continue;
            }
            match self.one(h, &input, cancel) {
                Ok(v) => {
                    let why = || v["reason"].as_str().filter(|r| !r.is_empty()).unwrap_or("no reason given");
                    if let Some(c) = v["additional_context"].as_str().filter(|c| !c.trim().is_empty()) {
                        said.context += &format!("{}\n", head(c.trim(), 10_000));
                    }
                    match v["decision"].as_str() {
                        Some("deny" | "block") if event != "PostToolUse" && event != "SessionStart" => {
                            // In a Stop hook, blocking the end means going on.
                            let to = if event == "Stop" { &mut said.go_on } else { &mut said.deny };
                            *to = Some(why().into());
                            return said;
                        }
                        Some("continue") if event == "Stop" => {
                            said.go_on = Some(why().into());
                            return said;
                        }
                        // "allow" changes nothing: Touchdown's own safety always has the last word.
                        _ => {}
                    }
                }
                Err(e) => {
                    said.failed.push(format!("The {event} hook `{}` failed: {e}", one_line(&h.line(), 60)))
                }
            }
        }
        said
    }

    fn one(&self, h: &Hook, input: &str, cancel: &Cancel) -> crate::Result<Value> {
        let mut cmd = if h.boxed {
            sandbox::wrap(&h.argv, &Limits::project(&self.root, false, false))
                .filter(|_| sandbox::available())
                .ok_or("a project's hooks need a sandbox, and this computer has none")?
        } else {
            let mut c = Command::new(&h.argv[0]);
            c.args(&h.argv[1..]);
            c
        };
        cmd.current_dir(&self.root).env("PLUGIN_ROOT", &h.folder);
        for (k, _) in std::env::vars_os().filter(|(k, _)| crate::redact::secret_env(&k.to_string_lossy())) {
            cmd.env_remove(k);
        }
        let o =
            shell::run(cmd, Some(input.as_bytes().to_vec()), Duration::from_secs(30), cancel, &mut |_| {})
                .map_err(|e| e.to_string())?;
        let text = o.text.trim();
        match o.code {
            Some(0) if text.is_empty() => Ok(Value::Null),
            // Anything printed around the answer is ignored.
            Some(0) => Ok(serde_json::from_str(text)
                .ok()
                .or_else(|| text.lines().rev().find_map(|l| serde_json::from_str(l).ok()))
                .unwrap_or(Value::Null)),
            // The habit of other agents: exit code 2 refuses, with the reason as text.
            Some(2) => Ok(json!({"decision": "deny", "reason": head(text, 1000)})),
            Some(c) => Err(format!("exit code {c}. {}", one_line(text, 200))),
            None if o.timed_out => Err("it took longer than 30 seconds".into()),
            None => Err("stopped".into()),
        }
    }
}
