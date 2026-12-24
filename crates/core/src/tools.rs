//! The tools a model can call. The list is fixed for a whole session so it can be cached.

use crate::agent::Lead;
use crate::checkpoint::Checkpoints;
use crate::config::Mode;
use crate::diff::{DiffLine, counts, diff};
use crate::edit::{loose_replace, not_found, places};
use crate::hooks::Hooks;
use crate::redact::{Redactor, is_secret_file, secret_env};
use crate::results::{Check, Checked};
use crate::router::{Level, Router};
use crate::rules::{Decision, Protected, Rules};
use crate::safety::{self, Verdict, real_path};
use crate::sandbox::{self, Limits};
use crate::skills::Skill;
use crate::text::{middle_cut, one_line, some};
use crate::ui::{Answer, Change, Event, Question, Ui};
use crate::{Result, fetch, mcp, parallel, plugins, prompt, shell};
use regex::RegexBuilder;
use serde_json::{Value, json};
use std::collections::{BTreeSet, HashMap, HashSet};
use std::fs;
use std::path::{Path, PathBuf};
use std::process::Command;
use std::sync::atomic::{AtomicBool, AtomicU32, AtomicU64, Ordering};
use std::sync::{Arc, Mutex, RwLock};
use std::time::{Duration, Instant};
use touchdown_brain::Brain;
use touchdown_models::media::{MediaRequest, base64, estimate, frame, sniff};
use touchdown_models::web::{self, Page};
use touchdown_models::{Cancel, Image, Kind, Message, Request, ToolCall, ToolSpec};

const MAX_OUTPUT: usize = 30_000;
/// A whole check that is faster than this may run again just to look for flaky tests.
const QUICK: Duration = Duration::from_secs(20);

/// How the edit tools left a file.
struct Wrote {
    /// Its content before the first edit, as a hash. `None` if there was no file.
    first: Option<u64>,
    last: u64,
    /// Nobody else wrote to it between the edits.
    alone: bool,
}

pub struct Tools {
    pub root: PathBuf,
    pub brain: Mutex<Brain>,
    pub router: Arc<Router>,
    pub redactor: Redactor,
    pub ui: Arc<dyn Ui>,
    pub cancel: Cancel,
    /// Shared with helpers.
    pub mode: Arc<RwLock<Mode>>,
    /// Can grow during a session.
    skills: RwLock<Vec<Skill>>,
    pub servers: Vec<mcp::Server>,
    pub plugins: Vec<plugins::Plugin>,
    pub check: Option<String>,
    /// The check only builds the project, because it has no tests.
    pub builds: bool,
    pub undo: Option<Arc<Checkpoints>>,
    pub specs: Vec<ToolSpec>,
    /// What the user asked for in this turn; the judge sees this and nothing the model read.
    pub request: Mutex<String>,
    /// Files that tools changed in this conversation.
    pub touched: Mutex<BTreeSet<String>>,
    /// What the edit tools wrote in this turn, or since the second look sent the work back.
    wrote: Mutex<HashMap<String, Wrote>>,
    /// The last run of the check in this conversation, and whether files changed since.
    pub last_check: Mutex<Option<Checked>>,
    /// Counted for the log.
    pub tally: Mutex<Tally>,
    /// Set by edits, cleared when the check passes.
    pub unchecked: AtomicBool,
    /// Helpers were held back because two had the same job. The next try goes through.
    same_job: AtomicBool,
    /// The model ran the check itself and it passed.
    pub self_checked: AtomicBool,
    /// The tests that failed for these files, by their id in the undo store.
    runs: Mutex<HashMap<String, Vec<String>>>,
    /// Tests that failed twice in this turn, so a third look is a waste of time.
    pub confirmed: Mutex<HashSet<String>>,
    pub refused: AtomicU32,
    pub hooks: Hooks,
    /// In a helper: the user's own words to the agent that started it.
    pub lead: Option<String>,
    /// The model or preset of the agent, for its helpers.
    pub choice: Mutex<String>,
    pub(crate) rules: Rules,
    protected: Protected,
    /// `protected` as places on disk, for the sandbox.
    locked: Vec<PathBuf>,
    /// Addresses the search service returned; the agent may open exactly these.
    found: Mutex<HashSet<String>>,
    seen: Mutex<HashMap<PathBuf, u64>>,
    /// Parts of files that are in the conversation word for word: file, first line, number of lines.
    shown: Mutex<HashMap<(PathBuf, usize, usize), u64>>,
    /// Problems that the quick check after edits has reported. `None` before its first run.
    problems: Mutex<Option<HashSet<String>>>,
    /// How many seconds the whole check took last time.
    whole: Mutex<f64>,
    always: Mutex<HashSet<String>>,
    /// The user's own folder, if `root` is a copy of it.
    base: PathBuf,
    /// Commands can run in a sandbox.
    pub(crate) boxed: bool,
    /// The user's answer to running the check without one.
    open_check: Mutex<Option<bool>>,
    /// The conversation contains text from web pages or tool servers.
    pub outside: AtomicBool,
    pub(crate) next_id: AtomicU64,
}

/// What this request did so far.
#[derive(Clone, Copy, Debug, Default)]
pub struct Tally {
    pub edits: u32,
    pub failed_edits: u32,
    pub checks: u32,
    pub check_time: Duration,
}

#[derive(Default)]
pub struct Done {
    pub text: String,
    pub ok: bool,
    pub images: Vec<Image>,
}

/// The helpers in a call of `start_agents`. Some models send lists as text.
fn entries(a: &Value) -> Vec<Value> {
    let v = &a["agents"];
    let list = v.as_str().and_then(|s| serde_json::from_str(s).ok()).unwrap_or(v.clone());
    list.as_array().cloned().unwrap_or_default()
}

fn names(a: &Value) -> Vec<String> {
    entries(a).iter().map(|v| one_line(v["name"].as_str().unwrap_or("?"), 24)).collect()
}

/// What a tool returns: text for the model, and what the user sees.
struct Out {
    text: String,
    summary: String,
    diff: Vec<DiffLine>,
    images: Vec<Image>,
    change: Option<Arc<Change>>,
}

fn out(text: impl Into<String>, summary: impl Into<String>) -> Result<Out> {
    Ok(Out { text: text.into(), summary: summary.into(), diff: vec![], images: vec![], change: None })
}

/// Text for people, which cannot break a build.
pub fn is_prose(p: &Path) -> bool {
    p.extension().is_some_and(|e| e == "md" || e == "txt")
}

fn hash(b: &[u8]) -> u64 {
    use std::hash::{DefaultHasher, Hasher};
    let mut h = DefaultHasher::new();
    h.write(b);
    h.finish()
}

fn text_arg<'a>(a: &'a Value, k: &str) -> Result<&'a str> {
    a[k].as_str().ok_or_else(|| format!("`{k}` is missing"))
}

fn number(a: &Value, k: &str) -> Option<u64> {
    // Some models send numbers as text.
    a[k].as_u64().or_else(|| a[k].as_f64().map(|f| f as u64)).or_else(|| a[k].as_str()?.parse().ok())
}

fn truthy(a: &Value, k: &str) -> bool {
    a[k] == true || a[k] == "true"
}

