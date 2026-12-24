//! Data shared between the native and remote protocols. This crate also builds
//! inside the standalone relay, without the desktop, platform or network stack.
pub mod asks;
mod cards;
mod diff;
pub mod lang;
mod others;
pub mod subagent;

pub use asks::{Ask, HooksAsk, TrustAsk, UpdateAsk};
pub use cards::{AgentControls, Card, ContinueAfter, Phase, Space, WaitKind};
pub use diff::{Check, Diff, DiffFile};
pub use others::{Launch, LaunchState, Other, OtherKind};
