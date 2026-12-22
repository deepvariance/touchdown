use crate::input::Input;
use crate::logo;
use crate::markdown::Markdown;
use crate::picture::{self, Picture};
use crate::screen::Screen;
use crate::style::*;
use crate::worker::{self, Job, Msg, Ready};
use crossterm::event::{
    Event as Term, KeyCode, KeyEvent, KeyEventKind, KeyModifiers, MouseButton, MouseEvent, MouseEventKind,
};
use std::io::Write;
use std::sync::{Arc, mpsc};
use std::time::{Duration, Instant};
use touchdown_core::agent::{breakdown, side_question};
use touchdown_core::config::Presets;
use touchdown_core::connect::{self, Connected, Field, Login};
use touchdown_core::diff::{Change, DiffLine};
use touchdown_core::session::Session;
use touchdown_core::ui::Status;
use touchdown_core::{Answer, Config, Event, Mode, Options, Outcome, Question, Router};
use touchdown_models::catalog::dollars;
use touchdown_models::{Cancel, Kind, Message};

const COMMANDS: &[(&str, &str)] = &[
    ("/model", "switch model"),
    ("/login", "add a provider or key, or web search"),
    ("/undo", "take back the last change"),
    ("/rewind", "go back to an earlier message (esc esc)"),
    ("/btw", "ask something on the side: /btw why this file?"),
    ("/clear", "start a new conversation"),
    ("/resume", "open an earlier conversation"),
    ("/parallel", "several agents at once: /parallel one task | another task"),
    ("/mode", "auto, ask or plan (shift+tab)"),
    ("/cost", "tokens and money used"),
    ("/context", "what fills the model's memory"),
    ("/compact", "shorten a long conversation"),
    ("/skills", "list skills"),
    ("/brain", "what is remembered about this project"),
    ("/help", "keys and commands"),
    ("/quit", "leave"),
];

const SPINNER: [&str; 8] = ["⣾", "⣽", "⣻", "⢿", "⡿", "⣟", "⣯", "⣷"];

struct Running {
    id: u64,
    title: String,
    note: String,
    since: Instant,
    /// What it looks like, for pictures and videos.
    making: Option<Making>,
}

struct Making {
    what: &'static str,
    prompt: String,
    shape: f64,
    label: String,
    done: Option<Picture>,
}

#[derive(Default)]
struct Opening {
    place: String,
    /// Started with a task: one line instead of the logo.
    short: bool,
}

struct Asking {
    q: Question,
    reply: mpsc::Sender<Answer>,
    since: Instant,
    /// The user said no and is writing why.
    why: Option<Input>,
}

enum Pick {
    Model,
    Provider,
    Session,
    /// An earlier message to go back to.
    Point,
    /// What goes back with that message: its id and text.
    Back(String, String),
}

struct Picker {
    what: Pick,
    /// Value and label.
    all: Vec<(String, String)>,
    filter: String,
    at: usize,
}

impl Picker {
    fn shown(&self) -> Vec<&(String, String)> {
        let words: Vec<String> = self.filter.to_lowercase().split_whitespace().map(String::from).collect();
        self.all
            .iter()
            .filter(|(v, l)| {
                let t = format!("{v} {l}").to_lowercase();
                words.iter().all(|w| t.contains(w))
            })
            .collect()
    }
}

/// Signing in: one line to fill in after another. Keys never reach the conversation or the input history.
struct Form {
    login: Login,
    /// What is still missing; the first one is being typed.
    left: Vec<Field>,
    input: Input,
    /// What was wrong with the last answer.
    wrong: String,
}

pub struct App<W: Write> {
    screen: Screen<W>,
    router: Arc<Router>,
    tx: mpsc::Sender<Msg>,
    jobs: Option<mpsc::Sender<Job>>,
    options: Option<Options>,
    /// The start screen; it stays at the top of the conversation.
    opening: Opening,
    cancel: Cancel,
    ready: Option<Ready>,
    status: Status,
    mode: Mode,
    input: Input,
    /// Sent before the agent was ready.
    waiting: Vec<String>,
    queued: Vec<String>,
    busy: Option<Instant>,
    activity: String,
    running: Vec<Running>,
    /// A finished picture that is still coming out of the dots.
    revealing: Option<(Picture, Instant)>,
    text: String,
    markdown: Markdown,
    first_text: bool,
    asking: Vec<Asking>,
    picker: Option<Picker>,
    form: Option<Form>,
    suggest: usize,
    frame: usize,
    leaving: Option<Instant>,
    /// Esc was pressed once with nothing to stop.
    back: Option<Instant>,
    /// Text was just put on the clipboard.
    copied: Option<Instant>,
    spent_before: f64,
    failed: Option<String>,
    pub quit: bool,
}

impl<W: Write> App<W> {
    pub fn new(
        out: W,
        size: (u16, u16),
        router: Arc<Router>,
        options: Options,
        tx: mpsc::Sender<Msg>,
    ) -> Self {
        let mode = options.mode;
        App {
            screen: Screen::new(out, size),
            router,
            tx,
            jobs: None,
            options: Some(options),
            opening: Opening::default(),
            cancel: Cancel::default(),
            ready: None,
            status: Status::default(),
            mode,
            input: Input::default(),
            waiting: vec![],
            queued: vec![],
            busy: None,
            activity: String::new(),
            running: vec![],
            revealing: None,
            text: String::new(),
            markdown: Markdown::default(),
            first_text: true,
            asking: vec![],
            picker: None,
            form: None,
            suggest: 0,
            frame: 0,
            leaving: None,
            back: None,
            copied: None,
            spent_before: 0.0,
            failed: None,
            quit: false,
        }
    }

    pub fn start(&mut self, first: Option<String>) {
        let o = self.options.take().expect("started once");
        let place = o.dir.canonicalize().unwrap_or(o.dir.clone());
        let place = clean(&place.display().to_string());
        let place = match std::env::var("HOME") {
            Ok(h) if place == h => "~".into(),
            Ok(h) if h.len() > 1 && place.starts_with(&format!("{h}/")) => format!("~{}", &place[h.len()..]),
            _ => place,
        };
        self.opening = Opening { place, short: first.is_some() };
        self.draw();
        self.jobs = Some(worker::spawn(self.router.clone(), o, self.cancel.clone(), self.tx.clone()));
        if let Some(f) = first {
            self.submit(f);
            self.draw();
        }
    }

    pub fn is_moving(&self) -> bool {
        self.busy.is_some()
            || self.ready.is_none()
            || self.leaving.is_some()
            || self.back.is_some()
            || self.revealing.is_some()
            || self.copied.is_some()
    }

    /// How long to wait for news before moving what moves. An idle app sleeps.
    pub fn pace(&self) -> Duration {
        let drawing = self.revealing.is_some() || self.running.iter().any(|r| r.making.is_some());
        Duration::from_millis(if drawing {
            60
        } else if self.is_moving() {
            100
        } else {
            60_000
        })
    }

    pub fn tick(&mut self) {
        self.frame += 1;
        if self.leaving.is_some_and(|t| t.elapsed() > Duration::from_secs(2)) {
            self.leaving = None;
        }
        if self.back.is_some_and(|t| t.elapsed() > Duration::from_secs(2)) {
            self.back = None;
        }
        if self.copied.is_some_and(|t| t.elapsed() > Duration::from_secs(2)) {
            self.copied = None;
        }
        if self.revealing.as_ref().is_some_and(|(_, t)| t.elapsed() >= picture::REVEAL) {
            self.settle();
        }
    }

    pub fn leave(&mut self) {
        self.cancel.stop();
        if self.revealing.is_some() {
            self.settle();
        }
        self.flush_text();
        let last = (self.status.spent > 0.0).then(|| {
            dim(&format!(
                "Used {} this session. Continue later with: touchdown resume",
                dollars(self.status.spent)
            ))
        });
        self.screen.finish(self.failed.take().map(|e| red(&e)).or(last));
    }

    // ---- start screen -----------------------------------------------------------------------

    /// The logo dives over its goal line; the facts about this project stand behind it.
    fn opening(&self, o: &Opening) -> Vec<String> {
        let (cols, rows) = (self.screen.cols, self.screen.rows);
        let name = format!("{} {}", bold("Touchdown"), dim(env!("CARGO_PKG_VERSION")));
        let art: &[&str] = match () {
            _ if o.short => &[],
            _ if cols >= 56 && rows >= 15 => &logo::LOGO,
            _ => &[],
        };
        if art.is_empty() {
            let line = format!("  {} {name}  {}", accent("┃"), dim(&o.place));
            return vec![String::new(), fit(&line, cols - 1), String::new()];
        }
        let wide = art.iter().map(|l| width(l)).max().unwrap_or(0);
        let room = cols.saturating_sub(wide + 16);
        let model = match &self.ready {
            Some(r) => clean(&r.status.model),
            None => clean(&self.router.config.read().unwrap().model),
        };
        let goal = match &self.ready {
            None => dim("reading the project"),
            Some(r) => match r.tools.check.as_deref() {
                Some(c) => format!("{} {}", clean(c).replace('\n', " "), dim("passes")),
                None => dim("no tests found"),
            },
        };
        // The end of a path says more than its start.
        let long = o.place.chars().count().saturating_sub(room);
        let place = match long {
            0 => o.place.clone(),
            n => format!("…{}", o.place.chars().skip(n + 1).collect::<String>()),
        };
        let facts = [
            name,
            dim("Code. Test. Fix. Score."),
            String::new(),
            format!("{} {place}", dim("project")),
            format!("{}   {}", dim("model"), fit(&model, room)),
            format!("{}    {}", dim("goal"), fit(&goal, room)),
        ];
        let top = art.len() - facts.len();
        let mut out = vec![String::new()];
        for (i, l) in art.iter().enumerate() {
            let fact = i.checked_sub(top).and_then(|i| facts.get(i)).filter(|f| !f.is_empty());
            out.push(match fact {
                Some(f) => format!("  {}{}{f}", accent(l), " ".repeat(wide + 2 - width(l))),
                None => format!("  {}", accent(l)),
            });
        }
        out.push(String::new());
        out
    }

