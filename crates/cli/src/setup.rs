//! Signing in, connecting other providers, and checking that everything works.

use crate::pick::{ask, choose};
use crate::{Args, Res, ok};
use std::io::{IsTerminal, Read, Write};
use std::path::Path;
use std::process::Command;
use touchdown_core::config::{Config, Home, ProviderConfig, project_root};
use touchdown_core::router::{Level, Router, builtin};
use touchdown_core::{account, sandbox};
use touchdown_models::{Cancel, Catalog, ErrorKind, Kind, Provider, Secret, Wire, login as sign_in};
use touchdown_models::{chatgpt, web};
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

/// Providers offered by `touchdown login`: id, name, explanation, page that gives out keys.
const PROVIDERS: &[(&str, &str, &str, &str)] = &[
    (
        "tensorfactory",
        "TensorFactory",
        "every kind of model with one key",
        "https://tensorfactory.ai/settings/keys",
    ),
    ("chatgpt", "ChatGPT", "use your ChatGPT plan, no key", ""),
    ("openai", "OpenAI", "", "https://platform.openai.com/api-keys"),
    ("anthropic", "Anthropic", "", "https://console.anthropic.com/settings/keys"),
    ("google", "Google Gemini", "", "https://aistudio.google.com/apikey"),
    ("openrouter", "OpenRouter", "", "https://openrouter.ai/settings/keys"),
    ("deepseek", "DeepSeek", "", "https://platform.deepseek.com/api_keys"),
    ("groq", "Groq", "", "https://console.groq.com/keys"),
    ("mistral", "Mistral", "", "https://console.mistral.ai/api-keys"),
    ("xai", "xAI", "", "https://console.x.ai"),
    ("ollama", "Ollama", "models on this computer, no key", ""),
    ("lmstudio", "LM Studio", "models on this computer, no key", ""),
    ("other", "Other", "any address that speaks the OpenAI format", ""),
];

fn key_from_env(id: &str) -> Option<(String, Secret)> {
    let var = format!("{}_API_KEY", id.to_uppercase().replace('-', "_"));
    let key = std::env::var(&var).ok().filter(|v| !v.trim().is_empty())?;
    Some((var, Secret::new(key)))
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
    let known = PROVIDERS.iter().find(|p| p.0 == id);
    let name = known.map_or(id, |p| p.1);
    let s = if !std::io::stdin().is_terminal() {
        let mut s = String::new();
        std::io::stdin().read_to_string(&mut s).map_err(|e| e.to_string())?;
        s
    } else {
        if let (Some((var, key)), false) = (key_from_env(id), a.has("key")) {
            println!("{}", dim(&format!("Using the {name} key in {var}.")));
            return Ok((key, false));
        }
        if let Some(page) = known.map(|p| p.3).filter(|p| !p.is_empty()) {
            println!("{}", dim(&format!("  Get a key at {page}")));
        }
        ask(&format!("Paste your {name} key:"), true)?
    };
    let k = Secret::new(s);
    if k.expose().is_empty() || k.expose().contains(char::is_whitespace) {
        Err("That does not look like a key. Nothing was saved.".into())
    } else {
        Ok((k, true))
    }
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
        s if web::SEARCH.iter().any(|x| x.0 == s) => search(home, a, s),
        _ => connect(home, a, &id),
    }
}

fn tensorfactory(home: &Home, a: &Args) -> Res {
    let (key, save) = if a.has("browser") { (browser()?, true) } else { read_key(a, "tensorfactory")? };
    Provider::tensorfactory(Some(key.clone())).test_key().map_err(refused)?;
    if save {
        home.save_key("tensorfactory", Some(&key))?;
    }
    // A model of another provider chosen earlier would leave the new key unused.
    let mut config = Config::load(home)?;
    if config.model.contains(':') {
        config.model = Config::default().model;
        config.save(home)?;
        println!("{}", dim("Models are chosen automatically again. Change that with /model."));
    }
    let found = Router::new(home.clone(), config).refresh().map(|c| {
        let kinds: Vec<String> = Kind::ALL
            .iter()
            .map(|k| (c.of(*k).count(), k.title().to_lowercase()))
            .filter(|(n, _)| *n > 0)
            .map(|(n, t)| format!("{n} {t}"))
            .collect();
        (c.models.len(), kinds.join(", "))
    });
    match found {
        Ok((n, kinds)) => {
            println!("{} TensorFactory is ready with {n} models.", green("✓"));
            println!("{}", dim(&format!("  {kinds}. See them all with: touchdown models")));
        }
        Err(_) => println!("{} TensorFactory is ready.", green("✓")),
    }
    ok()
}

