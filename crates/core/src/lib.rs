//! The agent itself: the loop, tools, safety, sessions and extensions. It never draws on the screen.

pub mod account;
pub mod agent;
pub mod bench;
pub mod checkpoint;
pub mod config;
pub mod connect;
pub mod diff;
mod edit;
pub mod fetch;
pub mod git;
pub mod hooks;
pub mod ideas;
pub mod log;
mod look;
pub mod mcp;
pub mod parallel;
pub mod plugins;
pub mod prompt;
pub mod redact;
pub mod results;
pub mod router;
pub mod rules;
pub mod safety;
pub mod sandbox;
pub mod session;
pub mod shell;
pub mod signin;
pub mod skills;
mod text;
pub mod tools;
pub mod trust;
pub mod ui;

pub use agent::{Agent, Options, Outcome};
pub use config::{Config, Home, Mode};
pub use router::Router;
pub use ui::{Answer, Event, Question, Ui};

pub type Result<T, E = String> = std::result::Result<T, E>;