    /// A finished picture joins the conversation, before anything newer.
    fn settle(&mut self) {
        if let Some((p, _)) = self.revealing.take() {
            self.screen.add(move |cols, rows| {
                let size = picture::room(p.shape(), cols, rows);
                p.lines(size, 1.0, 0.0).iter().map(|l| format!("  {l}")).collect()
            });
            self.screen.gap();
        }
    }

    // ---- output -----------------------------------------------------------------------------

    fn block(&mut self, first: &str, text: &str) {
        self.settle();
        self.screen.text(first, text);
    }

    fn say(&mut self, text: &str) {
        self.block("  ", text);
        self.screen.gap();
    }

    fn text_line(&mut self, l: &str) {
        let shown = self.markdown.line(l);
        if shown.is_empty() && self.first_text {
            return;
        }
        let lead =
            if std::mem::take(&mut self.first_text) { format!("{} ", accent("•")) } else { "  ".into() };
        self.block(&lead, &shown);
    }

    fn add_text(&mut self, t: &str) {
        self.text += &clean(t);
        while let Some(i) = self.text.find('\n') {
            let line: String = self.text.drain(..=i).collect();
            self.text_line(line.trim_end());
        }
    }

    fn flush_text(&mut self) {
        let rest = std::mem::take(&mut self.text);
        if !rest.trim().is_empty() {
            self.text_line(rest.trim_end());
        }
        if !std::mem::replace(&mut self.first_text, true) {
            self.screen.gap();
        }
        self.markdown = Markdown::default();
    }

    fn show_user(&mut self, t: &str) {
        self.flush_text();
        self.block(&format!("{} ", bold("›")), &clean(t).lines().map(bold).collect::<Vec<_>>().join("\n"));
        self.screen.gap();
    }

    /// Writes a conversation from before onto the screen.
    fn replay(&mut self, history: &[Message]) {
        let Some(tools) = self.ready.as_ref().map(|r| r.tools.clone()) else { return };
        for (i, m) in history.iter().enumerate() {
            match m {
                Message::User { text, .. } if text.starts_with("(Summary of") => {
                    self.say(&dim("Earlier messages are kept as a short summary."));
                }
                // Notes that Touchdown wrote for the model.
                Message::User { text, .. }
                    if ["(Automatic", "(From the user's hook", "(The ", "(Your answer"]
                        .iter()
                        .any(|s| text.starts_with(s)) => {}
                Message::User { text, .. } => {
                    let own = text.split("\n\n<file path=").next().unwrap_or(text);
                    let own = own.split("\n\n(Added by the user's hooks.)").next().unwrap_or(own);
                    self.show_user(own);
                }
                Message::Assistant { text, calls, .. } => {
                    self.add_text(text);
                    self.flush_text();
                    for c in calls {
                        let args = serde_json::from_str(&c.arguments).unwrap_or_default();
                        let title = clean(&tools.title(&c.name, &args));
                        let ok = !history[i..].iter().any(|m| {
                            matches!(m, Message::Tool { id, text, .. } if *id == c.id && text.starts_with("Error:"))
                        });
                        let mark = if ok { accent("•") } else { red("•") };
                        let (verb, rest) = title.split_once(' ').unwrap_or((&title, ""));
                        let line = format!("{mark} {} {rest}", bold(verb));
                        self.screen.add(move |cols, _| vec![fit(&line, cols - 1)]);
                    }
                    let last = !matches!(history.get(i + 1), Some(Message::Tool { .. }));
                    if !calls.is_empty() && last {
                        self.screen.gap();
                    }
                }
                Message::Tool { .. } => {
                    let next = history.get(i + 1);
                    let more = matches!(next, Some(Message::Tool { .. }))
                        || matches!(next, Some(Message::Assistant { text, calls, .. }) if text.is_empty() && !calls.is_empty());
                    if !more {
                        self.screen.gap();
                    }
                }
            }
        }
    }

    /// The saved conversation, also while the agent is adding to it.
    fn saved(&self) -> Option<(std::path::PathBuf, String)> {
        let r = self.ready.as_ref()?;
        let dir = r.tools.brain.lock().unwrap().dir().to_path_buf();
        Some((dir, self.status.session.clone()))
    }

    // ---- messages ---------------------------------------------------------------------------

    pub fn handle(&mut self, m: Msg) {
        match m {
            Msg::Term(e) => self.term(e),
            Msg::Agent(e) => self.agent(e),
            Msg::Ask(q, reply) => {
                self.asking.push(Asking { q, reply, since: Instant::now(), why: None });
                self.bell(5);
            }
            Msg::Picture(id, p) => {
                if let Some(m) = self.running.iter_mut().find(|r| r.id == id).and_then(|r| r.making.as_mut())
                {
                    m.done = Some(p);
                }
            }
            Msg::Ready(r) => {
                self.status = r.status.clone();
                let mut r = r;
                let history = std::mem::take(&mut r.history);
                self.ready = Some(r);
                self.busy = None;
                self.settle();
                if !history.is_empty() {
                    self.screen.clear();
                    self.replay(&history);
                    self.say(&dim("The conversation goes on here."));
                }
                for t in std::mem::take(&mut self.waiting) {
                    self.submit(t);
                }
            }
            Msg::Done(r) => self.done(r),
            Msg::Say(r) => {
                self.end_work();
                match r {
                    Ok(s) => self.say(&clean(&s)),
                    Err(e) => self.say(&red(&here(&e))),
                }
            }
            Msg::Connected(id, r, fresh) => {
                if let Some(f) = fresh {
                    self.status = f.status.clone();
                    self.ready = Some(*f);
                }
                self.connected(&id, r);
            }
            Msg::Cleared => {
                self.end_work();
                self.screen.clear();
            }
            Msg::Back(history, note) => {
                self.end_work();
                self.screen.clear();
                self.replay(&history);
                self.say(&dim(&clean(&note)));
            }
            Msg::Aside(r) => {
                self.flush_text();
                match r {
                    Ok(t) => {
                        self.block("  ", &dim("On the side:"));
                        for l in clean(&t).lines() {
                            let l = self.markdown.line(l);
                            self.block("  ", &l);
                        }
                        self.markdown = Markdown::default();
                        self.screen.gap();
                    }
                    Err(e) => self.say(&red(&clean(&e))),
                }
            }
            Msg::Failed(e) => {
                // Shown after leaving, because the page goes away with the app.
                self.failed = Some(clean(&e));
                self.quit = true;
            }
        }
    }

    fn bell(&mut self, after: u64) {
        // Only when the user has probably looked away.
        if self.busy.is_some_and(|b| b.elapsed().as_secs() >= after) {
            let _ = std::io::stderr().write_all(b"\x07");
        }
    }

    fn end_work(&mut self) {
        self.flush_text();
        self.busy = None;
        self.running.clear();
        self.activity.clear();
    }

    fn done(&mut self, r: Result<Outcome, String>) {
        self.bell(30);
        let took = self.busy.map_or(0, |b| b.elapsed().as_secs());
        self.end_work();
        let cost = self.status.spent - self.spent_before;
        let priced = self.status.price_known && !self.status.plan;
        let bill = if priced { format!(" · {}", dollars(cost)) } else { String::new() };
        let line = match r {
            Ok(Outcome::Passed) => {
                format!("{} {}", green("✓ Touchdown! Check passed"), dim(&format!("· {}{bill}", time(took))))
            }
            Ok(Outcome::Finished) => dim(&format!("Done · {}{bill}", time(took))),
            Ok(Outcome::Failing) => {
                format!("{} {}", yellow("The check still fails"), dim(&format!("· {}{bill}", time(took))))
            }
            Ok(Outcome::Stopped) => dim(&format!("Stopped · {}{bill}", time(took))),
            Err(e) => red(&here(&e)),
        };
        self.say(&line);
        self.unread();
        self.queued.clear();
    }

    fn unread(&mut self) {
        // Anything typed but never read goes back to the box instead of being lost.
        if let Some(rd) = &self.ready {
            let left: Vec<String> = rd.inbox.lock().unwrap().drain(..).collect();
            if !left.is_empty() && self.input.text.is_empty() {
                self.input.set(&left.join("\n"));
                self.queued.clear();
            }
        }
    }

