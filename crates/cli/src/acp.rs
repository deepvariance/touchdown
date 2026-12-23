//! `touchdown acp`: lets an editor drive the agent over stdin and stdout, with the Agent Client Protocol
//! (https://agentclientprotocol.com). One JSON-RPC message per line.

use serde_json::{Value, json};
use std::cell::RefCell;
use std::collections::HashMap;
use std::io::{BufRead, Write};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::{Arc, Mutex, mpsc};
use std::time::Duration;
use touchdown_brain::Brain;
use touchdown_core::mcp::ServerConfig;
use touchdown_core::session::Session;
use touchdown_core::tools::Tools;
use touchdown_core::trust::{Trust, project_extras};
use touchdown_core::{
    Agent, Answer, Config, Event, Home, Mode, Options, Outcome, Question, Router, Ui, config,
};
use touchdown_models::{Cancel, Image, Kind, Message};

/// A refusal: JSON-RPC code and reason.
type Refusal = (i64, String);
type Reply = Result<Value, Refusal>;

const INVALID: i64 = -32602;
const INTERNAL: i64 = -32603;
const NO_LOGIN: i64 = -32000;
const NOT_FOUND: i64 = -32002;

/// The way back to the editor. All threads write through it, one whole line at a time.
struct Wire {
    out: Mutex<Box<dyn Write + Send>>,
    next: AtomicU64,
    waiting: Mutex<HashMap<u64, mpsc::Sender<Value>>>,
}

impl Wire {
    fn send(&self, v: Value) {
        let mut o = self.out.lock().unwrap();
        let _ = writeln!(o, "{v}").and_then(|_| o.flush());
    }

    fn update(&self, session: &str, update: Value) {
        self.send(json!({"jsonrpc": "2.0", "method": "session/update",
                         "params": {"sessionId": session, "update": update}}));
    }

    /// Asks the editor something and waits. `None` when the work was cancelled or the editor failed.
    fn ask(&self, method: &str, params: Value, cancel: &Cancel) -> Option<Value> {
        let id = self.next.fetch_add(1, Ordering::Relaxed);
        let (tx, rx) = mpsc::channel();
        self.waiting.lock().unwrap().insert(id, tx);
        self.send(json!({"jsonrpc": "2.0", "id": id, "method": method, "params": params}));
        loop {
            match rx.recv_timeout(Duration::from_millis(50)) {
                Ok(mut v) => return Some(v["result"].take()).filter(|r| !r.is_null()),
                Err(mpsc::RecvTimeoutError::Timeout) if !cancel.is_stopped() => {}
                Err(_) => {
                    self.waiting.lock().unwrap().remove(&id);
                    return None;
                }
            }
        }
    }
}

thread_local! {
    /// The call this thread is running, so a question can name it.
    static CALL: RefCell<Option<String>> = const { RefCell::new(None) };
}

struct Editor {
    wire: Arc<Wire>,
    session: Mutex<String>,
    cancel: Cancel,
    root: PathBuf,
    /// Said before the session had a name.
    early: Mutex<Vec<String>>,
}

fn text(t: &str) -> Value {
    json!({"type": "text", "text": t})
}

fn kind(tool: &str) -> &'static str {
    match tool {
        "read_file" | "list_files" | "skill" => "read",
        "edit_file" | "write_file" | "create_media" => "edit",
        "search" | "find_symbol" => "search",
        "shell" | "check" => "execute",
        "read_web" | "search_web" => "fetch",
        "remember" => "think",
        _ => "other",
    }
}

impl Editor {
    fn update(&self, v: Value) {
        self.wire.update(&self.session.lock().unwrap(), v);
    }

    fn thought(&self, t: &str) {
        self.update(json!({"sessionUpdate": "agent_thought_chunk", "content": text(&format!("{t}\n"))}));
    }

    fn say(&self, t: &str) {
        self.update(json!({"sessionUpdate": "agent_message_chunk", "content": text(t)}));
    }

    fn call(&self, id: String, name: &str, title: &str, path: Option<&str>, status: &str) {
        let mut v = json!({"sessionUpdate": "tool_call", "toolCallId": id, "title": title,
                           "kind": kind(name), "status": status});
        if let Some(p) = path.filter(|p| !p.is_empty()) {
            v["locations"] = json!([{"path": self.root.join(p)}]);
        }
        self.update(v);
    }
}

