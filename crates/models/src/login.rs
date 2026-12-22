//! Browser sign-in: show a code, the user approves it, a new key arrives.

use crate::http::Body;
use crate::{Cancel, Error, ErrorKind, Provider, Secret};
use serde_json::{Value, json};
use std::time::{Duration, Instant};

pub struct Pending {
    pub code: String,
    pub url: String,
    device: String,
    interval: u64,
    expires: Instant,
}

fn text<'a>(v: &'a Value, keys: &[&str]) -> Option<&'a str> {
    keys.iter().find_map(|k| v[*k].as_str())
}

/// `p` must have no key; a sign-in never sends an old one.
pub fn start(p: &Provider, machine: &str) -> Result<Pending, Error> {
    let v = p.json("POST", "cli/login", Body::Json(json!({"client": "touchdown", "machine": machine})))?;
    let unreadable =
        || Error::new(ErrorKind::Invalid, "sign-in did not start; paste a key with `touchdown login --key`");
    let url = text(&v, &["verification_uri_complete", "verification_uri"]).ok_or_else(unreadable)?;
    // Only ever open a TensorFactory page.
    if !url.starts_with("https://tensorfactory.ai/") && !p.base_url.starts_with("http://127.0.0.1") {
        return Err(unreadable());
    }
    Ok(Pending {
        code: text(&v, &["user_code"]).ok_or_else(unreadable)?.into(),
        url: url.into(),
        device: text(&v, &["device_code"]).ok_or_else(unreadable)?.into(),
        interval: v["interval"].as_u64().unwrap_or(5).clamp(1, 30),
        expires: Instant::now() + Duration::from_secs(v["expires_in"].as_u64().unwrap_or(600)),
    })
}

pub fn wait(p: &Provider, pending: &mut Pending, cancel: &Cancel) -> Result<Secret, Error> {
    while Instant::now() < pending.expires {
        cancel.sleep(Duration::from_secs(pending.interval))?;
        let body = Body::Json(json!({"device_code": pending.device}));
        let answer = match p.call("POST", "cli/token", &[], body) {
            Ok((_, bytes)) => serde_json::from_slice(&bytes).unwrap_or(Value::Null),
            Err(e) => {
                match e.message.as_str() {
                    "authorization_pending" => {}
                    "slow_down" => pending.interval += 5,
                    "access_denied" => return Err(Error::new(ErrorKind::Auth, "the sign-in was denied")),
                    "expired_token" => break,
                    _ if e.can_retry() => {}
                    _ => return Err(e),
                }
                continue;
            }
        };
        if let Some(key) = text(&answer, &["api_key"]) {
            return Ok(Secret::new(key));
        }
    }
    Err(Error::new(ErrorKind::Auth, "the code expired; run `touchdown login` again"))
}
