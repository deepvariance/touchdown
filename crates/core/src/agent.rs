//! The loop: ask the model, run its tools, check the result, repeat until it works.

use crate::checkpoint::Checkpoints;
use crate::config::{Mode, project_root};
use crate::hooks::{self, Hooks};
use crate::look::{Look, Looker, Seen, Span};
use crate::parallel::Place;
use crate::redact::Redactor;
use crate::results::Check;
use crate::router::{Level, Router, Target};
use crate::rules::Rules;
use crate::session::{Point, Session, close_open_calls};
use crate::text::{head, one_line, some};
use crate::tools::{Setup, Tools, from_outside};
use crate::trust::{INSTRUCTIONS, Trust, extras_of};
use crate::ui::{Event, Status, Ui};
use crate::{Result, mcp, plugins, prompt, sandbox, skills};
use serde_json::json;
use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::sync::atomic::Ordering;
use std::sync::{Arc, Mutex, RwLock};
use std::time::{Duration, Instant};
use touchdown_brain::Brain;
use touchdown_models::media::{base64, sniff};
use touchdown_models::{Cancel, Delta, Effort, ErrorKind, Image, Message, Reply, Request, ToolSpec, Usage};

const MAX_STEPS: usize = 250;
/// Seconds that an outage may last before the work stops.
const PATIENCE: u64 = 300;

pub struct Options {
    pub dir: PathBuf,
    pub mode: Mode,
    /// Overrides the check command found in the project. `Some("")` turns checks off.
    pub check: Option<String>,
    pub resume: Option<String>,
    /// Keep the conversation on disk.
    pub save: bool,
    /// Give the model the project summary (off only to measure its effect).
    pub brief: bool,
    /// Tool servers on top of the user's own, for example from an editor.
    pub servers: Vec<mcp::ServerConfig>,
    /// Set for work in a copy of the project: the user's own folder, whose answers about trust count.
    pub base: Option<PathBuf>,
    /// Whether commands can run in a sandbox. Changed only in tests.
    pub sandbox: bool,
    /// Model answers in one turn before it stops.
    pub steps: usize,
    /// Set for a helper: what it takes over from the agent that started it.
    pub from: Option<Lead>,
}

/// A helper works by the rules of the agent that started it, although it sees another folder.
#[derive(Clone)]
pub struct Lead {
    /// Shared, so a change of mode counts for helpers at once.
    pub mode: Arc<RwLock<Mode>>,
    /// The user's own words. A helper's task was written by a model and must not count as the user's wish.
    pub request: String,
    pub rules: Rules,
    /// The project's own tools, hooks and skills were accepted.
    pub trusted: bool,
    /// The model or preset.
    pub choice: String,
}

