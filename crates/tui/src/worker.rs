//! Runs the agent on its own thread, so typing is never held up.

use crate::TermEvent;
use crate::picture::Picture;
use std::collections::VecDeque;
use std::path::Path;
use std::sync::{Arc, Mutex, mpsc};
use touchdown_core::connect::{self, Connected, Login};
use touchdown_core::fetch::Found;
use touchdown_core::ideas::{Facts, Idea};
use touchdown_core::results::Checked;
use touchdown_core::session::{Saved, Session};
use touchdown_core::trust::{Trust, project_extras};
use touchdown_core::ui::Status;
use touchdown_core::{
    Agent, Answer, Event, Home, Mode, Options, Outcome, Question, Router, Ui, config, parallel,
};
use touchdown_models::{Cancel, Message};

pub enum Msg {
    Term(TermEvent),
    Agent(Event),
    Ask(Question, mpsc::Sender<Answer>),
    Ready(Ready),
    /// The picture that a tool made, already small. A helper's comes with its place in the crew.
    Picture(Option<usize>, u64, Picture),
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
    /// Skills behind a link, to choose from.
    Found(Result<Found, String>),
    /// Whether the user turned on what the project brings.
    Trusted(Result<bool, String>),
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
    /// Go on without a new message.
    GoOn,
    /// Before this message; true when files go back too.
    Rewind(String, bool),
    Resume(String),
    Login(Login),
}

pub struct Link(pub mpsc::Sender<Msg>);

impl Ui for Link {
    fn event(&self, e: Event) {
        // Reading a large picture takes a moment, so it happens here and never holds up typing.
        let (from, inner) = match &e {
            Event::Member(i, e) => (Some(*i), &**e),
            e => (None, e),
        };
        let m = match inner {
            Event::Picture { id, bytes } => match Picture::read(bytes) {
                Some(p) => Msg::Picture(from, *id, p),
                None => return,
            },
            _ => Msg::Agent(e),
        };
        let _ = self.0.send(m);
    }
    fn ask(&self, q: &Question) -> Answer {
        let (tx, rx) = mpsc::channel();
        let _ = self.0.send(Msg::Ask(q.clone(), tx));
        rx.recv().unwrap_or(Answer::No(None))
    }
}

fn make(router: &Arc<Router>, cancel: &Cancel, link: &Arc<Link>, o: Options) -> Result<Agent, String> {
    let root = config::project_root(&o.dir)?;
    trust(router.home(), &root, &**link)?;
    Agent::new(router.clone(), link.clone(), cancel.clone(), o)
}

/// Asks once for exactly what the project brings now. True when it is on.
pub fn trust(home: &Home, root: &Path, ui: &dyn Ui) -> Result<bool, String> {
    if let Some(x) = project_extras(root) {
        let trust = Trust(home);
        if !trust.has(&x.name, &x.print) {
            let q = Question {
                title: "Do you trust this project?".into(),
                detail: x.summary.join("\n"),
                reason: "It wants to do these things. Say no if you did not write or check it; everything else still works.".into(),
                can_always: false,
                from: None,
            };
            if ui.ask(&q) != Answer::Yes {
                return Ok(false);
            }
            trust.set(&x.name, Some(&x.print))?;
        }
    }
    Ok(true)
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
    Facts::new(a.root(), &brain, a.tools.check.clone().filter(|_| !a.tools.builds), &old)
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
                job @ (Job::Turn(_) | Job::GoOn) => {
                    let mut r = match &job {
                        Job::Turn(text) => agent.turn(text),
                        _ => agent.go_on(),
                    };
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
                            mode: *agent.tools.mode.read().unwrap(),
                            check: check.clone(),
                            resume: Some(agent.session_id().into()),
                            save,
                            brief,
                            ..Options::new(&dir)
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
                    let ok = agent.tools.run_check().is_some_and(|c| c.ok);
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
                        mode: *agent.tools.mode.read().unwrap(),
                        check: check.clone(),
                        resume: Some(id),
                        save,
                        brief,
                        ..Options::new(&dir)
                    };
                    match make(&router, &cancel, &link, o) {
                        Ok(a) => {
                            agent = a;
                            Msg::Ready(ready(&agent))
                        }
                        Err(e) => Msg::Say(Err(e)),
                    }
                }
            };
            if tx.send(answer).is_err() {
                return;
            }
        }
    });
    jobs
}

/// One finished piece of parallel work, in a few words.
pub fn describe(p: &parallel::Piece) -> (bool, String) {
    p.words()
}

pub fn next_mode(m: Mode) -> Mode {
    m.next()
}
