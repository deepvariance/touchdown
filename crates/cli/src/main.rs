//! The `touchdown` command.

mod acp;
mod args;
mod json;
mod pick;
mod setup;

use args::Args;
use std::io::{IsTerminal, Read, Write};
use std::path::{Path, PathBuf};
use std::process::ExitCode;
use std::sync::Arc;
use touchdown_brain::Brain;
use touchdown_core::bench::{self, Runner};
use touchdown_core::session::Session;
use touchdown_core::trust::{Trust, fingerprint_text, open_check, project_extras};
use touchdown_core::{
    Agent, Config, Home, Mode, Options, Outcome, Router, Ui, config, fetch, parallel, plugins, sandbox,
    skills,
};
use touchdown_models::catalog::dollars;
use touchdown_models::media::{MediaRequest, estimate, frame};
use touchdown_models::{Cancel, Kind};
use touchdown_tui::picture::{Live, Picture};
use touchdown_tui::plain::Plain;
use touchdown_tui::style::{accent, bold, clean, dim, green, red};

const HELP: &str = "\
Touchdown: a coding agent for your terminal. Give it a goal; it codes, tests and fixes until it works.

  touchdown                      start in this project
  touchdown \"fix the login bug\"  start with a task
  touchdown run \"task\"           do one task without the app, for scripts
  touchdown resume [id]          continue the last (or a given) conversation
  touchdown acp                  work inside an editor such as Zed
  touchdown undo                 take back the last change
  touchdown parallel \"a\" \"b\"     several agents at once, merged safely

Models
  touchdown login [provider]     add a provider: TensorFactory, ChatGPT, Anthropic, Ollama
                                 and more, or web search: brave, tavily, exa
  touchdown logout <provider>    remove a key
  touchdown models [kind]        list models: language, image, video, speech, tts, music

Media
  touchdown image \"a red fox\" [-o fox.png] [--size 16:9] [--input photo.jpg]
  touchdown video \"waves\" [-o waves.mp4] [--seconds 5] [--input photo.jpg]
  touchdown speak \"hello\" [-o hello.wav] [--voice name]
  touchdown music \"calm piano\" [-o song.mp3] [--seconds 60] [--lyrics words.txt]
  touchdown transcribe talk.mp3

Extend
  touchdown plugin list | add <folder or git address> | accept <name> | remove <name>
  touchdown skills               list skills
  touchdown skills add <link>    add one: a GitHub link, owner/repo, or a line with npx skills add
  touchdown skills remove <name>
  touchdown mcp                  list tool servers
  touchdown mcp login <name>     sign in to a tool server in the browser; logout ends it
  touchdown trust | untrust      let this project's own instructions, tools, hooks and skills count

More
  touchdown brain [forget]       what is remembered about this project
  touchdown check \"npm test\"     set the command that proves this project works
  touchdown stats                where the time and money in this project went
  touchdown config               show settings and where they are
  touchdown doctor               check that everything is ready
  touchdown bench <tasks>        measure solved tasks, time and cost

Options for a task
  -m, --model <name>    auto, fast, balanced, best, a model id, or provider:model
      --mode <mode>     auto (default), ask, or plan
      --check <cmd>     check command for this run; \"\" for none
      --limit <usd>     stop at this cost
  -C <folder>           work in another folder
      --session <id>    continue a conversation (with run); \"last\" for the newest
      --json            one JSON object per line (with run)
  -q, --quiet           only the answer (with run)
  -y, --yes             skip price questions for media
  -V, --version         show the version
";

type Res = Result<ExitCode, String>;

fn main() -> ExitCode {
    let raw: Vec<String> = std::env::args().skip(1).collect();
    match start(raw) {
        Ok(code) => code,
        Err(e) => {
            eprintln!("{}", red(&clean(&e)));
            ExitCode::FAILURE
        }
    }
}

fn ok() -> Res {
    Ok(ExitCode::SUCCESS)
}