impl Ui for Editor {
    fn event(&self, e: Event) {
        match e {
            Event::Text(t) => self.say(&t),
            Event::TextEnd => self.say("\n\n"),
            Event::ToolStart { id, title, name, path } => {
                let id = format!("call-{id}");
                self.call(id.clone(), &name, &title, path.as_deref(), "in_progress");
                CALL.set(Some(id));
            }
            Event::ToolEnd { id, title, ok, summary, output, change, .. } => {
                CALL.set(None);
                let mut content = vec![];
                match change {
                    Some(c) => content
                        .push(json!({"type": "diff", "path": c.path, "oldText": c.old, "newText": c.new})),
                    None if !output.is_empty() => {
                        // The editor shows this to a person; the model has the whole text.
                        let short: String = output.chars().take(8_000).collect();
                        content.push(json!({"type": "content", "content": text(&short)}));
                    }
                    None => {}
                }
                self.update(json!({"sessionUpdate": "tool_call_update", "toolCallId": format!("call-{id}"),
                    "title": if summary.is_empty() { title } else { format!("{title} ({summary})") },
                    "status": if ok { "completed" } else { "failed" }, "content": content}));
            }
            Event::Notice(n) => {
                if self.session.lock().unwrap().is_empty() {
                    return self.early.lock().unwrap().push(n);
                }
                self.thought(&n)
            }
            Event::Retry(why) => self.thought(&why),
            Event::Crew(all) => {
                let list: Vec<String> = all.iter().map(|m| format!("{}: {}", m.name, m.task)).collect();
                self.thought(&format!("Agents at work:\n{}", list.join("\n")));
            }
            Event::MemberEnd(i, _, words) => self.thought(&format!("Agent {}: {words}", i + 1)),
            Event::Status(s) => {
                let mut v =
                    json!({"sessionUpdate": "usage_update", "used": s.context_used, "size": s.context_size});
                if s.price_known && !s.plan {
                    v["cost"] = json!({"amount": s.spent, "currency": "USD"});
                }
                self.update(v);
            }
            _ => {}
        }
    }

    fn ask(&self, q: &Question) -> Answer {
        let call = CALL.with_borrow(Clone::clone);
        let id = call.unwrap_or_else(|| format!("ask-{}", self.wire.next.fetch_add(1, Ordering::Relaxed)));
        let body = [q.detail.as_str(), q.reason.as_str()].join("\n");
        let mut options = vec![json!({"optionId": "yes", "name": "Allow", "kind": "allow_once"})];
        if q.can_always {
            options.push(
                json!({"optionId": "always", "name": "Allow, and don't ask again", "kind": "allow_always"}),
            );
        }
        options.push(json!({"optionId": "no", "name": "Reject", "kind": "reject_once"}));
        let params = json!({"sessionId": *self.session.lock().unwrap(), "options": options,
            "toolCall": {"toolCallId": id, "title": q.title, "status": "pending",
                         "content": [{"type": "content", "content": text(body.trim())}]}});
        let r = self.wire.ask("session/request_permission", params, &self.cancel).unwrap_or_default();
        match r["outcome"]["optionId"].as_str().filter(|_| r["outcome"]["outcome"] == "selected") {
            Some("yes") => Answer::Yes,
            Some("always") if q.can_always => Answer::Always,
            _ => Answer::No(None),
        }
    }
}

struct Open {
    agent: Mutex<Agent>,
    tools: Arc<Tools>,
    router: Arc<Router>,
    ui: Arc<Editor>,
    cancel: Cancel,
    busy: AtomicBool,
    /// The chosen model, readable while the agent works.
    choice: Mutex<String>,
}

struct Server {
    wire: Arc<Wire>,
    home: Home,
    config: Config,
    sessions: Mutex<HashMap<String, Arc<Open>>>,
    greeted: AtomicBool,
}

/// Runs until the editor closes the connection.
pub fn run(home: Home, config: Config) {
    let input = std::io::stdin().lock();
    serve(input, Box::new(std::io::stdout()), home, config);
}

