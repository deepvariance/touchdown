/// Words and options from the command line.
#[derive(Debug, Default)]
pub struct Args {
    pub words: Vec<String>,
    options: Vec<(String, String)>,
}

const WITH_VALUE: &[&str] = &[
    "model",
    "mode",
    "check",
    "limit",
    "dir",
    "out",
    "size",
    "seconds",
    "lyrics",
    "voice",
    "input",
    "agent",
    "runs",
    "jobs",
    "url",
    "format",
    "from",
    "context",
    "input-price",
    "output-price",
    "session",
];
const FLAGS: &[&str] =
    &["help", "version", "quiet", "yes", "key", "browser", "compare-brain", "only-agent", "json"];

impl Args {
    pub fn parse(raw: Vec<String>) -> Result<Args, String> {
        let mut a = Args::default();
        let mut it = raw.into_iter();
        while let Some(w) = it.next() {
            if w == "--" {
                a.words.extend(it);
                break;
            }
            // The rest belongs to a line copied from a website.
            if a.words == ["skills", "add"] {
                a.words.push(w);
                a.words.extend(it);
                break;
            }
            let long = match w.as_str() {
                "-m" => "model",
                "-C" => "dir",
                "-o" => "out",
                "-q" => "quiet",
                "-y" => "yes",
                "-h" => "help",
                "-V" => "version",
                _ => match w.strip_prefix("--") {
                    Some(l) => l,
                    None if w.starts_with('-') && w.len() == 2 => {
                        return Err(format!("There is no option {w}. See touchdown help."));
                    }
                    None => {
                        a.words.push(w);
                        continue;
                    }
                },
            };
            let (name, value) = match long.split_once('=') {
                Some((n, v)) => (n.to_string(), Some(v.to_string())),
                None => (long.to_string(), None),
            };
            if WITH_VALUE.contains(&name.as_str()) {
                let v = value.or_else(|| it.next()).ok_or(format!("--{name} needs a value"))?;
                a.options.push((name, v));
            } else if FLAGS.contains(&name.as_str()) {
                a.options.push((name, String::new()));
            } else {
                return Err(format!("There is no option --{name}. See touchdown help."));
            }
        }
        Ok(a)
    }

    pub fn get(&self, name: &str) -> Option<&str> {
        self.options.iter().rev().find(|(n, _)| n == name).map(|(_, v)| v.as_str())
    }

    pub fn has(&self, name: &str) -> bool {
        self.get(name).is_some()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn reads_options_anywhere() {
        let s = |v: &[&str]| Args::parse(v.iter().map(|x| x.to_string()).collect());
        let a = s(&["run", "-m", "best", "fix it", "--check=", "-q", "--", "--odd"]).unwrap();
        assert_eq!(a.words, ["run", "fix it", "--odd"]);
        assert_eq!((a.get("model"), a.get("check"), a.has("quiet")), (Some("best"), Some(""), true));
        assert!(s(&["--nope"]).is_err() && s(&["--model"]).is_err());
    }
}
