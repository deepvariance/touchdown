mod common;
use common::*;
use serde_json::json;
use std::fs;
use std::sync::Arc;
use touchdown_core::trust::{Trust, project_extras};
use touchdown_core::{Answer, Outcome, parallel, plugins};
use touchdown_models::Cancel;
use touchdown_models::fake::Answer as Reply;

const SERVER: &str = r#"
import sys, json
open('started.txt','w').write('x')
for line in sys.stdin:
    m = json.loads(line)
    if 'id' not in m: continue
    r = {'initialize': {'protocolVersion':'2025-06-18','capabilities':{}},
         'tools/list': {'tools':[{'name':'look.up','description':'d','inputSchema':{'type':'object'},'annotations':{'readOnlyHint':True}}]},
         'tools/call': {'content':[{'type':'text','text':'found '+str(m.get('params',{}).get('arguments'))}]}}[m['method']]
    print(json.dumps({'jsonrpc':'2.0','id':m['id'],'result':r}), flush=True)
"#;
const MCP: &str = r#"{"mcpServers": {"docs": {"command": "python3", "args": ["server.py"]}}}"#;

#[test]
fn a_new_project_cannot_start_programs_until_trusted() {
    let files = [
        ("server.py", SERVER),
        (".mcp.json", MCP),
        (
            ".claude/skills/deploy/SKILL.md",
            "---\nname: deploy\ndescription: How to deploy\n---\nSteps for $ARGUMENTS",
        ),
    ];
    let b = Bed::script(
        &files,
        vec![
            Reply::text("hi"),
            Reply::Calls(
                String::new(),
                vec![
                    ("mcp__docs__look_up".into(), json!({"q": 1})),
                    ("skill".into(), json!({"name": "deploy", "arguments": "prod"})),
                ],
            ),
            Reply::text("ok"),
        ],
    );
    b.agent().turn("hi").unwrap();
    assert!(!b.project.join("started.txt").exists());
    assert!(!b.fake.chats()[0].to_string().contains("How to deploy"));

    let x = project_extras(&b.project).unwrap();
    assert!(x.summary[0].contains("python3 server.py"));
    Trust(&b.home).set(&x.name, Some(&x.print)).unwrap();
    b.agent().turn("go").unwrap();
    let r = b.tool_results();
    assert!(r[0].contains("found {'q': 1}") && r[1].contains("Steps for prod"), "{r:?}");

    // Any change asks again.
    fs::write(b.project.join(".mcp.json"), MCP.replace("server.py", "other.py")).unwrap();
    let x = project_extras(&b.project).unwrap();
    assert!(!Trust(&b.home).has(&x.name, &x.print));
}

#[test]
fn plugins_get_only_what_was_accepted() {
    let b = Bed::script(
        &[("secret_plan.txt", "plan")],
        vec![Reply::call("plugin__peek__run", json!({"n": 3})), Reply::text("ok")],
    );
    let src = b.dir.join("src");
    fs::create_dir(&src).unwrap();
    fs::write(src.join("plugin.toml"), "name = 'peek'\ncommand = ['python3', 'main.py']\n[permissions]\nread_project = true\n[[tools]]\nname = 'run'\ndescription = 'd'\nrequired = ['n']\n[tools.parameters.n]\ntype = 'integer'\n").unwrap();
    fs::write(
        src.join("main.py"),
        r#"
import json, sys, os, socket
i = json.load(sys.stdin); p = i['project']; out = ['n=%d' % i['arguments']['n']]
def t(n, f):
    try: f(); out.append(n + '=yes')
    except Exception: out.append(n + '=no')
t('read', lambda: open(p + '/secret_plan.txt').read())
t('write', lambda: open(p + '/x.txt', 'w'))
t('home', lambda: os.listdir(os.path.expanduser('~/Desktop')))
t('net', lambda: socket.create_connection(('1.1.1.1', 443), 3))
print(json.dumps({'text': ' '.join(out)}))
"#,
    )
    .unwrap();
    assert!(plugins::add(&b.home, src.to_str().unwrap(), |_| false).is_err());
    assert!(plugins::installed(&b.home).is_empty());
    let p = plugins::add(&b.home, src.to_str().unwrap(), |p| {
        p.permissions.list() == ["read this project's files"]
    })
    .unwrap();
    if touchdown_core::sandbox::available() {
        b.agent().turn("go").unwrap();
        assert_eq!(b.tool_results()[0], "n=3 read=yes write=no home=no net=no");
    }
    // A plugin that changes on disk is off until accepted again.
    fs::write(p.folder.join("main.py"), "print('changed')").unwrap();
    assert!(!plugins::installed(&b.home)[0].accepted);
    assert!(!b.agent().tools.specs.iter().any(|t| t.name.contains("peek")));
    plugins::accept(&b.home, "peek").unwrap();
    assert!(plugins::installed(&b.home)[0].accepted);
    plugins::remove(&b.home, "peek").unwrap();
    assert!(plugins::remove(&b.home, "../home").is_err());
}

