//! Browser sign-in (OAuth) for tool servers at a web address, as the MCP specification describes it:
//! https://modelcontextprotocol.io/specification/2026-07-28/basic/authorization
//!
//! The server names the place that signs people in, and that place names its own addresses. None of it is
//! trusted: only https, no private network, small answers, and a time limit. The parts at the top are
//! shared with the ChatGPT sign-in.

use crate::media::base64;
use crate::web::{self, escape};
use crate::{Cancel, Error, ErrorKind, Secret};
use ring::rand::{SecureRandom, SystemRandom};
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};
use std::io::{BufRead, BufReader, Read, Write};
use std::net::{TcpListener, ToSocketAddrs};
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};

pub(crate) fn now() -> u64 {
    SystemTime::now().duration_since(UNIX_EPOCH).map_or(0, |d| d.as_secs())
}

pub(crate) fn random<const N: usize>() -> [u8; N] {
    let mut b = [0; N];
    SystemRandom::new().fill(&mut b).expect("the system gives random numbers");
    b
}

pub(crate) fn base64_url(b: &[u8]) -> String {
    base64(b).trim_end_matches('=').replace('+', "-").replace('/', "_")
}

/// A secret for one sign-in.
pub(crate) fn once() -> String {
    base64_url(&random::<32>())
}

/// What the first request shows of the secret that the second one must know (PKCE, S256).
pub(crate) fn challenge(verifier: &str) -> String {
    base64_url(ring::digest::digest(&ring::digest::SHA256, verifier.as_bytes()).as_ref())
}

pub(crate) fn encode(fields: &[(&str, &str)]) -> String {
    fields.iter().map(|(k, v)| format!("{k}={}", escape(v))).collect::<Vec<_>>().join("&")
}

pub(crate) fn unescape(s: &str) -> String {
    let b = s.replace('+', " ").into_bytes();
    let mut out = vec![];
    let mut i = 0;
    while i < b.len() {
        let hex = b.get(i + 1..i + 3).and_then(|h| std::str::from_utf8(h).ok());
        match hex.filter(|_| b[i] == b'%').and_then(|h| u8::from_str_radix(h, 16).ok()) {
            Some(v) => {
                out.push(v);
                i += 3;
            }
            None => {
                out.push(b[i]);
                i += 1;
            }
        }
    }
    String::from_utf8_lossy(&out).into_owned()
}

/// Nothing from outside is ever put into this page.
const PAGE: &str = "<!doctype html><meta charset=utf-8><title>Touchdown</title><body style='font:16px system-ui;display:grid;place-items:center;height:90vh'><p>";

/// Waits on this computer for the browser to come back.
pub(crate) struct Callback {
    pub listener: TcpListener,
    pub redirect: String,
    pub state: String,
    path: &'static str,
}

impl Callback {
    pub fn new(path: &'static str) -> Result<Callback, Error> {
        let fail = |e| Error::new(ErrorKind::Network, format!("sign-in could not start: {e}"));
        let listener = TcpListener::bind("127.0.0.1:0").map_err(fail)?;
        listener.set_nonblocking(true).map_err(fail)?;
        let redirect = format!("http://127.0.0.1:{}{path}", listener.local_addr().map_err(fail)?.port());
        Ok(Callback { listener, redirect, state: once(), path })
    }

    /// Returns the parts of the address the browser was sent to. `again` is the command to try again.
    pub fn answer(
        &self,
        limit: Duration,
        cancel: &Cancel,
        again: &str,
    ) -> Result<Vec<(String, String)>, Error> {
        let end = Instant::now() + limit;
        while Instant::now() < end {
            cancel.check()?;
            let Ok((mut s, _)) = self.listener.accept() else {
                std::thread::sleep(Duration::from_millis(50));
                continue;
            };
            let _ = s.set_nonblocking(false);
            let _ = s.set_read_timeout(Some(Duration::from_secs(3)));
            let mut line = String::new();
            let _ = BufReader::new((&s).take(16_000)).read_line(&mut line);
            let path = line.split(' ').nth(1).unwrap_or("");
            let mut reply = |status: &str, text: &str| {
                let page = format!("{PAGE}{text}</p>");
                let _ = write!(
                    s,
                    "HTTP/1.1 {status}\r\ncontent-type: text/html\r\ncontent-length: {}\r\nconnection: close\r\n\r\n{page}",
                    page.len()
                );
            };
            let Some(q) = path.strip_prefix(self.path).and_then(|p| p.strip_prefix('?')) else {
                reply("404 Not Found", "Nothing here.");
                continue;
            };
            let parts: Vec<(String, String)> = q
                .split('&')
                .filter_map(|p| p.split_once('='))
                .map(|(k, v)| (k.to_string(), unescape(v)))
                .collect();
            // Another page on this computer could call this address too; only ours knows the state.
            if !parts.iter().any(|(k, v)| k == "state" && *v == self.state) {
                reply("400 Bad Request", "This is not the sign-in Touchdown is waiting for.");
                continue;
            }
            reply("200 OK", "You can close this page and go back to Touchdown.");
            return Ok(parts);
        }
        Err(Error::new(ErrorKind::Auth, format!("The sign-in took too long. Run `{again}` again.")))
    }
}