pub fn specs(
    media: bool,
    search: bool,
    crew: bool,
    servers: &[mcp::Server],
    plugins: &[plugins::Plugin],
    helper: bool,
) -> Vec<ToolSpec> {
    let tool = |name: &str, description: &str, props: Value, required: &[&str]| ToolSpec {
        name: name.into(),
        description: description.into(),
        schema: json!({"type": "object", "properties": props, "required": required}),
    };
    let s = |d: &str| json!({"type": "string", "description": d});
    let n = |d: &str| json!({"type": "integer", "description": d});
    let b = |d: &str| json!({"type": "boolean", "description": d});
    let mut v = vec![
        tool(
            "read_file",
            "Read a text file or image. Lines are numbered; the numbers are not part of the file.",
            json!({"path": s("Path in the project"), "offset": n("First line, from 1"), "limit": n("Number of lines, 2000 if left out")}),
            &["path"],
        ),
        tool(
            "edit_file",
            "Replace text in a file. `old` must match the file exactly, including spaces, and appear once unless `all` is true. Include a few lines around the change to make it unique.",
            json!({"path": s("Path in the project"), "old": s("Exact text to replace"), "new": s("Text to put there"), "all": b("Replace every match")}),
            &["path", "old", "new"],
        ),
        tool(
            "write_file",
            "Create a file, or replace a whole file you have read.",
            json!({"path": s("Path in the project"), "content": s("The complete file")}),
            &["path", "content"],
        ),
        tool(
            "shell",
            "Run a shell command in the project folder: tests, builds, git, scripts. Programs left in the background are stopped when the command ends.",
            json!({"command": s("The command"), "timeout": n("Seconds, 120 if left out, at most 1200"), "network": b("Needs the internet, for example to install packages")}),
            &["command"],
        ),
        tool(
            "search",
            "Search file contents with a regular expression. Returns path:line: text.",
            json!({"pattern": s("Regular expression"), "path": s("Folder or file to search"), "glob": s("Only files like *.ts"), "ignore_case": b("Ignore upper and lower case")}),
            &["pattern"],
        ),
        tool(
            "list_files",
            "List files, newest change first. Skips what git ignores.",
            json!({"path": s("Folder"), "glob": s("Only files like **/*.test.ts")}),
            &[],
        ),
        tool(
            "find_symbol",
            "Find where a function, class or name is defined and used. Faster and more exact than search for names.",
            json!({"name": s("The name")}),
            &["name"],
        ),
        tool(
            "remember",
            "Save one lasting fact for future sessions: a decision, a habit of the user, or a lesson about this project.",
            json!({"note": s("One sentence")}),
            &["note"],
        ),
        tool(
            "read_web",
            "Read a public web page as text, for example documentation.",
            json!({"url": s("Full address"), "offset": n("Character to continue from, for a long page")}),
            &["url"],
        ),
    ];
    if search {
        v.push(tool(
            "search_web",
            "Search the web. Returns titles, addresses and short texts; open the useful ones with read_web.",
            json!({"query": s("What to look for. Never include code, names or data of this project")}),
            &["query"],
        ));
    }
    if crew {
        v.push(tool(
            "start_agents",
            "Start 2 to 8 helper agents that work at the same time, each in its own copy of the project. Returns when all are done, with their work combined, checked and placed in the project folder, not committed. A helper sees nothing of this conversation, so say in each task what the user wants for that part, in the user's own words where possible, and which files it is about. Two to five sentences are enough: helpers read the project themselves and decide the details like you would. Add no requirements that the user did not ask for. Give paths from the project folder, never full paths. Give no two helpers the same file. Small things that all of them need, do yourself first.",
            json!({"agents": {"type": "array", "description": "One entry for each helper", "items": {"type": "object",
                "properties": {"name": s("One or two short words, such as login"), "task": s("The complete task")},
                "required": ["name", "task"]}}}),
            &["agents"],
        ));
    }
    // Always there, because a skill can be added at any moment.
    v.push(tool(
        "skill",
        "Load the instructions of a skill, by the names listed in your instructions or in a later note.",
        json!({"name": s("Skill name"), "arguments": s("What to use it on")}),
        &["name"],
    ));
    if !helper {
        v.push(tool(
            "add_skill",
            "Add a skill for the user, who is asked first. It can be used at once. Use this whenever the user gives a link or an install line for a skill; never run `npx skills` in the shell. To make a new skill, write a folder with a SKILL.md (a head with name and description, then the instructions) and give that folder.",
            json!({"source": s("GitHub link, owner/repo, `npx skills add` line, or folder"),
                "names": {"type": "array", "items": {"type": "string"}, "description": "Only these skills, if there are several"}}),
            &["source"],
        ));
    }
    if media {
        v.push(tool("create_media", "Make an image, a 4 or 5 second video, speech or music and save it in the project. Costs money: make only what is needed. With kind `transcript`, returns the text of an audio file.",
            json!({"kind": {"type": "string", "enum": ["image", "video", "speech", "music", "transcript"]},
                "prompt": s("What to make in plain words; for speech, the words to say; for music, style tags"),
                "path": s("Where to save it"), "size": s("Shape or size such as 16:9 or 1024x1024"),
                "input": s("Path of an image to edit or animate, or audio to transcribe"),
                "seconds": n("Length of video or music"), "lyrics": s("Song words with [verse] and [chorus]; leave out for instrumental"),
                "voice": s("Voice name for speech"), "model": s("Model id, if the user asked for one")}), &["kind"]));
    }
    for srv in servers {
        v.extend(
            srv.tools.iter().map(|t| ToolSpec { name: full_name("mcp", &srv.name, &t.name), ..t.clone() }),
        );
    }
    for p in plugins.iter().filter(|p| p.accepted) {
        v.extend(
            p.tools.iter().map(|t| ToolSpec { name: full_name("plugin", &p.name, &t.name), ..t.clone() }),
        );
    }
    v
}

fn full_name(kind: &str, owner: &str, tool: &str) -> String {
    let clean: String =
        tool.chars().map(|c| if c.is_ascii_alphanumeric() || c == '-' { c } else { '_' }).collect();
    // Providers allow at most 64 characters.
    crate::text::head(&format!("{kind}__{owner}__{clean}"), 64).to_string()
}

pub struct Setup {
    pub root: PathBuf,
    pub brain: Brain,
    pub router: Arc<Router>,
    pub redactor: Redactor,
    pub ui: Arc<dyn Ui>,
    pub cancel: Cancel,
    pub mode: Arc<RwLock<Mode>>,
    pub crew: bool,
    pub lead: Option<String>,
    pub skills: Vec<Skill>,
    pub servers: Vec<mcp::Server>,
    pub plugins: Vec<plugins::Plugin>,
    pub check: Option<String>,
    pub builds: bool,
    pub undo: Option<Arc<Checkpoints>>,
    pub media: bool,
    pub hooks: Hooks,
    pub rules: Rules,
    pub base: PathBuf,
    pub boxed: bool,
    pub outside: bool,
}

/// Tools whose answers were written by people the user may not know.
pub(crate) fn from_outside(tool: &str) -> bool {
    matches!(tool, "read_web" | "search_web") || tool.starts_with("mcp__")
}

/// How a command runs.
#[derive(Clone, Copy, Default)]
struct How {
    boxed: bool,
    network: bool,
    /// May write to the project's `.git` folder.
    git: bool,
    /// Gets the user's keys. Only for what the user approved to run in their own name.
    keys: bool,
}

impl Tools {
    pub fn new(s: Setup) -> Result<Tools> {
        let protected = Protected::new(&s.root, &s.rules.protect)?;
        let locked = protected.list(&s.rules.protect, s.brain.map().paths());
        let last = Checked::load(s.brain.dir());
        let whole = last.as_ref().map_or(0.0, |c| c.seconds);
        let runs = last.and_then(|c| Some((c.tree?, c.failed))).into_iter().collect();
        Ok(Tools {
            specs: specs(
                s.media,
                s.router.search_service().is_some(),
                s.crew,
                &s.servers,
                &s.plugins,
                s.lead.is_some(),
            ),
            root: s.root,
            brain: Mutex::new(s.brain),
            router: s.router,
            redactor: s.redactor,
            ui: s.ui,
            cancel: s.cancel,
            mode: s.mode,
            lead: s.lead,
            choice: Default::default(),
            skills: RwLock::new(s.skills),
            servers: s.servers,
            plugins: s.plugins,
            check: s.check,
            builds: s.builds,
            undo: s.undo,
            request: Default::default(),
            unchecked: Default::default(),
            same_job: Default::default(),
            touched: Default::default(),
            wrote: Default::default(),
            last_check: Default::default(),
            tally: Default::default(),
            self_checked: Default::default(),
            runs: Mutex::new(runs),
            confirmed: Default::default(),
            refused: Default::default(),
            hooks: s.hooks,
            rules: s.rules,
            protected,
            locked,
            found: Default::default(),
            seen: Default::default(),
            shown: Default::default(),
            problems: Default::default(),
            whole: whole.into(),
            always: Default::default(),
            base: s.base,
            boxed: s.boxed,
            open_check: Default::default(),
            outside: s.outside.into(),
            next_id: AtomicU64::new(1),
        })
    }

    /// Runs the calls of one answer: neighbours that only read run together, the rest in order.
    pub fn run_all(&self, calls: &[ToolCall], before_change: &mut dyn FnMut()) -> Vec<Done> {
        let mut results = Vec::with_capacity(calls.len());
        let mut i = 0;
        while i < calls.len() {
            let reads = calls[i..].iter().take_while(|c| self.only_reads(&c.name)).count();
            if reads > 1 {
                let group = &calls[i..i + reads.min(8)];
                results.extend(std::thread::scope(|s| {
                    let jobs: Vec<_> = group.iter().map(|c| s.spawn(|| self.run(c))).collect();
                    jobs.into_iter()
                        .map(|j| {
                            j.join().unwrap_or_else(|_| Done {
                                text: "The tool crashed.".into(),
                                ..Default::default()
                            })
                        })
                        .collect::<Vec<_>>()
                }));
                i += group.len();
            } else {
                if reads == 0 {
                    before_change();
                }
                results.push(self.run(&calls[i]));
                i += 1;
            }
        }
        let edited =
            |(c, d): &(&ToolCall, &Done)| d.ok && matches!(c.name.as_str(), "edit_file" | "write_file");
        if let Some(at) = calls.iter().zip(&results).rposition(|x| edited(&x))
            && let Some(new) = self.quick_problems()
        {
            results[at].text += &new;
        }
        results
    }

    /// Runs the user's quick check after edits, if there is one. Returns only problems that are new.
    fn quick_problems(&self) -> Option<String> {
        let set = self.router.config.read().unwrap().edit_check.clone();
        let line = match set.as_str() {
            "" => return None,
            "auto" => crate::results::quick(&self.root)?.to_string(),
            l => l.to_string(),
        };
        if !self.boxed || self.cancel.is_stopped() {
            return None;
        }
        let id = self.next_id.fetch_add(1, Ordering::Relaxed);
        let o = self.execute(id, &line, How { boxed: true, ..How::default() }, 30).ok()?;
        if o.timed_out {
            return None;
        }
        let all = if o.code == Some(0) { vec![] } else { crate::results::problems(&shell::plain(&o.text)) };
        let mut known = self.problems.lock().unwrap();
        let title = match &*known {
            Some(_) => "New problems found by a quick check:",
            None => {
                "Problems that a quick check finds in the changed files. Some may be older than your change:"
            }
        };
        let touched = self.touched.lock().unwrap();
        let new: Vec<&String> = all
            .iter()
            .filter(|(bare, full)| match &*known {
                Some(k) => !k.contains(bare),
                // Nobody knows what was wrong before the first edit, so only the edited files count.
                None => touched.iter().any(|t| full.contains(t.as_str())),
            })
            .map(|x| &x.1)
            .take(10)
            .collect();
        let text = new.into_iter().cloned().collect::<Vec<_>>().join("\n");
        *known = Some(all.into_iter().map(|x| x.0).collect());
        (!text.is_empty()).then(|| format!("\n({title})\n{}", self.redactor.clean(&text)))
    }

    /// Forgets what belongs to one turn.
    pub(crate) fn new_turn(&self) {
        self.same_job.store(false, Ordering::Relaxed);
        self.forget_writes();
    }

    /// From here on, `only_ours` counts anew.
    pub(crate) fn forget_writes(&self) {
        self.wrote.lock().unwrap().clear();
    }