    fn agent(&mut self, e: Event) {
        match e {
            Event::Text(t) => {
                self.activity = "Writing".into();
                self.add_text(&t)
            }
            Event::TextEnd => self.flush_text(),
            Event::Thinking => self.activity = "Thinking".into(),
            Event::Writing(tool) => {
                self.activity = match tool.as_str() {
                    "edit_file" | "write_file" => "Writing code",
                    "shell" => "Preparing a command",
                    _ => "Working",
                }
                .into();
            }
            Event::ToolStart { id, title, .. } => {
                self.flush_text();
                self.running.push(Running {
                    id,
                    title: clean(&title),
                    note: String::new(),
                    since: Instant::now(),
                    making: None,
                });
            }
            Event::ToolProgress { id, text } => {
                if let Some(r) = self.running.iter_mut().find(|r| r.id == id) {
                    r.note = clean(&text);
                }
            }
            Event::Making { id, what, prompt, shape, label } => {
                if let Some(r) = self.running.iter_mut().find(|r| r.id == id) {
                    let prompt = clean(&prompt).replace('\n', " ");
                    r.making = Some(Making { what, prompt, shape, label, done: None });
                }
            }
            // Arrives as `Msg::Picture`, made small on the way.
            Event::Picture { .. } => {}
            Event::ToolEnd { id, title, ok, summary, diff, .. } => {
                self.settle();
                let at = self.running.iter().position(|r| r.id == id);
                let made = at.map(|i| self.running.remove(i)).and_then(|r| r.making?.done);
                self.activity = "Thinking".into();
                let mark = if ok { accent("•") } else { red("•") };
                let (verb, rest) = title.split_once(' ').unwrap_or((&title, ""));
                let (verb, rest) = (bold(&clean(verb)), clean(rest));
                let summary = clean(&summary);
                let is_check = title.starts_with("Check");
                let changed = !diff.is_empty();
                self.screen.add(move |cols, _| {
                    let room = cols.saturating_sub(4);
                    let all = format!("{verb} {rest}");
                    // A failure's reason matters more than keeping it on one line.
                    let mut lines = if ok || width(&all) + width(&summary) + 2 <= room {
                        let left = fit(&all, room.saturating_sub(width(&summary) + 2).max(20));
                        vec![format!("{mark} {left}  {}", if ok { dim(&summary) } else { red(&summary) })]
                    } else {
                        let reason = wrap(&summary, room).into_iter().map(|l| format!("  {}", red(&l)));
                        std::iter::once(format!("{mark} {all}")).chain(reason).collect()
                    };
                    lines.extend(diff_lines(&diff, 24, room));
                    lines
                });
                self.revealing = made.map(|p| (p, Instant::now()));
                if changed || self.running.is_empty() && is_check {
                    self.screen.gap();
                }
            }
            Event::Retry(why) => {
                self.text.clear();
                self.first_text = true;
                self.activity = clean(&why);
            }
            Event::Notice(n) => {
                self.flush_text();
                self.say(&dim(&clean(&n)));
            }
            Event::Status(s) => self.status = s,
            Event::Steered(t) => {
                self.queued.retain(|q| !t.contains(q.as_str()));
                self.show_user(&t);
            }
        }
    }

    // ---- commands ---------------------------------------------------------------------------

    fn send(&mut self, job: Job, activity: &str) {
        self.busy = Some(Instant::now());
        self.activity = activity.into();
        self.spent_before = self.status.spent;
        // Cleared here, not on the worker, so a stop pressed right after sending is kept.
        self.cancel.reset();
        if let Some(j) = &self.jobs {
            let _ = j.send(job);
        }
    }

    fn submit(&mut self, text: String) {
        let text = text.trim().to_string();
        if text.is_empty() {
            return;
        }
        self.screen.up = 0;
        if let Some(c) =
            text.strip_prefix('/').filter(|c| !c.split_whitespace().next().unwrap_or("").contains('/'))
        {
            let (name, args) = c.split_once(char::is_whitespace).unwrap_or((c, ""));
            return self.command(name, args.trim());
        }
        let Some(r) = &self.ready else {
            self.waiting.push(text);
            return;
        };
        if self.busy.is_some() {
            r.inbox.lock().unwrap().push_back(text.clone());
            self.queued.push(text);
            return;
        }
        self.show_user(&text);
        self.send(Job::Turn(text), "Thinking");
    }

    fn command(&mut self, name: &str, args: &str) {
        if matches!(name, "quit" | "exit" | "q") {
            self.quit = true;
            return;
        }
        if self.ready.is_none() {
            self.waiting.push(format!("/{name} {args}"));
            return;
        }
        let while_busy = matches!(name, "help" | "cost" | "mode" | "skills" | "brain" | "btw" | "context");
        if self.busy.is_some() && !while_busy {
            return self.say(&dim("Wait for the current work, or press Esc to stop it."));
        }
        match name {
            "help" => {
                let mut t = String::new();
                for (c, d) in COMMANDS {
                    t += &format!("{} {}\n", code(&format!("{c:<11}")), d);
                }
                t += "\nEnter sends, Alt+Enter or \\ then Enter adds a line. Esc stops. Shift+Tab changes the mode.\n@file adds a file or picture. You can type while it works; it reads your message at the next step.\nScroll with the mouse wheel or Page Up and Page Down. Mark text with the mouse to copy it.";
                self.say(&t);
            }
            "model" if args.is_empty() => self.pick_model(),
            "model" => self.use_model(args),
            "login" | "connect" => match args.split_whitespace().next() {
                Some(id) => self.login(&id.to_lowercase()),
                None => self.pick_provider(),
            },
            "undo" => self.send(Job::Undo, "Undoing"),
            "rewind" => self.pick_point(),
            "btw" if args.is_empty() => {
                self.say(&dim("Write the question after it: /btw why is this file so long?"))
            }
            "btw" => {
                self.flush_text();
                self.block("  ", &dim(&format!("/btw {}", clean(args))));
                self.screen.gap();
                let (tools, s) = (self.ready.as_ref().unwrap().tools.clone(), self.status.clone());
                let (tx, q) = (self.tx.clone(), args.to_string());
                std::thread::spawn(move || {
                    let r = side_question(&tools, &s.choice, &s.session, &q, &Cancel::default());
                    let _ = tx.send(Msg::Aside(r));
                });
            }
            "context" => {
                let t = self.context();
                self.say(&t);
            }
            "clear" | "new" => self.send(Job::Clear, ""),
            "compact" => self.send(Job::Shorten, "Shortening"),
            "resume" => {
                let all: Vec<(String, String)> = self
                    .ready
                    .as_ref()
                    .unwrap()
                    .sessions
                    .iter()
                    .map(|s| (s.id.clone(), format!("{:<9} {}", ago(s.time), clean(&s.title))))
                    .collect();
                if all.is_empty() {
                    return self.say(&dim("There are no earlier conversations here."));
                }
                self.picker = Some(Picker { what: Pick::Session, all, filter: args.into(), at: 0 });
            }
            "parallel" => {
                let goals: Vec<String> =
                    args.split('|').map(|g| g.trim().to_string()).filter(|g| !g.is_empty()).collect();
                if goals.len() < 2 {
                    return self.say(&dim(
                        "Give at least two tasks: /parallel add tests for login | fix the footer on phones",
                    ));
                }
                self.show_user(&format!("/parallel {args}"));
                self.send(Job::Parallel(goals), "Working in parallel");
            }
            "mode" => {
                let m = match args {
                    "auto" => Mode::Auto,
                    "ask" => Mode::Ask,
                    "plan" => Mode::Plan,
                    _ => worker::next_mode(self.mode),
                };
                self.set_mode(m);
                self.say(&dim(match m {
                    Mode::Auto => "Auto: works alone; risky steps are checked by a second model.",
                    Mode::Ask => "Ask: you approve every change.",
                    Mode::Plan => "Plan: reads and plans, changes nothing.",
                }));
            }
            "cost" => {
                let s = &self.status;
                let cached = (s.cached * 100).checked_div(s.input).unwrap_or(0);
                let t = format!(
                    "Used {}{} · {} tokens in ({cached}% from cache) · {} out",
                    dollars(self.router.spent()),
                    match (s.price_known, s.plan) {
                        (_, true) =>
                            " (this model uses your ChatGPT plan: https://chatgpt.com/settings/usage)",
                        (true, _) => "",
                        _ => " (plus models without a known price)",
                    },
                    count(s.input),
                    count(s.output)
                );
                self.say(&t);
            }
            "skills" => {
                let t: Vec<String> = self
                    .ready
                    .as_ref()
                    .unwrap()
                    .tools
                    .skills
                    .iter()
                    .map(|s| format!("{} {}", code(&format!("/{}", clean(&s.name))), clean(&s.description)))
                    .collect();
                self.say(&if t.is_empty() {
                    dim("No skills yet. Put a folder with a SKILL.md in ~/.config/touchdown/skills.")
                } else {
                    t.join("\n")
                });
            }
            "brain" => {
                let t = {
                    let tools = &self.ready.as_ref().unwrap().tools;
                    // The agent may be using it; a list is not worth waiting for.
                    match tools.brain.try_lock() {
                        Ok(b) => {
                            let notes = b.notes();
                            let list = if notes.is_empty() {
                                "Nothing remembered yet.".into()
                            } else {
                                notes.iter().map(|n| format!("- {}", clean(n))).collect::<Vec<_>>().join("\n")
                            };
                            format!(
                                "{} files mapped. Edit notes in {}\n{list}",
                                b.map().len(),
                                b.dir().join("notes.md").display()
                            )
                        }
                        Err(_) => "Busy; try again in a moment.".into(),
                    }
                };
                self.say(&t);
            }
            _ => {
                let known = self.ready.as_ref().unwrap().tools.skills.iter().any(|s| s.name == name);
                if known {
                    let t = format!("Use the skill `{name}`. {args}");
                    self.show_user(&format!("/{name} {args}"));
                    self.send(Job::Turn(t), "Thinking");
                } else {
                    self.say(&dim(&format!("There is no command /{}. Try /help.", clean(name))));
                }
            }
        }
    }

