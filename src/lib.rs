//! docket: track goals, not sessions.
//!
//! The design is in `docs/specs/docket.md`.

pub mod acp;
pub mod changes;
pub mod cli;
pub mod client;
pub mod config;
pub mod events;
pub mod fake_agent;
pub mod forge;
pub mod git;
pub mod harness;
pub mod hook;
pub mod hosted;
pub mod observe;
pub mod paths;
pub mod project;
pub mod server;
pub mod view;
pub mod web;
pub mod workspace;

use clap::Parser;

pub fn main() -> i32 {
    cli::complete_if_asked();
    let cli = cli::Cli::parse();
    match cli::run(cli) {
        Ok(code) => code,
        Err(e) => {
            eprintln!("dk: {e:#}");
            1
        }
    }
}