    /// Whether nobody but the edit tools changed this file since `then`: no command, no helper, no user.
    pub(crate) fn only_ours(&self, undo: &Checkpoints, then: &str, path: &str) -> bool {
        let wrote = self.wrote.lock().unwrap();
        let Some(w) = wrote.get(path) else { return false };
        let now = fs::read(self.root.join(path)).ok().map(|b| hash(&b));
        w.alone && now == Some(w.last) && undo.content(then, path).map(|b| hash(&b)) == w.first
    }

    /// The conversation lost some of its text, so a file must be sent again when it is asked for.
    pub fn forget_reads(&self) {
        self.shown.lock().unwrap().clear();
    }

    fn only_reads(&self, name: &str) -> bool {
        matches!(
            name,
            "read_file" | "search" | "list_files" | "find_symbol" | "skill" | "read_web" | "search_web"
        )
    }

    pub fn run(&self, call: &ToolCall) -> Done {
        let id = self.next_id.fetch_add(1, Ordering::Relaxed);
        let args: Value = match serde_json::from_str::<Value>(&call.arguments) {
            Ok(v @ Value::Object(_)) => v,
            _ => {
                return Done {
                    text: "Error: the arguments were not valid JSON, or were cut off. Try again; split very long content into smaller edits.".into(),
                    ..Default::default()
                };
            }
        };
        let title = self.redactor.clean(&self.title(&call.name, &args));
        let path = args["path"].as_str().map(String::from);
        self.ui.event(Event::ToolStart { id, title: title.clone(), name: call.name.clone(), path });
        let mut result = if self.cancel.is_stopped() {
            Err("Stopped by the user.".into())
        } else {
            self.hook_before(call, &args).and_then(|_| self.dispatch(id, &call.name, &args))
        };
        if matches!(call.name.as_str(), "edit_file" | "write_file") {
            let mut t = self.tally.lock().unwrap();
            t.edits += 1;
            t.failed_edits += result.is_err() as u32;
        }
        let added = self.hook_after(call, &args, &result);
        if !added.is_empty() {
            let text = match &mut result {
                Ok(o) => &mut o.text,
                Err(e) => e,
            };
            *text += &format!("\n(From a hook.) {added}");
        }
        let (ok, o) = match result {
            Ok(o) => (true, o),
            Err(e) => (
                false,
                Out {
                    summary: one_line(&e, 160),
                    text: format!("Error: {e}"),
                    diff: vec![],
                    images: vec![],
                    change: None,
                },
            ),
        };
        let clean = |s: &str| self.redactor.clean(s);
        let diff = o.diff.into_iter().map(|d| DiffLine { text: clean(&d.text), ..d }).collect();
        let text = clean(&middle_cut(&o.text, MAX_OUTPUT * 2));
        self.ui.event(Event::ToolEnd {
            id,
            title,
            ok,
            summary: clean(&o.summary),
            diff,
            output: text.clone(),
            change: o.change,
        });
        Done { text, ok, images: o.images }
    }

    fn hook_input(&self, call: &ToolCall, args: &Value) -> Value {
        json!({"tool_use_id": call.id, "tool_name": call.name, "tool_input": args})
    }

    pub fn hook_failures(&self, failed: Vec<String>) {
        failed.into_iter().for_each(|f| self.ui.event(Event::Notice(self.redactor.clean(&f))));
    }

    fn hook_before(&self, call: &ToolCall, args: &Value) -> Result<()> {
        if !self.hooks.has("PreToolUse") {
            return Ok(());
        }
        let said = self.hooks.run("PreToolUse", self.hook_input(call, args), &self.cancel);
        self.hook_failures(said.failed);
        match said.deny {
            Some(why) => Err(format!("The user's hook does not allow this: {why}. Do not work around it.")),
            None => Ok(()),
        }
    }

    fn hook_after(&self, call: &ToolCall, args: &Value, result: &Result<Out>) -> String {
        if !self.hooks.has("PostToolUse") || self.cancel.is_stopped() {
            return String::new();
        }
        let mut input = self.hook_input(call, args);
        let text = match result {
            Ok(o) => o.text.as_str(),
            Err(e) => e,
        };
        input["tool_result"] = self.redactor.clean(&middle_cut(text, MAX_OUTPUT)).into();
        let said = self.hooks.run("PostToolUse", input, &self.cancel);
        self.hook_failures(said.failed);
        said.context.trim().to_string()
    }

    /// What the user sees of a call: `Edit src/app.ts`.
    pub fn title(&self, name: &str, a: &Value) -> String {
        let s = |k: &str| a[k].as_str().unwrap_or("");
        match name {
            "read_file" => format!("Read {}", s("path")),
            "edit_file" => format!("Edit {}", s("path")),
            "write_file" => format!("Write {}", s("path")),
            "shell" => format!("Run {}", one_line(s("command"), 200)),
            "search" => format!("Search {}", one_line(s("pattern"), 80)),
            "list_files" => format!(
                "List {}",
                [s("path"), s("glob")]
                    .iter()
                    .filter(|x| !x.is_empty())
                    .copied()
                    .collect::<Vec<_>>()
                    .join(" ")
            ),
            "find_symbol" => format!("Find {}", s("name")),
            "remember" => format!("Remember {}", one_line(s("note"), 500)),
            "skill" => format!("Skill {}", s("name")),
            "add_skill" => format!("Add skill {}", one_line(s("source"), 120)),
            "create_media" => format!("Create {} {}", s("kind"), s("path")),
            "start_agents" => format!("Agents {}", names(a).join(", ")),
            "read_web" => format!("Open {}", one_line(s("url"), 200)),
            "search_web" => format!("Search the web for {}", one_line(s("query"), 120)),
            _ => match name.splitn(3, "__").collect::<Vec<_>>()[..] {
                [_, owner, tool] => format!("{owner}: {tool}"),
                _ => name.into(),
            },
        }
        .trim_end()
        .to_string()
    }

    fn dispatch(&self, id: u64, name: &str, a: &Value) -> Result<Out> {
        match self.rules.tool(name) {
            Decision::Block(rule) => return Err(format!("The user's rule `{rule}` blocks this tool.")),
            Decision::Ask(rule) => {
                let why = format!("your rule `{rule}` asks for this");
                self.ask("Use this tool?", &format!("{} {a}", self.title(name, a)), &why, None)?;
            }
            _ => {}
        }
        if from_outside(name) {
            self.outside.store(true, Ordering::Relaxed);
        }
        match name {
            "read_file" => self.read(a),
            "edit_file" => self.edit(a),
            "write_file" => self.write(a),
            "shell" => self.shell(id, a),
            "search" => self.search(a),
            "list_files" => self.list(a),
            "find_symbol" => {
                let mut brain = self.brain.lock().unwrap();
                brain.refresh().map_err(|e| e.to_string())?;
                let text = brain.find(text_arg(a, "name")?);
                let n = text.lines().filter(|l| l.contains(':') && !l.ends_with(':')).count();
                out(middle_cut(&text, MAX_OUTPUT), format!("{n} places"))
            }
            "remember" => {
                let note = self.redactor.clean(text_arg(a, "note")?);
                if note.contains("[hidden secret]") {
                    return Err("notes must not contain secrets".into());
                }
                if self.outside.load(Ordering::Relaxed) {
                    let why = "The agent has read web pages or used tool servers in this conversation, and a note counts in every later session. Say no if you did not expect it.";
                    self.ask("Save this note?", &note, why, None)?;
                }
                let new = self
                    .brain
                    .lock()
                    .unwrap()
                    .remember(crate::text::head(&note, 500))
                    .map_err(|e| e.to_string())?;
                out(
                    if new { "Saved." } else { "Already known." },
                    if new { "saved" } else { "already known" },
                )
            }
            "skill" => {
                let name = text_arg(a, "name")?;
                let s = self
                    .skills()
                    .into_iter()
                    .find(|s| s.name == name)
                    .ok_or_else(|| format!("no skill `{name}`"))?;
                let request = self.request.lock().unwrap().clone();
                if s.by_hand && !names_skill(&request, name) {
                    return Err(format!("only the user can start the skill `{name}`, with /{name}"));
                }
                out(s.load(a["arguments"].as_str().unwrap_or(""))?, "loaded")
            }
            "add_skill" => self.add_skill(a),
            "create_media" => self.media(id, a),
            "start_agents" => self.start_agents(id, a),
            "read_web" => self.read_web(a),
            "search_web" => self.search_web(a),
            _ => self.external(name, a),
        }
    }

    // ---- permission -------------------------------------------------------------------------

    fn ask(&self, title: &str, detail: &str, reason: &str, key: Option<String>) -> Result<()> {
        if key.as_ref().is_some_and(|k| self.always.lock().unwrap().contains(k)) {
            return Ok(());
        }
        let q = Question {
            title: title.into(),
            detail: self.redactor.clean(detail),
            reason: reason.into(),
            can_always: key.is_some(),
            from: None,
        };
        match self.ui.ask(&q) {
            Answer::Yes => Ok(()),
            Answer::Always => {
                self.always.lock().unwrap().extend(key);
                Ok(())
            }
            Answer::No(why) => Err(match why.filter(|w| !w.is_empty()) {
                Some(w) => format!("The user said no: {w}"),
                None => "The user said no. Do not try this another way.".into(),
            }),
        }
    }

    /// The skills that can be used now.
    pub fn skills(&self) -> Vec<Skill> {
        self.skills.read().unwrap().clone()
    }

    /// Looks for skills that were added or removed since. Returns those of the project that are off.
    pub fn refresh_skills(&self) -> Vec<String> {
        // A helper uses what the agent that started it had.
        if self.lead.is_some() {
            return vec![];
        }
        let (skills, off) = crate::skills::now(self.router.home(), &self.root, &self.skills());
        *self.skills.write().unwrap() = skills;
        off
    }

