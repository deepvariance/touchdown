//! JSON messages over HTTP, answered with one object or a stream of them. Used by tool servers (MCP).

use crate::{Cancel, Error, ErrorKind};
use serde_json::Value;
use std::io::{BufRead, BufReader, Read};
use std::sync::{OnceLock, mpsc};
use std::time::{Duration, Instant};

#[derive(Debug, Default)]
pub struct Answer {
    pub status: u16,
    /// The session the server opened for us.
    pub session: Option<String>,
    /// What a server that wants a sign-in says about it (`WWW-Authenticate`).
    pub challenge: String,
    /// The message that ended the wait, if any.
    pub message: Option<Value>,
}

enum Part {
    Head(u16, Option<String>, String),
    Message(Value),
    Failed(String),
    End,
}

fn agent() -> &'static ureq::Agent {
    static AGENT: OnceLock<ureq::Agent> = OnceLock::new();
    AGENT.get_or_init(|| {
        ureq::Agent::config_builder()
            .http_status_as_error(false)
            // The headers may hold a password, so they never follow a redirect to another place.
            .max_redirects(0)
            .max_redirects_will_error(false)
            .timeout_connect(Some(Duration::from_secs(20)))
            .user_agent(concat!("touchdown/", env!("CARGO_PKG_VERSION")))
            .build()
            .into()
    })
}

/// Reads events until a blank line ends each one; `data:` lines of one event belong together.
fn events(r: impl BufRead, tx: &mpsc::Sender<Part>) {
    let mut data = String::new();
    for line in r.lines() {
        let Ok(line) = line else {
            let _ = tx.send(Part::Failed("the connection broke off".into()));
            return;
        };
        if let Some(d) = line.strip_prefix("data:") {
            if !data.is_empty() {
                data.push('\n');
            }
            data += d.strip_prefix(' ').unwrap_or(d);
        } else if line.is_empty() && !data.is_empty() {
            if let Ok(v) = serde_json::from_str(&data)
                && tx.send(Part::Message(v)).is_err()
            {
                return;
            }
            data.clear();
        }
    }
    if let Ok(v) = serde_json::from_str(&data) {
        let _ = tx.send(Part::Message(v));
    }
    let _ = tx.send(Part::End);
}

/// Posts `body` and waits for the message that `is_mine` accepts. Others go to `on_other`.
/// Leaving early closes the connection.
pub fn post(
    url: &str,
    headers: &[(String, String)],
    body: &Value,
    timeout: Duration,
    cancel: &Cancel,
    is_mine: &dyn Fn(&Value) -> bool,
    on_other: &mut dyn FnMut(Value),
) -> Result<Answer, Error> {
    let (tx, rx) = mpsc::channel();
    let (url, headers, body) = (url.to_string(), headers.to_vec(), body.to_string());
    std::thread::spawn(move || {
        let mut r = agent()
            .post(&url)
            .header("content-type", "application/json")
            .header("accept", "application/json, text/event-stream");
        for (k, v) in &headers {
            r = r.header(k, v);
        }
        let r = match r.send(body.as_bytes()) {
            Ok(r) => r,
            Err(e) => {
                let _ = tx.send(Part::Failed(e.to_string()));
                return;
            }
        };
        let head = |n: &str| r.headers().get(n).and_then(|v| v.to_str().ok()).map(String::from);
        let stream = head("content-type").is_some_and(|t| t.contains("event-stream"));
        let wants = r.headers().get_all("www-authenticate").iter().filter_map(|v| v.to_str().ok());
        let wants = wants.collect::<Vec<_>>().join(", ");
        let _ = tx.send(Part::Head(r.status().as_u16(), head("mcp-session-id"), wants));
        let body = BufReader::new(r.into_body().into_reader());
        if stream {
            return events(body, &tx);
        }
        let mut text = String::new();
        let _ = body.take(64 << 20).read_to_string(&mut text);
        if let Ok(v) = serde_json::from_str(&text) {
            let _ = tx.send(Part::Message(v));
        }
        let _ = tx.send(Part::End);
    });
    let end = Instant::now() + timeout;
    let mut a = Answer::default();
    loop {
        cancel.check()?;
        match rx.recv_timeout(Duration::from_millis(40)) {
            Ok(Part::Head(status, session, challenge)) => {
                (a.status, a.session, a.challenge) = (status, session, challenge)
            }
            // An error may come back without the id of its request.
            Ok(Part::Message(v)) if is_mine(&v) || a.status >= 400 => {
                a.message = Some(v);
                return Ok(a);
            }
            Ok(Part::Message(v)) => on_other(v),
            Ok(Part::Failed(m)) => return Err(Error::new(ErrorKind::Network, m)),
            Ok(Part::End) | Err(mpsc::RecvTimeoutError::Disconnected) => return Ok(a),
            Err(_) if Instant::now() > end => {
                return Err(Error::new(ErrorKind::Network, "no answer in time"));
            }
            Err(_) => {}
        }
    }
}

/// Tells a server that a session is over. Whatever it answers is fine.
pub fn close(url: &str, headers: &[(String, String)]) {
    let mut r = agent().delete(url);
    for (k, v) in headers {
        r = r.header(k, v);
    }
    let _ = r.config().timeout_global(Some(Duration::from_secs(2))).build().call();
}
