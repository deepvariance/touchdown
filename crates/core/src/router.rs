//! Finds the right model and provider for each request, and counts what it costs.

use crate::config::{Config, Home, ProviderConfig};
use crate::{Result, account};
use std::sync::{Mutex, RwLock};
use std::time::{Duration, SystemTime};
use touchdown_models::{
    Cancel, Catalog, Delta, Error, Kind, ModelInfo, Provider, Reply, Request, Secret, Wire,
};

/// How hard the work is; `Auto` maps these to models.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Level {
    Fast,
    Balanced,
    Best,
}

#[derive(Clone)]
pub struct Target {
    pub provider: Provider,
    pub info: ModelInfo,
}

impl Target {
    pub fn context(&self) -> u64 {
        self.info.context.unwrap_or(128_000)
    }
    /// The name a user would type to pick it.
    pub fn name(&self) -> String {
        match self.provider.is_tensorfactory() {
            true => self.info.id.clone(),
            false => format!("{}:{}", self.provider.id, self.info.id),
        }
    }
}

pub struct Router {
    home: Home,
    pub config: RwLock<Config>,
    catalog: RwLock<Catalog>,
    others: Mutex<Vec<(String, Catalog)>>,
    /// Replaces the TensorFactory address in tests.
    test: Option<Provider>,
    spent: Mutex<f64>,
    /// Held while the user is asked about the spending limit.
    pub(crate) limit: Mutex<()>,
}

impl Router {
    pub fn new(home: Home, config: Config) -> Router {
        Router {
            home,
            config: RwLock::new(config),
            catalog: Default::default(),
            others: Default::default(),
            test: None,
            spent: Mutex::new(0.0),
            limit: Mutex::default(),
        }
    }

    pub fn for_test(home: Home, mut config: Config, provider: Provider) -> Router {
        config.presets.fast = "t/fast".into();
        config.presets.judge = "t/fast".into();
        config.presets.balanced = "t/balanced".into();
        config.presets.best = "t/best".into();
        Router { test: Some(provider), ..Router::new(home, config) }
    }

    pub fn home(&self) -> &Home {
        &self.home
    }

    pub fn tensorfactory(&self) -> Provider {
        self.test.clone().unwrap_or_else(|| {
            let mut p = Provider::tensorfactory(self.home.key("tensorfactory", None));
            // For benchmarks and development. Never plain http to another computer: the key would be readable.
            if let Ok(url) = std::env::var("TENSORFACTORY_BASE_URL")
                && (url.starts_with("https://") || url.starts_with("http://127.0.0.1:"))
            {
                p.base_url = url;
            }
            p
        })
    }

    /// The model list. A copy from the last hour is used at once; an older one is replaced.
    pub fn catalog(&self) -> Result<Catalog, Error> {
        {
            let c = self.catalog.read().unwrap();
            if !c.models.is_empty() {
                return Ok(c.clone());
            }
        }
        let path = self.home.path("models.json");
        let age = std::fs::metadata(&path)
            .and_then(|m| m.modified())
            .ok()
            .and_then(|t| SystemTime::now().duration_since(t).ok());
        let saved = || -> Option<Catalog> { serde_json::from_slice(&std::fs::read(&path).ok()?).ok() };
        if self.test.is_none()
            && age.is_some_and(|a| a < Duration::from_secs(3600))
            && let Some(c) = saved().filter(|c| !c.models.is_empty())
        {
            *self.catalog.write().unwrap() = c.clone();
            return Ok(c);
        }
        match self.refresh() {
            Ok(c) => Ok(c),
            // Without a connection the old list is still useful.
            Err(e) => saved().filter(|c| !c.models.is_empty()).ok_or(e),
        }
    }

    pub fn refresh(&self) -> Result<Catalog, Error> {
        let c = Catalog::fetch(&self.tensorfactory())?;
        if self.test.is_none() {
            let _ = self.home.write_private("models.json", &serde_json::to_string(&c).unwrap_or_default());
        }
        *self.catalog.write().unwrap() = c.clone();
        Ok(c)
    }

    /// Takes over what a sign-in just saved. Options given for this run only, such as the model, stay.
    pub fn learn(&self) -> Result<()> {
        let saved = Config::load(&self.home)?;
        let mut now = self.config.write().unwrap();
        (now.providers, now.web) = (saved.providers, saved.web);
        // An old list may belong to another key or address.
        self.others.lock().unwrap().clear();
        Ok(())
    }