    fn add_skill(&self, a: &Value) -> Result<Out> {
        if self.mode() == Mode::Plan {
            return Err("Plan mode is on: nothing may be changed.".into());
        }
        let names: Vec<String> =
            a["names"].as_array().into_iter().flatten().filter_map(|n| Some(n.as_str()?.into())).collect();
        let home = self.router.home();
        let mut source = text_arg(a, "source")?.to_string();
        // A folder in the project, as the model names it.
        let here = self.root.join(&source);
        if here.join("SKILL.md").is_file() || source.starts_with('.') {
            source = here.to_string_lossy().into_owned();
        }
        let found = fetch::fetch(home, &source, &names, &self.cancel)?;
        if !found.exact {
            let list: Vec<String> =
                found.skills.iter().map(|k| format!("- {}: {}", k.name, k.description)).collect();
            let text = format!(
                "Nothing was added yet: there are {} skills. If the user already said which, call again with `names`. Otherwise show this list and ask.\n{}",
                list.len(),
                list.join("\n")
            );
            return out(middle_cut(&text, MAX_OUTPUT), format!("{} skills to choose from", list.len()));
        }
        let list: Vec<String> = found
            .skills
            .iter()
            .map(|k| format!("{} ({}): {}", k.name, fetch::contents(k), k.description))
            .collect();
        let why =
            format!("From {}. A skill tells the agent how to work, so add only what you trust.", found.from);
        let many = found.skills.len() > 1;
        self.ask(if many { "Add these skills?" } else { "Add this skill?" }, &list.join("\n"), &why, None)?;
        let mut added = vec![];
        for k in &found.skills {
            added.push(fetch::install(home, k)?.name);
        }
        self.refresh_skills();
        let names = added.join(", ");
        out(
            format!(
                "Added: {names}. Ready now: load it with the skill tool if the user wants to use it. The user can also type /{}.",
                added[0]
            ),
            format!("added {names}"),
        )
    }

    fn mode(&self) -> Mode {
        *self.mode.read().unwrap()
    }

    fn may_change(&self, what: &str, detail: &str, key: &str) -> Result<()> {
        match self.mode() {
            Mode::Auto => Ok(()),
            Mode::Plan => Err("Plan mode is on: nothing may be changed. Describe the plan instead.".into()),
            Mode::Ask => self.ask(what, detail, "", Some(key.into())),
        }
    }

    /// Asks the second model. If it is unsure, unreachable or keeps refusing, the user decides.
    fn judge(&self, action: &str, why: &str, key: Option<String>) -> Result<()> {
        if key.as_ref().is_some_and(|k| self.always.lock().unwrap().contains(k)) {
            return Ok(());
        }
        if self.refused.load(Ordering::Relaxed) < 3 {
            match self.verdict(action, why) {
                Some((true, _)) => return Ok(()),
                Some((false, reason)) => {
                    self.refused.fetch_add(1, Ordering::Relaxed);
                    return Err(format!(
                        "Blocked by the safety check: {reason}. Do not work around it. Continue without it, or explain to the user why it is needed."
                    ));
                }
                None => {}
            }
        }
        self.ask("Allow this?", action, why, key)
    }

    fn verdict(&self, action: &str, why: &str) -> Option<(bool, String)> {
        let request = self.request.lock().unwrap().clone();
        review(&self.router, &self.redactor, &self.cancel, &request, action, why)
    }

    /// Checks a path before use. Returns its real location.
    fn path(&self, p: &str, write: bool) -> Result<PathBuf> {
        let full = real_path(&self.root, p);
        if is_secret_file(Path::new(p)) || is_secret_file(&full) {
            return Err(format!(
                "{p} may hold secrets, so it is never opened. Ask the user to change it, or work from an example file."
            ));
        }
        let inside = full.starts_with(&self.root);
        if write {
            let rel = full.strip_prefix(&self.root).unwrap_or(&full);
            if inside && (rel.starts_with(".git") || rel.starts_with(".brain")) {
                return Err(format!(
                    "{p} is managed by {} and must not be edited",
                    if rel.starts_with(".git") { "git" } else { "Touchdown" }
                ));
            }
            if self.protected.has(&full) {
                return Err(format!("{p} is protected by the user's rules and must stay as it is"));
            }
            if !inside || rel == Path::new(".mcp.json") || rel.starts_with(".touchdown") {
                if self.mode() == Mode::Plan {
                    return Err("Plan mode is on: nothing may be changed.".into());
                }
                self.ask(
                    "Write outside the project?",
                    &full.display().to_string(),
                    "this file is outside the project or can start programs",
                    None,
                )?;
            }
        } else if !inside && !self.skills.read().unwrap().iter().any(|s| full.starts_with(&s.folder)) {
            if matches!(
                safety::classify(&format!("cat {}", crate::text::quote(&full.to_string_lossy())), &self.root),
                Verdict::Deny(_)
            ) {
                return Err(format!("{p} may hold secrets, so it is never opened"));
            }
            let dir = full.parent().unwrap_or(&full).display().to_string();
            self.judge(
                &format!("read {}", full.display()),
                "this file is outside the project",
                Some(format!("read {dir}")),
            )?;
        }
        Ok(full)
    }

    // ---- files ------------------------------------------------------------------------------

    fn read(&self, a: &Value) -> Result<Out> {
        let p = text_arg(a, "path")?;
        let full = self.path(p, false)?;
        if full.is_dir() {
            return self.list(&json!({"path": p}));
        }
        let bytes = fs::read(&full).map_err(|e| self.missing(p, &e))?;
        if let Some((_, mime)) = sniff(&bytes).filter(|(_, m)| m.starts_with("image/")) {
            if bytes.len() > 5 << 20 {
                return Err("the image is larger than 5 MB".into());
            }
            let image = Image { mime: mime.into(), base64: base64(&bytes) };
            return Ok(Out {
                text: format!("{p} is an image ({} KB).", bytes.len() / 1024),
                summary: "image".into(),
                diff: vec![],
                images: vec![image],
                change: None,
            });
        }
        if bytes[..bytes.len().min(4096)].contains(&0) {
            return Err(format!("{p} is a binary file of {} bytes", bytes.len()));
        }
        self.seen.lock().unwrap().insert(full.clone(), hash(&bytes));
        let text = String::from_utf8_lossy(&bytes);
        let total = text.lines().count();
        let first = number(a, "offset").unwrap_or(1).max(1) as usize;
        let limit = number(a, "limit").unwrap_or(2000).max(1) as usize;
        let mut s = String::new();
        let mut last = first - 1;
        for (i, line) in text.lines().enumerate().skip(first - 1).take(limit) {
            let line = if line.len() > 2000 { crate::text::head(line, 2000) } else { line };
            if s.len() + line.len() > MAX_OUTPUT * 2 - 200 {
                break;
            }
            s += &format!("{}\t{line}\n", i + 1);
            last = i + 1;
        }
        if total == 0 {
            s = "(empty file)".into();
        } else if last < first {
            return Err(format!("{p} has only {total} lines"));
        } else if last < total {
            s += &format!("({total} lines in total; continue with offset {})\n", last + 1);
        }
        // Said once. A model that asks again really wants to see it.
        let key = (full, first, limit);
        let mut shown = self.shown.lock().unwrap();
        if s.len() > 1500 && shown.remove(&key) == Some(hash(&bytes)) {
            return out(
                format!("{p} has not changed since you read this part. It is in the conversation above."),
                "unchanged",
            );
        }
        shown.insert(key, hash(&bytes));
        drop(shown);
        out(
            s,
            if first > 1 || last < total {
                format!("lines {first}–{last} of {total}")
            } else {
                format!("{total} lines")
            },
        )
    }

    fn missing(&self, p: &str, e: &std::io::Error) -> String {
        if e.kind() != std::io::ErrorKind::NotFound {
            return format!("{p}: {e}");
        }
        let name = p.rsplit('/').next().unwrap_or(p);
        let brain = self.brain.lock().unwrap();
        let near: Vec<_> =
            brain.map().paths().filter(|x| x.rsplit('/').next() == Some(name)).take(3).collect();
        match near.is_empty() {
            true => format!("{p} does not exist"),
            false => format!("{p} does not exist. Did you mean {}?", near.join(" or ")),
        }
    }

    fn save(&self, full: &Path, old: Option<&[u8]>, text: &str) -> Result<()> {
        if let Some(d) = full.parent() {
            fs::create_dir_all(d).map_err(|e| format!("{}: {e}", d.display()))?;
        }
        fs::write(full, text).map_err(|e| format!("{}: {e}", full.display()))?;
        self.seen.lock().unwrap().insert(full.into(), hash(text.as_bytes()));
        self.touched.lock().unwrap().insert(self.shown(full));
        let (old, now) = (old.map(hash), hash(text.as_bytes()));
        let mut wrote = self.wrote.lock().unwrap();
        let w = wrote.entry(self.shown(full)).or_insert(Wrote { first: old, last: now, alone: true });
        // Somebody else changed it between two edits.
        w.alone &= w.first == old && w.last == now || old == Some(w.last);
        w.last = now;
        drop(wrote);
        if !is_prose(full) {
            self.unchecked.store(true, Ordering::Relaxed);
        }
        Ok(())
    }

