//! Settings, keys and where they live.

use crate::Result;
use crate::rules::Rules;
use serde::{Deserialize, Serialize};
use std::collections::BTreeMap;
use std::fs;
use std::io::Write;
use std::path::{Path, PathBuf};
use touchdown_models::{Effort, Kind, Secret};

/// The user's settings folder.
#[derive(Clone, Debug)]
pub struct Home(pub PathBuf);

pub fn user_home() -> PathBuf {
    std::env::var_os("HOME").map_or_else(|| PathBuf::from("/"), PathBuf::from)
}

impl Home {
    pub fn default_path() -> Home {
        let dir = std::env::var_os("TOUCHDOWN_HOME").map(PathBuf::from);
        Home(dir.unwrap_or_else(|| user_home().join(".config/touchdown")))
    }

    pub fn path(&self, name: &str) -> PathBuf {
        self.0.join(name)
    }

    pub fn create(&self) -> Result<()> {
        fs::create_dir_all(&self.0).map_err(|e| format!("could not create {}: {e}", self.0.display()))?;
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            let _ = fs::set_permissions(&self.0, fs::Permissions::from_mode(0o700));
        }
        Ok(())
    }

    /// Writes a file only the user can read, all at once.
    pub fn write_private(&self, name: &str, text: &str) -> Result<()> {
        self.create()?;
        let tmp = self.path(&format!("{name}.{}.tmp", std::process::id()));
        let run = || -> std::io::Result<()> {
            let _ = fs::remove_file(&tmp);
            let mut o = fs::OpenOptions::new();
            o.write(true).create_new(true);
            #[cfg(unix)]
            std::os::unix::fs::OpenOptionsExt::mode(&mut o, 0o600);
            o.open(&tmp)?.write_all(text.as_bytes())?;
            fs::rename(&tmp, self.path(name))
        };
        run().map_err(|e| format!("could not save {name}: {e}"))
    }

    /// Held while something is renewed; other Touchdown windows wait here.
    pub(crate) fn lock(&self, name: &str) -> Result<fs::File> {
        self.create()?;
        let f = fs::File::create(self.path(name)).map_err(|e| format!("could not open {name}: {e}"))?;
        #[cfg(unix)]
        {
            use std::os::fd::AsRawFd;
            // Ends by itself when the file closes, also after a crash.
            while unsafe { libc::flock(f.as_raw_fd(), libc::LOCK_EX) } != 0 {
                let e = std::io::Error::last_os_error();
                if e.kind() != std::io::ErrorKind::Interrupted {
                    return Err(format!("could not lock {name}: {e}"));
                }
            }
        }
        Ok(f)
    }

    fn keys(&self) -> BTreeMap<String, String> {
        fs::read_to_string(self.path("keys.toml"))
            .ok()
            .and_then(|t| toml::from_str(&t).ok())
            .unwrap_or_default()
    }

    /// Environment first, then our own file, then the TensorFactory CLI's saved key.
    pub fn key(&self, provider: &str, env: Option<&str>) -> Option<Secret> {
        let var = env
            .map_or_else(|| format!("{}_API_KEY", provider.to_uppercase().replace('-', "_")), String::from);
        let found = std::env::var(var).ok().or_else(|| self.keys().remove(provider)).or_else(|| {
            let shared = user_home().join(".config/tensorfactory/api_key");
            (provider == "tensorfactory").then(|| fs::read_to_string(shared).ok()).flatten()
        });
        found.filter(|k| !k.trim().is_empty()).map(Secret::new)
    }

    pub fn save_key(&self, provider: &str, key: Option<&Secret>) -> Result<()> {
        let mut keys = self.keys();
        match key {
            Some(k) => keys.insert(provider.into(), k.expose().into()),
            None => keys.remove(provider),
        };
        self.write_private("keys.toml", &toml::to_string(&keys).map_err(|e| e.to_string())?)
    }
}

/// How much the agent may do without asking.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Mode {
    /// Works alone; a second model checks risky steps.
    #[default]
    Auto,
    /// Asks before every edit and command that changes something.
    Ask,
    /// Reads and plans, changes nothing.
    Plan,
}

impl Mode {
    pub fn next(self) -> Mode {
        match self {
            Mode::Auto => Mode::Ask,
            Mode::Ask => Mode::Plan,
            Mode::Plan => Mode::Auto,
        }
    }
    pub fn name(self) -> &'static str {
        match self {
            Mode::Auto => "auto",
            Mode::Ask => "ask",
            Mode::Plan => "plan",
        }
    }
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(default, deny_unknown_fields)]
pub struct Presets {
    pub fast: String,
    pub balanced: String,
    pub best: String,
    /// Checks risky commands.
    pub judge: String,
    pub image: String,
    pub image_edit: String,
    pub video: String,
    pub video_from_image: String,
    pub speech: String,
    pub music: String,
    pub transcribe: String,
}

impl Presets {
    /// Where a media model is kept, and what it is used for. None for models Touchdown has no use for.
    pub fn slot(&mut self, kind: Kind, id: &str) -> Option<(&mut String, &'static str)> {
        Some(match (kind, id.rsplit('/').next()?) {
            (Kind::Image, "text-to-image") => (&mut self.image, "make images"),
            (Kind::Image, "edit") => (&mut self.image_edit, "edit images"),
            (Kind::Video, "text-to-video") => (&mut self.video, "make videos"),
            (Kind::Video, "image-to-video") => (&mut self.video_from_image, "turn images into video"),
            (Kind::Tts, _) => (&mut self.speech, "speak text"),
            (Kind::Music, _) => (&mut self.music, "make music"),
            (Kind::Speech, _) => (&mut self.transcribe, "write down speech"),
            _ => return None,
        })
    }
}

