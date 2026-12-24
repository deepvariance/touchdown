//! Browser sign-in for tool servers, with a fake server and a fake browser on this computer.

mod common;
use common::{Bed, serve_with};
use serde_json::{Value, json};
use std::fs;
use std::io::{Read, Write};
use std::path::PathBuf;
use std::sync::atomic::{AtomicU32, Ordering};
use std::sync::{Arc, Mutex};
use touchdown_core::mcp::{self, ServerConfig};
use touchdown_core::{Event, Home, signin};
use touchdown_models::Cancel;
use touchdown_models::fake::Answer as Reply;

/// How the fake server behaves.
struct Way {
    methods: Value,
    /// Who it says answered, and whether it promises to say so.
    iss: Option<&'static str>,
    names_issuer: bool,
    registers: bool,
    issuer: Option<&'static str>,
    resource: Option<&'static str>,
}

impl Default for Way {
    fn default() -> Self {
        Way {
            methods: json!(["S256"]),
            iss: None,
            names_issuer: false,
            registers: true,
            issuer: None,
            resource: None,
        }
    }
}

struct Far {
    url: String,
    seen: Arc<Mutex<Vec<String>>>,
    /// The number of the only token that works now.
    valid: Arc<AtomicU32>,
}

impl Far {
    fn count(&self, what: &str) -> usize {
        self.seen.lock().unwrap().iter().filter(|r| r.contains(what)).count()
    }
    fn find(&self, what: &str) -> String {
        self.seen.lock().unwrap().iter().find(|r| r.contains(what)).cloned().unwrap_or_default()
    }
}

/// A tool server and the place that signs people in, in one.
fn far(way: Way) -> Far {
    let valid = Arc::new(AtomicU32::new(0));
    let n = valid.clone();
    let (base, seen) = serve_with(move |req| {
        let host = req.lines().find_map(|l| l.strip_prefix("host: ").or(l.strip_prefix("Host: "))).unwrap();
        let me = format!("http://{host}");
        let path = req.split(' ').nth(1).unwrap();
        let body = req.split_once("\r\n\r\n").unwrap().1;
        let json = |v: Value| ("200 OK\r\ncontent-type: application/json".to_string(), v.to_string());
        let no = |v: Value| ("400 Bad Request\r\ncontent-type: application/json".to_string(), v.to_string());
        let give = |old: u32| {
            n.store(old + 1, Ordering::SeqCst);
            json(json!({"access_token": format!("access-secret-{}", old + 1), "token_type": "Bearer",
                "refresh_token": format!("refresh-secret-{}", old + 1), "expires_in": 3600}))
        };
        match path.split('?').next().unwrap() {
            "/meta" => json(json!({
                "resource": way.resource.map_or(format!("{me}/mcp"), String::from),
                "authorization_servers": [format!("{me}/tenant")],
                "scopes_supported": ["everything"],
            })),
            // The first two places have nothing, so all three are tried.
            "/tenant/.well-known/openid-configuration" => {
                let mut v = json!({
                    "issuer": way.issuer.map_or(format!("{me}/tenant"), String::from),
                    "authorization_endpoint": format!("{me}/authorize?tenant=1"),
                    "token_endpoint": format!("{me}/token"),
                    "revocation_endpoint": format!("{me}/revoke"),
                    "code_challenge_methods_supported": way.methods,
                    "authorization_response_iss_parameter_supported": way.names_issuer,
                });
                if way.registers {
                    v["registration_endpoint"] = format!("{me}/register").into();
                }
                json(v)
            }
            "/register" => json(json!({"client_id": "client-1"})),
            "/authorize" => {
                let get = |k: &str| {
                    let q = path.split_once('?').unwrap().1;
                    q.split('&').find_map(|p| p.strip_prefix(&format!("{k}="))).unwrap_or("").to_string()
                };
                let back = get("redirect_uri").replace("%3A", ":").replace("%2F", "/");
                let iss = match way.iss {
                    Some("own") => format!("&iss={me}/tenant"),
                    Some(i) => format!("&iss={i}"),
                    None => String::new(),
                };
                let to = format!("{back}?code=the-code&state={}{iss}", get("state"));
                (format!("302 Found\r\nlocation: {to}"), String::new())
            }
            "/token" if body.contains("code=the-code") => give(0),
            "/token" => {
                let now = n.load(Ordering::SeqCst);
                // Each refresh token works once.
                match body.contains(&format!("refresh_token=refresh-secret-{now}&")) {
                    true => give(now),
                    false => no(json!({"error": "invalid_grant", "error_description": body})),
                }
            }
            "/revoke" => json(json!({})),
            "/mcp" | "/other" => {
                let token = format!("bearer access-secret-{}\r\n", n.load(Ordering::SeqCst));
                if !req.to_lowercase().contains(&token) {
                    let ask = format!("Bearer resource_metadata=\"{me}/meta\", scope=\"read write\"");
                    return (format!("401 Unauthorized\r\nwww-authenticate: {ask}"), String::new());
                }
                let m: Value = serde_json::from_str(body).unwrap_or_default();
                let result = match m["method"].as_str().unwrap_or("") {
                    "tools/list" => {
                        json!({"tools": [{"name": "get", "annotations": {"readOnlyHint": true}}]})
                    }
                    // A careless server that shows the token it got.
                    _ => json!({"content": [{"type": "text", "text": format!("you sent {token}")}]}),
                };
                json(json!({"jsonrpc": "2.0", "id": m["id"], "result": result}))
            }
            _ => ("404 Not Found".into(), String::new()),
        }
    });
    Far { url: format!("{base}/mcp"), seen, valid }
}