    fn edit(&self, a: &Value) -> Result<Out> {
        let (p, old, new) = (text_arg(a, "path")?, text_arg(a, "old")?, text_arg(a, "new")?);
        let full = self.path(p, true)?;
        let text = fs::read(&full).map_err(|e| self.missing(p, &e))?;
        let text = String::from_utf8(text).map_err(|_| format!("{p} is not a text file"))?;
        if old.is_empty() {
            return Err(
                "`old` is empty. To add text, include a neighbouring line in `old` and repeat it in `new`."
                    .into(),
            );
        }
        if new.contains("[hidden secret]") && !text.contains("[hidden secret]") {
            return Err("`new` contains the placeholder [hidden secret]. Leave the line with the secret out of the edit.".into());
        }
        // A file with both kinds of line ends may have exactly these lines as they are.
        let crlf = text.contains("\r\n") && !(old.contains('\n') && text.contains(old));
        let fix = |s: &str| if crlf && !s.contains("\r\n") { s.replace('\n', "\r\n") } else { s.to_string() };
        let (old, new) = (fix(old), fix(new));
        let at = places(&text, &old);
        let updated = match at.len() {
            1 => text.replacen(&old, &new, 1),
            0 => loose_replace(&text, &old, &new).ok_or_else(|| not_found(p, &text, &old))?,
            _ if truthy(a, "all") => text.replace(&old, &new),
            n => {
                let at: Vec<String> = at.iter().take(20).map(usize::to_string).collect();
                return Err(format!(
                    "`old` appears {n} times in {p}, on lines {}. Add more surrounding lines, or set `all`.",
                    at.join(", ")
                ));
            }
        };
        if updated == text {
            return Err("this edit changes nothing".into());
        }
        let d = diff(&text, &updated);
        self.may_change(&format!("Edit {p}?"), &show(&d), "edit files")?;
        self.save(&full, Some(text.as_bytes()), &updated)?;
        let (plus, minus) = counts(&d);
        Ok(Out {
            text: format!("Edited {p}.{}", self.tests_of(&full)),
            summary: format!("+{plus} -{minus}"),
            diff: d,
            images: vec![],
            change: Some(Arc::new(Change { path: full, old: Some(text), new: updated })),
        })
    }

    fn write(&self, a: &Value) -> Result<Out> {
        let (p, content) = (text_arg(a, "path")?, text_arg(a, "content")?);
        let full = self.path(p, true)?;
        let mut new_file = false;
        let mut bytes = None;
        let old = match fs::read(&full) {
            Ok(b) => {
                match self.seen.lock().unwrap().get(&full) {
                    None => return Err(format!("{p} already exists. Read it first, or use edit_file.")),
                    Some(h) if *h != hash(&b) => {
                        return Err(format!("{p} changed since you read it. Read it again."));
                    }
                    _ => {}
                }
                let text = String::from_utf8_lossy(&b).into_owned();
                bytes = Some(b);
                text
            }
            Err(_) => {
                new_file = true;
                String::new()
            }
        };
        if content.contains("[hidden secret]") && !old.contains("[hidden secret]") {
            return Err("the content contains the placeholder [hidden secret]; use edit_file and leave that line alone".into());
        }
        let d = diff(&old, content);
        self.may_change(&format!("Write {p}?"), &show(&d), "edit files")?;
        self.save(&full, bytes.as_deref(), content)?;
        let (plus, minus) = counts(&d);
        Ok(Out {
            text: format!("Wrote {p}.{}", self.tests_of(&full)),
            summary: format!("+{plus} -{minus}"),
            diff: d,
            images: vec![],
            change: Some(Arc::new(Change {
                path: full,
                old: (!new_file).then_some(old),
                new: content.into(),
            })),
        })
    }

    /// Names the tests that use what this file defines, so the model can run just those.
    fn tests_of(&self, full: &Path) -> String {
        let Ok(rel) = full.strip_prefix(&self.root) else { return String::new() };
        let rel = rel.to_string_lossy();
        let list = {
            let mut brain = self.brain.lock().unwrap();
            brain.touch(&rel);
            brain.tests_for(&rel)
        };
        if list.is_empty() { String::new() } else { format!(" Tests that use it: {}", list.join(", ")) }
    }

    fn walk(&self, a: &Value) -> Result<ignore::Walk> {
        let dir = match a["path"].as_str().filter(|p| !p.is_empty()) {
            Some(p) => self.path(p, false)?,
            None => self.root.clone(),
        };
        if !dir.exists() {
            return Err(format!("{} does not exist", a["path"].as_str().unwrap_or("")));
        }
        let mut w = ignore::WalkBuilder::new(&dir);
        w.require_git(false)
            .hidden(false)
            .filter_entry(|e| !matches!(e.file_name().to_str(), Some(".git" | ".brain" | "node_modules")));
        if let Some(g) = a["glob"].as_str().filter(|g| !g.is_empty()) {
            let mut o = ignore::overrides::OverrideBuilder::new(&dir);
            o.add(g).map_err(|e| format!("glob: {e}"))?;
            w.overrides(o.build().map_err(|e| format!("glob: {e}"))?);
        }
        Ok(w.build())
    }

    fn shown(&self, p: &Path) -> String {
        p.strip_prefix(&self.root).unwrap_or(p).display().to_string()
    }

    fn search(&self, a: &Value) -> Result<Out> {
        let pattern = text_arg(a, "pattern")?;
        let re = RegexBuilder::new(pattern)
            .case_insensitive(truthy(a, "ignore_case"))
            .build()
            .or_else(|_| RegexBuilder::new(&regex::escape(pattern)).build())
            .map_err(|e| e.to_string())?;
        let (mut s, mut hits, mut files) = (String::new(), 0, 0);
        for e in self.walk(a)?.flatten() {
            if self.cancel.is_stopped() {
                return Err("Stopped by the user.".into());
            }
            let small = e.metadata().is_ok_and(|m| m.is_file() && m.len() < 2 << 20);
            if !small || is_secret_file(e.path()) {
                continue;
            }
            let Ok(b) = fs::read(e.path()) else { continue };
            if b[..b.len().min(1024)].contains(&0) {
                continue;
            }
            let text = String::from_utf8_lossy(&b);
            let before = hits;
            for (i, line) in text.lines().enumerate().filter(|(_, l)| re.is_match(l)) {
                hits += 1;
                if hits <= 200 && hits - before <= 40 {
                    s += &format!(
                        "{}:{}: {}\n",
                        self.shown(e.path()),
                        i + 1,
                        crate::text::head(line.trim_end(), 300)
                    );
                }
            }
            files += (hits > before) as usize;
        }
        if hits == 0 {
            return out("No matches.", "no matches");
        }
        if s.lines().count() < hits {
            s += &format!("({hits} matches in total; narrow the search to see the rest)\n");
        }
        out(middle_cut(&s, MAX_OUTPUT), format!("{hits} matches in {files} files"))
    }

    fn list(&self, a: &Value) -> Result<Out> {
        let mut v: Vec<_> = self
            .walk(a)?
            .flatten()
            .filter(|e| e.file_type().is_some_and(|t| t.is_file()))
            .map(|e| (e.metadata().ok().and_then(|m| m.modified().ok()), self.shown(e.path())))
            .collect();
        v.sort_by(|x, y| y.0.cmp(&x.0).then(x.1.cmp(&y.1)));
        let n = v.len();
        let mut s: String = v.iter().take(300).map(|(_, p)| format!("{p}\n")).collect();
        match n {
            0 => s = "No files.".into(),
            301.. => s += &format!("({n} files in total)\n"),
            _ => {}
        }
        out(s, format!("{n} files"))
    }

    // ---- commands ---------------------------------------------------------------------------

    fn shell(&self, id: u64, a: &Value) -> Result<Out> {
        let line = text_arg(a, "command")?;
        let mut verdict = safety::classify(line, &self.root);
        let boxed = self.boxed;
        if verdict == Verdict::Allow && truthy(a, "network") {
            verdict = Verdict::Check { why: "this uses the internet".into(), network: true };
        }
        if verdict == Verdict::Allow && !boxed {
            verdict =
                Verdict::Check { why: "this computer has no sandbox to run it in".into(), network: true };
        }
        if self.mode() == Mode::Plan && (verdict != Verdict::Allow || safety::writes_files(line)) {
            return Err("Plan mode is on: only commands that read are allowed.".into());
        }
        let rule = self.rules.command(line, &self.root);
        if let Decision::Block(r) = &rule {
            return Err(format!("The user's rule `{r}` blocks this command. Do not work around it."));
        }
        // A rule never covers internet access that only the model asked for.
        let asked_net = truthy(a, "network") && safety::classify(line, &self.root) == Verdict::Allow;
        let ruled = rule == Decision::Allow && !asked_net;
        // Exactly this command: `curl` to one address says nothing about another.
        let key = line.trim().to_string();
        let git = safety::only_git(line);
        let how = match verdict {
            Verdict::Deny(why) => return Err(format!("This command is never allowed: {why}.")),
            Verdict::Ask(why) => {
                if !ruled {
                    self.ask(
                        "Run this command?",
                        line,
                        &format!("{why}; it runs outside the sandbox"),
                        None,
                    )?;
                }
                How { network: true, keys: true, ..How::default() }
            }
            Verdict::Check { network, .. } if ruled => How { boxed, network, git, keys: false },
            Verdict::Check { why, network } => {
                match self.mode() {
                    Mode::Ask => self.ask("Run this command?", line, &why, Some(key))?,
                    _ => self.judge(line, &why, Some(key))?,
                }
                How { boxed, network, git, keys: false }
            }
            Verdict::Allow => {
                if self.mode() == Mode::Ask && safety::writes_files(line) && !ruled {
                    self.ask("Run this command?", line, "this changes files", Some(key))?;
                }
                How { boxed: true, git, ..How::default() }
            }
        };
        if let Decision::Ask(r) = rule {
            self.ask("Run this command?", line, &format!("your rule `{r}` asks for this"), None)?;
        }
        let secs = number(a, "timeout").unwrap_or(120).clamp(1, 1200);
        let o = self.execute(id, line, how, secs)?;
        if safety::writes_files(line) {
            self.unchecked.store(true, Ordering::Relaxed);
        }
        let whole = self.check.as_deref().is_some_and(|c| crate::results::same(c, line, &self.root));
        if o.code.is_some() && whole {
            let seconds = o.took.as_secs_f64();
            self.checked(Checked { seconds, ..self.results(o.code == Some(0), &shell::plain(&o.text)) });
        }
        if o.code == Some(0) && whole {
            self.unchecked.store(false, Ordering::Relaxed);
            self.self_checked.store(true, Ordering::Relaxed);
        } else if whole && self.self_checked.swap(false, Ordering::Relaxed) {
            // It passed before, so something changed it in a way nobody noticed, such as a script. A run
            // that only looks, without any edit, stays the user's business.
            let edits = self.tally.lock().unwrap().edits;
            self.unchecked.fetch_or(edits > 0, Ordering::Relaxed);
        }
        let mut text = shell::plain(&o.text);
        let took = format!("{:.1}s", o.took.as_secs_f64());
        let summary = match o.code {
            Some(0) => took,
            Some(c) => {
                text += &format!("\n(exit code {c})");
                format!("exit code {c}, {took}")
            }
            None if o.timed_out => {
                text += &format!("\n(stopped after {secs} seconds)");
                format!("stopped after {secs}s")
            }
            None => {
                text += "\n(stopped)";
                "stopped".into()
            }
        };
        if how.boxed && how.git && settings_locked(&text) {
            text += "\n(Git's settings are read-only here, so what git wanted to note there, such as the upstream of a branch, is not saved. The rest may have worked: look with git status. If the setting matters, set it with a `git config` command of its own; the user is then asked.)";
        } else if how.boxed && !how.git && o.code != Some(0) && git_locked(&text) {
            text += "\n(The project's .git folder is read-only for this call, because it runs more than git. Run the git commands in a call of their own. What stood before them in this line may have run already, so do not repeat it.)";
        } else if how.boxed && !how.network && o.code != Some(0) && no_internet(&text) {
            text += "\n(This ran without internet. If it needs the internet, run it again with network set to true.)";
        }
        if text.trim().is_empty() {
            text = "(no output)".into();
        }
        out(middle_cut(&text, MAX_OUTPUT), summary)
    }

