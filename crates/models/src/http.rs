use crate::Provider;
use serde_json::Value;
use std::io::{BufRead, BufReader, Read};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, OnceLock, mpsc};
use std::time::{Duration, Instant};

/// Shared stop button.
#[derive(Clone, Debug, Default)]
pub struct Cancel(Arc<AtomicBool>, Option<Arc<Cancel>>);

impl Cancel {
    /// A button for one part of the work. The big button stops that part too.
    pub fn part(&self) -> Cancel {
        Cancel(Default::default(), Some(Arc::new(self.clone())))
    }
    pub fn stop(&self) {
        self.0.store(true, Ordering::SeqCst)
    }
    pub fn reset(&self) {
        self.0.store(false, Ordering::SeqCst)
    }
    pub fn is_stopped(&self) -> bool {
        self.0.load(Ordering::SeqCst) || self.1.as_ref().is_some_and(|c| c.is_stopped())
    }
    pub fn check(&self) -> Result<(), Error> {
        if self.is_stopped() { Err(Error::new(ErrorKind::Cancelled, "stopped")) } else { Ok(()) }
    }
    pub fn sleep(&self, d: Duration) -> Result<(), Error> {
        let end = Instant::now() + d;
        while Instant::now() < end {
            self.check()?;
            std::thread::sleep(Duration::from_millis(40).min(d));
        }
        self.check()
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ErrorKind {
    Cancelled,
    Network,
    Busy,
    Auth,
    Credit,
    TooLong,
    Refused,
    Invalid,
}

#[derive(Clone, Debug)]
pub struct Error {
    pub kind: ErrorKind,
    pub message: String,
    pub retry_after: Option<u64>,
    /// The server's own name for the problem, and the request field at fault.
    pub code: String,
    pub field: String,
    /// The HTTP status. 0 when the problem came up later, in the middle of the answer.
    pub status: u16,
}

impl std::fmt::Display for Error {
    fn fmt(&self, f: &mut std::fmt::Formatter) -> std::fmt::Result {
        f.write_str(&self.message)
    }
}
impl std::error::Error for Error {}

impl Error {
    pub fn new(kind: ErrorKind, message: impl Into<String>) -> Self {
        Error {
            kind,
            message: message.into(),
            retry_after: None,
            code: String::new(),
            field: String::new(),
            status: 0,
        }
    }

    pub fn can_retry(&self) -> bool {
        matches!(self.kind, ErrorKind::Network | ErrorKind::Busy)
    }

    /// Builds an error from a message inside an answer that began well. Some servers put the status they
    /// would have sent into the code.
    pub fn in_stream(body: &str) -> Self {
        let v: Value = serde_json::from_str(body).unwrap_or(Value::Null);
        let e = v.get("error").unwrap_or(&v);
        let number = |x: &Value| x.as_u64().or_else(|| x.as_str()?.parse().ok());
        let status = [&e["code"], &e["status"]].into_iter().find_map(number);
        let status = status.filter(|s| (400..600).contains(s)).unwrap_or(200);
        Error { status: 0, ..Self::from_response(status as u16, body) }
    }

    /// Builds an error from an HTTP status and an error body.
    pub fn from_response(status: u16, body: &str) -> Self {
        let mut v: Value = serde_json::from_str(body).unwrap_or(Value::Null);
        // Google wraps it in a list.
        if let Some(first) = v.as_array_mut().and_then(|a| a.pop()) {
            v = first;
        }
        let e = v.get("error").unwrap_or(&v);
        // OpenAI puts the reason a ChatGPT plan cannot be used in `code`.
        let plan = e["code"].as_str().filter(|c| c.starts_with("subscription_sharing_"));
        let ty = plan.or(e["type"].as_str()).or(e["code"].as_str()).unwrap_or("");
        let message = e["message"]
            .as_str()
            .or(e.as_str())
            .or(e["detail"].as_str())
            .map(str::to_string)
            .unwrap_or_else(|| format!("the server answered with status {status}"));
        // The name of the problem can be in either field, and some servers only say it in words.
        let names = ["type", "code", "status"].map(|k| e[k].as_str().unwrap_or("").to_lowercase());
        let lower = message.to_lowercase();
        // A limit for the answer alone does not get better with a shorter conversation.
        let answer = lower.contains("max_") && lower.contains("too large") && !lower.contains("input");
        let too_long = status != 429
            && !answer
            && (status == 413
                || names.iter().any(|n| n.contains("context_length") || n.contains("exceed_context"))
                || names[0] == "request_too_large"
                || [
                    "context length",
                    "context_length",
                    "context window",
                    "context size",
                    "context limit",
                    "maximum context",
                    "maximum prompt length",
                    "prompt is too long",
                    "input is too long",
                    "too many tokens",
                    "exceeds the maximum number of tokens",
                    "reduce the length of the messages",
                ]
                .iter()
                .any(|s| lower.contains(s)));
        let kind = match (status, ty) {
            _ if too_long => ErrorKind::TooLong,
            (_, "insufficient_credit" | "spend_limit_reached" | "insufficient_quota") => ErrorKind::Credit,
            (_, "subscription_sharing_usage_limit_exceeded") => ErrorKind::Credit,
            (_, "subscription_sharing_user_not_eligible" | "subscription_sharing_route_not_supported") => {
                ErrorKind::Refused
            }
            (_, "subscription_sharing_usage_unavailable" | "subscription_sharing_user_unavailable") => {
                ErrorKind::Busy
            }
            (402, _) => ErrorKind::Credit,
            (401, _) => ErrorKind::Auth,
            (403, _) => ErrorKind::Refused,
            (408 | 409 | 429 | 500..=599, _) => ErrorKind::Busy,
            (
                _,
                "model_unavailable"
                | "model_starting"
                | "model_busy"
                | "rate_limited"
                | "upstream_error"
                | "overloaded_error"
                | "api_error"
                | "rate_limit_error"
                | "rate_limit_exceeded"
                | "server_error"
                | "internal_server_error"
                | "server_is_overloaded"
                | "slow_down",
            ) => ErrorKind::Busy,
            _ => ErrorKind::Invalid,
        };
        Error {
            kind,
            message,
            retry_after: e["retry_after_s"].as_u64(),
            code: ty.into(),
            field: e["field"].as_str().unwrap_or("").into(),
            status,
        }
    }

    /// Turns a server's answer into advice. TensorFactory's codes are stable, so its texts are written here.
    pub(crate) fn cleaned(mut self, p: &Provider) -> Self {
        if p.is_tensorfactory() && !self.code.is_empty() {
            self.message = match (self.kind, self.code.as_str()) {
                (ErrorKind::TooLong, _) => "The conversation is too long for this model.".into(),
                (_, "rate_limited") => "Too many requests right now.".into(),
                (_, "model_starting") => "The model is starting up.".into(),
                (ErrorKind::Busy, _) => "This model is busy or unavailable right now.".into(),
                (_, "real_person") => {
                    "TensorFactory does not make or edit media of real, identifiable people.".into()
                }
                (_, "terms_not_accepted") => {
                    "This model needs you to accept its terms at https://tensorfactory.ai first.".into()
                }
                (_, "region_not_supported") => "This model is not offered in your country.".into(),
                (_, "spend_limit_reached") => "You reached your monthly spending limit.".into(),
                (ErrorKind::Credit, _) => "Your TensorFactory credit does not cover this.".into(),
                (_, "model_not_found" | "not_available") => {
                    "This model is not available. See `touchdown models`.".into()
                }
                (_, code) if self.field.is_empty() => format!("TensorFactory refused the request ({code})."),
                (_, code) => format!("TensorFactory refused the request ({code}: {}).", self.field),
            };
        }
        match self.code.as_str() {
            "subscription_sharing_usage_limit_exceeded" => {
                self.message = "You reached the limit of your ChatGPT plan. See https://chatgpt.com/settings/usage, or switch with /model.".into();
            }
            "subscription_sharing_user_not_eligible" => {
                self.message = "This ChatGPT account cannot be used in other programs.".into();
            }
            _ => {}
        }
        match self.kind {
            ErrorKind::Auth if p.id == "chatgpt" => {
                self.message = "Your ChatGPT sign-in was not accepted. Run `touchdown login chatgpt`.".into();
            }
            ErrorKind::Auth => {
                self.message =
                    format!("{} did not accept the API key. Run `touchdown login {}`.", p.id, p.id);
            }
            ErrorKind::Credit if p.is_tensorfactory() => {
                self.message += " Add credit at https://tensorfactory.ai/billing";
            }
            _ => {}
        }
        self
    }
}

pub(crate) fn agent() -> &'static ureq::Agent {
    static AGENT: OnceLock<ureq::Agent> = OnceLock::new();
    AGENT.get_or_init(|| {
        ureq::Agent::config_builder()
            .http_status_as_error(false)
            .timeout_connect(Some(Duration::from_secs(20)))
            .user_agent(concat!("touchdown/", env!("CARGO_PKG_VERSION")))
            .build()
            .into()
    })
}

fn net(e: ureq::Error) -> Error {
    Error::new(ErrorKind::Network, format!("connection problem: {e}"))
}

pub(crate) enum Line {
    Data(String),
    Other,
    Failed(Error),
    End,
}

/// Runs a streaming POST on its own thread so the caller can stop waiting at any moment.
pub(crate) fn stream(url: String, headers: Vec<(String, String)>, body: String) -> mpsc::Receiver<Line> {
    let (tx, rx) = mpsc::channel();
    std::thread::spawn(move || {
        let mut req = agent().post(&url).header("content-type", "application/json");
        for (k, v) in &headers {
            req = req.header(k, v);
        }
        let resp = match req.send(body.as_bytes()) {
            Ok(r) => r,
            Err(e) => {
                let _ = tx.send(Line::Failed(net(e)));
                return;
            }
        };
        let status = resp.status().as_u16();
        let retry = resp.headers().get("retry-after").and_then(|v| v.to_str().ok()?.parse().ok());
        let mut reader = BufReader::new(resp.into_body().into_reader());
        if status >= 400 {
            let mut text = String::new();
            let _ = reader.take(64 * 1024).read_to_string(&mut text);
            let mut e = Error::from_response(status, &text);
            e.retry_after = e.retry_after.or(retry);
            let _ = tx.send(Line::Failed(e));
            return;
        }
        let mut line = String::new();
        loop {
            line.clear();
            let msg = match reader.read_line(&mut line) {
                Ok(0) => Line::End,
                Ok(_) => match line.trim_end().strip_prefix("data:") {
                    Some(d) => Line::Data(d.trim_start().to_string()),
                    None => Line::Other,
                },
                Err(e) => Line::Failed(Error::new(ErrorKind::Network, format!("connection dropped: {e}"))),
            };
            let stop = matches!(msg, Line::End | Line::Failed(_));
            if tx.send(msg).is_err() || stop {
                return;
            }
        }
    });
    rx
}

pub(crate) enum Body {
    None,
    Json(Value),
    /// Content type and bytes.
    Raw(String, Vec<u8>),
}

impl Provider {
    /// One plain request. Returns the content type and the bytes.
    pub(crate) fn call(
        &self,
        method: &str,
        path: &str,
        extra: &[(&str, &str)],
        body: Body,
    ) -> Result<(String, Vec<u8>), Error> {
        let url = if path.starts_with("http") { path.to_string() } else { self.url(path) };
        // The key only ever goes to the provider's own server.
        let headers =
            if url.starts_with(self.base_url.trim_end_matches('/')) { self.headers() } else { vec![] };
        let all = headers.iter().map(|(k, v)| (k.as_str(), v.as_str())).chain(extra.iter().copied());
        let limit = Some(Duration::from_secs(660));
        let sent = match method {
            "GET" | "DELETE" => {
                let mut r = if method == "GET" { agent().get(&url) } else { agent().delete(&url) };
                for (k, v) in all {
                    r = r.header(k, v);
                }
                r.config().timeout_global(limit).build().call()
            }
            _ => {
                let mut r = agent().post(&url);
                for (k, v) in all {
                    r = r.header(k, v);
                }
                let r = r.config().timeout_global(limit).build();
                match body {
                    Body::None => r.send_empty(),
                    Body::Json(v) => {
                        r.header("content-type", "application/json").send(v.to_string().as_bytes())
                    }
                    Body::Raw(ty, bytes) => r.header("content-type", &ty).send(&bytes[..]),
                }
            }
        };
        let resp = sent.map_err(net)?;
        let status = resp.status().as_u16();
        let ty = resp.headers().get("content-type").and_then(|v| v.to_str().ok()).unwrap_or("").to_string();
        let mut bytes = Vec::new();
        resp.into_body()
            .into_reader()
            .take(512 * 1024 * 1024)
            .read_to_end(&mut bytes)
            .map_err(|e| Error::new(ErrorKind::Network, format!("connection dropped: {e}")))?;
        if status >= 400 {
            return Err(Error::from_response(status, &String::from_utf8_lossy(&bytes)).cleaned(self));
        }
        Ok((ty, bytes))
    }

    pub(crate) fn json(&self, method: &str, path: &str, body: Body) -> Result<Value, Error> {
        let (_, bytes) = self.call(method, path, &[], body)?;
        serde_json::from_slice(&bytes)
            .map_err(|_| Error::new(ErrorKind::Network, "the server sent an unreadable answer"))
    }
}