    /// A bar for each part of what the model gets with every request.
    fn context(&self) -> String {
        let Some((dir, id)) = self.saved() else { return String::new() };
        let (system, history) = Session::read(&dir, &id).unwrap_or_default();
        let parts = breakdown(&system, &history, &self.ready.as_ref().unwrap().tools.specs);
        let all: usize = parts.iter().map(|p| p.1).sum();
        let size = self.status.context_size.max(1) as usize;
        let mut t = format!(
            "About {} of {} tokens, {}% full\n",
            count(all as u64),
            count(size as u64),
            all * 100 / size
        );
        let most = parts.iter().map(|p| p.1).max().unwrap_or(1).max(1);
        for (name, n) in parts.iter().filter(|p| p.1 > 0) {
            let bar = "█".repeat((n * 20).div_ceil(most));
            t += &format!("{name:<22} {} {}\n", accent(&format!("{bar:<20}")), dim(&count(*n as u64)));
        }
        t + &dim("Estimates. /compact makes room; it also happens by itself.")
    }

    fn pick_point(&mut self) {
        let points = self.saved().map(|(dir, id)| Session::points(&dir, &id)).unwrap_or_default();
        if points.is_empty() {
            return self.say(&dim("There is no earlier message to go back to."));
        }
        // The newest is the most likely one, so it comes first.
        let all = points.into_iter().rev();
        let all = all.map(|p| (p.id, clean(&p.text).replace('\n', " "))).collect();
        self.picker = Some(Picker { what: Pick::Point, all, filter: String::new(), at: 0 });
    }

    fn set_mode(&mut self, m: Mode) {
        self.mode = m;
        if let Some(r) = &self.ready {
            *r.tools.mode.write().unwrap() = m;
        }
    }

    fn pick_model(&mut self) {
        let mut all = vec![];
        for (n, d) in [
            ("auto", "balanced, and the best model when stuck"),
            ("fast", "lowest price, often slower"),
            ("balanced", "everyday work"),
            ("best", "hard problems"),
        ] {
            // Without a TensorFactory key these would only fail.
            let Ok(t) = self.router.target(n, touchdown_core::router::Level::Balanced) else { continue };
            all.push((n.to_string(), format!("{n:<44} {}", dim(&format!("{d} · {}", clean(&t.name()))))));
        }
        if !all.is_empty()
            && let Ok(c) = self.router.catalog()
        {
            for m in c.of(Kind::Language).filter(|m| m.available && m.tools) {
                all.push((m.id.clone(), format!("{:<44} {}", clean(&m.id), dim(&m.price_text))));
            }
            let presets = self.router.config.read().unwrap().presets.clone();
            for m in c.models.iter().filter(|m| m.available) {
                if let Some((slot, use_for)) = presets.clone().slot(m.kind, &m.id) {
                    let now = if *slot == m.id { " · in use" } else { "" };
                    let about = dim(&format!("{use_for} · {}{now}", m.price_text));
                    all.push((m.id.clone(), format!("{:<44} {about}", clean(&m.id))));
                }
            }
        }
        for id in self.router.connected() {
            if let Ok(c) = self.router.other_catalog(&id) {
                all.extend(
                    c.models.iter().map(|m| (format!("{id}:{}", m.id), clean(&format!("{id}:{}", m.id)))),
                );
            }
        }
        self.picker = Some(Picker { what: Pick::Model, all, filter: String::new(), at: 0 });
    }

    fn pick_provider(&mut self) {
        let ready = self.router.connected();
        let home = self.router.home();
        let about = |id: &str, about: &str| match connect::key_from_env(id) {
            Some((var, _)) => format!("key found in {var}"),
            None if ready.iter().any(|r| r == id) || home.key(id, None).is_some() => "connected".into(),
            None => about.to_string(),
        };
        let line = |name: &str, about: String| format!("{name:<16} {}", dim(&about));
        let mut all: Vec<(String, String)> = connect::PROVIDERS
            .iter()
            .map(|(id, name, what, _)| (id.to_string(), line(name, about(id, what))))
            .collect();
        all.extend(touchdown_models::web::SEARCH.iter().map(|(id, ..)| {
            let what = if *id == "searxng" { "web search on your own server" } else { "web search" };
            (id.to_string(), line(id, about(id, what)))
        }));
        self.picker = Some(Picker { what: Pick::Provider, all, filter: String::new(), at: 0 });
    }

    fn login(&mut self, id: &str) {
        let login = Login { id: id.into(), url: None, key: None };
        let left = connect::fields(&self.router, id);
        let wrong = match connect::key_from_env(id).filter(|_| left.contains(&Field::Key)) {
            Some((var, _)) => format!("{var} is set in your shell and wins over a key saved here."),
            None => String::new(),
        };
        self.form = Some(Form { login, left, input: Input::default(), wrong });
        self.fill();
    }

    /// Signs in once nothing is missing.
    fn fill(&mut self) {
        let Some(f) = self.form.take_if(|f| f.left.is_empty()) else { return };
        let what = if f.login.id == "chatgpt" { "Waiting for your browser" } else { "Connecting" };
        self.send(Job::Login(f.login), what);
    }

    fn form_key(&mut self, k: KeyEvent) {
        let f = self.form.as_mut().unwrap();
        match k.code {
            KeyCode::Esc => {
                self.form = None;
                return;
            }
            KeyCode::Enter => {}
            _ => return edit(&mut f.input, k),
        }
        let text = std::mem::take(&mut f.input).text;
        let text = text.trim();
        let good = match f.left[0] {
            Field::Key => connect::read_key(text).map(|k| f.login.key = Some(k)),
            Field::Address => connect::check_address(text)
                .or_else(|e| {
                    // Searches need no key, so your own server may be on the local network.
                    let own = f.login.id == "searxng" && touchdown_models::web::host(text).is_some();
                    if own { Ok(()) } else { Err(e) }
                })
                .map(|_| {
                    f.login.url = Some(text.into());
                    if connect::is_local(text) {
                        f.left.retain(|l| *l != Field::Key);
                    }
                }),
            Field::Name => {
                let id = text.to_lowercase();
                connect::check_name(&id).map(|_| f.login.id = id)
            }
        };
        match good {
            Ok(()) => {
                f.wrong.clear();
                f.left.remove(0);
                self.fill();
            }
            Err(e) => f.wrong = e,
        }
    }

    fn connected(&mut self, id: &str, r: Result<Connected, String>) {
        self.end_work();
        self.unread();
        let c = match r {
            Ok(c) => c,
            Err(e) => return self.say(&red(&here(&e))),
        };
        let detail = c.detail.lines().map(|l| format!("\n{}", dim(&clean(l)))).collect::<String>();
        self.say(&format!("{} {}{detail}", green("✓"), clean(&c.text)));
        if !c.models.is_empty() {
            // Most people add a provider to use it now; Esc keeps the current model.
            let all = c.models.iter().map(|m| (format!("{id}:{m}"), clean(&format!("{id}:{m}")))).collect();
            self.picker = Some(Picker { what: Pick::Model, all, filter: String::new(), at: 0 });
        }
    }

    /// A media model becomes the default for its job; any other model takes over the conversation.
    fn use_model(&mut self, name: &str) {
        let media = self.router.catalog().ok().and_then(|c| {
            let m = c.find(name).ok()?;
            Presets::default().slot(m.kind, &m.id).map(|(_, about)| (m.kind, m.id.clone(), about))
        });
        let Some((kind, id, about)) = media else {
            return self.send(Job::Model(name.into()), "Switching");
        };
        let set = |c: &mut Config| {
            if let Some((slot, _)) = c.presets.slot(kind, &id) {
                *slot = id.clone();
            }
        };
        let saved = Config::load(self.router.home()).and_then(|mut c| {
            set(&mut c);
            c.save(self.router.home())
        });
        match saved {
            Ok(()) => {
                set(&mut self.router.config.write().unwrap());
                self.say(&format!("Using {} to {about}. The coding model stays the same.", clean(&id)));
            }
            Err(e) => self.say(&red(&clean(&e))),
        }
    }

    // ---- keys -------------------------------------------------------------------------------

