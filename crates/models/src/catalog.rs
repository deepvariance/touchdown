//! The live model list and its prices.

use crate::http::Body;
use crate::{Error, Provider, Usage, Wire};
use serde::{Deserialize, Serialize};
use serde_json::Value;

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Kind {
    Language,
    Image,
    Video,
    /// Speech to text.
    Speech,
    /// Text to speech.
    Tts,
    Music,
    Embedding,
    Decision,
    Other,
}

impl Kind {
    pub const ALL: [Kind; 8] = [
        Kind::Language,
        Kind::Image,
        Kind::Video,
        Kind::Speech,
        Kind::Tts,
        Kind::Music,
        Kind::Embedding,
        Kind::Decision,
    ];

    pub fn parse(s: &str) -> Kind {
        match s {
            "language" | "chat" => Kind::Language,
            "image" => Kind::Image,
            "video" => Kind::Video,
            "speech" => Kind::Speech,
            "tts" => Kind::Tts,
            "music" => Kind::Music,
            "embedding" => Kind::Embedding,
            "decision" => Kind::Decision,
            _ => Kind::Other,
        }
    }

    pub fn title(self) -> &'static str {
        match self {
            Kind::Language => "Coding and chat",
            Kind::Image => "Images",
            Kind::Video => "Video",
            Kind::Speech => "Speech to text",
            Kind::Tts => "Text to speech",
            Kind::Music => "Music",
            Kind::Embedding => "Embeddings",
            Kind::Decision => "Decisions",
            Kind::Other => "Other",
        }
    }
}

#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct ModelInfo {
    pub id: String,
    pub kind: Kind,
    pub available: bool,
    pub tools: bool,
    pub sees_images: bool,
    pub context: Option<u64>,
    /// Dollars per million tokens: input, output.
    pub token_price: Option<(f64, f64)>,
    /// A short price for people, such as `$0.003 per image`.
    pub price_text: String,
    /// The provider's own entry, for sizes, voices and lengths.
    pub raw: Value,
}

impl ModelInfo {
    /// Cost in dollars. Cached tokens are counted at full price unless the list gives a lower one.
    pub fn cost(&self, u: &Usage) -> f64 {
        let Some((input, output)) = self.token_price else { return 0.0 };
        let cached = self.raw["price_per_million_tokens_usd"]["cached_input"].as_f64().unwrap_or(input);
        let fresh = u.input.saturating_sub(u.cached) as f64;
        (fresh * input + u.cached as f64 * cached + u.output as f64 * output) / 1e6
    }
}

#[derive(Clone, Debug, Default, Serialize, Deserialize)]
pub struct Catalog {
    pub models: Vec<ModelInfo>,
}

impl Catalog {
    pub fn fetch(p: &Provider) -> Result<Catalog, Error> {
        let v = p.json(
            "GET",
            if p.wire == Wire::Anthropic { "models?limit=1000" } else { "models" },
            Body::None,
        )?;
        Ok(Self::parse(&v))
    }