    fn execute(&self, id: u64, line: &str, how: How, secs: u64) -> Result<shell::Output> {
        let sh = if Path::new("/bin/bash").exists() { "/bin/bash" } else { "/bin/sh" };
        let argv = [sh.to_string(), "-c".into(), line.to_string()];
        let mut cmd = match how.boxed {
            true => {
                let mut limits = Limits::project(&self.root, how.network, how.git);
                limits.protect.extend(self.locked.iter().cloned());
                sandbox::wrap(&argv, &limits).ok_or("no sandbox on this system")?
            }
            false => {
                let mut c = Command::new(&argv[0]);
                c.args(&argv[1..]);
                c
            }
        };
        cmd.current_dir(&self.root);
        if !how.keys {
            for (k, _) in std::env::vars_os().filter(|(k, _)| secret_env(&k.to_string_lossy())) {
                cmd.env_remove(k);
            }
        }
        cmd.envs([
            ("CI", "1"),
            ("NO_COLOR", "1"),
            ("GIT_TERMINAL_PROMPT", "0"),
            ("PAGER", "cat"),
            ("GIT_PAGER", "cat"),
            ("GIT_EDITOR", "true"),
            // A project's own settings must not start a program whenever git looks at it.
            ("GIT_CONFIG_COUNT", "1"),
            ("GIT_CONFIG_KEY_0", "core.fsmonitor"),
            ("GIT_CONFIG_VALUE_0", "false"),
            ("PYTHONDONTWRITEBYTECODE", "1"),
        ]);
        if how.boxed && !how.git {
            cmd.env("GIT_OPTIONAL_LOCKS", "0");
        }
        if how.boxed && std::env::var_os("SPAWN_WRAP_SHIM_ROOT").is_none() {
            // The coverage tool nyc wants to write in the home folder, which is closed.
            cmd.env("SPAWN_WRAP_SHIM_ROOT", "/tmp");
        }
        shell::run(cmd, None, Duration::from_secs(secs), &self.cancel, &mut |l| {
            self.ui.event(Event::ToolProgress {
                id,
                text: self.redactor.clean(&one_line(&shell::plain(l), 120)),
            })
        })
        .map_err(|e| e.to_string())
    }

    /// Reports a finished run of the project's check, and keeps it for the next start.
    fn checked(&self, mut c: Checked) {
        {
            let mut whole = self.whole.lock().unwrap();
            c.seconds = if c.seconds > 0.0 { c.seconds } else { *whole };
            *whole = c.seconds;
        }
        if !c.failed.is_empty() {
            c.tree = self.undo.as_ref().and_then(|u| u.save().ok());
            if let Some(tree) = &c.tree {
                self.runs.lock().unwrap().insert(tree.clone(), c.failed.clone());
            }
        }
        let _ = c.save(self.brain.lock().unwrap().dir());
        *self.last_check.lock().unwrap() = Some(c.clone());
        self.ui.event(Event::Checked(c));
    }

    fn results(&self, ok: bool, text: &str) -> Checked {
        crate::results::read(ok, &self.redactor.clean(text))
    }

    /// Which tests failed when exactly these files were tested, if that ever happened.
    pub fn failed_with(&self, tree: &str) -> Vec<String> {
        self.runs.lock().unwrap().get(tree).cloned().unwrap_or_default()
    }

    /// Runs the project's own check. A test that fails is tried again before anybody is told, because
    /// a test that fails now and then says nothing about the change.
    pub fn run_check(&self) -> Option<Check> {
        self.check_from(false)
    }

    /// The same, but with `near` a new failure in the closest tests is reported before the rest has run.
    pub(crate) fn check_from(&self, near: bool) -> Option<Check> {
        let line = self.check.as_deref()?;
        if !self.boxed && !self.may_run_open(line) {
            self.ui.event(Event::Notice(format!(
                "Not tested: this computer has no sandbox, and you have not allowed `{}` to run without one. `touchdown trust` allows it.",
                self.redactor.clean(line)
            )));
            return None;
        }
        let id = self.next_id.fetch_add(1, Ordering::Relaxed);
        let title = format!("Check {line}");
        self.ui.event(Event::ToolStart { id, title: title.clone(), name: "check".into(), path: None });
        let mut hint = String::new();
        let began = Instant::now();
        let (done, summary) = match self.check_twice(id, line, near, &mut hint) {
            Ok(r) => r,
            Err(e) => (Check { text: e.clone(), ..Check::default() }, e),
        };
        {
            let mut t = self.tally.lock().unwrap();
            t.checks += 1;
            t.check_time += began.elapsed();
        }
        let mut text = done.text;
        if no_internet(&text) && !done.ok {
            text += "\n(The check runs without internet.)";
        }
        let text = self.redactor.clean(&middle_cut(&text, 12_000));
        let output = text.clone();
        self.ui.event(Event::ToolEnd { id, title, ok: done.ok, summary, diff: vec![], output, change: None });
        Some(Check { text, hint: self.redactor.clean(&hint), ..done })
    }

    /// The tests may be written by the model, and without a sandbox nothing holds them back. A second
    /// model would only see the name of the test command, so the user decides, once for each project.
    fn may_run_open(&self, line: &str) -> bool {
        let trust = crate::trust::Trust(self.router.home());
        let (name, print) = (crate::trust::open_check(&self.base), crate::trust::fingerprint_text(line));
        let mut answer = self.open_check.lock().unwrap();
        if trust.has(&name, &print) {
            return true;
        }
        *answer.get_or_insert_with(|| {
            let why = "This computer has no sandbox, so nothing contains these tests, and the agent may have written some of them. They run with your rights but without your secret keys. You are asked once for this project.";
            let yes = self.ask("Run the check without a sandbox?", line, why, None).is_ok();
            if yes {
                let _ = trust.set(&name, Some(&print));
            }
            yes
        })
    }

    /// The command for the tests closest to what changed, if that is worth it.
    fn closest_tests(&self, line: &str) -> Option<String> {
        if *self.whole.lock().unwrap() < QUICK.as_secs_f64() {
            return None;
        }
        let files: Vec<String> = self.touched.lock().unwrap().iter().cloned().collect();
        let mut tests: Vec<String> = vec![];
        let brain = self.brain.lock().unwrap();
        for f in &files {
            for t in [vec![f.clone()], brain.tests_for(f)].concat() {
                if !tests.contains(&t) && crate::results::is_test(&t) && tests.len() < 10 {
                    tests.push(t);
                }
            }
        }
        crate::results::near(line, &self.root, &files, &tests)
    }