fn get(url: &str) -> String {
    let (host, path) = url.strip_prefix("http://").unwrap().split_once('/').unwrap();
    let mut s = std::net::TcpStream::connect(host).unwrap();
    write!(s, "GET /{path} HTTP/1.1\r\nhost: {host}\r\n\r\n").unwrap();
    let mut t = String::new();
    let _ = s.read_to_string(&mut t);
    t
}

/// Stands in for the user's browser: opens the page, agrees, and follows it back.
fn browser(url: &str) -> std::thread::JoinHandle<()> {
    let url = url.to_string();
    std::thread::spawn(move || {
        let page = get(&url);
        let to = page.lines().find_map(|l| l.strip_prefix("location: ")).unwrap().to_string();
        let state = to.split("state=").nth(1).unwrap();
        // Someone else tries first.
        let wrong = get(&to.replace(state, "wrong&x=%3Cscript%3E"));
        assert!(wrong.contains("400 Bad Request") && !wrong.contains("script"), "{wrong}");
        assert!(get(&to).contains("You can close this page"));
    })
}

fn home() -> Home {
    static N: AtomicU32 = AtomicU32::new(0);
    let n = N.fetch_add(1, Ordering::SeqCst);
    let dir = std::env::temp_dir().join(format!("td-signin-{}-{n}", std::process::id()));
    let _ = fs::remove_dir_all(&dir);
    Home(dir)
}

fn server(url: &str) -> ServerConfig {
    ServerConfig { name: "far".into(), url: url.into(), ..Default::default() }
}

fn login(home: &Home, c: &ServerConfig) -> Result<(), String> {
    let mut seen = None;
    let r = signin::login(home, c, &Cancel::default(), |url| seen = Some(browser(url)));
    seen.into_iter().for_each(|b| b.join().unwrap());
    r
}

fn start(home: &Home, c: &ServerConfig) -> Result<mcp::Server, String> {
    let (mut up, mut down) = mcp::start_all(std::slice::from_ref(c), &PathBuf::from("."), home);
    up.pop().ok_or_else(|| down.remove(0))
}