    fn suggestions(&self) -> Vec<(String, String)> {
        let (start, word) = self.input.word();
        if start == 0 && word.starts_with('/') && self.input.at == self.input.text.len() {
            let skills = self
                .ready
                .iter()
                .flat_map(|r| r.tools.skills.iter())
                .map(|s| (format!("/{}", s.name), s.description.clone()));
            return COMMANDS
                .iter()
                .map(|(c, d)| (c.to_string(), d.to_string()))
                .chain(skills)
                .filter(|(c, _)| c.starts_with(word))
                .take(8)
                .collect();
        }
        if let (Some(p), Some(r)) = (word.strip_prefix('@'), &self.ready) {
            let p = p.to_lowercase();
            let mut v: Vec<&String> = r.files.iter().filter(|f| f.to_lowercase().contains(&p)).collect();
            // Names that start with what was typed come first, then short paths.
            v.sort_by_key(|f| (!f.rsplit('/').next().unwrap_or(f).to_lowercase().starts_with(&p), f.len()));
            return v.into_iter().take(6).map(|f| (format!("@{f}"), String::new())).collect();
        }
        vec![]
    }

    fn term(&mut self, e: Term) {
        match e {
            Term::Key(k) if k.kind != KeyEventKind::Release => self.key(k),
            Term::Paste(t) => {
                let t = t.replace("\r\n", "\n").replace('\r', "\n");
                match (&mut self.picker, self.asking.first_mut()) {
                    (_, Some(a)) => {
                        if let Some(w) = &mut a.why {
                            w.insert(&t);
                        }
                    }
                    (Some(p), _) => p.filter += t.trim(),
                    _ if self.form.is_some() => {
                        self.form.as_mut().unwrap().input.insert(clean(t.trim()).replace('\n', " ").trim())
                    }
                    _ => self.input.insert(&t),
                }
            }
            Term::Resize(c, r) => self.screen.resize(c, r),
            Term::Mouse(m) => self.mouse(m),
            _ => {}
        }
    }

    fn mouse(&mut self, m: MouseEvent) {
        let at = (m.row as usize, m.column as usize);
        match m.kind {
            MouseEventKind::ScrollUp | MouseEventKind::ScrollDown => {
                let up = m.kind == MouseEventKind::ScrollUp;
                match &mut self.picker {
                    Some(p) if up => p.at = p.at.saturating_sub(1),
                    Some(p) => p.at = (p.at + 1).min(p.shown().len().saturating_sub(1)),
                    None => self.screen.scroll(if up { 3 } else { -3 }),
                }
            }
            MouseEventKind::Down(MouseButton::Left) => self.screen.mark_from(at),
            MouseEventKind::Drag(MouseButton::Left) => self.screen.mark_to(at),
            MouseEventKind::Up(MouseButton::Left) => {
                if let Some(t) = self.screen.marked_text() {
                    copy(&mut self.screen, t);
                    self.copied = Some(Instant::now());
                }
            }
            _ => {}
        }
    }

    fn key(&mut self, k: KeyEvent) {
        self.screen.unmark();
        let page = self.screen.rows.saturating_sub(8).max(1) as isize;
        match k.code {
            KeyCode::PageUp if self.picker.is_none() => return self.screen.scroll(page),
            KeyCode::PageDown if self.picker.is_none() => return self.screen.scroll(-page),
            _ => {}
        }
        let ctrl = k.modifiers.contains(KeyModifiers::CONTROL);
        let alt = k.modifiers.contains(KeyModifiers::ALT);
        if ctrl && k.code == KeyCode::Char('c') {
            return self.interrupt();
        }
        if !self.asking.is_empty() {
            return self.answer(k);
        }
        if self.picker.is_some() {
            return self.pick(k);
        }
        if self.form.is_some() {
            return self.form_key(k);
        }
        let hints = self.suggestions();
        match k.code {
            KeyCode::Enter if alt || k.modifiers.contains(KeyModifiers::SHIFT) => self.input.insert("\n"),
            KeyCode::Char('j') if ctrl => self.input.insert("\n"),
            KeyCode::Enter if self.input.text[..self.input.at].ends_with('\\') => {
                self.input.backspace();
                self.input.insert("\n");
            }
            KeyCode::Tab | KeyCode::Enter
                if !hints.is_empty()
                    && (k.code == KeyCode::Tab
                        || hints[self.suggest.min(hints.len() - 1)].0 != self.input.word().1) =>
            {
                let pick = hints[self.suggest.min(hints.len() - 1)].0.clone();
                self.input.replace_word(&format!("{pick} "));
                // A command without arguments can run at once.
                if k.code == KeyCode::Enter
                    && pick.starts_with('/')
                    && !matches!(pick.as_str(), "/parallel" | "/btw")
                {
                    let t = self.input.take();
                    self.submit(t);
                }
            }
            KeyCode::Up if !hints.is_empty() => self.suggest = self.suggest.saturating_sub(1),
            KeyCode::Down if !hints.is_empty() => self.suggest = (self.suggest + 1).min(hints.len() - 1),
            KeyCode::Enter => {
                let t = self.input.take();
                self.submit(t);
            }
            KeyCode::BackTab => self.set_mode(worker::next_mode(self.mode)),
            KeyCode::Esc if self.busy.is_some() => self.stop(),
            KeyCode::Esc if !self.input.text.is_empty() => self.input.set(""),
            KeyCode::Esc if self.ready.is_some() => match self.back.take() {
                Some(_) => self.pick_point(),
                None => self.back = Some(Instant::now()),
            },
            KeyCode::Up => self.input.up(),
            KeyCode::Down => self.input.down(),
            _ => {
                self.suggest = 0;
                if ctrl && k.code == KeyCode::Char('d') && self.input.text.is_empty() {
                    self.quit = true;
                    return;
                }
                edit(&mut self.input, k);
            }
        }
    }

    fn stop(&mut self) {
        self.cancel.stop();
        self.activity = "Stopping".into();
    }

    fn interrupt(&mut self) {
        if let Some(a) = (!self.asking.is_empty()).then(|| self.asking.remove(0)) {
            let _ = a.reply.send(Answer::No(None));
            self.stop();
        } else if self.picker.take().is_some() || self.form.take().is_some() {
        } else if self.busy.is_some() {
            self.stop();
        } else if !self.input.text.is_empty() {
            self.input.set("");
        } else if self.leaving.is_some() {
            self.quit = true;
        } else {
            self.leaving = Some(Instant::now());
        }
    }

    fn answer(&mut self, k: KeyEvent) {
        let a = &mut self.asking[0];
        let reply = if let Some(w) = &mut a.why {
            match k.code {
                KeyCode::Enter => Answer::No(Some(w.text.clone())),
                KeyCode::Esc => {
                    a.why = None;
                    return;
                }
                _ => return edit(w, k),
            }
        } else {
            // The question may appear while the user is typing; those keys must not answer it.
            if a.since.elapsed() < Duration::from_millis(600) {
                if let KeyCode::Char(_) | KeyCode::Backspace = k.code {
                    a.since = Instant::now();
                    edit(&mut self.input, k);
                }
                return;
            }
            match k.code {
                KeyCode::Char('y' | 'Y') => Answer::Yes,
                KeyCode::Char('a' | 'A') if a.q.can_always => Answer::Always,
                KeyCode::Char('n' | 'N') => {
                    a.why = Some(Input::default());
                    return;
                }
                KeyCode::Esc => Answer::No(None),
                _ => return,
            }
        };
        let a = self.asking.remove(0);
        let _ = a.reply.send(reply);
        if let Some(next) = self.asking.first_mut() {
            next.since = Instant::now();
        }
    }

    fn pick(&mut self, k: KeyEvent) {
        let p = self.picker.as_mut().unwrap();
        let n = p.shown().len();
        match k.code {
            KeyCode::Esc => self.picker = None,
            KeyCode::Up => p.at = p.at.saturating_sub(1),
            KeyCode::Down => p.at = (p.at + 1).min(n.saturating_sub(1)),
            KeyCode::PageUp => p.at = p.at.saturating_sub(10),
            KeyCode::PageDown => p.at = (p.at + 10).min(n.saturating_sub(1)),
            KeyCode::Char(c) => {
                p.filter.push(c);
                p.at = 0;
            }
            KeyCode::Backspace => {
                p.filter.pop();
                p.at = 0;
            }
            KeyCode::Enter if n > 0 => {
                let (v, label) = p.shown()[p.at.min(n - 1)].clone();
                match self.picker.take().unwrap().what {
                    Pick::Model => self.use_model(&v),
                    Pick::Provider => self.login(&v),
                    Pick::Session => self.send(Job::Resume(v), "Opening"),
                    Pick::Point => {
                        let text = self
                            .saved()
                            .and_then(|(dir, id)| Session::points(&dir, &id).into_iter().find(|p| p.id == v))
                            .map_or(label, |p| p.text);
                        let all = vec![
                            ("both".into(), "The conversation and the files".into()),
                            ("chat".into(), "Only the conversation; files stay as they are".into()),
                        ];
                        self.picker =
                            Some(Picker { what: Pick::Back(v, text), all, filter: String::new(), at: 0 });
                    }
                    Pick::Back(id, text) => {
                        self.send(Job::Rewind(id, v == "both"), "Going back");
                        self.input.set(&text);
                    }
                }
            }
            _ => {}
        }
    }

    // ---- footer -----------------------------------------------------------------------------