/// What the user may write in a server's settings when it does not register programs by itself.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct App {
    pub client: String,
    pub secret: Option<Secret>,
    pub scope: String,
}

/// What a sign-in leaves on this computer. Kept in a file only the user can read.
#[derive(Clone, Default, Serialize, Deserialize)]
#[serde(default)]
pub struct Login {
    pub access: String,
    pub refresh: String,
    /// Seconds since 1970; 0 when the server did not say.
    pub expires: u64,
    /// Who signed the user in, and the program's name there. Neither is ever used anywhere else.
    issuer: String,
    client: String,
    /// Only a secret made for this sign-in. One from the settings stays there.
    secret: String,
    /// The secret goes into a header, not into the form.
    basic: bool,
    resource: String,
    token_url: String,
    revoke_url: String,
}

fn bad(m: impl Into<String>) -> Error {
    Error::new(ErrorKind::Auth, m)
}

/// The part up to the path, in one spelling, and the rest.
fn split(url: &str) -> Option<(String, &str)> {
    web::host(url)?;
    let start = url.find("://")? + 3;
    let end = url[start..].find(['/', '?', '#']).map_or(url.len(), |i| i + start);
    let mut origin = url[..end].to_lowercase();
    let port = if origin.starts_with("https") { ":443" } else { ":80" };
    if let Some(o) = origin.strip_suffix(port) {
        origin = o.into();
    }
    Some((origin, &url[end..]))
}

/// The tool server was already reached there, or it runs on this computer itself.
fn near(url: &str, server: &str) -> bool {
    web::this_computer(server) || split(url).map(|u| u.0) == split(server).map(|u| u.0)
}

fn check(url: &str, server: &str) -> Result<(), Error> {
    let odd = url.contains(|c: char| c == '#' || c.is_whitespace() || c.is_control());
    let shown = web::host(url).filter(|_| !odd);
    let shown = shown.ok_or_else(|| bad("an address for the sign-in is not a web address"))?;
    let local = web::this_computer(url) && web::this_computer(server);
    if !url.starts_with("https://") && !local {
        return Err(bad(format!("{shown} does not use https, so the sign-in was stopped")));
    }
    Ok(())
}

/// Whether an address may be used with a sign-in at all.
pub fn safe(server: &str) -> Result<(), Error> {
    check(server, server)
}

fn not_public(url: &str) -> Error {
    bad(format!("{} was not found on the public internet", web::host(url).unwrap_or_default()))
}

/// The browser looks the name up by itself, so its page is checked before it opens.
fn check_page(url: &str, server: &str) -> Result<(), Error> {
    check(url, server)?;
    if near(url, server) {
        return Ok(());
    }
    let name = web::host(url).unwrap_or_default();
    let all: Vec<_> = (name.trim_matches(['[', ']']), 443).to_socket_addrs().into_iter().flatten().collect();
    if all.is_empty() || !all.iter().all(|a| web::is_public(a.ip())) {
        return Err(not_public(url));
    }
    Ok(())
}

enum Send<'a> {
    Get,
    Json(Value),
    /// Fields, and the header that proves who we are.
    Form(&'a [(&'a str, &'a str)], Option<String>),
}

