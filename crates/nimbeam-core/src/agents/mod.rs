pub(crate) mod acp;
pub(crate) mod acp_models;
pub(crate) mod acp_modes;
pub(crate) mod agent;
pub(crate) mod antigravity;
pub(crate) mod attachments;
mod children;
pub(crate) mod claude;
pub(crate) mod codex;
pub(crate) mod commands;
pub(crate) mod copilot;
mod cue;
pub(crate) mod custom;
pub(crate) mod deepseek;
pub(crate) mod event;
mod forms;
pub(crate) mod gemini;
pub(crate) mod grok;
pub(crate) mod kimi;
pub(crate) mod minimax;
pub(crate) mod models;
pub(crate) mod opencode;
mod patch;
mod permissions;
pub(crate) mod pi;
pub(crate) mod plan;
pub(crate) mod qoder;
pub(crate) mod questions;
pub(crate) mod qwen;
pub(crate) mod servers;
mod time;
pub(crate) mod tools;
pub(crate) mod trae;
pub(crate) mod usage;
mod usage_codex;
pub(crate) mod usage_deepseek;
mod usage_desktop;
mod usage_opencode;
pub(crate) mod usage_store;
mod wire;
pub(crate) mod workbuddy;

pub(crate) use acp::*;
pub use acp_models::*;
pub use acp_modes::*;
pub use agent::*;
pub use attachments::*;
pub(crate) use children::*;
pub(crate) use claude::*;
pub(crate) use codex::*;
pub use commands::*;
pub use custom::*;
#[cfg(windows)]
pub(crate) use deepseek::*;
pub use event::*;
pub(crate) use forms::*;
pub use models::*;
pub use patch::*;
pub(crate) use permissions::*;
pub use plan::*;
pub use questions::*;
pub use servers::*;
pub(crate) use time::*;
pub use tools::*;
pub use usage::*;
pub(crate) use usage_codex::*;
pub use usage_deepseek::*;
pub use usage_desktop::*;
pub use usage_opencode::*;
pub use usage_store::*;

#[cfg(test)]
mod acp_modes_tests;
#[cfg(test)]
mod activity_tests;
#[cfg(test)]
mod agents_tests;
#[cfg(test)]
mod commands_tests;
#[cfg(test)]
mod input_tests;
#[cfg(test)]
mod models_tests;
#[cfg(test)]
mod plan_tests;
#[cfg(test)]
mod servers_tests;
#[cfg(test)]
mod usage_tests;
#[cfg(test)]
pub(crate) use agents_tests::job;