    pub fn parse(v: &Value) -> Catalog {
        // A ChatGPT plan lists its models in its own way.
        if let Some(list) = v["models"].as_array().filter(|_| v["data"].is_null()) {
            let models = list.iter().filter(|m| m["visibility"] == "list").filter_map(|m| {
                Some(ModelInfo {
                    id: m["slug"].as_str()?.into(),
                    kind: Kind::Language,
                    available: true,
                    tools: true,
                    sees_images: m["input_modalities"]
                        .as_array()
                        .is_none_or(|i| i.iter().any(|x| x == "image")),
                    context: m["context_window"].as_u64(),
                    token_price: None,
                    price_text: "ChatGPT plan".into(),
                    raw: m.clone(),
                })
            });
            return Catalog { models: models.collect() };
        }
        let data = v["data"].as_array();
        let list = v["items"].as_array().or(data);
        let models = list
            .into_iter()
            .flatten()
            .filter_map(|m| {
                let id = m["id"].as_str()?.to_string();
                // `items` has kinds and prices, `data` has abilities.
                let extra = data.and_then(|d| d.iter().find(|x| x["id"] == id.as_str())).unwrap_or(m);
                let caps = &extra["capabilities"];
                let kind = m["kind"].as_str().map_or(Kind::Language, Kind::parse);
                let price = &m["price_per_million_tokens_usd"];
                Some(ModelInfo {
                    kind,
                    available: m["status"].as_str().is_none_or(|s| s == "available"),
                    tools: caps["tools"].as_bool().unwrap_or(kind == Kind::Language),
                    sees_images: caps["inputs"].as_array().is_none_or(|i| i.iter().any(|x| x == "image")),
                    context: m["context_length"].as_u64().or(m["max_input_tokens"].as_u64()),
                    token_price: price["input"].as_f64().zip(price["output"].as_f64()),
                    price_text: price_text(m),
                    raw: m.clone(),
                    id,
                })
            })
            .collect();
        Catalog { models }
    }

    pub fn get(&self, id: &str) -> Option<&ModelInfo> {
        self.models.iter().find(|m| m.id == id)
    }

    /// Finds a model by exact id, then by an unambiguous part of one.
    pub fn find(&self, name: &str) -> Result<&ModelInfo, String> {
        if let Some(m) = self.get(name) {
            return Ok(m);
        }
        let name = name.to_lowercase();
        let hits: Vec<_> = self.models.iter().filter(|m| m.id.to_lowercase().contains(&name)).collect();
        match hits.as_slice() {
            [one] => Ok(one),
            [] => Err(format!("no model matches `{name}`. Run `touchdown models`.")),
            many => {
                let names: Vec<_> = many.iter().take(6).map(|m| m.id.as_str()).collect();
                Err(format!("`{name}` matches several models: {}", names.join(", ")))
            }
        }
    }

    pub fn of(&self, kind: Kind) -> impl Iterator<Item = &ModelInfo> {
        self.models.iter().filter(move |m| m.kind == kind)
    }
}

pub fn dollars(n: f64) -> String {
    if n == 0.0 {
        return "$0".into();
    }
    let digits = if n >= 0.1 {
        2
    } else if n >= 0.001 {
        4
    } else {
        6
    };
    let s = format!("{n:.digits$}");
    let s = s.trim_end_matches('0').trim_end_matches('.');
    match s.split_once('.') {
        Some((_, d)) if d.len() == 1 => format!("${s}0"),
        _ => format!("${s}"),
    }
}

fn price_text(m: &Value) -> String {
    let t = &m["price_per_million_tokens_usd"];
    if let Some((i, o)) = t["input"].as_f64().zip(t["output"].as_f64()) {
        return match o {
            0.0 => format!("{} per 1M tokens", dollars(i)),
            _ => format!("{} in, {} out per 1M tokens", dollars(i), dollars(o)),
        };
    }
    for (key, unit) in [
        ("price_per_image_usd", "per image"),
        ("price_per_clip_usd", "per clip"),
        ("price_per_minute_usd", "per minute"),
        ("price_per_thousand_characters_usd", "per 1,000 characters"),
        ("price_per_second_usd", "per second"),
    ] {
        if let Some(n) = m[key].as_f64() {
            return match m["minimum_price_usd"].as_f64() {
                Some(min) => format!("{} {unit}, at least {}", dollars(n), dollars(min)),
                None => format!("{} {unit}", dollars(n)),
            };
        }
    }
    let lowest =
        |key: &str| m[key].as_object()?.values().filter_map(Value::as_f64).min_by(|a, b| a.total_cmp(b));
    if let Some(n) = lowest("price_by_size_usd") {
        return format!("from {} per image", dollars(n));
    }
    if let Some(n) = lowest("price_per_second_by_size_usd") {
        return format!("from {} per second", dollars(n));
    }
    String::new()
}
