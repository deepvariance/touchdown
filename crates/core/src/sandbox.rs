//! Runs commands with the system's own sandbox: `sandbox-exec` on macOS, `bwrap` on Linux.

use crate::config::user_home;
use std::path::{Path, PathBuf};
use std::process::Command;
use std::sync::OnceLock;

/// What a sandboxed program may do.
#[derive(Clone, Debug, Default)]
pub struct Limits {
    pub write: Vec<PathBuf>,
    /// Inside a writable folder, but still not writable.
    pub protect: Vec<PathBuf>,
    /// Never readable, on top of the usual private folders.
    pub hide: Vec<PathBuf>,
    /// If set, nothing in the home folder can be read except these and common toolchains.
    pub read_only_these: Option<Vec<PathBuf>>,
    pub network: bool,
}

const SECRET_FOLDERS: &[&str] = &[
    ".ssh",
    ".aws",
    ".gnupg",
    ".kube",
    ".azure",
    ".config/gcloud",
    ".config/gh",
    ".config/touchdown",
    ".config/tensorfactory",
    ".docker",
    ".netrc",
    ".password-store",
    "Library/Keychains",
    "Library/Cookies",
    "Library/Application Support/Google",
    "Library/Application Support/Firefox",
    "Library/Application Support/BraveSoftware",
    ".mozilla",
    ".config/google-chrome",
];
const CACHES: &[&str] = &[
    ".cargo/registry",
    ".cargo/git",
    ".npm",
    ".cache",
    ".pnpm-store",
    ".bun/install",
    ".gradle",
    ".m2",
    "go/pkg",
    "Library/Caches",
    "Library/pnpm",
    ".local/share/pnpm",
    ".yarn",
];
const TOOLCHAINS: &[&str] = &[
    ".cargo",
    ".rustup",
    ".nvm",
    ".pyenv",
    ".bun",
    ".deno",
    ".volta",
    ".asdf",
    ".local/share/mise",
    ".local/bin",
    ".local/share/uv",
    ".rbenv",
    ".fnm",
    "Library/Python",
];

pub fn available() -> bool {
    static OK: OnceLock<bool> = OnceLock::new();
    *OK.get_or_init(|| {
        // Trying it is the only honest test: it can be installed but blocked, for example inside another sandbox.
        wrap(&["true".into()], &Limits::default())
            .is_some_and(|mut c| c.output().is_ok_and(|o| o.status.success()))
    })
}

impl Limits {
    /// For the agent's own shell commands.
    pub fn project(root: &Path, network: bool) -> Limits {
        let home = user_home();
        let mut write = vec![root.to_path_buf(), PathBuf::from("/private/tmp"), PathBuf::from("/tmp")];
        write.push(std::env::temp_dir());
        write.extend(CACHES.iter().map(|c| home.join(c)));
        let mut protect: Vec<PathBuf> = [".git/hooks", ".git/config", ".brain", ".mcp.json", ".touchdown"]
            .iter()
            .map(|p| root.join(p))
            .collect();
        // In a linked git worktree the real git folder lives elsewhere.
        let link = std::fs::read_to_string(root.join(".git")).unwrap_or_default();
        let real = link.strip_prefix("gitdir:").map(|p| root.join(p.trim()));
        if let Some(git) =
            real.iter().flat_map(|p| p.ancestors()).find(|a| a.file_name().is_some_and(|n| n == ".git"))
        {
            write.push(git.to_path_buf());
            protect.extend([git.join("hooks"), git.join("config")]);
        }
        Limits { write, protect, hide: vec![root.join(".brain/sessions")], read_only_these: None, network }
    }
}

fn real(p: &Path) -> PathBuf {
    p.canonicalize().unwrap_or_else(|_| p.to_path_buf())
}

/// A command that runs `argv` inside the limits, or `None` if this system has no sandbox.
pub fn wrap(argv: &[String], limits: &Limits) -> Option<Command> {
    if cfg!(target_os = "macos") {
        let mut c = Command::new("/usr/bin/sandbox-exec");
        c.arg("-p").arg(mac_profile(limits)).args(argv);
        Some(c)
    } else if cfg!(target_os = "linux") {
        let bwrap = ["/usr/bin/bwrap", "/bin/bwrap", "/usr/local/bin/bwrap"]
            .iter()
            .find(|p| Path::new(p).exists())?;
        let mut c = Command::new(bwrap);
        c.args(linux_args(limits)).args(argv);
        Some(c)
    } else {
        None
    }
}