fn start(raw: Vec<String>) -> Res {
    let mut a = Args::parse(raw)?;
    if a.has("help") || a.words.first().is_some_and(|w| w == "help") {
        // `| head` closing the pipe is not an error worth a crash.
        let _ = std::io::stdout().write_all(HELP.as_bytes());
        return ok();
    }
    if a.has("version") {
        println!("touchdown {}", env!("CARGO_PKG_VERSION"));
        return ok();
    }
    let home = Home::default_path();
    let mut config = Config::load(&home)?;
    if let Some(m) = a.get("model") {
        config.model = m.into();
    }
    if let Some(l) = a.get("limit") {
        config.spend_limit_usd =
            l.trim_start_matches('$').parse().map_err(|_| "--limit needs a number of dollars")?;
    }
    if let Some(m) = a.get("mode") {
        config.mode = match m {
            "auto" => Mode::Auto,
            "ask" => Mode::Ask,
            "plan" => Mode::Plan,
            _ => return Err("--mode is auto, ask or plan".into()),
        };
    }
    let dir = PathBuf::from(a.get("dir").unwrap_or("."));
    let router = Arc::new(Router::new(home.clone(), config.clone()));
    let mut o = Options::new(&dir);
    o.mode = config.mode;
    o.check = a.get("check").map(String::from);

    let command = a.words.first().cloned().unwrap_or_default();
    let known = matches!(
        command.as_str(),
        "run"
            | "resume"
            | "undo"
            | "parallel"
            | "login"
            | "logout"
            | "models"
            | "connect"
            | "disconnect"
            | "image"
            | "video"
            | "speak"
            | "music"
            | "transcribe"
            | "plugin"
            | "plugins"
            | "skills"
            | "mcp"
            | "trust"
            | "untrust"
            | "brain"
            | "check"
            | "stats"
            | "config"
            | "doctor"
            | "bench"
            | "acp"
    );
    if !known {
        // One bare word is far more likely a mistyped command than a task.
        if a.words.len() == 1 && !command.contains(char::is_whitespace) {
            return Err(format!(
                "There is no command `{command}`. For a task, use quotes: touchdown \"{command} …\". See touchdown help."
            ));
        }
        let first = (!a.words.is_empty()).then(|| a.words.join(" "));
        return app(router, o, first);
    }
    a.words.remove(0);
    match command.as_str() {
        "run" => run(router, o, &a),
        "acp" => {
            acp::run(home, config);
            ok()
        }
        "resume" => {
            let brain = Brain::open(&config::project_root(&dir)?, &home.0).map_err(|e| e.to_string())?;
            o.resume = Some(conversation(&brain, a.words.first().map_or("last", String::as_str))?);
            app(router, o, None)
        }
        "undo" => {
            let root = config::project_root(&dir)?;
            let folder =
                home.path("undo").join(touchdown_core::trust::fingerprint_text(&root.to_string_lossy()));
            let c = touchdown_core::checkpoint::Checkpoints::open(&root, &folder).ok_or("Undo needs git.")?;
            let (title, files) = c.undo()?;
            println!("Undid \"{}\": {}", clean(&title), files.join(", "));
            println!("{}", dim("Files that git ignores are not covered."));
            ok()
        }
        "parallel" => run_parallel(router, &dir, &a.words),
        "login" | "connect" => setup::login(&home, &a),
        "logout" | "disconnect" => {
            setup::logout(&home, a.words.first().map_or("tensorfactory", String::as_str))
        }
        "models" => models(&router, a.words.first().map(String::as_str)),
        "image" => media(&router, Kind::Image, &a),
        "video" => media(&router, Kind::Video, &a),
        "speak" => media(&router, Kind::Tts, &a),
        "music" => media(&router, Kind::Music, &a),
        "transcribe" => {
            let file = a.words.first().ok_or("Which file? For example: touchdown transcribe talk.mp3")?;
            let bytes = std::fs::read(file).map_err(|e| format!("{file}: {e}"))?;
            let m = router.media_model(Kind::Speech, a.get("model"), false)?;
            let (text, cost) = router.tensorfactory().transcribe(&m, &bytes).map_err(|e| e.message)?;
            println!("{}", clean(&text));
            eprintln!("{}", dim(&format!("{} · {}", m.id, dollars(cost))));
            ok()
        }
        "plugin" | "plugins" => plugin(&home, &a.words),
        "skills" if a.words.first().is_some_and(|w| w == "add") => add_skills(&home, &a.words[1..]),
        "skills" if a.words.first().is_some_and(|w| w == "remove") => {
            fetch::remove(&home, a.words.get(1).ok_or("Which skill?")?)?;
            println!("Removed.");
            ok()
        }
        "skills" => {
            let root = config::project_root(&dir).ok();
            let mine = skills::find(&home.path("skills"));
            println!("{}", bold("Yours"));
            print_skills(&mine, "None yet. Add one: touchdown skills add <GitHub link>");
            if let Some(r) = root {
                println!("\n{}", bold("This project"));
                print_skills(&skills::in_project(&r), "None.");
                if let Some(x) = project_extras(&r).filter(|x| !Trust(&home).has(&x.name, &x.print)) {
                    println!(
                        "{}",
                        dim(&format!("Off until you run `touchdown trust` ({} items).", x.summary.len()))
                    );
                }
            }
            ok()
        }
        "mcp" => {
            let mut list = touchdown_core::mcp::read(&home.path("mcp.json"))?;
            if let Ok(r) = config::project_root(&dir)
                && project_extras(&r).is_some_and(|x| Trust(&home).has(&x.name, &x.print))
            {
                list.extend(touchdown_core::mcp::read(&r.join(".mcp.json"))?);
            }
            match a.words.first().map(String::as_str) {
                None => println!("Your tool servers are read from {}", home.path("mcp.json").display()),
                Some(w @ ("login" | "logout")) => {
                    let name = a.words.get(1).ok_or(format!("Which one? touchdown mcp {w} <name>"))?;
                    let name = touchdown_core::mcp::clean_name(name);
                    list.retain(|s| s.name == name);
                    list.truncate(1);
                    let Some(s) = list.first() else {
                        return Err(format!(
                            "There is no tool server `{name}`. See them all: touchdown mcp. A project's own servers count after `touchdown trust`."
                        ));
                    };
                    if w == "logout" {
                        return setup::mcp_logout(&home, s);
                    }
                    setup::mcp_login(&home, s)?;
                }
                Some(w) => return Err(format!("`{w}` is not a command for tool servers: login or logout.")),
            }
            let here = dir.canonicalize().map_err(|e| e.to_string())?;
            let (up, down) = touchdown_core::mcp::start_all(&list, &here, &home);
            for s in &up {
                let names: Vec<_> = s.tools.iter().map(|t| t.name.as_str()).collect();
                println!("{} {} {}", green("✓"), s.name, dim(&clean(&names.join(", "))));
            }
            down.iter().for_each(|e| println!("{} {}", red("✗"), clean(e)));
            ok()
        }
        "trust" | "untrust" => {
            let root = config::project_root(&dir)?;
            let trust = Trust(&home);
            // Without a sandbox, running the project's tests needs a yes as well.
            let check = match a.get("check") {
                Some(c) => Some(c.to_string()),
                None => {
                    let b = Brain::open(&root, &home.0).map_err(|e| e.to_string())?;
                    touchdown_core::agent::check_of(&b, &root)
                }
            };
            let check =
                check.map(|c| c.trim().to_string()).filter(|c| !c.is_empty() && !sandbox::available());
            let mut wants: Vec<(String, String)> = vec![];
            let mut list = vec![];
            if let Some(x) = project_extras(&root) {
                wants.push((x.name, x.print));
                list = x.summary;
            }
            if let Some(c) = check {
                wants.push((open_check(&root), fingerprint_text(&c)));
                list.push(format!("run the check `{c}` without a sandbox, so nothing contains it"));
            }
            if command == "untrust" {
                trust.set(&open_check(&root), None)?;
                for (name, _) in &wants {
                    trust.set(name, None)?;
                }
                println!("This project's own instructions, tools, hooks and skills are off.");
                return ok();
            }
            if wants.is_empty() {
                println!("This project brings no instructions, tools, hooks or skills of its own.");
                return ok();
            }
            println!("This project wants to:");
            list.iter().for_each(|s| println!("  - {}", clean(s)));
            if setup::yes("Allow this?", false) {
                for (name, print) in &wants {
                    trust.set(name, Some(print))?;
                }
                println!("Trusted. You will be asked again if any of it changes.");
            }
            ok()
        }
        "brain" => {
            let root = config::project_root(&dir)?;
            let mut b = Brain::open(&root, &home.0).map_err(|e| e.to_string())?;
            if a.words.first().is_some_and(|w| w == "forget") {
                if setup::yes("Delete the notes, map and saved conversations for this project?", false) {
                    let folder = b.dir().to_path_buf();
                    Brain::forget(&root, &home.0);
                    if folder.exists() {
                        std::fs::remove_dir_all(&folder).map_err(|e| e.to_string())?;
                    }
                    println!("Forgotten.");
                }
                return ok();
            }
            let r = b.refresh().map_err(|e| e.to_string())?;
            println!("{} {}\n", b.dir().display(), dim(&format!("{} files", r.files)));
            println!("{}", clean(&b.brief(7000)));
            ok()
        }
        "check" => {
            let root = config::project_root(&dir)?;
            let b = Brain::open(&root, &home.0).map_err(|e| e.to_string())?;
            let path = b.dir().join("check");
            if a.words.is_empty() {
                println!(
                    "{}",
                    touchdown_core::agent::check_of(&b, &root)
                        .unwrap_or("No check command found. Set one: touchdown check \"npm test\"".into())
                );
            } else {
                std::fs::write(&path, a.words.join(" ")).map_err(|e| e.to_string())?;
                println!("After every change, Touchdown will run: {}", a.words.join(" "));
            }
            ok()
        }
        "stats" => {
            let b = Brain::open(&config::project_root(&dir)?, &home.0).map_err(|e| e.to_string())?;
            let all = touchdown_core::log::read(b.dir());
            if all.is_empty() {
                println!("Nothing yet. After your next request, this shows where its time and money went.");
            } else {
                print!("{}", touchdown_core::log::table(&all));
                println!("{}", dim("Kept only on this computer, in .brain/turns.jsonl."));
            }
            ok()
        }
        "config" => {
            println!("{}\n", dim(&home.path("config.toml").display().to_string()));
            print!("{}", toml::to_string_pretty(&config).map_err(|e| e.to_string())?);
            ok()
        }
        "doctor" => setup::doctor(&router, &dir),
        "bench" if a.words.first().is_some_and(|w| w == "reviewer") => {
            let file = a.words.get(1).map_or("bench/reviewer.json", String::as_str);
            let runs = a.get("runs").and_then(|r| r.parse().ok()).unwrap_or(1);
            print!("{}", clean(&touchdown_core::bench::reviewer(&router, Path::new(file), runs)?));
            ok()
        }
        "bench" => run_bench(&home, &config, &a),
        _ => unreachable!(),
    }
}

