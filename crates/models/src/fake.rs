//! A tiny model server for tests. It costs nothing and answers from a script.

use crate::{Provider, Secret};
use serde_json::{Value, json};
use std::collections::VecDeque;
use std::io::{BufRead, BufReader, Read, Write};
use std::net::{TcpListener, TcpStream};
use std::sync::{Arc, Mutex};

#[derive(Clone, Debug)]
pub enum Answer {
    Text(String),
    /// Tool calls as (name, arguments), after some text.
    Calls(String, Vec<(String, Value)>),
    /// Status and body.
    Raw(u16, String),
    /// The connection drops after this text.
    Dropped(String),
}

impl Answer {
    pub fn text(s: &str) -> Self {
        Answer::Text(s.into())
    }
    pub fn call(name: &str, args: Value) -> Self {
        Answer::Calls(String::new(), vec![(name.into(), args)])
    }
}

type Script = Box<dyn FnMut(&Value) -> Answer + Send>;

pub struct Fake {
    pub url: String,
    /// Every request: method and path, then body.
    pub seen: Arc<Mutex<Vec<(String, Value)>>>,
}

/// The smallest valid PNG header; enough for `sniff`.
pub const PNG: &[u8] = &[0x89, b'P', b'N', b'G', 13, 10, 26, 10, 0, 0, 0, 0];

impl Fake {
    pub fn new(answers: Vec<Answer>) -> Self {
        let mut left: VecDeque<_> = answers.into();
        Self::with(move |_| left.pop_front().unwrap_or(Answer::text("done")))
    }

    pub fn with(script: impl FnMut(&Value) -> Answer + Send + 'static) -> Self {
        let listener = TcpListener::bind("127.0.0.1:0").unwrap();
        let url = format!("http://{}/v1", listener.local_addr().unwrap());
        let seen = Arc::new(Mutex::new(vec![]));
        let script: Arc<Mutex<Script>> = Arc::new(Mutex::new(Box::new(script)));
        let (log, base) = (seen.clone(), url.clone());
        std::thread::spawn(move || {
            for conn in listener.incoming().flatten() {
                let (log, script, base) = (log.clone(), script.clone(), base.clone());
                std::thread::spawn(move || serve(conn, &log, &script, &base));
            }
        });
        Fake { url, seen }
    }

    pub fn provider(&self) -> Provider {
        Provider {
            base_url: self.url.clone(),
            ..Provider::tensorfactory(Some(Secret::new("tf_test_key_1234567890")))
        }
    }

    /// Bodies of the chat requests received so far.
    pub fn chats(&self) -> Vec<Value> {
        let seen = self.seen.lock().unwrap();
        seen.iter()
            .filter(|(p, _)| {
                p.ends_with("completions") || p.ends_with("messages") || p.ends_with("responses")
            })
            .map(|x| x.1.clone())
            .collect()
    }
}

pub fn models() -> Value {
    let chat = |id: &str, i: f64, o: f64| {
        json!({"id": id, "kind": "language", "status": "available", "context_length": 100000,
               "price_per_million_tokens_usd": {"input": i, "output": o}})
    };
    json!({
        "data": [{"id": "t/fast", "capabilities": {"tools": true, "inputs": ["text", "image"]}},
                 {"id": "t/balanced", "capabilities": {"tools": true, "inputs": ["text"]}},
                 {"id": "t/best", "capabilities": {"tools": true, "inputs": ["text"]}}],
        "items": [chat("t/fast", 0.1, 0.4), chat("t/balanced", 1.0, 2.0), chat("t/best", 5.0, 10.0),
            {"id": "pic/text-to-image", "kind": "image", "status": "available", "price_per_image_usd": 0.003,
             "aspect_ratios": ["1:1", "16:9"]},
            {"id": "clip/text-to-video", "kind": "video", "status": "available", "price_per_clip_usd": 0.15,
             "sizes": ["832x480", "480x832"], "seconds": [4, 5]},
            {"id": "ears", "kind": "speech", "status": "available", "price_per_minute_usd": 0.06}]
    })
}