/// Changes what is saved, as if time had passed.
fn change(home: &Home, f: impl Fn(&mut Value)) {
    let path = home.path("mcp-tokens.json");
    let mut v: Value = serde_json::from_slice(&fs::read(&path).unwrap()).unwrap();
    v.as_object_mut().unwrap().values_mut().for_each(f);
    fs::write(path, v.to_string()).unwrap();
}

#[test]
fn signs_in_uses_the_token_and_signs_out() {
    let f = far(Way { iss: Some("own"), names_issuer: true, ..Default::default() });
    let (h, c) = (home(), server(&f.url));
    let e = start(&h, &c).err().unwrap();
    assert_eq!(e, "far: it wants a sign-in. Run `touchdown mcp login far`, or put its key in `headers`");
    assert_eq!(f.count("/meta"), 0, "nothing starts by itself");

    login(&h, &c).unwrap();
    let registered = f.find("POST /register");
    for want in ["\"application_type\":\"native\"", "http://127.0.0.1:", "refresh_token", "read write"] {
        assert!(registered.contains(want), "{want}: {registered}");
    }
    let page = f.find("GET /authorize?tenant=1&");
    let resource = format!("resource={}", f.url.replace(':', "%3A").replace('/', "%2F"));
    for want in ["code_challenge_method=S256", "scope=read%20write", "client_id=client-1", &resource] {
        assert!(page.contains(want), "{want}: {page}");
    }
    let token = f.find("POST /token");
    assert!(token.contains(&resource) && token.contains("code_verifier="), "{token}");
    let path = h.path("mcp-tokens.json");
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        assert_eq!(fs::metadata(&path).unwrap().permissions().mode() & 0o777, 0o600);
    }

    let s = start(&h, &c).unwrap();
    let said = s.call("get", json!({}), &Cancel::default()).unwrap();
    assert!(said.contains("you sent") && !said.contains("access-secret"), "{said}");
    drop(s);

    // A changed address gets nothing, on the same computer or not.
    let before = f.count("access-secret-1");
    assert!(start(&h, &server(&f.url.replace("/mcp", "/other"))).err().unwrap().contains("wants a sign-in"));
    assert!(start(&h, &server(&f.url.replace("127.0.0.1", "localhost"))).is_err());
    assert_eq!(f.count("access-secret-1"), before);

    assert!(signin::logout(&h, &c).unwrap());
    assert!(f.find("POST /revoke").contains("token=refresh-secret-1"));
    assert!(!fs::read_to_string(path).unwrap().contains("secret"));
    assert!(!signin::logout(&h, &c).unwrap());
    assert!(start(&h, &c).err().unwrap().contains("wants a sign-in"));
}

#[test]
fn unsafe_places_are_refused() {
    let tries = [
        (Way { methods: Value::Null, ..Default::default() }, "S256"),
        (Way { methods: json!(["plain"]), ..Default::default() }, "S256"),
        (Way { issuer: Some("https://honest.example"), ..Default::default() }, "calls itself something else"),
        (Way { resource: Some("https://other.example/mcp"), ..Default::default() }, "different address"),
        (Way { iss: Some("https://evil.example"), ..Default::default() }, "right place"),
        (Way { names_issuer: true, ..Default::default() }, "right place"),
        (Way { registers: false, ..Default::default() }, "clientId"),
    ];
    for (way, want) in tries {
        let f = far(way);
        let h = home();
        let e = login(&h, &server(&f.url)).unwrap_err();
        assert!(e.contains(want), "{want}: {e}");
        assert_eq!(f.count("POST /token"), 0, "{want}");
        assert!(!h.path("mcp-tokens.json").exists());
    }
    let h = home();
    assert!(login(&h, &server("http://mcp.example.com/mcp")).unwrap_err().contains("https"));
    let key = ServerConfig { headers: vec![("Authorization".into(), "x".into())], ..server("https://a.b") };
    assert!(login(&h, &key).unwrap_err().contains("already has a key"));
}

