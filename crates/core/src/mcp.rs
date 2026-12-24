//! Tool servers (MCP): programs on this computer, or servers at a web address.
//!
//! Two generations of the protocol are in use. The one from 2026-07-28 has no opening handshake; every
//! request says which version it speaks. Older servers want `initialize` first.

use crate::Result;
use crate::config::Home;
use crate::redact::{hide_learned, learn, secret_env};
use crate::signin::{self, Access};
use serde_json::{Value, json};
use std::collections::{HashMap, HashSet};
use std::io::{BufRead, BufReader, Write};
use std::path::Path;
use std::process::{Child, ChildStdin, Command, Stdio};
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Arc, Mutex, OnceLock, mpsc};
use std::time::{Duration, Instant};
use touchdown_models::oauth::{App, challenge_value};
use touchdown_models::{Cancel, Secret, ToolSpec, media, rpc};

const NEW: &str = "2026-07-28";
const OLD: &str = "2025-06-18";

#[derive(Clone, Debug, Default, PartialEq)]
pub struct ServerConfig {
    pub name: String,
    pub command: String,
    pub args: Vec<String>,
    pub env: Vec<(String, String)>,
    /// Set for a server at a web address; `command` is empty then.
    pub url: String,
    pub headers: Vec<(String, String)>,
    /// For a browser sign-in where the server does not register programs by itself.
    pub oauth: App,
    /// Variables of the user's computer that this server gets.
    pub uses: Vec<String>,
}

impl ServerConfig {
    pub fn line(&self) -> String {
        if !self.url.is_empty() {
            return self.url.clone();
        }
        std::iter::once(&self.command).chain(&self.args).cloned().collect::<Vec<_>>().join(" ")
    }

    /// One line for the question whether a project may use it.
    pub fn summary(&self) -> String {
        let what = match self.url.is_empty() {
            true => format!("start the program `{}` (tool server \"{}\")", self.line(), self.name),
            false => format!("connect to {} (tool server \"{}\")", self.url, self.name),
        };
        match self.uses.is_empty() {
            true => what,
            false => format!("{what} and give it {}", self.uses.join(", ")),
        }
    }
}

/// Only letters, digits, `-` and `_`, so it fits in a tool name.
pub fn clean_name(name: &str) -> String {
    name.chars().map(|c| if c.is_ascii_alphanumeric() || c == '-' { c } else { '_' }).collect()
}

/// Reads the usual `{"mcpServers": {...}}` file.
pub fn read(path: &Path) -> Result<Vec<ServerConfig>> {
    let Ok(text) = std::fs::read_to_string(path) else { return Ok(vec![]) };
    let v: Value =
        serde_json::from_str(&text).map_err(|e| format!("{} has a mistake: {e}", path.display()))?;
    let servers = v["mcpServers"].as_object().cloned().unwrap_or_default();
    let mut out = vec![];
    for (name, s) in servers.into_iter().filter(|(_, s)| s["disabled"] != true) {
        let mut c = ServerConfig { name: clean_name(&name), ..Default::default() };
        let mut pairs = |v: &Value| -> Vec<(String, String)> {
            let list = v.as_object().into_iter().flatten();
            list.filter_map(|(k, v)| Some((k.clone(), expand(v.as_str()?, &mut c.uses)))).collect()
        };
        c.env = pairs(&s["env"]);
        c.headers = pairs(&s["headers"]);
        if let Some(url) = s["url"].as_str() {
            c.url = expand(url, &mut c.uses);
            let mut text =
                |k: &str| s["oauth"][k].as_str().map(|v| expand(v, &mut c.uses)).unwrap_or_default();
            c.oauth = App {
                client: text("clientId"),
                secret: Some(text("clientSecret")).filter(|s| !s.is_empty()).map(Secret::new),
                scope: text("scope"),
            };
        } else if let Some(command) = s["command"].as_str() {
            c.command = command.into();
            c.args =
                s["args"].as_array().into_iter().flatten().filter_map(|a| Some(a.as_str()?.into())).collect();
        } else {
            continue;
        }
        out.push(c);
    }
    Ok(out)
}

