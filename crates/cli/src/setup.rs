//! Signing in, connecting other providers, and checking that everything works.

use crate::pick::{ask, choose};
use crate::{Args, Res, ok};
use std::io::{IsTerminal, Read, Write};
use std::path::Path;
use std::process::Command;
use touchdown_core::config::{Config, Home, project_root};
use touchdown_core::connect::{self, Connected, PROVIDERS, key_from_env};
use touchdown_core::mcp::ServerConfig;
use touchdown_core::router::{Level, Router};
use touchdown_core::{account, sandbox, signin};
use touchdown_models::{Cancel, Provider, Secret, login as sign_in};
use touchdown_tui::style::{bold, clean, dim, green, red, yellow};

/// Asks a yes or no question. Without a terminal the answer is no.
pub fn yes(question: &str, default: bool) -> bool {
    if !std::io::stdin().is_terminal() {
        return false;
    }
    print!("{question} [{}] ", if default { "Y/n" } else { "y/N" });
    let _ = std::io::stdout().flush();
    let mut s = String::new();
    let _ = std::io::stdin().read_line(&mut s);
    match s.trim().to_lowercase().as_str() {
        "" => default,
        "y" | "yes" => true,
        _ => false,
    }
}

/// Takes a key from a `.env` file, a pipe, the environment or a hidden prompt.
/// The second value is false when the key should not be saved because it already lives in the environment.
fn read_key(a: &Args, id: &str) -> Result<(Secret, bool), String> {
    if let Some(file) = a.get("from") {
        let text = std::fs::read_to_string(file).map_err(|e| format!("{file}: {e}"))?;
        let mut keys: Vec<(String, String)> = text
            .lines()
            .filter(|l| !l.trim_start().starts_with('#'))
            .filter_map(|l| {
                let (k, v) = l.split_once('=')?;
                Some((
                    k.trim().trim_start_matches("export ").to_lowercase(),
                    v.trim().trim_matches(['"', '\'']).to_string(),
                ))
            })
            .filter(|(_, v)| !v.is_empty())
            .collect();
        let named = keys.iter().position(|(k, _)| k.contains(id));
        let at =
            named.or_else(|| (keys.len() == 1).then_some(0)).ok_or(format!("{file} has no key for {id}"))?;
        return Ok((Secret::new(keys.swap_remove(at).1), true));
    }
    let name = connect::name(id);
    let s = if !std::io::stdin().is_terminal() {
        let mut s = String::new();
        std::io::stdin().read_to_string(&mut s).map_err(|e| e.to_string())?;
        s
    } else {
        if let (Some((var, key)), false) = (key_from_env(id), a.has("key")) {
            println!("{}", dim(&format!("Using the {name} key in {var}.")));
            return Ok((key, false));
        }
        if let Some(page) = connect::page(id) {
            println!("{}", dim(&format!("  Get a key at {page}")));
        }
        ask(&format!("Paste your {name} key:"), true)?
    };
    Ok((connect::read_key(&s)?, true))
}

/// `touchdown login`: choose a provider, paste a key, done.
pub fn login(home: &Home, a: &Args) -> Res {
    let id = match a.words.first() {
        Some(w) => w.to_lowercase(),
        // Scripts: a key without a provider belongs to TensorFactory.
        None if a.has("browser") || a.has("key") || a.has("from") || !std::io::stdin().is_terminal() => {
            "tensorfactory".into()
        }
        None => {
            let list: Vec<(String, String)> = PROVIDERS
                .iter()
                .map(|(id, name, about, _)| {
                    let found = key_from_env(id).map(|(var, _)| format!("key found in {var}"));
                    (name.to_string(), found.unwrap_or(about.to_string()))
                })
                .collect();
            PROVIDERS[choose("Connect a model provider", &list)?].0.into()
        }
    };
    match id.as_str() {
        "tensorfactory" => tensorfactory(home, a),
        "chatgpt" => with_chatgpt(home),
        s if connect::is_search(s) => search(home, a, s),
        _ => other(home, a, &id),
    }
}

fn router(home: &Home) -> Result<Router, String> {
    // Loaded fresh: options given for this one command must not become permanent settings.
    Ok(Router::new(home.clone(), Config::load(home)?))
}

