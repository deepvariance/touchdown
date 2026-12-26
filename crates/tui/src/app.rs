use crate::goal::{self, Files, Goal, passed, tail};
use crate::input::Input;
use crate::logo;
use crate::markdown::Markdown;
use crate::picture::{self, Picture};
use crate::screen::{Page, Screen};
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
use touchdown_core::config::Think;
use touchdown_core::connect::{self, Connected, Field, Login};
use touchdown_core::diff::{Change, DiffLine};
use touchdown_core::fetch::{self, Found};
use touchdown_core::ideas::{Act, Idea, ago};
use touchdown_core::session::Session;
use touchdown_core::skills::Skill;
use touchdown_core::tools::is_prose;
use touchdown_core::ui::{Member, Status};
use touchdown_core::{Answer, Config, Event, Mode, Options, Outcome, Question, Router};
use touchdown_core::{config, git};
use touchdown_models::catalog::dollars;
use touchdown_models::{Cancel, Kind, Message};

const COMMANDS: &[(&str, &str)] = &[
    ("/model", "switch model"),
    ("/effort", "how long the model thinks: auto, low, medium or high"),
    ("/login", "add a provider or key, or web search"),
    ("/diff", "everything that changed in this conversation"),
    ("/undo", "take back the last change"),
    ("/continue", "go on after a stop, an error or a limit"),
    ("/rewind", "go back to an earlier message (esc esc)"),
    ("/btw", "ask something on the side: /btw why this file?"),
    ("/clear", "start a new conversation"),
    ("/resume", "open an earlier conversation"),
    ("/parallel", "several agents at once: /parallel tests for login and for search"),
    ("/mode", "auto, ask or plan (shift+tab)"),
    ("/cost", "tokens and money used"),
    ("/context", "what fills the model's memory"),
    ("/compact", "shorten a long conversation"),
    ("/skills", "list skills, or add one: /skills add <GitHub link>"),
    ("/brain", "what is remembered about this project"),
    ("/help", "keys and commands"),
    ("/quit", "leave"),
];

const DOTS: usize = 3;
/// Columns of the panel, and how wide a window must be to have one.
const SIDE: usize = 28;
const WIDE: usize = 92;

struct Running {
    id: u64,
    title: String,
    /// The tool's own name.
    name: String,
    path: Option<String>,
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
    branch: Option<String>,
    root: std::path::PathBuf,
    /// Started with a task: no logo.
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
    /// Skills to add.
    Skill(Found),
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
        let has = |t: &str| {
            let t = t.to_lowercase();
            words.iter().all(|w| t.contains(w))
        };
        let mut v: Vec<_> = self.all.iter().filter(|(v, l)| has(&format!("{v} {l}"))).collect();
        // A match in the name comes before one in the description.
        v.sort_by_key(|(name, _)| !has(name));
        v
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

/// One conversation: the user's own, or that of a helper.
struct View {
    /// The folder it works in.
    root: std::path::PathBuf,
    /// The rest of the screen, while another conversation is shown.
    page: Page,
    status: Status,
    busy: Option<Instant>,
    activity: String,
    running: Vec<Running>,
    /// A finished picture that is still coming out of the dots.
    revealing: Option<(Picture, Instant)>,
    text: String,
    markdown: Markdown,
    first_text: bool,
    /// What to do next, and which one Enter would choose.
    ideas: Vec<Idea>,
    chosen: Option<usize>,
    goal: Goal,
    files: Files,
    /// Something was changed or tested, so there is something to show beside the conversation.
    playing: bool,
    /// Files read one after the other share a line.
    reads: Vec<String>,
    queued: Vec<String>,
}

impl Default for View {
    fn default() -> Self {
        View {
            root: Default::default(),
            page: Page::default(),
            status: Default::default(),
            busy: Default::default(),
            activity: Default::default(),
            running: Default::default(),
            revealing: Default::default(),
            text: Default::default(),
            markdown: Default::default(),
            first_text: true,
            ideas: Default::default(),
            chosen: Default::default(),
            goal: Default::default(),
            files: Default::default(),
            playing: Default::default(),
            reads: Default::default(),
            queued: Default::default(),
        }
    }
}

/// A helper and its conversation.
struct Tab {
    who: Member,
    view: View,
    /// When it began. At most four work at once, so some wait.
    since: Option<Instant>,
    /// Whether it went well, how it ended, and how long it took.
    end: Option<(bool, String, u64)>,
    /// What it did last.
    step: String,
}

pub struct App<W: Write> {
    screen: Screen<W>,
    /// The conversation on the screen.
    v: View,
    crew: Vec<Tab>,
    /// 0 is the user's own conversation, 1 the first helper. The one shown has swapped places with `v`.
    now: usize,
    /// Where each tab is, for clicks: first and last column.
    tabs: Vec<(usize, usize)>,
    router: Arc<Router>,
    tx: mpsc::Sender<Msg>,
    jobs: Option<mpsc::Sender<Job>>,
    options: Option<Options>,
    /// The start screen; it stays at the top of the conversation.
    opening: Opening,
    cancel: Cancel,
    ready: Option<Ready>,
    mode: Mode,
    input: Input,
    /// Sent before the agent was ready.
    waiting: Vec<String>,
    asking: Vec<Asking>,
    picker: Option<Picker>,
    form: Option<Form>,
    /// Rows of the panel that open a file, and the tab it belongs to.
    spots: Vec<(usize, String, usize)>,
    suggest: usize,
    frame: usize,
    leaving: Option<Instant>,
    /// Esc was pressed once with nothing to stop.
    back: Option<Instant>,
    /// Text was just put on the clipboard.
    copied: Option<Instant>,
    spent_before: f64,
    failed: Option<String>,
    /// What the user asked for before any model was connected.
    kept: Option<String>,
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
            v: View::default(),
            crew: vec![],
            now: 0,
            tabs: vec![],
            router,
            tx,
            jobs: None,
            options: Some(options),
            opening: Opening::default(),
            cancel: Cancel::default(),
            ready: None,
            mode,
            input: Input::default(),
            waiting: vec![],
            asking: vec![],
            picker: None,
            form: None,
            spots: vec![],
            suggest: 0,
            frame: 0,
            leaving: None,
            back: None,
            copied: None,
            spent_before: 0.0,
            failed: None,
            kept: None,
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
        let root = config::project_root(&o.dir).unwrap_or(o.dir.clone());
        self.v.root = root.clone();
        self.opening = Opening { place, branch: git::branch(&root), root, short: first.is_some() };
        self.draw();
        self.jobs = Some(worker::spawn(self.router.clone(), o, self.cancel.clone(), self.tx.clone()));
        if let Some(f) = first {
            self.submit(f);
        }
        if !self.router.has_model() && self.picker.is_none() {
            self.pick_provider();
        }
        self.draw();
    }

    // ---- tabs -------------------------------------------------------------------------------

    /// Trades the conversation on the screen for the one kept in that tab.
    fn trade(&mut self, tab: usize) {
        let kept = &mut self.crew[tab].view;
        std::mem::swap(&mut self.v, kept);
        self.screen.swap(&mut self.v.page);
        std::mem::swap(&mut self.v.page, &mut kept.page);
    }

    /// Makes a conversation the current one: 0 is the user's own.
    fn go(&mut self, to: usize) {
        if to == self.now || to > self.crew.len() {
            return;
        }
        if self.now > 0 {
            self.trade(self.now - 1);
        }
        if to > 0 {
            self.trade(to - 1);
        }
        self.now = to;
    }

    /// Does something in another conversation without showing it.
    fn within(&mut self, tab: usize, f: impl FnOnce(&mut Self)) {
        let shown = self.now;
        self.go(tab);
        f(self);
        self.go(shown);
    }

    fn view(&self, tab: usize) -> &View {
        match tab {
            _ if tab == self.now => &self.v,
            0 => &self.crew[self.now - 1].view,
            _ => &self.crew[tab - 1].view,
        }
    }

    /// The helpers work now, or their work is being combined.
    fn crew_works(&self) -> bool {
        !self.crew.is_empty() && self.view(0).running.iter().any(|r| r.name == "start_agents")
    }

    fn finished(&self) -> usize {
        self.crew.iter().filter(|t| t.end.is_some()).count()
    }

    fn drop_crew(&mut self) {
        self.go(0);
        self.crew.clear();
        self.tabs.clear();
    }

    fn mark(&self, i: usize) -> String {
        let t = &self.crew[i];
        match &t.end {
            _ if self.asking.iter().any(|a| a.q.from == Some(i)) => yellow("?"),
            Some((true, ..)) => green("✓"),
            Some(_) => red("✗"),
            None if t.since.is_none() => dim("·"),
            None => accent("●"),
        }
    }

    fn bar(&mut self) -> Vec<String> {
        self.tabs.clear();
        if self.crew.is_empty() {
            return vec![];
        }
        let cols = self.screen.full - 4;
        let own = if self.view(0).busy.is_none() { format!(" {}", green("✓")) } else { String::new() };
        let names = |long: bool| -> Vec<(String, String)> {
            let mut v = vec![("Main".to_string(), own.clone())];
            v.extend(self.crew.iter().enumerate().map(|(i, t)| {
                let name =
                    if long { format!("{} {}", i + 1, clean(&t.who.name)) } else { format!("{}", i + 1) };
                (name, format!(" {}", self.mark(i)))
            }));
            v
        };
        let size = |v: &[(String, String)]| v.iter().map(|(n, m)| width(n) + width(m) + 3).sum::<usize>();
        let mut all = names(true);
        if size(&all) > cols {
            all = names(false);
        }
        let (mut line, mut at) = (String::new(), 2);
        for (i, (n, m)) in all.iter().enumerate() {
            let label = format!(" {}{m} ", if i == self.now { selected(n) } else { dim(n) });
            let w = width(&label);
            let shown = if i == self.now { band(Band::Chosen, &label, w) } else { None };
            line += &shown.unwrap_or(label);
            line.push(' ');
            self.tabs.push((at, at + w));
            at += w + 1;
        }
        let help = if at + 14 <= cols { dim("← → switches") } else { String::new() };
        let line = format!("  {}", ends(&line, &help, cols));
        match self.screen.rows >= 16 {
            true => vec![line, format!("  {}", dim(&"─".repeat(cols)))],
            false => vec![line],
        }
    }

    /// `48s · $0.004`
    fn bill_of(&self, i: usize) -> String {
        let t = &self.crew[i];
        let secs = t.end.as_ref().map(|e| e.2).or(t.since.map(|s| s.elapsed().as_secs()));
        let s = &self.view(i + 1).status;
        let own = if s.own > 0.0 && !s.plan { format!(" · {}", round(s.own)) } else { String::new() };
        secs.map_or("waits".into(), |s| time(s) + &own)
    }