/// Fills in `${NAME}` and `${NAME:-otherwise}` and notes which names were used.
fn expand(v: &str, uses: &mut Vec<String>) -> String {
    let (mut out, mut rest) = (String::new(), v);
    while let Some((before, after)) = rest.split_once("${") {
        let Some((inside, more)) = after.split_once('}') else { break };
        let (name, other) = inside.split_once(":-").unwrap_or((inside, ""));
        out += before;
        out += &std::env::var(name).unwrap_or_else(|_| other.into());
        if !uses.iter().any(|u| u == name) {
            uses.push(name.into());
        }
        rest = more;
    }
    out + rest
}

type Waiting = Arc<Mutex<HashMap<u64, mpsc::Sender<Value>>>>;

/// How messages reach the server.
enum Link {
    Program {
        child: Mutex<Child>,
        stdin: Arc<Mutex<ChildStdin>>,
        waiting: Waiting,
    },
    Web {
        url: String,
        headers: Vec<(String, String)>,
        session: Mutex<Option<String>>,
        access: Option<Access>,
    },
}

pub struct Server {
    pub name: String,
    pub tools: Vec<ToolSpec>,
    read_only: Vec<String>,
    /// Arguments that must also be sent as headers: tool, argument, header.
    in_headers: Vec<(String, String, String)>,
    link: Link,
    next: AtomicU64,
    /// Speaks the version without a handshake.
    new: bool,
    /// The older version both sides agreed on.
    version: OnceLock<String>,
}

/// Why a request got no result.
#[derive(Debug, Default)]
struct Fail {
    /// 0 when no server answered.
    status: u16,
    code: i64,
    text: String,
    data: Value,
}

impl From<String> for Fail {
    fn from(text: String) -> Fail {
        Fail { text, ..Default::default() }
    }
}

impl Drop for Server {
    fn drop(&mut self) {
        match &self.link {
            Link::Program { child, .. } => {
                let mut c = child.lock().unwrap();
                let _ = c.kill();
                let _ = c.wait();
            }
            Link::Web { url, session, .. } if session.lock().unwrap().is_some() => {
                rpc::close(url, &self.signed_headers());
            }
            Link::Web { .. } => {}
        }
    }
}

fn send(stdin: &Mutex<ChildStdin>, v: &Value) -> std::io::Result<()> {
    let mut w = stdin.lock().unwrap();
    w.write_all(format!("{v}\n").as_bytes())?;
    w.flush()
}

/// The server asks us something. We offer nothing beyond tools.
fn answer_to(v: &Value) -> Option<Value> {
    if v["id"].is_null() {
        return None;
    }
    Some(match v["method"] == "ping" {
        true => json!({"jsonrpc": "2.0", "id": v["id"], "result": {}}),
        false => {
            json!({"jsonrpc": "2.0", "id": v["id"], "error": {"code": -32601, "message": "not supported"}})
        }
    })
}

fn start_program(c: &ServerConfig, root: &Path) -> Result<Link> {
    let mut cmd = Command::new(&c.command);
    cmd.args(&c.args).current_dir(root).stdin(Stdio::piped()).stdout(Stdio::piped()).stderr(Stdio::null());
    // A server gets only the secrets its own settings name.
    for (k, _) in std::env::vars().filter(|(k, _)| secret_env(k)) {
        cmd.env_remove(k);
    }
    cmd.envs(c.env.iter().cloned());
    let mut child = cmd.spawn().map_err(|e| format!("{}: could not start `{}`: {e}", c.name, c.command))?;
    let stdin = Arc::new(Mutex::new(child.stdin.take().unwrap()));
    let out = BufReader::new(child.stdout.take().unwrap());
    let waiting: Waiting = Default::default();
    let (table, reply) = (waiting.clone(), stdin.clone());
    std::thread::spawn(move || {
        for line in out.lines().map_while(std::io::Result::ok) {
            let Ok(v) = serde_json::from_str::<Value>(&line) else { continue };
            if v["method"].is_string() {
                if let Some(a) = answer_to(&v) {
                    let _ = send(&reply, &a);
                }
            } else if let Some(tx) = v["id"].as_u64().and_then(|id| table.lock().unwrap().remove(&id)) {
                let _ = tx.send(v);
            }
        }
        // The program ended: wake everyone who is waiting.
        table.lock().unwrap().clear();
    });
    Ok(Link::Program { child: Mutex::new(child), stdin, waiting })
}

