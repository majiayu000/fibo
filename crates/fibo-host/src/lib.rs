#[macro_use]
extern crate fibo_core;

mod agents;
pub use agents::claude_quota;
pub use agents::codex::codex_split_start;
mod background_shells;
mod cli_commands;
mod cli_http;
pub mod cli_setup;
pub mod cli_setup_cmd;
mod codex_status;
mod command_marks;
pub mod computer_join;
pub mod devices;
mod diagnostics;
pub mod folders;
pub mod git_changes;
mod host;
pub mod log_index;
pub mod manager;
mod official;
pub mod pictures;
pub mod plugin_hooks;
mod program_status;
mod programs;
mod prompt_modes;
mod pty;
pub mod recognition;
pub use fibo_core::redact;
pub mod screen_ask;
pub mod screen_lines;
pub mod screen_plan;
pub mod screen_rules;
mod shell_log;
mod shell_match;
mod store;
pub mod tool_text;
pub use agents::calling_conversations;
pub use agents::hook_token_env;
pub use agents::hooks;
pub use agents::launch::{launch as agent_launch, takes as agent_takes};
pub use agents::mirror;
pub use agents::models::{flags as agent_model_flags, models as agent_models};
pub use agents::modes_drive::switches as agent_modes_switch;
pub use agents::terminal_env;
pub use agents::{
    adapter as agent_adapter, describe_tool, reads_tools, roots as agent_log_roots, tool_call_line,
    tool_result_line, unbound_hint, usage_line, usage_marker, Described, Pending, ToolCallLine,
    ToolOutput, TurnKeys, UsageState,
};
pub use host::remote::{
    load as remote_config, Config as RemoteConfig, ALSO_ENV as REMOTE_ALSO_ENV,
};
pub use host::{serve, serve_taking_over, serve_with_options, serve_with_roots};
pub use store::backup::{restore as restore_backup, Restored};
pub const PROTOCOL_MAJOR: u32 = fibo_core::protocol::MAJOR;
pub const PROTOCOL_MINOR: u32 = 1;

pub mod content;

/// Starts writing out the conversations declared CLIs keep in SQLite, so the host reads
/// them like any transcript. Only the real daemon calls it; fixtures use their own roots.
pub fn start_mirrors() {
    if let Some(home) = fibo_platform::dirs::home() {
        agents::mirror::sync(&home);
    }
}
