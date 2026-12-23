//! Commonshell core: task model, local store, LLM routing and planning.

pub mod api;
pub mod bundled_skills;
pub mod config;
pub mod context;
pub mod embed;
pub mod rerank;
pub mod graph;
pub mod learn;
pub mod legacy;
pub mod llm;
pub mod model;
pub mod platform;
mod models;
pub mod planner;
pub mod plugins;
pub mod replica;
pub mod secrets;
pub mod store;
pub mod studio;
pub mod telemetry;
pub mod video;
pub mod webtest;

/// Product name used for the data directory and keychain service.
/// Kept in one place; the name before the rename is [`legacy::APP_NAME`].
pub const APP_NAME: &str = "commonshell";