/// A header value, in the form the specification gives for anything that is not plain text.
fn header_value(v: &str) -> String {
    let plain = v.bytes().all(|b| (0x20..0x7f).contains(&b)) && v.trim() == v && !v.starts_with("=?base64?");
    if plain { v.into() } else { format!("=?base64?{}?=", media::base64(v.as_bytes())) }
}

/// Which arguments go into headers. `None` when the description breaks the rules; such a tool is left out.
fn header_arguments(schema: &Value) -> Option<Vec<(String, String)>> {
    let mut seen = HashSet::new();
    let mut out = vec![];
    for (name, p) in schema["properties"].as_object().into_iter().flatten() {
        let Some(h) = p.get("x-mcp-header") else { continue };
        let h = h.as_str()?;
        let token =
            !h.is_empty() && h.bytes().all(|b| b.is_ascii_alphanumeric() || b"!#$%&'*+-.^_`|~".contains(&b));
        let simple = matches!(p["type"].as_str(), Some("string" | "integer" | "boolean"));
        if !token || !simple || !seen.insert(h.to_lowercase()) {
            return None;
        }
        out.push((name.clone(), h.to_string()));
    }
    Some(out)
}

impl Server {
    pub fn start(c: &ServerConfig, root: &Path, home: &Home, timeout: Duration) -> Result<Server> {
        let web = !c.url.is_empty();
        let link = match web {
            false => start_program(c, root)?,
            true => {
                if touchdown_models::web::host(&c.url).is_none() {
                    return Err(format!("{}: `{}` is not a web address", c.name, c.url));
                }
                c.oauth.secret.iter().for_each(|s| learn(s.expose()));
                let local = touchdown_models::web::this_computer(&c.url);
                if !local && !c.headers.is_empty() && !c.url.starts_with("https://") {
                    return Err(format!(
                        "{}: use https, or others could read what is in its headers",
                        c.name
                    ));
                }
                Link::Web {
                    url: c.url.clone(),
                    headers: c.headers.clone(),
                    session: Mutex::new(None),
                    access: Access::new(home, c),
                }
            }
        };
        let mut s = Server {
            name: c.name.clone(),
            tools: vec![],
            read_only: vec![],
            in_headers: vec![],
            link,
            next: AtomicU64::new(1),
            new: web,
            version: OnceLock::new(),
        };
        let cancel = Cancel::default();
        if web {
            // The new version first: a server that does not know it says so at once.
            match s.request("server/discover", json!({}), timeout, &cancel) {
                Ok(_) => {}
                Err(f) if matches!(f.code, -32020 | -32021) => {}
                Err(f) if f.code == -32022 => {
                    if !f.data["supported"].as_array().is_some_and(|l| l.iter().any(|v| v == NEW)) {
                        s.new = false;
                        s.hello(timeout, &cancel).map_err(|f| s.why(&f))?;
                    }
                }
                Err(f) if matches!(f.status, 0 | 401 | 403 | 500..) => return Err(s.why(&f)),
                Err(_) => {
                    s.new = false;
                    s.hello(timeout, &cancel).map_err(|f| s.why(&f))?;
                }
            }
        } else if let Err(f) = s.hello(timeout, &cancel) {
            // Almost every program still knows the old greeting, so asking for it first is quicker.
            // One that only speaks the new version refuses it.
            if f.code == 0 {
                return Err(s.why(&f));
            }
            s.new = true;
            s.request("server/discover", json!({}), timeout, &cancel).map_err(|f| s.why(&f))?;
        }
        // On its own line, because reading fills in the server.
        let r = s.read_tools(timeout, &cancel);
        r.map_err(|f| s.why(&f))?;
        Ok(s)
    }