fn serve(input: impl BufRead, out: Box<dyn Write + Send>, home: Home, config: Config) {
    let wire = Arc::new(Wire { out: Mutex::new(out), next: AtomicU64::new(1), waiting: Default::default() });
    let s = Arc::new(Server {
        wire,
        home,
        config,
        sessions: Default::default(),
        greeted: AtomicBool::new(false),
    });
    for l in input.lines().map_while(Result::ok).filter(|l| !l.trim().is_empty()) {
        match serde_json::from_str::<Value>(&l) {
            Ok(v) if v.is_object() => s.clone().message(v),
            _ => s.wire.send(
                json!({"jsonrpc": "2.0", "id": null, "error": {"code": -32700, "message": "not valid JSON"}}),
            ),
        }
    }
    // The editor is gone: nobody is left to work for.
    for o in s.sessions.lock().unwrap().values() {
        o.cancel.stop();
    }
}

impl Server {
    fn message(self: Arc<Self>, v: Value) {
        let Some(method) = v["method"].as_str().map(String::from) else {
            let id = v["id"].as_u64();
            if let Some(tx) = id.and_then(|id| self.wire.waiting.lock().unwrap().remove(&id)) {
                let _ = tx.send(v);
            }
            return;
        };
        let (id, p) = (v["id"].clone(), v["params"].clone());
        if id.is_null() {
            if method == "session/cancel"
                && let Ok(o) = self.open(&p)
            {
                o.cancel.stop();
            }
            return;
        }
        if method == "initialize" {
            self.greeted.store(true, Ordering::Relaxed);
            return self.answer(id, Ok(hello(&p)));
        }
        if !self.greeted.load(Ordering::Relaxed) {
            return self.answer(id, Err((-32600, "send initialize first".into())));
        }
        if method == "session/prompt" {
            // Done here and not on the new thread, so a cancel right behind it is not lost.
            match self.open(&p) {
                Ok(o) if o.busy.swap(true, Ordering::SeqCst) => {
                    return self.answer(id, Err((-32600, "this session is still working".into())));
                }
                Ok(o) => o.cancel.reset(),
                Err(e) => return self.answer(id, Err(e)),
            }
        }
        // Reading must go on while the agent works.
        std::thread::spawn(move || {
            let mut after = None;
            let r = self.handle(&method, &p, &mut after);
            self.answer(id, r);
            if let Some(o) = after {
                self.introduce(&o);
            }
        });
    }

    fn answer(&self, id: Value, r: Reply) {
        self.wire.send(match r {
            Ok(v) => json!({"jsonrpc": "2.0", "id": id, "result": v}),
            Err((code, m)) => json!({"jsonrpc": "2.0", "id": id, "error": {"code": code, "message": m}}),
        });
    }

    fn open(&self, p: &Value) -> Result<Arc<Open>, Refusal> {
        let id = p["sessionId"].as_str().unwrap_or("");
        let found = self.sessions.lock().unwrap().get(id).cloned();
        found.ok_or_else(|| (NOT_FOUND, format!("there is no open session `{id}`")))
    }

    fn handle(&self, method: &str, p: &Value, after: &mut Option<Arc<Open>>) -> Reply {
        match method {
            "authenticate" => match has_model(&self.router()) {
                true => Ok(json!({})),
                false => Err(no_login()),
            },
            "session/new" => {
                let (id, o) = self.start(p, None)?;
                let mut r = o.settings();
                r["sessionId"] = id.into();
                *after = Some(o);
                Ok(r)
            }
            "session/load" | "session/resume" => {
                let id = p["sessionId"].as_str().ok_or((INVALID, "sessionId is missing".to_string()))?;
                let (_, o) = self.start(p, Some(id.into()))?;
                if method == "session/load" {
                    o.replay();
                }
                *after = Some(o.clone());
                Ok(o.settings())
            }
            "session/list" => self.list(p),
            "session/close" => {
                self.open(p)?.cancel.stop();
                self.sessions.lock().unwrap().remove(p["sessionId"].as_str().unwrap_or(""));
                Ok(json!({}))
            }
            "session/prompt" => {
                let o = self.open(p)?;
                let r = o.prompt(p);
                o.busy.store(false, Ordering::SeqCst);
                r
            }
            "session/set_mode" => {
                let o = self.open(p)?;
                o.set_mode(p["modeId"].as_str().unwrap_or(""))?;
                o.ui.update(json!({"sessionUpdate": "config_option_update", "configOptions": o.options()}));
                Ok(json!({}))
            }
            "session/set_config_option" => {
                let o = self.open(p)?;
                let v = p["value"].as_str().unwrap_or("");
                match p["configId"].as_str() {
                    Some("mode") => {
                        o.set_mode(v)?;
                        o.ui.update(json!({"sessionUpdate": "current_mode_update", "currentModeId": v}));
                    }
                    Some("model") => o.set_model(v)?,
                    _ => return Err((INVALID, "there is no such option".into())),
                }
                Ok(json!({"configOptions": o.options()}))
            }
            _ => Err((-32601, format!("`{method}` is not supported"))),
        }
    }

