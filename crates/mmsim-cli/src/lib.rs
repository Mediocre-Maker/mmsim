//! `mmsim-cli` — Lightweight headless pure-Rust agent-first CLI library for `mmsim`.

pub mod build_web;
pub mod cli;
pub mod error;
pub mod fft;
pub mod json;
pub mod registry;
pub mod sim_rubber;

pub use cli::{CliOutcome, run_cli};