    /// What went wrong, and what the user can do about it.
    fn why(&self, f: &Fail) -> String {
        let own = match &self.link {
            Link::Web { access, .. } => access.as_ref(),
            Link::Program { .. } => None,
        };
        let what = match (f.status, own) {
            (401, Some(a)) => format!("it wants a sign-in. Run {}, or put its key in `headers`", a.command()),
            (401, None) => "it did not accept the key in `headers`".into(),
            (403, Some(a)) if f.data["scope"].is_string() => format!(
                "it needs the rights \"{}\". Add them to \"scope\" under \"oauth\" in its settings, then run {}",
                crate::text::one_line(f.data["scope"].as_str().unwrap_or(""), 200),
                a.command()
            ),
            (403, _) => format!("it refused access: {}", one_reason(f)),
            _ => one_reason(f),
        };
        format!("{}: {what}", self.name)
    }

    /// The opening of the older protocol.
    fn hello(&self, timeout: Duration, cancel: &Cancel) -> Result<(), Fail> {
        let r = self.once(
            "initialize",
            json!({"protocolVersion": OLD, "capabilities": {},
                   "clientInfo": {"name": "touchdown", "version": env!("CARGO_PKG_VERSION")}}),
            timeout,
            cancel,
        )?;
        let _ = self.version.set(r["protocolVersion"].as_str().unwrap_or(OLD).into());
        self.tell(json!({"jsonrpc": "2.0", "method": "notifications/initialized"}), cancel);
        Ok(())
    }

    fn tell(&self, v: Value, cancel: &Cancel) {
        match &self.link {
            Link::Program { stdin, .. } => {
                let _ = send(stdin, &v);
            }
            Link::Web { url, .. } => {
                let headers = self.signed_headers();
                let _ = rpc::post(url, &headers, &v, Duration::from_secs(10), cancel, &|_| true, &mut |_| {});
            }
        }
    }

    fn read_tools(&mut self, timeout: Duration, cancel: &Cancel) -> Result<(), Fail> {
        let mut cursor = Value::Null;
        for _ in 0..50 {
            let params = if cursor.is_null() { json!({}) } else { json!({"cursor": cursor}) };
            let page = self.request("tools/list", params, timeout, cancel)?;
            for t in page["tools"].as_array().into_iter().flatten() {
                let Some(name) = t["name"].as_str() else { continue };
                if self.new && matches!(self.link, Link::Web { .. }) {
                    let Some(h) = header_arguments(&t["inputSchema"]) else { continue };
                    self.in_headers.extend(h.into_iter().map(|(a, h)| (name.to_string(), a, h)));
                }
                if t["annotations"]["readOnlyHint"] == true {
                    self.read_only.push(name.into());
                }
                self.tools.push(ToolSpec {
                    name: name.into(),
                    description: crate::text::one_line(t["description"].as_str().unwrap_or(""), 800),
                    schema: if t["inputSchema"].is_object() {
                        t["inputSchema"].clone()
                    } else {
                        json!({"type": "object"})
                    },
                });
            }
            cursor = page["nextCursor"].clone();
            if cursor.is_null() {
                break;
            }
        }
        Ok(())
    }

    pub fn is_read_only(&self, tool: &str) -> bool {
        self.read_only.iter().any(|t| t == tool)
    }

    /// For messages that nobody waits for: the token as it is, never renewed.
    fn signed_headers(&self) -> Vec<(String, String)> {
        let mut h = self.headers("", &Value::Null);
        if let Link::Web { access: Some(a), .. } = &self.link {
            h.extend(a.saved().map(bearer));
        }
        h
    }

    fn headers(&self, method: &str, params: &Value) -> Vec<(String, String)> {
        let Link::Web { headers, session, .. } = &self.link else { return vec![] };
        let mut h = headers.clone();
        if self.new {
            h.push(("mcp-protocol-version".into(), NEW.into()));
            h.push(("mcp-method".into(), method.into()));
            if let Some(tool) = params["name"].as_str() {
                h.push(("mcp-name".into(), header_value(tool)));
                for (_, arg, name) in self.in_headers.iter().filter(|x| x.0 == tool) {
                    let v = &params["arguments"][arg];
                    let v = v.as_str().map(String::from).or_else(|| (!v.is_null()).then(|| v.to_string()));
                    h.extend(v.map(|v| (format!("mcp-param-{name}"), header_value(&v))));
                }
            }
        } else {
            h.extend(self.version.get().map(|v| ("mcp-protocol-version".into(), v.clone())));
            h.extend(session.lock().unwrap().iter().map(|s| ("mcp-session-id".into(), s.clone())));
        }
        h
    }