    fn router(&self) -> Router {
        Router::new(self.home.clone(), self.config.clone())
    }

    fn start(&self, p: &Value, resume: Option<String>) -> Result<(String, Arc<Open>), Refusal> {
        let cwd = p["cwd"].as_str().filter(|c| Path::new(c).is_absolute());
        let cwd = cwd.ok_or((INVALID, "cwd must be a full path".to_string()))?;
        let root = config::project_root(Path::new(cwd)).map_err(|e| (INVALID, e))?;
        let router = Arc::new(self.router());
        if !has_model(&router) {
            return Err(no_login());
        }
        if let Some(o) = resume.as_ref().and_then(|id| self.sessions.lock().unwrap().remove(id)) {
            o.cancel.stop();
        }
        let cancel = Cancel::default();
        let ui = Arc::new(Editor {
            wire: self.wire.clone(),
            session: Default::default(),
            cancel: cancel.clone(),
            root: root.clone(),
            early: Default::default(),
        });
        let mut o = Options::new(cwd);
        o.mode = self.config.mode;
        o.resume = resume;
        o.servers = p["mcpServers"].as_array().into_iter().flatten().filter_map(server).collect();
        let agent = Agent::new(router.clone(), ui.clone(), cancel.clone(), o).map_err(|e| (INTERNAL, e))?;
        let id = agent.session_id().to_string();
        *ui.session.lock().unwrap() = id.clone();
        if project_extras(&root).is_some_and(|x| !Trust(&self.home).has(&x.name, &x.print)) {
            ui.early.lock().unwrap().push(
                "This project brings its own tools, hooks or skills. They are off until you run `touchdown trust` in its folder.".into(),
            );
        }
        let open = Arc::new(Open {
            tools: agent.tools.clone(),
            choice: Mutex::new(agent.choice.clone()),
            agent: Mutex::new(agent),
            router,
            ui,
            cancel,
            busy: AtomicBool::new(false),
        });
        self.sessions.lock().unwrap().insert(id.clone(), open.clone());
        Ok((id, open))
    }

    /// What the editor should know once it has the session.
    fn introduce(&self, o: &Open) {
        let command = |name: &str, about: &str, hint: Option<&str>| {
            let mut c = json!({"name": name, "description": about});
            if let Some(h) = hint {
                c["input"] = json!({"hint": h});
            }
            c
        };
        let mut list = vec![
            command("undo", "Take back the last change", None),
            command("compact", "Shorten a long conversation", None),
        ];
        let skills = o.tools.skills();
        list.extend(skills.iter().map(|s| command(&s.name, &s.description, Some("what to use it on"))));
        o.ui.update(json!({"sessionUpdate": "available_commands_update", "availableCommands": list}));
        for n in std::mem::take(&mut *o.ui.early.lock().unwrap()) {
            o.ui.thought(&n);
        }
    }

    fn list(&self, p: &Value) -> Reply {
        let Some(cwd) = p["cwd"].as_str() else { return Ok(json!({"sessions": []})) };
        let root = config::project_root(Path::new(cwd)).map_err(|e| (INVALID, e))?;
        let brain = Brain::open(&root, &self.home.0).map_err(|e| (INTERNAL, e.to_string()))?;
        let all: Vec<Value> = Session::list(brain.dir())
            .into_iter()
            .map(|s| json!({"sessionId": s.id, "cwd": cwd, "title": s.title, "updatedAt": date(s.time)}))
            .collect();
        Ok(json!({"sessions": all}))
    }
}

fn no_login() -> Refusal {
    (NO_LOGIN, "No model provider yet. Run `touchdown login` in a terminal.".into())
}

fn has_model(r: &Router) -> bool {
    let model = r.config.read().unwrap().model.clone();
    r.tensorfactory().key.is_some()
        || model.contains(':') && r.target(&model, touchdown_core::router::Level::Balanced).is_ok()
}