    /// Every helper with what it does now, for the main conversation.
    fn overview(&self, cols: usize) -> Vec<String> {
        let mut out = vec![];
        let tall = self.crew.len() <= 4 && self.screen.rows >= 24;
        let wide = self.crew.iter().map(|t| width(&clean(&t.who.name))).max().unwrap_or(0);
        for (i, t) in self.crew.iter().enumerate() {
            let step = match &t.end {
                Some((_, words, _)) => clean(words),
                None => t.step.clone(),
            };
            let name = clean(&t.who.name);
            // The states stand in one column.
            let gap = if tall { 0 } else { wide.saturating_sub(width(&name)) };
            let name = format!("{}  {}{}", accent(&(i + 1).to_string()), bold(&name), " ".repeat(gap));
            let step = format!("{} {}", self.mark(i), dim(&step));
            let bill = dim(&self.bill_of(i));
            if tall {
                out.push(format!("  {}", ends(&name, &bill, cols)));
                out.push(format!("     {}", fit(&step, cols.saturating_sub(3))));
                out.push(String::new());
            } else {
                out.push(format!("  {}", ends(&format!("{name}  {step}"), &bill, cols)));
            }
        }
        out
    }

    fn begin_crew(&mut self, members: Vec<Member>) {
        self.drop_crew();
        self.v.playing = true;
        for who in members {
            let view = View { root: who.root.clone(), activity: "Waiting".into(), ..View::default() };
            self.crew.push(Tab { who, view, since: None, end: None, step: "waits".into() });
        }
        for i in 1..=self.crew.len() {
            let task = self.crew[i - 1].who.task.clone();
            self.within(i, |a| a.show_user(&task));
        }
    }

    fn member(&mut self, i: usize, e: Event) {
        let Some(t) = self.crew.get_mut(i) else { return };
        let first = t.since.is_none();
        t.since.get_or_insert_with(Instant::now);
        match &e {
            Event::ToolStart { title, .. } => {
                t.step = clean(title).replace(&format!("{}/", t.who.root.display()), "")
            }
            Event::Thinking => t.step = "Thinking".into(),
            Event::Text(_) => t.step = "Writing".into(),
            _ => {}
        }
        self.within(i + 1, |a| {
            if first {
                a.v.busy = Some(Instant::now());
            }
            a.agent(e)
        });
    }

    fn end_member(&mut self, i: usize, ok: bool, words: String) {
        let Some(t) = self.crew.get_mut(i) else { return };
        let secs = t.since.map_or(0, |s| s.elapsed().as_secs());
        let again = t.end.is_some();
        let secs = t.end.as_ref().map_or(secs, |e| e.2);
        t.end = Some((ok, words.clone(), secs));
        let bill = self.bill_of(i);
        self.within(i + 1, |a| {
            a.end_work();
            a.v.queued.clear();
            let words = capital(&clean(&words));
            let words = if ok { green(&words) } else { yellow(&words) };
            if again {
                return a.say(&words);
            }
            a.screen.gap();
            a.screen
                .add(move |cols, _| vec![format!("  {}", ends(&words, &dim(&bill), cols.saturating_sub(4)))]);
            a.screen.gap();
        });
    }

    pub fn is_moving(&self) -> bool {
        self.view(0).busy.is_some()
            || self.v.busy.is_some()
            || self.ready.is_none()
            || self.leaving.is_some()
            || self.back.is_some()
            || self.v.revealing.is_some()
            || self.copied.is_some()
    }

    /// How long to wait for news before moving what moves. An idle app sleeps.
    pub fn pace(&self) -> Duration {
        let drawing = self.v.revealing.is_some() || self.v.running.iter().any(|r| r.making.is_some());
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
        if self.v.revealing.as_ref().is_some_and(|(_, t)| t.elapsed() >= picture::REVEAL) {
            self.settle();
        }
    }

    pub fn leave(&mut self) {
        self.cancel.stop();
        self.go(0);
        if self.v.revealing.is_some() {
            self.settle();
        }
        self.flush_text();
        let last = (self.v.status.spent > 0.0).then(|| {
            dim(&format!(
                "Used {} this session. Continue later with: touchdown resume",
                dollars(self.v.status.spent)
            ))
        });
        self.screen.finish(self.failed.take().map(|e| red(&e)).or(last));
    }

    // ---- start screen -----------------------------------------------------------------------

    /// The logo and the question, then what makes sense to do in this folder.
    fn opening(&self, o: &Opening) -> Vec<String> {
        let cols = self.screen.cols;
        if o.short {
            return vec![];
        }
        let wide = cols.saturating_sub(4).min(76);
        let art = if cols >= 40 && self.screen.rows >= 14 { logo::LOGO } else { [""; 3] };
        let left = art.iter().map(|l| width(l)).max().unwrap_or(0);
        let left = if left > 0 { left + 3 } else { 0 };
        let room = wide.saturating_sub(left);
        let branch = o.branch.as_ref().map_or(String::new(), |b| format!(" on {}", clean(b)));
        let place = tail(&o.place, room.saturating_sub(width(&branch))) + &branch;
        let ask = if self.ready.is_none() { "Reading the project" } else { "What is the goal?" };
        let words = [String::new(), bold(ask), dim(&place)];
        let lines = art.iter().zip(words).map(|(a, w)| {
            let gap = " ".repeat(left.saturating_sub(width(a)));
            fit(format!("{}{gap}{w}", accent(a)).trim_end(), wide)
        });
        let mut out: Vec<String> = lines.collect();
        // The rows stay when typing hides them, so nothing jumps.
        let ideas = self.offers(wide);
        out.push(String::new());
        if self.screen.rows >= 14 {
            out.push(String::new());
        }
        let blank = 3usize.saturating_sub(ideas.len());
        out.extend(ideas);
        out.extend(std::iter::repeat_n(String::new(), blank));
        // The widest line decides where the middle is.
        let last = out.len() - 1;
        let missing = wide.saturating_sub(width(&out[last]));
        out[last] += &" ".repeat(missing);
        out
    }

    fn can_choose(&self) -> bool {
        self.v.busy.is_none() && self.input.text.is_empty() && !self.v.ideas.is_empty()
    }

    fn offers(&self, cols: usize) -> Vec<String> {
        if !self.can_choose() {
            return vec![];
        }
        let lines = self.v.ideas.iter().enumerate().map(|(i, idea)| {
            let now = self.v.chosen == Some(i);
            let (label, note) = (clean(&idea.label), clean(&idea.note));
            let note = if now { "enter".to_string() } else { note };
            row(&label, &dim(&note), cols, now)
        });
        lines.collect()
    }

    fn choose(&mut self, act: Act) {
        self.v.chosen = None;
        match act {
            Act::Say(t) => {
                self.v.ideas.clear();
                self.v.playing |= self.v.goal.is_known() && t.starts_with("Fix");
                self.submit(t);
            }
            Act::Write(t) => self.input.set(&t),
            Act::Check => {
                self.v.playing = true;
                self.send(Job::Check, "Running the tests");
            }
            Act::Resume(id) => self.send(Job::Resume(id), "Opening"),
            Act::Diff => self.show_changes(""),
            Act::Undo => self.send(Job::Undo, "Undoing"),
        }
    }

    // ---- the panel --------------------------------------------------------------------------

    fn has_check(&self) -> bool {
        self.ready.as_ref().is_some_and(|r| r.tools.check.is_some())
    }

    /// What this session cost, if that is known.
    fn bill(&self) -> String {
        // Each agent reports what all of them have spent so far; the highest is the newest.
        let spent = (0..=self.crew.len()).map(|i| self.view(i).status.spent).fold(0.0, f64::max);
        match (self.v.status.plan, spent > 0.0) {
            (true, _) => "ChatGPT plan".into(),
            (_, true) => dollars((spent * 1000.0).ceil() / 1000.0),
            _ => String::new(),
        }
    }

    fn panel(&mut self) -> Vec<String> {
        self.spots.clear();
        let shown = self.router.config.read().unwrap().panel;
        let crew = self.now == 0 && self.crew_works();
        let full = crew || self.has_check() || !self.v.files.0.is_empty();
        let show = self.v.playing && full && shown && self.screen.full >= WIDE && self.screen.rows >= 12;
        self.screen.set_side(if show { SIDE } else { 0 });
        if !show {
            return vec![];
        }
        let (cols, rows) = (SIDE - 4, self.screen.rows - self.screen.top);
        let mut out = vec![String::new()];
        if crew {
            let (done, of) = (self.finished(), self.crew.len());
            let words = format!("{done} of {of} finished");
            out.extend([bold(&words), String::new(), goal::field(done, of, done == of, cols), String::new()]);
        } else if self.now > 0 && self.v.goal.last().is_none() {
            // A helper tests its own part by itself; the whole project is tested at the end.
            let words = match &self.crew[self.now - 1].end {
                Some((true, ..)) => bold(&green("finished")),
                Some(_) => bold(&yellow("not finished")),
                None => bold("working"),
            };
            out.extend([words, String::new()]);
        } else if self.has_check() {
            out.extend([self.v.goal.heading(), String::new(), self.v.goal.field(cols), String::new()]);
            let tests = self.v.goal.tests((rows / 3).max(3));
            if !tests.is_empty() {
                out.extend(tests);
                out.push(String::new());
            }
        }
        // While helpers work, their files count too.
        let mut list: Vec<(String, String, usize)> = vec![];
        for tab in 0..=(if crew { self.crew.len() } else { 0 }) {
            let tab = if crew { tab } else { self.now };
            let files = &self.view(tab).files;
            list.extend(files.0.iter().zip(files.list(cols)).map(|(f, l)| (f.name.clone(), l, tab)));
        }
        if !list.is_empty() {
            out.push(dim("changed"));
            let room = rows.saturating_sub(out.len() + 3).max(1);
            for (name, l, tab) in list.iter().take(room) {
                self.spots.push((out.len(), name.clone(), *tab));
                out.push(l.clone());
            }
            if list.len() > room {
                out.push(dim(&format!("{} more", list.len() - room)));
            }
        }
        out.truncate(rows - 2);
        out.resize(rows - 2, String::new());
        out.push(ends(&dim(&self.bill()), &dim("ctrl+p hides"), cols));
        out
    }