    fn request(
        &self,
        method: &str,
        params: Value,
        timeout: Duration,
        cancel: &Cancel,
    ) -> Result<Value, Fail> {
        let r = self.once(method, params.clone(), timeout, cancel);
        // The server forgot our session. Nothing was done, so asking again is safe.
        if let (Err(Fail { status: 404, .. }), false, Link::Web { session, .. }) = (&r, self.new, &self.link)
            && session.lock().unwrap().take().is_some()
        {
            self.hello(timeout, cancel)?;
            return self.once(method, params, timeout, cancel);
        }
        r
    }

    fn once(
        &self,
        method: &str,
        mut params: Value,
        timeout: Duration,
        cancel: &Cancel,
    ) -> Result<Value, Fail> {
        if self.new {
            params["_meta"] = json!({
                "io.modelcontextprotocol/protocolVersion": NEW,
                "io.modelcontextprotocol/clientInfo": {"name": "touchdown", "version": env!("CARGO_PKG_VERSION")},
                "io.modelcontextprotocol/clientCapabilities": {},
            });
        }
        let id = self.next.fetch_add(1, Ordering::Relaxed);
        let headers = self.headers(method, &params);
        let body = json!({"jsonrpc": "2.0", "id": id, "method": method, "params": params});
        let (status, mut v) = match &self.link {
            Link::Program { stdin, waiting, .. } => {
                (200, self.ask_program(stdin, waiting, id, &body, timeout, cancel)?)
            }
            Link::Web { url, session, access, .. } => {
                let ask = |token: Option<String>| {
                    let mut headers = headers.clone();
                    headers.extend(token.map(bearer));
                    rpc::post(
                        url,
                        &headers,
                        &body,
                        timeout,
                        cancel,
                        &|v| v["id"] == id && v["method"].is_null(),
                        &mut |v| {
                            if let Some(answer) = v["method"].is_string().then(|| answer_to(&v)).flatten() {
                                self.tell(answer, cancel);
                            }
                        },
                    )
                    .map_err(|e| Fail::from(e.message))
                };
                let renew = |refused: Option<&str>| match access {
                    Some(a) => a.token(refused),
                    None => Ok(None),
                };
                let token = renew(None)?;
                let mut a = ask(token.clone())?;
                // Refused before anything was done, so asking once more with a new token is safe.
                if a.status == 401 && token.is_some() {
                    a = ask(renew(token.as_deref())?)?;
                }
                if a.status == 403
                    && challenge_value(&a.challenge, "error").as_deref() == Some("insufficient_scope")
                {
                    let data = json!({"scope": challenge_value(&a.challenge, "scope")});
                    return Err(Fail {
                        status: 403,
                        text: "insufficient_scope".into(),
                        data,
                        ..Default::default()
                    });
                }
                if method == "initialize" {
                    *session.lock().unwrap() = a.session;
                }
                let v = a.message.ok_or_else(|| Fail {
                    status: a.status,
                    text: format!("it answered with status {}", a.status),
                    ..Default::default()
                })?;
                (a.status, v)
            }
        };
        if v["error"].is_object() || status >= 400 {
            let e = &v["error"];
            return Err(Fail {
                status,
                code: e["code"].as_i64().unwrap_or(-32603),
                text: e["message"].as_str().or(e.as_str()).unwrap_or("it refused the request").into(),
                data: e["data"].clone(),
            });
        }
        Ok(v["result"].take())
    }