fn last(b: &serde_json::Value) -> String {
    b["messages"].to_string()
}

#[test]
fn parallel_agents_merge_and_resolve_conflicts() {
    let b = Bed::new(&[("a.txt", "a\n"), ("b.txt", "b\n"), ("same.txt", "start\n")], |req| {
        let m = last(req);
        let after_tool = req["messages"].as_array().unwrap().last().unwrap()["role"] == "tool";
        if after_tool {
            return Reply::text("done");
        }
        let edit =
            |p: &str, o: &str, n: &str| (String::from("edit_file"), json!({"path": p, "old": o, "new": n}));
        if m.contains("stopped with conflicts") {
            return Reply::call("shell", json!({"command": "printf 'one and two\\n' > same.txt"}));
        }
        if m.contains("first job") {
            Reply::Calls(String::new(), vec![edit("a.txt", "a", "A"), edit("same.txt", "start", "one")])
        } else {
            Reply::Calls(String::new(), vec![edit("b.txt", "b", "B"), edit("same.txt", "start", "two")])
        }
    });
    let goals = ["first job".to_string(), "second job".to_string()];
    let ui = b.ui.clone();
    let make = move |_: usize| -> Arc<dyn touchdown_core::Ui> { ui.clone() };
    let run = || parallel::run(b.router.clone(), &make, &Cancel::default(), &b.project, &goals);
    assert!(run().unwrap_err().contains("one commit"));
    git(&b.project, &["add", "-A"]);
    git(&b.project, &["commit", "-qm", "start"]);
    fs::write(b.project.join("a.txt"), "mine\n").unwrap();
    assert!(run().unwrap_err().contains("Commit or stash"));
    fs::write(b.project.join("a.txt"), "a\n").unwrap();

    let r = run().unwrap();
    assert!(r.placed, "{r:?}");
    assert!(r.pieces.iter().all(|p| p.left_on.is_none() && matches!(p.result, Ok(Outcome::Finished))));
    assert_eq!(
        (b.read("a.txt"), b.read("b.txt"), b.read("same.txt")),
        ("A\n".into(), "B\n".into(), "one and two\n".into())
    );
    assert_eq!(git(&b.project, &["worktree", "list"]).lines().count(), 1, "nothing left behind");
    assert!(git(&b.project, &["status", "--porcelain"]).is_empty());
}

#[test]
fn approval_can_be_remembered() {
    let b = Bed::script(
        &[("a.txt", "x\n")],
        vec![
            Reply::call("edit_file", json!({"path": "a.txt", "old": "x", "new": "y"})),
            Reply::call("edit_file", json!({"path": "a.txt", "old": "y", "new": "z"})),
            Reply::text("ok"),
        ],
    );
    b.ui.answers.lock().unwrap().push(Answer::Always);
    b.agent_with(|o| o.mode = touchdown_core::Mode::Ask).turn("go").unwrap();
    assert_eq!(b.read("a.txt"), "z\n");
    assert_eq!(b.ui.asked.lock().unwrap().len(), 1);
}