    pub fn draw(&mut self) {
        let cols = self.screen.cols;
        let spin = accent(SPINNER[self.frame % SPINNER.len()]);
        let head = self.opening(&self.opening);
        let mut f: Vec<String> = vec![];
        if !self.text.trim().is_empty() {
            let lead = if self.first_text { format!("{} ", accent("•")) } else { "  ".into() };
            let lines = wrap(&self.text, cols.saturating_sub(4));
            f.extend(
                lines
                    .iter()
                    .enumerate()
                    .map(|(i, l)| format!("{}{l}", if i == 0 { lead.as_str() } else { "  " })),
            );
            f.push(String::new());
        }
        if let Some((p, t)) = &self.revealing {
            let size = picture::room(p.shape(), cols, self.screen.rows);
            let t = t.elapsed().as_secs_f64();
            f.extend(p.lines(size, t / picture::REVEAL.as_secs_f64(), t).iter().map(|l| format!("  {l}")));
            f.push(String::new());
        }
        // One at a time gets the large view; the others stay lines.
        let large = self.running.iter().find_map(|r| Some((r, r.making.as_ref()?)));
        if let Some((r, m)) = large.filter(|_| self.asking.is_empty() && self.picker.is_none()) {
            let time = r.since.elapsed();
            let size = picture::room(m.shape, cols, self.screen.rows);
            f.extend(picture::field(size, time.as_secs_f64()).iter().map(|l| format!("  {l}")));
            f.push(String::new());
            let line = picture::caption(m.what, &r.note, time.as_secs());
            f.push(format!("  {line}{}", dim(&format!("  {}", m.label))));
            f.push(dim(&fit(&format!("  “{}”", m.prompt), cols - 1)));
        }
        let shown = large.map(|l| l.0.id).filter(|_| self.asking.is_empty() && self.picker.is_none());
        for r in self.running.iter().filter(|r| Some(r.id) != shown).take(8) {
            let t = r.since.elapsed().as_secs();
            let clock = if t > 1 { format!(" {}", time(t)) } else { String::new() };
            f.push(format!("{spin} {}{}", fit(&r.title, cols * 2 / 3), dim(&format!("{clock}  {}", r.note))));
        }
        if let (Some(b), true) = (self.busy, self.running.is_empty() && self.asking.is_empty()) {
            f.push(format!(
                "{spin} {} {}",
                self.activity,
                dim(&format!("{} · esc to stop", time(b.elapsed().as_secs())))
            ));
        } else if self.ready.is_none() && !self.quit {
            f.push(format!("{spin} {}", dim("Reading the project")));
        }
        for q in &self.queued {
            f.push(dim(&format!("› {} (will be read next)", clean(q).replace('\n', " "))));
        }
        // What happens now follows the conversation; the input below keeps its place.
        let mut live = std::mem::take(&mut f);
        if !live.is_empty() {
            live.push(String::new());
        }
        // A field with yard marks that ends at the goal line.
        let field: String = (1..cols - 1).map(|i| if i % 10 == 0 { '┴' } else { '─' }).collect();
        f.push(dim(&field) + &accent("┃"));
        let mut cursor;
        if let Some(a) = self.asking.first() {
            f.push(format!("{} {}", yellow("?"), bold(&clean(&a.q.title))));
            let room = self.screen.rows.saturating_sub(10).clamp(3, 24);
            let detail: Vec<String> = clean(&a.q.detail).lines().flat_map(|l| wrap(l, cols - 5)).collect();
            for l in detail.iter().take(room) {
                f.push(format!(
                    "    {}",
                    match l.chars().next() {
                        Some('+') => green(l),
                        Some('-') => red(l),
                        _ => l.clone(),
                    }
                ));
            }
            // Never let part of a command go unseen.
            if detail.len() > room {
                f.push(yellow(&format!("    {} more lines are not shown", detail.len() - room)));
            }
            if !a.q.reason.is_empty() {
                f.extend(wrap(&clean(&a.q.reason), cols - 5).iter().map(|l| format!("  {}", dim(l))));
            }
            if let Some(w) = &a.why {
                let (rows, c) = w.view(cols - 6);
                cursor = (f.len() + c.0, c.1 + 2);
                f.extend(
                    rows.iter().enumerate().map(|(i, r)| format!("{} {r}", if i == 0 { "›" } else { " " })),
                );
                f.push(dim("  Say what to do instead, or just press Enter"));
            } else {
                let always = if a.q.can_always {
                    format!("   {} yes, and don't ask again", bold("a"))
                } else {
                    String::new()
                };
                f.push(format!("  {} yes{always}   {} no", bold("y"), bold("n")));
                cursor = (f.len() - 1, 0);
            }
        } else if let Some(p) = &self.picker {
            let shown = p.shown();
            f.push(format!(
                "{} {}",
                dim(match &p.what {
                    Pick::Model => "Model:",
                    Pick::Provider => "Connect:",
                    Pick::Session => "Conversation:",
                    Pick::Point => "Go back to before:",
                    Pick::Back(..) => "Take back:",
                }),
                p.filter
            ));
            cursor = (f.len() - 1, width(f.last().unwrap()));
            let place = format!("   {} of {}", (p.at + 1).min(shown.len()), shown.len());
            *f.last_mut().unwrap() += &dim(&place);
            let room = self.screen.rows.saturating_sub(8).clamp(3, 20);
            let first = p.at.saturating_sub(room - 1);
            for (i, (_, l)) in shown.iter().enumerate().skip(first).take(room) {
                f.push(if i == p.at {
                    format!("{} {}", accent("›"), selected(l))
                } else {
                    format!("  {l}")
                });
            }
            if shown.is_empty() {
                f.push(dim("  nothing matches"));
            }
            f.push(dim("  ↑↓ or page keys for more · type to filter · enter to choose · esc to go back"));
        } else if let Some(form) = &self.form {
            let name = connect::name(&form.login.id);
            let (ask, help) = match form.left[0] {
                Field::Key => (
                    format!("Paste your {} key", clean(name)),
                    connect::page(&form.login.id).map(|p| format!("Get a key at {p}")).unwrap_or_default(),
                ),
                Field::Address => ("Address".into(), "For example https://models.example.com/v1".into()),
                Field::Name => ("A short name for it".into(), String::new()),
            };
            f.push(format!("{} {}", accent("┃"), bold(&ask)));
            if !help.is_empty() {
                f.push(dim(&fit(&format!("  {help}"), cols - 1)));
            }
            let secret = form.left[0] == Field::Key;
            let dots = |s: &str| "•".repeat(s.chars().count());
            let shown = match secret {
                true => {
                    let at = dots(&form.input.text[..form.input.at]).len();
                    Input::shown(dots(&form.input.text), at)
                }
                false => Input::shown(form.input.text.clone(), form.input.at),
            };
            let (rows, c) = shown.view(cols - 4);
            cursor = (f.len() + c.0, c.1 + 2);
            for (i, r) in rows.iter().enumerate() {
                f.push(format!("{} {r}", if i == 0 { accent("›") } else { " ".into() }));
            }
            if !form.wrong.is_empty() {
                f.push(red(&format!("  {}", form.wrong)));
            }
            let hidden = if secret { "the key stays on this computer · " } else { "" };
            f.push(dim(&fit(&format!("  {hidden}enter to go on · esc to cancel"), cols - 1)));
        } else {
            let (rows, c) = self.input.view(cols - 4);
            let room = (self.screen.rows / 3).max(3);
            let first = c.0.saturating_sub(room - 1);
            cursor = (f.len() + c.0 - first, c.1 + 2);
            for (i, r) in rows.iter().enumerate().skip(first).take(room) {
                f.push(format!("{} {}", if i == 0 { accent("›") } else { " ".into() }, clean(r)));
            }
            if self.input.text.is_empty() && self.busy.is_none() {
                *f.last_mut().unwrap() += &dim("What should we build?");
            }
            let hints = self.suggestions();
            if hints.is_empty() {
                f.push(String::new());
                f.push(self.status_line());
            }
            let at = self.suggest.min(hints.len().saturating_sub(1));
            for (i, (name, about)) in hints.iter().enumerate() {
                let n = clean(name);
                f.push(format!(
                    "  {} {}",
                    if i == at { selected(&format!("{n:<12}")) } else { format!("{n:<12}") },
                    dim(&clean(about))
                ));
            }
        }
        cursor.0 = cursor.0.min(f.len() - 1);
        self.screen.draw(&head, &live, &f, cursor);
    }

    fn status_line(&self) -> String {
        if self.leaving.is_some() {
            return dim("  Press Ctrl+C again to leave");
        }
        if self.back.is_some() {
            return dim("  Press Esc again to go back to an earlier message");
        }
        let s = &self.status;
        let mode = match self.mode {
            Mode::Auto => dim("auto mode"),
            Mode::Ask => yellow("ask mode"),
            Mode::Plan => code("plan mode"),
        };
        let mut parts = vec![mode];
        if !s.model.is_empty() {
            parts.push(dim(&clean(&s.model)));
        }
        if s.plan {
            parts.push(dim("ChatGPT plan"));
        } else if s.spent > 0.0 {
            parts.push(dim(&dollars((s.spent * 1000.0).ceil() / 1000.0)));
        }
        if s.context_size > 0 && s.context_used * 100 / s.context_size >= 50 {
            parts.push(yellow(&format!("{}% full", s.context_used * 100 / s.context_size)));
        }
        let left = format!("  {}", parts.join(&dim(" · ")));
        let right = match self.screen.up {
            _ if self.copied.is_some() => accent("copied"),
            0 => dim("/help"),
            n => accent(&format!("↓ {n} more lines")),
        };
        let gap = self.screen.cols.saturating_sub(width(&left) + width(&right) + 3);
        format!("{left}{}{right}", " ".repeat(gap.max(1)))
    }
}