/// `last` or an id.
fn conversation(brain: &Brain, which: &str) -> Result<String, String> {
    match which {
        "last" => {
            let all = Session::list(brain.dir());
            Ok(all.first().ok_or("There are no earlier conversations here.")?.id.clone())
        }
        id => Ok(id.into()),
    }
}

const NO_PROVIDER: &str = "No model provider yet. Run `touchdown login`, or set TENSORFACTORY_API_KEY.";

fn has_provider(router: &Router) -> bool {
    let model = router.config.read().unwrap().model.clone();
    let own = model.contains(':') && !model.split(':').next().unwrap().contains('/');
    own || router.tensorfactory().key.is_some()
}

/// The first run: choose a provider and paste a key instead of failing.
fn signed_in(router: &Router) -> Result<(), String> {
    if has_provider(router) {
        return Ok(());
    }
    if !std::io::stdin().is_terminal() {
        return Err(NO_PROVIDER.into());
    }
    println!();
    let _ = setup::login(router.home(), &Args::default())?;
    let saved = Config::load(router.home())?;
    let mut now = router.config.write().unwrap();
    now.providers = saved.providers;
    if saved.model.contains(':') {
        now.model = saved.model;
    }
    Ok(())
}

fn app(router: Arc<Router>, o: Options, first: Option<String>) -> Res {
    if !std::io::stdin().is_terminal() || !std::io::stdout().is_terminal() {
        return Err("The app needs a terminal. For scripts, use: touchdown run \"task\"".into());
    }
    config::project_root(&o.dir)?;
    signed_in(&router)?;
    touchdown_tui::run(router, o, first)?;
    ok()
}

