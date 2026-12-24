//! Talks to model APIs. Knows nothing about tools, files or the screen.

mod anthropic;
pub mod catalog;
pub mod chatgpt;
pub mod fake;
mod http;
pub mod login;
pub mod media;
pub mod oauth;
mod openai;
mod responses;
pub mod rpc;
mod types;
pub mod web;

pub use catalog::{Catalog, Kind, ModelInfo};
pub use http::{Cancel, Error, ErrorKind};
pub use types::*;

use std::sync::{Mutex, mpsc};
use std::time::{Duration, Instant};

pub const TENSORFACTORY_URL: &str = "https://api.tensorfactory.ai/v1";

/// The request format a provider understands.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Wire {
    OpenAi,
    Anthropic,
    /// OpenAI's newer format, used with a ChatGPT plan.
    Responses,
}

/// One place that serves models. `id` is `tensorfactory`, `openai`, `anthropic` or a name the user chose.
#[derive(Clone)]
pub struct Provider {
    pub id: String,
    pub wire: Wire,
    pub base_url: String,
    pub key: Option<Secret>,
}

impl Provider {
    pub fn tensorfactory(key: Option<Secret>) -> Self {
        Provider { id: "tensorfactory".into(), wire: Wire::OpenAi, base_url: TENSORFACTORY_URL.into(), key }
    }

    pub fn is_tensorfactory(&self) -> bool {
        self.id == "tensorfactory"
    }

    fn url(&self, path: &str) -> String {
        format!("{}/{}", self.base_url.trim_end_matches('/'), path.trim_start_matches('/'))
    }

    fn headers(&self) -> Vec<(String, String)> {
        let mut h = Vec::new();
        if let Some(key) = &self.key {
            match self.wire {
                Wire::OpenAi | Wire::Responses => {
                    h.push(("authorization".into(), format!("Bearer {}", key.expose())))
                }
                Wire::Anthropic => h.push(("x-api-key".into(), key.expose().into())),
            }
        }
        if self.wire == Wire::Anthropic {
            h.push(("anthropic-version".into(), "2023-06-01".into()));
        }
        h
    }

    /// Checks the key without spending anything: an empty chat request is refused as incomplete
    /// (400) when the key is good, and as unknown (401) when it is not.
    pub fn test_key(&self) -> Result<(), Error> {
        match self.call("POST", "chat/completions", &[], http::Body::Json(serde_json::json!({}))) {
            Err(e) if e.kind != ErrorKind::Invalid => Err(e),
            _ => Ok(()),
        }
    }

    /// Sends one request and streams the answer. Retries busy servers and dropped connections.
    ///
    /// Not every model takes an effort, and there is no common way to ask. So one that refuses the
    /// request is asked again without it, and if that works, it is never sent to that model again.
    pub fn complete(
        &self,
        req: &Request,
        cancel: &Cancel,
        on: &mut dyn FnMut(Delta),
    ) -> Result<Reply, Error> {
        static WITHOUT: Mutex<Vec<String>> = Mutex::new(Vec::new());
        let name = format!("{} {} {}", self.id, self.base_url, req.model);
        let known = req.effort.is_some() && WITHOUT.lock().unwrap().contains(&name);
        let plain = Request { effort: None, ..*req };
        let mut began = false;
        let first = self.patiently(if known { &plain } else { req }, cancel, &mut |d| {
            began |= !matches!(d, Delta::Retry { .. });
            on(d)
        });
        // Once the answer has begun, the effort was accepted.
        let refused = |e: &Error| e.kind == ErrorKind::Invalid && matches!(e.status, 0 | 400 | 422);
        match first {
            Err(e) if refused(&e) && !began && req.effort.is_some() && !known => {
                let reply = self.patiently(&plain, cancel, on)?;
                WITHOUT.lock().unwrap().push(name);
                Ok(reply)
            }
            r => r,
        }
    }

    fn patiently(&self, req: &Request, cancel: &Cancel, on: &mut dyn FnMut(Delta)) -> Result<Reply, Error> {
        let mut attempt = 0;
        // Since when nothing works.
        let mut down: Option<Instant> = None;
        let patience = if req.patience == 0 { 30 } else { req.patience };
        loop {
            let mut came = false;
            let result = self.once(req, cancel, &mut |d| {
                came = true;
                on(d)
            });
            if came {
                down = None;
            }
            let err = match result {
                Ok(reply) => return Ok(reply),
                Err(e) => e,
            };
            attempt += 1;
            let wait = err.retry_after.unwrap_or_else(|| {
                // Programs that all failed at the same moment should not all come back at the same moment.
                use std::hash::{BuildHasher, Hasher, RandomState};
                let spread = RandomState::new().build_hasher().finish() % 4;
                (1 << attempt.min(5)) + if attempt > 3 { spread } else { 0 }
            });
            let since = down.get_or_insert_with(Instant::now).elapsed().as_secs();
            if !err.can_retry() || attempt >= 15 || since + wait > patience {
                return Err(err);
            }
            on(Delta::Retry { reason: err.message.clone(), wait_s: wait });
            cancel.sleep(Duration::from_secs(wait))?;
        }
    }

    fn once(&self, req: &Request, cancel: &Cancel, on: &mut dyn FnMut(Delta)) -> Result<Reply, Error> {
        let (path, body) = match self.wire {
            Wire::OpenAi => ("chat/completions", openai::body(self, req)),
            Wire::Anthropic => ("messages", anthropic::body(req)),
            Wire::Responses => ("responses", responses::body(req)),
        };
        let started = Instant::now();
        let lines = http::stream(self.url(path), self.headers(), body.to_string());
        let mut parser: Box<dyn Parser> = match self.wire {
            Wire::OpenAi => Box::new(openai::Stream::default()),
            Wire::Anthropic => Box::new(anthropic::Stream::default()),
            Wire::Responses => Box::new(responses::Stream::default()),
        };
        let mut first = None;
        let mut last_line = Instant::now();
        loop {
            cancel.check()?;
            match lines.recv_timeout(Duration::from_millis(40)) {
                Ok(http::Line::Data(data)) => {
                    last_line = Instant::now();
                    parser
                        .event(&data, &mut |d| {
                            first.get_or_insert_with(|| started.elapsed());
                            on(d)
                        })
                        .map_err(|e| e.cleaned(self))?;
                    if parser.done() {
                        break;
                    }
                }
                Ok(http::Line::Other) => last_line = Instant::now(),
                Ok(http::Line::Failed(e)) => return Err(e.cleaned(self)),
                Ok(http::Line::End) | Err(mpsc::RecvTimeoutError::Disconnected) => break,
                Err(mpsc::RecvTimeoutError::Timeout) => {
                    if last_line.elapsed() > Duration::from_secs(300) {
                        return Err(Error::new(ErrorKind::Network, "the model stopped answering"));
                    }
                }
            }
        }
        let mut reply = parser.finish().map_err(|e| e.cleaned(self))?;
        reply.first_token = first.unwrap_or_default();
        reply.elapsed = started.elapsed();
        Ok(reply)
    }
}

trait Parser {
    fn event(&mut self, data: &str, on: &mut dyn FnMut(Delta)) -> Result<(), Error>;
    fn done(&self) -> bool;
    fn finish(self: Box<Self>) -> Result<Reply, Error>;
}