/// Puts text on the clipboard. Over SSH only the terminal can reach the user's own.
fn copy<W: Write>(screen: &mut Screen<W>, text: String) {
    let far = std::env::var_os("SSH_TTY").is_some();
    if cfg!(target_os = "macos") && !far && !cfg!(test) {
        std::thread::spawn(move || {
            use std::process::{Command, Stdio};
            let p = Command::new("/usr/bin/pbcopy").env("LC_CTYPE", "UTF-8").stdin(Stdio::piped()).spawn();
            if let Ok(mut p) = p {
                let _ = p.stdin.take().map(|mut i| i.write_all(text.as_bytes()));
                let _ = p.wait();
            }
        });
    } else {
        screen.send(&format!("\x1b]52;c;{}\x07", touchdown_models::media::base64(text.as_bytes())));
    }
}

/// Advice for the command line, as it is done inside the app.
fn here(e: &str) -> String {
    clean(e).replace("`touchdown login", "`/login")
}

fn edit(i: &mut Input, k: KeyEvent) {
    let ctrl = k.modifiers.contains(KeyModifiers::CONTROL);
    let alt = k.modifiers.contains(KeyModifiers::ALT);
    match k.code {
        KeyCode::Char('a') if ctrl => i.home(),
        KeyCode::Char('e') if ctrl => i.end(),
        KeyCode::Char('b') if ctrl => i.left(),
        KeyCode::Char('f') if ctrl => i.right(),
        KeyCode::Char('u') if ctrl => i.cut_to_start(),
        KeyCode::Char('k') if ctrl => i.cut_to_end(),
        KeyCode::Char('w') if ctrl => i.cut_word(),
        KeyCode::Char('d') if ctrl => i.delete(),
        KeyCode::Char('b') if alt => i.word_left(),
        KeyCode::Char('f') if alt => i.word_right(),
        KeyCode::Left if alt || ctrl => i.word_left(),
        KeyCode::Right if alt || ctrl => i.word_right(),
        KeyCode::Backspace if alt || ctrl => i.cut_word(),
        KeyCode::Left => i.left(),
        KeyCode::Right => i.right(),
        KeyCode::Home => i.home(),
        KeyCode::End => i.end(),
        KeyCode::Backspace => i.backspace(),
        KeyCode::Delete => i.delete(),
        KeyCode::Char(c) if !ctrl => {
            let mut b = [0; 4];
            i.insert(c.encode_utf8(&mut b));
        }
        _ => {}
    }
}

pub(crate) fn diff_lines(d: &[DiffLine], max: usize, cols: usize) -> Vec<String> {
    let mut out = vec![];
    let mut last = 0;
    for l in d.iter().take(max) {
        if last > 0 && l.line > last + 1 {
            out.push(dim("       ⋯"));
        }
        last = l.line;
        let text = fit(&clean(&l.text), cols.saturating_sub(9));
        out.push(match l.change {
            Change::Same => dim(&format!("  {:>4}   {text}", l.line)),
            Change::Added => green(&format!("  {:>4} + {text}", l.line)),
            Change::Removed => red(&format!("  {:>4} - {text}", l.line)),
        });
    }
    if d.len() > max {
        out.push(dim(&format!("       … {} more lines", d.len() - max)));
    }
    out
}

fn time(s: u64) -> String {
    if s < 60 { format!("{s}s") } else { format!("{}m {}s", s / 60, s % 60) }
}

fn ago(t: u64) -> String {
    let s = touchdown_core::session::now().saturating_sub(t);
    match s {
        0..3600 => format!("{}m ago", s / 60),
        3600..86400 => format!("{}h ago", s / 3600),
        _ => format!("{}d ago", s / 86400),
    }
}