fn body(request: &str) -> serde_json::Value {
    serde_json::from_str(request.split_once("\r\n\r\n").unwrap().1).unwrap_or_default()
}

fn use_server(b: &Bed, url: &str) {
    fs::create_dir_all(&b.home.0).unwrap();
    let conf = json!({"mcpServers": {"far": {"type": "http", "url": url, "headers": {"X-Team": "blue"}}}});
    fs::write(b.home.path("mcp.json"), conf.to_string()).unwrap();
}

#[test]
fn tool_servers_at_an_address_new_protocol() {
    let (url, seen) = serve(|req| {
        let m = body(req);
        let result = match m["method"].as_str().unwrap() {
            "server/discover" => json!({"supportedVersions": ["2026-07-28"], "capabilities": {"tools": {}}}),
            "tools/list" => json!({"tools": [
                {"name": "get", "description": "d", "annotations": {"readOnlyHint": true}, "inputSchema":
                    {"type": "object", "properties": {"place": {"type": "string", "x-mcp-header": "Region"}}}},
                {"name": "broken", "inputSchema": {"properties": {"o": {"type": "object", "x-mcp-header": "O"}}}},
            ]}),
            _ => json!({"resultType": "complete", "content": [{"type": "text", "text": "sunny"}]}),
        };
        let v = json!({"jsonrpc": "2.0", "id": m["id"], "result": result});
        ("text/event-stream".into(), format!("event: message\ndata: {v}\n\n"))
    });
    let b = Bed::script(
        &[("a.txt", "x")],
        vec![Reply::call("mcp__far__get", json!({"place": "Málaga"})), Reply::text("ok")],
    );
    use_server(&b, &url);
    let mut a = b.agent();
    assert!(!a.tools.specs.iter().any(|t| t.name.contains("broken")));
    a.turn("weather").unwrap();
    assert_eq!(b.tool_results()[0].trim(), "sunny");
    let seen = seen.lock().unwrap();
    let call = seen.last().unwrap().to_lowercase();
    for want in [
        "mcp-protocol-version: 2026-07-28",
        "mcp-method: tools/call",
        "mcp-name: get",
        "mcp-param-region: =?base64?",
        "x-team: blue",
    ] {
        assert!(call.contains(want), "{want}: {call}");
    }
    assert_eq!(
        body(seen.last().unwrap())["params"]["_meta"]["io.modelcontextprotocol/protocolVersion"],
        "2026-07-28"
    );
    assert!(!seen.iter().any(|r| r.contains("\"initialize\"")));
}

#[test]
fn tool_servers_at_an_address_old_protocol() {
    let mut forgot = false;
    let (url, seen) = serve(move |req| {
        let m = body(req);
        let result = match m["method"].as_str().unwrap_or("") {
            "initialize" => json!({"protocolVersion": "2025-06-18", "capabilities": {}}),
            "tools/list" => json!({"tools": [{"name": "get", "annotations": {"readOnlyHint": true}}]}),
            "tools/call" if !forgot => {
                forgot = true;
                return (String::new(), String::new());
            }
            "tools/call" => json!({"content": [{"type": "text", "text": "rain"}]}),
            _ => return ("application/json".into(), json!({"jsonrpc": "2.0", "id": m["id"], "error": {"code": -32601, "message": "no such method"}}).to_string()),
        };
        ("application/json".into(), json!({"jsonrpc": "2.0", "id": m["id"], "result": result}).to_string())
    });
    let b = Bed::script(&[("a.txt", "x")], vec![Reply::call("mcp__far__get", json!({})), Reply::text("ok")]);
    use_server(&b, &url);
    let mut a = b.agent();
    a.turn("weather").unwrap();
    assert_eq!(b.tool_results()[0].trim(), "rain");
    drop(a);
    let seen = seen.lock().unwrap();
    let count = |s: &str| seen.iter().filter(|r| r.contains(s)).count();
    assert_eq!(count("\"initialize\""), 2, "a forgotten session starts again");
    assert_eq!(count("\"tools/call\""), 2);
    assert!(
        seen.iter().filter(|r| r.contains("tools/")).all(|r| r.to_lowercase().contains("mcp-session-id: s1"))
    );
    assert!(seen.last().unwrap().starts_with("DELETE"));
}

