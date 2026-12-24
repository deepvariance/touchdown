//! "Sign in with ChatGPT" for open-source tools: https://developers.openai.com/siwc/quickstart
//!
//! The first sign-in registers this computer and returns an id that belongs to the user. There is no
//! shared secret, and we never use the id of another program.

use crate::oauth::{Callback, challenge, encode, now, once, random};
use crate::{Cancel, Error, ErrorKind};
use serde::{Deserialize, Serialize};
use serde_json::Value;
use std::io::Read;
use std::time::Duration;

pub const API: &str = "https://api.openai.com/v1";
const ACCOUNTS: &str = "https://auth.openai.com/api/accounts";
const ISSUER: &str = "https://auth.openai.com";
const NEW_CLIENT: &str = "dynamic_agent_client";
const USE_PLAN: &str = "chatgpt.tokens.use.direct";

/// What a sign-in leaves on this computer. Kept in a file only the user can read.
#[derive(Clone, Default, Serialize, Deserialize)]
#[serde(default)]
pub struct Account {
    /// Names this computer; made once and kept, also after signing out.
    pub host: String,
    /// Issued at the first sign-in.
    pub client: String,
    pub access: String,
    pub refresh: String,
    /// Seconds since 1970.
    pub expires: u64,
}

fn unbase64_url(s: &str) -> Option<Vec<u8>> {
    let (mut out, mut bits, mut n) = (vec![], 0u32, 0);
    for c in s.trim_end_matches('=').bytes() {
        let v = match c {
            b'A'..=b'Z' => c - b'A',
            b'a'..=b'z' => c - b'a' + 26,
            b'0'..=b'9' => c - b'0' + 52,
            b'-' | b'+' => 62,
            b'_' | b'/' => 63,
            _ => return None,
        };
        bits = bits << 6 | v as u32;
        n += 6;
        if n >= 8 {
            n -= 8;
            out.push((bits >> n) as u8);
        }
    }
    Some(out)
}

fn new_host() -> String {
    let mut b: [u8; 16] = random();
    b[6] = b[6] & 0x0f | 0x40;
    b[8] = b[8] & 0x3f | 0x80;
    let h: String = b.iter().map(|x| format!("{x:02x}")).collect();
    format!("urn:uuid:{}-{}-{}-{}-{}", &h[..8], &h[8..12], &h[12..16], &h[16..20], &h[20..])
}

fn form(url: &str, fields: &[(&str, &str)]) -> Result<Value, Error> {
    let r = crate::http::agent()
        .post(url)
        .header("content-type", "application/x-www-form-urlencoded")
        .header("accept", "application/json")
        .config()
        .timeout_global(Some(Duration::from_secs(30)))
        .build()
        .send(encode(fields).as_bytes())
        .map_err(|e| Error::new(ErrorKind::Network, format!("ChatGPT could not be reached: {e}")))?;
    let status = r.status().as_u16();
    let mut text = String::new();
    let _ = r.into_body().into_reader().take(1 << 20).read_to_string(&mut text);
    let v: Value = serde_json::from_str(&text).unwrap_or(Value::Null);
    if status < 300 {
        return Ok(v);
    }
    let code = v["error"].as_str().or(v["error"]["code"].as_str()).unwrap_or("").to_string();
    let kind = match status {
        500.. | 429 => ErrorKind::Busy,
        _ => ErrorKind::Auth,
    };
    Err(Error { code, ..Error::new(kind, format!("ChatGPT refused the sign-in (status {status})")) })
}

/// A sign-in that waits for the user in the browser.
pub struct Pending {
    pub url: String,
    back: Callback,
    nonce: String,
    verifier: String,
    host: String,
    client: String,
}

pub fn start(old: &Account) -> Result<Pending, Error> {
    let back = Callback::new("/auth/callback")?;
    let (nonce, verifier) = (once(), once());
    let host = if old.host.is_empty() { new_host() } else { old.host.clone() };
    let challenge = challenge(&verifier);
    let scope = format!("openid profile email offline_access resource.invoke {USE_PLAN}");
    let client = if old.client.is_empty() { NEW_CLIENT } else { &old.client };
    let mut q = vec![
        ("client_id", client),
        ("ext_agent_host_id", &host),
        ("response_type", "code"),
        ("redirect_uri", &back.redirect),
        ("scope", &scope),
        ("resource", API),
        ("state", &back.state),
        ("nonce", &nonce),
        ("code_challenge_method", "S256"),
        ("code_challenge", &challenge),
    ];
    if old.client.is_empty() {
        q.push(("agent_name_hint", "Touchdown"));
    }
    let url = format!("{ACCOUNTS}/authorize?{}", encode(&q));
    Ok(Pending { url, back, nonce, verifier, host, client: old.client.clone() })
}

impl Pending {
    pub fn finish(self, limit: Duration, cancel: &Cancel) -> Result<Account, Error> {
        let auth = |m: &str| Error::new(ErrorKind::Auth, m);
        let parts = self.back.answer(limit, cancel, "touchdown login chatgpt")?;
        let get = |k: &str| parts.iter().find(|(n, _)| n == k).map(|(_, v)| v.clone()).unwrap_or_default();
        if get("code").is_empty() {
            return Err(auth(match get("error").as_str() {
                "access_denied" => "The sign-in was cancelled.",
                _ => "ChatGPT did not finish the sign-in.",
            }));
        }
        let issued = get("client_id");
        let client = match (self.client.is_empty(), issued.is_empty()) {
            (true, false) if issued != NEW_CLIENT => issued,
            (false, true) => self.client.clone(),
            (false, false) if issued == self.client => issued,
            _ => return Err(auth("ChatGPT answered for a different program, so the sign-in was stopped.")),
        };
        let v = form(
            &format!("{ACCOUNTS}/oauth/token"),
            &[
                ("grant_type", "authorization_code"),
                ("client_id", &client),
                ("code", &get("code")),
                ("code_verifier", &self.verifier),
                ("redirect_uri", &self.back.redirect),
                ("resource", API),
            ],
        )?;
        check_identity(v["id_token"].as_str().unwrap_or(""), &client, &self.nonce)?;
        if !v["scope"].as_str().unwrap_or("").split(' ').any(|s| s == USE_PLAN) {
            return Err(auth("This ChatGPT account does not let other programs use its plan."));
        }
        Account { host: self.host, client, ..Default::default() }.with(&v)
    }
}