fn report(c: &Connected) {
    println!("{} {}", green("✓"), clean(&c.text));
    c.detail.lines().for_each(|l| println!("{}", dim(&format!("  {}", clean(l)))));
}

/// Without TensorFactory there is nothing `auto` could pick from, so the user picks a model.
fn first_model(home: &Home, id: &str, c: &Connected) -> Res {
    let needed = home.key("tensorfactory", None).is_none();
    if !needed || c.models.is_empty() || !std::io::stdin().is_terminal() {
        let example = c.models.first().map_or("<model>", String::as_str);
        println!("Use one with: touchdown -m {id}:{}", clean(example));
        return ok();
    }
    let list: Vec<(String, String)> = c.models.iter().map(|m| (m.clone(), String::new())).collect();
    let at = choose("Which model should Touchdown use?", &list)?;
    let mut config = Config::load(home)?;
    config.model = format!("{id}:{}", c.models[at]);
    config.save(home)?;
    println!("{} Using {}. Change it any time with /model.", green("✓"), clean(&config.model));
    ok()
}

fn tensorfactory(home: &Home, a: &Args) -> Res {
    let (key, save) = if a.has("browser") { (browser()?, true) } else { read_key(a, "tensorfactory")? };
    report(&connect::tensorfactory(&router(home)?, &key, save)?);
    println!("{}", dim("  See all models with: touchdown models"));
    ok()
}

/// Signs in on the TensorFactory page instead of pasting a key.
fn browser() -> Result<Secret, String> {
    let open = Provider::tensorfactory(None);
    let machine = Command::new("hostname")
        .output()
        .ok()
        .map(|o| String::from_utf8_lossy(&o.stdout).trim().to_string())
        .unwrap_or_default();
    let mut p = sign_in::start(&open, if machine.is_empty() { "computer" } else { &machine })
        .map_err(|e| e.message)?;
    println!("Your code is {}", bold(&clean(&p.code)));
    println!("Check that it matches in your browser, then approve it:\n  {}", clean(&p.url));
    connect::open_page(&p.url);
    println!("{}", dim("Waiting…"));
    sign_in::wait(&open, &mut p, &Cancel::default()).map_err(|e| e.message)
}

pub fn mcp_login(home: &Home, s: &ServerConfig) -> Result<(), String> {
    if !std::io::stdin().is_terminal() {
        return Err("Signing in to a tool server needs a terminal and a browser on this computer.".into());
    }
    signin::login(home, s, &Cancel::default(), |url| {
        println!("Continue in your browser. If it did not open, use this address:\n  {}", clean(url));
        println!("{}", dim("Waiting… Ctrl+C stops."));
        connect::open_page(url);
    })?;
    println!("Signed in to {}. Sessions that are already open need a restart to use it.", s.name);
    Ok(())
}

pub fn mcp_logout(home: &Home, s: &ServerConfig) -> Res {
    match signin::logout(home, s)? {
        true => println!("Signed out of {}.", s.name),
        false => println!("You were not signed in to {}.", s.name),
    }
    ok()
}

fn with_chatgpt(home: &Home) -> Res {
    if !std::io::stdin().is_terminal() {
        return Err("Signing in with ChatGPT needs a terminal and a browser on this computer.".into());
    }
    let c = connect::chatgpt(&router(home)?, &Cancel::default(), |url| {
        println!("Continue with ChatGPT in your browser. If it did not open, use this address:\n  {url}");
        println!("{}", dim("Waiting… Ctrl+C stops."));
    })?;
    report(&c);
    first_model(home, "chatgpt", &c)
}

fn search(home: &Home, a: &Args, id: &str) -> Res {
    let router = router(home)?;
    let c = if id == "searxng" {
        let url = match a.get("url") {
            Some(u) => u.to_string(),
            None if std::io::stdin().is_terminal() => ask("Address of your SearXNG server:", false)?,
            None => return Err("Where is it? Add --url https://…".into()),
        };
        connect::search(&router, id, Some(&url), None, false)?
    } else {
        let (key, save) = read_key(a, id)?;
        connect::search(&router, id, None, Some(&key), save)?
    };
    report(&c);
    ok()
}

