//! Connecting model providers and search services, for `touchdown login` and for `/login` in the app.
//! Nothing here asks questions or draws; a key is checked before it is saved.

use crate::config::{Config, Home, ProviderConfig};
use crate::router::builtin;
use crate::{Result, Router, account};
use std::net::TcpStream;
use std::process::{Command, Stdio};
use std::time::Duration;
use touchdown_models::{Cancel, Catalog, Error, ErrorKind, Kind, Provider, Secret, Wire, chatgpt, web};

/// Providers on offer: id, name, explanation, page that gives out keys.
pub const PROVIDERS: &[(&str, &str, &str, &str)] = &[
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

/// What happened, in words, and the models that can write code.
#[derive(Debug, Default)]
pub struct Connected {
    pub text: String,
    pub detail: String,
    pub models: Vec<String>,
}

/// What the user has to fill in.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Field {
    Address,
    Name,
    Key,
}

pub fn is_search(id: &str) -> bool {
    web::SEARCH.iter().any(|s| s.0 == id)
}

pub fn name(id: &str) -> &str {
    PROVIDERS.iter().find(|p| p.0 == id).map_or(id, |p| p.1)
}

/// The page that gives out keys.
pub fn page(id: &str) -> Option<&'static str> {
    let search = || web::SEARCH.iter().find(|s| s.0 == id).map(|s| s.2);
    PROVIDERS.iter().find(|p| p.0 == id).map(|p| p.3).or_else(search).filter(|p| !p.is_empty())
}

pub fn key_from_env(id: &str) -> Option<(String, Secret)> {
    let var = format!("{}_API_KEY", id.to_uppercase().replace('-', "_"));
    let key = std::env::var(&var).ok().filter(|v| !v.trim().is_empty())?;
    Some((var, Secret::new(key)))
}

pub fn read_key(text: &str) -> Result<Secret> {
    let k = Secret::new(text);
    if k.expose().is_empty() || k.expose().contains(|c: char| c.is_whitespace() || c.is_control()) {
        return Err("That does not look like a key. Nothing was saved.".into());
    }
    Ok(k)
}

/// A name for the user's own provider. The known names would mix up whose key goes where.
pub fn check_name(id: &str) -> Result<()> {
    if id.is_empty() || !id.chars().all(|c| c.is_ascii_alphanumeric() || c == '-') {
        return Err("Provider names use letters, digits and `-`.".into());
    }
    if PROVIDERS.iter().any(|p| p.0 == id) || is_search(id) {
        return Err(format!("`{id}` is taken. Choose another name."));
    }
    Ok(())
}

/// A model server on this computer, which needs no key.
pub fn is_local(url: &str) -> bool {
    ["http://localhost", "http://127.0.0.1"]
        .iter()
        .any(|l| url.strip_prefix(l).is_some_and(|r| r.is_empty() || r.starts_with([':', '/'])))
}

/// Whether a model server of this kind is running on this computer right now.
pub fn is_running(id: &str) -> bool {
    let Some(c) = builtin(id).filter(|c| is_local(&c.base_url)) else { return false };
    let port = c.base_url.split('/').nth(2).and_then(|h| h.rsplit(':').next()?.parse::<u16>().ok());
    port.is_some_and(|p| {
        TcpStream::connect_timeout(&([127, 0, 0, 1], p).into(), Duration::from_millis(100)).is_ok()
    })
}

pub fn fields(router: &Router, id: &str) -> Vec<Field> {
    let known = || router.config.read().unwrap().providers.get(id).cloned().or_else(|| builtin(id));
    match id {
        "chatgpt" => vec![],
        "searxng" => vec![Field::Address],
        "other" => vec![Field::Address, Field::Name, Field::Key],
        "tensorfactory" => vec![Field::Key],
        _ if is_search(id) => vec![Field::Key],
        _ => match known() {
            Some(c) if is_local(&c.base_url) => vec![],
            Some(_) => vec![Field::Key],
            None => vec![Field::Address, Field::Key],
        },
    }
}

fn refused(e: Error) -> String {
    match e.kind {
        ErrorKind::Auth | ErrorKind::Invalid | ErrorKind::Refused => {
            "The key was not accepted, so it was not saved. Copy it again and retry.".into()
        }
        _ => format!("The key could not be checked, so it was not saved: {}", e.message),
    }
}

fn keep(home: &Home, id: &str, key: Option<&Secret>) -> Result<()> {
    key.map_or(Ok(()), |k| home.save_key(id, Some(k)))
}

/// A key in the environment wins over a saved one, which is confusing when nobody says so.
fn hidden_by_env(id: &str, key: Option<&Secret>) -> String {
    match key_from_env(id) {
        Some((var, old)) if key.is_some_and(|k| k.expose() != old.expose()) => {
            format!("{var} is set in your shell and is used instead of this key. Remove it there first.")
        }
        _ => String::new(),
    }
}

