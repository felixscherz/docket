//! docket: an agentic development environment. See `docs/specs/spaces.md`.

/// This build: `<version>+<commit>`, with `.dirty.<hash>` for sources that differ from the commit (see `build.rs`).
/// `dk serve` answers `ping` with it, so a client knows a daemon of another build (docs/specs/app.md).
pub const BUILD: &str = env!("DK_BUILD");

pub mod acp;
pub mod acp_agent;
pub mod awareness;
pub mod cli;
pub mod client;
pub mod config;
pub mod daemon;
pub mod events;
pub mod fake_agent;
pub mod follows;
pub mod forge;
pub mod git;
pub mod host;
pub mod icon;
pub mod instance;
pub mod inventory;
pub mod machines;
pub mod messages;
pub mod names;
pub mod notices;
pub mod paths;
pub mod people;
pub mod project;
pub mod protocol;
pub mod prs;
pub mod server;
pub mod setup;
pub mod space;
pub mod terminal;
pub mod wakes;
pub mod workspaces;
