//! Command-line argument parser and dispatcher enforcing the agent-first `--json` and exit code contract.

use crate::build_web::{BuildWebOptions, build_web_command};
use crate::error::{CliError, TOOL_NAME};
use crate::json::{JsonObject, JsonValue};
use crate::registry::{
    build_list_json, build_schema_json, build_version_json, find_simulation, format_list_human,
    format_schema_human, format_version_human,
};
use crate::sim_rubber::{
    RunOptions, VerifyOptions, run_rubber_band_command, verify_rubber_band_command,
};

/// Result of executing a CLI invocation, separated cleanly into stdout, stderr, and exit code.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct CliOutcome {
    pub exit_code: i32,
    pub stdout: String,
    pub stderr: String,
}

fn help_text() -> &'static str {
    "mmsim — Lightweight headless pure-Rust Digital Twin physics & acoustics CLI\n\nUSAGE:\n  mmsim <COMMAND> [OPTIONS]\n\nCOMMANDS:\n  list [--json]                   Discover available simulation projects\n  schema [sim] [--json]           Emit machine-readable CLI & parameter schema\n  run <sim> [OPTIONS]             Run headless physics + acoustics simulation\n  verify <sim> [OPTIONS]          Run conservation, stability, and acoustic checks\n  build-web <sim> [OPTIONS]       Build or verify static WASM/WebGL2 web bundle\n  version [--json]                Print CLI version and MIT license metadata\n\nEXIT CODES:\n  0  Success / all verification checks passed\n  1  Usage error, unknown simulation, invalid parameter/JSON, I/O or build error\n  2  Physics conservation, numerical stability, or acoustic verification failure\n"
}

fn help_json() -> JsonValue {
    JsonObject::new()
        .field("ok", true)
        .field("exit_code", 0)
        .field("tool", TOOL_NAME)
        .field("version", env!("CARGO_PKG_VERSION"))
        .field(
            "commands",
            vec![
                JsonValue::from("list"),
                JsonValue::from("schema"),
                JsonValue::from("run"),
                JsonValue::from("verify"),
                JsonValue::from("build-web"),
                JsonValue::from("version"),
            ],
        )
        .field("usage", help_text())
        .into_value()
}

fn outcome_from_json(exit_code: i32, payload: JsonValue, stderr: String) -> CliOutcome {
    let mut stdout = payload.to_compact_string();
    stdout.push('\n');
    CliOutcome {
        exit_code,
        stdout,
        stderr,
    }
}

fn outcome_from_error(err: CliError, json_mode: bool, mut extra_stderr: String) -> CliOutcome {
    if json_mode {
        outcome_from_json(err.exit_code, err.to_json_value(), extra_stderr)
    } else {
        if !extra_stderr.is_empty() && !extra_stderr.ends_with('\n') {
            extra_stderr.push('\n');
        }
        extra_stderr.push_str(&format!("error [{}]: {}\n", err.code, err.message));
        CliOutcome {
            exit_code: err.exit_code,
            stdout: String::new(),
            stderr: extra_stderr,
        }
    }
}

fn take_flag_value<'a>(
    flag: &str,
    inline_val: Option<&'a str>,
    args: &'a [String],
    idx: &mut usize,
) -> Result<&'a str, CliError> {
    if let Some(v) = inline_val {
        return Ok(v);
    }
    *idx += 1;
    args.get(*idx)
        .map(String::as_str)
        .ok_or_else(|| CliError::usage(format!("flag '{flag}' requires a value")))
}

fn split_flag(arg: &str) -> (&str, Option<&str>) {
    if arg.starts_with("--")
        && let Some((name, val)) = arg.split_once('=')
    {
        return (name, Some(val));
    }
    (arg, None)
}

fn parse_key_val(raw: &str) -> Result<(String, String), CliError> {
    let Some((k, v)) = raw.split_once('=') else {
        return Err(CliError::usage(format!(
            "invalid --param '{raw}'; expected key=value"
        )));
    };
    let key = k.trim();
    if key.is_empty() {
        return Err(CliError::usage(format!(
            "invalid --param '{raw}'; parameter key cannot be empty"
        )));
    }
    Ok((key.to_owned(), v.trim().to_owned()))
}

fn parse_f64_flag(flag: &str, raw: &str) -> Result<f64, CliError> {
    let v: f64 = raw.trim().parse().map_err(|_| {
        CliError::invalid_parameter(format!("flag '{flag}' expects a number, got '{raw}'"))
    })?;
    if !v.is_finite() {
        return Err(CliError::invalid_parameter(format!(
            "flag '{flag}' must be finite, got '{raw}'"
        )));
    }
    Ok(v)
}