fn hello(p: &Value) -> Value {
    // Only an editor that can open a terminal gets this offer.
    let methods = match p["clientCapabilities"]["auth"]["terminal"] == true {
        true => {
            json!([{"id": "terminal-login", "name": "Add a model provider", "type": "terminal", "args": ["login"],
                        "description": "Choose a provider and paste its key"}])
        }
        false => json!([]),
    };
    json!({
        "protocolVersion": 1,
        "agentCapabilities": {
            "loadSession": true,
            "promptCapabilities": {"image": true, "embeddedContext": true},
            "mcpCapabilities": {"http": true},
            "sessionCapabilities": {"list": {}, "resume": {}, "close": {}},
        },
        "agentInfo": {"name": "touchdown", "title": "Touchdown", "version": env!("CARGO_PKG_VERSION")},
        "authMethods": methods,
    })
}

fn server(v: &Value) -> Option<ServerConfig> {
    let pairs = |v: &Value| {
        let list = v.as_array().into_iter().flatten();
        list.filter_map(|p| Some((p["name"].as_str()?.into(), p["value"].as_str()?.into()))).collect()
    };
    let mut c =
        ServerConfig { name: touchdown_core::mcp::clean_name(v["name"].as_str()?), ..Default::default() };
    if v["type"] == "http" {
        c.url = v["url"].as_str()?.into();
        c.headers = pairs(&v["headers"]);
    } else {
        c.command = v["command"].as_str()?.into();
        c.args =
            v["args"].as_array().into_iter().flatten().filter_map(|a| Some(a.as_str()?.into())).collect();
        c.env = pairs(&v["env"]);
    }
    Some(c)
}

/// `file:///a%20b.rs` → `/a b.rs`.
fn file_path(uri: &str) -> Option<String> {
    let b = uri.strip_prefix("file://")?.as_bytes();
    let (mut out, mut i) = (vec![], 0);
    while i < b.len() {
        let hex = b.get(i + 1..i + 3).filter(|_| b[i] == b'%').and_then(|h| std::str::from_utf8(h).ok());
        match hex.and_then(|h| u8::from_str_radix(h, 16).ok()) {
            Some(c) => {
                out.push(c);
                i += 3;
            }
            None => {
                out.push(b[i]);
                i += 1;
            }
        }
    }
    String::from_utf8(out).ok()
}

/// Seconds since 1970 as `2026-12-22T10:00:00Z`.
fn date(t: u64) -> String {
    // Days to a date, after Howard Hinnant's `civil_from_days`.
    let z = (t / 86_400) as i64 + 719_468;
    let era = z / 146_097;
    let doe = z - era * 146_097;
    let yoe = (doe - doe / 1460 + doe / 36_524 - doe / 146_096) / 365;
    let doy = doe - (365 * yoe + yoe / 4 - yoe / 100);
    let mp = (5 * doy + 2) / 153;
    let (d, m) = (doy - (153 * mp + 2) / 5 + 1, if mp < 10 { mp + 3 } else { mp - 9 });
    let y = yoe + era * 400 + (m <= 2) as i64;
    let s = t % 86_400;
    format!("{y:04}-{m:02}-{d:02}T{:02}:{:02}:{:02}Z", s / 3600, s / 60 % 60, s % 60)
}

