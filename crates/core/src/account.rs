//! The ChatGPT sign-in on this computer. Its tokens change with every renewal, so only one program at a
//! time may renew them.

use crate::Result;
use crate::config::Home;
use touchdown_models::chatgpt::Account;
use touchdown_models::{Error, ErrorKind};

const FILE: &str = "chatgpt.json";

pub fn load(home: &Home) -> Account {
    std::fs::read(home.path(FILE)).ok().and_then(|b| serde_json::from_slice(&b).ok()).unwrap_or_default()
}

pub fn save(home: &Home, a: &Account) -> Result<()> {
    home.write_private(FILE, &serde_json::to_string_pretty(a).map_err(|e| e.to_string())?)
}

/// Held while renewing; other Touchdown windows wait here.
struct Lock(#[allow(dead_code)] std::fs::File);

fn lock(home: &Home) -> Result<Lock> {
    home.create()?;
    let f = std::fs::File::create(home.path("chatgpt.lock")).map_err(|e| e.to_string())?;
    #[cfg(unix)]
    {
        use std::os::fd::AsRawFd;
        // Ends by itself when the file closes, also after a crash.
        unsafe { libc::flock(f.as_raw_fd(), libc::LOCK_EX) };
    }
    Ok(Lock(f))
}

/// A sign-in that is good for at least a few minutes.
pub fn ready(home: &Home) -> Result<Account, Error> {
    let none =
        || Error::new(ErrorKind::Auth, "You are not signed in with ChatGPT. Run `touchdown login chatgpt`.");
    let a = load(home);
    if !a.signed_in() {
        return Err(none());
    }
    if !a.is_old() {
        return Ok(a);
    }
    let io = |m: String| Error::new(ErrorKind::Invalid, m);
    let _lock = lock(home).map_err(io)?;
    // Another window may have renewed it while we waited.
    let a = load(home);
    if !a.signed_in() {
        return Err(none());
    }
    if !a.is_old() {
        return Ok(a);
    }
    let new = a.renew()?;
    save(home, &new).map_err(io)?;
    Ok(new)
}

/// Signs out here and at ChatGPT. Returns false if there was nothing to end.
pub fn sign_out(home: &Home) -> Result<bool> {
    let _lock = lock(home)?;
    let a = load(home);
    if !a.signed_in() {
        return Ok(false);
    }
    let told = a.sign_out();
    // The names of this computer and program stay, so the next sign-in is recognised.
    save(home, &Account { host: a.host, client: a.client, ..Default::default() })?;
    told.map(|_| true)
        .map_err(|e| format!("Signed out on this computer, but ChatGPT was not told: {}", e.message))
}
