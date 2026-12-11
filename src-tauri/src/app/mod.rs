//! Application layer: session state, processing pipeline, move engine and the Tauri API.

pub mod commands;
pub mod error;
pub mod events;
pub mod mover;
pub mod pipeline;
pub mod scan;
pub mod service;
pub mod services;
pub mod state;
pub mod tree;

#[cfg(test)]
pub(crate) mod tests;

pub use error::CommandError;
pub use state::{AppDeps, AppState};
