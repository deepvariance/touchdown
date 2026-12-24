//! OpenAI's Responses format, as a ChatGPT plan accepts it: no stored answers, tools as an input item.

use crate::openai::valid_args;
use crate::*;
use serde_json::{Value, json};

pub(crate) fn body(r: &Request) -> Value {
    let mut input = vec![];
    if !r.tools.is_empty() {
        let tools: Vec<Value> = r
            .tools
            .iter()
            .map(|t| {
                json!({"type": "function", "name": t.name, "description": t.description,
                       "parameters": t.schema, "strict": false})
            })
            .collect();
        input.push(json!({"type": "additional_tools", "role": "developer", "tools": tools}));
    }
    for m in r.messages {
        match m {
            Message::User { text, images } => {
                let mut parts = vec![json!({"type": "input_text", "text": text})];
                parts.extend(images.iter().map(|i| {
                    json!({"type": "input_image", "image_url": format!("data:{};base64,{}", i.mime, i.base64)})
                }));
                input.push(json!({"type": "message", "role": "user", "content": parts}));
            }
            Message::Assistant { text, thinking, calls, .. } => {
                input.extend(thinking.iter().filter(|t| t["type"] == "reasoning").cloned());
                if !text.is_empty() {
                    input.push(json!({"type": "message", "role": "assistant",
                                      "content": [{"type": "output_text", "text": text}]}));
                }
                input.extend(calls.iter().map(|c| {
                    json!({"type": "function_call", "call_id": c.id, "name": c.name,
                           "arguments": valid_args(&c.arguments)})
                }));
            }
            Message::Tool { id, text, .. } => {
                input.push(json!({"type": "function_call_output", "call_id": id, "output": text}))
            }
        }
    }
    let mut b = json!({"model": r.model, "instructions": r.system, "input": input, "stream": true,
           "store": false, "include": ["reasoning.encrypted_content"]});
    if let Some(e) = r.effort {
        b["reasoning"] = json!({"effort": e.name()});
    }
    b
}

#[derive(Default)]
pub(crate) struct Stream {
    text: String,
    reasoning: String,
    thinking: Vec<Value>,
    calls: Vec<ToolCall>,
    usage: Usage,
    cut_off: bool,
    done: bool,
}

impl Parser for Stream {
    fn event(&mut self, data: &str, on: &mut dyn FnMut(Delta)) -> Result<(), Error> {
        let Ok(v) = serde_json::from_str::<Value>(data) else { return Ok(()) };
        let part = || v["delta"].as_str().unwrap_or("").to_string();
        match v["type"].as_str().unwrap_or("") {
            "response.output_text.delta" => {
                self.text += &part();
                on(Delta::Text(part()));
            }
            "response.reasoning_summary_text.delta" | "response.reasoning_text.delta" => {
                self.reasoning += &part();
                on(Delta::Reasoning(part()));
            }
            "response.output_item.added" => match v["item"]["type"].as_str() {
                Some("function_call") => {
                    on(Delta::Tool(v["item"]["name"].as_str().unwrap_or("").into()));
                }
                Some("reasoning") => on(Delta::Reasoning(String::new())),
                _ => {}
            },
            "response.output_item.done" => {
                let i = &v["item"];
                let s = |k: &str| i[k].as_str().unwrap_or("").to_string();
                match i["type"].as_str() {
                    Some("function_call") => self.calls.push(ToolCall {
                        id: s("call_id"),
                        name: s("name"),
                        arguments: Some(s("arguments")).filter(|a| !a.is_empty()).unwrap_or("{}".into()),
                    }),
                    // Only the encrypted form can be sent back when nothing is stored.
                    Some("reasoning") if i["encrypted_content"].is_string() => {
                        let mut i = i.clone();
                        i.as_object_mut().map(|o| (o.remove("id"), o.remove("status")));
                        self.thinking.push(i);
                    }
                    _ => {}
                }
            }
            end @ ("response.completed" | "response.incomplete") => {
                let u = &v["response"]["usage"];
                self.usage = Usage {
                    input: u["input_tokens"].as_u64().unwrap_or(0),
                    cached: u["input_tokens_details"]["cached_tokens"].as_u64().unwrap_or(0),
                    cache_write: u["input_tokens_details"]["cache_write_tokens"].as_u64().unwrap_or(0),
                    output: u["output_tokens"].as_u64().unwrap_or(0),
                };
                self.cut_off = end == "response.incomplete";
                self.done = true;
            }
            "response.failed" => {
                return Err(Error::from_response(400, &json!({"error": v["response"]["error"]}).to_string()));
            }
            "error" => {
                let e = if v["error"].is_object() { v["error"].clone() } else { v.clone() };
                return Err(Error::from_response(400, &json!({"error": e}).to_string()));
            }
            _ => {}
        }
        Ok(())
    }

    fn done(&self) -> bool {
        self.done
    }

    fn finish(self: Box<Self>) -> Result<Reply, Error> {
        if !self.done {
            return Err(Error::new(ErrorKind::Network, "the answer was interrupted"));
        }
        Ok(Reply {
            message: Message::Assistant {
                text: self.text,
                reasoning: self.reasoning,
                thinking: self.thinking,
                calls: self.calls,
            },
            usage: self.usage,
            cut_off: self.cut_off,
            first_token: Default::default(),
            elapsed: Default::default(),
        })
    }
}