fn count(n: u64) -> String {
    match n {
        0..1000 => n.to_string(),
        1000..1_000_000 => format!("{:.1}k", n as f64 / 1e3),
        _ => format!("{:.1}M", n as f64 / 1e6),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::screen::size;
    use serde_json::json;
    use std::sync::Mutex;
    use touchdown_core::{Config, Home};
    use touchdown_models::fake::{Answer as Reply, Fake};

    #[derive(Clone, Default)]
    struct Shared(Arc<Mutex<Vec<u8>>>);
    impl Write for Shared {
        fn write(&mut self, b: &[u8]) -> std::io::Result<usize> {
            self.0.lock().unwrap().extend_from_slice(b);
            Ok(b.len())
        }
        fn flush(&mut self) -> std::io::Result<()> {
            Ok(())
        }
    }

    struct Bed {
        app: App<Shared>,
        rx: mpsc::Receiver<Msg>,
        out: Shared,
        term: vt100::Parser,
        dir: std::path::PathBuf,
        fake: Fake,
    }

    impl Bed {
        fn new(name: &str, answers: Vec<Reply>, mode: Mode) -> Bed {
            let dir = std::env::temp_dir().join(format!("td-tui-{name}-{}", std::process::id()));
            let _ = std::fs::remove_dir_all(&dir);
            std::fs::create_dir_all(dir.join("app")).unwrap();
            std::fs::write(dir.join("app/a.txt"), "x\n").unwrap();
            let fake = Fake::new(answers);
            let router =
                Arc::new(Router::for_test(Home(dir.join("home")), Config::default(), fake.provider()));
            let (tx, rx) = mpsc::channel();
            let out = Shared::default();
            let mut o = Options::new(dir.join("app"));
            o.mode = mode;
            let mut app = App::new(out.clone(), (70, 30), router, o, tx);
            app.start(None);
            let mut b = Bed { app, rx, out, term: vt100::Parser::new(size(30), size(70), 500), dir, fake };
            b.until(|a| a.ready.is_some());
            b
        }
        fn until(&mut self, done: impl Fn(&App<Shared>) -> bool) {
            let end = Instant::now() + Duration::from_secs(10);
            while !done(&self.app) {
                assert!(Instant::now() < end, "too slow:\n{}", self.see());
                if let Ok(m) = self.rx.recv_timeout(Duration::from_millis(50)) {
                    self.app.handle(m);
                }
                self.app.tick();
                self.app.draw();
            }
        }
        fn key(&mut self, c: KeyCode) {
            self.app.handle(Msg::Term(Term::Key(KeyEvent::new(c, KeyModifiers::NONE))));
            self.app.draw();
        }
        fn write(&mut self, s: &str) {
            s.chars().for_each(|c| self.key(KeyCode::Char(c)));
        }
        fn see(&mut self) -> String {
            let b = std::mem::take(&mut *self.out.0.lock().unwrap());
            self.term.process(&b);
            self.term.screen().contents()
        }
    }

    #[test]
    fn a_whole_conversation() {
        let mut b = Bed::new(
            "talk",
            vec![
                Reply::Calls(
                    "I will **change** it.\x1b[2J".into(),
                    vec![("edit_file".into(), json!({"path": "a.txt", "old": "x", "new": "y"}))],
                ),
                Reply::text("All `done`.\nBye"),
            ],
            Mode::Auto,
        );
        b.write("change it");
        assert!(b.see().contains("› change it"));
        b.key(KeyCode::Enter);
        b.until(|a| a.busy.is_none());
        let s = b.see();
        for part in [
            "› change it",
            "• I will change it.[2J",
            "• Edit a.txt  +1 -1",
            "1 - x",
            "1 + y",
            "• All done.",
            "  Bye",
            "Done ·",
            "auto mode · balanced (auto)",
        ] {
            assert!(s.contains(part), "missing {part:?} in\n{s}");
        }
        b.write("/und");
        assert!(b.see().contains("take back the last change"));
        b.key(KeyCode::Enter);
        b.until(|a| a.busy.is_none());
        assert!(b.see().contains("Undid"));
        assert_eq!(std::fs::read_to_string(b.dir.join("app/a.txt")).unwrap(), "x\n");
        b.write("@a.t");
        b.key(KeyCode::Tab);
        assert_eq!(b.app.input.text, "@a.txt ");
    }

    #[test]
    fn the_start_screen_fits_every_size() {
        let mut b = Bed::new("open", vec![], Mode::Auto);
        let s = b.see();
        for part in [logo::LOGO[5], "Touchdown", "project", "no tests found", "What should we build?"] {
            assert!(s.contains(part), "missing {part:?} in\n{s}");
        }
        for (cols, rows, art) in
            [(120, 40, 7), (80, 24, 7), (56, 15, 7), (55, 40, 0), (80, 14, 0), (20, 6, 0)]
        {
            b.app.screen = Screen::new(Shared::default(), (cols, rows));
            let place = "/a/very/long/path/".repeat(9);
            for (short, art) in [(false, art), (true, 0)] {
                let lines = b.app.opening(&Opening { place: place.clone(), short });
                assert_eq!(lines.len(), if art == 0 { 3 } else { art + 2 });
                assert!(lines.len() + 5 <= rows.max(8) as usize);
                assert!(lines.iter().all(|l| width(l) < cols as usize), "{cols}: {lines:#?}");
            }
        }
    }

    #[test]
    fn a_picture_comes_out_of_the_dots_and_follows_the_window() {
        let mut b = Bed::new("art", vec![], Mode::Auto);
        let event = |b: &mut Bed, e| b.app.handle(Msg::Agent(e));
        event(
            &mut b,
            Event::ToolStart {
                id: 7,
                title: "Create image cat.png".into(),
                name: "create_media".into(),
                path: None,
            },
        );
        let (what, prompt, label) = ("Generating image", "a cat".into(), "1024 × 1024".into());
        event(&mut b, Event::Making { id: 7, what, prompt, shape: 1.0, label });
        b.app.draw();
        let s = b.see();
        for part in ["●", "Generating image · 0s  1024 × 1024", "“a cat”"] {
            assert!(s.contains(part), "missing {part:?} in\n{s}");
        }
        assert!(b.app.pace() < Duration::from_millis(100));
        let mut png = std::io::Cursor::new(vec![]);
        let red = image::RgbaImage::from_pixel(64, 64, image::Rgba([220, 30, 30, 255]));
        red.write_to(&mut png, image::ImageFormat::Png).unwrap();
        b.app.handle(Msg::Picture(7, Picture::read(png.get_ref()).unwrap()));
        let end = Event::ToolEnd {
            id: 7,
            title: "Create image cat.png".into(),
            ok: true,
            summary: "cat.png, $0.003".into(),
            diff: vec![],
            output: String::new(),
            change: None,
        };
        event(&mut b, end);
        b.until(|a| a.revealing.is_none());
        let s = b.see();
        assert!(s.contains("• Create image cat.png  cat.png, $0.003"), "{s}");
        assert_eq!(s.matches('▀').count(), 28 * 14, "{s}");
        b.app.handle(Msg::Term(Term::Resize(40, 16)));
        b.term.screen_mut().set_size(size(16), size(40));
        b.app.draw();
        assert_eq!(b.see().matches('▀').count(), 16 * 8);
        b.app.leave();
        assert!(!b.see().contains('▀'));
    }

    #[test]
    fn questions_do_not_eat_what_is_being_typed() {
        let edit = Reply::call("edit_file", json!({"path": "a.txt", "old": "x", "new": "y"}));
        let mut b = Bed::new("ask", vec![edit, Reply::text("ok")], Mode::Ask);
        b.write("go");
        b.key(KeyCode::Enter);
        b.until(|a| !a.asking.is_empty());
        b.write("yay");
        assert_eq!(b.app.asking.len(), 1);
        assert_eq!(b.app.input.text, "yay");
        assert!(b.see().contains("? Edit a.txt?"));
        b.app.asking[0].since = Instant::now() - Duration::from_secs(5);
        b.write("nuse z");
        b.key(KeyCode::Enter);
        b.until(|a| a.busy.is_none());
        assert_eq!(std::fs::read_to_string(b.dir.join("app/a.txt")).unwrap(), "x\n");
        assert!(b.see().contains("The user said no: use z"));
    }

    #[test]
    fn picks_a_model_and_types_fast() {
        let mut b = Bed::new("pick", vec![], Mode::Auto);
        b.write("/model");
        b.key(KeyCode::Enter);
        b.write("t/be");
        assert!(b.see().contains("  t/best"));
        b.key(KeyCode::Down);
        b.key(KeyCode::Enter);
        b.until(|a| a.busy.is_none());
        assert!(b.see().contains("Using best."), "{}", b.see());
        // Media models are in the same list; choosing one leaves the coding model alone.
        let id = b.app.router.catalog().unwrap().of(Kind::Image).next().unwrap().id.clone();
        b.write("/model");
        b.key(KeyCode::Enter);
        b.write(&id);
        assert!(b.see().contains("1 of 1"), "{}", b.see());
        b.key(KeyCode::Enter);
        assert!(b.see().contains(&format!("Using {id} to make images")), "{}", b.see());
        assert!(b.app.status.model.contains("best"));
        assert_eq!(Config::load(b.app.router.home()).unwrap().presets.image, id);
        // Many characters into a full box, with drawing after each one.
        let t = Instant::now();
        for _ in 0..500 {
            b.key(KeyCode::Char('w'));
        }
        let each = t.elapsed() / 500;
        assert!(each < Duration::from_millis(5), "{each:?} per key");
        b.app.handle(Msg::Term(Term::Resize(40, 20)));
        b.app.draw();
    }

    #[test]
    fn signs_in_without_leaving() {
        let refuse = |code| Reply::Raw(code, r#"{"error":{"message":"no"}}"#.into());
        let answers = vec![Reply::text("hello"), refuse(401), refuse(400), Reply::text("still here")];
        let mut b = Bed::new("login", answers, Mode::Ask);
        let enter = |b: &mut Bed, s: &str| {
            b.write(s);
            b.key(KeyCode::Enter);
        };
        enter(&mut b, "hi");
        b.until(|a| a.busy.is_none());
        let session = b.app.status.session.clone();
        let saved = b.dir.join("home/keys.toml");
        let key = "tf_brand_new_key_123";
        for good in [false, true] {
            enter(&mut b, "/login");
            assert!(b.see().contains("Ollama"), "{}", b.see());
            enter(&mut b, "tensorf");
            b.app.handle(Msg::Term(Term::Paste(format!("{key}\n"))));
            b.app.draw();
            let s = b.see();
            assert!(s.contains("Paste your TensorFactory key") && s.contains(&"•".repeat(key.len())), "{s}");
            b.key(KeyCode::Enter);
            b.until(|a| a.form.is_none() && a.busy.is_none());
            let s = b.see();
            assert!(s.contains(if good { "TensorFactory is ready" } else { "not accepted" }), "{s}");
            assert_eq!(std::fs::read_to_string(&saved).unwrap_or_default().contains(key), good);
        }
        // The same conversation goes on, also with a provider of one's own.
        enter(&mut b, "and now?");
        b.until(|a| a.busy.is_none());
        let s = b.see();
        assert!(s.contains("› hi") && s.contains("still here") && !s.contains(key), "{s}");
        enter(&mut b, "/login work");
        enter(&mut b, "http://far.example/v1");
        assert!(b.see().contains("must start with https://"), "{}", b.see());
        let url = b.fake.url.clone();
        enter(&mut b, &url);
        b.until(|a| a.picker.is_some());
        assert!(b.see().contains("work is ready"), "{}", b.see());
        enter(&mut b, "best");
        b.until(|a| a.busy.is_none());
        assert!(b.see().contains("Using work:t/best") || b.app.status.choice == "work:t/best", "{}", b.see());
        assert_eq!((b.app.status.session.clone(), b.app.mode), (session, Mode::Ask));
        enter(&mut b, "/login openai");
        b.key(KeyCode::Esc);
        assert!(b.app.form.is_none() && b.see().contains("ask mode"));
        assert_eq!(here("Run `touchdown login openai`."), "Run `/login openai`.");
    }

    #[test]
    fn goes_back_to_an_earlier_message() {
        let edit =
            |old: &str, new: &str| Reply::call("edit_file", json!({"path": "a.txt", "old": old, "new": new}));
        let answers = vec![
            edit("x", "y"),
            Reply::text("first done"),
            Reply::text("because it is short"),
            edit("y", "z"),
            Reply::text("second done"),
        ];
        let mut b = Bed::new("back", answers, Mode::Auto);
        let file = b.dir.join("app/a.txt");
        b.write("make it y");
        b.key(KeyCode::Enter);
        b.until(|a| a.busy.is_none());
        b.write("/btw why?");
        b.key(KeyCode::Enter);
        let end = Instant::now() + Duration::from_secs(10);
        while !b.see().contains("because it is short") {
            assert!(Instant::now() < end, "{}", b.see());
            b.app.tick();
            if let Ok(m) = b.rx.recv_timeout(Duration::from_millis(50)) {
                b.app.handle(m);
            }
            b.app.draw();
        }
        b.write("make it z");
        b.key(KeyCode::Enter);
        b.until(|a| a.busy.is_none());
        assert_eq!(std::fs::read_to_string(&file).unwrap(), "z\n");
        b.write("/context");
        b.key(KeyCode::Enter);
        assert!(b.see().contains("Project summary"), "{}", b.see());

        b.key(KeyCode::Esc);
        assert!(b.see().contains("Press Esc again"));
        b.key(KeyCode::Esc);
        let s = b.see();
        assert!(s.find("› make it z").unwrap() < s.rfind("  make it y").unwrap(), "newest first:\n{s}");
        b.key(KeyCode::Enter);
        assert!(b.see().contains("The conversation and the files"));
        b.key(KeyCode::Enter);
        b.until(|a| a.busy.is_none());
        let s = b.see();
        assert!(
            s.contains("first done") && s.contains("• Edit a.txt") && s.contains("Restored: a.txt"),
            "{s}"
        );
        assert!(!s.contains("second done"), "{s}");
        assert_eq!(b.app.input.text, "make it z");
        assert_eq!(std::fs::read_to_string(&file).unwrap(), "y\n");
    }
}