impl Default for Presets {
    fn default() -> Self {
        Presets {
            fast: "qwen/qwen4-35b-a3b".into(),
            balanced: "deepseek/deepseek-v4.1-flash-1214".into(),
            best: "z-ai/glm-5.3".into(),
            judge: "qwen/qwen3.8-27b".into(),
            image: "qwen-image/text-to-image".into(),
            image_edit: "qwen-image/edit".into(),
            video: "wan2.2/text-to-video".into(),
            video_from_image: "wan2.2/image-to-video".into(),
            speech: "hexgrad/kokoro-82m".into(),
            music: "ace-step-1.5/text-to-music".into(),
            transcribe: "openai/whisper-large-v3-turbo".into(),
        }
    }
}

#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(default, deny_unknown_fields)]
pub struct ProviderConfig {
    pub base_url: String,
    /// `openai` (default) or `anthropic`.
    #[serde(skip_serializing_if = "String::is_empty")]
    pub format: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub key_env: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub context: Option<u64>,
    /// Dollars per million tokens, if you want costs counted.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub input_price: Option<f64>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub output_price: Option<f64>,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(default, deny_unknown_fields)]
pub struct Config {
    /// `auto`, `fast`, `balanced`, `best`, or a model id. Other providers: `openai:<model>`.
    pub model: String,
    pub mode: Mode,
    /// A session stops and asks at this many dollars.
    pub spend_limit_usd: f64,
    /// How many times a failing check is sent back to the model.
    pub max_fix_rounds: u32,
    /// The check is stopped after this many minutes.
    pub check_minutes: f64,
    /// How long models think.
    #[serde(skip_serializing_if = "Think::is_auto")]
    pub effort: Think,
    /// A quick command after every edit, such as `cargo check -q --message-format short`, or `auto`.
    /// The agent then sees new problems at once. Empty: off.
    #[serde(skip_serializing_if = "String::is_empty")]
    pub edit_check: String,
    /// When the check passes, a fresh conversation writes tests for the request and runs them.
    #[serde(skip_serializing_if = "std::ops::Not::not")]
    pub second_look: bool,
    pub presets: Presets,
    pub providers: BTreeMap<String, ProviderConfig>,
    #[serde(skip_serializing_if = "Rules::is_empty")]
    pub rules: Rules,
    #[serde(skip_serializing_if = "Web::is_empty")]
    pub web: Web,
    /// `dark` or `light`. Left out: the terminal is asked.
    #[serde(skip_serializing_if = "String::is_empty")]
    pub theme: String,
    /// The panel beside the conversation, in windows that are wide enough.
    #[serde(skip_serializing_if = "Clone::clone")]
    pub panel: bool,
}

/// How long a model thinks before it answers. More is slower and costs more.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Think {
    /// As the model does by itself, and longer once the check has failed or the work goes in circles.
    #[default]
    Auto,
    Low,
    Medium,
    High,
}

impl Think {
    fn is_auto(&self) -> bool {
        *self == Think::Auto
    }

    pub fn parse(s: &str) -> Option<Think> {
        [("auto", Think::Auto), ("low", Think::Low), ("medium", Think::Medium), ("high", Think::High)]
            .into_iter()
            .find(|x| x.0 == s)
            .map(|x| x.1)
    }

    /// What to ask for. `failed`: the check failed in this turn, or the work went in circles.
    pub fn effort(self, failed: bool) -> Option<Effort> {
        match self {
            Think::Auto => failed.then_some(Effort::High),
            Think::Low => Some(Effort::Low),
            Think::Medium => Some(Effort::Medium),
            Think::High => Some(Effort::High),
        }
    }
}

/// Where web searches go.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(default, deny_unknown_fields)]
pub struct Web {
    /// `brave`, `tavily`, `exa`, `searxng`, or `off`. Left out: the first one that has a key.
    #[serde(skip_serializing_if = "String::is_empty")]
    pub search: String,
    /// The address of your own SearXNG server.
    #[serde(skip_serializing_if = "String::is_empty")]
    pub url: String,
}

impl Web {
    fn is_empty(&self) -> bool {
        *self == Web::default()
    }
}

impl Default for Config {
    fn default() -> Self {
        Config {
            model: "auto".into(),
            mode: Mode::Auto,
            spend_limit_usd: 5.0,
            max_fix_rounds: 8,
            check_minutes: 15.0,
            effort: Think::Auto,
            edit_check: String::new(),
            second_look: false,
            presets: Presets::default(),
            providers: BTreeMap::new(),
            rules: Rules::default(),
            web: Web::default(),
            theme: String::new(),
            panel: true,
        }
    }
}

impl Config {
    pub fn load(home: &Home) -> Result<Config> {
        match fs::read_to_string(home.path("config.toml")) {
            Ok(t) => toml::from_str(&t)
                .map_err(|e| format!("{} has a mistake: {e}", home.path("config.toml").display())),
            Err(_) => Ok(Config::default()),
        }
    }

    pub fn save(&self, home: &Home) -> Result<()> {
        home.write_private("config.toml", &toml::to_string_pretty(self).map_err(|e| e.to_string())?)
    }
}

/// The folder the agent works in: the git project around `dir`, or `dir` itself.
pub fn project_root(dir: &Path) -> Result<PathBuf> {
    let dir = dir.canonicalize().map_err(|e| format!("{}: {e}", dir.display()))?;
    let home = user_home();
    let home = home.canonicalize().unwrap_or(home);
    let root = dir.ancestors().take_while(|a| *a != home).find(|a| a.join(".git").exists()).unwrap_or(&dir);
    if root == home || root.parent().is_none() {
        return Err(
            "Start Touchdown inside a project folder, not your home folder. For example: cd my-app".into()
        );
    }
    Ok(root.to_path_buf())
}
