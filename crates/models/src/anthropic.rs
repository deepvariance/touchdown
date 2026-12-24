//! Anthropic messages format, with cache markers.

use crate::*;
use serde_json::{Value, json};

pub(crate) fn body(r: &Request) -> Value {
    let mut messages: Vec<Value> = Vec::new();
    let mut push = |role: &str, mut blocks: Vec<Value>| match messages.last_mut() {
        // Tool results and a following user message must share one turn.
        Some(last) if last["role"] == role => last["content"].as_array_mut().unwrap().append(&mut blocks),
        _ => messages.push(json!({"role": role, "content": blocks})),
    };
    for m in r.messages {
        match m {
            Message::User { text, images } => {
                let mut blocks: Vec<Value> = images
                    .iter()
                    .map(|i| {
                        json!({"type": "image", "source":
                            {"type": "base64", "media_type": i.mime, "data": i.base64}})
                    })
                    .collect();
                blocks.push(json!({"type": "text", "text": text}));
                push("user", blocks);
            }
            Message::Assistant { text, thinking, calls, .. } => {
                // After a change of model the history can hold another provider's kind of thinking.
                let ours = |t: &&Value| t["type"].as_str().is_some_and(|t| t.ends_with("thinking"));
                let mut blocks: Vec<Value> = thinking.iter().filter(ours).cloned().collect();
                if !text.trim().is_empty() {
                    blocks.push(json!({"type": "text", "text": text}));
                }
                blocks.extend(calls.iter().map(|c| {
                    let input: Value = serde_json::from_str(openai::valid_args(&c.arguments)).unwrap();
                    json!({"type": "tool_use", "id": c.id, "name": c.name, "input": input})
                }));
                // An answer that broke off while thinking. The service refuses one that ends in a thought.
                if blocks.last().is_none_or(|b| ours(&b)) {
                    blocks.push(json!({"type": "text", "text": "(no answer)"}));
                }
                push("assistant", blocks);
            }
            Message::Tool { id, text, .. } => {
                push("user", vec![json!({"type": "tool_result", "tool_use_id": id, "content": text})])
            }
        }
    }
    let mark = json!({"type": "ephemeral"});
    // The newest mark saves this request for the next one. The one before it is where the last request
    // was saved: the service looks back only 20 blocks, and one step with many calls is longer.
    for m in messages.iter_mut().rev().filter(|m| m["role"] == "user").take(2) {
        if let Some(block) = m["content"].as_array_mut().and_then(|c| c.last_mut()) {
            block["cache_control"] = mark.clone();
        }
    }
    let mut b = json!({
        "model": r.model, "max_tokens": r.max_tokens, "stream": true,
        "system": [{"type": "text", "text": r.system, "cache_control": mark}],
        "messages": messages,
    });
    if !r.tools.is_empty() {
        b["tools"] = r
            .tools
            .iter()
            .map(|t| json!({"name": t.name, "description": t.description, "input_schema": t.schema}))
            .collect();
    }
    if let Some(e) = r.effort {
        b["output_config"] = json!({"effort": e.name()});
    }
    b
}

#[derive(Default)]
pub(crate) struct Stream {
    /// Blocks as they arrive, with the raw JSON text of tool input beside each.
    blocks: Vec<(Value, String)>,
    usage: Usage,
    stop: Option<String>,
    done: bool,
}

fn append(block: &mut Value, field: &str, more: &str) {
    block[field] = json!(format!("{}{more}", block[field].as_str().unwrap_or("")));
}

impl Parser for Stream {
    fn event(&mut self, data: &str, on: &mut dyn FnMut(Delta)) -> Result<(), Error> {
        let Ok(v) = serde_json::from_str::<Value>(data) else { return Ok(()) };
        let index = v["index"].as_u64().unwrap_or(0) as usize;
        match v["type"].as_str().unwrap_or("") {
            "error" => return Err(Error::in_stream(data)),
            "message_start" => {
                let u = &v["message"]["usage"];
                let n = |k: &str| u[k].as_u64().unwrap_or(0);
                self.usage.cached = n("cache_read_input_tokens");
                self.usage.cache_write = n("cache_creation_input_tokens");
                self.usage.input = n("input_tokens") + self.usage.cached + self.usage.cache_write;
            }
            "content_block_start" => {
                let block = v["content_block"].clone();
                if block["type"] == "tool_use" {
                    on(Delta::Tool(block["name"].as_str().unwrap_or("").into()));
                }
                self.blocks.push((block, String::new()));
            }
            "content_block_delta" => {
                let Some((block, input)) = self.blocks.get_mut(index) else { return Ok(()) };
                let d = &v["delta"];
                let s = |k: &str| d[k].as_str().unwrap_or("").to_string();
                match d["type"].as_str().unwrap_or("") {
                    "text_delta" => {
                        append(block, "text", &s("text"));
                        on(Delta::Text(s("text")));
                    }
                    "thinking_delta" => {
                        append(block, "thinking", &s("thinking"));
                        on(Delta::Reasoning(s("thinking")));
                    }
                    "signature_delta" => append(block, "signature", &s("signature")),
                    "input_json_delta" => *input += &s("partial_json"),
                    _ => {}
                }
            }
            "message_delta" => {
                if let Some(r) = v["delta"]["stop_reason"].as_str() {
                    self.stop = Some(r.into());
                }
                let u = &v["usage"];
                self.usage.output = u["output_tokens"].as_u64().unwrap_or(self.usage.output);
                // Some servers only know the prompt size at the end.
                if self.usage.input == 0 {
                    self.usage.input = u["input_tokens"].as_u64().unwrap_or(0);
                }
            }
            "message_stop" => self.done = true,
            _ => {}
        }
        Ok(())
    }

    fn done(&self) -> bool {
        self.done
    }

    fn finish(self: Box<Self>) -> Result<Reply, Error> {
        if self.stop.is_none() && !self.done {
            return Err(Error::new(ErrorKind::Network, "the answer was interrupted"));
        }
        if self.stop.as_deref() == Some("refusal") {
            return Err(Error::new(ErrorKind::Refused, "the model declined this request"));
        }
        if self.stop.as_deref() == Some("model_context_window_exceeded") {
            return Err(Error::new(ErrorKind::TooLong, "the conversation is too long for this model"));
        }
        let (mut text, mut thinking, mut calls) = (String::new(), vec![], vec![]);
        for (block, input) in self.blocks {
            match block["type"].as_str().unwrap_or("") {
                "text" => text += block["text"].as_str().unwrap_or(""),
                "thinking" | "redacted_thinking" => thinking.push(block),
                "tool_use" => calls.push(ToolCall {
                    id: block["id"].as_str().unwrap_or("").into(),
                    name: block["name"].as_str().unwrap_or("").into(),
                    arguments: if input.trim().is_empty() { block["input"].to_string() } else { input },
                }),
                _ => {}
            }
        }
        Ok(Reply {
            message: Message::Assistant { text, reasoning: String::new(), thinking, calls },
            usage: self.usage,
            cut_off: self.stop.as_deref() == Some("max_tokens"),
            first_token: Default::default(),
            elapsed: Default::default(),
        })
    }
}