impl Open {
    fn mode(&self) -> &'static str {
        self.tools.mode.read().unwrap().name()
    }

    fn set_mode(&self, m: &str) -> Result<(), Refusal> {
        *self.tools.mode.write().unwrap() = match m {
            "auto" => Mode::Auto,
            "ask" => Mode::Ask,
            "plan" => Mode::Plan,
            _ => return Err((INVALID, format!("there is no mode `{m}`"))),
        };
        Ok(())
    }

    fn set_model(&self, m: &str) -> Result<(), Refusal> {
        if self.busy.load(Ordering::SeqCst) {
            return Err((-32600, "the model can be changed when the current work is done".into()));
        }
        let mut a = self.agent.lock().unwrap();
        let old = std::mem::replace(&mut a.choice, m.into());
        if let Err(e) = a.target() {
            a.choice = old;
            return Err((INVALID, e));
        }
        *self.choice.lock().unwrap() = m.into();
        Ok(())
    }

    fn options(&self) -> Value {
        let now = self.choice.lock().unwrap().clone();
        let mut models: Vec<Value> = vec![];
        let mut add = |v: &str, name: &str, about: &str| {
            models.push(json!({"value": v, "name": name, "description": about}));
        };
        if self.router.tensorfactory().key.is_some() {
            add("auto", "Auto", "Balanced, and the best model when stuck");
            add("fast", "Fast", "Lowest price, often slower");
            add("balanced", "Balanced", "Everyday work");
            add("best", "Best", "Hard problems");
            if let Ok(c) = self.router.catalog() {
                for m in c.of(Kind::Language).filter(|m| m.available && m.tools) {
                    add(&m.id, &m.id, &m.price_text);
                }
            }
        }
        for id in self.router.connected() {
            for m in self.router.other_catalog(&id).map(|c| c.models).unwrap_or_default() {
                let name = format!("{id}:{}", m.id);
                add(&name, &name, "");
            }
        }
        if !models.iter().any(|m| m["value"] == now.as_str()) {
            models.insert(0, json!({"value": now, "name": now}));
        }
        let modes: Vec<Value> = modes()
            .iter()
            .map(|(id, name, about)| json!({"value": id, "name": name, "description": about}))
            .collect();
        json!([
            {"id": "mode", "name": "Mode", "category": "mode", "type": "select", "currentValue": self.mode(), "options": modes},
            {"id": "model", "name": "Model", "category": "model", "type": "select", "currentValue": now, "options": models},
        ])
    }

    fn settings(&self) -> Value {
        let list: Vec<Value> = modes()
            .iter()
            .map(|(id, name, about)| json!({"id": id, "name": name, "description": about}))
            .collect();
        json!({"modes": {"currentModeId": self.mode(), "availableModes": list}, "configOptions": self.options()})
    }

    /// Sends the whole conversation so far, as if it happened now.
    fn replay(&self) {
        let a = self.agent.lock().unwrap();
        for m in a.history() {
            match m {
                Message::User { text: t, .. } => {
                    self.ui.update(json!({"sessionUpdate": "user_message_chunk", "content": text(t)}));
                }
                Message::Assistant { text: t, calls, .. } => {
                    if !t.is_empty() {
                        self.ui.say(t);
                    }
                    for c in calls {
                        let args: Value = serde_json::from_str(&c.arguments).unwrap_or_default();
                        let title = self.tools.title(&c.name, &args);
                        self.ui.call(
                            format!("old-{}", c.id),
                            &c.name,
                            &title,
                            args["path"].as_str(),
                            "completed",
                        );
                    }
                }
                Message::Tool { .. } => {}
            }
        }
    }

    fn prompt(&self, p: &Value) -> Reply {
        let mut a = self.agent.lock().unwrap();
        let (mut words, mut extra, mut images) = (String::new(), String::new(), vec![]);
        for b in p["prompt"].as_array().into_iter().flatten() {
            let s = |v: &Value| v.as_str().unwrap_or("").to_string();
            match b["type"].as_str() {
                Some("text") => words += &s(&b["text"]),
                Some("image") => images.push(Image { mime: s(&b["mimeType"]), base64: s(&b["data"]) }),
                Some("resource_link") => {
                    let uri = s(&b["uri"]);
                    match file_path(&uri) {
                        Some(f) => {
                            let f = Path::new(&f)
                                .strip_prefix(a.root())
                                .map_or(f.clone(), |r| r.display().to_string());
                            words += &format!(" @{f} ");
                        }
                        None => words += &format!(" {uri} "),
                    }
                }
                // Written by the editor from a file, so it counts as something read and not as a request.
                Some("resource") => {
                    let r = &b["resource"];
                    if let Some(t) = r["text"].as_str() {
                        let uri = s(&r["uri"]);
                        extra +=
                            &format!("\n\n<file path=\"{}\">\n{t}\n</file>", file_path(&uri).unwrap_or(uri));
                    }
                }
                _ => {}
            }
        }
        let words = words.trim();
        if words.is_empty() && extra.is_empty() && images.is_empty() {
            return Err((INVALID, "the prompt is empty".into()));
        }
        let done = |ui: &Editor, r: Result<String, String>| -> Reply {
            ui.say(&r.unwrap_or_else(|e| e));
            Ok(json!({"stopReason": "end_turn"}))
        };
        let (first, rest) = words.split_once(char::is_whitespace).unwrap_or((words, ""));
        let mut words = words.to_string();
        match first.strip_prefix('/') {
            Some("undo") => {
                let r = a.undo();
                return done(&self.ui, r);
            }
            Some("compact") => {
                let r = a.target().and_then(|t| a.shorten(&t).map_err(|e| e.message));
                return done(&self.ui, r.map(|_| "Older messages are now a short summary.".into()));
            }
            Some(name) if self.tools.skills().iter().any(|s| s.name == name) => {
                words = format!("Use the skill `{name}`. {rest}");
            }
            _ => {}
        }
        a.attached = (extra, images);
        match a.turn(&words) {
            Ok(Outcome::Stopped) if self.cancel.is_stopped() => Ok(json!({"stopReason": "cancelled"})),
            Ok(Outcome::Stopped) => Ok(json!({"stopReason": "max_turn_requests"})),
            Ok(o) => {
                if o == Outcome::Failing {
                    self.ui.say("The check still fails.");
                }
                Ok(json!({"stopReason": "end_turn"}))
            }
            Err(_) if self.cancel.is_stopped() => Ok(json!({"stopReason": "cancelled"})),
            Err(e) => Err((INTERNAL, e)),
        }
    }
}