fn other(home: &Home, a: &Args, id: &str) -> Res {
    let (id, url) = if id == "other" && std::io::stdin().is_terminal() {
        let url = ask("Address, such as https://models.example.com/v1:", false)?;
        (ask("A short name for it:", false)?.to_lowercase(), Some(url))
    } else {
        (id.to_string(), a.get("url").map(String::from))
    };
    let router = router(home)?;
    let mut conf = connect::settings(&router, &id, url.as_deref())?;
    if let Some(f) = a.get("format") {
        if !matches!(f, "openai" | "anthropic") {
            return Err("--format is openai or anthropic".into());
        }
        conf.format = f.into();
    }
    let number =
        |n: &str| a.get(n).map(|v| v.parse::<f64>().map_err(|_| format!("--{n} needs a number"))).transpose();
    conf.context = number("context")?.map(|n| n as u64).or(conf.context);
    conf.input_price = number("input-price")?.or(conf.input_price);
    conf.output_price = number("output-price")?.or(conf.output_price);
    let key = if connect::is_local(&conf.base_url) { None } else { Some(read_key(a, &id)?) };
    let save = key.as_ref().is_some_and(|k| k.1);
    let c = connect::provider(&router, &id, conf, key.as_ref().map(|k| &k.0), save)?;
    report(&c);
    first_model(home, &id, &c)
}

pub fn logout(home: &Home, id: &str) -> Res {
    let ended = if id == "chatgpt" { account::sign_out(home) } else { Ok(true) };
    home.save_key(id, None)?;
    let mut c = Config::load(home)?;
    c.providers.remove(id);
    if c.web.search == id {
        c.web = Default::default();
    }
    if c.model.starts_with(&format!("{id}:")) {
        c.model = Config::default().model;
    }
    c.save(home)?;
    match id {
        "chatgpt" if ended? => println!("Signed out of ChatGPT."),
        "chatgpt" => println!("You were not signed in with ChatGPT."),
        _ => println!("Removed the {id} key from this computer."),
    }
    if let Some((var, _)) = key_from_env(id) {
        println!("{}", dim(&format!("{var} is still set in your shell and will still be used.")));
    }
    ok()
}

pub fn doctor(router: &Router, dir: &Path) -> Res {
    let mut good = true;
    let mut line = |state: Result<String, String>, what: &str, needed: bool| match state {
        Ok(s) => println!("{} {what} {}", green("✓"), dim(&clean(&s))),
        Err(e) => {
            good &= !needed;
            println!("{} {what} {}", if needed { red("✗") } else { yellow("!") }, clean(&e));
        }
    };
    let git = Command::new("git").arg("--version").output().ok().filter(|o| o.status.success());
    line(
        git.map(|o| String::from_utf8_lossy(&o.stdout).trim().to_string())
            .ok_or("not found; undo and parallel agents need it".into()),
        "git",
        false,
    );
    line(
        if sandbox::available() {
            Ok("commands run in a sandbox".into())
        } else {
            Err("not available, so nothing contains commands: a second model checks them one by one, the project's check needs your yes, and plugins are off. On Linux, install bubblewrap; some systems, such as Ubuntu 24.04, also block it.".into())
        },
        "sandbox",
        false,
    );
    let p = router.tensorfactory();
    line(
        match p.key {
            None => Err("not signed in; run touchdown login".into()),
            Some(_) => p.test_key().map(|_| "signed in".into()).map_err(|e| e.message),
        },
        "TensorFactory",
        router.connected().is_empty(),
    );
    for l in [("fast", Level::Fast), ("balanced", Level::Balanced), ("best", Level::Best)] {
        line(router.target(l.0, l.1).map(|t| t.name()), l.0, false);
    }
    for id in router.connected() {
        line(router.other_catalog(&id).map(|c| format!("{} models", c.models.len())), &id, false);
    }
    if let Some((name, ..)) = router.search_service() {
        line(Ok(name), "web search", false);
    }
    line(project_root(dir).map(|r| r.display().to_string()), "project", false);
    if let Ok(r) = project_root(dir) {
        line(
            touchdown_brain::check_command(&r)
                .or_else(|| touchdown_brain::build_command(&r))
                .ok_or("none found; set one with touchdown check \"npm test\"".into()),
            "check command",
            false,
        );
    }
    if good { ok() } else { Ok(std::process::ExitCode::FAILURE) }
}