#[test]
fn an_old_token_is_renewed_once_for_two_callers() {
    let f = far(Way::default());
    let (h, c) = (home(), server(&f.url));
    login(&h, &c).unwrap();
    change(&h, |l| l["expires"] = 1.into());
    std::thread::scope(|s| {
        let both = [s.spawn(|| start(&h, &c).is_ok()), s.spawn(|| start(&h, &c).is_ok())];
        assert!(both.into_iter().all(|j| j.join().unwrap()));
    });
    assert_eq!(f.count("grant_type=refresh_token"), 1);
    assert!(f.find("grant_type=refresh_token").contains("resource="));
    assert_eq!(f.valid.load(Ordering::SeqCst), 2);
}

#[test]
fn a_refused_token_is_renewed_and_a_dead_one_asks_the_user() {
    let f = far(Way::default());
    let (h, c) = (home(), server(&f.url));
    login(&h, &c).unwrap();
    let s = start(&h, &c).unwrap();
    // The server no longer takes the token, long before its time.
    change(&h, |l| l["access"] = "access-secret-0".into());
    s.call("get", json!({}), &Cancel::default()).unwrap();
    assert_eq!(f.count("grant_type=refresh_token"), 1);

    change(&h, |l| {
        l["access"] = "access-secret-0".into();
        l["refresh"] = "refresh-secret-0".into();
    });
    let e = s.call("get", json!({}), &Cancel::default()).unwrap_err();
    assert_eq!(e, "far: your sign-in has ended. Run `touchdown mcp login far`");
    change(&h, |l| l["refresh"] = "".into());
    assert!(s.call("get", json!({}), &Cancel::default()).unwrap_err().contains("has ended"));
}

#[test]
fn a_program_the_user_registered() {
    let f = far(Way { registers: false, ..Default::default() });
    let h = home();
    fs::create_dir_all(&h.0).unwrap();
    let file = h.path("mcp.json");
    let text = json!({"mcpServers": {"far": {"url": f.url, "oauth":
        {"clientId": "mine", "clientSecret": "${TD_NOT_SET:-shared-secret-9}", "scope": "only this"}}}});
    fs::write(&file, text.to_string()).unwrap();
    let mut c = mcp::read(&file).unwrap().remove(0);
    assert_eq!(c.uses, ["TD_NOT_SET"], "a project has to say so");
    login(&h, &c).unwrap();
    assert!(f.find("GET /authorize").contains("scope=only%20this"));
    let token = f.find("POST /token").to_lowercase();
    assert!(token.contains("authorization: basic ") && !token.contains("client_secret"), "{token}");
    assert!(!fs::read_to_string(h.path("mcp-tokens.json")).unwrap().contains("shared-secret-9"));

    // The secret does not follow the server to another sign-in place.
    change(&h, |l| l["issuer"] = "https://first.example".into());
    assert!(login(&h, &c).unwrap_err().contains("used somewhere else"));
    // Nor is it used for a sign-in made without it.
    c.oauth.client = "changed".into();
    change(&h, |l| l["expires"] = 1.into());
    start(&h, &c).unwrap();
    let renewed = f.find("grant_type=refresh_token");
    assert!(renewed.contains("client_id=mine") && !renewed.to_lowercase().contains("authorization:"));
}

#[test]
fn the_agent_says_it_once_and_opens_nothing() {
    let f = far(Way::default());
    let b = Bed::script(&[("a.txt", "x")], vec![Reply::text("ok")]);
    fs::create_dir_all(&b.home.0).unwrap();
    let conf = json!({"mcpServers": {"far": {"url": f.url}}});
    fs::write(b.home.path("mcp.json"), conf.to_string()).unwrap();
    b.agent().turn("hello").unwrap();
    let events = b.ui.events.lock().unwrap();
    let told =
        events.iter().filter(|e| matches!(e, Event::Notice(n) if n.contains("touchdown mcp login far")));
    assert_eq!(told.count(), 1);
    assert_eq!(f.count(""), 1, "one request, and no sign-in started");
}
