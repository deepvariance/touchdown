#![allow(dead_code)]
use serde_json::Value;
use std::fs;
use std::path::PathBuf;
use std::process::Command;
use std::sync::atomic::{AtomicU32, Ordering};
use std::sync::{Arc, Mutex};
use touchdown_core::{Agent, Answer, Config, Event, Home, Options, Question, Router, Ui};
use touchdown_models::Cancel;
use touchdown_models::fake::{Answer as Reply, Fake};

pub const OPEN: &str = "Run the check without a sandbox?";

/// Records what happens and answers questions from a script.
#[derive(Default)]
pub struct Watch {
    pub events: Mutex<Vec<Event>>,
    pub asked: Mutex<Vec<Question>>,
    pub answers: Mutex<Vec<Answer>>,
    /// Says no when the check would run without a sandbox. Otherwise yes, so that the same scripts work
    /// on computers without one.
    pub boxed_only: std::sync::atomic::AtomicBool,
}

impl Ui for Watch {
    fn event(&self, e: Event) {
        self.events.lock().unwrap().push(e);
    }
    fn ask(&self, q: &Question) -> Answer {
        if q.title.ends_with(OPEN) && !self.boxed_only.load(Ordering::SeqCst) {
            return Answer::Yes;
        }
        self.asked.lock().unwrap().push(q.clone());
        self.answers.lock().unwrap().pop().unwrap_or(Answer::No(None))
    }
}

pub struct Bed {
    pub dir: PathBuf,
    pub project: PathBuf,
    pub home: Home,
    pub fake: Fake,
    pub ui: Arc<Watch>,
    pub router: Arc<Router>,
}

pub fn git(dir: &PathBuf, args: &[&str]) -> String {
    let o = Command::new("git")
        .args(["-c", "user.name=t", "-c", "user.email=t@localhost"])
        .args(args)
        .current_dir(dir)
        .output()
        .unwrap();
    assert!(o.status.success(), "git {args:?}: {}", String::from_utf8_lossy(&o.stderr));
    String::from_utf8_lossy(&o.stdout).into_owned()
}

fn no_sandbox_question(chat: &Value) -> bool {
    chat["messages"].to_string().contains("this computer has no sandbox to run it in")
}

impl Bed {
    /// The chat requests that every computer sends, with or without a sandbox.
    pub fn chats(&self) -> Vec<Value> {
        self.fake.chats().into_iter().filter(|c| !no_sandbox_question(c)).collect()
    }

    /// Without a sandbox, as on Ubuntu 24.04, the second model sees every command. It then says yes here,
    /// so that scripts need to answer only the questions that come up everywhere.
    pub fn new(files: &[(&str, &str)], mut script: impl FnMut(&Value) -> Reply + Send + 'static) -> Bed {
        let script = move |v: &Value| match no_sandbox_question(v) {
            true => Reply::text("{\"allow\": true, \"reason\": \"test\"}"),
            false => script(v),
        };
        static N: AtomicU32 = AtomicU32::new(0);
        let dir = std::env::temp_dir().join(format!(
            "td-core-{}-{}",
            std::process::id(),
            N.fetch_add(1, Ordering::SeqCst)
        ));
        let _ = fs::remove_dir_all(&dir);
        let project = dir.join("app");
        fs::create_dir_all(&project).unwrap();
        for (p, text) in files {
            fs::create_dir_all(project.join(p).parent().unwrap()).unwrap();
            fs::write(project.join(p), text).unwrap();
        }
        git(&project, &["init", "-q"]);
        git(&project, &["config", "user.name", "t"]);
        git(&project, &["config", "user.email", "t@localhost"]);
        let home = Home(dir.join("home"));
        let fake = Fake::with(script);
        let router = Arc::new(Router::for_test(home.clone(), Config::default(), fake.provider()));
        Bed { project: project.canonicalize().unwrap(), dir, home, fake, ui: Default::default(), router }
    }

    pub fn script(files: &[(&str, &str)], answers: Vec<Reply>) -> Bed {
        let mut left = answers.into_iter();
        Bed::new(files, move |_| left.next().unwrap_or(Reply::text("done")))
    }

    pub fn agent(&self) -> Agent {
        self.agent_with(|_| {})
    }

    pub fn agent_with(&self, f: impl FnOnce(&mut Options)) -> Agent {
        let mut o = Options::new(&self.project);
        f(&mut o);
        Agent::new(self.router.clone(), self.ui.clone(), Cancel::default(), o).unwrap()
    }

    pub fn read(&self, p: &str) -> String {
        fs::read_to_string(self.project.join(p)).unwrap()
    }

    /// The text the model received back from its tools, in the last request.
    pub fn tool_results(&self) -> Vec<String> {
        let chats = self.fake.chats();
        let last = chats.last().unwrap();
        last["messages"]
            .as_array()
            .unwrap()
            .iter()
            .filter(|m| m["role"] == "tool")
            .map(|m| m["content"].as_str().unwrap().to_string())
            .collect()
    }
}

/// A small web server that gives every visitor the same page and notes each request with its headers.
pub fn site(body: &str) -> (String, Arc<Mutex<Vec<String>>>) {
    let body = body.to_string();
    serve(move |_| ("text/html".into(), body.clone()))
}

/// Answers each request (head and body as one text) with a type and a body. An empty type means 404.
pub fn serve(
    mut answer: impl FnMut(&str) -> (String, String) + Send + 'static,
) -> (String, Arc<Mutex<Vec<String>>>) {
    serve_with(move |r| {
        let (kind, text) = answer(r);
        let status = if kind.is_empty() { "404 Not Found" } else { "200 OK" };
        (format!("{status}\r\ncontent-type: {kind}\r\nmcp-session-id: s1"), text)
    })
}

/// The same, with the status and headers up to the answer.
pub fn serve_with(
    mut answer: impl FnMut(&str) -> (String, String) + Send + 'static,
) -> (String, Arc<Mutex<Vec<String>>>) {
    use std::io::{BufRead, BufReader, Read, Write};
    let l = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
    let url = format!("http://{}", l.local_addr().unwrap());
    let seen: Arc<Mutex<Vec<String>>> = Default::default();
    let log = seen.clone();
    std::thread::spawn(move || {
        for mut s in l.incoming().flatten() {
            let mut r = BufReader::new(s.try_clone().unwrap());
            let (mut head, mut len) = (String::new(), 0);
            while r.read_line(&mut head).unwrap_or(0) > 2 {
                let line = head.lines().last().unwrap().to_lowercase();
                if let Some(n) = line.strip_prefix("content-length:") {
                    len = n.trim().parse().unwrap();
                }
            }
            let mut body = vec![0; len];
            let _ = r.read_exact(&mut body);
            let all = head + &String::from_utf8_lossy(&body);
            log.lock().unwrap().push(all.clone());
            let (head, text) = answer(&all);
            let _ = write!(
                s,
                "HTTP/1.1 {head}\r\ncontent-length: {}\r\nconnection: close\r\n\r\n{text}",
                text.len()
            );
        }
    });
    (url, seen)
}