fn ask(url: &str, server: &str, what: Send) -> Result<(u16, Value), Error> {
    check(url, server)?;
    let agent = web::agent(near(url, server));
    let r = match what {
        Send::Get => agent.get(url).header("accept", "application/json").call(),
        Send::Json(v) => agent
            .post(url)
            .header("accept", "application/json")
            .header("content-type", "application/json")
            .send(v.to_string().as_bytes()),
        Send::Form(fields, proof) => {
            let mut r = agent
                .post(url)
                .header("accept", "application/json")
                .header("content-type", "application/x-www-form-urlencoded");
            if let Some(p) = proof {
                r = r.header("authorization", p);
            }
            r.send(encode(fields).as_bytes())
        }
    };
    let r = r.map_err(|e| match e {
        ureq::Error::HostNotFound => not_public(url),
        e => {
            let name = web::host(url).unwrap_or_default();
            Error::new(ErrorKind::Network, format!("{name} could not be reached: {e}"))
        }
    })?;
    let status = r.status().as_u16();
    let mut text = String::new();
    let _ = r.into_body().into_reader().take(1 << 20).read_to_string(&mut text);
    Ok((status, serde_json::from_str(&text).unwrap_or(Value::Null)))
}

/// Only the short name of a problem. A longer text could repeat a secret.
fn reason(status: u16, code: &str) -> String {
    let plain = !code.is_empty()
        && code.len() <= 40
        && code.bytes().all(|b| b.is_ascii_lowercase() || b == b'_' || b == b'-');
    if plain { code.into() } else { format!("status {status}") }
}

/// One value out of a `WWW-Authenticate` header, such as `scope` in `Bearer scope="a b", error="x"`.
pub fn challenge_value(header: &str, name: &str) -> Option<String> {
    let mut rest = header;
    while let Some(i) = rest.find('=') {
        let key = rest[..i].rsplit([' ', ',', '\t']).next().unwrap_or("");
        let after = &rest[i + 1..];
        let mut value = String::new();
        let mut end = after.len();
        if let Some(inside) = after.strip_prefix('"') {
            let mut chars = inside.char_indices();
            while let Some((at, c)) = chars.next() {
                match c {
                    '"' => {
                        end = at + 2;
                        break;
                    }
                    '\\' => value.extend(chars.next().map(|c| c.1)),
                    c => value.push(c),
                }
            }
        } else {
            end = after.find([',', ' ']).unwrap_or(after.len());
            value = after[..end].into();
        }
        if key.eq_ignore_ascii_case(name) {
            return Some(value).filter(|v| !v.is_empty());
        }
        rest = &after[end..];
    }
    None
}

fn words(v: &Value) -> Vec<&str> {
    v.as_array().into_iter().flatten().filter_map(Value::as_str).collect()
}

/// The server's own description: who signs people in for it, and what it calls itself.
fn describe_server(server: &str, header: &str) -> Result<Value, Error> {
    let (origin, path) = split(server).ok_or_else(|| bad("this is not a web address"))?;
    let known = format!("{origin}/.well-known/oauth-protected-resource");
    let places = match challenge_value(header, "resource_metadata") {
        Some(url) => vec![url],
        None if path.trim_matches('/').is_empty() => vec![known],
        None => vec![format!("{known}{path}"), known],
    };
    for url in places {
        let (status, v) = ask(&url, server, Send::Get)?;
        if status != 200 || !v.is_object() {
            continue;
        }
        // A description made for another server would lead to a token for that one.
        let whole = v["resource"].as_str().and_then(split).filter(|(o, _)| *o == origin);
        let fits = whole.is_some_and(|(_, p)| {
            let rest = path.strip_prefix(p.trim_end_matches('/'));
            rest.is_some_and(|r| r.is_empty() || r.starts_with(['/', '?']))
        });
        if !fits {
            return Err(bad("its description belongs to a different address, so the sign-in was stopped"));
        }
        return Ok(v);
    }
    Err(bad("it does not say where to sign in"))
}

/// What the place that signs people in says about itself.
fn describe_issuer(issuer: &str, server: &str) -> Result<Value, Error> {
    check(issuer, server)?;
    let (origin, path) = split(issuer)
        .filter(|(_, p)| !p.contains('?'))
        .ok_or_else(|| bad("its sign-in address is not valid"))?;
    let path = path.trim_end_matches('/');
    let mut places = vec![
        format!("{origin}/.well-known/oauth-authorization-server{path}"),
        format!("{origin}/.well-known/openid-configuration{path}"),
    ];
    if !path.is_empty() {
        places.push(format!("{origin}{path}/.well-known/openid-configuration"));
    }
    let shown = web::host(issuer).unwrap_or_default();
    for url in places {
        let (status, v) = ask(&url, server, Send::Get)?;
        if status != 200 || !v.is_object() {
            continue;
        }
        if v["issuer"] != issuer {
            return Err(bad(format!("{shown} calls itself something else, so the sign-in was stopped")));
        }
        if !words(&v["code_challenge_methods_supported"]).contains(&"S256") {
            return Err(bad(format!(
                "{shown} does not support a safe sign-in (PKCE with S256), so it was stopped"
            )));
        }
        return Ok(v);
    }
    Err(bad(format!("{shown} does not describe how to sign in")))
}

