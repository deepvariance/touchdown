//! OpenAI chat format: used by TensorFactory, OpenAI and most local servers.

use crate::*;
use serde_json::{Value, json};

pub(crate) fn body(p: &Provider, r: &Request) -> Value {
    let mut messages = vec![json!({"role": "system", "content": r.system})];
    messages.extend(r.messages.iter().map(|m| match m {
        Message::User { text, images } if images.is_empty() => json!({"role": "user", "content": text}),
        Message::User { text, images } => {
            let mut parts = vec![json!({"type": "text", "text": text})];
            parts.extend(images.iter().map(|i| {
                json!({"type": "image_url", "image_url": {"url": format!("data:{};base64,{}", i.mime, i.base64)}})
            }));
            json!({"role": "user", "content": parts})
        }
        Message::Assistant { text, reasoning, calls, .. } => {
            let mut v = json!({"role": "assistant", "content": text});
            if !calls.is_empty() {
                v["tool_calls"] = calls
                    .iter()
                    .map(|c| {
                        json!({"id": c.id, "type": "function",
                               "function": {"name": c.name, "arguments": valid_args(&c.arguments)}})
                    })
                    .collect();
            }
            // Some thinking models lose their place between tool calls without this. DeepSeek even
            // refuses the request.
            if !reasoning.is_empty() && (p.is_tensorfactory() && !calls.is_empty() || p.id == "deepseek") {
                v["reasoning_content"] = json!(reasoning);
            }
            v
        }
        Message::Tool { id, text, .. } => json!({"role": "tool", "tool_call_id": id, "content": text}),
    }));
    let limit = if p.id == "openai" { "max_completion_tokens" } else { "max_tokens" };
    let mut b = json!({
        "model": r.model, "messages": messages, "stream": true,
        "stream_options": {"include_usage": true}, limit: r.max_tokens,
    });
    if !r.tools.is_empty() {
        b["tools"] = r
            .tools
            .iter()
            .map(|t| {
                json!({"type": "function", "function":
                    {"name": t.name, "description": t.description, "parameters": t.schema}})
            })
            .collect();
    }
    // Only for services that document these fields; others may refuse what they do not know.
    match p.id.as_str() {
        "openai" if !r.thread.is_empty() => b["prompt_cache_key"] = r.thread.into(),
        "openrouter" => {
            // Keeps a conversation on the server that has it cached.
            if !r.thread.is_empty() {
                b["session_id"] = r.thread.into();
            }
            if r.model.starts_with("anthropic/") {
                b["cache_control"] = json!({"type": "ephemeral"});
            }
        }
        _ => {}
    }
    if let Some(e) = r.effort {
        match p.id.as_str() {
            "openrouter" => b["reasoning"] = json!({"effort": e.name()}),
            _ => b["reasoning_effort"] = e.name().into(),
        }
    }
    b
}

/// Broken JSON from a model would make every later request fail, so it is replaced with `{}`.
pub(crate) fn valid_args(s: &str) -> &str {
    match serde_json::from_str::<Value>(s) {
        Ok(Value::Object(_)) => s,
        _ => "{}",
    }
}

#[derive(Default)]
pub(crate) struct Stream {
    text: String,
    reasoning: String,
    calls: Vec<ToolCall>,
    usage: Usage,
    cut_off: bool,
    finished: bool,
    done: bool,
}

impl Parser for Stream {
    fn event(&mut self, data: &str, on: &mut dyn FnMut(Delta)) -> Result<(), Error> {
        if data == "[DONE]" {
            self.done = true;
            return Ok(());
        }
        let Ok(v) = serde_json::from_str::<Value>(data) else { return Ok(()) };
        if v.get("error").is_some_and(|e| !e.is_null()) {
            return Err(Error::from_response(200, data));
        }
        if let Some(u) = v.get("usage").filter(|u| u.is_object()) {
            let cached = u["prompt_tokens_details"]["cached_tokens"]
                .as_u64()
                .or(u["prompt_cache_hit_tokens"].as_u64())
                .unwrap_or(0);
            self.usage = Usage {
                input: u["prompt_tokens"].as_u64().unwrap_or(0),
                cached,
                cache_write: u["prompt_tokens_details"]["cache_write_tokens"].as_u64().unwrap_or(0),
                output: u["completion_tokens"].as_u64().unwrap_or(0),
            };
        }
        let choice = &v["choices"][0];
        if let Some(reason) = choice["finish_reason"].as_str() {
            self.finished = true;
            self.cut_off = reason == "length";
        }
        let d = &choice["delta"];
        if let Some(t) = d["reasoning_content"].as_str().or(d["reasoning"].as_str()).filter(|t| !t.is_empty())
        {
            self.reasoning += t;
            on(Delta::Reasoning(t.into()));
        }
        if let Some(t) = d["content"].as_str().filter(|t| !t.is_empty()) {
            self.text += t;
            on(Delta::Text(t.into()));
        }
        for (n, c) in d["tool_calls"].as_array().into_iter().flatten().enumerate() {
            let i = c["index"].as_u64().map_or(n, |i| i as usize).min(255);
            while self.calls.len() <= i {
                self.calls.push(ToolCall {
                    id: String::new(),
                    name: String::new(),
                    arguments: String::new(),
                });
            }
            let call = &mut self.calls[i];
            if let Some(id) = c["id"].as_str().filter(|s| !s.is_empty()) {
                call.id = id.into();
            }
            if let Some(name) = c["function"]["name"].as_str().filter(|s| !s.is_empty() && call.name != *s) {
                call.name += name;
                on(Delta::Tool(call.name.clone()));
            }
            match &c["function"]["arguments"] {
                Value::String(a) => call.arguments += a,
                Value::Object(o) => call.arguments = Value::Object(o.clone()).to_string(),
                _ => {}
            }
        }
        Ok(())
    }

    fn done(&self) -> bool {
        self.done
    }

    fn finish(mut self: Box<Self>) -> Result<Reply, Error> {
        if !self.finished && !self.done {
            return Err(Error::new(ErrorKind::Network, "the answer was interrupted"));
        }
        self.calls.retain(|c| !c.name.is_empty());
        for (i, c) in self.calls.iter_mut().enumerate() {
            if c.id.is_empty() {
                c.id = format!("call_{i}");
            }
            if c.arguments.trim().is_empty() {
                c.arguments = "{}".into();
            }
        }
        Ok(Reply {
            message: Message::Assistant {
                text: self.text,
                reasoning: self.reasoning,
                thinking: vec![],
                calls: self.calls,
            },
            usage: self.usage,
            cut_off: self.cut_off,
            first_token: Default::default(),
            elapsed: Default::default(),
        })
    }
}