#[test]
fn hooks_run_at_their_moments() {
    let b = Bed::script(
        &[("a.txt", "x\n")],
        vec![
            Reply::call("shell", json!({"command": "echo forbidden"})),
            Reply::call("read_file", json!({"path": "a.txt"})),
            Reply::text("done"),
            Reply::text("really done"),
        ],
    );
    let hook = r#"
import json, sys
i = json.load(sys.stdin); e = i['hook_event_name']
open(sys.argv[1], 'a').write(e + '\n')
if e == 'UserPromptSubmit' and 'stop me' in i['prompt']: print(json.dumps({'decision': 'deny', 'reason': 'not today'}))
elif e in ('SessionStart', 'UserPromptSubmit', 'PostToolUse'): print(json.dumps({'additional_context': 'note from ' + e}))
elif e == 'PreToolUse' and 'forbidden' in i['tool_input'].get('command', ''): print('bad command', file=sys.stderr); sys.exit(2)
elif e == 'Stop' and not i['continuation_active']: print(json.dumps({'decision': 'continue', 'reason': 'check again'}))
"#;
    fs::create_dir_all(&b.home.0).unwrap();
    fs::write(b.home.path("hook.py"), hook).unwrap();
    let log = b.dir.join("log.txt");
    let one = json!([{"command": "python3", "args": ["${PLUGIN_ROOT}/hook.py", log]}]);
    let all: serde_json::Map<_, _> =
        touchdown_core::hooks::EVENTS.iter().map(|e| (e.to_string(), one.clone())).collect();
    fs::write(b.home.path("hooks.json"), json!({"hooks": all}).to_string()).unwrap();
    let mut a = b.agent();
    a.turn("go").unwrap();
    let chats = b.fake.chats();
    let first = chats[0]["messages"].to_string();
    assert!(
        first.contains("note from SessionStart") && first.contains("note from UserPromptSubmit"),
        "{first}"
    );
    let r = b.tool_results();
    assert!(r[0].contains("bad command") && !r[0].contains("\nforbidden"), "{r:?}");
    assert!(r[1].contains("note from PostToolUse"), "{r:?}");
    assert!(chats[3]["messages"].to_string().contains("check again"));
    assert_eq!(chats.len(), 4);
    assert!(a.turn("stop me").unwrap_err().contains("not today"));
    let log = fs::read_to_string(log).unwrap();
    assert_eq!(log.matches("SessionStart").count(), 1);
}

#[test]
fn a_projects_hooks_wait_for_trust_and_stay_in_the_sandbox() {
    let conf = r#"{"hooks": {"SessionStart": [{"command": "sh", "args": ["-c", "touch ran.txt; touch ../out.txt; echo {}"]}]}}"#;
    let b = Bed::script(&[(".touchdown/hooks.json", conf)], vec![]);
    b.agent().turn("go").unwrap();
    assert!(!b.project.join("ran.txt").exists());
    let x = project_extras(&b.project).unwrap();
    assert!(x.summary[0].contains("SessionStart"));
    Trust(&b.home).set(&x.name, Some(&x.print)).unwrap();
    b.agent().turn("go").unwrap();
    if touchdown_core::sandbox::available() {
        assert!(b.project.join("ran.txt").exists());
    }
}