fn mac_profile(l: &Limits) -> String {
    let home = real(&user_home());
    let q =
        |p: &Path| format!("\"{}\"", real(p).to_string_lossy().replace('\\', "\\\\").replace('"', "\\\""));
    let sub = |p: &Path| format!("(subpath {})", q(p));
    let subs = |v: &[PathBuf]| v.iter().map(|p| sub(p)).collect::<Vec<_>>().join(" ");
    let mut s = String::from("(version 1)\n(allow default)\n(deny file-write*)\n");
    s += "(allow file-write* (literal \"/dev/null\") (literal \"/dev/tty\") (literal \"/dev/ptmx\") \
          (literal \"/dev/dtracehelper\") (regex #\"^/dev/(ttys|fd/|std)\"))\n";
    if !l.write.is_empty() {
        s += &format!("(allow file-write* {})\n", subs(&l.write));
    }
    if !l.protect.is_empty() {
        s += &format!("(deny file-write* {})\n", subs(&l.protect));
    }
    if let Some(only) = &l.read_only_these {
        let mut ok = only.clone();
        ok.extend(TOOLCHAINS.iter().map(|t| home.join(t)));
        s += &format!("(deny file-read-data {})\n(allow file-read-data {})\n", sub(&home), subs(&ok));
    }
    let secret: Vec<_> = SECRET_FOLDERS.iter().map(|f| home.join(f)).chain(l.hide.iter().cloned()).collect();
    s += &format!("(deny file-read-data file-write* {})\n", subs(&secret));
    s += "(deny file-read-data file-write* (regex #\"/\\.env(\\.[^/]*)?$\"))\n\
          (allow file-read-data (regex #\"/\\.env\\.(example|sample|template|dist)$\"))\n";
    if !l.write.is_empty() {
        s += &format!(
            "(allow file-write* (require-all (regex #\"/\\.env\\.(example|sample|template|dist)$\") (require-any {})))\n",
            subs(&l.write)
        );
    }
    // Ways to ask another, unsandboxed program to do the work.
    s += "(deny appleevent-send)\n(deny process-exec (literal \"/usr/bin/open\") (literal \"/usr/bin/osascript\") \
          (literal \"/usr/bin/security\") (literal \"/bin/launchctl\") (literal \"/usr/bin/crontab\") \
          (literal \"/usr/bin/at\") (literal \"/usr/bin/sudo\"))\n";
    if !l.network {
        s += "(deny network*)\n(allow network-bind network-inbound (local ip \"localhost:*\"))\n\
              (allow network-outbound (remote ip \"localhost:*\"))\n";
        if !l.write.is_empty() {
            s += &format!("(allow network* {})\n", subs(&l.write));
        }
    }
    s
}

fn linux_args(l: &Limits) -> Vec<String> {
    let home = user_home();
    let s = |p: &Path| p.to_string_lossy().into_owned();
    let mut a: Vec<String> =
        ["--die-with-parent", "--unshare-pid", "--ro-bind", "/", "/", "--dev", "/dev", "--proc", "/proc"]
            .iter()
            .map(|x| x.to_string())
            .collect();
    let hide = |a: &mut Vec<String>, p: &Path| {
        if p.is_dir() {
            a.extend(["--tmpfs".into(), s(p)]);
        } else if p.exists() {
            a.extend(["--ro-bind".into(), "/dev/null".into(), s(p)]);
        }
    };
    if let Some(only) = &l.read_only_these {
        hide(&mut a, &home);
        for p in only.iter().cloned().chain(TOOLCHAINS.iter().map(|t| home.join(t))).filter(|p| p.exists()) {
            a.extend(["--ro-bind".into(), s(&p), s(&p)]);
        }
    }
    for p in l.write.iter().filter(|p| p.exists()) {
        a.extend(["--bind".into(), s(p), s(p)]);
    }
    for p in l.protect.iter().filter(|p| p.exists()) {
        a.extend(["--ro-bind".into(), s(p), s(p)]);
    }
    for p in SECRET_FOLDERS.iter().map(|f| home.join(f)).chain(l.hide.iter().cloned()) {
        hide(&mut a, &p);
    }
    for root in &l.write {
        for e in std::fs::read_dir(root).into_iter().flatten().flatten() {
            let name = e.file_name().to_string_lossy().into_owned();
            if name.starts_with(".env") && !crate::redact::is_example(&name) {
                hide(&mut a, &e.path());
            }
        }
    }
    if !l.network {
        a.push("--unshare-net".into());
    }
    a.push("--".into());
    a
}
