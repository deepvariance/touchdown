//! Runs the agent on its own thread, so typing is never held up.

use crate::TermEvent;
use crate::picture::Picture;
use std::collections::VecDeque;
use std::sync::{Arc, Mutex, mpsc};
use touchdown_core::connect::{self, Connected, Login};
use touchdown_core::ideas::{Facts, Idea};
use touchdown_core::results::Checked;
use touchdown_core::session::{Saved, Session};
use touchdown_core::trust::{Trust, project_extras};
use touchdown_core::ui::Status;
use touchdown_core::{Agent, Answer, Event, Mode, Options, Outcome, Question, Router, Ui, config, parallel};
use touchdown_models::{Cancel, Message};

pub enum Msg {
    Term(TermEvent),
    Agent(Event),
    Ask(Question, mpsc::Sender<Answer>),
    Ready(Ready),
    /// The picture that a tool made, already small.
    Picture(u64, Picture),
    /// The end of a turn, and the files that it changed.
    Done(Result<Outcome, String>, Vec<String>),
    /// What to offer on the start screen, and the last test result if it still holds.
    Ideas(Vec<Idea>, Option<Checked>),
    /// The tests ran because the user asked for it.
    Tested(bool, Vec<Idea>),
    /// Something short to show, or an error.
    Say(Result<String, String>),
    /// A sign-in ended: the provider's id, what came of it, and the agent with its new tools.
    Connected(String, Result<Connected, String>, Option<Box<Ready>>),
    Cleared,
    /// Went back to an earlier message: what is left, and what to say about it.
    Back(Vec<Message>, String),
    /// The answer to a side question.
    Aside(Result<String, String>),
    Failed(String),
}

pub struct Ready {
    pub inbox: Arc<Mutex<VecDeque<String>>>,
    pub tools: Arc<touchdown_core::tools::Tools>,
    pub status: Status,
    pub sessions: Vec<Saved>,
    pub files: Vec<String>,
    /// Messages of a conversation that goes on.
    pub history: Vec<Message>,
}

pub enum Job {
    Turn(String),
    Model(String),
    /// Runs the project's own tests.
    Check,
    Undo,
    Clear,
    Shorten,
    /// Before this message; true when files go back too.
    Rewind(String, bool),
    Resume(String),
    Parallel(Vec<String>),
    Login(Login),
}

pub struct Link(pub mpsc::Sender<Msg>);

impl Ui for Link {
    fn event(&self, e: Event) {
        // Reading a large picture takes a moment, so it happens here and never holds up typing.
        let m = match e {
            Event::Picture { id, bytes } => match Picture::read(&bytes) {
                Some(p) => Msg::Picture(id, p),
                None => return,
            },
            e => Msg::Agent(e),
        };
        let _ = self.0.send(m);
    }
    fn ask(&self, q: &Question) -> Answer {
        let (tx, rx) = mpsc::channel();
        let _ = self.0.send(Msg::Ask(q.clone(), tx));
        rx.recv().unwrap_or(Answer::No(None))
    }
}

/// Shows a parallel agent as one line instead of its whole output.
struct Lane {
    to: mpsc::Sender<Msg>,
    id: u64,
    name: String,
}

impl Ui for Lane {
    fn event(&self, e: Event) {
        let text = match e {
            Event::ToolStart { title, .. } => title,
            Event::Notice(n) => n,
            Event::Thinking => "Thinking".into(),
            _ => return,
        };
        let _ = self.to.send(Msg::Agent(Event::ToolProgress { id: self.id, text }));
    }
    fn ask(&self, q: &Question) -> Answer {
        Link(self.to.clone()).ask(&Question { title: format!("{}: {}", self.name, q.title), ..q.clone() })
    }
}

fn make(router: &Arc<Router>, cancel: &Cancel, link: &Arc<Link>, o: Options) -> Result<Agent, String> {
    let root = config::project_root(&o.dir)?;
    if let Some(x) = project_extras(&root) {
        let trust = Trust(router.home());
        if !trust.has(&x.name, &x.print) {
            let q = Question {
                title: "Do you trust this project?".into(),
                detail: x.summary.join("\n"),
                reason: "It wants to do these things. Say no if you did not write or check it; everything else still works.".into(),
                can_always: false,
            };
            if link.ask(&q) == Answer::Yes {
                trust.set(&x.name, Some(&x.print))?;
            }
        }
    }
    Agent::new(router.clone(), link.clone(), cancel.clone(), o)
}

fn ready(a: &Agent) -> Ready {
    let brain = a.tools.brain.lock().unwrap();
    Ready {
        inbox: a.inbox.clone(),
        tools: a.tools.clone(),
        status: a.status(),
        sessions: Session::list(brain.dir()).into_iter().filter(|s| s.id != a.session_id()).collect(),
        files: brain.map().paths().map(String::from).collect(),
        history: a.history().to_vec(),
    }
}