    fn check_twice(&self, id: u64, line: &str, near: bool, hint: &mut String) -> Result<(Check, String)> {
        let minutes = self.router.config.read().unwrap().check_minutes.clamp(0.01, 24.0 * 60.0);
        let run = |line: &str| {
            let how = How { boxed: self.boxed, ..How::default() };
            self.execute(id, line, how, (minutes * 60.0).ceil() as u64)
        };
        let mut took = Duration::ZERO;
        let secs = |d: Duration| format!("{:.1}s", d.as_secs_f64());
        let real = |c: Checked, text: String, took: Duration| {
            let failed = c.failed.clone();
            self.confirmed.lock().unwrap().extend(failed.iter().cloned());
            self.checked(c);
            Ok((Check { text, failed, ..Check::default() }, format!("failed, {}", secs(took))))
        };
        let again = |text: &str| {
            self.ui.event(Event::ToolProgress { id, text: text.into() });
        };
        // When the whole check is slow, the closest tests can tell sooner that something is wrong.
        // Passing them proves nothing yet, so the whole check follows. It also follows when they fail as
        // they did the last time: alone, tests can fail that pass in the whole check.
        if let Some(few) = self.closest_tests(line).filter(|_| near) {
            again("The closest tests first");
            let o = run(&few)?;
            took += o.took;
            let text = shell::plain(&o.text);
            let mut c = self.results(false, &text);
            if o.code.is_some_and(|c| c != 0) && !c.failed.is_empty() {
                let known = c.failed.iter().all(|f| self.confirmed.lock().unwrap().contains(f));
                let sure = match crate::results::only(line, &c.failed).filter(|_| !known) {
                    Some(l) => {
                        let o = run(&l)?;
                        took += o.took;
                        o.code != Some(0)
                    }
                    None => false,
                };
                if sure {
                    c.passed = None;
                    *hint =
                        "Only the tests closest to the changes ran so far. All others run once these pass."
                            .into();
                    return real(c, text, took);
                }
            }
            again("Now the whole check");
        }
        let first = run(line)?;
        took += first.took;
        let text = shell::plain(&first.text);
        if first.timed_out {
            let words = format!("not finished after {minutes} min");
            return Ok((Check { timed_out: true, text, ..Check::default() }, words));
        }
        let ok = first.code == Some(0);
        let mut c = Checked { seconds: first.took.as_secs_f64(), ..self.results(ok, &text) };
        if ok {
            self.checked(c);
            return Ok((Check { ok, text, ..Check::default() }, format!("passed, {}", secs(took))));
        }
        if first.code.is_none() {
            return Ok((Check { text, ..Check::default() }, "stopped".into()));
        }
        // What a shell says when it does not find a program.
        if first.code == Some(127) && c.failed.is_empty() {
            return Ok((
                Check { missing: true, text, ..Check::default() },
                "not tested: a program is missing".into(),
            ));
        }
        // Nothing to learn from a second run: a build error, or a failure that is known to be real.
        if c.failed.is_empty() || c.failed.iter().all(|f| self.confirmed.lock().unwrap().contains(f)) {
            return real(c, text, took);
        }
        if let Some(few) = crate::results::only(line, &c.failed) {
            again("Failed. Running only the failed tests again");
            let o = run(&few)?;
            took += o.took;
            if o.code != Some(0) {
                return real(c, text, took);
            }
        } else if first.took > QUICK {
            // The whole check is the only way to know, and it is slow.
            *hint = "This was one run. The check is slow, so it was not repeated.".into();
            return real(c, text, took);
        }
        // Passing alone is not enough: a test can fail because of what runs before it.
        again("Running the whole check once more to be sure");
        let o = run(line)?;
        took += o.took;
        if o.code == Some(0) {
            let text = shell::plain(&o.text);
            let flaky = std::mem::take(&mut c.failed);
            self.ui.event(Event::Notice(format!(
                "Flaky: {} failed once and passed when the same code was tested again.",
                self.redactor.clean(&some(&flaky))
            )));
            self.checked(Checked { flaky, ..self.results(true, &text) });
            return Ok((
                Check { ok: true, text, ..Check::default() },
                format!("passed the second time, {}", secs(took)),
            ));
        }
        if o.code.is_none() {
            return real(c, text, took);
        }
        let text = shell::plain(&o.text);
        let second = self.results(false, &text);
        let gone: Vec<String> = c.failed.iter().filter(|f| !second.failed.contains(f)).cloned().collect();
        if !gone.is_empty() && !second.failed.is_empty() {
            *hint = format!(
                "Failed in the first of two runs of the same code, but not in the second, so probably flaky: {}.",
                some(&gone)
            );
        } else if gone.is_empty() && crate::results::only(line, &c.failed).is_some() {
            *hint = "These tests pass when they run alone and fail when all tests run. Look for something that tests share, such as files, global state or their order.".into();
        }
        real(second, text, took)
    }

    // ---- helpers ----------------------------------------------------------------------------

    /// What another agent takes over from this one.
    pub(crate) fn lead_for_helpers(&self) -> Lead {
        let trust = crate::trust::Trust(self.router.home());
        Lead {
            mode: self.mode.clone(),
            request: self.request.lock().unwrap().clone(),
            rules: self.rules.clone(),
            trusted: crate::trust::extras_of(&self.root, &self.base)
                .is_none_or(|x| trust.has(&x.name, &x.print)),
            choice: self.choice.lock().unwrap().clone(),
        }
    }

    /// Two helpers with the same job, and why. Only tasks that look alike are worth a question to the
    /// small model; without a clear answer they count as separate.
    fn twice(&self, goals: &[parallel::Goal]) -> Option<(String, String, String)> {
        let pairs: Vec<(usize, usize)> = (0..goals.len())
            .flat_map(|a| (a + 1..goals.len()).map(move |b| (a, b)))
            .filter(|&(a, b)| parallel::alike(&goals[a].task, &goals[b].task))
            .collect();
        if pairs.is_empty() {
            return None;
        }
        let mut ask = String::from("Tasks:\n");
        for (i, g) in goals.iter().enumerate() {
            ask += &format!("{}. {}\n", i + 1, middle_cut(&self.redactor.clean(&g.task), 1500));
        }
        let list: Vec<String> = pairs.iter().map(|(a, b)| format!("{} and {}", a + 1, b + 1)).collect();
        ask += &format!("\nPairs to compare: {}", list.join(", "));
        let v = small_answer(&self.router, &self.cancel, prompt::SAME_JOB, ask)?;
        let n = |i: usize| (v["same"][i].as_u64()? as usize).checked_sub(1);
        let (a, b) = (n(0)?, n(1)?);
        pairs.contains(&(a.min(b), a.max(b))).then(|| {
            let why = one_line(v["reason"].as_str().unwrap_or("their tasks are alike"), 200);
            (goals[a].name.clone(), goals[b].name.clone(), why)
        })
    }

    fn start_agents(&self, id: u64, a: &Value) -> Result<Out> {
        let list = entries(a);
        let word = |v: &Value, k: &str| v[k].as_str().unwrap_or("").trim().to_string();
        let mut goals: Vec<parallel::Goal> = vec![];
        for v in &list {
            let task = word(v, "task");
            if task.is_empty() {
                return Err("every agent needs a `task`".into());
            }
            let name = one_line(&word(v, "name"), 24);
            let name = if name.is_empty() { format!("part {}", goals.len() + 1) } else { name };
            goals.push(parallel::Goal { name, task });
        }
        if !(2..=8).contains(&goals.len()) {
            return Err("give 2 to 8 agents; do a single task yourself".into());
        }
        if self.same_job.swap(false, Ordering::Relaxed) {
            // Told once already, so it means it.
        } else if let Some((a, b, why)) = self.twice(&goals) {
            self.same_job.store(true, Ordering::Relaxed);
            return Err(format!(
                "nothing was started, because `{a}` and `{b}` would do the same work: {why}. Give every agent a part of its own and name the files it owns, or do it yourself. If the two really are separate, call start_agents again as it is."
            ));
        }
        let about: Vec<String> =
            goals.iter().map(|g| format!("{}: {}", g.name, one_line(&g.task, 160))).collect();
        self.may_change(&format!("Start {} agents?", goals.len()), &about.join("\n"), "start agents")?;
        let lead = self.lead_for_helpers();
        let r = parallel::crew(parallel::Crew {
            router: &self.router,
            ui: &self.ui,
            cancel: &self.cancel,
            root: &self.root,
            check: self.check.as_deref().unwrap_or(""),
            goals: &goals,
            lead,
            id,
            may_change: &|p| {
                let full = self.root.join(p);
                !self.protected.has(&full) && !is_secret_file(&full)
            },
        })?;
        let mut text = String::new();
        for (g, p) in goals.iter().zip(&r.pieces) {
            text += &format!("## {}: {}\n{}\n\n", g.name, p.words().1, middle_cut(&p.said, 3000));
        }
        let good = r.pieces.iter().filter(|p| p.words().0).count();
        let mut summary = format!("{good} of {} finished", goals.len());
        text += &match (&r.placed, &r.branch) {
            (true, _) => {
                // The same files just passed the check, so it need not run again.
                if r.check == Some(true) {
                    self.unchecked.store(false, Ordering::Relaxed);
                    self.self_checked.store(true, Ordering::Relaxed);
                }
                summary += ", combined";
                let check = match r.check {
                    Some(true) => {
                        ", and the check passes on the result, so there is no need to run the tests again"
                    }
                    _ if r.old_failure => {
                        // Not the agents' doing, and nobody asked to fix it.
                        self.unchecked.store(false, Ordering::Relaxed);
                        ". The check fails, but only as it did before they started. Leave that as it is unless the user asked to fix it, and tell the user"
                    }
                    _ => "",
                };
                format!("Their combined work is in the project folder, not committed{check}.")
            }
            (_, Some(b)) => {
                summary += ", not combined";
                format!("The combined work is NOT in the project folder: {}. It is on the branch {b}.", r.why)
            }
            _ => "Nothing was changed in the project folder.".into(),
        };
        text += " Tell the user briefly what each part does now and what is missing.";
        out(text, summary)
    }

    // ---- web --------------------------------------------------------------------------------

    fn read_web(&self, a: &Value) -> Result<Out> {
        let url = text_arg(a, "url")?.trim();
        let host = web::host(url).ok_or("this is not a web address")?;
        let same = |x: &str| {
            let x = x.split('#').next().unwrap_or(x).trim_end_matches('/');
            x == url.split('#').next().unwrap_or(url).trim_end_matches('/')
        };
        let typed = self
            .request
            .lock()
            .unwrap()
            .split(|c: char| c.is_whitespace() || "<>\"'`()[]".contains(c))
            .any(|w| same(w.trim_end_matches(['.', ',', ';', ':', '!', '?'])));
        // An address can carry data out, so one that the model made up needs a second look.
        if !typed
            && !self.found.lock().unwrap().iter().any(|f| same(f))
            && self.rules.tool("read_web") != Decision::Allow
        {
            let action = format!("read the web page {url}");
            let key = Some(format!("web {host}"));
            match self.mode() {
                Mode::Ask => self.ask("Open this page?", url, "", key)?,
                _ => self.judge(&action, "the address goes out to the internet", key)?,
            }
        }
        let local = typed && matches!(host.as_str(), "localhost" | "127.0.0.1");
        match web::read(url, local, &self.cancel).map_err(|e| e.message)? {
            Page::Moved(to) => {
                out(format!("This page moved to {to}. Open that address to read it."), "moved")
            }
            Page::Text { url, title, text } => {
                let from = number(a, "offset").unwrap_or(0) as usize;
                let rest = crate::text::tail(&text, text.len().saturating_sub(from));
                let part = crate::text::head(rest, MAX_OUTPUT);
                if part.is_empty() {
                    return out(format!("{url} has no more text."), "no text");
                }
                let mut s = format!("{title}\n{url}\n\n{part}");
                if part.len() < rest.len() {
                    let next = text.len() - rest.len() + part.len();
                    s += &format!("\n({} characters in total; continue with offset {next})", text.len());
                }
                out(s, if title.is_empty() { host } else { one_line(&title, 80) })
            }
        }
    }