fn parse_u32_flag(flag: &str, raw: &str) -> Result<u32, CliError> {
    raw.trim().parse::<u32>().map_err(|_| {
        CliError::invalid_parameter(format!(
            "flag '{flag}' expects an unsigned integer, got '{raw}'"
        ))
    })
}

fn parse_u64_flag(flag: &str, raw: &str) -> Result<u64, CliError> {
    raw.trim().parse::<u64>().map_err(|_| {
        CliError::invalid_parameter(format!(
            "flag '{flag}' expects an unsigned integer, got '{raw}'"
        ))
    })
}

/// Executes the CLI for argument list `args` (excluding binary name) and buffered `stdin_text`.
pub fn run_cli(args: &[String], stdin_text: &str) -> CliOutcome {
    let json_mode = args.iter().any(|a| a == "--json");

    if args.is_empty() {
        return if json_mode {
            outcome_from_error(
                CliError::usage("no subcommand provided; pass --help or run `mmsim schema --json`"),
                true,
                String::new(),
            )
        } else {
            CliOutcome {
                exit_code: 1,
                stdout: String::new(),
                stderr: format!("error [usage_error]: no subcommand provided\n\n{}", help_text()),
            }
        };
    }

    match dispatch(args, stdin_text, json_mode) {
        Ok(outcome) => outcome,
        Err((err, extra_stderr)) => outcome_from_error(err, json_mode, extra_stderr),
    }
}

fn dispatch(
    args: &[String],
    stdin_text: &str,
    json_mode: bool,
) -> Result<CliOutcome, (CliError, String)> {
    // Handle top-level --help / --version before subcommand matching
    let first = args[0].as_str();
    if matches!(first, "-h" | "--help" | "help") {
        return Ok(if json_mode {
            outcome_from_json(0, help_json(), String::new())
        } else {
            CliOutcome {
                exit_code: 0,
                stdout: help_text().to_owned(),
                stderr: String::new(),
            }
        });
    }
    if matches!(first, "-V" | "--version") {
        return handle_version(&args[1..], json_mode).map_err(|e| (e, String::new()));
    }

    // Check if any subcommand receives --help / -h
    if args.iter().any(|a| a == "--help" || a == "-h") {
        return Ok(if json_mode {
            outcome_from_json(0, help_json(), String::new())
        } else {
            CliOutcome {
                exit_code: 0,
                stdout: help_text().to_owned(),
                stderr: String::new(),
            }
        });
    }

    match first {
        "list" => handle_list(&args[1..], json_mode).map_err(|e| (e, String::new())),
        "schema" => handle_schema(&args[1..], json_mode).map_err(|e| (e, String::new())),
        "version" => handle_version(&args[1..], json_mode).map_err(|e| (e, String::new())),
        "run" => handle_run(&args[1..], stdin_text, json_mode).map_err(|e| (e, String::new())),
        "verify" => {
            handle_verify(&args[1..], stdin_text, json_mode).map_err(|e| (e, String::new()))
        }
        "build-web" => handle_build_web(&args[1..], json_mode),
        other => Err((
            CliError::usage(format!(
                "unknown subcommand '{other}'; expected one of: list, schema, run, verify, build-web, version"
            )),
            String::new(),
        )),
    }
}

fn ensure_only_json_flag(rest: &[String], cmd: &str) -> Result<(), CliError> {
    for arg in rest {
        if arg != "--json" {
            return Err(CliError::usage(format!(
                "unexpected argument '{arg}' for `{cmd}`"
            )));
        }
    }
    Ok(())
}

fn handle_list(rest: &[String], json_mode: bool) -> Result<CliOutcome, CliError> {
    ensure_only_json_flag(rest, "mmsim list")?;
    if json_mode {
        Ok(outcome_from_json(0, build_list_json(), String::new()))
    } else {
        Ok(CliOutcome {
            exit_code: 0,
            stdout: format_list_human(),
            stderr: String::new(),
        })
    }
}

fn handle_version(rest: &[String], json_mode: bool) -> Result<CliOutcome, CliError> {
    ensure_only_json_flag(rest, "mmsim version")?;
    if json_mode {
        Ok(outcome_from_json(0, build_version_json(), String::new()))
    } else {
        Ok(CliOutcome {
            exit_code: 0,
            stdout: format_version_human(),
            stderr: String::new(),
        })
    }
}