fn stop_on_ctrl_c(cancel: &Cancel) {
    // The first Ctrl+C stops cleanly; a second one ends the program.
    static STOP: std::sync::OnceLock<Cancel> = std::sync::OnceLock::new();
    let _ = STOP.set(cancel.clone());
    extern "C" fn on(_: i32) {
        if let Some(c) = STOP.get() {
            if c.is_stopped() {
                unsafe { libc::_exit(130) }
            }
            c.stop();
        }
    }
    unsafe {
        libc::signal(libc::SIGINT, on as *const () as usize);
    }
}

fn run(router: Arc<Router>, o: Options, a: &Args) -> Res {
    let since = std::time::Instant::now();
    match work(router, o, a, since) {
        // Whoever reads JSON gets the reason as JSON too.
        Err(e) if a.has("json") => {
            json::result(&Err(e), "", &Default::default(), 0, since, &[]);
            Ok(ExitCode::FAILURE)
        }
        r => r,
    }
}

fn work(router: Arc<Router>, mut o: Options, a: &Args, since: std::time::Instant) -> Res {
    let mut goal = a.words.join(" ");
    if goal.is_empty() || goal == "-" {
        if std::io::stdin().is_terminal() {
            return Err("What should it do? For example: touchdown run \"fix the failing test\"".into());
        }
        goal.clear();
        std::io::stdin().read_to_string(&mut goal).map_err(|e| e.to_string())?;
    }
    let as_json = a.has("json");
    if as_json && !has_provider(&router) {
        return Err(NO_PROVIDER.into());
    }
    signed_in(&router)?;
    if let Some(which) = a.get("session") {
        let root = config::project_root(&o.dir)?;
        let brain = Brain::open(&root, &router.home().0).map_err(|e| e.to_string())?;
        o.resume = Some(conversation(&brain, which)?);
    }
    let lines = Arc::new(json::Json::default());
    let ui: Arc<dyn Ui> = if as_json { lines.clone() } else { Arc::new(Plain::new(a.has("quiet"))) };
    let cancel = Cancel::default();
    stop_on_ctrl_c(&cancel);
    let mut agent = Agent::new(router, ui, cancel, o)?;
    if as_json {
        json::start(&agent.status(), agent.root());
    }
    let r = agent.turn(goal.trim());
    let s = agent.status();
    if as_json {
        json::result(&r, &lines.answer(), &s, agent.steps, since, &agent.changed);
        if r.is_err() {
            return Ok(ExitCode::FAILURE);
        }
    } else if !a.has("quiet") {
        let word = match &r {
            Ok(Outcome::Passed) => green("✓ Check passed"),
            Ok(Outcome::Finished) => "Done".into(),
            Ok(Outcome::Builds) => "Done. It builds; there are no tests to say more".into(),
            Ok(Outcome::Failing) => red("The check still fails"),
            Ok(Outcome::Stopped) => "Stopped".into(),
            Err(_) => red("Error"),
        };
        eprintln!(
            "\n{word} {}",
            dim(&format!(
                "· {} · {} steps · {}",
                s.model,
                agent.steps,
                if s.plan { "ChatGPT plan".into() } else { dollars(s.spent) }
            ))
        );
    }
    Ok(match r? {
        Outcome::Passed | Outcome::Finished | Outcome::Builds => ExitCode::SUCCESS,
        Outcome::Failing => ExitCode::from(2),
        Outcome::Stopped => ExitCode::from(130),
    })
}