fn facts(a: &Agent) -> Facts {
    let brain = a.tools.brain.lock().unwrap();
    let mut old = Session::list(brain.dir());
    old.retain(|s| s.id != a.session_id());
    Facts::new(a.root(), &brain, a.tools.check.clone(), &old)
}

/// Works out what to suggest. Git may take a moment in a big project, so nobody waits for it.
fn offer(a: &Agent, tx: &mpsc::Sender<Msg>) {
    let (f, tx) = (facts(a), tx.clone());
    std::thread::spawn(move || {
        let ideas = f.ideas();
        let _ = tx.send(Msg::Ideas(ideas, f.last.filter(|_| !f.stale)));
    });
}

pub fn spawn(router: Arc<Router>, o: Options, cancel: Cancel, tx: mpsc::Sender<Msg>) -> mpsc::Sender<Job> {
    let (jobs, rx) = mpsc::channel();
    std::thread::spawn(move || {
        let link = Arc::new(Link(tx.clone()));
        let (dir, check, save, brief) = (o.dir.clone(), o.check.clone(), o.save, o.brief);
        let mut agent = match make(&router, &cancel, &link, o) {
            Ok(a) => a,
            Err(e) => {
                let _ = tx.send(Msg::Failed(e));
                return;
            }
        };
        let _ = tx.send(Msg::Ready(ready(&agent)));
        offer(&agent, &tx);
        for job in rx {
            let answer = match job {
                Job::Turn(text) => {
                    let mut r = agent.turn(&text);
                    // Typed in the last moment of the turn, after the agent had stopped reading.
                    loop {
                        let late: Vec<String> = agent.inbox.lock().unwrap().drain(..).collect();
                        if late.is_empty() || !matches!(r, Ok(o) if o != Outcome::Stopped) {
                            late.into_iter().for_each(|l| agent.inbox.lock().unwrap().push_back(l));
                            break;
                        }
                        let _ = tx.send(Msg::Agent(Event::Steered(late.join("\n"))));
                        r = agent.turn(&late.join("\n"));
                    }
                    Msg::Done(r, agent.changed.clone())
                }
                Job::Model(m) => {
                    let old = std::mem::replace(&mut agent.choice, m);
                    match agent.target() {
                        Ok(_) => {
                            let _ = tx.send(Msg::Agent(Event::Status(agent.status())));
                            Msg::Say(Ok(format!("Using {}.", agent.status().model)))
                        }
                        Err(e) => {
                            agent.choice = old;
                            Msg::Say(Err(e))
                        }
                    }
                }
                Job::Login(l) => {
                    let mut fresh = None;
                    let r = connect::login(&router, &l, &cancel, |url| {
                        let t = format!(
                            "Continue with ChatGPT in your browser. If it did not open, use this address:\n{url}"
                        );
                        let _ = tx.send(Msg::Agent(Event::Notice(t)));
                    });
                    if r.is_ok() {
                        if l.id == "tensorfactory" && connect::is_other(&agent.choice) {
                            agent.choice = "auto".into();
                        }
                        // The tools on offer and the secrets to hide depend on the keys, so the agent
                        // starts again around the same conversation. What the user did not trust stays off.
                        let o = Options {
                            dir: dir.clone(),
                            mode: *agent.tools.mode.read().unwrap(),
                            check: check.clone(),
                            resume: Some(agent.session_id().into()),
                            save,
                            brief,
                            servers: vec![],
                        };
                        if save {
                            match Agent::new(router.clone(), link.clone(), cancel.clone(), o) {
                                Ok(mut new) => {
                                    new.choice = agent.choice.clone();
                                    new.inbox = agent.inbox.clone();
                                    new.usage = agent.usage;
                                    agent = new;
                                    // Without the history, because it is on the screen already.
                                    fresh = Some(Box::new(Ready { history: vec![], ..ready(&agent) }));
                                }
                                Err(e) => drop(tx.send(Msg::Say(Err(e)))),
                            }
                        }
                        let _ = tx.send(Msg::Agent(Event::Status(agent.status())));
                    }
                    Msg::Connected(l.id, r, fresh)
                }
                Job::Check => {
                    let ok = agent.tools.run_check().is_some_and(|r| r.0);
                    let _ = agent.tools.brain.lock().unwrap().refresh();
                    Msg::Tested(ok, facts(&agent).ideas())
                }
                Job::Undo => Msg::Say(agent.undo()),
                Job::Clear => match agent.clear() {
                    Ok(()) => {
                        let _ = tx.send(Msg::Agent(Event::Status(agent.status())));
                        offer(&agent, &tx);
                        Msg::Cleared
                    }
                    Err(e) => Msg::Say(Err(e)),
                },
                Job::Shorten => {
                    cancel.reset();
                    let r = agent.target().and_then(|t| agent.shorten(&t).map_err(|e| e.message));
                    Msg::Say(r.map(|_| {
                        "Older messages are now a short summary. /rewind still reaches all of them.".into()
                    }))
                }
                Job::Rewind(id, files) => match agent.rewind(&id, files) {
                    Ok(back) => {
                        let _ = tx.send(Msg::Agent(Event::Status(agent.status())));
                        let note = match (files, back.is_empty()) {
                            (false, _) => "Went back. The files stay as they are.".into(),
                            (_, true) => "Went back. No files had changed since then.".into(),
                            _ => format!(
                                "Went back. Restored: {}. /undo brings the changes back.",
                                back.join(", ")
                            ),
                        };
                        Msg::Back(agent.history().to_vec(), note)
                    }
                    Err(e) => Msg::Say(Err(e)),
                },
                Job::Resume(id) => {
                    let o = Options {
                        dir: dir.clone(),
                        mode: *agent.tools.mode.read().unwrap(),
                        check: check.clone(),
                        resume: Some(id),
                        save,
                        brief,
                        servers: vec![],
                    };
                    match make(&router, &cancel, &link, o) {
                        Ok(a) => {
                            agent = a;
                            Msg::Ready(ready(&agent))
                        }
                        Err(e) => Msg::Say(Err(e)),
                    }
                }
                Job::Parallel(goals) => {
                    cancel.reset();
                    Msg::Say(lanes(&router, &cancel, &tx, agent.root(), &goals))
                }
            };
            if tx.send(answer).is_err() {
                return;
            }
        }
    });
    jobs
}