    pub fn provider(&self, id: &str) -> Result<Provider> {
        if id == "tensorfactory" {
            return Ok(self.tensorfactory());
        }
        if id == "chatgpt" {
            let a = account::ready(&self.home).map_err(|e| e.message)?;
            return Ok(Provider {
                id: id.into(),
                wire: Wire::Responses,
                base_url: touchdown_models::chatgpt::API.into(),
                key: Some(Secret::new(a.access)),
            });
        }
        let config = self.config.read().unwrap();
        let conf = config
            .providers
            .get(id)
            .cloned()
            .or_else(|| builtin(id))
            .ok_or_else(|| format!("`{id}` is not connected. Run `touchdown login {id}`."))?;
        let wire = if conf.format == "anthropic" { Wire::Anthropic } else { Wire::OpenAi };
        let key = self.home.key(id, conf.key_env.as_deref());
        let local = ["http://localhost", "http://127.0.0.1", "http://[::1]"]
            .iter()
            .any(|p| conf.base_url.starts_with(p));
        if key.is_some() && !local && !conf.base_url.starts_with("https://") {
            return Err(format!("`{id}` must use https, or your key could be read by others"));
        }
        if key.is_none() && !local {
            return Err(format!("no API key for `{id}`. Run `touchdown login {id}`."));
        }
        Ok(Provider { id: id.into(), wire, base_url: conf.base_url, key })
    }

    /// Other providers that are ready to use.
    /// Whether any model can be asked: TensorFactory picks one by itself, for the others the user chose one.
    pub fn has_model(&self) -> bool {
        crate::connect::is_other(&self.config.read().unwrap().model) || self.tensorfactory().key.is_some()
    }

    pub fn connected(&self) -> Vec<String> {
        let mut ids: Vec<String> = self.config.read().unwrap().providers.keys().cloned().collect();
        ids.extend(
            ["openai", "anthropic", "google", "openrouter", "deepseek", "groq", "mistral", "xai"]
                .iter()
                .filter(|b| self.home.key(b, None).is_some())
                .map(|s| s.to_string()),
        );
        if account::load(&self.home).signed_in() {
            ids.push("chatgpt".into());
        }
        ids.sort();
        ids.dedup();
        ids
    }

    pub fn other_catalog(&self, id: &str) -> Result<Catalog> {
        if let Some((_, c)) = self.others.lock().unwrap().iter().find(|(i, _)| i == id) {
            return Ok(c.clone());
        }
        let c = Catalog::fetch(&self.provider(id)?).map_err(|e| e.to_string())?;
        self.others.lock().unwrap().push((id.into(), c.clone()));
        Ok(c)
    }

    /// Turns a choice (`auto`, `fast`, a model id, `openai:<model>`) into something to call.
    pub fn target(&self, choice: &str, auto: Level) -> Result<Target> {
        let presets = self.config.read().unwrap().presets.clone();
        let level = match choice {
            "auto" => Some(auto),
            "fast" => Some(Level::Fast),
            "balanced" => Some(Level::Balanced),
            "best" => Some(Level::Best),
            _ => None,
        };
        let wanted = match level {
            Some(Level::Fast) => presets.fast,
            Some(Level::Balanced) => presets.balanced,
            Some(Level::Best) => presets.best,
            None => choice.to_string(),
        };
        if let Some((id, model)) = wanted.split_once(':').filter(|(id, _)| !id.contains('/')) {
            return self.other_target(id, model);
        }
        let provider = self.tensorfactory();
        if provider.key.is_none() {
            // Someone who only brought their own provider should not need a second account.
            return Err(
                "TensorFactory has no key yet. Run `touchdown login`, or choose a model of another provider."
                    .into(),
            );
        }
        let catalog = self.catalog().map_err(|e| e.to_string())?;
        let usable = |m: &&ModelInfo| m.kind == Kind::Language && m.available && m.tools;
        let info = match level {
            None => {
                let m = catalog.find(&wanted)?;
                if m.kind != Kind::Language {
                    return Err(format!(
                        "{} makes {}, it cannot write code",
                        m.id,
                        m.kind.title().to_lowercase()
                    ));
                }
                if !m.available {
                    return Err(format!("{} is not available right now", m.id));
                }
                if !m.tools {
                    return Err(format!("{} cannot use tools, so it cannot work on code", m.id));
                }
                m.clone()
            }
            // If a preset disappears from the list, take the closest price that still works.
            Some(l) => catalog
                .get(&wanted)
                .filter(usable)
                .cloned()
                .or_else(|| {
                    let price = match l {
                        Level::Fast => 0.4,
                        Level::Balanced => 0.9,
                        Level::Best => 2.0,
                    };
                    catalog
                        .models
                        .iter()
                        .filter(usable)
                        .filter(|m| m.context.unwrap_or(0) >= 64_000 && m.token_price.is_some())
                        .min_by(|a, b| {
                            let far = |m: &ModelInfo| (m.token_price.unwrap().1 - price).abs();
                            far(a).total_cmp(&far(b))
                        })
                        .cloned()
                })
                .ok_or("no coding model is available right now")?,
        };
        Ok(Target { provider, info })
    }

