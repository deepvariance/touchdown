//! Plugins: a folder with `plugin.toml`, any program that reads JSON and prints text, and optional
//! skills. Each runs in a sandbox with only the permissions the user accepted.

use crate::config::Home;
use crate::sandbox::{self, Limits};
use crate::trust::{Trust, fingerprint};
use crate::{Result, shell};
use serde::Deserialize;
use serde_json::{Value, json};
use std::fs;
use std::path::{Path, PathBuf};
use std::time::Duration;
use touchdown_models::{Cancel, ToolSpec};

#[derive(Clone, Debug, Default, PartialEq, Deserialize)]
#[serde(default, deny_unknown_fields)]
pub struct Permissions {
    pub read_project: bool,
    pub write_project: bool,
    pub network: bool,
}

impl Permissions {
    pub fn list(&self) -> Vec<&'static str> {
        let mut v = vec![];
        if self.read_project || self.write_project {
            v.push("read this project's files");
        }
        if self.write_project {
            v.push("change this project's files");
        }
        if self.network {
            v.push("use the internet");
        }
        if v.is_empty() {
            v.push("nothing beyond its own folder");
        }
        v
    }
}

#[derive(Clone, Debug, Deserialize)]
#[serde(deny_unknown_fields)]
struct ToolConf {
    name: String,
    description: String,
    #[serde(default)]
    parameters: Option<toml::Value>,
    #[serde(default)]
    required: Vec<String>,
}

#[derive(Clone, Debug, Deserialize)]
#[serde(deny_unknown_fields)]
struct Manifest {
    name: String,
    #[serde(default)]
    version: String,
    #[serde(default)]
    description: String,
    #[serde(default)]
    command: Vec<String>,
    #[serde(default)]
    permissions: Permissions,
    #[serde(default)]
    tools: Vec<ToolConf>,
}

#[derive(Clone, Debug)]
pub struct Plugin {
    pub name: String,
    pub version: String,
    pub description: String,
    pub permissions: Permissions,
    pub folder: PathBuf,
    pub tools: Vec<ToolSpec>,
    command: Vec<String>,
    /// False until the user accepts exactly this version.
    pub accepted: bool,
}

fn safe_name(n: &str) -> bool {
    !n.is_empty() && n.len() <= 40 && n.chars().all(|c| c.is_ascii_alphanumeric() || c == '-' || c == '_')
}

impl Plugin {
    pub fn read(folder: &Path) -> Result<Plugin> {
        let path = folder.join("plugin.toml");
        let text =
            fs::read_to_string(&path).map_err(|_| format!("{} has no plugin.toml", folder.display()))?;
        let m: Manifest = toml::from_str(&text).map_err(|e| format!("plugin.toml has a mistake: {e}"))?;
        if !safe_name(&m.name) || m.tools.iter().any(|t| !safe_name(&t.name)) {
            return Err("plugin and tool names may use letters, digits, `-` and `_`".into());
        }
        if !m.tools.is_empty() && m.command.is_empty() {
            return Err("plugin.toml has tools but no `command`".into());
        }
        let tools = m
            .tools
            .into_iter()
            .map(|t| {
                let props = t.parameters.map_or(json!({}), |p| serde_json::to_value(p).unwrap_or_default());
                ToolSpec {
                    name: t.name,
                    description: t.description,
                    schema: json!({"type": "object", "properties": props, "required": t.required}),
                }
            })
            .collect();
        Ok(Plugin {
            name: m.name,
            version: m.version,
            description: m.description,
            permissions: m.permissions,
            folder: folder.into(),
            tools,
            command: m.command,
            accepted: false,
        })
    }

    pub fn call(&self, tool: &str, args: Value, root: &Path, cancel: &Cancel) -> Result<String> {
        if !self.accepted {
            return Err(format!(
                "plugin `{0}` changed since you accepted it. Run `touchdown plugin accept {0}`.",
                self.name
            ));
        }
        let p = &self.permissions;
        let mut read = vec![self.folder.clone()];
        let mut write = vec![];
        if p.read_project || p.write_project {
            read.push(root.into());
        }
        if p.write_project {
            write.push(root.to_path_buf());
        }
        let protect = [".git", ".brain", ".mcp.json", ".touchdown"].iter().map(|f| root.join(f)).collect();
        let limits = Limits { write, protect, hide: vec![], read_only_these: Some(read), network: p.network };
        let argv: Vec<String> = self
            .command
            .iter()
            .map(|a| {
                let local = self.folder.join(a);
                if local.is_file() { local.to_string_lossy().into_owned() } else { a.clone() }
            })
            .collect();
        if !sandbox::available() {
            return Err(
                "plugins need a sandbox, and this computer has none. On Linux, install bubblewrap.".into()
            );
        }
        let mut cmd = sandbox::wrap(&argv, &limits).ok_or("no sandbox")?;
        cmd.current_dir(&self.folder).env_clear();
        for k in ["PATH", "HOME", "LANG", "TMPDIR", "USER"] {
            if let Some(v) = std::env::var_os(k) {
                cmd.env(k, v);
            }
        }
        cmd.env("PYTHONDONTWRITEBYTECODE", "1");
        let input = json!({"tool": tool, "arguments": args, "project": root}).to_string();
        let o = shell::run(cmd, Some(input.into_bytes()), Duration::from_secs(120), cancel, &mut |_| {})
            .map_err(|e| format!("{}: {e}", self.name))?;
        let text = serde_json::from_str::<Value>(&o.text)
            .ok()
            .and_then(|v| Some(v["text"].as_str()?.to_string()))
            .unwrap_or(o.text);
        match o.code {
            Some(0) => Ok(text),
            Some(c) => Err(format!("exit code {c}\n{text}")),
            None => Err(format!("stopped\n{text}")),
        }
    }
}