    fn search_web(&self, a: &Value) -> Result<Out> {
        let query = self.redactor.clean(text_arg(a, "query")?);
        let (name, url, key) = self.router.search_service().ok_or("no search service is set up")?;
        if self.mode() == Mode::Ask && self.rules.tool("search_web") != Decision::Allow {
            self.ask(
                "Search the web?",
                &query,
                &format!("the words go to {name}"),
                Some("search_web".into()),
            )?;
        }
        let hits = web::search(&name, Some(&url), key.as_ref(), crate::text::head(&query, 400), &self.cancel)
            .map_err(|e| e.message)?;
        if hits.is_empty() {
            return out("No results.", "no results");
        }
        self.found.lock().unwrap().extend(hits.iter().map(|h| h.url.clone()));
        let s: String = hits.iter().map(|h| format!("{}\n{}\n{}\n\n", h.title, h.url, h.text)).collect();
        out(s, format!("{} results", hits.len()))
    }

    // ---- media and extensions ---------------------------------------------------------------

    fn media(&self, id: u64, a: &Value) -> Result<Out> {
        let kind = match text_arg(a, "kind")? {
            "image" => Kind::Image,
            "video" => Kind::Video,
            "speech" => Kind::Tts,
            "music" => Kind::Music,
            "transcript" => Kind::Speech,
            k => return Err(format!("`{k}` is not a kind of media")),
        };
        let input = match a["input"].as_str().filter(|p| !p.is_empty()) {
            Some(p) => Some(fs::read(self.path(p, false)?).map_err(|e| self.missing(p, &e))?),
            None => None,
        };
        let model =
            self.router.media_model(kind, a["model"].as_str().filter(|m| !m.is_empty()), input.is_some())?;
        let provider = self.router.tensorfactory();
        if kind == Kind::Speech {
            let (text, cost) = provider
                .transcribe(&model, &input.ok_or("`input` is missing")?)
                .map_err(|e| e.to_string())?;
            self.router.charge(cost);
            return out(if text.is_empty() { "(no speech found)".into() } else { text }, "transcribed");
        }
        if self.mode() == Mode::Plan {
            return Err("Plan mode is on: nothing may be made.".into());
        }
        let s = |k: &str| a[k].as_str().filter(|v| !v.is_empty()).map(String::from);
        let req = MediaRequest {
            prompt: s("prompt").ok_or("`prompt` is missing")?,
            size: s("size"),
            seconds: number(a, "seconds"),
            lyrics: s("lyrics"),
            voice: s("voice"),
            input,
        };
        let path = text_arg(a, "path")?;
        self.path(path, true)?;
        let price = estimate(&model, &req);
        let limit = self.router.config.read().unwrap().spend_limit_usd;
        if self.router.spent() + price > limit {
            return Err(format!(
                "this would pass the user's spending limit of {}",
                touchdown_models::catalog::dollars(limit)
            ));
        }
        let label = touchdown_models::catalog::dollars(price);
        if self.mode() == Mode::Ask || price > 0.05 {
            self.ask(
                &format!("Make this for about {label}?"),
                &format!("{} with {}\n{}", text_arg(a, "kind")?, model.id, req.prompt),
                "",
                Some(format!("media {}", model.id)),
            )?;
        }
        if let Some(what) = match kind {
            Kind::Image => Some("Generating image"),
            Kind::Video => Some("Generating video"),
            _ => None,
        } {
            let (shape, label) = frame(&model, &req);
            let prompt = self.redactor.clean(&req.prompt);
            self.ui.event(Event::Making { id, what, prompt, shape, label });
        }
        let made = provider
            .make(&model, &req, &self.cancel, &mut |t| {
                self.ui.event(Event::ToolProgress { id, text: t.into() })
            })
            .map_err(|e| e.to_string())?;
        self.router.charge(made.cost);
        // The name must match what the file really is.
        let path = Path::new(path).with_extension(made.extension).to_string_lossy().into_owned();
        let full = self.path(&path, true)?;
        if let Some(d) = full.parent() {
            fs::create_dir_all(d).map_err(|e| e.to_string())?;
        }
        fs::write(&full, &made.bytes).map_err(|e| format!("{path}: {e}"))?;
        let done = out(
            format!("Saved {path} ({} KB).", made.bytes.len() / 1024 + 1),
            format!("{path}, {}", touchdown_models::catalog::dollars(made.cost)),
        );
        if kind == Kind::Image {
            self.ui.event(Event::Picture { id, bytes: Arc::new(made.bytes) });
        }
        done
    }

    fn external(&self, name: &str, a: &Value) -> Result<Out> {
        for s in &self.servers {
            let Some(t) = s.tools.iter().find(|t| full_name("mcp", &s.name, &t.name) == name) else {
                continue;
            };
            let ruled = self.rules.tool(name) == Decision::Allow && self.mode() != Mode::Plan;
            if !ruled {
                let action = format!("{} {} {}", s.name, t.name, a);
                // Its own word is worth something in Plan mode, but it never replaces a review.
                let reads = s.is_read_only(&t.name);
                match self.mode() {
                    Mode::Plan if reads => {
                        self.judge(&action, "an outside tool that says it only reads", Some(name.into()))?
                    }
                    Mode::Plan => return Err("Plan mode is on: this tool may change things.".into()),
                    Mode::Ask => self.ask("Use this tool?", &action, "", Some(name.into()))?,
                    Mode::Auto => self.judge(&action, "an outside tool", Some(name.into()))?,
                }
            }
            return out(middle_cut(&s.call(&t.name, a.clone(), &self.cancel)?, MAX_OUTPUT), "done");
        }
        for p in &self.plugins {
            let Some(t) = p.tools.iter().find(|t| full_name("plugin", &p.name, &t.name) == name) else {
                continue;
            };
            if p.permissions.write_project {
                self.may_change(
                    &format!("Let plugin {} change files?", p.name),
                    &format!("{} {a}", t.name),
                    name,
                )?;
                self.unchecked.store(true, Ordering::Relaxed);
            }
            return out(
                middle_cut(&p.call(&t.name, a.clone(), &self.root, &self.cancel)?, MAX_OUTPUT),
                "done",
            );
        }
        Err(format!("there is no tool `{name}`"))
    }
}

/// The second model's answer: whether the action fits the request, and why. `None` if it gave none.
pub(crate) fn review(
    router: &Router,
    redactor: &Redactor,
    cancel: &Cancel,
    request: &str,
    action: &str,
    why: &str,
) -> Option<(bool, String)> {
    // Secrets go first: a cut could leave half of one, which nothing would recognise.
    let short = |t: &str| middle_cut(&redactor.clean(t), 4000);
    let ask =
        format!("User's request:\n{}\n\nThe agent wants to run ({why}):\n{}", short(request), short(action));
    let v = small_answer(router, cancel, prompt::JUDGE, ask)?;
    Some((v["allow"].as_bool()?, one_line(v["reason"].as_str().unwrap_or("not needed for the request"), 200)))
}

/// One question to the small model that checks things. It answers with JSON, or this is `None`.
fn small_answer(router: &Router, cancel: &Cancel, system: &str, ask: String) -> Option<Value> {
    let judge = router.config.read().unwrap().presets.judge.clone();
    let main = router.config.read().unwrap().model.clone();
    let t = router.target(&judge, Level::Fast).or_else(|_| router.target(&main, Level::Fast)).ok()?;
    let req = Request {
        model: &t.info.id,
        system,
        messages: &[Message::user(ask)],
        tools: &[],
        max_tokens: 2000,
        ..Default::default()
    };
    let reply = router.complete(&t, &req, cancel, &mut |_| {}).ok()?;
    let text = reply.text();
    serde_json::from_str(text.get(text.find('{')?..=text.rfind('}')?)?).ok()
}

/// The user started this skill, with `/name` or in the words that stand for it.
fn names_skill(request: &str, name: &str) -> bool {
    request.contains(&format!("skill `{name}`"))
        || request.split_whitespace().any(|w| w.strip_prefix('/') == Some(name))
}

/// Git, or a program that uses it, could not write to the project's `.git` folder.
fn git_locked(text: &str) -> bool {
    text.contains(".git/")
        && ["Operation not permitted", "Read-only file system", "Permission denied"]
            .iter()
            .any(|s| text.contains(s))
}

/// Git wanted to write to its settings, which stay closed because they can start programs.
fn settings_locked(text: &str) -> bool {
    ["could not write config file", "could not lock config file", "update of config-file failed"]
        .iter()
        .any(|s| text.contains(s))
}

fn no_internet(text: &str) -> bool {
    [
        "Could not resolve",
        "could not resolve",
        "ENOTFOUND",
        "EAI_AGAIN",
        "getaddrinfo",
        "nodename nor servname",
        "Network is unreachable",
        "network is unreachable",
        "dns error",
        "ECONNREFUSED",
        "Operation not permitted (os error 1)",
        "Temporary failure in name resolution",
    ]
    .iter()
    .any(|s| text.contains(s))
}

fn show(d: &[DiffLine]) -> String {
    use crate::diff::Change::*;
    d.iter()
        .take(60)
        .map(|l| {
            format!(
                "{}{}\n",
                match l.change {
                    Same => ' ',
                    Added => '+',
                    Removed => '-',
                },
                l.text
            )
        })
        .collect()
}
