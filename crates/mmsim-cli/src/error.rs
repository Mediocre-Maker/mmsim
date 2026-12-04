//! Deterministic CLI error types mapped to exit codes `1` and `2`.

use crate::json::{JsonObject, JsonValue};

/// Tool identifier shared across schema and error envelopes.
pub const TOOL_NAME: &str = "mmsim";
/// Schema contract version.
pub const SCHEMA_VERSION: &str = "1.0.0";
/// MIT license string.
pub const LICENSE_ID: &str = "MIT";
/// Public repository URL.
pub const REPO_URL: &str = "https://github.com/Mediocre-Maker/mmsim";

/// Structured CLI error with deterministic exit code (`1` = usage/runtime, `2` = verification gate).
#[derive(Clone, Debug)]
pub struct CliError {
    pub exit_code: i32,
    pub code: &'static str,
    pub message: String,
    pub details: Option<JsonValue>,
}

impl CliError {
    pub fn usage(message: impl Into<String>) -> Self {
        Self {
            exit_code: 1,
            code: "usage_error",
            message: message.into(),
            details: None,
        }
    }

    pub fn unknown_simulation(sim: &str) -> Self {
        Self {
            exit_code: 1,
            code: "unknown_simulation",
            message: format!("unknown simulation '{sim}'; run `mmsim list --json` to discover available simulations"),
            details: Some(
                JsonObject::new()
                    .field("simulation", sim)
                    .into_value(),
            ),
        }
    }

    pub fn invalid_parameter(message: impl Into<String>) -> Self {
        Self {
            exit_code: 1,
            code: "invalid_parameter",
            message: message.into(),
            details: None,
        }
    }

    pub fn invalid_json(message: impl Into<String>) -> Self {
        Self {
            exit_code: 1,
            code: "invalid_json",
            message: message.into(),
            details: None,
        }
    }

    pub fn io(message: impl Into<String>) -> Self {
        Self {
            exit_code: 1,
            code: "io_error",
            message: message.into(),
            details: None,
        }
    }

    pub fn build_error(message: impl Into<String>, details: Option<JsonValue>) -> Self {
        Self {
            exit_code: 1,
            code: "build_error",
            message: message.into(),
            details,
        }
    }

    /// Formats this error as the single JSON object written to `stdout` under `--json`.
    pub fn to_json_value(&self) -> JsonValue {
        let mut err = JsonObject::new()
            .field("code", self.code)
            .field("message", self.message.clone());
        if let Some(details) = &self.details {
            err.push("details", details.clone());
        }
        JsonObject::new()
            .field("ok", false)
            .field("exit_code", self.exit_code)
            .field("tool", TOOL_NAME)
            .field("error", err)
            .into_value()
    }
}