pub fn tensorfactory(router: &Router, key: &Secret, save: bool) -> Result<Connected> {
    let p = Provider { key: Some(key.clone()), ..router.tensorfactory() };
    p.test_key().map_err(refused)?;
    if save {
        keep(router.home(), "tensorfactory", Some(key))?;
    }
    // A model of another provider chosen earlier would leave the new key unused.
    let mut detail = vec![];
    let mut config = Config::load(router.home())?;
    if is_other(&config.model) {
        config.model = Config::default().model;
        config.save(router.home())?;
        detail.push("Models are chosen automatically again. Change that with /model.".to_string());
    }
    router.learn()?;
    let mut text = "TensorFactory is ready.".to_string();
    if let Ok(c) = router.refresh() {
        let kinds: Vec<String> = Kind::ALL
            .iter()
            .map(|k| (c.of(*k).count(), k.title().to_lowercase()))
            .filter(|(n, _)| *n > 0)
            .map(|(n, t)| format!("{n} {t}"))
            .collect();
        text = format!("TensorFactory is ready with {} models.", c.models.len());
        detail.insert(0, format!("{}.", kinds.join(", ")));
    }
    detail.push(hidden_by_env("tensorfactory", save.then_some(key)));
    detail.retain(|d| !d.is_empty());
    Ok(Connected { text, detail: detail.join("\n"), models: vec![] })
}

/// `openai:<model>` and the like, but not TensorFactory's own `maker/model:variant`.
pub fn is_other(model: &str) -> bool {
    model.split_once(':').is_some_and(|(id, _)| !id.contains('/'))
}

/// The settings to use for a provider: known ones, with the user's address if there is one.
pub fn settings(router: &Router, id: &str, url: Option<&str>) -> Result<ProviderConfig> {
    if id.is_empty() || !id.chars().all(|c| c.is_ascii_alphanumeric() || c == '-') {
        return Err("Provider names use letters, digits and `-`.".into());
    }
    // Loaded fresh: options given for one command must not become permanent settings.
    let old = Config::load(router.home())?.providers.get(id).cloned().or_else(|| builtin(id));
    let c = match (url, old) {
        (Some(u), old) => {
            ProviderConfig { base_url: u.trim().trim_end_matches('/').into(), ..old.unwrap_or_default() }
        }
        (None, Some(old)) => old,
        (None, None) => return Err(format!("Where is {id}? Add --url https://…/v1")),
    };
    check_address(&c.base_url)?;
    Ok(c)
}

pub fn check_address(url: &str) -> Result<()> {
    if is_local(url) || url.starts_with("https://") {
        return Ok(());
    }
    Err("The address must start with https://, or your key could be read by others.".into())
}

/// Any provider except TensorFactory and ChatGPT. The key is saved only when `save` is set.
pub fn provider(
    router: &Router,
    id: &str,
    conf: ProviderConfig,
    key: Option<&Secret>,
    save: bool,
) -> Result<Connected> {
    check_address(&conf.base_url)?;
    let local = is_local(&conf.base_url);
    let wire = if conf.format == "anthropic" { Wire::Anthropic } else { Wire::OpenAi };
    let p = Provider { id: id.into(), wire, base_url: conf.base_url.clone(), key: key.cloned() };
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
    let saved = key.filter(|_| save);
    keep(router.home(), id, saved)?;
    let mut config = Config::load(router.home())?;
    config.providers.insert(id.into(), conf);
    config.save(router.home())?;
    router.learn()?;
    Ok(Connected {
        text: format!("{} is ready: {} models.", name(id), models.len()),
        detail: hidden_by_env(id, saved),
        models: models.into_iter().filter(|m| m.kind == Kind::Language && m.tools).map(|m| m.id).collect(),
    })
}

/// A service for web searches. The first search shows whether a key works, because each one may cost money.
pub fn search(
    router: &Router,
    id: &str,
    url: Option<&str>,
    key: Option<&Secret>,
    save: bool,
) -> Result<Connected> {
    let mut config = Config::load(router.home())?;
    config.web.url.clear();
    if id == "searxng" {
        let url = url.map(str::trim).ok_or("Where is it? Add --url https://…")?;
        web::host(url).ok_or("That is not a web address.")?;
        config.web.url = url.trim_end_matches('/').into();
    }
    let saved = key.filter(|_| save);
    keep(router.home(), id, saved)?;
    config.web.search = id.into();
    config.save(router.home())?;
    router.learn()?;
    Ok(Connected {
        text: format!(
            "Touchdown can now search the web with {id}. What it searches for goes to that service."
        ),
        detail: hidden_by_env(id, saved),
        models: vec![],
    })
}