fn respond(s: &mut TcpStream, status: u16, ty: &str, body: &[u8]) {
    let _ = write!(
        s,
        "HTTP/1.1 {status} X\r\ncontent-type: {ty}\r\ncontent-length: {}\r\nconnection: close\r\n\r\n",
        body.len()
    );
    let _ = s.write_all(body);
}

fn serve(mut s: TcpStream, log: &Mutex<Vec<(String, Value)>>, script: &Mutex<Script>, base: &str) {
    let mut r = BufReader::new(s.try_clone().unwrap());
    let mut first = String::new();
    if r.read_line(&mut first).unwrap_or(0) == 0 {
        return;
    }
    let mut len = 0;
    loop {
        let mut h = String::new();
        if r.read_line(&mut h).unwrap_or(0) == 0 || h == "\r\n" {
            break;
        }
        if let Some(v) = h.to_lowercase().strip_prefix("content-length:") {
            len = v.trim().parse().unwrap_or(0);
        }
    }
    let mut body = vec![0; len];
    let _ = r.read_exact(&mut body);
    let body: Value = serde_json::from_slice(&body).unwrap_or(Value::Null);
    let route = first.split(' ').take(2).collect::<Vec<_>>().join(" ");
    log.lock().unwrap().push((route.clone(), body.clone()));
    let path = route.split_once("/v1/").map_or("", |x| x.1).split('?').next().unwrap();
    let json = |s: &mut TcpStream, v: Value| respond(s, 200, "application/json", v.to_string().as_bytes());
    match path {
        "models" => json(&mut s, models()),
        "generations" => json(&mut s, json!({"id": "g1", "status": "queued"})),
        "generations/g1" => json(
            &mut s,
            json!({"id": "g1", "status": "done", "price_usd": 0.003,
                   "result": {"outputs": [{"url": format!("{base}/files/outputs/g1.png")}]}}),
        ),
        "files/outputs/g1.png" => respond(&mut s, 200, "image/png", PNG),
        "audio/transcriptions" => json(&mut s, json!({"text": "hello there", "usage": {"seconds": 60}})),
        "chat/completions" => {
            let a = (script.lock().unwrap())(&body);
            chat(&mut s, a)
        }
        "messages" => {
            let a = (script.lock().unwrap())(&body);
            messages(&mut s, a)
        }
        "responses" => {
            let a = (script.lock().unwrap())(&body);
            responses(&mut s, a)
        }
        _ => respond(
            &mut s,
            404,
            "application/json",
            br#"{"error":{"type":"not_found","message":"no such path"}}"#,
        ),
    }
}

fn start(s: &mut TcpStream) {
    let _ = write!(s, "HTTP/1.1 200 OK\r\ncontent-type: text/event-stream\r\nconnection: close\r\n\r\n");
}

fn chat(s: &mut TcpStream, a: Answer) {
    let delta = |d: Value| json!({"choices": [{"index": 0, "delta": d}]});
    let (text, calls) = match a {
        Answer::Raw(code, body) => return respond(s, code, "application/json", body.as_bytes()),
        Answer::Dropped(t) => {
            start(s);
            let _ = write!(s, "data: {}\n\n", delta(json!({"content": t})));
            return;
        }
        Answer::Text(t) => (t, vec![]),
        Answer::Calls(t, c) => (t, c),
    };
    start(s);
    let mut send = |v: Value| {
        let _ = write!(s, "data: {v}\n\n");
    };
    for piece in text.split_inclusive(' ') {
        send(delta(json!({"content": piece})));
    }
    for (i, (name, args)) in calls.iter().enumerate() {
        let args = args.to_string();
        let mid = (0..=args.len() / 2).rev().find(|n| args.is_char_boundary(*n)).unwrap();
        send(delta(json!({"tool_calls": [{"index": i, "id": format!("c{i}"),
            "function": {"name": name, "arguments": &args[..mid]}}]})));
        send(delta(json!({"tool_calls": [{"index": i, "function": {"arguments": &args[mid..]}}]})));
    }
    let why = if calls.is_empty() { "stop" } else { "tool_calls" };
    send(json!({"choices": [{"index": 0, "delta": {}, "finish_reason": why}]}));
    send(json!({"choices": [], "usage": {"prompt_tokens": 1000, "completion_tokens": 10,
        "prompt_tokens_details": {"cached_tokens": 800}}}));
    let _ = write!(s, "data: [DONE]\n\n");
}