    /// The panel as one line, for small windows and for people who closed it.
    fn folded(&self) -> Option<String> {
        if !self.v.playing || self.screen.side > 0 {
            return None;
        }
        let cols = self.screen.cols.saturating_sub(4);
        let left = if self.now == 0 && self.crew_works() {
            let (done, of) = (self.finished(), self.crew.len());
            format!("{} {done} of {of} finished", goal::field(done, of, done == of, (cols / 4).min(30)))
        } else if self.has_check() {
            format!("{} {}", self.v.goal.field((cols / 4).min(30)), self.v.goal.heading())
        } else {
            String::new()
        };
        let n = self.v.files.0.len();
        let files = match n {
            0 => String::new(),
            1 => "1 file".into(),
            n => format!("{n} files"),
        };
        let right: Vec<String> = [files, self.bill()].into_iter().filter(|s| !s.is_empty()).collect();
        Some(format!("  {}", ends(&left, &dim(&right.join(" · ")), cols)))
    }

    fn turn_panel(&mut self) {
        let show = !self.router.config.read().unwrap().panel;
        self.router.config.write().unwrap().panel = show;
        let home = self.router.home();
        let saved = Config::load(home).and_then(|mut c| {
            c.panel = show;
            c.save(home)
        });
        if let Err(e) = saved {
            self.say(&red(&clean(&e)));
        }
    }

    /// Everything that changed, or only the file with this name.
    fn show_changes(&mut self, name: &str) {
        self.v.files.look_again();
        let chosen: Vec<(String, String, Vec<DiffLine>)> = self
            .v
            .files
            .0
            .iter()
            .filter(|f| f.name.contains(name))
            .map(|f| (clean(&f.name), f.size(), f.diff.clone().unwrap_or_default()))
            .collect();
        if chosen.is_empty() {
            return self.say(&dim("Nothing has changed in this conversation."));
        }
        self.settle();
        for (name, size, diff) in chosen {
            self.screen.add(move |cols, _| {
                let mut lines = vec![step("diff", &name, &size, cols)];
                lines
                    .extend(diff_lines(&diff, 5000, cols.saturating_sub(4)).iter().map(|l| format!("  {l}")));
                lines
            });
            self.screen.gap();
        }
    }

    /// A finished picture joins the conversation, before anything newer.
    fn settle(&mut self) {
        if !self.v.reads.is_empty() {
            let files = std::mem::take(&mut self.v.reads).join(", ");
            self.screen.add(move |cols, _| read_lines(&files, cols));
            self.screen.gap();
        }
        if let Some((p, _)) = self.v.revealing.take() {
            self.screen.add(move |cols, rows| {
                let size = picture::room(p.shape(), cols, rows);
                p.lines(size, 1.0, 0.0).iter().map(|l| format!("  {l}")).collect()
            });
            self.screen.gap();
        }
    }

    /// Without the project's folder in front of paths, which says nothing new.
    fn inside(&self, s: &str) -> String {
        clean(s).replace(&format!("{}/", self.v.root.display()), "")
    }

    // ---- output -----------------------------------------------------------------------------

    fn block(&mut self, first: &str, text: &str) {
        self.settle();
        self.screen.text(first, text);
    }

    fn say(&mut self, text: &str) {
        self.settle();
        self.screen.gap();
        self.block("  ", text);
        self.screen.gap();
    }

    fn text_line(&mut self, l: &str) {
        let shown = self.v.markdown.line(l);
        if shown.is_empty() && self.v.first_text {
            return;
        }
        if std::mem::replace(&mut self.v.first_text, false) {
            self.settle();
            self.screen.gap();
        }
        self.block("  ", &shown);
    }

    fn add_text(&mut self, t: &str) {
        self.v.text += &clean(t);
        while let Some(i) = self.v.text.find('\n') {
            let line: String = self.v.text.drain(..=i).collect();
            self.text_line(line.trim_end());
        }
    }

    fn flush_text(&mut self) {
        let rest = std::mem::take(&mut self.v.text);
        if !rest.trim().is_empty() {
            self.text_line(rest.trim_end());
        }
        if !std::mem::replace(&mut self.v.first_text, true) {
            self.screen.gap();
        }
        self.v.markdown = Markdown::default();
    }

    fn show_user(&mut self, t: &str) {
        self.flush_text();
        self.settle();
        self.screen.gap();
        self.block("  ", &clean(t).lines().map(bold).collect::<Vec<_>>().join("\n"));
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
                    let own = own.split(touchdown_core::prompt::NOTE).next().unwrap_or(own);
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
                        let (verb, rest) = verb(&title);
                        let right = if ok { String::new() } else { red("failed") };
                        self.screen.add(move |cols, _| vec![step(&verb, &rest, &right, cols)]);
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
        Some((dir, self.v.status.session.clone()))
    }

    // ---- messages ---------------------------------------------------------------------------

    pub fn handle(&mut self, m: Msg) {
        // News belongs to the main conversation, whichever is on the screen.
        match m {
            Msg::Term(e) => self.term(e),
            Msg::Agent(Event::Member(i, e)) => self.member(i, *e),
            Msg::Agent(Event::MemberEnd(i, ok, words)) => self.end_member(i, ok, words),
            Msg::Picture(Some(i), id, p) => self.within(i + 1, |a| a.news(Msg::Picture(None, id, p))),
            m => self.within(0, |a| a.news(m)),
        }
        self.go_on();
    }

    fn news(&mut self, m: Msg) {
        match m {
            Msg::Term(_) => {}
            Msg::Agent(e) => self.agent(e),
            Msg::Ask(q, reply) => {
                self.asking.push(Asking { q, reply, since: Instant::now(), why: None });
                self.bell(5);
            }
            Msg::Picture(_, id, p) => {
                if let Some(m) =
                    self.v.running.iter_mut().find(|r| r.id == id).and_then(|r| r.making.as_mut())
                {
                    m.done = Some(p);
                }
            }
            Msg::Ready(r) => {
                self.v.status = r.status.clone();
                let mut r = r;
                let history = std::mem::take(&mut r.history);
                self.ready = Some(r);
                self.v.busy = None;
                self.new_game();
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
            Msg::Done(r, files) => self.done(r, &files),
            Msg::Ideas(ideas, last) => {
                // Too late once something else is going on.
                if self.v.busy.is_none() && self.screen.is_empty() {
                    self.v.chosen = (!ideas.is_empty()).then_some(0);
                    self.v.ideas = ideas;
                    if let Some(l) = last {
                        self.v.goal.see(l);
                    }
                }
            }
            Msg::Tested(ok, ideas) => {
                self.end_work();
                let words = self.v.goal.words();
                self.say(&if ok { green(&capital(&words)) } else { yellow("The tests do not pass yet.") });
                self.v.ideas = if ok { vec![] } else { ideas };
                self.v.chosen = (!self.v.ideas.is_empty()).then_some(0);
            }
            Msg::Say(r) => {
                self.end_work();
                self.v.files.look_again();
                match r {
                    Ok(s) => self.say(&clean(&s)),
                    Err(e) => self.say(&red(&here(&e))),
                }
            }
            Msg::Connected(id, r, fresh) => {
                if let Some(f) = fresh {
                    self.v.status = f.status.clone();
                    self.ready = Some(*f);
                }
                self.connected(&id, r);
            }
            Msg::Cleared => {
                self.end_work();
                self.new_game();
                self.screen.clear();
            }
            Msg::Back(history, note) => {
                self.end_work();
                self.v.files.look_again();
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
                            let l = self.v.markdown.line(l);
                            self.block("  ", &l);
                        }
                        self.v.markdown = Markdown::default();
                        self.screen.gap();
                    }
                    Err(e) => self.say(&red(&clean(&e))),
                }
            }
            Msg::Found(r) => match r {
                Ok(f) => {
                    let line = |k: &Skill| {
                        let what = format!("{} · {}", fetch::contents(k), clean(&k.description));
                        format!("{}  {}", bold(&clean(&k.name)), dim(&what))
                    };
                    let mut all: Vec<(String, String)> =
                        f.skills.iter().map(|k| (k.name.clone(), line(k))).collect();
                    if all.len() > 1 {
                        all.insert(0, (String::new(), bold(&format!("All {}", all.len()))));
                    }
                    self.picker = Some(Picker { what: Pick::Skill(f), all, filter: String::new(), at: 0 });
                }
                Err(e) => self.say(&red(&clean(&e))),
            },
            Msg::Trusted(r) => {
                match r {
                    Ok(true) => self.command("skills", ""),
                    Ok(false) => self.say(&dim("They stay off.")),
                    Err(e) => self.say(&red(&clean(&e))),
                };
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
        if self.v.busy.is_some_and(|b| b.elapsed().as_secs() >= after) {
            let _ = std::io::stderr().write_all(b"\x07");
        }
    }

    fn new_game(&mut self) {
        self.drop_crew();
        (self.v.goal, self.v.files) = Default::default();
        (self.v.playing, self.v.chosen) = (false, None);
        self.v.ideas.clear();
        self.v.reads.clear();
    }

    fn end_work(&mut self) {
        self.settle();
        self.flush_text();
        self.v.busy = None;
        self.v.running.clear();
        self.v.activity.clear();
    }

    fn done(&mut self, r: Result<Outcome, String>, files: &[String]) {
        self.bell(30);
        let took = self.v.busy.map_or(0, |b| b.elapsed().as_secs());
        self.end_work();
        let root = self.opening.root.clone();
        self.v.files.named(&root, files);
        self.v.files.look_again();
        self.v.playing |= !files.is_empty();
        let cost = self.v.status.spent - self.spent_before;
        let priced = self.v.status.price_known && !self.v.status.plan;
        let bill = if priced { format!(" · {}", round(cost)) } else { String::new() };
        let end = dim(&format!("{}{bill}", time(took)));
        let words = match &r {
            // Said only when the project's own check really passed.
            Ok(Outcome::Passed) => {
                let said = self.v.goal.last().map_or("the check passes".into(), passed);
                format!("{} {}.", bold(&green("Touchdown.")), capital(&said))
            }
            Ok(Outcome::Finished) => "Done".into(),
            // No tests, so nobody knows whether it does the right thing.
            Ok(Outcome::Builds) => "Done. It builds; there are no tests to say more.".into(),
            Ok(Outcome::Failing) => yellow(
                match self.v.goal.open() {
                    0 => "The check still fails".to_string(),
                    1 => "1 test still fails".into(),
                    n => format!("{n} tests still fail"),
                }
                .as_str(),
            ),
            Ok(Outcome::Stopped) => "Stopped".into(),
            Err(e) => return self.end_with_error(e),
        };
        self.screen.gap();
        self.screen.add(move |cols, _| vec![format!("  {}", ends(&words, &end, cols.saturating_sub(4)))]);
        self.screen.gap();
        if !files.is_empty() {
            let undo = self.ready.as_ref().is_some_and(|r| r.tools.undo.is_some());
            let git = self.opening.root.join(".git").exists();
            let say = "Commit what you just changed, with a short message. Leave everything else alone.";
            self.v.ideas = [
                git.then(|| Idea::new("Commit this", Act::Say(say.into()))),
                Some(Idea::new("Show all changes", Act::Diff)),
                undo.then(|| Idea::new("Undo", Act::Undo)),
            ]
            .into_iter()
            .flatten()
            .collect();
        }
        self.unread();
        self.v.queued.clear();
    }