fn refused(e: touchdown_models::Error) -> String {
    match e.kind {
        ErrorKind::Auth | ErrorKind::Invalid | ErrorKind::Refused => {
            "The key was not accepted, so it was not saved. Copy it again and retry.".into()
        }
        _ => format!("The key could not be checked, so it was not saved: {}", e.message),
    }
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
    open_page(&p.url);
    println!("{}", dim("Waiting…"));
    sign_in::wait(&open, &mut p, &Cancel::default()).map_err(|e| e.message)
}

fn open_page(url: &str) {
    let opener = if cfg!(target_os = "macos") { "open" } else { "xdg-open" };
    let quiet = std::process::Stdio::null;
    let _ = Command::new(opener).arg(url).stdout(quiet()).stderr(quiet()).spawn();
}

/// "Sign in with ChatGPT": the user's plan pays, and OpenAI's page asks for the permission.
fn with_chatgpt(home: &Home) -> Res {
    if !std::io::stdin().is_terminal() {
        return Err("Signing in with ChatGPT needs a terminal and a browser on this computer.".into());
    }
    let p = chatgpt::start(&account::load(home)).map_err(|e| e.message)?;
    println!("Continue with ChatGPT in your browser. If it did not open, use this address:\n  {}", p.url);
    open_page(&p.url);
    println!("{}", dim("Waiting… Ctrl+C stops."));
    let new = p.finish(std::time::Duration::from_secs(600)).map_err(|e| e.message)?;
    account::save(home, &new)?;
    let router = Router::new(home.clone(), Config::load(home)?);
    let models = router.other_catalog("chatgpt")?.models;
    println!("{} Signed in with ChatGPT: {} models.", green("✓"), models.len());
    println!("{}", dim("  Using ChatGPT plan. See and manage its usage: https://chatgpt.com/settings/usage"));
    if home.key("tensorfactory", None).is_some() || models.is_empty() {
        let example = models.first().map_or("<model>", |m| m.id.as_str());
        println!("Use one with: touchdown -m chatgpt:{}", clean(example));
        return ok();
    }
    let list: Vec<(String, String)> = models.iter().map(|m| (m.id.clone(), String::new())).collect();
    let at = choose("Which model should Touchdown use?", &list)?;
    let mut config = Config::load(home)?;
    config.model = format!("chatgpt:{}", list[at].0);
    config.save(home)?;
    println!("{} Using {}. Change it any time with /model.", green("✓"), clean(&config.model));
    ok()
}

/// A key for web searches. The first search shows whether it works, because each one may cost money.
fn search(home: &Home, a: &Args, id: &str) -> Res {
    let mut config = Config::load(home)?;
    if id == "searxng" {
        let url = match a.get("url") {
            Some(u) => u.to_string(),
            None if std::io::stdin().is_terminal() => ask("Address of your SearXNG server:", false)?,
            None => return Err("Where is it? Add --url https://…".into()),
        };
        web::host(&url).ok_or("That is not a web address.")?;
        config.web.url = url.trim_end_matches('/').into();
    } else {
        let page = web::SEARCH.iter().find(|s| s.0 == id).map_or("", |s| s.2);
        println!("{}", dim(&format!("  Get a key at {page}")));
        let (key, save) = read_key(a, id)?;
        if save {
            home.save_key(id, Some(&key))?;
        }
        config.web.url.clear();
    }
    config.web.search = id.into();
    config.save(home)?;
    println!(
        "{} Touchdown can now search the web with {id}. What it searches for goes to that service.",
        green("✓")
    );
    ok()
}