fn messages(s: &mut TcpStream, a: Answer) {
    let (text, calls) = match a {
        Answer::Raw(code, body) => return respond(s, code, "application/json", body.as_bytes()),
        Answer::Text(t) | Answer::Dropped(t) => (t, vec![]),
        Answer::Calls(t, c) => (t, c),
    };
    start(s);
    let mut send = |v: Value| {
        let _ = write!(s, "event: {}\ndata: {v}\n\n", v["type"].as_str().unwrap());
    };
    send(
        json!({"type": "message_start", "message": {"usage": {"input_tokens": 100, "cache_read_input_tokens": 900}}}),
    );
    send(
        json!({"type": "content_block_start", "index": 0, "content_block": {"type": "thinking", "thinking": ""}}),
    );
    send(
        json!({"type": "content_block_delta", "index": 0, "delta": {"type": "thinking_delta", "thinking": "hm"}}),
    );
    send(
        json!({"type": "content_block_delta", "index": 0, "delta": {"type": "signature_delta", "signature": "sig"}}),
    );
    send(json!({"type": "content_block_start", "index": 1, "content_block": {"type": "text", "text": ""}}));
    send(json!({"type": "content_block_delta", "index": 1, "delta": {"type": "text_delta", "text": text}}));
    for (i, (name, args)) in calls.iter().enumerate() {
        send(json!({"type": "content_block_start", "index": i + 2,
            "content_block": {"type": "tool_use", "id": format!("t{i}"), "name": name, "input": {}}}));
        send(json!({"type": "content_block_delta", "index": i + 2,
            "delta": {"type": "input_json_delta", "partial_json": args.to_string()}}));
    }
    let why = if calls.is_empty() { "end_turn" } else { "tool_use" };
    send(json!({"type": "message_delta", "delta": {"stop_reason": why}, "usage": {"output_tokens": 7}}));
    send(json!({"type": "message_stop"}));
}

fn responses(s: &mut TcpStream, a: Answer) {
    let (text, calls) = match a {
        Answer::Raw(code, body) => return respond(s, code, "application/json", body.as_bytes()),
        Answer::Text(t) | Answer::Dropped(t) => (t, vec![]),
        Answer::Calls(t, c) => (t, c),
    };
    start(s);
    let mut send = |v: Value| {
        let _ = write!(s, "event: {}\ndata: {v}\n\n", v["type"].as_str().unwrap());
    };
    send(json!({"type": "response.output_item.done", "item":
        {"type": "reasoning", "id": "rs_1", "summary": [], "encrypted_content": "secret-thoughts"}}));
    send(json!({"type": "response.output_text.delta", "delta": text}));
    for (i, (name, args)) in calls.iter().enumerate() {
        let item = json!({"type": "function_call", "id": format!("fc_{i}"), "call_id": format!("r{i}"),
            "name": name, "arguments": args.to_string()});
        send(json!({"type": "response.output_item.added", "item": item}));
        send(json!({"type": "response.output_item.done", "item": item}));
    }
    send(
        json!({"type": "response.completed", "response": {"usage": {"input_tokens": 500, "output_tokens": 5,
        "input_tokens_details": {"cached_tokens": 400}}}}),
    );
}
