//! Reproducible web WASM / static bundle wrapper for simulations with `web` capability.

use std::fs;
use std::io::Read;
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::time::Instant;

use crate::error::{CliError, TOOL_NAME};
use crate::json::{JsonObject, JsonValue};
use crate::registry::{find_simulation, find_workspace_root};

#[derive(Clone, Debug)]
pub struct BuildWebOptions {
    pub sim_id: String,
    pub out_dir: Option<String>,
    pub check_only: bool,
}

#[derive(Clone, Debug)]
struct ToolProbe {
    available: bool,
    version: Option<String>,
    path: Option<String>,
}

fn run_probe(program: &str, args: &[&str], display_name: Option<&str>) -> ToolProbe {
    let shown = display_name.unwrap_or(program).to_owned();
    match Command::new(program)
        .args(args)
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .output()
    {
        Ok(out) if out.status.success() => {
            let stdout_s = String::from_utf8_lossy(&out.stdout).trim().to_owned();
            let stderr_s = String::from_utf8_lossy(&out.stderr).trim().to_owned();
            let line = if !stdout_s.is_empty() {
                stdout_s.lines().next().unwrap_or("").to_owned()
            } else {
                stderr_s.lines().next().unwrap_or("").to_owned()
            };
            ToolProbe {
                available: true,
                version: if line.is_empty() { None } else { Some(line) },
                path: Some(shown),
            }
        }
        _ => ToolProbe {
            available: false,
            version: None,
            path: None,
        },
    }
}

fn probe_rustup_wasm32() -> ToolProbe {
    match Command::new("rustup")
        .args(["target", "list", "--installed"])
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .output()
    {
        Ok(out) if out.status.success() => {
            let text = String::from_utf8_lossy(&out.stdout);
            let installed = text.lines().any(|l| l.trim() == "wasm32-unknown-unknown");
            ToolProbe {
                available: installed,
                version: if installed {
                    Some("wasm32-unknown-unknown".to_owned())
                } else {
                    None
                },
                path: Some("rustup".to_owned()),
            }
        }
        _ => ToolProbe {
            available: false,
            version: None,
            path: None,
        },
    }
}

fn probe_wasm_opt() -> ToolProbe {
    if let Ok(custom) = std::env::var("WASM_OPT")
        && !custom.is_empty()
    {
        let p = run_probe(&custom, &["--version"], Some("wasm-opt"));
        if p.available {
            return p;
        }
    }
    let path_probe = run_probe("wasm-opt", &["--version"], None);
    if path_probe.available {
        return path_probe;
    }
    if let Ok(home) = std::env::var("HOME") {
        let candidate = PathBuf::from(home)
            .join(".cache/trunk/wasm-opt-version_123/bin/wasm-opt");
        if candidate.is_file() {
            return run_probe(&candidate.to_string_lossy(), &["--version"], Some("wasm-opt"));
        }
    }
    ToolProbe {
        available: false,
        version: None,
        path: None,
    }
}

fn probe_wasm_bindgen() -> ToolProbe {
    if let Ok(custom) = std::env::var("WASM_BINDGEN")
        && !custom.is_empty()
    {
        let p = run_probe(&custom, &["--version"], Some("wasm-bindgen"));
        if p.available {
            return p;
        }
    }
    run_probe("wasm-bindgen", &["--version"], None)
}

fn probe_to_json(probe: &ToolProbe, required: bool) -> JsonValue {
    JsonObject::new()
        .field("available", probe.available)
        .field("required", required)
        .field("version", probe.version.clone())
        .field("command", probe.path.clone())
        .into_value()
}

fn copy_dir_recursive(src: &Path, dst: &Path) -> Result<(), CliError> {
    fs::create_dir_all(dst).map_err(|e| {
        CliError::io(format!(
            "failed to create output directory '{}': {e}",
            dst.display()
        ))
    })?;
    let entries = fs::read_dir(src).map_err(|e| {
        CliError::io(format!(
            "failed to read web bundle directory '{}': {e}",
            src.display()
        ))
    })?;
    for entry_res in entries {
        let entry = entry_res.map_err(|e| {
            CliError::io(format!("failed to iterate '{}': {e}", src.display()))
        })?;
        let path = entry.path();
        let target = dst.join(entry.file_name());
        if path.is_dir() {
            copy_dir_recursive(&path, &target)?;
        } else {
            fs::copy(&path, &target).map_err(|e| {
                CliError::io(format!(
                    "failed to copy '{}' to '{}': {e}",
                    path.display(),
                    target.display()
                ))
            })?;
        }
    }
    Ok(())
}