struct Named(usize, Plain);
impl Ui for Named {
    fn event(&self, e: touchdown_core::Event) {
        use touchdown_core::Event::*;
        match e {
            ToolEnd { id, title, ok, summary, .. } => self.1.event(ToolEnd {
                id,
                title: format!("[{}] {title}", self.0 + 1),
                ok,
                summary,
                diff: vec![],
                output: String::new(),
                change: None,
            }),
            Notice(n) => self.1.event(Notice(format!("[{}] {n}", self.0 + 1))),
            _ => {}
        }
    }
    fn ask(&self, q: &touchdown_core::Question) -> touchdown_core::Answer {
        self.1.ask(q)
    }
}

fn run_parallel(router: Arc<Router>, dir: &Path, goals: &[String]) -> Res {
    if goals.len() < 2 {
        return Err(
            "Give at least two tasks: touchdown parallel \"add tests for login\" \"fix the footer\"".into()
        );
    }
    signed_in(&router)?;
    let cancel = Cancel::default();
    stop_on_ctrl_c(&cancel);
    let ui = |i: usize| -> Arc<dyn Ui> { Arc::new(Named(i, Plain::default())) };
    let r = parallel::run(router.clone(), &ui, &cancel, dir, goals)?;
    println!();
    for (i, p) in r.pieces.iter().enumerate() {
        let (good, text) = touchdown_tui::describe(p);
        println!(
            "{} [{}] {} {}",
            if good { green("✓") } else { red("✗") },
            i + 1,
            clean(&p.goal),
            dim(&clean(&text))
        );
    }
    match (&r.placed, &r.branch) {
        (true, _) => {
            println!("The combined work is in your project as new commits. {}", dim(&dollars(router.spent())))
        }
        (_, Some(b)) => println!("The combined work is on the branch {b}. {}", dim(&dollars(router.spent()))),
        _ => println!("Nothing was merged."),
    }
    if r.placed { ok() } else { Ok(ExitCode::from(2)) }
}