/// A sign-in that waits for the user in the browser.
pub struct Pending {
    pub url: String,
    back: Callback,
    verifier: String,
    /// The address must repeat who answered.
    names_issuer: bool,
    login: Login,
    server: String,
    secret: Option<Secret>,
}

/// Finds out where to sign in to `server` and prepares the page. `header` is the server's
/// `WWW-Authenticate`; `old` is the earlier sign-in, if there was one.
pub fn start(server: &str, header: &str, app: &App, old: Option<&Login>) -> Result<Pending, Error> {
    safe(server)?;
    let about = describe_server(server, header)?;
    let issuer = *words(&about["authorization_servers"])
        .first()
        .ok_or_else(|| bad("it does not say where to sign in"))?;
    let place = describe_issuer(issuer, server)?;
    let shown = web::host(issuer).unwrap_or_default();
    // An id and secret belong to the place they were made at.
    if old.is_some_and(|o| !app.client.is_empty() && o.client == app.client && o.issuer != issuer) {
        return Err(bad(format!(
            "it now signs people in at {shown}, but your clientId was used somewhere else. If that is right, run `touchdown mcp logout` for it first"
        )));
    }
    let get = |k: &str| place[k].as_str().unwrap_or("").to_string();
    let (page, token_url) = (get("authorization_endpoint"), get("token_endpoint"));
    check_page(&page, server)?;
    check(&token_url, server)?;
    let revoke_url =
        Some(get("revocation_endpoint")).filter(|u| check(u, server).is_ok()).unwrap_or_default();

    let mut scope = [app.scope.clone(), challenge_value(header, "scope").unwrap_or_default()]
        .into_iter()
        .find(|s| !s.trim().is_empty())
        .unwrap_or_else(|| words(&about["scopes_supported"]).join(" "));
    // Needed by some for a sign-in that lasts. The user's own choice stays as it is.
    let lasting = app.scope.is_empty()
        && !scope.is_empty()
        && !scope.split(' ').any(|s| s == "offline_access")
        && words(&place["scopes_supported"]).contains(&"offline_access");
    if lasting {
        scope += " offline_access";
    }

    let back = Callback::new("/callback")?;
    let how = words(&place["token_endpoint_auth_methods_supported"]);
    // The standard's own choice when nothing is said.
    let basic = how.is_empty() || how.contains(&"client_secret_basic");
    let mut login = Login {
        issuer: issuer.into(),
        client: app.client.clone(),
        basic,
        resource: about["resource"].as_str().unwrap_or(server).into(),
        token_url,
        revoke_url,
        ..Default::default()
    };
    if app.client.is_empty() {
        let at = get("registration_endpoint");
        if at.is_empty() {
            return Err(bad(format!(
                "{shown} does not register programs by itself. Create an app there with the redirect address http://127.0.0.1/callback and put its id in the server's settings: \"oauth\": {{\"clientId\": \"…\"}}"
            )));
        }
        let method = match (how.is_empty() || how.contains(&"none"), basic) {
            (true, _) => "none",
            (_, true) => "client_secret_basic",
            _ => "client_secret_post",
        };
        let mut body = json!({
            "client_name": "Touchdown",
            "redirect_uris": [back.redirect],
            "grant_types": ["authorization_code", "refresh_token"],
            "response_types": ["code"],
            "token_endpoint_auth_method": method,
            "application_type": "native",
        });
        if !scope.is_empty() {
            body["scope"] = scope.as_str().into();
        }
        let (status, v) = ask(&at, server, Send::Json(body))?;
        login.client = v["client_id"].as_str().unwrap_or("").into();
        if status >= 300 || login.client.is_empty() {
            let why = reason(status, v["error"].as_str().unwrap_or(""));
            return Err(bad(format!("{shown} did not register Touchdown ({why})")));
        }
        login.secret = v["client_secret"].as_str().unwrap_or("").into();
        match v["token_endpoint_auth_method"].as_str() {
            Some("none") => login.secret.clear(),
            Some(m) => login.basic = m == "client_secret_basic",
            None => {}
        }
    }

    let verifier = once();
    let shown = challenge(&verifier);
    let mut q = vec![
        ("response_type", "code"),
        ("client_id", login.client.as_str()),
        ("redirect_uri", &back.redirect),
        ("state", &back.state),
        ("code_challenge", &shown),
        ("code_challenge_method", "S256"),
        ("resource", &login.resource),
    ];
    if !scope.is_empty() {
        q.push(("scope", &scope));
    }
    if lasting {
        q.push(("prompt", "consent"));
    }
    let url = format!("{page}{}{}", if page.contains('?') { '&' } else { '?' }, encode(&q));
    Ok(Pending {
        url,
        back,
        verifier,
        names_issuer: place["authorization_response_iss_parameter_supported"] == true,
        login,
        server: server.into(),
        secret: app.secret.clone(),
    })
}