/// Runs `mmsim build-web <sim>` and produces `(exit_code, json_value, human_text, stderr_logs)`.
/// On failure, returns `(CliError, stderr_logs)` so subprocess diagnostics still route to `stderr`.
pub fn build_web_command(
    opts: &BuildWebOptions,
) -> Result<(i32, JsonValue, String, String), (CliError, String)> {
    let t0 = Instant::now();
    let entry = find_simulation(&opts.sim_id).map_err(|e| (e, String::new()))?;
    if !entry.capabilities.contains(&"web") {
        return Err((
            CliError::build_error(
                format!("simulation '{}' does not declare 'web' capability", entry.id),
                None,
            ),
            String::new(),
        ));
    }

    let root = find_workspace_root();
    let sim_rel = PathBuf::from(entry.path);
    let sim_abs = root.join(&sim_rel);

    let required_rel_files = [
        "Cargo.toml",
        "scripts/build_web.sh",
        "web/index.html",
        "web/app.js",
        "web/styles.css",
        "web/worklet/rubber-worklet.js",
        "crates/rubber-audio-wasm/Cargo.toml",
        "crates/rubber-bevy/Cargo.toml",
    ];

    let mut file_checks = Vec::new();
    let mut missing_files = Vec::new();
    for rel in required_rel_files {
        let exists = sim_abs.join(rel).is_file();
        let display_rel = sim_rel.join(rel).to_string_lossy().into_owned();
        if !exists {
            missing_files.push(display_rel.clone());
        }
        file_checks.push(
            JsonObject::new()
                .field("path", display_rel)
                .field("exists", exists)
                .into_value(),
        );
    }

    let cargo_probe = run_probe("cargo", &["--version"], None);
    let wasm32_probe = probe_rustup_wasm32();
    let bindgen_probe = probe_wasm_bindgen();
    let opt_probe = probe_wasm_opt();
    let wasm_pack_probe = run_probe("wasm-pack", &["--version"], None);

    let toolchain_ready =
        cargo_probe.available && wasm32_probe.available && bindgen_probe.available;
    let files_ready = missing_files.is_empty();

    let toolchain_json = JsonObject::new()
        .field("cargo", probe_to_json(&cargo_probe, true))
        .field("wasm32_target", probe_to_json(&wasm32_probe, true))
        .field("wasm_bindgen", probe_to_json(&bindgen_probe, true))
        .field("wasm_opt", probe_to_json(&opt_probe, false))
        .field("wasm_pack", probe_to_json(&wasm_pack_probe, false))
        .into_value();

    if opts.check_only {
        let ready = files_ready && toolchain_ready;
        if !ready {
            let details = JsonObject::new()
                .field("missing_files", missing_files.clone())
                .field("files", file_checks)
                .field("toolchain", toolchain_json)
                .into_value();
            return Err((
                CliError::build_error(
                    "web build prerequisites check failed",
                    Some(details),
                ),
                String::new(),
            ));
        }

        let elapsed_ms = t0.elapsed().as_secs_f64() * 1000.0;
        let payload = JsonObject::new()
            .field("ok", true)
            .field("exit_code", 0)
            .field("tool", TOOL_NAME)
            .field("command", "build-web")
            .field("simulation", entry.id)
            .field("mode", "check_only")
            .field("ready", true)
            .field("sim_dir", entry.path)
            .field("script", format!("{}/scripts/build_web.sh", entry.path))
            .field("web_dir", format!("{}/web", entry.path))
            .field("files", file_checks)
            .field("toolchain", toolchain_json)
            .field("elapsed_ms", elapsed_ms)
            .into_value();

        let human = format!(
            "mmsim build-web {} --check-only [READY] ({:.1} ms)\n  script: {}/scripts/build_web.sh\n  toolchain: cargo={}, wasm32={}, wasm-bindgen={}, wasm-opt={}\n",
            entry.id,
            elapsed_ms,
            entry.path,
            cargo_probe.version.as_deref().unwrap_or("missing"),
            wasm32_probe.version.as_deref().unwrap_or("missing"),
            bindgen_probe.version.as_deref().unwrap_or("missing"),
            opt_probe.version.as_deref().unwrap_or("optional/not-found"),
        );
        return Ok((0, payload, human, String::new()));
    }

    if !files_ready || !toolchain_ready {
        let details = JsonObject::new()
            .field("missing_files", missing_files)
            .field("files", file_checks)
            .field("toolchain", toolchain_json)
            .into_value();
        return Err((
            CliError::build_error(
                "cannot build web bundle: required source files or WASM toolchain components are missing",
                Some(details),
            ),
            String::new(),
        ));
    }

    let script_abs = sim_abs.join("scripts/build_web.sh");
    let mut child = Command::new("bash")
        .arg(&script_abs)
        .current_dir(&sim_abs)
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()
        .map_err(|e| {
            (
                CliError::build_error(
                    format!("failed to invoke '{}': {e}", script_abs.display()),
                    None,
                ),
                String::new(),
            )
        })?;

    let mut child_stdout = String::new();
    let mut child_stderr = String::new();
    if let Some(mut out_pipe) = child.stdout.take() {
        let _ = out_pipe.read_to_string(&mut child_stdout);
    }
    if let Some(mut err_pipe) = child.stderr.take() {
        let _ = err_pipe.read_to_string(&mut child_stderr);
    }
    let status = child.wait().map_err(|e| {
        (
            CliError::build_error(format!("failed waiting on build_web.sh: {e}"), None),
            String::new(),
        )
    })?;

    let mut combined_logs = String::new();
    if !child_stdout.is_empty() {
        combined_logs.push_str(&child_stdout);
        if !combined_logs.ends_with('\n') {
            combined_logs.push('\n');
        }
    }
    if !child_stderr.is_empty() {
        combined_logs.push_str(&child_stderr);
        if !combined_logs.ends_with('\n') {
            combined_logs.push('\n');
        }
    }

    if !status.success() {
        let details = JsonObject::new()
            .field("script_exit_code", status.code().unwrap_or(-1))
            .field("toolchain", toolchain_json)
            .into_value();
        return Err((
            CliError::build_error(
                format!("build_web.sh exited with status {}", status),
                Some(details),
            ),
            combined_logs,
        ));
    }

    let web_src_dir = sim_abs.join("web");
    let final_web_dir_display: String;
    let final_web_dir = if let Some(out_dir_str) = &opts.out_dir {
        let out_path = PathBuf::from(out_dir_str);
        let src_canon = fs::canonicalize(&web_src_dir).ok();
        let dst_canon = fs::canonicalize(&out_path).ok();
        if src_canon.is_none() || src_canon != dst_canon {
            copy_dir_recursive(&web_src_dir, &out_path).map_err(|e| (e, combined_logs.clone()))?;
        }
        final_web_dir_display = out_dir_str.clone();
        out_path
    } else {
        final_web_dir_display = format!("{}/web", entry.path);
        web_src_dir
    };

    let artifact_candidates = [
        "pkg/audio/rubber_audio_wasm_bg.wasm",
        "pkg/audio/rubber_audio_wasm.js",
        "pkg/bevy/rubber_bevy_bg.wasm",
        "pkg/bevy/rubber_bevy.js",
    ];
    let mut artifacts = Vec::new();
    for rel in artifact_candidates {
        let p = final_web_dir.join(rel);
        if let Ok(meta) = fs::metadata(&p) {
            artifacts.push(
                JsonObject::new()
                    .field("path", format!("{final_web_dir_display}/{rel}"))
                    .field("bytes", meta.len())
                    .into_value(),
            );
        }
    }

    let elapsed_ms = t0.elapsed().as_secs_f64() * 1000.0;
    let payload = JsonObject::new()
        .field("ok", true)
        .field("exit_code", 0)
        .field("tool", TOOL_NAME)
        .field("command", "build-web")
        .field("simulation", entry.id)
        .field("mode", "build")
        .field("out_dir", final_web_dir_display.as_str())
        .field("artifacts", artifacts)
        .field("toolchain", toolchain_json)
        .field("elapsed_ms", elapsed_ms)
        .into_value();

    let human = format!(
        "mmsim build-web {} [OK] ({:.1} ms)\n  out_dir: {}\n",
        entry.id, elapsed_ms, final_web_dir_display
    );
    Ok((0, payload, human, combined_logs))
}