fn models(router: &Router, kind: Option<&str>) -> Res {
    let c = router.refresh().or_else(|_| router.catalog()).map_err(|e| e.message)?;
    let p = router.config.read().unwrap().presets.clone();
    let mut out = String::new();
    for k in Kind::ALL.into_iter().filter(|k| kind.is_none_or(|w| Kind::parse(w) == *k)) {
        out += &format!("{}\n", bold(k.title()));
        for m in c.of(k) {
            let tag = [(&p.fast, "fast"), (&p.balanced, "balanced"), (&p.best, "best")]
                .iter()
                .find(|(id, _)| **id == m.id)
                .map_or("", |x| x.1);
            let note = if !m.available { "coming soon".to_string() } else { m.price_text.clone() };
            let no = if k == Kind::Language && !m.tools { " · chat only, cannot code" } else { "" };
            out += &format!("  {:<46} {} {}\n", clean(&m.id), dim(&format!("{note}{no}")), accent(tag));
        }
        out.push('\n');
    }
    for id in router.connected() {
        out += &format!("{}\n", bold(&id));
        match router.other_catalog(&id) {
            Ok(c) => c.models.iter().for_each(|m| out += &format!("  {id}:{}\n", clean(&m.id))),
            Err(e) => out += &format!("  {}\n", red(&clean(&e))),
        }
    }
    let _ = std::io::stdout().write_all(out.as_bytes());
    ok()
}