fn folder(home: &Home) -> PathBuf {
    home.path("plugins")
}

fn trust_name(name: &str) -> String {
    format!("plugin:{name}")
}

pub fn installed(home: &Home) -> Vec<Plugin> {
    let mut v: Vec<Plugin> = fs::read_dir(folder(home))
        .into_iter()
        .flatten()
        .flatten()
        .filter(|e| !e.file_name().to_string_lossy().starts_with('.'))
        .filter_map(|e| Plugin::read(&e.path()).ok())
        .collect();
    for p in &mut v {
        p.accepted = Trust(home).has(&trust_name(&p.name), &fingerprint(&[&p.folder]));
    }
    v.sort_by(|a, b| a.name.cmp(&b.name));
    v
}

/// Copies a folder without links, which could lead out of it.
pub(crate) fn copy(from: &Path, to: &Path) -> std::io::Result<()> {
    fs::create_dir_all(to)?;
    for e in fs::read_dir(from)?.flatten() {
        let kind = e.file_type()?;
        if e.file_name() == ".git" || kind.is_symlink() {
            continue;
        }
        if kind.is_dir() {
            copy(&e.path(), &to.join(e.file_name()))?
        } else {
            fs::copy(e.path(), to.join(e.file_name())).map(|_| ())?
        }
    }
    Ok(())
}

/// Fetches a plugin from a folder or a git address. `accept` shows it to the user and returns the answer.
pub fn add(home: &Home, source: &str, accept: impl FnOnce(&Plugin) -> bool) -> Result<Plugin> {
    let base = folder(home);
    home.create()?;
    let new = base.join(format!(".new-{}", std::process::id()));
    let _ = fs::remove_dir_all(&new);
    fs::create_dir_all(&base).map_err(|e| e.to_string())?;
    let done = (|| {
        if Path::new(source).is_dir() {
            copy(Path::new(source), &new).map_err(|e| e.to_string())?;
        } else {
            let url = match source.strip_prefix("github:") {
                Some(r) => format!("https://github.com/{r}"),
                None => source.to_string(),
            };
            if !url.starts_with("https://") {
                return Err("give a folder, an https:// git address, or github:owner/name".to_string());
            }
            let o = std::process::Command::new("git")
                .args(["clone", "-q", "--depth", "1", "--", &url])
                .arg(&new)
                .env("GIT_TERMINAL_PROMPT", "0")
                .output()
                .map_err(|e| format!("git: {e}"))?;
            if !o.status.success() {
                return Err(String::from_utf8_lossy(&o.stderr).trim().to_string());
            }
            let _ = fs::remove_dir_all(new.join(".git"));
        }
        let p = Plugin::read(&new)?;
        if !accept(&p) {
            return Err("not installed".into());
        }
        let to = base.join(&p.name);
        let _ = fs::remove_dir_all(&to);
        fs::rename(&new, &to).map_err(|e| e.to_string())?;
        self::accept(home, &p.name)
    })();
    let _ = fs::remove_dir_all(&new);
    done
}

pub fn accept(home: &Home, name: &str) -> Result<Plugin> {
    let mut p =
        installed(home).into_iter().find(|p| p.name == name).ok_or_else(|| format!("no plugin `{name}`"))?;
    Trust(home).set(&trust_name(name), Some(&fingerprint(&[&p.folder])))?;
    p.accepted = true;
    Ok(p)
}

pub fn remove(home: &Home, name: &str) -> Result<()> {
    if !safe_name(name) || !folder(home).join(name).is_dir() {
        return Err(format!("no plugin `{name}`"));
    }
    Trust(home).set(&trust_name(name), None)?;
    fs::remove_dir_all(folder(home).join(name)).map_err(|e| e.to_string())
}