    fn ask_program(
        &self,
        stdin: &Mutex<ChildStdin>,
        waiting: &Waiting,
        id: u64,
        body: &Value,
        timeout: Duration,
        cancel: &Cancel,
    ) -> Result<Value> {
        let (tx, rx) = mpsc::channel();
        waiting.lock().unwrap().insert(id, tx);
        send(stdin, body).map_err(|_| "it is not running".to_string())?;
        let end = Instant::now() + timeout;
        loop {
            match rx.recv_timeout(Duration::from_millis(50)) {
                Ok(v) => return Ok(v),
                Err(mpsc::RecvTimeoutError::Disconnected) => return Err("it stopped".into()),
                Err(_) if cancel.is_stopped() => return Err("stopped".into()),
                Err(_) if Instant::now() > end => {
                    waiting.lock().unwrap().remove(&id);
                    return Err("it did not answer in time".into());
                }
                Err(_) => {}
            }
        }
    }

    pub fn call(&self, tool: &str, args: Value, cancel: &Cancel) -> Result<String> {
        let params = json!({"name": tool, "arguments": args});
        let r =
            self.request("tools/call", params, Duration::from_secs(300), cancel).map_err(|f| self.why(&f))?;
        // We never say that we can ask the user things for a server, so this should not happen.
        if r["resultType"] == "input_required" {
            return Err(format!("{} wants an answer that Touchdown cannot give", self.name));
        }
        let mut text = String::new();
        for c in r["content"].as_array().into_iter().flatten() {
            let s = |v: &Value| v.as_str().unwrap_or("").to_string();
            match c["type"].as_str() {
                Some("text") => text += &s(&c["text"]),
                Some("resource") => text += c["resource"]["text"].as_str().unwrap_or("(file)"),
                Some("resource_link") => text += &format!("{} {}", s(&c["name"]), s(&c["uri"])),
                Some(other) => text += &format!("({other} left out)"),
                None => {}
            }
            text.push('\n');
        }
        if text.trim().is_empty() && !r["structuredContent"].is_null() {
            text = r["structuredContent"].to_string();
        }
        let text = hide_learned(&text);
        if r["isError"] == true { Err(text) } else { Ok(text) }
    }
}

fn one_reason(f: &Fail) -> String {
    crate::text::one_line(&hide_learned(&f.text), 300)
}

fn bearer(token: String) -> (String, String) {
    ("authorization".into(), format!("Bearer {token}"))
}

/// Starts all servers at once. One that fails is reported and skipped.
pub fn start_all(list: &[ServerConfig], root: &Path, home: &Home) -> (Vec<Server>, Vec<String>) {
    // Also hides the tokens of servers that are not used now.
    signin::load(home);
    let results: Vec<_> = std::thread::scope(|s| {
        let jobs: Vec<_> = list
            .iter()
            .map(|c| s.spawn(move || Server::start(c, root, home, Duration::from_secs(20))))
            .collect();
        jobs.into_iter().map(|j| j.join().unwrap_or_else(|_| Err("crashed".into()))).collect()
    });
    let (mut ok, mut bad) = (vec![], vec![]);
    for r in results {
        match r {
            Ok(s) => ok.push(s),
            Err(e) => bad.push(e),
        }
    }
    (ok, bad)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn names_from_the_environment_are_reported() {
        let mut uses = vec![];
        assert_eq!(expand("Bearer ${TD_NOT_SET:-abc}/x", &mut uses), "Bearer abc/x");
        assert_eq!(expand("a ${b", &mut uses), "a ${b");
        assert_eq!(uses, ["TD_NOT_SET"]);
    }

    #[test]
    fn arguments_in_headers() {
        assert_eq!(header_value("eu-west"), "eu-west");
        assert_eq!(header_value("é"), "=?base64?w6k=?=");
        let p = |t: &str, h: &str| json!({"properties": {"r": {"type": t, "x-mcp-header": h}}});
        assert_eq!(header_arguments(&p("string", "Region")).unwrap(), [("r".into(), "Region".into())]);
        assert!(header_arguments(&p("object", "Region")).is_none());
        assert!(header_arguments(&p("string", "Bad\r\nName")).is_none());
        assert!(header_arguments(&json!({"type": "object"})).unwrap().is_empty());
    }
}