impl Options {
    pub fn new(dir: impl Into<PathBuf>) -> Self {
        Options {
            dir: dir.into(),
            mode: Mode::Auto,
            check: None,
            resume: None,
            save: true,
            brief: true,
            servers: vec![],
            base: None,
            sandbox: sandbox::available(),
            steps: MAX_STEPS,
            from: None,
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Outcome {
    /// Finished, and the check passed.
    Passed,
    /// Finished; there was nothing to check.
    Finished,
    /// Finished, and the project builds. It has no tests that could say more.
    Builds,
    /// Finished, but the check still fails.
    Failing,
    Stopped,
}

impl Outcome {
    pub fn name(self) -> &'static str {
        match self {
            Outcome::Passed => "passed",
            Outcome::Finished => "finished",
            Outcome::Builds => "builds",
            Outcome::Failing => "failing",
            Outcome::Stopped => "stopped",
        }
    }

    /// The work is done as far as anybody knows.
    pub fn is_good(self) -> bool {
        matches!(self, Outcome::Passed | Outcome::Finished | Outcome::Builds)
    }
}

pub struct Agent {
    pub tools: Arc<Tools>,
    pub choice: String,
    pub usage: Usage,
    /// Dollars for `usage`.
    pub cost: f64,
    pub steps: usize,
    /// Messages typed while the agent works; read before the next step.
    pub inbox: crate::ui::Inbox,
    system: String,
    history: Vec<Message>,
    session: Session,
    undo: Option<Arc<Checkpoints>>,
    level: Level,
    context_used: u64,
    warned: bool,
    /// What the user asked so far, in their words. Survives shortening.
    asked: Vec<String>,
    /// The files the last turn changed.
    pub changed: Vec<String>,
    /// Files and pictures that come with the next request, for example from an editor.
    pub attached: (String, Vec<Image>),
    greeted: bool,
    /// Skills that the model knows about.
    told: Vec<String>,
    /// Time spent waiting for the model and for tools in this turn, and the model's answers.
    waited: (Duration, Duration, u32),
    /// The files at the start of this turn, as an id of the undo store.
    before: Arc<Mutex<Option<String>>>,
    max_steps: usize,
    /// Names this conversation for the provider's cache.
    thread: String,
    /// The check failed in this turn.
    failed: bool,
    /// What the provider should still have from the last request.
    kept: Option<Kept>,
    /// Why it did not, in this turn.
    cache_lost: Vec<String>,
    /// The second look of this turn.
    look: Option<Looked>,
    /// The spending limit that the model was told is near.
    limit_near: f64,
}

struct Kept {
    model: String,
    effort: Option<Effort>,
    size: u64,
    at: Instant,
}

struct Looked {
    /// `None` when it wrote no tests that can be used.
    tests: Option<Look>,
    /// How often the work was sent back.
    rounds: u32,
    /// The files when the check last passed, as an id of the undo store.
    good: String,
    /// The user asked for something more since the work was sent back.
    more: bool,
}

/// Stands for the user's request in the list of turns when there was none.
const WENT_ON: &str = "(went on)";

/// What the user really wrote at these points.
fn words_of(points: &[Point]) -> Vec<String> {
    points.iter().filter(|p| p.text != WENT_ON).map(|p| p.text.clone()).collect()
}

fn random_name() -> String {
    use std::hash::{BuildHasher, Hasher, RandomState};
    format!("{:016x}", RandomState::new().build_hasher().finish())
}

/// Why the conversation gets shorter.
#[derive(Clone, Copy, PartialEq)]
enum Why {
    Asked,
    Full,
    /// The model said it is too long, whatever our own count says.
    Refused,
}

/// Said when the work goes in circles.
const STEP_BACK: &str = "(Automatic, not written by the user.) You have made many calls without finishing. Stop collecting output and think it through before the next call: what do you know for certain, which of your assumptions has not held, and what is the smallest change that solves the task? Read the whole function instead of tracing it again. Remove code that you added only to look at things. Then make the change, or, if the work is done, finish now with a short answer.";

const FINISH_UP: &str = "(Automatic, not written by the user.) The spending limit is nearly reached. Start nothing new. Bring what you are working on to a state that works, take back anything half done, and finish with a short answer that says what is done and what is still open.";

const LIMIT_RAISED: &str = "(Automatic, not written by the user.) The user allowed more spending, so there is no need to finish up. Go on with the task as usual.";

const GO_ON: &str = "(Automatic, not written by the user.) You stopped before you answered. Go on with the task: make the next call. If the work is done, say so in a short answer.";

/// Whether the model stopped while it was still thinking. Some servers then send the thoughts once more
/// as the answer, broken off in the middle. That must never count as finished work.
fn no_answer(m: &Message) -> bool {
    match m {
        Message::Assistant { text, reasoning, calls, .. } => {
            calls.is_empty() && (text.trim().is_empty() || text.trim() == reasoning.trim())
        }
        _ => false,
    }
}

/// Notices work that goes in circles: the same output again and again, or very many steps.
#[derive(Default)]
struct Circles {
    seen: std::collections::HashSet<u64>,
    again: usize,
    steps: usize,
}

impl Circles {
    fn saw(&mut self, tool: &str, text: &str) {
        use std::hash::{DefaultHasher, Hash, Hasher};
        let mut h = DefaultHasher::new();
        (tool, text).hash(&mut h);
        // Short answers such as "(no output)" are alike without meaning anything.
        if !self.seen.insert(h.finish()) && text.len() > 40 {
            self.again += 1;
        }
    }

    /// Asked once after each step. Starts to count anew after it has said yes.
    fn lost(&mut self) -> bool {
        self.steps += 1;
        let yes = self.again >= 5 || self.steps >= 40;
        if yes {
            (self.again, self.steps) = (0, 0);
        }
        yes
    }
}

impl Agent {
    pub fn new(router: Arc<Router>, ui: Arc<dyn Ui>, cancel: Cancel, o: Options) -> Result<Agent> {
        let root = project_root(&o.dir)?;
        let home = router.home().clone();
        home.create()?;
        let mut brain = Brain::open(&root, &home.0).map_err(|e| format!("could not open .brain: {e}"))?;
        if brain.ignored_foreign {
            ui.event(Event::Notice(
                "This project came with a .brain folder made elsewhere. It is being ignored.".into(),
            ));
        }
        brain.refresh().map_err(|e| format!("could not read the project: {e}"))?;

        // A project's own programs and skills stay off until the user accepts them.
        let base = o.base.clone().unwrap_or_else(|| root.clone());
        let trusted = match &o.from {
            Some(l) => l.trusted,
            None => extras_of(&root, &base).is_none_or(|x| Trust(&home).has(&x.name, &x.print)),
        };
        if !trusted && o.from.is_none() {
            let own: Vec<&str> = INSTRUCTIONS.iter().filter(|f| root.join(f).is_file()).copied().collect();
            if !own.is_empty() {
                ui.event(Event::Notice(format!(
                    "Not using {}, because you have not accepted this project. Run `touchdown trust` to see what it wants.",
                    own.join(" and ")
                )));
            }
        }
        let plugins = plugins::installed(&home);
        for p in plugins.iter().filter(|p| !p.accepted) {
            ui.event(Event::Notice(format!(
                "Plugin {0} changed since you accepted it, so it is off. Run `touchdown plugin accept {0}`.",
                p.name
            )));
        }
        let mut servers = mcp::read(&home.path("mcp.json"))?;
        servers.extend(o.servers);
        let mut hook_list = hooks::read(&home.path("hooks.json"), false)?;
        if trusted {
            hook_list.extend(hooks::read(&root.join(".touchdown/hooks.json"), true)?);
            servers.extend(mcp::read(&root.join(".mcp.json"))?);
        }
        let skills = skills::all(&home, &root, trusted);
        // Helpers need a git project, and do not start helpers of their own.
        let crew = o.from.is_none() && root.join(".git").exists();
        let (servers, failed) = mcp::start_all(&servers, &root, &home);
        failed.into_iter().for_each(|f| ui.event(Event::Notice(format!("Tool server not started. {f}"))));

        let check = match o.check {
            Some(c) => Some(c.trim().to_string()).filter(|c| !c.is_empty()),
            None => check_of(&brain, &root),
        };
        let builds = check.is_some()
            && touchdown_brain::check_command(&root).is_none()
            && check == touchdown_brain::build_command(&root);
        let media = router.tensorfactory().key.is_some();
        let brief = if o.brief { brain.brief(7000) } else { "(not available)\n".into() };
        let mut keys: Vec<String> = router
            .connected()
            .iter()
            .filter_map(|id| Some(router.provider(id).ok()?.key?.expose().into()))
            .collect();
        keys.extend(router.tensorfactory().key.map(|k| k.expose().to_string()));
        let redactor = Redactor::new(&root, keys);
        let fresh = redactor.clean(&prompt::system(&prompt::Parts {
            root: &root,
            brief: &brief,
            check: check.as_deref(),
            builds,
            skills: &skills,
            sandbox: o.sandbox,
            media,
            crew,
            trusted,
        }));
        let (session, system, history) = match &o.resume {
            Some(id) => Session::open(brain.dir(), id)?,
            None if o.save => (Session::create(brain.dir(), &fresh)?, fresh, vec![]),
            None => (Session::unsaved(), fresh, vec![]),
        };
        // Rules in the project itself would let a stranger's code allow things, so they live in `.brain`.
        let rules = router.config.read().unwrap().rules.clone();
        let rules = match &o.from {
            Some(l) => l.rules.clone(),
            None => rules.and(Rules::read(&brain.dir().join("rules.toml"))?),
        };
        let mode = o.from.as_ref().map_or_else(|| Arc::new(RwLock::new(o.mode)), |l| l.mode.clone());
        let asked = words_of(&Session::points(brain.dir(), &session.id));
        let hooks = Hooks { list: hook_list, session: session.id.clone().into(), root: root.clone() };
        let undo_folder = home.path("undo").join(crate::trust::fingerprint_text(&root.to_string_lossy()));
        // A helper's copy is thrown away, so there is nothing to undo in it.
        let undo = o.from.is_none().then(|| Checkpoints::open(&root, &undo_folder).map(Arc::new));
        if matches!(undo, Some(None)) {
            ui.event(Event::Notice("Undo is off, because git is not installed.".into()));
        }
        let outside = history.iter().any(|m| matches!(m, Message::Tool { name, .. } if from_outside(name)));
        let tools = Tools::new(Setup {
            undo: undo.flatten(),
            base,
            boxed: o.sandbox,
            outside,
            root,
            brain,
            router: router.clone(),
            redactor,
            ui,
            cancel,
            mode,
            crew,
            lead: o.from.as_ref().map(|l| l.request.clone()),
            skills,
            servers,
            plugins,
            check,
            builds,
            media,
            hooks,
            rules,
        })?;
        // An old conversation may not know the skills that were added since.
        let told = tools.skills().into_iter().map(|s| s.name);
        let told = told.filter(|n| system.contains(&format!("\n- {n}: "))).collect();
        // Nobody knows any more whether the last edits were tested, so going on tests them.
        let changes = ["edit_file", "write_file", "start_agents"];
        let changed =
            |m: &Message| matches!(m, Message::Tool { name, .. } if changes.contains(&name.as_str()));
        tools.unchecked.store(history.iter().any(changed), Ordering::Relaxed);
        let choice = match o.from {
            Some(l) => l.choice,
            None => router.config.read().unwrap().model.clone(),
        };
        Ok(Agent {
            undo: tools.undo.clone(),
            tools: Arc::new(tools),
            choice,
            usage: Usage::default(),
            cost: 0.0,
            steps: 0,
            inbox: Default::default(),
            system,
            history,
            session,
            level: Level::Balanced,
            context_used: 0,
            warned: false,
            asked,
            changed: vec![],
            attached: Default::default(),
            greeted: false,
            told,
            waited: Default::default(),
            before: Default::default(),
            max_steps: o.steps,
            thread: random_name(),
            failed: false,
            kept: None,
            cache_lost: vec![],
            look: None,
            limit_near: 0.0,
        })
    }

    pub fn session_id(&self) -> &str {
        &self.session.id
    }

    pub fn history(&self) -> &[Message] {
        &self.history
    }

    pub fn root(&self) -> &Path {
        &self.tools.root
    }

    fn ui(&self) -> &dyn Ui {
        &*self.tools.ui
    }

    fn notice(&self, s: impl Into<String>) {
        self.ui().event(Event::Notice(s.into()));
    }

    fn push(&mut self, m: Message) {
        self.session.add(&m);
        self.history.push(m);
    }

    pub fn target(&self) -> Result<Target> {
        self.tools.router.target(&self.choice, self.level)
    }

    /// Starts over with an empty conversation in a new session file.
    pub fn clear(&mut self) -> Result<()> {
        self.session = Session::create(self.tools.brain.lock().unwrap().dir(), &self.system)?;
        *self.tools.hooks.session.lock().unwrap() = self.session.id.clone();
        self.history.clear();
        self.tools.outside.store(false, Ordering::Relaxed);
        self.tools.touched.lock().unwrap().clear();
        self.tools.forget_reads();
        (self.thread, self.kept) = (random_name(), None);
        *self.tools.last_check.lock().unwrap() = None;
        self.asked.clear();
        self.context_used = 0;
        self.limit_near = 0.0;
        Ok(())
    }

    /// The user's earlier requests, oldest first.
    pub fn points(&self) -> Vec<Point> {
        Session::points(self.tools.brain.lock().unwrap().dir(), &self.session.id)
    }

    /// Goes back to just before that request: the conversation, and with `files` also the project.
    /// Returns the files that were put back.
    pub fn rewind(&mut self, id: &str, files: bool) -> Result<Vec<String>> {
        let points = self.points();
        let at = points.iter().position(|p| p.id == id).ok_or("That message is not here any more.")?;
        let mut back = vec![];
        // Files first: if they cannot go back, the conversation stays too.
        if files {
            let ids: Vec<String> = points[at..].iter().map(|p| p.id.clone()).collect();
            back = self.undo.as_ref().ok_or("Going back needs git, which is not installed.")?.rewind(&ids)?;
        }
        let dir = self.tools.brain.lock().unwrap().dir().to_path_buf();
        self.history = self.session.rewind(&dir, id)?;
        self.asked = words_of(&points[..at]);
        self.context_used = 0;
        self.tools.forget_reads();
        self.kept = None;
        if !files && !self.history.is_empty() {
            self.push(Message::user("(The user went back to this point in the conversation, but kept the files as they are now. Read a file again before relying on what you remember of it.)"));
        }
        Ok(back)
    }

    pub fn undo(&mut self) -> Result<String> {
        let (title, files) = self.undo.as_ref().ok_or("Undo needs git, which is not installed.")?.undo()?;
        let list = files.join(", ");
        self.push(Message::user(format!(
            "(The user undid the changes from \"{title}\". These files are back to how they were: {list})"
        )));
        Ok(format!("Undid \"{title}\": {list}. Files that git ignores are not covered."))
    }

    pub fn status(&self) -> Status {
        let t = self.target().ok();
        Status {
            model: t.as_ref().map_or(self.choice.clone(), |t| match self.choice.as_str() {
                c @ ("auto" | "fast" | "balanced" | "best") => format!("{} ({c})", short(&t.name())),
                _ => short(&t.name()).to_string(),
            }),
            choice: self.choice.clone(),
            session: self.session.id.clone(),
            plan: t.as_ref().is_some_and(|t| t.provider.id == "chatgpt"),
            spent: self.tools.router.spent(),
            price_known: t.as_ref().is_none_or(|t| t.info.token_price.is_some()),
            context_used: self.context_used,
            context_size: t.as_ref().map_or(0, Target::context),
            input: self.usage.input,
            cached: self.usage.cached,
            output: self.usage.output,
            own: self.cost,
        }
    }

    /// Adds files the user mentioned as `@path`.
    fn attach(&self, text: &str) -> (String, Vec<Image>) {
        let (mut extra, mut images) = (String::new(), vec![]);
        for word in text.split_whitespace().filter_map(|w| w.strip_prefix('@')) {
            let p = word.trim_end_matches([',', '.', ':', ';', ')', '?', '!']);
            let full = crate::safety::real_path(&self.tools.root, p);
            if p.is_empty() || !full.is_file() {
                continue;
            }
            if crate::redact::is_secret_file(&full) {
                self.notice(format!("{p} may hold secrets, so it was not sent."));
                continue;
            }
            let Ok(b) = std::fs::read(&full) else { continue };
            match sniff(&b).filter(|(_, m)| m.starts_with("image/")) {
                Some((_, mime)) if b.len() <= 5 << 20 => {
                    images.push(Image { mime: mime.into(), base64: base64(&b) })
                }
                Some(_) => self.notice(format!("{p} is larger than 5 MB, so it was not sent.")),
                None if b.contains(&0) => {}
                None => {
                    let t = String::from_utf8_lossy(&b);
                    let part = head(&t, 40_000);
                    let cut = if part.len() < t.len() { "\n(cut; read the rest with read_file)" } else { "" };
                    extra += &format!("\n\n<file path=\"{p}\">\n{part}{cut}\n</file>");
                }
            }
        }
        (format!("{text}{extra}"), images)
    }

    /// Works on one request until it is done. The caller resets `cancel` first: it may be shared.
    pub fn turn(&mut self, input: &str) -> Result<Outcome> {
        self.start(Some(input))
    }

    /// Goes on where an error or a stop ended the work, without a new message from the user.
    pub fn go_on(&mut self) -> Result<Outcome> {
        if self.history.is_empty() {
            return Err("There is nothing to go on with yet.".into());
        }
        self.start(None)
    }

    fn start(&mut self, new: Option<&str>) -> Result<Outcome> {
        let last = self.asked.last().cloned().unwrap_or_default();
        let input = new.unwrap_or(&last);
        self.level = Level::Balanced;
        self.failed = false;
        self.look = None;
        self.cache_lost.clear();
        self.waited = Default::default();
        *self.tools.tally.lock().unwrap() = Default::default();
        let (began, usage, spent) = (Instant::now(), self.usage, self.tools.router.spent());
        self.tools.refused.store(0, Ordering::Relaxed);
        self.tools.new_turn();
        {
            // Going on is still the same request, with everything the user added to it.
            let mut request = self.tools.request.lock().unwrap();
            if new.is_some() || request.is_empty() {
                *request = self.tools.lead.clone().unwrap_or(input.into());
            }
        }
        *self.tools.choice.lock().unwrap() = self.choice.clone();
        // Edits before a stop or an error still wait for their test when the work goes on.
        if new.is_some() {
            self.tools.unchecked.store(false, Ordering::Relaxed);
            self.tools.self_checked.store(false, Ordering::Relaxed);
        }
        self.tools.confirmed.lock().unwrap().clear();
        self.changed.clear();
        let mut added = String::new();
        for (event, more) in [("SessionStart", json!({})), ("UserPromptSubmit", json!({"prompt": input}))] {
            let start = event == "SessionStart";
            if start && self.greeted || !start && new.is_none() || !self.tools.hooks.has(event) {
                continue;
            }
            let said = self.tools.hooks.run(event, more, &self.tools.cancel);
            self.tools.hook_failures(said.failed);
            if let Some(why) = said.deny {
                return Err(format!("Your hook stopped this message: {why}"));
            }
            added += &said.context;
        }
        self.greeted = true;
        if !added.is_empty() {
            added = format!("\n\n(Added by the user's hooks.)\n{added}");
        }
        close_open_calls(&mut self.history);
        let id = match new {
            Some(_) => self.ask_for(input, &added),
            None => {
                let id = self.session.turn(WENT_ON);
                // An answer of the model comes last, so it needs a word to speak again.
                if matches!(self.history.last(), Some(Message::Assistant { .. })) {
                    self.push(Message::user("(Go on where you stopped.)"));
                }
                id
            }
        };
        self.run_turn(input, &id, (began, usage, spent))
    }

    /// Adds the user's message to the conversation. Returns the id of the new turn.
    fn ask_for(&mut self, input: &str, added: &str) -> String {
        let (text, mut images) = self.attach(input);
        let more = std::mem::take(&mut self.attached);
        images.extend(more.1);
        let mut text = text + &more.0;
        if self.tools.specs.iter().any(|t| t.name == "start_agents") {
            text += &prompt::split_note(input);
        }
        self.tools.refresh_skills();
        let new: Vec<_> =
            self.tools.skills().into_iter().filter(|s| !s.by_hand && !self.told.contains(&s.name)).collect();
        if !new.is_empty() {
            text += &prompt::skill_note(&new);
            self.told.extend(new.into_iter().map(|s| s.name));
        }
        let words = self.tools.redactor.clean(input);
        let id = self.session.turn(&words);
        self.asked.push(words);
        self.push(Message::User { text: self.tools.redactor.clean(&(text + added)), images });
        id
    }

    fn run_turn(
        &mut self,
        input: &str,
        id: &str,
        (began, usage, spent): (Instant, Usage, f64),
    ) -> Result<Outcome> {
        // Saving the "before" state takes a moment in big projects, so it runs while the model thinks.
        let undo = self.undo.clone();
        let mut saving = undo.map(|u| std::thread::spawn(move || u.save()));
        let before: Arc<Mutex<Option<String>>> = Default::default();
        self.before = before.clone();
        let mut wait_for_save = |ui: &dyn Ui| {
            if let Some(job) = saving.take() {
                match job.join() {
                    Ok(Ok(id)) => *before.lock().unwrap() = Some(id),
                    Ok(Err(e)) => {
                        ui.event(Event::Notice(format!("Undo is off for this turn: {}", one_line(&e, 200))))
                    }
                    Err(_) => {}
                }
            }
        };
        let result = self.work(&mut wait_for_save);
        wait_for_save(&*self.tools.ui);
        let before = self.before.lock().unwrap().take();
        if let (Some(u), Some(b)) = (&self.undo, before) {
            match u.finish(&b, id, &one_line(input, 60)) {
                Ok(files) => {
                    self.tools.touched.lock().unwrap().extend(files.iter().cloned());
                    self.changed = files;
                    self.name_changed_tests(u, &b);
                }
                Err(e) => self.notice(format!("This turn cannot be undone: {}", one_line(&e, 200))),
            }
        }
        self.ui().event(Event::Status(self.status()));
        let result = match result {
            Err(e) if e.kind == ErrorKind::Cancelled => {
                close_open_calls(&mut self.history);
                Ok(Outcome::Stopped)
            }
            Err(e) if e.can_retry() || e.kind == ErrorKind::Credit => {
                let wait = e.retry_after.filter(|s| *s >= 60).map(|s| match s.div_ceil(60) {
                    m @ ..120 => format!(" It should work again in about {m} minutes."),
                    m => format!(" It should work again in about {} hours.", m.div_ceil(60)),
                });
                Err(format!(
                    "{}.{} Nothing is lost: /continue in the app goes on where it stopped, also with another model.",
                    e.message.trim_end_matches('.'),
                    wait.unwrap_or_default()
                ))
            }
            Err(e) => Err(e.message),
            Ok(o) => Ok(o),
        };
        self.log(&result, began.elapsed(), usage, spent);
        result
    }

    /// Notes where the time and money of this turn went.
    fn log(&self, result: &Result<Outcome>, took: Duration, before: Usage, spent: f64) {
        // Without a saved session this is a helper or a measurement, or the user wants no traces.
        if self.session.id.is_empty() {
            return;
        }
        let t = *self.tools.tally.lock().unwrap();
        let e = crate::log::Entry {
            time: crate::session::now(),
            model: self.status().model,
            outcome: result.as_ref().map_or("error", |o| o.name()).into(),
            seconds: took.as_secs_f64(),
            model_seconds: self.waited.0.as_secs_f64(),
            tool_seconds: self.waited.1.as_secs_f64(),
            check_seconds: t.check_time.as_secs_f64(),
            calls: self.waited.2,
            input: self.usage.input - before.input,
            cached: self.usage.cached - before.cached,
            output: self.usage.output - before.output,
            cost: self.tools.router.spent() - spent,
            edits: t.edits,
            failed_edits: t.failed_edits,
            checks: t.checks,
            cache_lost: self.cache_lost.clone(),
        };
        crate::log::add(self.tools.brain.lock().unwrap().dir(), &e);
    }

    /// What is known about a failure besides its output.
    fn about(&self, check: &Check) -> String {
        let mut text = String::new();
        if !check.hint.is_empty() {
            text += &format!("\n\n{}", check.hint);
        }
        let before = self.before.lock().unwrap().clone();
        let old = before.map(|b| self.tools.failed_with(&b)).unwrap_or_default();
        let old: Vec<String> = check.failed.iter().filter(|f| old.contains(f)).cloned().collect();
        if !old.is_empty() {
            text += &format!(
                "\n\nAlready failed before you changed anything in this turn: {}. Leave these alone unless the user asked for them.",
                some(&old)
            );
        }
        text
    }

    fn work(&mut self, wait_for_save: &mut dyn FnMut(&dyn Ui)) -> Result<Outcome, touchdown_models::Error> {
        let invalid = |m: String| touchdown_models::Error::new(ErrorKind::Invalid, m);
        let max_rounds = self.tools.router.config.read().unwrap().max_fix_rounds;
        let mut rounds = 0;
        let mut last_check = None;
        let mut late = false;
        let mut repeats: HashMap<String, usize> = HashMap::new();
        let mut held = 0;
        let mut circles = Circles::default();
        let mut silent = 0;
        for _ in 0..self.max_steps {
            self.tools.cancel.check()?;
            self.read_inbox();
            self.guard_spending().map_err(invalid)?;
            self.warn_of_limit();
            let target = self.target().map_err(invalid)?;
            self.shorten_if_needed(&target)?;
            let began = Instant::now();
            let reply = self.ask(&target);
            self.waited.0 += began.elapsed();
            let reply = reply?;
            self.waited.2 += 1;
            self.steps += 1;
            let calls = reply.calls().to_vec();
            self.push(reply.message.clone());
            self.ui().event(Event::Status(self.status()));

            if calls.is_empty() {
                if !self.inbox.lock().unwrap().is_empty() {
                    continue;
                }
                if reply.cut_off {
                    self.push(Message::user(
                        "(Your answer reached the length limit. Continue where you stopped.)",
                    ));
                    continue;
                }
                if no_answer(&reply.message) && silent < 2 {
                    silent += 1;
                    self.push(Message::user(GO_ON));
                    continue;
                }
                if !self.tools.unchecked.swap(false, Ordering::Relaxed) || self.tools.check.is_none() {
                    if self.tools.self_checked.load(Ordering::Relaxed) {
                        last_check = Some(true);
                    } else if last_check == Some(true) {
                        // It passed, and then failed when the model ran it itself.
                        last_check = None;
                    }
                    if last_check != Some(false) && self.look_again() || self.hook_goes_on(&mut held) {
                        continue;
                    }
                    return Ok(match last_check {
                        Some(true) => self.passed(),
                        Some(false) => self.failing(),
                        None => Outcome::Finished,
                    });
                }
                // Before the work is called failing, everything must have run.
                let near = rounds < max_rounds;
                let Some(check) = self.tools.check_from(near) else { return Ok(Outcome::Finished) };
                self.tools.cancel.check()?;
                last_check = (!check.unknown()).then_some(check.ok);
                self.tools.self_checked.store(check.ok, Ordering::Relaxed);
                if check.missing {
                    self.notice(
                        "The check needs a program that is not installed here, so this is not tested.",
                    );
                    if late {
                        return Ok(Outcome::Finished);
                    }
                    late = true;
                    self.push(Message::user(format!(
                        "(Automatic check, not written by the user.) `{}` could not run, because a program is missing:\n{}\n\nThis says nothing about your change. If it is one of the project's own packages, install them the usual way. If not, change nothing, do not look for a way around it, and tell the user what is missing and that the work is not tested.",
                        self.tools.check.as_deref().unwrap_or(""),
                        crate::text::tail(&check.text, 2000),
                    )));
                    // So the check runs again after an installation.
                    self.tools.unchecked.store(true, Ordering::Relaxed);
                    continue;
                }
                if check.timed_out {
                    let minutes = self.tools.router.config.read().unwrap().check_minutes;
                    self.notice(format!(
                        "The check did not finish in {minutes} minutes, so this is not tested. Give it more time with `check_minutes` in config.toml, or set a smaller check with `touchdown check`."
                    ));
                    if late {
                        return Ok(Outcome::Finished);
                    }
                    late = true;
                    self.push(Message::user(format!(
                        "(Automatic check, not written by the user.) `{}` was stopped after {minutes} minutes. That is no failure: the tests may just be slow. The end of its output:\n{}\n\nIf your change can make something run forever, fix that. If not, change nothing, do not run the whole check again, and tell the user that it did not finish.",
                        self.tools.check.as_deref().unwrap_or(""),
                        crate::text::tail(&check.text, 3000),
                    )));
                    continue;
                }
                if check.ok {
                    if self.look_again() || self.hook_goes_on(&mut held) {
                        continue;
                    }
                    return Ok(self.passed());
                }
                rounds += 1;
                self.failed = true;
                if rounds > max_rounds {
                    self.notice(format!("The check still fails after {max_rounds} attempts."));
                    return Ok(self.failing());
                }
                // The usual model is stuck, so a stronger one takes over.
                if rounds == 2 && self.choice == "auto" {
                    self.level = Level::Best;
                    if let Ok(t) = self.target() {
                        self.notice(format!("Switching to {} for this one.", short(&t.name())));
                    }
                }
                self.push(Message::user(format!(
                    "(Automatic check, not written by the user.) `{}` failed:\n{}{}\n\nFix the cause. If this failure is unrelated to your change, leave it alone and say so.",
                    self.tools.check.as_deref().unwrap_or(""),
                    check.text,
                    self.about(&check),
                )));
                continue;
            }

            silent = 0;
            let ui = self.tools.ui.clone();
            let began = Instant::now();
            let results = self.tools.run_all(&calls, &mut || wait_for_save(&*ui));
            self.waited.1 += began.elapsed();
            let sees = target.info.sees_images;
            let mut images = vec![];
            let mut stuck = 0;
            for (call, done) in calls.iter().zip(results) {
                // Tests that pass say the same each time, and that is progress.
                if !(done.ok && crate::results::read(true, &done.text).passed.is_some()) {
                    circles.saw(&call.name, &done.text);
                }
                let mut text = done.text;
                if !done.ok {
                    let n = repeats.entry(format!("{} {}", call.name, call.arguments)).or_default();
                    *n += 1;
                    stuck = stuck.max(*n);
                    if *n >= 2 {
                        text += "\n(This exact call has failed before. Try something different.)";
                    }
                }
                if !done.images.is_empty() && !sees {
                    text += " This model cannot see images.";
                } else {
                    images.extend(done.images);
                }
                self.push(Message::Tool { id: call.id.clone(), name: call.name.clone(), text });
            }
            if !images.is_empty() {
                self.push(Message::User { text: "(The images you opened.)".into(), images });
            }
            if stuck >= 5 {
                self.notice("Stopped: the same step kept failing.");
                return Ok(if last_check == Some(false) { self.failing() } else { Outcome::Stopped });
            }
            if circles.lost() {
                self.failed = true; // so it thinks longer from here on
                self.notice("Many steps without an end. Asking the model to stop and think.");
                self.push(Message::user(STEP_BACK));
            }
        }
        self.notice(format!("Stopped after {} steps. /continue goes on.", self.max_steps));
        Ok(Outcome::Stopped)
    }

    /// What a passing check means in this project.
    fn passed(&self) -> Outcome {
        // `cargo test` and others are happy with no tests at all.
        let none =
            self.tools.last_check.lock().unwrap().as_ref().is_some_and(|c| c.ok && c.passed == Some(0));
        let jvm = |c: &String| c.contains("gradlew test") || c.starts_with("mvn ");
        let none = none
            || self.tools.check.as_ref().is_some_and(jvm)
                && !touchdown_brain::has_jvm_tests(&self.tools.root);
        if self.tools.builds || none { Outcome::Builds } else { Outcome::Passed }
    }

    /// The check fails at the end. If it passed before the second look sent the work back, the files go
    /// back to that point: a repair must not leave things worse than they were.
    fn failing(&mut self) -> Outcome {
        let good = self.look.take().filter(|l| l.rounds > 0 && !l.more).map(|l| l.good);
        let (Some(good), Some(undo)) = (good, self.undo.clone()) else { return Outcome::Failing };
        // What a command, a helper or the user wrote meanwhile cannot be told apart from the repair.
        match undo.put_back(&good, |f| self.tools.only_ours(&undo, &good, f)) {
            Ok(files) if !files.is_empty() => {
                self.notice("The repair after the second look broke the check, so it was taken back.");
                self.push(Message::user(format!(
                    "(Touchdown put these files back to how they were when the check last passed: {})",
                    files.join(", ")
                )));
                match self.tools.run_check() {
                    _ if self.tools.cancel.is_stopped() => Outcome::Stopped,
                    Some(c) if c.ok => self.passed(),
                    _ => Outcome::Failing,
                }
            }
            _ => Outcome::Failing,
        }
    }

    /// Tells the user when tests that existed were changed: a check that was made easier proves less.
    fn name_changed_tests(&self, undo: &Checkpoints, before: &str) {
        // A helper's changes are looked at when everything is combined.
        let Ok(now) = undo.save() else { return };
        let mut old = undo.altered(before, &now).unwrap_or_default();
        old.retain(|f| crate::results::is_test(f));
        if !old.is_empty() {
            self.notice(format!("Existing tests were changed: {}. Look at these yourself.", some(&old)));
        }
    }

    /// The second look at work that seems done. True if it sent the work back.
    fn look_again(&mut self) -> bool {
        let on = self.tools.router.config.read().unwrap().second_look;
        if !on || self.tools.lead.is_some() || !self.tools.boxed || !self.tools.root.join(".git").exists() {
            return false;
        }
        let before = self.before.lock().unwrap().clone();
        let (Some(undo), Some(before)) = (self.undo.clone(), before) else { return false };
        let Ok(now) = undo.save() else { return false };
        // Its objections changed nothing in the files, so there is nothing new to look at.
        if self.look.as_ref().is_some_and(|l| l.tests.is_none() || l.good == now) {
            if self.look.as_ref().is_some_and(|l| l.rounds > 0) {
                self.notice("The model kept its work as it is, although a test of the second look fails. Read its reason.");
            }
            return false;
        }
        let changed = undo.changed(&before, &now).unwrap_or_default();
        let code = |f: &str| !crate::tools::is_prose(Path::new(f)) && !crate::results::is_test(f);
        if !changed.iter().any(|c| code(&c.1)) {
            return false;
        }
        let id = self.tools.next_id.fetch_add(1, Ordering::Relaxed);
        let title = "Second look".to_string();
        let ui = self.tools.ui.clone();
        ui.event(Event::ToolStart { id, title: title.clone(), name: "look".into(), path: None });
        let seen = self.look_at(id, &undo, &before, &now);
        let end = |ok: bool, summary: String, output: String| {
            ui.event(Event::ToolEnd { id, title, ok, summary, diff: vec![], output, change: None })
        };
        let rounds = self.look.as_ref().map_or(0, |l| l.rounds);
        match seen {
            Ok(Seen::Bad(failed, text)) => {
                end(false, format!("{} fails", some(&failed)), text.clone());
                if rounds >= 2 {
                    self.notice(format!(
                        "Still open after two repairs: {} from the second look fails.",
                        some(&failed)
                    ));
                    return false;
                }
                if let Some(l) = &mut self.look {
                    (l.rounds, l.good, l.more) = (rounds + 1, now, false);
                }
                self.tools.forget_writes();
                self.push(Message::user(self.tools.redactor.clean(&text)));
                return true;
            }
            Ok(Seen::Good(words)) => end(true, words, String::new()),
            // It is an extra, so a problem in it never spoils the work.
            Ok(Seen::Nothing(why)) | Err(why) => {
                end(true, format!("nothing learned: {}", one_line(&why, 160)), String::new())
            }
        }
        false
    }

    fn look_at(&mut self, id: u64, undo: &Checkpoints, before: &str, now: &str) -> Result<Seen> {
        let root = self.tools.root.clone();
        crate::git::check_settings(&root)?;
        let mut place = Place::new(&root, &self.tools.router.home().0)?;
        let commit = place.snapshot()?;
        let tools = self.tools.clone();
        let mut lead = tools.lead_for_helpers();
        // It works in a copy and must not change its ways when the user changes the mode meanwhile.
        lead.mode = Arc::new(RwLock::new(Mode::Auto));
        let looker = Looker { tools: &tools, lead, cancel: &tools.cancel, id };
        if self.look.is_none() {
            let change = tools.redactor.clean(&undo.patch(before, now)?);
            let tests = looker.write(&mut place, &commit, &change);
            self.look = Some(Looked { tests: None, rounds: 0, good: now.into(), more: false });
            let tests = tests?;
            self.look.as_mut().unwrap().tests = tests;
        }
        let Some(tests) = self.look.as_ref().and_then(|l| l.tests.as_ref()) else {
            return Ok(Seen::Nothing("no usable tests were written".into()));
        };
        looker.judge(tests, &mut place, &commit, &Span { undo, before, now })
    }

    /// Lets a Stop hook send the agent back to work, at most three times in one turn.
    fn hook_goes_on(&mut self, held: &mut usize) -> bool {
        if *held >= 3 || !self.tools.hooks.has("Stop") {
            return false;
        }
        let more = json!({"continuation_active": *held > 0});
        let said = self.tools.hooks.run("Stop", more, &self.tools.cancel);
        self.tools.hook_failures(said.failed);
        let Some(why) = said.go_on.filter(|_| !self.tools.cancel.is_stopped()) else { return false };
        *held += 1;
        self.notice(format!("Your hook asks for more: {}", one_line(&why, 200)));
        let text = format!("(From the user's hook, which runs when you finish.) {why}");
        self.push(Message::user(self.tools.redactor.clean(&text)));
        true
    }

    fn read_inbox(&mut self) {
        let typed: Vec<String> = self.inbox.lock().unwrap().drain(..).collect();
        if let Some(l) = self.look.as_mut().filter(|_| !typed.is_empty()) {
            l.more = true;
        }
        for t in typed {
            self.ui().event(Event::Steered(t.clone()));
            *self.tools.request.lock().unwrap() += &format!("\n{t}");
            self.asked.push(self.tools.redactor.clean(&t));
            let (text, images) = self.attach(&t);
            self.push(Message::User { text: self.tools.redactor.clean(&text), images });
        }
    }

    /// Tells the model once when nine tenths of the spending limit are used, so that it ends well instead
    /// of being cut off in the middle.
    fn warn_of_limit(&mut self) {
        let (spent, limit) =
            (self.tools.router.spent(), self.tools.router.config.read().unwrap().spend_limit_usd);
        if spent < limit * 0.9 || self.limit_near == limit {
            return;
        }
        self.limit_near = limit;
        self.notice("Nine tenths of the spending limit are used. The model is told to finish up.");
        self.push(Message::user(FINISH_UP));
    }

    fn guard_spending(&mut self) -> Result<()> {
        let router = &self.tools.router;
        // Agents that work side by side wait here, so the user is asked once. The settings stay free
        // meanwhile, because the window reads them to draw the question.
        let _one = router.limit.lock().unwrap();
        let (spent, limit) = (router.spent(), router.config.read().unwrap().spend_limit_usd);
        if spent < limit {
            return Ok(());
        }
        let d = touchdown_models::catalog::dollars;
        let q = crate::ui::Question {
            title: format!("This session has used {}. Continue?", d(spent)),
            detail: format!("Your limit is {}. Yes allows the same amount again.", d(limit)),
            reason: String::new(),
            can_always: false,
            from: None,
        };
        match self.tools.ui.ask(&q) {
            crate::Answer::No(_) => Err(format!("Stopped at your spending limit of {}.", d(limit))),
            _ => {
                router.config.write().unwrap().spend_limit_usd = spent + limit.max(0.01);
                if std::mem::take(&mut self.limit_near) > 0.0 {
                    self.session.add(&Message::user(LIMIT_RAISED));
                    self.history.push(Message::user(LIMIT_RAISED));
                }
                Ok(())
            }
        }
    }

    fn effort(&self) -> Option<Effort> {
        self.tools.router.config.read().unwrap().effort.effort(self.failed)
    }

    fn request(&self, t: &Target, patience: u64) -> Result<Reply, touchdown_models::Error> {
        let room = (t.context() / 4).clamp(2000, 16_000) as u32;
        let req = Request {
            model: &t.info.id,
            system: &self.system,
            messages: &self.history,
            tools: &self.tools.specs,
            max_tokens: room,
            patience,
            effort: self.effort(),
            thread: &self.thread,
        };
        let ui = &self.tools.ui;
        let mut thinking = false;
        let mut wrote = false;
        let reply = self.tools.router.complete(t, &req, &self.tools.cancel, &mut |d| match d {
            Delta::Text(s) => {
                wrote = true;
                ui.event(Event::Text(s))
            }
            Delta::Reasoning(_) if !thinking => {
                thinking = true;
                ui.event(Event::Thinking)
            }
            Delta::Reasoning(_) => {}
            Delta::Tool(n) => ui.event(Event::Writing(n)),
            Delta::Retry { reason, wait_s } => {
                wrote = false;
                ui.event(Event::Retry(format!(
                    "{}. Trying again in {wait_s}s.",
                    reason.trim_end_matches('.')
                )))
            }
        });
        if wrote {
            ui.event(Event::TextEnd);
        }
        reply
    }

    fn ask(&mut self, t: &Target) -> Result<Reply, touchdown_models::Error> {
        // A busy model should not stop the work when Auto can pick another.
        let other = if self.level == Level::Best { Level::Balanced } else { Level::Best };
        let next = match self.choice == "auto" {
            true => self.tools.router.target("auto", other).ok().filter(|n| n.info.id != t.info.id),
            false => None,
        };
        let reply = match self.request(t, if next.is_some() { 30 } else { PATIENCE }) {
            Err(e) if e.kind == ErrorKind::TooLong => {
                self.make_room(t, Why::Refused)?;
                self.request(t, PATIENCE)?
            }
            Err(e) if e.can_retry() && next.is_some() => {
                let next = next.ok_or(e)?;
                self.notice(format!("{} is not answering. Using {}.", short(&t.name()), short(&next.name())));
                self.level = other;
                let reply = self.request(&next, PATIENCE)?;
                self.usage += reply.usage;
                self.cost += next.info.cost(&reply.usage);
                self.context_used = reply.usage.input + reply.usage.output;
                self.note_cache(&next, &reply.usage);
                return Ok(reply);
            }
            r => r?,
        };
        self.note_cache(t, &reply.usage);
        self.usage += reply.usage;
        self.cost += t.info.cost(&reply.usage);
        self.context_used = reply.usage.input + reply.usage.output;
        if !self.warned && t.info.token_price.is_none() && !t.provider.is_tensorfactory() {
            self.warned = true;
            self.notice("This model has no known price, so your spending limit does not cover it.");
        }
        Ok(reply)
    }

    /// Finds out why a provider did not use what it had kept, which makes a request dearer and slower.
    fn note_cache(&mut self, t: &Target, u: &Usage) {
        let (model, effort) = (t.name(), self.effort());
        let old = self.kept.replace(Kept { model: model.clone(), effort, size: u.input, at: Instant::now() });
        // Without one hit so far, the provider may not report any.
        let Some(old) = old.filter(|o| o.size > 4000 && u.cached < o.size / 2 && self.usage.cached > 0)
        else {
            return;
        };
        self.cache_lost.push(
            match () {
                _ if old.model != model => "another model",
                _ if u.input < old.size => "shortened conversation",
                _ if old.effort != effort => "other effort",
                _ if old.at.elapsed() > Duration::from_secs(300) => "long pause",
                _ => "dropped by the provider",
            }
            .into(),
        );
    }

    /// An estimate in tokens of everything that is sent.
    fn size(&self) -> usize {
        self.history.iter().map(Message::tokens).sum::<usize>() + self.system.len() / 4 + 2500
    }

    fn shorten_if_needed(&mut self, t: &Target) -> Result<(), touchdown_models::Error> {
        match self.size() > limit(t) && self.history.len() > 4 {
            true => self.make_room(t, Why::Full),
            false => Ok(()),
        }
    }

    /// Shortens the conversation because the user asked for it.
    pub fn shorten(&mut self, t: &Target) -> Result<(), touchdown_models::Error> {
        if self.history.is_empty() {
            return Ok(());
        }
        self.make_room(t, Why::Asked)
    }

    /// Replaces the older part of the conversation with a summary. The newest messages stay as they are.
    fn make_room(&mut self, t: &Target, why: Why) -> Result<(), touchdown_models::Error> {
        let limit = limit(t);
        let all: usize = self.history.iter().map(Message::tokens).sum();
        let room = match why {
            Why::Asked => (limit / 8).min(8_000),
            Why::Full => (limit / 4).min(40_000),
            Why::Refused => (limit / 8).min(20_000),
        };
        let start = tail_start(&self.history, room.min(all / 2));
        self.tools.forget_reads();
        // Old tool output is the bulk of a long conversation, and it can be read again.
        let mut small = self.history.clone();
        trim(&mut small[..start], 1_000);
        if why == Why::Full {
            let saved = all - small.iter().map(Message::tokens).sum::<usize>();
            if self.size() - saved < limit * 6 / 10 {
                self.notice("Made room by leaving out old tool output.");
                self.history = small;
                self.session.reset(&self.history);
                return Ok(());
            }
        }
        self.notice("Shortening the conversation. The newest messages stay as they are.");
        // The full text costs less when it fits: the model has it cached.
        let fits = why != Why::Refused && self.size() + 10_000 < t.context() as usize;
        let mut source = if fits { self.history.clone() } else { small };
        source.push(Message::user(prompt::SUMMARISE));
        let mut reply = self.request_quiet(t, &source);
        if reply.as_ref().is_err_and(|e| e.kind == ErrorKind::TooLong) {
            trim(&mut source, 200);
            let each = (limit * 2 / source.len().max(1)).clamp(200, 4_000);
            for m in &mut source {
                if let Message::User { text, .. } | Message::Assistant { text, .. } = m {
                    *text = crate::text::middle_cut(text, each);
                }
            }
            reply = self.request_quiet(t, &source);
        }
        let reply = reply?;
        if reply.text().trim().is_empty() {
            return Err(touchdown_models::Error::new(
                ErrorKind::TooLong,
                "The conversation is too long and could not be shortened. Use /clear to start a new one.",
            ));
        }
        self.usage += reply.usage;
        self.cost += t.info.cost(&reply.usage);
        let tail = self.history.split_off(start);
        let end = match tail.is_empty() {
            true => "Continue from where the summary ends.",
            false => "The messages after this one are the newest, word for word. Continue from there.",
        };
        self.history = vec![Message::user(format!(
            "(Summary of the conversation so far.)\n{}\n\n{}(What the user asked, word for word, oldest first.)\n{}\n{end}",
            reply.text().trim(),
            self.facts(),
            self.requests(6_000),
        ))];
        self.history.extend(tail);
        self.context_used = self.size() as u64;
        self.session.reset(&self.history);
        Ok(())
    }

    /// What the program itself knows. A summary by a model can get these wrong.
    fn facts(&self) -> String {
        let files: Vec<String> = self.tools.touched.lock().unwrap().iter().cloned().collect();
        let mut s = String::new();
        if !files.is_empty() {
            let more = files.len().saturating_sub(60);
            s += &format!("Files changed: {}", files[..files.len() - more].join(", "));
            s += &if more > 0 { format!(" and {more} more\n") } else { "\n".into() };
        }
        if let Some(c) = &*self.tools.last_check.lock().unwrap() {
            s += "Last run of the check: ";
            s += &match (c.ok, c.failed.is_empty()) {
                (true, _) => "passed".to_string(),
                (_, true) => "failed".into(),
                _ => format!("failed, with {}", some(&c.failed)),
            };
            if self.tools.unchecked.load(Ordering::Relaxed) {
                s += ". Files changed after it, so it says nothing about them";
            }
            s += "\n";
        }
        if s.is_empty() { s } else { format!("(Facts noted by Touchdown, not by the model.)\n{s}\n") }
    }

    /// The user's requests, newest first in line for the space, the current one nearly whole.
    fn requests(&self, mut room: usize) -> String {
        let mut kept = vec![];
        for (i, a) in self.asked.iter().rev().enumerate() {
            let text = crate::text::middle_cut(a.trim(), if i == 0 { 12_000 } else { 1_500 });
            if i > 0 && text.len() > room {
                kept.push("- (older requests left out)\n".to_string());
                break;
            }
            room = room.saturating_sub(text.len());
            kept.push(format!("- {text}\n"));
        }
        kept.into_iter().rev().collect()
    }

    fn request_quiet(&self, t: &Target, messages: &[Message]) -> Result<Reply, touchdown_models::Error> {
        let req = Request {
            model: &t.info.id,
            system: &self.system,
            messages,
            tools: &self.tools.specs,
            max_tokens: 8000,
            patience: PATIENCE,
            effort: self.effort(),
            thread: &self.thread,
        };
        self.tools.router.complete(t, &req, &self.tools.cancel, &mut |_| {})
    }
}

/// The command that checks a project: the user's own choice, its tests, or at least its build.
pub fn check_of(brain: &Brain, root: &Path) -> Option<String> {
    let set = std::fs::read_to_string(brain.dir().join("check")).ok();
    set.or_else(|| touchdown_brain::check_command(root).or_else(|| touchdown_brain::build_command(root)))
        .map(|c| c.trim().to_string())
        .filter(|c| !c.is_empty())
}

/// Answers a question about the work without becoming part of it. Can run while the agent works.
pub fn side_question(
    tools: &Tools,
    choice: &str,
    session: &str,
    question: &str,
    cancel: &Cancel,
) -> Result<String> {
    let target = tools.router.target(choice, Level::Balanced)?;
    let dir = tools.brain.lock().unwrap().dir().to_path_buf();
    // The file is always complete, also in the middle of a turn.
    let (system, mut messages) = Session::read(&dir, session).unwrap_or_default();
    messages.push(Message::user(format!(
        "(A side question from the user. Answer it in a few sentences from what you already know. Do not call tools, and do not go on with the task here.)\n{}",
        tools.redactor.clean(question)
    )));
    let req = Request {
        model: &target.info.id,
        system: &system,
        messages: &messages,
        tools: &tools.specs,
        max_tokens: 4000,
        ..Default::default()
    };
    let r = tools.router.complete(&target, &req, cancel, &mut |_| {}).map_err(|e| e.message)?;
    match r.text().trim() {
        "" => Err("No answer came back. Ask it in the conversation instead.".into()),
        t => Ok(t.into()),
    }
}

/// What fills the model's memory: a name and an estimate in tokens for each part.
pub fn breakdown(system: &str, history: &[Message], tools: &[ToolSpec]) -> Vec<(&'static str, usize)> {
    let map = system.find("\nProject summary\n").unwrap_or(system.len());
    let skills = system.find("\nSkills. When one fits").unwrap_or(map).min(map);
    let own = system.find("\nInstructions from ").unwrap_or(skills).min(skills);
    let tools: usize =
        tools.iter().map(|t| t.name.len() + t.description.len() + t.schema.to_string().len()).sum();
    let (mut user, mut answers, mut results) = (0, 0, 0);
    for m in history {
        *match m {
            Message::User { .. } => &mut user,
            Message::Assistant { .. } => &mut answers,
            Message::Tool { .. } => &mut results,
        } += m.tokens();
    }
    vec![
        ("Touchdown's own rules", own / 4),
        ("Project instructions", (skills - own) / 4),
        ("Skill list", (map - skills) / 4),
        ("Project summary", (system.len() - map) / 4),
        ("Tool descriptions", tools / 4),
        ("Messages to the model", user),
        ("Its answers and steps", answers),
        ("Tool results", results),
    ]
}

/// Very long conversations are slow and costly even when they fit.
fn limit(t: &Target) -> usize {
    (t.context() * 3 / 4).min(400_000) as usize
}

/// Where the newest messages begin that fit in `room`. Never between a call and its result.
fn tail_start(m: &[Message], room: usize) -> usize {
    let (mut start, mut sum) = (m.len(), 0);
    for (i, x) in m.iter().enumerate().rev() {
        sum += x.tokens();
        if sum > room {
            break;
        }
        if !matches!(x, Message::Tool { .. }) {
            start = i;
        }
    }
    start
}

/// Cuts tool output and drops pictures.
fn trim(messages: &mut [Message], each: usize) {
    for m in messages {
        match m {
            Message::Tool { text, .. } if text.len() > each * 2 => {
                *text = crate::text::middle_cut(text, each)
                    + "\n(Shortened to make room. Run it again if you need the rest.)";
            }
            Message::User { images, .. } => images.clear(),
            _ => {}
        }
    }
}

/// `qwen/qwen3.8-27b` → `qwen3.8-27b`.
pub fn short(id: &str) -> &str {
    id.rsplit('/').next().unwrap_or(id)
}