fn modes() -> [(&'static str, &'static str, &'static str); 3] {
    [
        ("auto", "Auto", "Works alone; risky steps are checked by a second model"),
        ("ask", "Ask", "You approve every change"),
        ("plan", "Plan", "Reads and plans, changes nothing"),
    ]
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::io::{BufReader, PipeReader, PipeWriter};
    use touchdown_core::config::ProviderConfig;
    use touchdown_models::fake::{Answer as Say, Fake};

    struct Client {
        to: PipeWriter,
        from: BufReader<PipeReader>,
        updates: Vec<Value>,
        /// How to answer a permission question.
        permit: &'static str,
    }

    impl Client {
        fn send(&mut self, v: Value) {
            writeln!(self.to, "{v}").unwrap();
        }
        fn next(&mut self) -> Value {
            let mut l = String::new();
            assert!(self.from.read_line(&mut l).unwrap() > 0, "the server ended");
            serde_json::from_str(&l).unwrap()
        }
        fn until(&mut self, id: u64) -> Value {
            loop {
                let v = self.next();
                if v["method"] == "session/update" {
                    self.updates.push(v["params"]["update"].clone());
                } else if v["method"] == "session/request_permission" {
                    let outcome = json!({"outcome": "selected", "optionId": self.permit});
                    self.send(json!({"jsonrpc": "2.0", "id": v["id"], "result": {"outcome": outcome}}));
                } else if v["id"] == id {
                    return v;
                }
            }
        }
        fn ask(&mut self, id: u64, method: &str, params: Value) -> Value {
            self.send(json!({"jsonrpc": "2.0", "id": id, "method": method, "params": params}));
            self.until(id)
        }
        fn kinds(&self) -> Vec<&str> {
            self.updates.iter().filter_map(|u| u["sessionUpdate"].as_str()).collect()
        }
    }

    fn bed(name: &str, fake: &Fake) -> (Client, PathBuf) {
        let dir = std::env::temp_dir().join(format!("td-acp-{name}-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(dir.join("app/.git")).unwrap();
        std::fs::write(dir.join("app/a.txt"), "x\n").unwrap();
        let mut config = Config { model: "own:m".into(), ..Default::default() };
        config
            .providers
            .insert("own".into(), ProviderConfig { base_url: fake.url.clone(), ..Default::default() });
        let (r, to) = std::io::pipe().unwrap();
        let (from, w) = std::io::pipe().unwrap();
        let home = Home(dir.join("home"));
        std::thread::spawn(move || serve(BufReader::new(r), Box::new(w), home, config));
        let c = Client { to, from: BufReader::new(from), updates: vec![], permit: "yes" };
        (c, dir.join("app").canonicalize().unwrap())
    }

    #[test]
    fn an_editor_works_with_a_session() {
        let edit = |o: &str, n: &str| Say::call("edit_file", json!({"path": "a.txt", "old": o, "new": n}));
        let f = Fake::new(vec![
            Say::text("hi"),
            edit("x", "y"),
            Say::text("done"),
            edit("y", "z"),
            Say::text("no"),
        ]);
        let (mut c, app) = bed("work", &f);
        assert_eq!(c.ask(1, "session/new", json!({}))["error"]["code"], -32600, "initialize comes first");
        let r = c.ask(
            2,
            "initialize",
            json!({"protocolVersion": 1, "clientCapabilities": {"auth": {"terminal": true}}}),
        );
        assert_eq!(r["result"]["protocolVersion"], 1);
        assert_eq!(r["result"]["authMethods"][0]["args"][0], "login");
        assert_eq!(c.ask(3, "session/new", json!({"cwd": "relative"}))["error"]["code"], INVALID);
        let r = c.ask(4, "session/new", json!({"cwd": app, "mcpServers": []}));
        let id = r["result"]["sessionId"].as_str().unwrap().to_string();
        assert_eq!(r["result"]["modes"]["currentModeId"], "auto");
        assert_eq!(r["result"]["configOptions"][1]["currentValue"], "own:m");

        let prompt = |t: &str| {
            json!({"sessionId": id, "prompt": [{"type": "text", "text": t},
                {"type": "resource", "resource": {"uri": "file:///n%20b.txt", "text": "from the editor"}}]})
        };
        assert_eq!(c.ask(5, "session/prompt", prompt("hello"))["result"]["stopReason"], "end_turn");
        let sent = f.chats()[0]["messages"].to_string();
        assert!(sent.contains("/n b.txt") && sent.contains("from the editor"), "{sent}");

        assert_eq!(
            c.ask(6, "session/set_mode", json!({"sessionId": id, "modeId": "ask"}))["result"],
            json!({})
        );
        assert!(c.kinds().contains(&"config_option_update"));
        assert_eq!(c.ask(7, "session/prompt", prompt("change it"))["result"]["stopReason"], "end_turn");
        assert_eq!(std::fs::read_to_string(app.join("a.txt")).unwrap(), "y\n");
        let end = c.updates.iter().find(|u| u["content"][0]["type"] == "diff").unwrap();
        assert_eq!(
            (&end["content"][0]["oldText"], &end["content"][0]["newText"]),
            (&json!("x\n"), &json!("y\n"))
        );
        assert_eq!(end["status"], "completed");
        c.permit = "no";
        c.ask(8, "session/prompt", prompt("again"));
        assert_eq!(std::fs::read_to_string(app.join("a.txt")).unwrap(), "y\n");
        assert!(c.updates.iter().any(|u| u["status"] == "failed"));

        let list = c.ask(9, "session/list", json!({"cwd": app}));
        assert_eq!(list["result"]["sessions"][0]["sessionId"], id.as_str());
        c.ask(10, "session/close", json!({"sessionId": id}));
        assert_eq!(c.ask(11, "session/prompt", prompt("x"))["error"]["code"], NOT_FOUND);
        c.updates.clear();
        let r = c.ask(12, "session/load", json!({"sessionId": id, "cwd": app, "mcpServers": []}));
        assert!(r["result"]["modes"].is_object(), "{r}");
        assert!(c.kinds().contains(&"user_message_chunk") && c.kinds().contains(&"tool_call"));
        assert_eq!(c.ask(13, "nope", json!({}))["error"]["code"], -32601);
    }

    #[test]
    fn cancel_ends_the_turn_properly() {
        let f = Fake::with(|_| {
            std::thread::sleep(Duration::from_millis(1500));
            Say::text("late")
        });
        let (mut c, app) = bed("stop", &f);
        c.ask(1, "initialize", json!({"protocolVersion": 1}));
        let id = c.ask(2, "session/new", json!({"cwd": app}))["result"]["sessionId"].clone();
        let p = json!({"sessionId": id, "prompt": [{"type": "text", "text": "go"}]});
        c.send(json!({"jsonrpc": "2.0", "id": 3, "method": "session/prompt", "params": p}));
        assert_eq!(c.ask(4, "session/prompt", p)["error"]["code"], -32600, "one at a time");
        c.send(json!({"jsonrpc": "2.0", "method": "session/cancel", "params": {"sessionId": id}}));
        assert_eq!(c.until(3)["result"]["stopReason"], "cancelled");
    }

    #[test]
    fn dates() {
        assert_eq!(date(0), "1970-01-01T00:00:00Z");
        assert_eq!(date(1_709_210_096), "2024-02-29T12:34:56Z");
    }
}
