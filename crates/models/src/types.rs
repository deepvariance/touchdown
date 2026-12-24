use serde::{Deserialize, Serialize};
use serde_json::Value;
use std::time::Duration;

/// An API key. It cannot be printed by accident.
#[derive(Clone, PartialEq, Eq)]
pub struct Secret(String);

impl Secret {
    pub fn new(s: impl Into<String>) -> Self {
        Secret(s.into().trim().to_string())
    }
    pub fn expose(&self) -> &str {
        &self.0
    }
}

impl std::fmt::Debug for Secret {
    fn fmt(&self, f: &mut std::fmt::Formatter) -> std::fmt::Result {
        f.write_str("Secret(***)")
    }
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Image {
    pub mime: String,
    pub base64: String,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct ToolCall {
    pub id: String,
    pub name: String,
    /// JSON text exactly as the model wrote it.
    pub arguments: String,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(tag = "role", rename_all = "lowercase")]
pub enum Message {
    User {
        text: String,
        #[serde(default, skip_serializing_if = "Vec::is_empty")]
        images: Vec<Image>,
    },
    Assistant {
        text: String,
        #[serde(default, skip_serializing_if = "String::is_empty")]
        reasoning: String,
        /// Signed thinking blocks, sent back unchanged to providers that need them.
        #[serde(default, skip_serializing_if = "Vec::is_empty")]
        thinking: Vec<Value>,
        #[serde(default, skip_serializing_if = "Vec::is_empty")]
        calls: Vec<ToolCall>,
    },
    Tool {
        id: String,
        name: String,
        text: String,
    },
}

impl Message {
    pub fn user(text: impl Into<String>) -> Self {
        Message::User { text: text.into(), images: vec![] }
    }

    /// Rough size in tokens, for deciding when to shorten a conversation.
    pub fn tokens(&self) -> usize {
        let chars = match self {
            Message::User { text, images } => text.len() + images.len() * 4000,
            Message::Assistant { text, reasoning, calls, thinking } => {
                text.len()
                    + reasoning.len()
                    + thinking.iter().map(|t| t.to_string().len()).sum::<usize>()
                    + calls.iter().map(|c| c.arguments.len() + c.name.len() + 20).sum::<usize>()
            }
            Message::Tool { text, .. } => text.len(),
        };
        chars / 4 + 8
    }
}

#[derive(Clone, Debug, PartialEq)]
pub struct ToolSpec {
    pub name: String,
    pub description: String,
    pub schema: Value,
}

#[derive(Clone, Copy, Default)]
pub struct Request<'a> {
    pub model: &'a str,
    pub system: &'a str,
    pub messages: &'a [Message],
    pub tools: &'a [ToolSpec],
    pub max_tokens: u32,
    /// How many seconds a busy server or a lost connection may cost before the request fails.
    /// 0 means the usual half minute.
    pub patience: u64,
    /// How long the model may think. `None` leaves it to the provider.
    pub effort: Option<Effort>,
    /// The same for every request of one conversation, so that a provider finds what it kept from the
    /// last one. Random, and says nothing about the user.
    pub thread: &'a str,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Effort {
    Low,
    Medium,
    High,
}

impl Effort {
    pub fn name(self) -> &'static str {
        match self {
            Effort::Low => "low",
            Effort::Medium => "medium",
            Effort::High => "high",
        }
    }
}

#[derive(Clone, Debug, PartialEq)]
pub enum Delta {
    Text(String),
    Reasoning(String),
    /// The model began writing a tool call.
    Tool(String),
    /// The attempt failed and is about to be repeated; forget its partial output.
    Retry {
        reason: String,
        wait_s: u64,
    },
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Serialize, Deserialize)]
pub struct Usage {
    /// All prompt tokens, including cached ones.
    pub input: u64,
    pub cached: u64,
    pub cache_write: u64,
    pub output: u64,
}

impl std::ops::AddAssign for Usage {
    fn add_assign(&mut self, o: Self) {
        self.input += o.input;
        self.cached += o.cached;
        self.cache_write += o.cache_write;
        self.output += o.output;
    }
}

#[derive(Clone, Debug)]
pub struct Reply {
    pub message: Message,
    pub usage: Usage,
    /// The answer hit the length limit.
    pub cut_off: bool,
    pub first_token: Duration,
    pub elapsed: Duration,
}

impl Reply {
    pub fn text(&self) -> &str {
        match &self.message {
            Message::Assistant { text, .. } => text,
            _ => "",
        }
    }
    pub fn calls(&self) -> &[ToolCall] {
        match &self.message {
            Message::Assistant { calls, .. } => calls,
            _ => &[],
        }
    }
}