fn media(router: &Router, kind: Kind, a: &Args) -> Res {
    let prompt = a.words.join(" ");
    if prompt.is_empty() && a.get("input").is_none() {
        return Err("Say what to make, in quotes.".into());
    }
    signed_in(router)?;
    let read = |f: &str| std::fs::read(f).map_err(|e| format!("{f}: {e}"));
    let input = a.get("input").map(read).transpose()?;
    let lyrics = a.get("lyrics").map(|f| std::fs::read_to_string(f).unwrap_or(f.into()));
    let m = router.media_model(kind, a.get("model"), input.is_some())?;
    let r = MediaRequest {
        prompt,
        size: a.get("size").map(String::from),
        lyrics,
        input,
        voice: a.get("voice").map(String::from),
        seconds: a
            .get("seconds")
            .map(|s| s.parse().map_err(|_| "--seconds needs a whole number"))
            .transpose()?,
    };
    let price = estimate(&m, &r);
    if price > 0.05
        && !a.has("yes")
        && !setup::yes(&format!("This costs about {}. Continue?", dollars(price)), true)
    {
        return Err("Nothing was made.".into());
    }
    let cancel = Cancel::default();
    stop_on_ctrl_c(&cancel);
    let live = std::io::stderr().is_terminal();
    let what = match kind {
        Kind::Image => "Generating image",
        _ => "Generating video",
    };
    let (shape, label) = frame(&m, &r);
    let moving = (live && matches!(kind, Kind::Image | Kind::Video))
        .then(|| Live::start(what, &r.prompt, shape, &label));
    let made = router.tensorfactory().make(&m, &r, &cancel, &mut |s| {
        if live && moving.is_none() {
            eprint!("\r{}\x1b[K", dim(&format!("{} {s}", m.id)));
        }
    });
    if let Some(l) = moving {
        l.finish(made.as_ref().ok().and_then(|m| Picture::read(&m.bytes)));
    } else if live {
        eprint!("\r\x1b[K");
    }
    let made = made.map_err(|e| e.message)?;
    let base = a.get("out").map(PathBuf::from).unwrap_or_else(|| {
        let words: String = r
            .prompt
            .chars()
            .map(|c| if c.is_alphanumeric() { c.to_ascii_lowercase() } else { '-' })
            .take(40)
            .collect();
        let name = words.split('-').filter(|w| !w.is_empty()).collect::<Vec<_>>().join("-");
        PathBuf::from(if name.is_empty() { "media".into() } else { name })
    });
    let named = a.get("out").is_some();
    let mut path = base.with_extension(made.extension);
    let mut n = 2;
    // Without -o, never replace something that is already there.
    while !named && path.exists() {
        path = base.with_file_name(format!(
            "{}-{n}.{}",
            base.file_name().unwrap().to_string_lossy(),
            made.extension
        ));
        n += 1;
    }
    std::fs::write(&path, &made.bytes).map_err(|e| format!("{}: {e}", path.display()))?;
    println!("{}", path.display());
    eprintln!("{}", dim(&format!("{} · {}", m.id, dollars(made.cost))));
    ok()
}

fn add_skills(home: &Home, words: &[String]) -> Res {
    if words.is_empty() {
        return Err("Which skill? For example: touchdown skills add https://github.com/owner/repo".into());
    }
    let found = fetch::fetch(home, &words.join(" "), &[], &Cancel::default())?;
    println!("From {}\n", clean(&found.from));
    for k in &found.skills {
        println!("  {} {}\n    {}", accent(&clean(&k.name)), dim(&fetch::contents(k)), clean(&k.description));
    }
    println!("\nA skill tells the agent how to work, so add only what you trust.");
    let n = found.skills.len();
    if !found.exact {
        println!("{}", dim("For only some of them, put their names after the link."));
    }
    let ask = if n == 1 { "Add it?".to_string() } else { format!("Add all {n}?") };
    if !words.iter().any(|w| w == "-y" || w == "--yes") && !setup::yes(&ask, false) {
        return Err("Nothing was added.".into());
    }
    for k in &found.skills {
        println!("Added {}.", clean(&fetch::install(home, k)?.name));
    }
    ok()
}

fn print_skills(v: &[skills::Skill], none: &str) {
    if v.is_empty() {
        println!("  {}", dim(none));
    }
    v.iter().for_each(|s| println!("  {} {}", accent(&clean(&s.name)), dim(&clean(&s.description))));
}

fn plugin(home: &Home, words: &[String]) -> Res {
    let arg = |what: &str| words.get(1).cloned().ok_or(format!("Which {what}?"));
    match words.first().map_or("list", String::as_str) {
        "list" => {
            let all = plugins::installed(home);
            if all.is_empty() {
                println!("No plugins. Add one: touchdown plugin add github:owner/name");
            }
            for p in all {
                let state = if p.accepted { green("on") } else { red("changed, off") };
                println!(
                    "{} {} {state}\n  {}\n  {}",
                    bold(&p.name),
                    p.version,
                    clean(&p.description),
                    dim(&format!("may: {}", p.permissions.list().join(", ")))
                );
            }
        }
        "add" => {
            let p = plugins::add(home, &arg("plugin")?, |p| {
                println!("{} {}\n{}\n", bold(&p.name), clean(&p.version), clean(&p.description));
                println!(
                    "It adds: {}",
                    p.tools
                        .iter()
                        .map(|t| t.name.clone())
                        .chain(
                            skills::find(&p.folder.join("skills"))
                                .into_iter()
                                .map(|s| format!("skill {}", clean(&s.name)))
                        )
                        .collect::<Vec<_>>()
                        .join(", ")
                );
                println!("It may:  {}", p.permissions.list().join(", "));
                setup::yes("Install?", false)
            })?;
            println!("Installed {}.", p.name);
        }
        "accept" => {
            let name = arg("plugin")?;
            let p = plugins::installed(home)
                .into_iter()
                .find(|p| p.name == name)
                .ok_or(format!("There is no plugin `{name}`."))?;
            println!("{} may: {}", p.name, p.permissions.list().join(", "));
            if setup::yes("Its files changed. Accept this version?", false) {
                plugins::accept(home, &name)?;
                println!("Accepted.");
            }
        }
        "remove" => {
            plugins::remove(home, &arg("plugin")?)?;
            println!("Removed.");
        }
        w => return Err(format!("`{w}` is not a plugin command: list, add, accept or remove.")),
    }
    ok()
}