fn handle_schema(rest: &[String], json_mode: bool) -> Result<CliOutcome, CliError> {
    let mut sim_filter: Option<&str> = None;
    for arg in rest {
        if arg == "--json" {
            continue;
        }
        if arg.starts_with('-') {
            return Err(CliError::usage(format!("unknown flag '{arg}' for `mmsim schema`")));
        }
        if sim_filter.is_some() {
            return Err(CliError::usage(format!(
                "unexpected extra positional argument '{arg}' for `mmsim schema [sim]`"
            )));
        }
        sim_filter = Some(arg.as_str());
    }

    if json_mode {
        let payload = build_schema_json(sim_filter)?;
        Ok(outcome_from_json(0, payload, String::new()))
    } else {
        let text = format_schema_human(sim_filter)?;
        Ok(CliOutcome {
            exit_code: 0,
            stdout: text,
            stderr: String::new(),
        })
    }
}

fn handle_run(
    rest: &[String],
    stdin_text: &str,
    json_mode: bool,
) -> Result<CliOutcome, CliError> {
    let mut sim_id: Option<String> = None;
    let mut opts = RunOptions {
        params_cli: Vec::new(),
        params_json: None,
        duration_s: None,
        sample_rate: None,
        seed: 0,
        out_wav: None,
        out_json: None,
        verify: false,
    };

    let mut i = 0usize;
    while i < rest.len() {
        let arg = rest[i].as_str();
        if arg == "--json" {
            i += 1;
            continue;
        }
        let (flag, inline_val) = split_flag(arg);
        match flag {
            "--param" | "-p" => {
                let val = take_flag_value(flag, inline_val, rest, &mut i)?;
                opts.params_cli.push(parse_key_val(val)?);
            }
            "--params-json" => {
                let val = take_flag_value(flag, inline_val, rest, &mut i)?;
                opts.params_json = Some(val.to_owned());
            }
            "--duration" => {
                let val = take_flag_value(flag, inline_val, rest, &mut i)?;
                opts.duration_s = Some(parse_f64_flag(flag, val)?);
            }
            "--sample-rate" => {
                let val = take_flag_value(flag, inline_val, rest, &mut i)?;
                opts.sample_rate = Some(parse_u32_flag(flag, val)?);
            }
            "--seed" => {
                let val = take_flag_value(flag, inline_val, rest, &mut i)?;
                opts.seed = parse_u64_flag(flag, val)?;
            }
            "--out-wav" => {
                let val = take_flag_value(flag, inline_val, rest, &mut i)?;
                opts.out_wav = Some(val.to_owned());
            }
            "--out-json" => {
                let val = take_flag_value(flag, inline_val, rest, &mut i)?;
                opts.out_json = Some(val.to_owned());
            }
            "--verify" => {
                if inline_val.is_some() {
                    return Err(CliError::usage("flag '--verify' does not take a value"));
                }
                opts.verify = true;
            }
            other if other.starts_with('-') => {
                return Err(CliError::usage(format!(
                    "unknown flag '{other}' for `mmsim run`"
                )));
            }
            positional => {
                if sim_id.is_some() {
                    return Err(CliError::usage(format!(
                        "unexpected positional argument '{positional}' for `mmsim run <sim>`"
                    )));
                }
                sim_id = Some(positional.to_owned());
            }
        }
        i += 1;
    }

    let sim_name = sim_id.ok_or_else(|| {
        CliError::usage("missing required <sim> argument for `mmsim run <sim>`")
    })?;
    let entry = find_simulation(&sim_name)?;
    match entry.id {
        "rubber-band" => {
            let (exit_code, payload, human) = run_rubber_band_command(&opts, stdin_text)?;
            if json_mode {
                Ok(outcome_from_json(exit_code, payload, String::new()))
            } else {
                Ok(CliOutcome {
                    exit_code,
                    stdout: human,
                    stderr: String::new(),
                })
            }
        }
        other => Err(CliError::unknown_simulation(other)),
    }
}

