use crate::diff::DiffLine;

/// What the agent reports while it works. A screen, a log or a test can listen.
#[derive(Clone, Debug)]
pub enum Event {
    /// More of the answer.
    Text(String),
    /// The answer (or the part before a tool call) is complete.
    TextEnd,
    Thinking,
    /// The model is writing a call to this tool.
    Writing(String),
    ToolStart {
        id: u64,
        title: String,
        /// The tool's own name, such as `edit_file`.
        name: String,
        /// The file it works on.
        path: Option<String>,
    },
    ToolProgress {
        id: u64,
        text: String,
    },
    ToolEnd {
        id: u64,
        title: String,
        ok: bool,
        summary: String,
        diff: Vec<DiffLine>,
        /// What the model gets to read.
        output: String,
        /// The whole file before and after, for editors that show changes themselves.
        change: Option<std::sync::Arc<Change>>,
    },
    /// The running tool makes a picture or video of this shape (width / height).
    Making {
        id: u64,
        what: &'static str,
        prompt: String,
        shape: f64,
        label: String,
    },
    /// The finished picture, as the bytes of its file. Comes before `ToolEnd`.
    Picture {
        id: u64,
        bytes: std::sync::Arc<Vec<u8>>,
    },
    /// The project's own tests ran. Comes before the `ToolEnd` of that run.
    Checked(crate::results::Checked),
    /// The last attempt failed; its partial text should be dropped.
    Retry(String),
    Notice(String),
    Status(Status),
    /// A message typed while the agent was working has been read.
    Steered(String),
    /// Helpers start, each in its own copy of the project.
    Crew(Vec<Member>),
    /// What one of them does, by its place in the crew.
    Member(usize, Box<Event>),
    /// One of them ended: whether it went well, and a few words about it.
    MemberEnd(usize, bool, String),
    /// The work of helpers changed this file of the project.
    Changed(std::sync::Arc<Change>),
}

/// One helper, and how to reach it while it works.
#[derive(Clone, Debug)]
pub struct Member {
    pub name: String,
    pub task: String,
    /// Its copy of the project.
    pub root: std::path::PathBuf,
    /// Messages for this helper alone.
    pub inbox: Inbox,
    pub cancel: touchdown_models::Cancel,
}

pub type Inbox = std::sync::Arc<std::sync::Mutex<std::collections::VecDeque<String>>>;

#[derive(Clone, Debug, PartialEq)]
pub struct Change {
    pub path: std::path::PathBuf,
    /// `None` for a new file.
    pub old: Option<String>,
    pub new: String,
}

#[derive(Clone, Debug, Default, PartialEq)]
pub struct Status {
    pub model: String,
    /// What the user picked: `auto`, a preset or a model.
    pub choice: String,
    pub session: String,
    /// Paid by the user's ChatGPT plan, not by use.
    pub plan: bool,
    pub spent: f64,
    /// False when a model has no known price.
    pub price_known: bool,
    pub context_used: u64,
    pub context_size: u64,
    pub input: u64,
    pub cached: u64,
    pub output: u64,
    /// The part of `spent` that this agent used for its model.
    pub own: f64,
}

#[derive(Clone, Debug)]
pub struct Question {
    pub title: String,
    pub detail: String,
    pub reason: String,
    /// Offer "yes, and don't ask again".
    pub can_always: bool,
    /// The helper that asks, by its place in the crew.
    pub from: Option<usize>,
}

#[derive(Clone, Debug, PartialEq)]
pub enum Answer {
    Yes,
    Always,
    No(Option<String>),
}

pub trait Ui: Send + Sync {
    fn event(&self, e: Event);
    /// Blocks until the user answers. Without a user, answer `No`.
    fn ask(&self, q: &Question) -> Answer;
}

/// Shows nothing and refuses everything that needs a person.
pub struct Silent;

impl Ui for Silent {
    fn event(&self, _: Event) {}
    fn ask(&self, _: &Question) -> Answer {
        Answer::No(Some("nobody is here to approve this".into()))
    }
}
