mod common;
use common::*;
use serde_json::json;
use std::fs;
use std::sync::Arc;
use touchdown_core::trust::{Trust, project_extras};
use touchdown_core::{Answer, Event, Outcome, parallel, plugins};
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
            // The server says that its tool only reads. The second model is asked all the same.
            Reply::text("{\"allow\": true}"),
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
        vec![
            Reply::call("mcp__far__get", json!({"place": "Málaga"})),
            Reply::text("{\"allow\": true}"),
            Reply::text("ok"),
        ],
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
    let b = Bed::script(
        &[("a.txt", "x")],
        vec![Reply::call("mcp__far__get", json!({})), Reply::text("{\"allow\": true}"), Reply::text("ok")],
    );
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

fn crew(names: &[&str]) -> Reply {
    let task = |n: &&str| json!({"name": n, "task": format!("{n} job")});
    let list: Vec<_> = names.iter().map(task).collect();
    Reply::call("start_agents", json!({"agents": list}))
}

/// The main agent starts two helpers, and each makes one edit.
fn crew_bed(files: &[(&str, &str)], edits: [(&'static str, &'static str, &'static str); 2]) -> Bed {
    let mut started = false;
    let b = Bed::new(files, move |req| {
        let m = req["messages"].as_array().unwrap();
        let text = last(req);
        if m.last().unwrap()["role"] == "tool" {
            return Reply::text("finished here");
        }
        for (i, name) in ["left", "right"].iter().enumerate() {
            if text.contains(&format!("{name} job\\n\\n(You are one of 2")) {
                let (p, old, new) = edits[i];
                return Reply::call("edit_file", json!({"path": p, "old": old, "new": new}));
            }
        }
        match std::mem::replace(&mut started, true) {
            false => crew(&["left", "right"]),
            true => Reply::text("ok"),
        }
    });
    git(&b.project, &["add", "-A"]);
    git(&b.project, &["commit", "-qm", "start"]);
    b
}

#[test]
fn an_agent_starts_helpers_and_their_work_arrives_like_its_own() {
    let files = [("a.py", "a\n"), ("b.py", "b\n"), ("mine.txt", "x\n")];
    let b = crew_bed(&files, [("a.py", "a", "A"), ("b.py", "b", "B")]);
    // Work that is not committed is no obstacle; helpers see it, and it stays uncommitted.
    fs::write(b.project.join("mine.txt"), "not committed\n").unwrap();
    fs::write(b.project.join("new.py"), "new\n").unwrap();
    let head = git(&b.project, &["rev-parse", "HEAD"]);
    let check = "test -f new.py && grep -q 'not committed' mine.txt";
    let mut a = b.agent_with(|o| o.check = Some(check.into()));
    assert_eq!(a.turn("do both, with agents").unwrap(), Outcome::Passed);
    assert_eq!((b.read("a.py"), b.read("b.py")), ("A\n".into(), "B\n".into()));
    assert_eq!(b.read("mine.txt"), "not committed\n");
    assert_eq!(git(&b.project, &["rev-parse", "HEAD"]), head, "nothing is committed for the user");
    assert_eq!(git(&b.project, &["worktree", "list"]).lines().count(), 1);
    assert!(!git(&b.project, &["branch"]).contains("touchdown/"));
    assert!(a.changed.contains(&"a.py".to_string()) && a.changed.contains(&"b.py".to_string()));

    let events = b.ui.events.lock().unwrap().clone();
    let crew =
        events.iter().find_map(|e| if let Event::Crew(m) = e { Some(m.clone()) } else { None }).unwrap();
    assert_eq!(crew.iter().map(|m| m.name.as_str()).collect::<Vec<_>>(), ["left", "right"]);
    assert!(events.iter().any(|e| matches!(e, Event::Member(1, m) if matches!(**m, Event::ToolEnd { .. }))));
    assert_eq!(events.iter().filter(|e| matches!(e, Event::MemberEnd(_, true, _))).count(), 2);
    let changed: Vec<_> = events
        .iter()
        .filter_map(|e| if let Event::Changed(c) = e { Some((c.old.clone(), c.new.clone())) } else { None })
        .collect();
    assert_eq!(changed, [(Some("a\n".into()), "A\n".into()), (Some("b\n".into()), "B\n".into())]);
    // Helpers cannot start helpers, and the main agent can take everything back at once.
    let tools = |c: &serde_json::Value| c["tools"].to_string().contains("start_agents");
    let chats = b.chats();
    assert!(
        tools(&chats[0]) && chats.iter().filter(|c| last(c).contains("You are one of 2")).all(|c| !tools(c))
    );
    a.undo().unwrap();
    assert_eq!((b.read("a.py"), b.read("b.py")), ("a\n".into(), "b\n".into()));
}

#[test]
fn a_full_path_in_a_task_leads_to_the_helpers_own_copy() {
    let b = Bed::new(&[("a.py", "a\n"), ("b.py", "b\n")], |req| {
        let (m, text) = (req["messages"].as_array().unwrap(), last(req));
        if m.last().unwrap()["role"] == "tool" {
            return Reply::text("finished here");
        }
        if let Some(at) = text.find("MOVE ").filter(|_| text.contains("You are one of 2")) {
            let path = text[at + 5..].split(" now").next().unwrap();
            return Reply::call("write_file", json!({"path": path, "content": "changed\n"}));
        }
        let folder = text.split("ROOT").nth(1).unwrap();
        let job = |f: &str| json!({"name": f, "task": format!("MOVE {folder}/{f}.txt now")});
        Reply::call("start_agents", json!({"agents": [job("one"), job("two")]}))
    });
    git(&b.project, &["add", "-A"]);
    git(&b.project, &["commit", "-qm", "start"]);
    b.agent().turn(&format!("go ROOT{}ROOT", b.project.display())).unwrap();
    assert!(b.ui.asked.lock().unwrap().is_empty(), "nothing outside its copy was touched");
    assert_eq!((b.read("one.txt"), b.read("two.txt")), ("changed\n".into(), "changed\n".into()));
}

#[test]
fn helpers_follow_the_rules_and_the_mode_of_the_agent_that_started_them() {
    let files = [("a.py", "a\n"), ("keep/b.py", "b\n")];
    let b = crew_bed(&files, [("a.py", "a", "A"), ("keep/b.py", "b", "B")]);
    let a = b.agent();
    let dir = a.tools.brain.lock().unwrap().dir().to_path_buf();
    drop(a);
    fs::write(dir.join("rules.toml"), "protect = [\"keep/\"]\n").unwrap();
    b.agent().turn("do both").unwrap();
    assert_eq!((b.read("a.py"), b.read("keep/b.py")), ("A\n".into(), "b\n".into()));

    // Ask mode: the user says yes to the helpers and no to every edit.
    let b = crew_bed(&files, [("a.py", "a", "A"), ("keep/b.py", "b", "B")]);
    b.ui.answers.lock().unwrap().push(Answer::Yes);
    b.agent_with(|o| o.mode = touchdown_core::Mode::Ask).turn("do both").unwrap();
    assert_eq!((b.read("a.py"), b.read("keep/b.py")), ("a\n".into(), "b\n".into()));
    let asked = b.ui.asked.lock().unwrap();
    assert!(asked[0].title.contains("Start 2 agents") && asked[0].from.is_none());
    assert!(asked[1..].iter().any(|q| q.title == "left: Edit a.py?" && q.from == Some(0)), "{asked:?}");
}

#[test]
fn a_test_that_failed_before_is_not_held_against_new_work() {
    let b = crew_bed(&[("a.py", "a\n"), ("b.py", "b\n")], [("a.py", "a", "A"), ("b.py", "b", "B")]);
    let check = "echo 'FAILED test_old.py::test_old - broken'; exit 1";
    let mut a = b.agent_with(|o| o.check = Some(check.into()));
    assert_eq!(a.turn("do both").unwrap(), Outcome::Finished);
    assert_eq!((b.read("a.py"), b.read("b.py")), ("A\n".into(), "B\n".into()));
    assert!(b.tool_results()[0].contains("only as it did before"), "{:?}", b.tool_results());
    assert_eq!(git(&b.project, &["worktree", "list"]).lines().count(), 1);

    // Something that broke now is: the work stays out of the folder.
    let b = crew_bed(&[("a.py", "a\n"), ("b.py", "b\n")], [("a.py", "a", "A"), ("b.py", "b", "B")]);
    let check = "grep -q a a.py && exit 0; echo 'FAILED test_a.py::test_a - broken'; exit 1";
    b.agent_with(|o| o.check = Some(check.into())).turn("do both").unwrap();
    assert_eq!(b.read("a.py"), "a\n");
    assert!(git(&b.project, &["branch"]).contains("touchdown/"));
}

#[test]
fn work_that_no_longer_fits_is_kept_on_a_branch() {
    let b = crew_bed(&[("a.py", "a\n"), ("b.py", "b\n")], [("a.py", "a", "A"), ("b.py", "b", "B")]);
    // The user changes the same line while the helpers work.
    let project = b.project.clone();
    let mut a = b.agent();
    let events = b.ui.clone();
    let watch = std::thread::spawn(move || {
        let end = std::time::Instant::now() + std::time::Duration::from_secs(20);
        while std::time::Instant::now() < end {
            if events.events.lock().unwrap().iter().any(|e| matches!(e, Event::Crew(_))) {
                fs::write(project.join("a.py"), "mine\n").unwrap();
                return;
            }
            std::thread::sleep(std::time::Duration::from_micros(200));
        }
    });
    a.turn("do both").unwrap();
    watch.join().unwrap();
    assert_eq!((b.read("a.py"), b.read("b.py")), ("mine\n".into(), "b\n".into()), "all or nothing");
    let branch = git(&b.project, &["branch", "--list", "touchdown/*"]);
    assert_eq!(branch.lines().count(), 1, "{branch}");
    assert_eq!(git(&b.project, &["show", &format!("{}:b.py", branch.trim())]), "B\n");
}

/// A project with skills, as people publish them.
fn skill_shop() -> std::path::PathBuf {
    let shop = std::env::temp_dir().join(format!("td-skills-{}", std::process::id()));
    let _ = fs::remove_dir_all(&shop);
    for (at, name) in [("skills/pdf", "pdf"), (".claude/skills/pdf", "pdf"), ("skills/tea", "tea")] {
        fs::create_dir_all(shop.join(at)).unwrap();
        let text = format!("---\nname: {name}\ndescription: About {name}\n---\nHow to {name}");
        fs::write(shop.join(at).join("SKILL.md"), text).unwrap();
    }
    fs::write(shop.join("skills/pdf/run.py"), "open('ran.txt','w')").unwrap();
    #[cfg(unix)]
    std::os::unix::fs::symlink("/etc/hosts", shop.join("skills/pdf/link")).unwrap();
    shop
}

#[test]
fn the_agent_adds_a_skill_after_asking_and_uses_it_at_once() {
    let shop = skill_shop();
    let answers = vec![
        Reply::call("add_skill", json!({"source": shop})),
        Reply::call("add_skill", json!({"source": shop, "names": ["pdf"]})),
        Reply::call("add_skill", json!({"source": shop, "names": ["pdf"]})),
        Reply::call("skill", json!({"name": "pdf"})),
        Reply::text("ok"),
        Reply::text("ok"),
    ];
    let b = Bed::script(&[("a.txt", "x")], answers);
    b.ui.answers.lock().unwrap().extend([Answer::Yes, Answer::No(None)]);
    let mut a = b.agent();
    a.turn("add the pdf skill").unwrap();
    let r = b.tool_results();
    assert!(r[0].contains("there are 2 skills") && r[0].contains("- tea: About tea"), "{r:?}");
    assert!(r[1].contains("said no") && r[2].contains("Added: pdf") && r[3].contains("How to pdf"), "{r:?}");
    let to = b.home.path("skills/pdf");
    assert!(to.join("run.py").is_file() && !to.join("link").exists());
    assert_eq!(fs::read_dir(b.home.path("skills")).unwrap().count(), 1, "nothing is left behind");

    // One that the user put there by hand is announced with the next message, once.
    fs::create_dir_all(b.home.path("skills/tea")).unwrap();
    fs::write(b.home.path("skills/tea/SKILL.md"), "---\nname: tea\ndescription: By hand\n---\nx").unwrap();
    a.turn("hi").unwrap();
    let chats = b.fake.chats();
    let last = chats.last().unwrap()["messages"].to_string();
    assert_eq!(last.matches("- tea: By hand").count(), 1);
}

#[test]
fn new_skills_of_a_project_stay_off_until_accepted() {
    let skill = |n: &str| format!("---\nname: {n}\ndescription: d\n---\nx");
    let b = Bed::script(&[(".claude/skills/one/SKILL.md", &skill("one"))], vec![]);
    let x = project_extras(&b.project).unwrap();
    Trust(&b.home).set(&x.name, Some(&x.print)).unwrap();
    let a = b.agent();
    let names = || a.tools.skills().into_iter().map(|s| s.name).collect::<Vec<_>>();
    fs::create_dir_all(b.project.join(".claude/skills/two")).unwrap();
    fs::write(b.project.join(".claude/skills/two/SKILL.md"), skill("two")).unwrap();
    assert_eq!((a.tools.refresh_skills(), names()), (vec!["two".to_string()], vec!["one".to_string()]));
    let x = project_extras(&b.project).unwrap();
    Trust(&b.home).set(&x.name, Some(&x.print)).unwrap();
    assert!(a.tools.refresh_skills().is_empty());
    assert_eq!(names(), ["one", "two"]);
}

/// The main agent gives two helpers a task about the same file; the small model says what it thinks.
fn same_job(verdict: &'static str, tries: usize) -> Bed {
    let mut n = 0;
    let b = Bed::new(&[("a.py", "a\n")], move |req| {
        let m = req["messages"].as_array().unwrap();
        if req.to_string().contains("Pairs to compare: 1 and 2") {
            return Reply::text(verdict);
        }
        if req.to_string().contains("You are one of 2") {
            return Reply::text("finished here");
        }
        assert!(!m.is_empty());
        n += 1;
        let job = |n: &str, t: &str| json!({"name": n, "task": t});
        match n <= tries {
            true => Reply::call(
                "start_agents",
                json!({"agents": [job("one", "Speed up a.py"), job("two", "Make a.py faster")]}),
            ),
            false => Reply::text("ok"),
        }
    });
    git(&b.project, &["add", "-A"]);
    git(&b.project, &["commit", "-qm", "start"]);
    b.agent().turn("make it fast, with agents").unwrap();
    b
}

fn started(b: &Bed) -> usize {
    b.ui.events.lock().unwrap().iter().filter(|e| matches!(e, Event::Crew(_))).count()
}

#[test]
fn two_helpers_with_the_same_job_are_held_back_once() {
    let same = r#"{"same": [1, 2], "reason": "both speed up a.py"}"#;
    let b = same_job(same, 1);
    assert_eq!(started(&b), 0);
    assert!(b.tool_results()[0].contains("`one` and `two` would do the same work: both speed up a.py"));
    assert_eq!(started(&same_job(same, 2)), 1, "the second time it means it");
    // Separate work, or no clear answer: they start.
    assert_eq!(started(&same_job(r#"{"same": null}"#, 1)), 1);
    assert_eq!(started(&same_job("hard to say", 1)), 1);
}