fn handle_verify(
    rest: &[String],
    stdin_text: &str,
    json_mode: bool,
) -> Result<CliOutcome, CliError> {
    let mut sim_id: Option<String> = None;
    let mut opts = VerifyOptions {
        params_cli: Vec::new(),
        params_json: None,
        duration_s: 0.25,
        sample_rate: 48_000,
        seed: 0,
        max_dc: 0.02,
        min_rms: 1e-3,
        max_energy_growth: 1.05,
        allow_blowup: false,
    };

    let mut i = 0usize;
    while i < rest.len() {
        let arg = rest[i].as_str();
        if arg == "--json" {
            i += 1;
            continue;
        }
        let (flag, inline_val) = split_flag(arg);
        match flag {
            "--param" | "-p" => {
                let val = take_flag_value(flag, inline_val, rest, &mut i)?;
                opts.params_cli.push(parse_key_val(val)?);
            }
            "--params-json" => {
                let val = take_flag_value(flag, inline_val, rest, &mut i)?;
                opts.params_json = Some(val.to_owned());
            }
            "--duration" => {
                let val = take_flag_value(flag, inline_val, rest, &mut i)?;
                opts.duration_s = parse_f64_flag(flag, val)?;
            }
            "--sample-rate" => {
                let val = take_flag_value(flag, inline_val, rest, &mut i)?;
                opts.sample_rate = parse_u32_flag(flag, val)?;
            }
            "--seed" => {
                let val = take_flag_value(flag, inline_val, rest, &mut i)?;
                opts.seed = parse_u64_flag(flag, val)?;
            }
            "--max-dc" => {
                let val = take_flag_value(flag, inline_val, rest, &mut i)?;
                opts.max_dc = parse_f64_flag(flag, val)?;
            }
            "--min-rms" => {
                let val = take_flag_value(flag, inline_val, rest, &mut i)?;
                opts.min_rms = parse_f64_flag(flag, val)?;
            }
            "--max-energy-growth" => {
                let val = take_flag_value(flag, inline_val, rest, &mut i)?;
                opts.max_energy_growth = parse_f64_flag(flag, val)?;
            }
            "--allow-blowup" => {
                if inline_val.is_some() {
                    return Err(CliError::usage("flag '--allow-blowup' does not take a value"));
                }
                opts.allow_blowup = true;
            }
            other if other.starts_with('-') => {
                return Err(CliError::usage(format!(
                    "unknown flag '{other}' for `mmsim verify`"
                )));
            }
            positional => {
                if sim_id.is_some() {
                    return Err(CliError::usage(format!(
                        "unexpected positional argument '{positional}' for `mmsim verify <sim>`"
                    )));
                }
                sim_id = Some(positional.to_owned());
            }
        }
        i += 1;
    }

    let sim_name = sim_id.ok_or_else(|| {
        CliError::usage("missing required <sim> argument for `mmsim verify <sim>`")
    })?;
    let entry = find_simulation(&sim_name)?;
    match entry.id {
        "rubber-band" => {
            let (exit_code, payload, human) = verify_rubber_band_command(&opts, stdin_text)?;
            if json_mode {
                Ok(outcome_from_json(exit_code, payload, String::new()))
            } else {
                Ok(CliOutcome {
                    exit_code,
                    stdout: human,
                    stderr: String::new(),
                })
            }
        }
        other => Err(CliError::unknown_simulation(other)),
    }
}

fn handle_build_web(rest: &[String], json_mode: bool) -> Result<CliOutcome, (CliError, String)> {
    let mut sim_id: Option<String> = None;
    let mut out_dir: Option<String> = None;
    let mut check_only = false;

    let mut i = 0usize;
    while i < rest.len() {
        let arg = rest[i].as_str();
        if arg == "--json" {
            i += 1;
            continue;
        }
        let (flag, inline_val) = split_flag(arg);
        match flag {
            "--out-dir" => {
                let val = take_flag_value(flag, inline_val, rest, &mut i)
                    .map_err(|e| (e, String::new()))?;
                out_dir = Some(val.to_owned());
            }
            "--check-only" => {
                if inline_val.is_some() {
                    return Err((
                        CliError::usage("flag '--check-only' does not take a value"),
                        String::new(),
                    ));
                }
                check_only = true;
            }
            other if other.starts_with('-') => {
                return Err((
                    CliError::usage(format!("unknown flag '{other}' for `mmsim build-web`")),
                    String::new(),
                ));
            }
            positional => {
                if sim_id.is_some() {
                    return Err((
                        CliError::usage(format!(
                            "unexpected positional argument '{positional}' for `mmsim build-web <sim>`"
                        )),
                        String::new(),
                    ));
                }
                sim_id = Some(positional.to_owned());
            }
        }
        i += 1;
    }

    let sim_name = sim_id.ok_or_else(|| {
        (
            CliError::usage("missing required <sim> argument for `mmsim build-web <sim>`"),
            String::new(),
        )
    })?;

    let opts = BuildWebOptions {
        sim_id: sim_name,
        out_dir,
        check_only,
    };
    let (exit_code, payload, human, stderr_logs) = build_web_command(&opts)?;
    if json_mode {
        Ok(outcome_from_json(exit_code, payload, stderr_logs))
    } else {
        Ok(CliOutcome {
            exit_code,
            stdout: human,
            stderr: stderr_logs,
        })
    }
}
