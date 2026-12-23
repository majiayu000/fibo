#[macro_use]
pub mod i18n;
pub mod action;
pub mod agent;
pub mod agent_answers;
#[cfg(feature = "terminal")]
pub mod agent_input;
mod agent_transcripts;
pub mod awake;
pub mod backup;
pub mod cli_entry;
pub mod context_fill;
pub mod decoration;
pub mod delivery;
pub mod diagnostic_logs;
pub mod effect;
pub mod face;
pub mod git;
pub mod git_head;
pub mod hook;
pub mod launch;
pub mod layout;
pub mod legacy;
pub mod market;
pub mod model;
pub mod modes;
pub mod new_worktree;
pub mod outbox;
pub mod pass_on;
pub mod plugin;
pub mod plugin_category;
pub mod plugin_command;
pub mod plugin_context;
pub mod pr_status;
pub mod program_state;
pub mod prompt_pin;
pub mod protocol;
pub mod quota;
pub mod quota_limit;
mod quota_merge;
pub mod reason;
pub mod redact;
pub mod remote_cards;
pub mod remote_others;
pub mod retention;
pub mod rule;
#[cfg(any(test, feature = "test-support"))]
#[doc(hidden)]
pub mod sample;
pub mod scheme;
pub mod secret;
pub mod setup;
pub mod sidebar;
pub mod state_file;
pub mod status;
pub mod status_group;
pub mod subagents;
#[cfg(feature = "terminal")]
pub mod terminal;
#[cfg(any(test, feature = "test-support"))]
#[doc(hidden)]
pub mod test_program;
pub mod text_search;
pub mod theme;
pub mod time;
pub mod verbose_log;

pub mod content;
pub mod diagnostics;
pub mod tool_rows;
pub mod turn_diff;
pub mod update;
pub mod workspace_delta;