    fn end_with_error(&mut self, e: &str) {
        self.say(&red(&here(e)));
        self.unread();
        self.v.queued.clear();
    }

    fn unread(&mut self) {
        // Anything typed but never read goes back to the box instead of being lost.
        if let Some(rd) = &self.ready {
            let left: Vec<String> = rd.inbox.lock().unwrap().drain(..).collect();
            if !left.is_empty() && self.input.text.is_empty() {
                self.input.set(&left.join("\n"));
                self.v.queued.clear();
            }
        }
    }

    fn agent(&mut self, e: Event) {
        match e {
            Event::Text(t) => {
                self.v.activity = "Writing".into();
                self.add_text(&t)
            }
            Event::TextEnd => self.flush_text(),
            Event::Thinking => self.v.activity = "Thinking".into(),
            Event::Writing(tool) => {
                self.v.activity = match tool.as_str() {
                    "edit_file" | "write_file" => "Writing code",
                    "shell" => "Preparing a command",
                    _ => "Working",
                }
                .into();
            }
            Event::ToolStart { id, title, name, path } => {
                self.flush_text();
                self.v.running.push(Running {
                    id,
                    title: clean(&title),
                    name,
                    path,
                    note: String::new(),
                    since: Instant::now(),
                    making: None,
                });
            }
            Event::ToolProgress { id, text } => {
                if let Some(r) = self.v.running.iter_mut().find(|r| r.id == id) {
                    r.note = clean(&text);
                }
            }
            Event::Making { id, what, prompt, shape, label } => {
                if let Some(r) = self.v.running.iter_mut().find(|r| r.id == id) {
                    let prompt = clean(&prompt).replace('\n', " ");
                    r.making = Some(Making { what, prompt, shape, label, done: None });
                }
            }
            // Arrives as `Msg::Picture`, made small on the way.
            Event::Picture { .. } => {}
            Event::Checked(c) => {
                self.v.playing = true;
                self.v.goal.see(c);
            }
            Event::ToolEnd { id, title, ok, summary, diff, change, .. } => {
                let at = self.v.running.iter().position(|r| r.id == id);
                let tool = at.map(|i| self.v.running.remove(i));
                if let Some(c) = change {
                    if !is_prose(&c.path) {
                        self.v.goal.changed();
                    }
                    self.v.files.edited(&self.v.root, &c);
                    self.v.playing = true;
                }
                if ok && tool.as_ref().is_some_and(|t| t.name == "read_file") {
                    let path = tool.and_then(|t| t.path).map_or(String::new(), |p| self.inside(&p));
                    if !self.v.reads.contains(&path) {
                        self.v.reads.push(path);
                    }
                    self.v.activity = "Thinking".into();
                    return;
                }
                self.settle();
                if tool.as_ref().is_some_and(|t| t.name == "start_agents") && !self.crew.is_empty() {
                    return self.end_crew(&clean(&summary), ok);
                }
                let made = tool.and_then(|r| r.making?.done);
                self.v.activity = "Thinking".into();
                let (verb, rest) = verb(&self.inside(&title));
                let summary = self.inside(&summary);
                let is_check = title.starts_with("Check");
                let changed = !diff.is_empty();
                self.screen.add(move |cols, _| {
                    let room = cols.saturating_sub(12);
                    let right = match (ok, changed) {
                        (true, true) => sizes(&summary),
                        (true, _) => dim(&summary),
                        _ => red(&summary),
                    };
                    // A failure's reason matters more than keeping it on one line.
                    let mut lines = if ok || width(&rest) + width(&summary) + 2 <= room {
                        vec![step(&verb, &rest, &right, cols)]
                    } else {
                        let reason =
                            wrap(&summary, room).into_iter().map(|l| format!("         {}", red(&l)));
                        std::iter::once(step(&verb, &rest, "", cols)).chain(reason).collect()
                    };
                    let diff = diff_lines(&diff, 14, cols.saturating_sub(4));
                    lines.extend(diff.iter().map(|l| format!("  {l}")));
                    lines
                });
                self.v.revealing = made.map(|p| (p, Instant::now()));
                if changed || self.v.running.is_empty() && is_check {
                    self.screen.gap();
                }
            }
            Event::Retry(why) => {
                self.v.text.clear();
                self.v.first_text = true;
                self.v.activity = clean(&why);
            }
            Event::Notice(n) => {
                self.flush_text();
                self.say(&dim(&clean(&n)));
            }
            Event::Status(s) => self.v.status = s,
            Event::Crew(members) => self.begin_crew(members),
            Event::Changed(c) => {
                let root = self.v.root.clone();
                self.v.files.edited(&root, &c);
                self.v.playing = true;
            }
            Event::Member(..) | Event::MemberEnd(..) => {}
            Event::Steered(t) => {
                self.v.queued.retain(|q| !t.contains(q.as_str()));
                self.show_user(&t);
            }
        }
    }

    /// How each helper ended stays in the conversation.
    fn end_crew(&mut self, summary: &str, ok: bool) {
        self.v.activity = "Thinking".into();
        self.screen.gap();
        for (i, t) in self.crew.iter().enumerate() {
            let words = t.end.as_ref().map_or(String::new(), |e| clean(&e.1));
            let left = format!(
                "{}  {}  {} {}",
                accent(&(i + 1).to_string()),
                bold(&clean(&t.who.name)),
                self.mark(i),
                dim(&words)
            );
            let right = dim(&self.bill_of(i));
            self.screen
                .add(move |cols, _| vec![format!("  {}", ends(&left, &right, cols.saturating_sub(4)))]);
        }
        self.screen.gap();
        let words = capital(summary);
        self.say(&if ok { dim(&words) } else { red(&words) });
    }

    // ---- commands ---------------------------------------------------------------------------

    fn send(&mut self, job: Job, activity: &str) {
        self.v.busy = Some(Instant::now());
        self.v.activity = activity.into();
        self.v.ideas.clear();
        self.v.chosen = None;
        self.spent_before = self.v.status.spent;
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
        // Copied from a website; no model is needed to understand it.
        if fetch::is_line(&text) {
            self.go(0);
            return self.command("skills", &format!("add {text}"));
        }
        if self.now > 0 {
            let here = ["/diff", "/help", "/mode", "/cost", "/quit", "/exit"];
            let word = text.split_whitespace().next().unwrap_or("");
            let t = &self.crew[self.now - 1];
            if t.end.is_none() && !text.starts_with('/') {
                t.who.inbox.lock().unwrap().push_back(text.clone());
                return self.v.queued.push(text);
            }
            // A helper that is done cannot answer any more, so the main agent does.
            if !here.contains(&word) {
                self.go(0);
            }
        }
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
        if self.v.busy.is_some() {
            r.inbox.lock().unwrap().push_back(text.clone());
            // In the main conversation the user speaks to everyone.
            let working = self.crew.iter().filter(|t| t.end.is_none());
            working.for_each(|t| t.who.inbox.lock().unwrap().push_back(text.clone()));
            self.v.queued.push(text);
            return;
        }
        if !self.router.has_model() {
            self.kept = Some(text);
            return self.pick_provider();
        }
        self.drop_crew();
        self.v.goal.begin();
        self.show_user(&text);
        self.send(Job::Turn(text), "Thinking");
    }