fn connect(home: &Home, a: &Args, id: &str) -> Res {
    let asked = std::io::stdin().is_terminal();
    let (id, url) = if id == "other" && asked {
        let url = ask("Address, such as https://models.example.com/v1:", false)?;
        (ask("A short name for it:", false)?.to_lowercase(), Some(url))
    } else {
        (id.to_string(), a.get("url").map(String::from))
    };
    let id = id.as_str();
    if id.is_empty() || !id.chars().all(|c| c.is_ascii_alphanumeric() || c == '-') {
        return Err("Provider names use letters, digits and `-`.".into());
    }
    // Loaded fresh: options given for this one command must not become permanent settings.
    let mut config = Config::load(home)?;
    let mut conf = match (url, config.providers.get(id).cloned().or_else(|| builtin(id))) {
        (Some(u), old) => {
            ProviderConfig { base_url: u.trim_end_matches('/').into(), ..old.unwrap_or_default() }
        }
        (None, Some(old)) => old,
        (None, None) => return Err(format!("Where is {id}? Add --url https://…/v1")),
    };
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
    let local = ["http://localhost", "http://127.0.0.1"]
        .iter()
        .any(|l| conf.base_url.strip_prefix(l).is_some_and(|r| r.is_empty() || r.starts_with([':', '/'])));
    let mut key = None;
    if !local {
        if !conf.base_url.starts_with("https://") {
            return Err("The address must start with https://, or your key could be read by others.".into());
        }
        key = Some(read_key(a, id)?);
    }
    let wire = if conf.format == "anthropic" { Wire::Anthropic } else { Wire::OpenAi };
    let p = Provider {
        id: id.into(),
        wire,
        base_url: conf.base_url.clone(),
        key: key.as_ref().map(|k| k.0.clone()),
    };
    let models = match Catalog::fetch(&p) {
        Ok(c) => {
            // OpenRouter shows its list to everyone, so the list says nothing about the key.
            if id == "openrouter" {
                p.test_key().map_err(refused)?;
            }
            c.models
        }
        Err(_) if local => {
            return Err(format!("Nothing answers at {}. Start it, then retry.", conf.base_url));
        }
        // Some servers have no list; others are only known to work once a model is used.
        Err(e) if e.kind == ErrorKind::Invalid && builtin(id).is_none() => vec![],
        Err(e) => return Err(refused(e)),
    };
    if let Some((k, true)) = &key {
        home.save_key(id, Some(k))?;
    }
    config.providers.insert(id.into(), conf);
    println!("{} {id} is ready: {} models.", green("✓"), models.len());
    let list: Vec<(String, String)> = models
        .iter()
        .filter(|m| m.kind == Kind::Language && m.tools)
        .map(|m| (m.id.clone(), String::new()))
        .collect();
    // Without TensorFactory there is nothing `auto` could pick from.
    let needed = home.key("tensorfactory", None).is_none();
    if asked && needed && !list.is_empty() {
        config.save(home)?;
        let at = choose("Which model should Touchdown use?", &list)?;
        config.model = format!("{id}:{}", list[at].0);
        println!("{} Using {}. Change it any time with /model.", green("✓"), clean(&config.model));
    } else {
        let example = list.first().map_or("<model>", |m| m.0.as_str());
        println!("Use one with: touchdown -m {id}:{}", clean(example));
    }
    config.save(home)?;
    ok()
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
            Err("not available, so commands are checked one by one and plugins are off. On Linux, install bubblewrap; some systems, such as Ubuntu 24.04, also block it.".into())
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
                .ok_or("none found; set one with touchdown check \"npm test\"".into()),
            "check command",
            false,
        );
    }
    if good { ok() } else { Ok(std::process::ExitCode::FAILURE) }
}
