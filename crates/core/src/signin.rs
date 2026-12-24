//! Browser sign-ins for tool servers. Each token is kept under the exact address it was made for, so a
//! changed address never gets it. A refresh token may work only once, so one program at a time renews.

use crate::config::Home;
use crate::mcp::ServerConfig;
use crate::{Result, redact};
use serde_json::json;
use std::collections::BTreeMap;
use std::time::Duration;
use touchdown_models::oauth::{self, App, Login};
use touchdown_models::{Cancel, Error, ErrorKind, rpc};

const FILE: &str = "mcp-tokens.json";
const LOCK: &str = "mcp-tokens.lock";

type All = BTreeMap<String, Login>;

/// Everything read or written here is hidden from prompts and messages from then on.
fn hide(l: &Login) {
    l.secrets().for_each(redact::learn);
}

pub(crate) fn load(home: &Home) -> All {
    let all: All =
        std::fs::read(home.path(FILE)).ok().and_then(|b| serde_json::from_slice(&b).ok()).unwrap_or_default();
    all.values().for_each(hide);
    all
}

/// Only while holding the lock, with what was read after getting it.
fn save(home: &Home, all: &All) -> Result<()> {
    all.values().for_each(hide);
    home.write_private(FILE, &serde_json::to_string_pretty(all).map_err(|e| e.to_string())?)
}

/// What a running server uses to get its token.
pub(crate) struct Access {
    home: Home,
    name: String,
    url: String,
    app: App,
}

impl Access {
    /// `None` when the user's own `Authorization` header does the job.
    pub fn new(home: &Home, c: &ServerConfig) -> Option<Access> {
        if c.headers.iter().any(|h| h.0.eq_ignore_ascii_case("authorization")) {
            return None;
        }
        Some(Access { home: home.clone(), name: c.name.clone(), url: c.url.clone(), app: c.oauth.clone() })
    }

    pub fn command(&self) -> String {
        format!("`touchdown mcp login {}`", self.name)
    }

    /// The saved token as it is.
    pub fn saved(&self) -> Option<String> {
        load(&self.home).remove(&self.url).map(|l| l.access)
    }

    /// A token that should work. `refused` is the one the server just turned down.
    /// `None` when there is no sign-in.
    pub fn token(&self, refused: Option<&str>) -> Result<Option<String>> {
        let good = |l: &Login| !l.is_old() && refused != Some(&l.access);
        match load(&self.home).remove(&self.url) {
            None => return Ok(None),
            Some(l) if good(&l) => return Ok(Some(l.access)),
            Some(_) => {}
        }
        let _lock = self.home.lock(LOCK)?;
        // Another window may have renewed it while we waited.
        let mut all = load(&self.home);
        let Some(old) = all.get(&self.url) else { return Ok(None) };
        if good(old) {
            return Ok(Some(old.access.clone()));
        }
        let ended = || format!("your sign-in has ended. Run {}", self.command());
        if !old.can_renew() {
            return Err(ended());
        }
        // Not stopped by Esc: the old refresh token is gone once this was sent.
        let new = old.renew(&self.url, &self.app).map_err(|e| match e.kind {
            ErrorKind::Auth => ended(),
            _ => format!("your sign-in could not be renewed: {}", e.message),
        })?;
        let token = new.access.clone();
        all.insert(self.url.clone(), new);
        save(&self.home, &all)?;
        Ok(Some(token))
    }
}

/// Signs in to a tool server. `open` gets the address of the page for the user's browser.
pub fn login(home: &Home, c: &ServerConfig, cancel: &Cancel, open: impl FnOnce(&str)) -> Result<()> {
    let say = |m: &str| format!("{}: {m}", c.name);
    if c.url.is_empty() {
        return Err(say("it is a program on this computer, so there is nothing to sign in to"));
    }
    let Some(access) = Access::new(home, c) else {
        return Err(say("it already has a key in `headers`. Remove that first"));
    };
    let fail = |e: Error| match e.kind {
        ErrorKind::Cancelled => "The sign-in was stopped.".to_string(),
        _ => say(&redact::hide_learned(&e.message)),
    };
    c.oauth.secret.iter().for_each(|s| redact::learn(s.expose()));
    oauth::safe(&c.url).map_err(fail)?;
    // Asked without a token, the server says where to sign in and for what.
    let mut headers = c.headers.clone();
    headers.push(("mcp-protocol-version".into(), "2026-07-28".into()));
    headers.push(("mcp-method".into(), "server/discover".into()));
    let hello = json!({"jsonrpc": "2.0", "id": 1, "method": "server/discover", "params": {}});
    let limit = Duration::from_secs(20);
    let a = rpc::post(&c.url, &headers, &hello, limit, cancel, &|_| true, &mut |_| {}).map_err(fail)?;
    let old = load(home).remove(&c.url);
    let p = oauth::start(&c.url, &a.challenge, &c.oauth, old.as_ref()).map_err(fail)?;
    open(&p.url);
    let again = access.command();
    let new = p.finish(Duration::from_secs(600), cancel, again.trim_matches('`')).map_err(fail)?;
    let _lock = home.lock(LOCK)?;
    let mut all = load(home);
    all.insert(c.url.clone(), new);
    save(home, &all)
}

/// Removes the sign-in here and ends it at the place it came from. False if there was none.
pub fn logout(home: &Home, c: &ServerConfig) -> Result<bool> {
    let _lock = home.lock(LOCK)?;
    let mut all = load(home);
    let Some(old) = all.remove(&c.url) else { return Ok(false) };
    save(home, &all)?;
    old.revoke(&c.url, &c.oauth).map(|_| true).map_err(|e| {
        format!(
            "Signed out on this computer, but the server was not told: {}",
            redact::hide_learned(&e.message)
        )
    })
}
