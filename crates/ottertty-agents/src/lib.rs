//! Teaches coding agents about ottertty: installs the skill and a hook into their settings.
mod install;

pub use install::{Agent, Change, Homes, State, apply, plan_remove, plan_setup, state, without_skill};

/// The guide for agents, which the installed skill refers to.
pub const GUIDE: &str = include_str!("guide.md");
