use serde_json::json;
use touchdown_models::fake::{Answer, Fake, models};
use touchdown_models::media::{MediaRequest, base64, pick_size};
use touchdown_models::*;

fn ask(p: &Provider, messages: &[Message]) -> (Result<Reply, Error>, Vec<Delta>) {
    let mut seen = vec![];
    let tools =
        [ToolSpec { name: "read_file".into(), description: "d".into(), schema: json!({"type": "object"}) }];
    let req = Request { model: "t/fast", system: "sys", messages, tools: &tools, max_tokens: 100 };
    (p.complete(&req, &Cancel::default(), &mut |d| seen.push(d)), seen)
}

fn history() -> Vec<Message> {
    vec![
        Message::user("hi"),
        Message::Assistant {
            text: String::new(),
            reasoning: "why".into(),
            thinking: vec![json!({"type": "thinking", "thinking": "hm", "signature": "sig"})],
            calls: vec![ToolCall { id: "c1".into(), name: "read_file".into(), arguments: "{broken".into() }],
        },
        Message::Tool { id: "c1".into(), name: "read_file".into(), text: "data".into() },
        Message::user("go on"),
    ]
}

#[test]
fn openai_stream_with_text_and_tools() {
    let f = Fake::new(vec![Answer::Calls(
        "let me look".into(),
        vec![("read_file".into(), json!({"path": "é.rs"})), ("read_file".into(), json!({"path": "b"}))],
    )]);
    let (r, seen) = ask(&f.provider(), &history());
    let r = r.unwrap();
    assert_eq!(r.text(), "let me look");
    assert_eq!(r.calls().len(), 2);
    assert_eq!(r.calls()[0].arguments, r#"{"path":"é.rs"}"#);
    assert_eq!(r.usage, Usage { input: 1000, cached: 800, cache_write: 0, output: 10 });
    assert!(seen.contains(&Delta::Tool("read_file".into())));
    let body = &f.chats()[0];
    assert_eq!(
        body["messages"][2]["tool_calls"][0]["function"]["arguments"], "{}",
        "broken JSON is not sent back"
    );
    assert_eq!(body["messages"][2]["reasoning_content"], "why");
}

#[test]
fn anthropic_stream_keeps_thinking_and_marks_cache() {
    let f = Fake::new(vec![Answer::call("read_file", json!({"path": "a"}))]);
    let p = Provider { id: "anthropic".into(), wire: Wire::Anthropic, ..f.provider() };
    let r = ask(&p, &history()).0.unwrap();
    assert_eq!(r.calls()[0].arguments, r#"{"path":"a"}"#);
    assert_eq!((r.usage.input, r.usage.cached), (1000, 900));
    let Message::Assistant { thinking, .. } = &r.message else { panic!() };
    assert_eq!(thinking[0]["signature"], "sig");
    let body = &f.chats()[0];
    let m = body["messages"].as_array().unwrap();
    assert_eq!(m.len(), 3, "the tool result and the next user message share a turn");
    assert_eq!(m[2]["content"][1]["cache_control"]["type"], "ephemeral");
    assert_eq!(m[1]["content"][0]["type"], "thinking");
}

#[test]
fn retries_busy_and_dropped_but_not_bad_requests() {
    let busy = r#"{"error":{"type":"model_busy","message":"busy","retry_after_s":0}}"#;
    let f =
        Fake::new(vec![Answer::Raw(429, busy.into()), Answer::Dropped("half".into()), Answer::text("ok")]);
    let (r, seen) = ask(&f.provider(), &history());
    assert_eq!(r.unwrap().text(), "ok");
    assert_eq!(seen.iter().filter(|d| matches!(d, Delta::Retry { .. })).count(), 2);

    let bad = r#"{"error":{"type":"invalid_request","message":"max_tokens is wrong","field":"max_tokens"}}"#;
    let f = Fake::new(vec![Answer::Raw(400, bad.into())]);
    assert!(ask(&f.provider(), &history()).0.unwrap_err().message.contains("max_tokens"));
    assert_eq!(f.chats().len(), 1);
}

#[test]
fn server_texts_are_replaced_with_advice() {
    let body = r#"{"error":{"type":"model_unavailable","message":"node gpu-17 failed","retry_after_s":300}}"#;
    let f = Fake::new(vec![Answer::Raw(503, body.into())]);
    let e = ask(&f.provider(), &history()).0.unwrap_err();
    assert_eq!(e.message, "This model is busy or unavailable right now.");
    // Other providers keep their own words.
    let f = Fake::new(vec![Answer::Raw(503, body.into())]);
    let p = Provider { id: "mine".into(), ..f.provider() };
    assert_eq!(ask(&p, &history()).0.unwrap_err().message, "node gpu-17 failed");
}

#[test]
fn stop_returns_quickly() {
    let f = Fake::with(|_| {
        std::thread::sleep(std::time::Duration::from_secs(5));
        Answer::text("late")
    });
    let c = Cancel::default();
    let c2 = c.clone();
    std::thread::spawn(move || {
        std::thread::sleep(std::time::Duration::from_millis(100));
        c2.stop()
    });
    let t = std::time::Instant::now();
    let req = Request { model: "m", system: "", messages: &[], tools: &[], max_tokens: 1 };
    let e = f.provider().complete(&req, &c, &mut |_| {}).unwrap_err();
    assert_eq!(e.kind, ErrorKind::Cancelled);
    assert!(t.elapsed().as_millis() < 1000);
}

#[test]
fn catalog_finds_models_and_prices() {
    let c = Catalog::parse(&models());
    assert_eq!(c.find("fast").unwrap().id, "t/fast");
    assert!(c.find("t/").is_err());
    let cost =
        c.get("t/balanced").unwrap().cost(&Usage { input: 1_000_000, output: 500_000, ..Default::default() });
    assert!((cost - 2.0).abs() < 1e-9);
    assert_eq!(c.get("pic/text-to-image").unwrap().price_text, "$0.003 per image");
}

#[test]
fn makes_an_image_and_a_transcript() {
    let f = Fake::new(vec![]);
    let c = Catalog::parse(&models());
    let r = MediaRequest { prompt: "a cat".into(), size: Some("1920x1080".into()), ..Default::default() };
    let m =
        f.provider().make(c.get("pic/text-to-image").unwrap(), &r, &Cancel::default(), &mut |_| {}).unwrap();
    assert_eq!((m.extension, m.cost), ("png", 0.003));
    assert_eq!(f.seen.lock().unwrap()[0].1["aspect_ratio"], "16:9");
    let (text, cost) = f.provider().transcribe(c.get("ears").unwrap(), b"ID3xxxx").unwrap();
    assert_eq!(text, "hello there");
    assert!((cost - 0.06).abs() < 1e-9);
}

#[test]
fn small_helpers() {
    assert_eq!(base64(b"any carnal pleas"), "YW55IGNhcm5hbCBwbGVhcw==");
    assert_eq!(base64(b"abc"), "YWJj");
    let sizes = json!(["256x256", "1024x1024", "1280x720"]);
    assert_eq!(pick_size(&sizes, "1:1").unwrap(), "1024x1024");
    assert_eq!(pick_size(&sizes, "16:9").unwrap(), "1280x720");
    assert_eq!(format!("{:?}", Secret::new("abc")), "Secret(***)");
}

#[test]
fn chatgpt_plan_format() {
    let f = Fake::new(vec![
        Answer::Calls("ok".into(), vec![("look".into(), json!({"a": 1}))]),
        Answer::text("bye"),
    ]);
    let p = touchdown_models::Provider {
        id: "chatgpt".into(),
        wire: touchdown_models::Wire::Responses,
        ..f.provider()
    };
    let tools = [touchdown_models::ToolSpec {
        name: "look".into(),
        description: "d".into(),
        schema: json!({"type": "object"}),
    }];
    let mut messages = vec![Message::user("hi")];
    let ask = |m: &[Message]| {
        let r = Request { model: "gpt", system: "rules", messages: m, tools: &tools, max_tokens: 100 };
        p.complete(&r, &Cancel::default(), &mut |_| {}).unwrap()
    };
    let one = ask(&messages);
    assert_eq!((one.text(), one.calls().len(), one.usage.cached), ("ok", 1, 400));
    messages.push(one.message.clone());
    messages.push(Message::Tool { id: "r0".into(), name: "look".into(), text: "seen".into() });
    assert_eq!(ask(&messages).text(), "bye");
    let sent = f.chats();
    assert_eq!(sent[1]["store"], false);
    assert_eq!(sent[1]["instructions"], "rules");
    for no in ["max_output_tokens", "temperature", "tools", "previous_response_id"] {
        assert!(sent[1].get(no).is_none(), "{no} is refused by the plan");
    }
    let input = sent[1]["input"].as_array().unwrap();
    let kinds: Vec<_> = input.iter().map(|i| i["type"].as_str().unwrap()).collect();
    assert_eq!(
        kinds,
        ["additional_tools", "message", "reasoning", "message", "function_call", "function_call_output"]
    );
    assert!(input[2].get("id").is_none() && input[2]["encrypted_content"] == "secret-thoughts");
    assert_eq!(input[4]["call_id"], input[5]["call_id"]);
}