fn run_bench(home: &Home, config: &Config, a: &Args) -> Res {
    let dir = a.words.first().ok_or("Which folder of tasks? For example: touchdown bench bench/tasks")?;
    let tasks = bench::tasks(Path::new(dir))?;
    let mut runners = vec![];
    for m in a.get("model").unwrap_or("auto").split(',') {
        runners.push(Runner::Own { model: m.into(), brief: true });
        if a.has("compare-brain") {
            runners.push(Runner::Own { model: m.into(), brief: false });
        }
    }
    // name=command with {goal}, for example: --agent 'other=other-agent -p {goal}'
    if a.has("only-agent") {
        runners.clear();
    }
    if let Some((name, command)) = a.get("agent").and_then(|x| x.split_once('=')) {
        runners.push(Runner::Other { name: name.into(), command: command.into() });
    }
    let runs: usize = a.get("runs").unwrap_or("1").parse().map_err(|_| "--runs needs a number")?;
    let limit = config.spend_limit_usd;
    let cancel = Cancel::default();
    stop_on_ctrl_c(&cancel);
    let jobs: usize = a.get("jobs").unwrap_or("4").parse().map_err(|_| "--jobs needs a number")?;
    let log = a.get("out").map(std::fs::File::create).transpose().map_err(|e| e.to_string())?;
    let work: Vec<_> =
        (0..runs).flat_map(|_| tasks.iter().flat_map(|t| runners.iter().map(move |r| (t, r)))).collect();
    let next = std::sync::atomic::AtomicUsize::new(0);
    let state = std::sync::Mutex::new((Vec::new(), 0.0, log, None));
    std::thread::scope(|s| {
        for _ in 0..jobs.clamp(1, 16) {
            s.spawn(|| {
                loop {
                    let Some((t, r)) = work.get(next.fetch_add(1, std::sync::atomic::Ordering::Relaxed))
                    else {
                        return;
                    };
                    if cancel.is_stopped() || state.lock().unwrap().1 >= limit {
                        return;
                    }
                    let result = bench::run_one(home, config, t, r, &cancel);
                    let mut st = state.lock().unwrap();
                    match result {
                        Ok(s) => {
                            st.1 += s.cost.unwrap_or(0.0);
                            eprintln!(
                                "{} {:<28} {:<44} {:>6.1}s {}",
                                if s.solved { green("✓") } else { red("✗") },
                                s.task,
                                s.runner,
                                s.seconds,
                                dim(&s.note)
                            );
                            if let Some(f) = &mut st.2 {
                                let _ = writeln!(f, "{}", serde_json::to_string(&s).unwrap());
                            }
                            st.0.push(s);
                        }
                        Err(e) => {
                            st.3 = Some(e);
                            cancel.stop();
                        }
                    }
                }
            });
        }
    });
    let (scores, total, _, failed) = state.into_inner().unwrap();
    if let Some(e) = failed {
        return Err(e);
    }
    if scores.len() < work.len() {
        eprintln!("Stopped early after {} of {} runs, at {}.", scores.len(), work.len(), dollars(total));
    }
    println!("\n{}", bench::table(&scores));
    ok()
}
