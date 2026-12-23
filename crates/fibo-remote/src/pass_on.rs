//! The reply to `passon`: a conversation its usage limit stopped, about to go to another Agent.
use serde::{Deserialize, Serialize};

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Handover {
    /// Who it can go to; `passonstart` takes an `id` as `to`.
    pub agents: Vec<HandoverAgent>,
    /// Exactly what the new conversation is told, secrets hidden. `passonstart` sends it back:
    /// what starts is what was read.
    pub text: String,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct HandoverAgent {
    pub id: String,
    pub name: String,
}