impl Pending {
    pub fn finish(self, limit: Duration, cancel: &Cancel, again: &str) -> Result<Login, Error> {
        let parts = self.back.answer(limit, cancel, again)?;
        let get = |k: &str| parts.iter().find(|(n, _)| n == k).map(|(_, v)| v.as_str());
        // First of all: an answer from somewhere else must not even be read.
        let wrong = match get("iss") {
            Some(i) => i != self.login.issuer,
            None => self.names_issuer,
        };
        if wrong {
            return Err(bad("the answer did not come from the right place, so the sign-in was stopped"));
        }
        let Some(code) = get("code").filter(|c| !c.is_empty()) else {
            return Err(match get("error").unwrap_or("") {
                "access_denied" => bad("the sign-in was cancelled"),
                e => bad(format!("the sign-in was refused ({})", reason(200, e))),
            });
        };
        let fields = [
            ("grant_type", "authorization_code"),
            ("code", code),
            ("code_verifier", &self.verifier),
            ("redirect_uri", &self.back.redirect),
        ];
        self.login.token(&self.server, self.secret.as_ref(), &fields)
    }
}

impl Login {
    /// True shortly before the access runs out.
    pub fn is_old(&self) -> bool {
        self.expires != 0 && self.expires < now() + 60
    }

    pub fn can_renew(&self) -> bool {
        !self.refresh.is_empty()
    }

    /// What must never be shown.
    pub fn secrets(&self) -> impl Iterator<Item = &str> {
        [&self.access, &self.refresh, &self.secret].into_iter().map(String::as_str)
    }

    fn post(
        &self,
        url: &str,
        server: &str,
        secret: Option<&Secret>,
        fields: &[(&str, &str)],
    ) -> Result<(u16, Value), Error> {
        let secret = if self.secret.is_empty() { secret.map_or("", Secret::expose) } else { &self.secret };
        let mut fields = fields.to_vec();
        let mut proof = None;
        if !secret.is_empty() && self.basic {
            let pair = format!("{}:{}", escape(&self.client), escape(secret));
            proof = Some(format!("Basic {}", base64(pair.as_bytes())));
        } else {
            fields.push(("client_id", &self.client));
            if !secret.is_empty() {
                fields.push(("client_secret", secret));
            }
        }
        ask(url, server, Send::Form(&fields, proof))
    }

    fn token(&self, server: &str, secret: Option<&Secret>, fields: &[(&str, &str)]) -> Result<Login, Error> {
        let mut fields = fields.to_vec();
        fields.push(("resource", &self.resource));
        let (status, v) = self.post(&self.token_url, server, secret, &fields)?;
        if status != 200 {
            let kind = if status == 429 || status >= 500 { ErrorKind::Busy } else { ErrorKind::Auth };
            let why = reason(status, v["error"].as_str().unwrap_or(""));
            return Err(Error::new(kind, format!("the sign-in was refused ({why})")));
        }
        // It goes into a header, so only plain characters.
        let get = |k: &str| {
            v[k].as_str()
                .filter(|t| !t.is_empty() && t.bytes().all(|b| b.is_ascii_graphic()))
                .map(String::from)
        };
        if v["token_type"].as_str().is_some_and(|t| !t.eq_ignore_ascii_case("bearer")) {
            return Err(bad("the sign-in gave a kind of token that Touchdown cannot use"));
        }
        let seconds = v["expires_in"].as_u64().or_else(|| v["expires_in"].as_str()?.parse().ok());
        Ok(Login {
            access: get("access_token").ok_or_else(|| bad("the sign-in gave no token"))?,
            // Often each one works only once, and the next comes with the answer.
            refresh: get("refresh_token").unwrap_or_else(|| self.refresh.clone()),
            expires: seconds.map_or(0, |s| now().saturating_add(s)),
            ..self.clone()
        })
    }

