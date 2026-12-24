use serde_json::json;
use touchdown_models::fake::{Answer, Fake, models};
use touchdown_models::media::{MediaRequest, base64, pick_size};
use touchdown_models::*;

fn ask(p: &Provider, messages: &[Message]) -> (Result<Reply, Error>, Vec<Delta>) {
    let mut seen = vec![];
    let tools =
        [ToolSpec { name: "read_file".into(), description: "d".into(), schema: json!({"type": "object"}) }];
    let req = Request {
        model: "t/fast",
        system: "sys",
        messages,
        tools: &tools,
        max_tokens: 100,
        ..Default::default()
    };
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
fn waits_out_an_outage_only_as_long_as_asked() {
    let busy = |s: u64| {
        Answer::Raw(
            503,
            json!({"error": {"type": "model_busy", "message": "busy", "retry_after_s": s}}).to_string(),
        )
    };
    let run = |answers: Vec<Answer>, patience: u64| {
        let f = Fake::new(answers);
        let req = Request { model: "m", max_tokens: 1, patience, ..Default::default() };
        (
            f.provider().complete(&req, &Cancel::default(), &mut |_| {}).map(|r| r.text().to_string()),
            f.chats().len(),
        )
    };
    // More failures in a row than the usual half minute would allow.
    let (r, n) = run((0..8).map(|_| busy(0)).chain([Answer::text("back")]).collect(), 300);
    assert_eq!((r.unwrap().as_str(), n), ("back", 9));
    let (r, n) = run(vec![busy(200)], 100);
    assert!(r.is_err() && n == 1, "longer than allowed, so it says so at once");
}

#[test]
fn knows_a_conversation_that_is_too_long() {
    for (status, body) in [
        (
            400,
            r#"{"error":{"message":"Your input exceeds the context window of this model. Please adjust your input and try again.","type":"invalid_request_error","code":"context_length_exceeded"}}"#,
        ),
        (
            400,
            r#"{"error":{"code":400,"message":"The input token count (1200000) exceeds the maximum number of tokens allowed (1048576).","status":"INVALID_ARGUMENT"}}"#,
        ),
        (
            400,
            r#"{"error":{"message":"the request exceeds the available context size","type":"exceed_context_size_error"}}"#,
        ),
        (
            400,
            r#"{"error":{"message":"prompt is too long: 210000 tokens > 200000 maximum","type":"invalid_request_error"}}"#,
        ),
        (413, r#"{"error":{"message":"Request exceeds the maximum size","type":"request_too_large"}}"#),
        (
            400,
            r#"{"error":{"message":"This model's maximum prompt length is 131072 but the request contains 140000 tokens."}}"#,
        ),
        (
            400,
            r#"[{"error":{"code":400,"message":"The input token count exceeds the maximum number of tokens allowed."}}]"#,
        ),
        (
            400,
            r#"{"error":{"message":"input length and `max_tokens` exceed context limit: 190000 + 16000 > 200000"}}"#,
        ),
        (
            413,
            r#"{"error":{"message":"Request too large for model: tokens per minute","code":"rate_limit_exceeded"}}"#,
        ),
    ] {
        assert_eq!(Error::from_response(status, body).kind, ErrorKind::TooLong, "{body}");
    }
    for (status, body) in [
        (
            429,
            r#"{"error":{"message":"Request too large for model: tokens per minute. Reduce the length of the messages.","code":"rate_limit_exceeded"}}"#,
        ),
        (400, r#"{"error":{"message":"max_tokens is too large","code":"invalid_value"}}"#),
        (
            400,
            r#"{"error":{"message":"max_tokens is too large: 16000. See the context length of the model.","code":"invalid_value"}}"#,
        ),
    ] {
        assert_ne!(Error::from_response(status, body).kind, ErrorKind::TooLong, "{body}");
    }
}

#[test]
fn trouble_in_the_middle_of_an_answer_is_tried_again() {
    let part = r#"{"choices":[{"index":0,"delta":{"content":"half"}}]}"#;
    for e in [
        r#"{"error":{"code":502,"message":"Provider returned error"}}"#,
        r#"{"error":{"code":"429","message":"slow"}}"#,
        r#"{"error":{"type":"server_error","message":"sorry"}}"#,
        r#"{"error":{"code":"rate_limit_exceeded","message":"wait"}}"#,
        r#"{"error":{"code":"server_is_overloaded","message":"wait"}}"#,
    ] {
        assert_eq!(Error::in_stream(e).kind, ErrorKind::Busy, "{e}");
    }
    let broken = move |e: &str| Answer::Raw(200, format!("data: {part}\n\ndata: {e}\n\n"));
    let f = Fake::new(vec![broken(r#"{"error":{"code":502,"message":"x"}}"#), Answer::text("ok")]);
    let (r, seen) = ask(&f.provider(), &history());
    assert_eq!(r.unwrap().text(), "ok");
    assert!(seen.iter().any(|d| matches!(d, Delta::Retry { .. })));
    // The effort was fine if the model had begun, so it is not to blame.
    let f = Fake::with(move |_| broken(r#"{"error":{"code":400,"message":"x"}}"#));
    let m = [Message::user("hi")];
    let effort = Some(Effort::High);
    let req = Request { model: "begun", messages: &m, max_tokens: 10, effort, ..Default::default() };
    assert!(f.provider().complete(&req, &Cancel::default(), &mut |_| {}).is_err());
    assert_eq!(f.chats().len(), 1);
}

#[test]
fn anthropic_special_ends() {
    let full = "data: {\"type\":\"message_start\",\"message\":{}}\n\ndata: {\"type\":\"content_block_start\",\"index\":0,\"content_block\":{\"type\":\"text\",\"text\":\"half\"}}\n\ndata: {\"type\":\"message_delta\",\"delta\":{\"stop_reason\":\"model_context_window_exceeded\"}}\n\ndata: {\"type\":\"message_stop\"}\n\n";
    let f = Fake::new(vec![Answer::Raw(200, full.into()), Answer::text("ok")]);
    let p = Provider { id: "anthropic".into(), wire: Wire::Anthropic, ..f.provider() };
    assert_eq!(ask(&p, &history()).0.unwrap_err().kind, ErrorKind::TooLong);
    // An answer that broke off while thinking must not be sent back ending in a thought.
    let thought = Message::Assistant {
        text: String::new(),
        reasoning: String::new(),
        thinking: vec![json!({"type": "thinking", "thinking": "hm", "signature": "s"})],
        calls: vec![],
    };
    ask(&p, &[Message::user("fix"), thought, Message::user("go on")]).0.unwrap();
    let sent = &f.chats()[1]["messages"][1]["content"];
    assert_eq!((sent[0]["type"].as_str(), sent[1]["type"].as_str()), (Some("thinking"), Some("text")));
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
    let req =
        Request { model: "m", system: "", messages: &[], tools: &[], max_tokens: 1, ..Default::default() };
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
        let r = Request {
            model: "gpt",
            system: "rules",
            messages: m,
            tools: &tools,
            max_tokens: 100,
            ..Default::default()
        };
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

#[test]
fn effort_is_dropped_for_models_that_refuse_it() {
    let refuses = |v: &serde_json::Value| match v["reasoning_effort"].is_string() {
        true => Answer::Raw(400, r#"{"error":{"type":"invalid_request","message":"no"}}"#.into()),
        false => Answer::text("fine"),
    };
    let f = Fake::with(refuses);
    let m = [Message::user("hi")];
    let req = Request {
        model: "m",
        messages: &m,
        max_tokens: 10,
        effort: Some(Effort::High),
        ..Default::default()
    };
    for _ in 0..2 {
        let r = f.provider().complete(&req, &Cancel::default(), &mut |_| {}).unwrap();
        assert_eq!(r.text(), "fine");
    }
    let sent: Vec<bool> = f.chats().iter().map(|c| c["reasoning_effort"] == "high").collect();
    assert_eq!(sent, [true, false, false], "asked once, then remembered");
    // A request that is wrong in itself still fails, and says why.
    let f = Fake::with(|_| Answer::Raw(400, r#"{"error":{"type":"invalid_request","message":"no"}}"#.into()));
    assert!(f.provider().complete(&req, &Cancel::default(), &mut |_| {}).is_err());
}

#[test]
fn every_service_gets_only_the_fields_it_knows() {
    let ask = |id: &str, wire: Wire, model: &str| {
        let f = Fake::new(vec![]);
        let p = Provider { id: id.into(), wire, ..f.provider() };
        let m = [
            Message::user("hi"),
            Message::Assistant {
                text: "yes".into(),
                reasoning: "hm".into(),
                thinking: vec![],
                calls: vec![],
            },
            Message::user("and?"),
        ];
        let req = Request {
            model,
            messages: &m,
            max_tokens: 10,
            effort: Some(Effort::Low),
            thread: "t1",
            ..Default::default()
        };
        p.complete(&req, &Cancel::default(), &mut |_| {}).unwrap();
        f.chats().remove(0)
    };
    let v = ask("openai", Wire::OpenAi, "gpt");
    assert_eq!((v["prompt_cache_key"].as_str(), v["reasoning_effort"].as_str()), (Some("t1"), Some("low")));
    let v = ask("openrouter", Wire::OpenAi, "anthropic/claude");
    assert_eq!((v["session_id"].as_str(), v["reasoning"]["effort"].as_str()), (Some("t1"), Some("low")));
    assert!(v["cache_control"].is_object() && v["reasoning_effort"].is_null());
    let v = ask("deepseek", Wire::OpenAi, "ds");
    assert_eq!(v["messages"][2]["reasoning_content"], "hm", "DeepSeek refuses the request without it");
    assert!(v["prompt_cache_key"].is_null());
    let v = ask("groq", Wire::OpenAi, "g");
    assert!(v["messages"][2]["reasoning_content"].is_null() && v["session_id"].is_null());
    let v = ask("anthropic", Wire::Anthropic, "claude");
    assert_eq!(v["output_config"]["effort"], "low");
    for i in [0, 2] {
        assert!(v["messages"][i]["content"][0]["cache_control"].is_object(), "both ends are marked: {v}");
    }
    let v = ask("chatgpt", Wire::Responses, "gpt");
    assert_eq!(v["reasoning"]["effort"], "low");
}