/// The identity comes straight from the server over https, so its fields are checked and its signature
/// is not needed (OpenID Connect Core, 3.1.3.7).
fn check_identity(token: &str, client: &str, nonce: &str) -> Result<(), Error> {
    let v: Value = token
        .split('.')
        .nth(1)
        .and_then(unbase64_url)
        .and_then(|b| serde_json::from_slice(&b).ok())
        .unwrap_or(Value::Null);
    let aud = &v["aud"];
    let ours = aud == client || aud.as_array().is_some_and(|a| a.iter().any(|x| x == client));
    if v["iss"] == ISSUER && ours && v["nonce"] == nonce && v["exp"].as_u64().is_some_and(|e| e + 60 > now())
    {
        return Ok(());
    }
    Err(Error::new(ErrorKind::Auth, "ChatGPT's answer did not belong to this sign-in, so it was stopped."))
}

impl Account {
    pub fn signed_in(&self) -> bool {
        !self.refresh.is_empty()
    }

    /// True shortly before the access runs out.
    pub fn is_old(&self) -> bool {
        self.expires < now() + 300
    }

    fn with(mut self, v: &Value) -> Result<Account, Error> {
        let get = |k: &str| v[k].as_str().filter(|s| !s.is_empty()).map(String::from);
        self.access =
            get("access_token").ok_or_else(|| Error::new(ErrorKind::Auth, "ChatGPT sent no access"))?;
        // Each refresh replaces the token that asked for it.
        self.refresh = get("refresh_token").unwrap_or(self.refresh);
        self.expires = now() + v["expires_in"].as_u64().unwrap_or(3600);
        Ok(self)
    }

    pub fn renew(&self) -> Result<Account, Error> {
        let v = form(
            &format!("{ACCOUNTS}/oauth/token"),
            &[
                ("grant_type", "refresh_token"),
                ("client_id", &self.client),
                ("refresh_token", &self.refresh),
                ("resource", API),
            ],
        )
        .map_err(|e| match e.kind {
            ErrorKind::Auth => {
                Error::new(e.kind, "Your ChatGPT sign-in has ended. Run `touchdown login chatgpt`.")
            }
            _ => e,
        })?;
        self.clone().with(&v)
    }

    pub fn sign_out(&self) -> Result<(), Error> {
        let fields = [
            ("token", self.refresh.as_str()),
            ("token_type_hint", "refresh_token"),
            ("client_id", &self.client),
        ];
        form(&format!("{ACCOUNTS}/oauth/revoke"), &fields).map(|_| ())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::oauth::base64_url;
    use std::io::Write;

    #[test]
    fn only_our_own_sign_in_counts() {
        let p = start(&Account::default()).unwrap();
        assert!(
            p.url.contains("client_id=dynamic_agent_client") && p.url.contains("agent_name_hint=Touchdown")
        );
        assert!(p.url.contains("redirect_uri=http%3A%2F%2F127.0.0.1%3A"));
        assert!(p.host.starts_with("urn:uuid:") && p.host.len() == 45);
        let (at, state) = (p.back.listener.local_addr().unwrap(), p.back.state.clone());
        let browser = std::thread::spawn(move || {
            let ask = |path: String| {
                let mut s = std::net::TcpStream::connect(at).unwrap();
                write!(s, "GET {path} HTTP/1.1\r\n\r\n").unwrap();
                let mut t = String::new();
                let _ = s.read_to_string(&mut t);
                t
            };
            assert!(ask("/favicon.ico".into()).contains("404"));
            assert!(ask("/auth/callback?code=evil&state=wrong".into()).contains("400"));
            assert!(ask(format!("/auth/callback?error=access_denied&state={state}")).contains("200"));
        });
        let e = p.finish(Duration::from_secs(10), &Cancel::default()).err().unwrap();
        assert_eq!(e.message, "The sign-in was cancelled.");
        browser.join().unwrap();

        let old = Account { host: "urn:uuid:x".into(), client: "oaiapp_1".into(), ..Default::default() };
        let p = start(&old).unwrap();
        let stopped = Cancel::default();
        stopped.stop();
        assert!(p.url.contains("client_id=oaiapp_1") && !p.url.contains("agent_name_hint"));
        assert!(p.finish(Duration::from_secs(10), &stopped).err().unwrap().kind == ErrorKind::Cancelled);
    }

    #[test]
    fn identity_must_match() {
        let token = |v: Value| format!("x.{}.y", base64_url(v.to_string().as_bytes()));
        let good = serde_json::json!({"iss": ISSUER, "aud": ["c"], "nonce": "n", "exp": now() + 100});
        assert!(check_identity(&token(good.clone()), "c", "n").is_ok());
        assert!(check_identity(&token(good.clone()), "other", "n").is_err());
        assert!(check_identity(&token(good.clone()), "c", "m").is_err());
        let mut old = good;
        old["exp"] = 1.into();
        assert!(check_identity(&token(old), "c", "n").is_err());
        assert!(check_identity("junk", "c", "n").is_err());
        assert_eq!(unbase64_url(&base64_url(b"any \xff bytes?")).unwrap(), b"any \xff bytes?");
    }
}