    fn other_target(&self, id: &str, model: &str) -> Result<Target> {
        let provider = self.provider(id)?;
        let conf = self.config.read().unwrap().providers.get(id).cloned().unwrap_or_default();
        let listed = self.other_catalog(id).ok().and_then(|c| c.get(model).cloned());
        let context = conf.context.or(listed.as_ref().and_then(|m| m.context));
        let info = ModelInfo {
            id: model.into(),
            kind: Kind::Language,
            available: true,
            tools: true,
            sees_images: listed.as_ref().is_none_or(|m| m.sees_images),
            context: context.or((id == "anthropic").then_some(200_000)),
            // A plan is paid by the month, so one more request costs nothing.
            token_price: if id == "chatgpt" {
                Some((0.0, 0.0))
            } else {
                conf.input_price.zip(conf.output_price)
            },
            price_text: String::new(),
            raw: Default::default(),
        };
        Ok(Target { provider, info })
    }

    /// The service for web searches, if one is set up: name, address and key.
    pub fn search_service(&self) -> Option<(String, String, Option<Secret>)> {
        let web = self.config.read().unwrap().web.clone();
        let key = |s: &str| self.home.key(s, None);
        let name = match web.search.as_str() {
            "off" => return None,
            "" if !web.url.is_empty() => "searxng".into(),
            "" => ["brave", "tavily", "exa"].into_iter().find(|s| key(s).is_some())?.to_string(),
            s => s.to_string(),
        };
        let found = key(&name);
        (name == "searxng" || found.is_some()).then_some((name, web.url, found))
    }

    /// The model for one kind of media: the user's choice, or the first that works.
    pub fn media_model(&self, kind: Kind, choice: Option<&str>, from_image: bool) -> Result<ModelInfo> {
        let p = self.config.read().unwrap().presets.clone();
        let catalog = self.catalog().map_err(|e| e.to_string())?;
        if let Some(c) = choice {
            let m = catalog.find(c)?;
            return if m.kind == kind {
                Ok(m.clone())
            } else {
                Err(format!("{} is for {}", m.id, m.kind.title().to_lowercase()))
            };
        }
        let preset = match (kind, from_image) {
            (Kind::Image, false) => p.image,
            (Kind::Image, true) => p.image_edit,
            (Kind::Video, false) => p.video,
            (Kind::Video, true) => p.video_from_image,
            (Kind::Tts, _) => p.speech,
            (Kind::Music, _) => p.music,
            (Kind::Speech, _) => p.transcribe,
            _ => String::new(),
        };
        catalog
            .get(&preset)
            .filter(|m| m.available)
            .or_else(|| catalog.of(kind).find(|m| m.available && !from_image))
            .cloned()
            .ok_or_else(|| format!("no model for {} is available right now", kind.title().to_lowercase()))
    }

    pub fn complete(
        &self,
        t: &Target,
        req: &Request,
        cancel: &Cancel,
        on: &mut dyn FnMut(Delta),
    ) -> Result<Reply, Error> {
        let reply = t.provider.complete(req, cancel, on)?;
        self.charge(t.info.cost(&reply.usage));
        Ok(reply)
    }

    pub fn charge(&self, dollars: f64) {
        *self.spent.lock().unwrap() += dollars;
    }

    pub fn spent(&self) -> f64 {
        *self.spent.lock().unwrap()
    }
}

pub fn builtin(id: &str) -> Option<ProviderConfig> {
    let (url, format) = match id {
        "openai" => ("https://api.openai.com/v1", ""),
        "anthropic" => ("https://api.anthropic.com/v1", "anthropic"),
        "google" => ("https://generativelanguage.googleapis.com/v1beta/openai", ""),
        "openrouter" => ("https://openrouter.ai/api/v1", ""),
        "deepseek" => ("https://api.deepseek.com/v1", ""),
        "groq" => ("https://api.groq.com/openai/v1", ""),
        "mistral" => ("https://api.mistral.ai/v1", ""),
        "xai" => ("https://api.x.ai/v1", ""),
        "ollama" => ("http://localhost:11434/v1", ""),
        "lmstudio" => ("http://localhost:1234/v1", ""),
        _ => return None,
    };
    Some(ProviderConfig { base_url: url.into(), format: format.into(), ..Default::default() })
}
