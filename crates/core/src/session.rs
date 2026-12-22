//! Conversations on disk: one `.jsonl` file each, only ever added to.

use crate::Result;
use serde::{Deserialize, Serialize};
use std::fs::{self, File, OpenOptions};
use std::io::Write;
use std::path::{Path, PathBuf};
use std::time::{SystemTime, UNIX_EPOCH};
use touchdown_models::Message;

#[derive(Serialize, Deserialize)]
#[serde(tag = "type", rename_all = "lowercase")]
enum Line {
    Start {
        time: u64,
        system: String,
    },
    Message {
        message: Message,
    },
    /// The user's next request begins here.
    Turn {
        id: String,
        text: String,
    },
    /// The conversation was shortened; it now starts with these.
    Reset {
        messages: Vec<Message>,
    },
    /// Everything since the start of this turn is forgotten.
    Rewind {
        id: String,
    },
}

pub struct Session {
    pub id: String,
    file: Option<File>,
}

/// The start of one of the user's requests.
#[derive(Clone, Debug, PartialEq)]
pub struct Point {
    pub id: String,
    pub text: String,
}

/// A conversation as it stands after everything in its file.
struct Replay {
    system: String,
    messages: Vec<Message>,
    points: Vec<Point>,
}

impl Replay {
    fn read(text: &str) -> Replay {
        let lines: Vec<Line> = text.lines().filter_map(|l| serde_json::from_str(l).ok()).collect();
        Self::of(&lines)
    }

    fn of(lines: &[Line]) -> Replay {
        // Going back means leaving out what was said after the turn began, so find the last such
        // line first: everything before it is replayed up to that turn.
        let back = lines.iter().rposition(|l| matches!(l, Line::Rewind { .. }));
        let (mut r, rest) = match back {
            Some(at) => {
                let Line::Rewind { id } = &lines[at] else { unreachable!() };
                let start =
                    lines[..at].iter().rposition(|l| matches!(l, Line::Turn { id: i, .. } if i == id));
                (Self::of(&lines[..start.unwrap_or(at)]), &lines[at + 1..])
            }
            None => (Replay { system: String::new(), messages: vec![], points: vec![] }, lines),
        };
        for l in rest {
            match l {
                Line::Start { system, .. } => r.system = system.clone(),
                Line::Message { message } => r.messages.push(message.clone()),
                Line::Turn { id, text } => r.points.push(Point { id: id.clone(), text: text.clone() }),
                Line::Reset { messages } => r.messages = messages.clone(),
                Line::Rewind { .. } => {}
            }
        }
        r
    }
}

pub struct Saved {
    pub id: String,
    pub time: u64,
    pub title: String,
}

pub fn now() -> u64 {
    SystemTime::now().duration_since(UNIX_EPOCH).map_or(0, |d| d.as_secs())
}

fn path(brain: &Path, id: &str) -> PathBuf {
    brain.join("sessions").join(format!("{id}.jsonl"))
}

impl Session {
    pub fn create(brain: &Path, system: &str) -> Result<Session> {
        let dir = brain.join("sessions");
        fs::create_dir_all(&dir).map_err(|e| format!("could not create {}: {e}", dir.display()))?;
        let (time, mut n) = (now(), 0);
        let (id, file) = loop {
            let id = format!(
                "{time}-{}{}",
                std::process::id(),
                if n == 0 { String::new() } else { format!("-{n}") }
            );
            match OpenOptions::new().append(true).create_new(true).open(path(brain, &id)) {
                Ok(f) => break (id, f),
                Err(_) if n < 100 => n += 1,
                Err(e) => return Err(format!("could not save the session: {e}")),
            }
        };
        let mut s = Session { id, file: Some(file) };
        s.write(&Line::Start { time, system: system.into() });
        Ok(s)
    }

    pub fn unsaved() -> Session {
        Session { id: String::new(), file: None }
    }

    fn write(&mut self, line: &Line) {
        if let (Some(f), Ok(mut text)) = (&mut self.file, serde_json::to_string(line)) {
            text.push('\n');
            let _ = f.write_all(text.as_bytes());
        }
    }