    /// A goal that was typed before there was a model starts once there is one, or goes back to the input.
    fn go_on(&mut self) {
        let free = self.v.busy.is_none() && self.picker.is_none() && self.form.is_none();
        let Some(text) = self.kept.take_if(|_| free) else { return };
        if self.router.has_model() {
            self.submit(text);
        } else if self.input.text.is_empty() {
            self.input.set(&text);
        }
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
        let while_busy = matches!(
            name,
            "help" | "cost" | "mode" | "effort" | "skills" | "brain" | "btw" | "context" | "diff"
        );
        if self.v.busy.is_some() && !while_busy {
            return self.say(&dim("Wait for the current work, or press Esc to stop it."));
        }
        match name {
            "help" => {
                let mut t = String::new();
                for (c, d) in COMMANDS {
                    t += &format!("{} {}\n", code(&format!("{c:<11}")), d);
                }
                t += "\nEnter sends, Alt+Enter or \\ then Enter adds a line. Esc stops. Shift+Tab changes the mode. Ctrl+P hides the panel.\n@file adds a file or picture. You can type while it works; it reads your message at the next step.\nScroll with the mouse wheel or Page Up and Page Down. Mark text with the mouse to copy it.";
                self.say(&t);
            }
            "model" if args.is_empty() => self.pick_model(),
            "model" => self.use_model(args),
            "login" | "connect" => match args.split_whitespace().next() {
                Some(id) => self.login(&id.to_lowercase()),
                None => self.pick_provider(),
            },
            "diff" => self.show_changes(args),
            "undo" => self.send(Job::Undo, "Undoing"),
            "continue" => {
                self.drop_crew();
                self.v.goal.begin();
                self.show_user("/continue");
                self.send(Job::GoOn, "Thinking");
            }
            "effort" => {
                if let Some(t) = Think::parse(args) {
                    self.router.config.write().unwrap().effort = t;
                } else if !args.is_empty() {
                    return self.say(&dim("The choices are auto, low, medium and high."));
                }
                let now = self.router.config.read().unwrap().effort;
                self.say(&dim(match now {
                    Think::Auto => {
                        "Effort auto: as the model does by itself, and high once the check has failed."
                    }
                    Think::Low => {
                        "Effort low: quicker and cheaper. Models that have no such setting ignore it."
                    }
                    Think::Medium => "Effort medium. Models that have no such setting ignore it.",
                    Think::High => {
                        "Effort high: slower and dearer. Models that have no such setting ignore it."
                    }
                }));
            }
            "rewind" => self.pick_point(),
            "btw" if args.is_empty() => {
                self.say(&dim("Write the question after it: /btw why is this file so long?"))
            }
            "btw" => {
                self.flush_text();
                self.block("  ", &dim(&format!("/btw {}", clean(args))));
                self.screen.gap();
                let (tools, s) = (self.ready.as_ref().unwrap().tools.clone(), self.v.status.clone());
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
                    .map(|s| (s.id.clone(), format!("{:<15} {}", ago(s.time), clean(&s.title))))
                    .collect();
                if all.is_empty() {
                    return self.say(&dim("There are no earlier conversations here."));
                }
                self.picker = Some(Picker { what: Pick::Session, all, filter: args.into(), at: 0 });
            }
            "parallel" => {
                let goals: Vec<String> =
                    args.split('|').map(|g| g.trim().to_string()).filter(|g| !g.is_empty()).collect();
                if goals.is_empty() {
                    return self.say(&dim("Say what to do, in your own words: /parallel tests for login, search and settings. Or just ask for agents in a normal message."));
                }
                if !self.ready.as_ref().unwrap().tools.specs.iter().any(|t| t.name == "start_agents") {
                    return self.say(&dim(
                        "Agents need a git project, because each works in its own copy. Run: git init",
                    ));
                }
                self.submit(match goals.len() {
                    1 => {
                        format!("Split this between several agents that work at the same time: {}", goals[0])
                    }
                    _ => format!(
                        "Give each of these tasks to its own agent, all at the same time:\n- {}",
                        goals.join("\n- ")
                    ),
                });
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
                let s = &self.v.status;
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
            "skills" | "skill" => self.skills(args),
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
                let known = self.ready.as_ref().unwrap().tools.skills().iter().any(|s| s.name == name);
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

    fn skills(&mut self, args: &str) {
        const HOW: &str =
            "Add one: /skills add <GitHub link>. Or paste the link in a message and say what it is.";
        let tools = self.ready.as_ref().unwrap().tools.clone();
        let (word, rest) = args.split_once(char::is_whitespace).unwrap_or((args, ""));
        match word {
            "" | "list" => {
                let off = tools.refresh_skills();
                let mut t: Vec<String> = tools
                    .skills()
                    .iter()
                    .map(|s| format!("{} {}", code(&format!("/{}", clean(&s.name))), clean(&s.description)))
                    .collect();
                if t.is_empty() {
                    t.push(dim("No skills yet. A skill teaches the agent a task."));
                }
                if !off.is_empty() {
                    let names = clean(&off.join(", "));
                    t.push(yellow(&format!(
                        "New in this project and still off: {names}. Turn on: /skills trust"
                    )));
                }
                self.say(&format!("{}\n\n{}", t.join("\n"), dim(HOW)));
            }
            "add" if rest.trim().is_empty() => self.say(&dim(HOW)),
            "add" => {
                self.say(&dim("Getting the skill"));
                let (tx, text) = (self.tx.clone(), rest.to_string());
                std::thread::spawn(move || {
                    let r = fetch::fetch(tools.router.home(), &text, &[], &Cancel::default());
                    let _ = tx.send(Msg::Found(r));
                });
            }
            "remove" => {
                let r = fetch::remove(tools.router.home(), rest.trim());
                tools.refresh_skills();
                self.say(&match r {
                    Ok(()) => dim(&format!("Removed {}.", clean(rest.trim()))),
                    Err(e) => red(&clean(&e)),
                });
            }
            "trust" => {
                let (tx, home) = (self.tx.clone(), self.router.home().clone());
                std::thread::spawn(move || {
                    let r = worker::trust(&home, &tools.root, &*tools.ui);
                    tools.refresh_skills();
                    let _ = tx.send(Msg::Trusted(r));
                });
            }
            // A bare link after /skills can only mean one thing.
            _ if word.contains('/') || word.starts_with("npx") => self.skills(&format!("add {args}")),
            _ => self.say(&dim("/skills lists them. Also: /skills add, /skills remove <name>")),
        }
    }

    fn add_skills(&mut self, found: &Found, name: &str) {
        let tools = self.ready.as_ref().unwrap().tools.clone();
        let chosen = found.skills.iter().filter(|k| name.is_empty() || k.name == name);
        let mut added = vec![];
        for k in chosen {
            match fetch::install(tools.router.home(), k) {
                Ok(k) => added.push(code(&format!("/{}", clean(&k.name)))),
                Err(e) => self.say(&red(&clean(&e))),
            }
        }
        tools.refresh_skills();
        if !added.is_empty() {
            let it = if added.len() == 1 { "it" } else { "them" };
            let list = added.join(" ");
            self.say(&format!(
                "{} {list}\n{}",
                green("Added"),
                dim(&format!("Use {it} now, or just describe the task."))
            ));
        }
    }

    /// A bar for each part of what the model gets with every request.
    fn context(&self) -> String {
        let Some((dir, id)) = self.saved() else { return String::new() };
        let (system, history) = Session::read(&dir, &id).unwrap_or_default();
        let parts = breakdown(&system, &history, &self.ready.as_ref().unwrap().tools.specs);
        let all: usize = parts.iter().map(|p| p.1).sum();
        let size = self.v.status.context_size.max(1) as usize;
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
        let new = !self.router.has_model();
        let about = |id: &str, about: &str| match connect::key_from_env(id) {
            Some((var, _)) => format!("key found in {var}"),
            None if ready.iter().any(|r| r == id) || home.key(id, None).is_some() => "connected".into(),
            None if new && connect::is_running(id) => "running on this computer, free".into(),
            None => about.to_string(),
        };
        let line = |name: &str, about: String| format!("{name:<16} {}", dim(&about));
        let mut all: Vec<(String, String)> = connect::PROVIDERS
            .iter()
            .map(|(id, name, what, _)| (id.to_string(), line(name, about(id, what))))
            .collect();
        // Searching comes later; without a model there is nothing to search for.
        if !new {
            all.extend(touchdown_models::web::SEARCH.iter().map(|(id, ..)| {
                let what = if *id == "searxng" { "web search on your own server" } else { "web search" };
                (id.to_string(), line(id, about(id, what)))
            }));
        }
        self.picker = Some(Picker { what: Pick::Provider, all, filter: String::new(), at: 0 });
    }

    fn login(&mut self, id: &str) {
        let login = Login { id: id.into(), url: None, key: None };
        let mut left = connect::fields(&self.router, id);
        if !self.router.has_model() && connect::key_from_env(id).is_some() {
            left.retain(|f| *f != Field::Key);
        }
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
            // The first model is what the next session starts with too.
            if !self.router.has_model() {
                let saved = Config::load(self.router.home()).and_then(|mut c| {
                    c.model = name.into();
                    c.save(self.router.home())
                });
                if let Err(e) = saved {
                    return self.say(&red(&clean(&e)));
                }
                self.router.config.write().unwrap().model = name.into();
            }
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
                .flat_map(|r| r.tools.skills())
                .map(|s| (format!("/{}", s.name), s.description));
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
            MouseEventKind::Down(MouseButton::Left) if at.0 == 0 && !self.tabs.is_empty() => {
                if let Some(i) = self.tabs.iter().position(|t| (t.0..t.1).contains(&at.1)) {
                    self.go(i);
                }
            }
            MouseEventKind::Down(MouseButton::Left) if self.screen.side > 0 && at.1 >= self.screen.cols => {
                let row = at.0.wrapping_sub(self.screen.top);
                if let Some((_, name, tab)) = self.spots.iter().find(|s| s.0 == row).cloned() {
                    self.go(tab);
                    self.screen.up = 0;
                    self.show_changes(&name);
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
        // Any other key means the user changed their mind.
        self.leaving = None;
        if k.code != KeyCode::Esc {
            self.back = None;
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
            KeyCode::Char('p') if ctrl => self.turn_panel(),
            KeyCode::Down if self.can_choose() => {
                self.v.chosen = Some(self.v.chosen.map_or(0, |i| (i + 1).min(self.v.ideas.len() - 1)));
            }
            KeyCode::Up if self.can_choose() && self.v.chosen.is_some() => {
                // On the start screen the first stays chosen; later, up goes back to the text box.
                let first = if self.screen.is_empty() { Some(0) } else { None };
                self.v.chosen = self.v.chosen.and_then(|i| i.checked_sub(1)).or(first);
            }
            KeyCode::Enter if self.can_choose() && self.v.chosen.is_some() => {
                let act = self.v.ideas[self.v.chosen.unwrap()].act.clone();
                self.choose(act);
            }
            KeyCode::Enter => {
                let t = self.input.take();
                self.submit(t);
            }
            KeyCode::Left | KeyCode::Right if !self.crew.is_empty() && self.input.text.is_empty() => {
                let n = self.crew.len() + 1;
                let step = if k.code == KeyCode::Right { 1 } else { n - 1 };
                self.go((self.now + step) % n);
            }
            KeyCode::BackTab => self.set_mode(worker::next_mode(self.mode)),
            KeyCode::Esc if self.v.busy.is_some() => self.stop(),
            KeyCode::Esc if !self.input.text.is_empty() => self.input.set(""),
            KeyCode::Esc if self.now > 0 => self.go(0),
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

    /// In a helper's tab this stops only that one.
    fn stop(&mut self) {
        match self.now {
            0 => self.cancel.stop(),
            i => self.crew[i - 1].who.cancel.stop(),
        }
        self.v.activity = "Stopping".into();
    }

    fn interrupt(&mut self) {
        if let Some(a) = (!self.asking.is_empty()).then(|| self.asking.remove(0)) {
            let _ = a.reply.send(Answer::No(None));
            self.stop();
        } else if self.picker.take().is_some() || self.form.take().is_some() {
        } else if self.v.busy.is_some() {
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
                    Pick::Skill(found) => self.add_skills(&found, &v),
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
        let tabs = self.bar();
        self.screen.top = tabs.len();
        let side = self.panel();
        let cols = self.screen.cols;
        let spin: String =
            (0..DOTS).map(|i| if i == self.frame / 3 % DOTS { accent("●") } else { dim("●") }).collect();
        let head = if self.screen.is_empty() { self.opening(&self.opening) } else { vec![] };
        let mut f: Vec<String> = vec![];
        if !self.v.reads.is_empty() {
            f.extend(read_lines(&self.v.reads.join(", "), cols));
            f.push(String::new());
        }
        if !self.v.text.trim().is_empty() {
            f.extend(wrap(&self.v.text, cols.saturating_sub(4)).iter().map(|l| format!("  {l}")));
            f.push(String::new());
        }
        if let Some((p, t)) = &self.v.revealing {
            let size = picture::room(p.shape(), cols, self.screen.rows);
            let t = t.elapsed().as_secs_f64();
            f.extend(p.lines(size, t / picture::REVEAL.as_secs_f64(), t).iter().map(|l| format!("  {l}")));
            f.push(String::new());
        }
        // One at a time gets the large view; the others stay lines.
        let large = self.v.running.iter().find_map(|r| Some((r, r.making.as_ref()?)));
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
        if self.now == 0 && self.crew_works() {
            f.extend(self.overview(cols - 4));
        }
        let crew = !self.crew.is_empty();
        for r in self.v.running.iter().filter(|r| Some(r.id) != shown).take(8) {
            // The helpers have lines of their own until their work is combined.
            if r.name == "start_agents" && crew && self.finished() < self.crew.len() {
                continue;
            }
            let t = r.since.elapsed().as_secs();
            let clock = if t > 1 { time(t) + " · " } else { String::new() };
            let title = match r.title.strip_prefix("Check ") {
                Some(c) => format!("Running {c}"),
                None => r.title.clone(),
            };
            let note = dim(&fit(&r.note, cols / 3));
            f.push(format!(
                "  {}",
                ends(&format!("{spin} {title}  {note}"), &dim(&format!("{clock}esc stops")), cols - 4)
            ));
        }
        if let (Some(b), true) = (self.v.busy, self.v.running.is_empty() && self.asking.is_empty()) {
            let clock = dim(&format!("{} · esc stops", time(b.elapsed().as_secs())));
            f.push(format!("  {}", ends(&format!("{spin} {}", self.v.activity), &clock, cols - 4)));
        } else if self.ready.is_none() && !self.quit && head.is_empty() {
            f.push(format!("  {spin} {}", dim("Reading the project")));
        }
        for q in &self.v.queued {
            f.push(dim(&fit(&format!("  {} (will be read next)", clean(q).replace('\n', " ")), cols - 2)));
        }
        if !self.screen.is_empty() && self.asking.is_empty() && self.picker.is_none() && self.form.is_none() {
            f.extend(self.offers(cols - 4).iter().map(|l| format!("  {l}")));
        }
        // What happens now follows the conversation; the input below keeps its place.
        let mut live = std::mem::take(&mut f);
        if !live.is_empty() {
            live.push(String::new());
        }
        if let Some(l) = self.folded() {
            f.push(l);
        }
        f.push(format!("  {}", dim(&"─".repeat(cols.saturating_sub(4)))));
        let mut cursor;
        if let Some(a) = self.asking.first() {
            f.push(format!("  {}", bold(&yellow(&clean(&a.q.title)))));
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
                f.extend(rows.iter().map(|r| format!("  {r}")));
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
                "  {} {}",
                bold(match &p.what {
                    Pick::Model => "Model:",
                    Pick::Provider => "Connect:",
                    Pick::Session => "Conversation:",
                    Pick::Point => "Go back to before:",
                    Pick::Back(..) => "Take back:",
                    Pick::Skill(_) => "Add a skill:",
                }),
                p.filter
            ));
            cursor = (f.len() - 1, width(f.last().unwrap()));
            let place = format!("   {} of {}", (p.at + 1).min(shown.len()), shown.len());
            *f.last_mut().unwrap() += &dim(&place);
            if matches!(p.what, Pick::Provider) && !self.router.has_model() {
                let words = "Touchdown works with the model you choose. Your ChatGPT plan works, and models on this computer are free. Keys stay on this computer.";
                f.extend(wrap(&dim(words), cols - 4).into_iter().map(|l| format!("  {l}")));
            }
            if let Pick::Skill(found) = &p.what {
                let from = format!(
                    "From {}. A skill tells the agent how to work, so add only what you trust.",
                    clean(&found.from)
                );
                f.extend(wrap(&dim(&from), cols - 4).into_iter().map(|l| format!("  {l}")));
            }
            let room = self.screen.rows.saturating_sub(8).clamp(3, 20);
            let first = p.at.saturating_sub(room - 1);
            for (i, (_, l)) in shown.iter().enumerate().skip(first).take(room) {
                f.push(format!("  {}", row(l, "", cols - 4, i == p.at)));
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
            f.push(format!("  {}", bold(&ask)));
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
            for r in &rows {
                f.push(format!("  {r}"));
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
            for r in rows.iter().skip(first).take(room) {
                f.push(format!("  {}", clean(r)));
            }
            let hints = self.suggestions();
            let corner = self.corner();
            // The last typed line shares its row with the mode, if there is space.
            let last = f.last_mut().unwrap();
            if self.input.text.is_empty() {
                // A warning or the mode matters more than the hint.
                let hint = format!(" {}", self.placeholder());
                let fits = width(&hint) + width(&corner) + 6 <= cols;
                *last = format!("  {}", if fits { dim(&hint) } else { String::new() });
            }
            if width(last) + width(&corner) + 4 <= cols {
                *last = format!("  {}", ends(last.strip_prefix("  ").unwrap_or(last), &corner, cols - 4));
            }
            if hints.is_empty() && self.screen.rows >= 16 {
                f.push(String::new());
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
        self.screen.draw(&head, &live, &f, cursor, &side, &tabs);
    }

    fn placeholder(&self) -> &'static str {
        if self.now > 0 && self.crew[self.now - 1].end.is_none() {
            return "Tell this agent something";
        }
        if self.now > 0 {
            return "This agent is done. Type to go on in Main";
        }
        if self.crew_works() {
            return "Tell all agents something";
        }
        if !self.router.has_model() {
            return "Type a goal, or /login to connect a model";
        }
        match (self.v.busy.is_some(), self.screen.is_empty(), self.v.ideas.is_empty()) {
            (true, ..) => "Add something while it works",
            (_, true, true) => "Type a goal",
            (_, true, _) => "Type a goal, or choose one with the arrows",
            (_, _, true) => "What is next?",
            _ => "What is next?  ↓ to choose",
        }
    }

    /// The mode, and what else should not be missed.
    fn corner(&self) -> String {
        if self.leaving.is_some() {
            return yellow("Ctrl+C again to leave");
        }
        if self.back.is_some() {
            return yellow("Esc again to go back to an earlier message");
        }
        if self.copied.is_some() {
            return accent("copied");
        }
        if self.screen.up > 0 {
            return accent(&format!("↓ {} more lines", self.screen.up));
        }
        let s = &self.v.status;
        let mut parts = vec![];
        if s.context_size > 0 && s.context_used * 100 / s.context_size >= 50 {
            parts.push(yellow(&format!("{}% full", s.context_used * 100 / s.context_size)));
        }
        // `auto` is the usual case and needs no words.
        if !matches!(s.choice.as_str(), "" | "auto") {
            parts.push(dim(&clean(&s.model)));
        }
        if !self.v.playing && !self.bill().is_empty() {
            parts.push(dim(&self.bill()));
        }
        parts.push(match self.mode {
            Mode::Auto => dim("auto"),
            Mode::Ask => yellow("ask"),
            Mode::Plan => code("plan"),
        });
        parts.join(&dim(" · "))
    }
}

/// One entry of a list, with a coloured background when it is the chosen one.
fn row(label: &str, right: &str, cols: usize, now: bool) -> String {
    if !now {
        return format!(" {}", ends(label, right, cols.saturating_sub(2)));
    }
    let line = format!(" {}", ends(&selected(label), right, cols.saturating_sub(2)));
    band(Band::Chosen, &line, cols).unwrap_or_else(|| format!("{}{}", accent("▌"), &line[1..]))
}

/// `Edit src/a.rs` as the verb for the left column and the rest.
fn verb(title: &str) -> (String, String) {
    let (v, rest) = title.split_once(' ').unwrap_or((title, ""));
    match v {
        "Check" => ("test".into(), rest.into()),
        _ if v.chars().count() <= 6 && !v.ends_with(':') => (v.to_lowercase(), rest.into()),
        _ => ("use".into(), title.into()),
    }
}

/// `  edit   src/a.rs                +1 -1`
fn step(verb: &str, rest: &str, right: &str, cols: usize) -> String {
    let left = format!("{} {rest}", dim(&format!("{verb:<6}")));
    let right = &fit(right, cols / 2);
    format!("  {}", ends(&left, right, cols.saturating_sub(4)))
}

fn read_lines(files: &str, cols: usize) -> Vec<String> {
    let lines = wrap(files, cols.saturating_sub(11));
    let lead = |i| if i == 0 { "read" } else { "" };
    lines.iter().enumerate().map(|(i, l)| format!("  {}", dim(&format!("{:<6} {l}", lead(i))))).collect()
}

/// Small sums do not need six digits.
fn round(sum: f64) -> String {
    dollars((sum * 10_000.0).ceil() / 10_000.0)
}

/// `+3 -1` in the usual colours.
fn sizes(s: &str) -> String {
    let word = |w: &str| match w.as_bytes().first() {
        _ if w == "+0" || w == "-0" => String::new(),
        Some(b'+') => green(w),
        Some(b'-') => red(w),
        _ => dim(w),
    };
    s.split(' ').map(word).filter(|w| !w.is_empty()).collect::<Vec<_>>().join(" ")
}

fn capital(s: &str) -> String {
    let mut c = s.chars();
    c.next().map_or(String::new(), |f| f.to_uppercase().chain(c).collect())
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
            out.push(dim("     ⋯"));
        }
        last = l.line;
        let text = fit(&clean(&l.text), cols.saturating_sub(8));
        let (mark, paint, back): (_, fn(&str) -> String, _) = match l.change {
            Change::Same => {
                out.push(dim(&format!("{:>4}   {text}", l.line)));
                continue;
            }
            Change::Added => ('+', green, Band::Added),
            Change::Removed => ('-', red, Band::Removed),
        };
        let head = format!("{:>4} {mark}", l.line);
        let soft = band(back, &format!("{} {text}", paint(&head)), cols);
        out.push(soft.unwrap_or_else(|| paint(&format!("{head} {text}"))));
    }
    if d.len() > max {
        out.push(dim(&format!("       … {} more lines, see /diff", d.len() - max)));
    }
    out
}

fn time(s: u64) -> String {
    if s < 60 { format!("{s}s") } else { format!("{}m {}s", s / 60, s % 60) }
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
            Bed::sized(name, answers, mode, None, (70, 30))
        }
        fn sized(
            name: &str,
            answers: Vec<Reply>,
            mode: Mode,
            check: Option<&str>,
            (cols, rows): (u16, u16),
        ) -> Bed {
            let dir = Bed::folder(name);
            Bed::open(dir, Fake::new(answers), mode, check, (cols, rows))
        }
        fn folder(name: &str) -> std::path::PathBuf {
            let dir = std::env::temp_dir().join(format!("td-tui-{name}-{}", std::process::id()));
            let _ = std::fs::remove_dir_all(&dir);
            std::fs::create_dir_all(dir.join("app")).unwrap();
            std::fs::write(dir.join("app/a.txt"), "x\n").unwrap();
            dir
        }
        fn open(
            dir: std::path::PathBuf,
            fake: Fake,
            mode: Mode,
            check: Option<&str>,
            (cols, rows): (u16, u16),
        ) -> Bed {
            let router =
                Arc::new(Router::for_test(Home(dir.join("home")), Config::default(), fake.provider()));
            let (tx, rx) = mpsc::channel();
            let out = Shared::default();
            let mut o = Options::new(dir.join("app"));
            o.mode = mode;
            o.check = check.map(String::from);
            let mut app = App::new(out.clone(), (cols, rows), router, o, tx);
            app.start(None);
            let mut b =
                Bed { app, rx, out, term: vt100::Parser::new(size(rows), size(cols), 500), dir, fake };
            b.until(|a| a.ready.is_some());
            b
        }
        fn until(&mut self, done: impl Fn(&App<Shared>) -> bool) {
            let end = Instant::now() + Duration::from_secs(10);
            while !done(&self.app) {
                // On computers without a sandbox the check needs a yes first.
                if self.app.asking.first().is_some_and(|a| a.q.title.ends_with("without a sandbox?")) {
                    let _ = self.app.asking.remove(0).reply.send(Answer::Yes);
                }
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
        assert!(b.see().contains("  change it"));
        b.key(KeyCode::Enter);
        b.until(|a| a.v.busy.is_none());
        let s = b.see();
        for part in [
            "  change it",
            "  I will change it.[2J",
            "  edit   a.txt",
            "+1 -1",
            "1 - x",
            "1 + y",
            "  All done.",
            "  Bye",
            "  Done",
            "  Show all changes",
            "1 file · $",
        ] {
            assert!(s.contains(part), "missing {part:?} in\n{s}");
        }
        b.write("/und");
        assert!(b.see().contains("take back the last change"));
        b.key(KeyCode::Enter);
        b.until(|a| a.v.busy.is_none());
        assert!(b.see().contains("Undid") && !b.see().contains("1 file"));
        assert_eq!(std::fs::read_to_string(b.dir.join("app/a.txt")).unwrap(), "x\n");
        b.write("@a.t");
        b.key(KeyCode::Tab);
        assert_eq!(b.app.input.text, "@a.txt ");
    }

    #[test]
    fn the_start_screen_fits_every_size() {
        let mut b = Bed::new("open", vec![], Mode::Auto);
        b.until(|a| !a.v.ideas.is_empty());
        let s = b.see();
        for part in [logo::LOGO[1], "What is the goal?", "Summarise these files", "enter", "Type a goal"] {
            assert!(s.contains(part), "missing {part:?} in\n{s}");
        }
        for (cols, rows, art) in
            [(120, 40, true), (40, 14, true), (39, 40, false), (80, 13, false), (20, 6, false)]
        {
            b.app.screen = Screen::new(Shared::default(), (cols, rows));
            let o = |short| Opening {
                place: "/a/very/long/path/".repeat(9),
                branch: Some("main".into()),
                root: b.dir.clone(),
                short,
            };
            assert!(b.app.opening(&o(true)).is_empty());
            let lines = b.app.opening(&o(false));
            assert_eq!(lines[1].contains(logo::LOGO[1]), art);
            assert!(lines[2].contains("on main") && lines.len() <= 8);
            assert!(lines.iter().all(|l| width(l) < cols as usize), "{cols}: {lines:#?}");
        }
        // Typing hides what is on offer; choosing sends it.
        b.app.screen = Screen::new(b.out.clone(), (70, 30));
        b.write("x");
        assert!(!b.see().contains("Summarise"));
        b.key(KeyCode::Backspace);
        b.key(KeyCode::Enter);
        b.until(|a| a.v.busy.is_none());
        assert!(b.see().contains("Summarise the documents"), "{}", b.see());
    }

    /// The first request starts two helpers, `left` and `right`. They wait until the test lets them go on.
    fn crew_bed(name: &str, size: (u16, u16)) -> (Bed, Arc<std::sync::atomic::AtomicBool>) {
        use std::sync::atomic::{AtomicBool, Ordering};
        let dir = Bed::folder(name);
        std::fs::write(dir.join("app/b.txt"), "x\n").unwrap();
        git::run(&dir.join("app"), &["init", "-q"]).unwrap();
        let go = Arc::new(AtomicBool::new(false));
        let (wait, mut started) = (go.clone(), false);
        let fake = Fake::with(move |req| {
            let m = req["messages"].as_array().unwrap();
            let text = req["messages"].to_string();
            let tool = m.last().unwrap()["role"] == "tool";
            for (name, file) in [("left", "a.txt"), ("right", "b.txt")] {
                if text.contains(&format!("{name} job\\n\\n(You are one of 2")) {
                    if name == "right" && !wait.load(Ordering::SeqCst) {
                        // Reads again and again, one short step after the other.
                        std::thread::sleep(Duration::from_millis(30));
                        return Reply::call("list_files", json!({}));
                    }
                    if tool || text.contains("shorter") {
                        return Reply::text(&format!("The {name} part is ready."));
                    }
                    return Reply::call("edit_file", json!({"path": file, "old": "x", "new": name}));
                }
            }
            let job = |n: &str| json!({"name": n, "task": format!("{n} job")});
            match std::mem::replace(&mut started, true) {
                false => Reply::call("start_agents", json!({"agents": [job("left"), job("right")]})),
                true => Reply::text("Both parts are in."),
            }
        });
        (Bed::open(dir, fake, Mode::Auto, None, size), go)
    }

    #[test]
    fn helpers_work_in_tabs() {
        let (mut b, go) = crew_bed("crew", (120, 40));
        b.write("do both with agents");
        b.key(KeyCode::Enter);
        b.until(|a| a.finished() == 1);
        let s = b.see();
        for part in ["Main ", "1 left", "2 right", "switches", "1 of 2 finished", "a.txt", "Tell all agents"]
        {
            assert!(s.contains(part), "missing {part:?} in\n{s}");
        }
        // Its own tab shows what it was told and what it did.
        b.key(KeyCode::Right);
        let s = b.see();
        assert!(
            s.contains("left job") && s.contains("edit   a.txt") && s.contains("The left part is ready."),
            "{s}"
        );
        assert!(!s.contains("do both"), "{s}");
        // A click opens the other one, and typing reaches only it.
        let click = MouseEvent {
            kind: MouseEventKind::Down(MouseButton::Left),
            column: b.app.tabs[2].0 as u16 + 1,
            row: 0,
            modifiers: KeyModifiers::NONE,
        };
        b.app.handle(Msg::Term(Term::Mouse(click)));
        assert_eq!(b.app.now, 2);
        b.write("make it shorter");
        b.key(KeyCode::Enter);
        go.store(true, std::sync::atomic::Ordering::SeqCst);
        b.until(|a| a.view(0).busy.is_none());
        let s = b.see();
        assert!(
            s.contains("right job") && s.contains("make it shorter") && s.contains("This agent is done"),
            "{s}"
        );
        b.key(KeyCode::Esc);
        let s = b.see();
        assert!(
            s.contains("Both parts are in.") && s.contains("2 of 2 finished") && !s.contains("right job"),
            "{s}"
        );
        assert_eq!(std::fs::read_to_string(b.dir.join("app/a.txt")).unwrap(), "left\n");
        // What the helpers did is part of the conversation's changes.
        b.write("/diff");
        b.key(KeyCode::Enter);
        assert!(b.see().contains("+ left"), "{}", b.see());
        // The next task puts the tabs away.
        b.write("thanks");
        b.key(KeyCode::Enter);
        b.until(|a| a.v.busy.is_none());
        assert!(b.app.crew.is_empty() && !b.see().contains("switches"));
    }

    #[test]
    fn one_helper_can_be_stopped_alone_in_a_small_window() {
        let (mut b, _go) = crew_bed("crewstop", (44, 14));
        b.write("do both");
        b.key(KeyCode::Enter);
        b.until(|a| a.finished() == 1);
        assert!(b.see().contains("1 of 2"), "{}", b.see());
        b.key(KeyCode::Left);
        assert_eq!(b.app.now, 2);
        b.key(KeyCode::Esc);
        b.until(|a| a.view(0).busy.is_none());
        assert!(matches!(&b.app.crew[1].end, Some((false, w, _)) if w.contains("stopped")));
        assert_eq!(
            std::fs::read_to_string(b.dir.join("app/a.txt")).unwrap(),
            "left\n",
            "the other one counts"
        );
        for size in [(20, 6), (30, 10), (200, 60)] {
            b.app.handle(Msg::Term(Term::Resize(size.0, size.1)));
            (0..3).for_each(|i| {
                b.app.go(i);
                b.app.draw();
            });
        }
    }

    #[test]
    fn a_skill_can_be_used_the_moment_it_is_added() {
        let dir = Bed::folder("skill");
        for (name, about) in [("pdf", "Fill in forms"), ("tea", "Make tea")] {
            let to = dir.join("shop/skills").join(name);
            std::fs::create_dir_all(&to).unwrap();
            let text = format!("---\nname: {name}\ndescription: {about}\n---\nDo {name} with $ARGUMENTS");
            std::fs::write(to.join("SKILL.md"), text).unwrap();
        }
        let answers = vec![
            Reply::call("skill", serde_json::json!({"name": "tea", "arguments": "milk"})),
            Reply::text("Tea is ready."),
        ];
        let mut b = Bed::open(dir.clone(), Fake::new(answers), Mode::Auto, None, (90, 30));
        b.write("/skills");
        b.key(KeyCode::Enter);
        assert!(b.see().contains("No skills yet"));

        b.write(&format!("/skills add {}", dir.join("shop").display()));
        b.key(KeyCode::Enter);
        b.until(|a| a.picker.is_some());
        // Where the lines break depends on the length of the folder's path.
        let s = b.see().split_whitespace().collect::<Vec<_>>().join(" ");
        assert!(
            s.contains("All 2") && s.contains("1 file · Make tea") && s.contains("only what you trust"),
            "{s}"
        );
        b.write("tea");
        b.key(KeyCode::Enter);
        assert!(b.see().contains("Added /tea"));

        // The same session, the same agent.
        b.write("/te");
        assert!(b.see().contains("Make tea"));
        b.write("a milk");
        b.key(KeyCode::Enter);
        b.until(|a| a.v.busy.is_none());
        let chats = b.fake.chats();
        assert!(
            chats[0].to_string().contains("- tea: Make tea")
                && !chats[0].to_string().contains("Fill in forms")
        );
        assert!(chats[1].to_string().contains("Do tea with milk"));

        b.write("/skills remove tea");
        b.key(KeyCode::Enter);
        b.write("/skills");
        b.key(KeyCode::Enter);
        assert!(b.see().contains("Removed tea") && b.see().contains("No skills yet"));
    }

    #[test]
    fn asking_about_the_spending_limit_does_not_freeze_the_window() {
        let mut b = Bed::sized("limit", vec![Reply::text("Hello.")], Mode::Auto, None, (110, 30));
        b.app.router.config.write().unwrap().spend_limit_usd = 0.5;
        b.app.router.charge(1.0);
        b.app.v.playing = true;
        b.write("hi");
        b.key(KeyCode::Enter);
        let end = Instant::now() + Duration::from_secs(10);
        while b.app.asking.is_empty() {
            assert!(Instant::now() < end);
            if let Ok(m) = b.rx.recv_timeout(Duration::from_millis(50)) {
                b.app.handle(m);
            }
        }
        // The question must not hold on to the settings, because drawing needs them.
        assert!(b.app.router.config.try_read().is_ok());
        b.app.draw();
        assert!(b.see().contains("Continue?"));
        b.app.asking[0].since = Instant::now() - Duration::from_secs(1);
        b.key(KeyCode::Char('y'));
        b.until(|a| a.v.busy.is_none());
        assert!(b.see().contains("Hello."));
    }

    #[test]
    fn a_step_never_hides_what_it_is_about() {
        let l = step("create", "image fox.png", &"/long/path".repeat(20), 60);
        assert!(l.contains("image fox.png") && width(&l) <= 60, "{l}");
    }

    #[test]
    fn the_ball_reaches_the_line_when_the_tests_pass() {
        let edit =
            |old: &str, new: &str| Reply::call("edit_file", json!({"path": "a.py", "old": old, "new": new}));
        let answers =
            vec![edit("x", "bad"), Reply::text("Tried."), edit("bad", "good"), Reply::text("Fixed.")];
        let check = "if grep -q good a.py; then echo '2 passed in 0.1s'; else echo 'FAILED t.py::test_a - no'; echo '1 failed, 1 passed in 0.1s'; exit 1; fi";
        let mut b = Bed::sized("ball", answers, Mode::Auto, Some(check), (110, 40));
        std::fs::write(b.dir.join("app/a.py"), "x\n").unwrap();
        assert_eq!(b.app.screen.side, 0);
        b.write("fix it");
        b.key(KeyCode::Enter);
        b.until(|a| a.v.goal.open() == 1);
        let s = b.see();
        assert!(s.contains("0 of 1 fixed") && s.contains("✗ a") && s.contains("changed"), "{s}");
        b.until(|a| a.v.busy.is_none());
        let s = b.see();
        for part in
            ["Touchdown. 2 tests pass.", "1 of 1 fixed", "✓ a", "Show all changes", "ctrl+p hides", "━┃"]
        {
            assert!(s.contains(part), "missing {part:?} in\n{s}");
        }
        // Nothing is chosen until the user asks, so Enter cannot start something by accident.
        b.key(KeyCode::Enter);
        assert!(b.app.v.busy.is_none());
        // A click on a file shows its whole change against the start.
        let row = b.app.spots[0].0 as u16;
        let click = MouseEvent {
            kind: MouseEventKind::Down(MouseButton::Left),
            column: 90,
            row,
            modifiers: KeyModifiers::NONE,
        };
        b.app.handle(Msg::Term(Term::Mouse(click)));
        b.app.draw();
        let s = b.see();
        assert!(s.contains("diff   a.py") && s.contains("- x") && s.contains("+ good"), "{s}");
        // Hidden, it becomes one line; the choice is kept for the next start.
        let hide = KeyEvent::new(KeyCode::Char('p'), KeyModifiers::CONTROL);
        b.app.handle(Msg::Term(Term::Key(hide)));
        b.app.draw();
        assert!(!b.see().contains("ctrl+p") && b.see().contains("1 file"), "{}", b.see());
        assert!(!Config::load(b.app.router.home()).unwrap().panel);
        b.write("/undo");
        b.key(KeyCode::Enter);
        b.until(|a| a.v.busy.is_none());
        assert!(b.app.v.files.0.is_empty(), "{}", b.see());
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
        b.app.handle(Msg::Picture(None, 7, Picture::read(png.get_ref()).unwrap()));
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
        b.until(|a| a.v.revealing.is_none());
        let s = b.see();
        assert!(s.contains("  create image cat.png") && s.contains("cat.png, $0.003"), "{s}");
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
        assert!(b.see().contains("  Edit a.txt?"));
        b.app.asking[0].since = Instant::now() - Duration::from_secs(5);
        b.write("nuse z");
        b.key(KeyCode::Enter);
        b.until(|a| a.v.busy.is_none());
        assert_eq!(std::fs::read_to_string(b.dir.join("app/a.txt")).unwrap(), "x\n");
        assert!(b.see().contains("The user said no: use z"));
    }

    #[test]
    fn picks_a_model_and_types_fast() {
        let mut b = Bed::new("pick", vec![], Mode::Auto);
        b.write("/model");
        b.key(KeyCode::Enter);
        b.write("t/be");
        // The model itself comes before the preset that uses it.
        let s = b.see();
        assert!(s.contains("▌t/best"), "{s}");
        b.key(KeyCode::Enter);
        b.until(|a| a.v.busy.is_none());
        assert!(b.see().contains("Using best."), "{}", b.see());
        // Media models are in the same list; choosing one leaves the coding model alone.
        let id = b.app.router.catalog().unwrap().of(Kind::Image).next().unwrap().id.clone();
        b.write("/model");
        b.key(KeyCode::Enter);
        b.write(&id);
        assert!(b.see().contains("1 of 1"), "{}", b.see());
        b.key(KeyCode::Enter);
        assert!(b.see().contains(&format!("Using {id} to make images")), "{}", b.see());
        assert!(b.app.v.status.model.contains("best"));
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
    fn a_new_user_starts_in_the_app_and_loses_nothing() {
        let dir = Bed::folder("new");
        let fake = Fake::new(vec![Reply::text("all fixed")]);
        let nobody = touchdown_models::Provider { key: None, ..fake.provider() };
        let router = Arc::new(Router::for_test(Home(dir.join("home")), Config::default(), nobody));
        assert!(!router.has_model());
        let (tx, rx) = mpsc::channel();
        let out = Shared::default();
        let mut app = App::new(out.clone(), (80, 34), router, Options::new(dir.join("app")), tx);
        app.start(None);
        let mut b = Bed { app, rx, out, term: vt100::Parser::new(size(34), size(80), 500), dir, fake };
        b.until(|a| a.ready.is_some());
        let s = b.see();
        assert!(s.contains("What is the goal?") && s.contains("models on this computer are free"), "{s}");
        assert!(s.contains("ChatGPT") && !s.contains("web search"), "{s}");
        // Looking around first is fine. The goal waits, and Esc gives it back.
        b.key(KeyCode::Esc);
        assert!(b.see().contains("/login to connect a model"), "{}", b.see());
        for _ in 0..2 {
            b.write(if b.app.input.text.is_empty() { "fix the footer" } else { "" });
            b.key(KeyCode::Enter);
            assert!(b.app.picker.is_some() && b.app.v.busy.is_none(), "{}", b.see());
            b.key(KeyCode::Esc);
            assert_eq!(b.app.input.text, "fix the footer");
        }
        b.key(KeyCode::Enter);
        b.write("other");
        b.key(KeyCode::Enter);
        let url = b.fake.url.clone();
        b.write(&url);
        b.key(KeyCode::Enter);
        b.write("mine");
        b.key(KeyCode::Enter);
        b.until(|a| a.picker.is_some());
        assert!(b.fake.chats().is_empty());
        b.write("best");
        b.key(KeyCode::Enter);
        // Connected: the goal starts by itself, once, and the choice is kept for the next session.
        b.until(|a| a.v.busy.is_none() && a.kept.is_none() && a.v.status.context_used > 0);
        let s = b.see();
        assert!(s.contains("fix the footer") && s.contains("all fixed"), "{s}");
        assert_eq!(b.fake.chats().len(), 1);
        assert_eq!(Config::load(&Home(b.dir.join("home"))).unwrap().model, "mine:t/best");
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
        b.until(|a| a.v.busy.is_none());
        let session = b.app.v.status.session.clone();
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
            b.until(|a| a.form.is_none() && a.v.busy.is_none());
            let s = b.see();
            assert!(s.contains(if good { "TensorFactory is ready" } else { "not accepted" }), "{s}");
            assert_eq!(std::fs::read_to_string(&saved).unwrap_or_default().contains(key), good);
        }
        // The same conversation goes on, also with a provider of one's own.
        enter(&mut b, "and now?");
        b.until(|a| a.v.busy.is_none());
        let s = b.see();
        assert!(s.contains("  hi") && s.contains("still here") && !s.contains(key), "{s}");
        enter(&mut b, "/login work");
        enter(&mut b, "http://far.example/v1");
        assert!(b.see().contains("must start with https://"), "{}", b.see());
        let url = b.fake.url.clone();
        enter(&mut b, &url);
        b.until(|a| a.picker.is_some());
        assert!(b.see().contains("work is ready"), "{}", b.see());
        enter(&mut b, "best");
        b.until(|a| a.v.busy.is_none());
        assert!(
            b.see().contains("Using work:t/best") || b.app.v.status.choice == "work:t/best",
            "{}",
            b.see()
        );
        assert_eq!((b.app.v.status.session.clone(), b.app.mode), (session, Mode::Ask));
        enter(&mut b, "/login openai");
        b.key(KeyCode::Esc);
        assert!(b.app.form.is_none() && b.see().contains("ask"));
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
        b.until(|a| a.v.busy.is_none());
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
        b.until(|a| a.v.busy.is_none());
        assert_eq!(std::fs::read_to_string(&file).unwrap(), "z\n");
        b.write("/context");
        b.key(KeyCode::Enter);
        assert!(b.see().contains("Project summary"), "{}", b.see());

        b.key(KeyCode::Esc);
        assert!(b.see().contains("Esc again"));
        b.key(KeyCode::Esc);
        let s = b.see();
        assert!(s.find("make it z").unwrap() < s.rfind("make it y").unwrap(), "newest first:\n{s}");
        b.key(KeyCode::Enter);
        assert!(b.see().contains("The conversation and the files"));
        b.key(KeyCode::Enter);
        b.until(|a| a.v.busy.is_none());
        let s = b.see();
        assert!(
            s.contains("first done") && s.contains("  edit   a.txt") && s.contains("Restored: a.txt"),
            "{s}"
        );
        assert!(!s.contains("second done"), "{s}");
        assert_eq!(b.app.input.text, "make it z");
        assert_eq!(std::fs::read_to_string(&file).unwrap(), "y\n");
    }
}