fn lanes(
    router: &Arc<Router>,
    cancel: &Cancel,
    tx: &mpsc::Sender<Msg>,
    root: &std::path::Path,
    goals: &[String],
) -> Result<String, String> {
    const FIRST: u64 = 1 << 40;
    let name = |i: usize| if i < goals.len() { format!("Agent {}", i + 1) } else { "Combining".to_string() };
    let start = |i: usize, title: String| Event::ToolStart {
        id: FIRST + i as u64,
        title,
        name: "agent".into(),
        path: None,
    };
    for (i, g) in goals.iter().enumerate() {
        let _ = tx.send(Msg::Agent(start(i, format!("{} {g}", name(i)))));
    }
    let make = |i: usize| -> Arc<dyn Ui> {
        if i == goals.len() {
            let _ = tx.send(Msg::Agent(start(i, name(i))));
        }
        Arc::new(Lane { to: tx.clone(), id: FIRST + i as u64, name: name(i) })
    };
    let r = parallel::run(router.clone(), &make, cancel, root, goals);
    for i in 0..=goals.len() {
        let (ok, summary) = match &r {
            Ok(r) => match r.pieces.get(i) {
                Some(p) => describe(p),
                None if r.pieces.iter().any(|p| p.changed && p.left_on.is_none()) => {
                    (r.check != Some(false), "merged".into())
                }
                None => continue,
            },
            Err(_) => (false, "stopped".into()),
        };
        let title = goals.get(i).map_or(name(i), |g| format!("{} {g}", name(i)));
        let _ = tx.send(Msg::Agent(Event::ToolEnd {
            id: FIRST + i as u64,
            title,
            ok,
            summary,
            diff: vec![],
            output: String::new(),
            change: None,
        }));
    }
    let r = r?;
    if r.placed {
        return Ok("The combined work is in your project as new commits.".into());
    }
    match r.branch {
        Some(b) => Err(format!(
            "The combined work was not placed in your folder{}. It is on the branch {b}.",
            if r.check == Some(false) { " because its check fails" } else { "" }
        )),
        None => Err("Nothing was merged.".into()),
    }
}

/// One finished piece of parallel work, in a few words.
pub fn describe(p: &parallel::Piece) -> (bool, String) {
    let (ok, mut text) = match &p.result {
        Ok(Outcome::Passed) => (true, "check passed".to_string()),
        Ok(Outcome::Finished) => (true, "finished".into()),
        Ok(Outcome::Failing) => (false, "its check still fails".into()),
        Ok(Outcome::Stopped) => (false, "stopped".into()),
        Err(e) => (false, e.clone()),
    };
    if let Some(b) = &p.left_on {
        text += &format!("; not merged, kept on {b}");
    } else if !p.changed {
        text += ", no changes";
    }
    (ok && p.left_on.is_none(), text)
}

pub fn next_mode(m: Mode) -> Mode {
    m.next()
}