/// "Sign in with ChatGPT": the user's plan pays, and OpenAI's page asks for the permission.
/// `show` gets the address, in case the browser does not open.
pub fn chatgpt(router: &Router, cancel: &Cancel, show: impl FnOnce(&str)) -> Result<Connected> {
    let p = chatgpt::start(&account::load(router.home())).map_err(|e| e.message)?;
    show(&p.url);
    open_page(&p.url);
    let new = p.finish(Duration::from_secs(600), cancel).map_err(|e| match e.kind {
        ErrorKind::Cancelled => "The sign-in was stopped.".into(),
        _ => e.message,
    })?;
    account::save(router.home(), &new)?;
    router.learn()?;
    let models = router.other_catalog("chatgpt")?.models;
    Ok(Connected {
        text: format!("Signed in with ChatGPT: {} models.", models.len()),
        detail: "Using ChatGPT plan. See and manage its usage: https://chatgpt.com/settings/usage".into(),
        models: models.into_iter().map(|m| m.id).collect(),
    })
}

/// Everything the app collected for one sign-in.
pub struct Login {
    pub id: String,
    pub url: Option<String>,
    pub key: Option<Secret>,
}

pub fn login(router: &Router, l: &Login, cancel: &Cancel, show: impl FnOnce(&str)) -> Result<Connected> {
    let (id, url) = (l.id.as_str(), l.url.as_deref());
    // A key from the environment is used, but it stays where it is.
    let (found, save) = (key_from_env(id).map(|(_, k)| k), l.key.is_some());
    let key = l.key.as_ref().or(found.as_ref());
    match id {
        "tensorfactory" => tensorfactory(router, key.ok_or("A key is needed.")?, save),
        "chatgpt" => chatgpt(router, cancel, show),
        _ if is_search(id) => search(router, id, url, key, save),
        _ => provider(router, id, settings(router, id, url)?, key, save),
    }
}

pub fn open_page(url: &str) {
    let opener = if cfg!(target_os = "macos") { "open" } else { "xdg-open" };
    let _ = Command::new(opener).arg(url).stdout(Stdio::null()).stderr(Stdio::null()).spawn();
}

#[cfg(test)]
mod tests {
    use super::*;
    use touchdown_models::fake::{Answer, Fake};

    fn bed(name: &str, answers: Vec<Answer>) -> (Router, Fake) {
        let dir = std::env::temp_dir().join(format!("td-connect-{name}-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        let fake = Fake::new(answers);
        (Router::for_test(Home(dir), Config::default(), fake.provider()), fake)
    }

    #[test]
    fn only_good_keys_are_saved() {
        let bad = Answer::Raw(401, r#"{"error":{"message":"no"}}"#.into());
        let good = Answer::Raw(400, r#"{"error":{"message":"empty"}}"#.into());
        let (r, _fake) = bed("keys", vec![bad, good]);
        let saved = || std::fs::read_to_string(r.home().path("keys.toml")).unwrap_or_default();
        let config = Config { model: "openai:x".into(), ..Default::default() };
        config.save(r.home()).unwrap();
        let key = read_key(" tf_new_key_123 \n").unwrap();
        assert!(tensorfactory(&r, &key, true).unwrap_err().contains("not accepted"));
        assert!(!saved().contains("tf_new_key_123"));
        let done = tensorfactory(&r, &key, true).unwrap();
        assert!(done.text.contains("ready with 6 models"), "{done:?}");
        assert!(saved().contains("tf_new_key_123"));
        assert_eq!(Config::load(r.home()).unwrap().model, "auto");
        assert!(read_key("two words").is_err() && read_key(" ").is_err());
    }

    #[test]
    fn a_new_provider_works_at_once() {
        let (r, fake) = bed("own", vec![]);
        assert!(r.target("work:t/best", crate::router::Level::Fast).is_err());
        assert_eq!(fields(&r, "work"), [Field::Address, Field::Key]);
        let l = Login { id: "work".into(), url: Some(format!("{}/", fake.url)), key: None };
        let done = login(&r, &l, &Cancel::default(), |_| {}).unwrap();
        assert_eq!(done.models, ["t/fast", "t/balanced", "t/best"]);
        assert_eq!(r.target("work:t/best", crate::router::Level::Fast).unwrap().name(), "work:t/best");
        assert!(fields(&r, "work").is_empty());
        let l = Login { id: "far".into(), url: Some("http://example.com/v1".into()), key: None };
        assert!(login(&r, &l, &Cancel::default(), |_| {}).unwrap_err().contains("https://"));
        assert!(
            check_name("work").is_ok() && check_name("tensorfactory").is_err() && check_name("a b").is_err()
        );
        assert!(is_other("openai:x") && !is_other("a/b:free") && !is_other("auto"));
    }
}