    pub fn add(&mut self, m: &Message) {
        self.write(&Line::Message { message: m.clone() });
    }

    /// Marks where a request begins and returns its id.
    pub fn turn(&mut self, text: &str) -> String {
        use std::sync::atomic::{AtomicU64, Ordering};
        static N: AtomicU64 = AtomicU64::new(0);
        let nanos = SystemTime::now().duration_since(UNIX_EPOCH).map_or(0, |d| d.as_nanos());
        let id = format!("{nanos}-{}-{}", std::process::id(), N.fetch_add(1, Ordering::Relaxed));
        self.write(&Line::Turn { id: id.clone(), text: text.into() });
        id
    }

    /// Forgets everything since that turn began. Returns what is left.
    pub fn rewind(&mut self, brain: &Path, id: &str) -> Result<Vec<Message>> {
        if !Self::points(brain, &self.id).iter().any(|p| p.id == id) {
            return Err("That message is not part of this conversation any more.".into());
        }
        self.write(&Line::Rewind { id: id.into() });
        Ok(Self::read(brain, &self.id)?.1)
    }

    /// The user's requests in a saved conversation, oldest first.
    pub fn points(brain: &Path, id: &str) -> Vec<Point> {
        fs::read_to_string(path(brain, id)).map(|t| Replay::read(&t).points).unwrap_or_default()
    }

    /// The system prompt and messages of a saved conversation.
    pub fn read(brain: &Path, id: &str) -> Result<(String, Vec<Message>)> {
        if id.is_empty() || !id.chars().all(|c| c.is_ascii_digit() || c == '-') {
            return Err(format!("`{id}` is not a session id"));
        }
        let text =
            fs::read_to_string(path(brain, id)).map_err(|_| format!("there is no session `{id}` here"))?;
        let mut r = Replay::read(&text);
        close_open_calls(&mut r.messages);
        Ok((r.system, r.messages))
    }

    pub fn reset(&mut self, messages: &[Message]) {
        self.write(&Line::Reset { messages: messages.to_vec() });
    }

    /// Opens a saved session. Returns its original system prompt, so cached prompts stay valid.
    pub fn open(brain: &Path, id: &str) -> Result<(Session, String, Vec<Message>)> {
        let (system, messages) = Self::read(brain, id)?;
        let file = OpenOptions::new().append(true).open(path(brain, id)).map_err(|e| e.to_string())?;
        Ok((Session { id: id.into(), file: Some(file) }, system, messages))
    }

    /// Newest first.
    pub fn list(brain: &Path) -> Vec<Saved> {
        let mut out: Vec<Saved> = fs::read_dir(brain.join("sessions"))
            .into_iter()
            .flatten()
            .flatten()
            .filter_map(|e| {
                let id = e.file_name().to_str()?.strip_suffix(".jsonl")?.to_string();
                let text = fs::read_to_string(e.path()).ok()?;
                let title = text.lines().take(6).find_map(|l| match serde_json::from_str(l).ok()? {
                    Line::Message { message: Message::User { text, .. } } => {
                        Some(crate::text::one_line(&text, 70))
                    }
                    _ => None,
                })?;
                Some(Saved { time: id.split('-').next()?.parse().ok()?, id, title })
            })
            .collect();
        out.sort_by(|a, b| b.time.cmp(&a.time).then(b.id.cmp(&a.id)));
        out
    }
}

/// A session that stopped mid-tool has calls without results, which every API rejects.
pub fn close_open_calls(messages: &mut Vec<Message>) {
    let Some(at) = messages.iter().rposition(|m| matches!(m, Message::Assistant { .. })) else { return };
    let Message::Assistant { calls, .. } = &messages[at] else { return };
    let missing: Vec<Message> = calls
        .iter()
        .filter(|c| !messages[at..].iter().any(|m| matches!(m, Message::Tool { id, .. } if *id == c.id)))
        .map(|c| Message::Tool {
            id: c.id.clone(),
            name: c.name.clone(),
            text: "Stopped before it finished.".into(),
        })
        .collect();
    let end = messages[at + 1..].iter().take_while(|m| matches!(m, Message::Tool { .. })).count();
    messages.splice(at + 1 + end..at + 1 + end, missing);
}