    /// The secret from the settings, if this sign-in was made with the program they name.
    fn own<'a>(&self, app: &'a App) -> Option<&'a Secret> {
        app.secret.as_ref().filter(|_| app.client == self.client)
    }

    pub fn renew(&self, server: &str, app: &App) -> Result<Login, Error> {
        let fields = [("grant_type", "refresh_token"), ("refresh_token", &self.refresh)];
        self.token(server, self.own(app), &fields)
    }

    /// Tells the place that signed the user in that this is over, if it wants to know.
    pub fn revoke(&self, server: &str, app: &App) -> Result<(), Error> {
        if self.revoke_url.is_empty() {
            return Ok(());
        }
        let (token, kind) = match self.refresh.is_empty() {
            true => (&self.access, "access_token"),
            false => (&self.refresh, "refresh_token"),
        };
        let fields = [("token", token.as_str()), ("token_type_hint", kind)];
        match self.post(&self.revoke_url, server, self.own(app), &fields)?.0 {
            200..300 => Ok(()),
            s => Err(bad(format!("status {s}"))),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const FAR: &str = "https://mcp.example.com/a/mcp";

    #[test]
    fn a_far_server_cannot_point_inside() {
        let not = |url: &str| ask(url, FAR, Send::Get).unwrap_err().message;
        for ip in ["10.0.0.1", "192.168.1.1", "127.0.0.1", "169.254.169.254", "[::1]", "[fd00::1]"] {
            assert!(not(&format!("https://{ip}/x")).contains("public internet"), "{ip}");
            assert!(check_page(&format!("https://{ip}/x"), FAR).is_err(), "{ip}");
        }
        assert!(not("https://localhost/x").contains("public internet"));
        assert!(not("http://127.0.0.1/x").contains("https"));
        assert!(not("http://example.com/x").contains("https"));
        assert!(not("file:///etc/passwd").contains("not a web address"));
        assert!(not("https://good.example.com@10.0.0.1/").contains("not a web address"));
        let header = "Bearer resource_metadata=\"https://10.0.0.1/meta\"";
        assert!(start(FAR, header, &App::default(), None).err().unwrap().message.contains("public internet"));
        assert!(start("http://mcp.example.com", "", &App::default(), None).is_err());
        // Its own address, and a server on this computer, may be anywhere.
        assert!(
            near("https://MCP.example.com:443/token", FAR) && !near("https://mcp.example.com:8443/", FAR)
        );
        assert!(near("http://localhost:1/x", "http://127.0.0.1:2/mcp"));
        assert!(check("http://example.com/x", "http://127.0.0.1:2/mcp").is_err());
    }

    #[test]
    fn reads_the_header() {
        let h = r#"Basic realm="a, scope=\"no\"", Bearer error=invalid_token, resource_metadata="https://x/y?a=b", scope="a b""#;
        assert_eq!(challenge_value(h, "scope").unwrap(), "a b");
        assert_eq!(challenge_value(h, "error").unwrap(), "invalid_token");
        assert_eq!(challenge_value(h, "resource_metadata").unwrap(), "https://x/y?a=b");
        assert_eq!(challenge_value("Bearer scope=\"open", "scope").unwrap(), "open");
        assert!(challenge_value("Bearer", "scope").is_none() && challenge_value("=", "scope").is_none());
    }

    #[test]
    fn small_parts() {
        assert_eq!(unescape("a%20b+c%2"), "a b c%2");
        // The example of RFC 7636.
        assert_eq!(
            challenge("dBjftJeZ4CVP-mB92K27uhbUJU1p1r_wW1gFWFOEjXk"),
            "E9Melhoa2OwvFrEMTJguCHaoeK1t8URWbuGJSstw-cM"
        );
        assert_eq!(reason(400, "invalid_grant"), "invalid_grant");
        assert_eq!(reason(400, "Token abc123 is bad"), "status 400");
        assert_eq!(split("HTTPS://A.b:443/c?d"), None, "only the usual spelling");
        assert_eq!(split("https://A.b:443/c?d"), Some(("https://a.b".into(), "/c?d")));
    }
}
