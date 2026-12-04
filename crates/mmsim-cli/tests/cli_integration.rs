use std::fs;
use std::io::Write;
use std::path::PathBuf;
use std::process::{Command, Stdio};
use std::sync::atomic::{AtomicU64, Ordering};

use mmsim_cli::json::{JsonValue, parse_json};

static TEST_COUNTER: AtomicU64 = AtomicU64::new(0);

fn bin_path() -> &'static str {
    env!("CARGO_BIN_EXE_mmsim")
}

fn workspace_root() -> PathBuf {
    PathBuf::from(env!("CARGO_MANIFEST_DIR"))
        .parent()
        .unwrap()
        .parent()
        .unwrap()
        .to_path_buf()
}

fn make_temp_dir(label: &str) -> PathBuf {
    let n = TEST_COUNTER.fetch_add(1, Ordering::Relaxed);
    let dir = std::env::temp_dir().join(format!(
        "mmsim_cli_test_{}_{}_{}",
        std::process::id(),
        n,
        label
    ));
    let _ = fs::remove_dir_all(&dir);
    fs::create_dir_all(&dir).expect("create temp test dir");
    dir
}

struct CmdResult {
    code: i32,
    stdout: String,
    stderr: String,
}

fn run_mmsim(args: &[&str], stdin_data: Option<&str>) -> CmdResult {
    let mut cmd = Command::new(bin_path());
    cmd.args(args)
        .current_dir(workspace_root())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped());

    if stdin_data.is_some() {
        cmd.stdin(Stdio::piped());
    } else {
        cmd.stdin(Stdio::null());
    }

    let mut child = cmd.spawn().expect("spawn mmsim binary");
    if let Some(input) = stdin_data
        && let Some(mut stdin_pipe) = child.stdin.take()
    {
        stdin_pipe
            .write_all(input.as_bytes())
            .expect("write stdin");
    }

    let out = child.wait_with_output().expect("wait for mmsim");
    CmdResult {
        code: out.status.code().unwrap_or(-1),
        stdout: String::from_utf8(out.stdout).expect("utf8 stdout"),
        stderr: String::from_utf8(out.stderr).expect("utf8 stderr"),
    }
}

fn assert_single_json_stdout(res: &CmdResult) -> JsonValue {
    let non_empty_lines: Vec<&str> = res
        .stdout
        .lines()
        .filter(|l| !l.trim().is_empty())
        .collect();
    assert_eq!(
        non_empty_lines.len(),
        1,
        "expected exactly 1 JSON line on stdout, got {} lines.\nstdout:\n{}\nstderr:\n{}",
        non_empty_lines.len(),
        res.stdout,
        res.stderr
    );
    let val = parse_json(non_empty_lines[0]).unwrap_or_else(|e| {
        panic!(
            "stdout line is not valid JSON: {e}\nline: {}",
            non_empty_lines[0]
        )
    });
    assert!(val.as_obj().is_some(), "top-level JSON must be an object");
    val
}

#[test]
fn cli_version_list_and_schema() {
    let ver = run_mmsim(&["version", "--json"], None);
    assert_eq!(ver.code, 0);
    let ver_json = assert_single_json_stdout(&ver);
    assert_eq!(ver_json.get("ok").and_then(JsonValue::as_bool), Some(true));
    assert_eq!(ver_json.get("tool").and_then(JsonValue::as_str), Some("mmsim"));
    assert_eq!(ver_json.get("license").and_then(JsonValue::as_str), Some("MIT"));
    assert_eq!(
        ver_json.get("schema_version").and_then(JsonValue::as_str),
        Some("1.0.0")
    );

    let list = run_mmsim(&["list", "--json"], None);
    assert_eq!(list.code, 0);
    let list_json = assert_single_json_stdout(&list);
    let sims = list_json.get("simulations").and_then(JsonValue::as_array).unwrap();
    assert!(!sims.is_empty());
    let rb = &sims[0];
    assert_eq!(rb.get("id").and_then(JsonValue::as_str), Some("rubber-band"));
    assert_eq!(rb.get("path").and_then(JsonValue::as_str), Some("rubber-band"));
    let caps: Vec<&str> = rb
        .get("capabilities")
        .and_then(JsonValue::as_array)
        .unwrap()
        .iter()
        .filter_map(JsonValue::as_str)
        .collect();
    assert_eq!(caps, vec!["headless", "audio", "web"]);

    let schema_all = run_mmsim(&["schema", "--json"], None);
    assert_eq!(schema_all.code, 0);
    let schema_all_json = assert_single_json_stdout(&schema_all);
    assert!(schema_all_json.get("commands").and_then(JsonValue::as_obj).is_some());
    assert!(schema_all_json.get("exit_codes").and_then(JsonValue::as_obj).is_some());
    assert!(schema_all_json.get("simulations").and_then(JsonValue::as_array).is_some());

    let schema_rb = run_mmsim(&["schema", "rubber-band", "--json"], None);
    assert_eq!(schema_rb.code, 0);
    let schema_rb_json = assert_single_json_stdout(&schema_rb);
    let focused = schema_rb_json.get("simulation").unwrap();
    assert_eq!(focused.get("id").and_then(JsonValue::as_str), Some("rubber-band"));
    assert!(focused.get("parameters").and_then(JsonValue::as_array).unwrap().len() >= 15);
    assert!(focused.get("physical_invariants").and_then(JsonValue::as_array).unwrap().len() >= 8);

    let schema_bad = run_mmsim(&["schema", "nonexistent", "--json"], None);
    assert_eq!(schema_bad.code, 1);
    let schema_bad_json = assert_single_json_stdout(&schema_bad);
    assert_eq!(schema_bad_json.get("ok").and_then(JsonValue::as_bool), Some(false));
    assert_eq!(schema_bad_json.get("exit_code").and_then(JsonValue::as_i64), Some(1));
    assert_eq!(
        schema_bad_json
            .get("error")
            .and_then(|e| e.get("code"))
            .and_then(JsonValue::as_str),
        Some("unknown_simulation")
    );
}

#[test]
fn cli_run_writes_valid_wav_and_json_telemetry() {
    let dir = make_temp_dir("run_wav_json");
    let wav_path = dir.join("out.wav");
    let json_path = dir.join("out.json");
    let wav_str = wav_path.to_string_lossy().into_owned();
    let json_str = json_path.to_string_lossy().into_owned();

    let res = run_mmsim(
        &[
            "run",
            "rubber-band",
            "--param",
            "span_mm=120",
            "--param",
            "width_mm=2.0",
            "--duration",
            "0.25",
            "--out-wav",
            &wav_str,
            "--out-json",
            &json_str,
            "--json",
        ],
        None,
    );
    assert_eq!(res.code, 0, "stderr: {}", res.stderr);
    let payload = assert_single_json_stdout(&res);
    assert_eq!(payload.get("ok").and_then(JsonValue::as_bool), Some(true));
    assert_eq!(payload.get("exit_code").and_then(JsonValue::as_i64), Some(0));

    let acoustics = payload.get("acoustics").unwrap();
    let f1 = acoustics
        .get("estimated_fundamental_hz")
        .and_then(JsonValue::as_f64)
        .unwrap();
    let rms = acoustics.get("rms").and_then(JsonValue::as_f64).unwrap();
    assert!(f1 > 50.0, "expected fundamental > 50 Hz, got {f1}");
    assert!(rms > 1e-3, "expected audible RMS > 1e-3, got {rms}");

    let physics = payload.get("physics").unwrap();
    assert_eq!(
        physics.get("non_finite_state_count").and_then(JsonValue::as_i64),
        Some(0)
    );
    assert!(physics.get("step_count").and_then(JsonValue::as_i64).unwrap() == 12_000);

    // Verify RIFF/WAVE PCM WAV file on disk
    let wav_bytes = fs::read(&wav_path).expect("read output wav");
    assert!(wav_bytes.len() == 44 + 12_000 * 2);
    assert_eq!(&wav_bytes[0..4], b"RIFF");
    assert_eq!(&wav_bytes[8..12], b"WAVE");
    assert_eq!(&wav_bytes[12..16], b"fmt ");
    assert_eq!(&wav_bytes[36..40], b"data");
    let non_zero_samples = wav_bytes[44..]
        .chunks_exact(2)
        .filter(|c| i16::from_le_bytes([c[0], c[1]]) != 0)
        .count();
    assert!(non_zero_samples > 100, "WAV should contain nonzero audio samples");

    // Verify written JSON telemetry file on disk
    let disk_json_raw = fs::read_to_string(&json_path).expect("read output json");
    let disk_json = parse_json(&disk_json_raw).expect("valid out-json");
    assert!(disk_json.get("resolved_params").is_some());
    assert!(disk_json.get("physics").is_some());
    assert!(disk_json.get("acoustics").is_some());
    assert!(disk_json.get("outputs").is_some());
    assert!(disk_json.get("elapsed_ms").is_some());

    let _ = fs::remove_dir_all(&dir);
}

#[test]
fn cli_stdin_params_json_and_mmcad_interop() {
    // 1. Direct param map via stdin
    let direct = run_mmsim(
        &[
            "run",
            "rubber-band",
            "--params-json",
            "-",
            "--duration",
            "0.2",
            "--json",
        ],
        Some(r#"{"span_mm": 130, "youngs_modulus_mpa": 2.2}"#),
    );
    assert_eq!(direct.code, 0, "stderr: {}", direct.stderr);
    let direct_json = assert_single_json_stdout(&direct);
    let rp = direct_json.get("resolved_params").unwrap();
    assert!((rp.get("span_mm").and_then(JsonValue::as_f64).unwrap() - 130.0).abs() < 1e-6);
    assert!(
        (rp.get("youngs_modulus_mpa").and_then(JsonValue::as_f64).unwrap() - 2.2).abs() < 1e-6
    );

    // 2. Wrapped {"params": {...}} with CLI override
    let wrapped = run_mmsim(
        &[
            "run",
            "rubber-band",
            "--params-json",
            "-",
            "--param",
            "span_mm=135",
            "--duration",
            "0.2",
            "--json",
        ],
        Some(r#"{"params": {"span_mm": 125, "width_mm": 2.5}}"#),
    );
    assert_eq!(wrapped.code, 0);
    let wrapped_json = assert_single_json_stdout(&wrapped);
    let rp2 = wrapped_json.get("resolved_params").unwrap();
    assert!((rp2.get("span_mm").and_then(JsonValue::as_f64).unwrap() - 135.0).abs() < 1e-6);
    assert!((rp2.get("width_mm").and_then(JsonValue::as_f64).unwrap() - 2.5).abs() < 1e-6);

    // 3. mmcad inspect --json payload piped to stdin
    let mmcad_inspect = r#"{"ok":true,"exit_code":0,"tool":"mmcad","command":"inspect","unit":"mm","size_mm":[128.0,24.0,18.0],"volume_mm3":55296.0,"watertight":true}"#;
    let piped = run_mmsim(
        &[
            "run",
            "rubber-band",
            "--params-json",
            "-",
            "--duration",
            "0.2",
            "--json",
        ],
        Some(mmcad_inspect),
    );
    assert_eq!(piped.code, 0, "stderr: {}", piped.stderr);
    let piped_json = assert_single_json_stdout(&piped);
    assert!(
        (piped_json
            .get("resolved_params")
            .and_then(|r| r.get("span_mm"))
            .and_then(JsonValue::as_f64)
            .unwrap()
            - 128.0)
            .abs()
            < 1e-6
    );
    assert_eq!(
        piped_json
            .get("param_resolution")
            .and_then(|pr| pr.get("mmcad_geometry"))
            .and_then(|mg| mg.get("source_field"))
            .and_then(JsonValue::as_str),
        Some("size_mm")
    );

    // 4. mmcad eval --json parts[0].size_mm mapping
    let mmcad_eval = r#"{"ok":true,"exit_code":0,"tool":"mmcad","command":"eval","parts":[{"name":"jig","size_mm":[110.0,30.0,15.0]}]}"#;
    let piped_eval = run_mmsim(
        &[
            "run",
            "rubber-band",
            "--params-json",
            "-",
            "--duration",
            "0.2",
            "--json",
        ],
        Some(mmcad_eval),
    );
    assert_eq!(piped_eval.code, 0);
    let piped_eval_json = assert_single_json_stdout(&piped_eval);
    assert!(
        (piped_eval_json
            .get("resolved_params")
            .and_then(|r| r.get("span_mm"))
            .and_then(JsonValue::as_f64)
            .unwrap()
            - 110.0)
            .abs()
            < 1e-6
    );
}

#[test]
fn cli_invalid_usage_and_parameters_exit_1_with_json() {
    let cases: &[(&[&str], Option<&str>)] = &[
        (&["run", "rubber-band", "--bogus", "--json"], None),
        (
            &[
                "run",
                "rubber-band",
                "--param",
                "youngs_modulus_mpa=-5",
                "--json",
            ],
            None,
        ),
        (
            &["run", "rubber-band", "--param", "unknown_key=1", "--json"],
            None,
        ),
        (&["run", "rubber-band", "--duration", "0", "--json"], None),
        (
            &["run", "rubber-band", "--params-json", "-", "--json"],
            Some("{bad json"),
        ),
    ];

    for (args, stdin_data) in cases {
        let res = run_mmsim(args, *stdin_data);
        assert_eq!(res.code, 1, "expected exit 1 for {:?}", args);
        let j = assert_single_json_stdout(&res);
        assert_eq!(j.get("ok").and_then(JsonValue::as_bool), Some(false));
        assert_eq!(j.get("exit_code").and_then(JsonValue::as_i64), Some(1));
        assert!(j.get("error").is_some());
    }
}

#[test]
fn cli_verify_pass_and_failure_exit_2() {
    let pass_res = run_mmsim(&["verify", "rubber-band", "--duration", "0.25", "--json"], None);
    assert_eq!(pass_res.code, 0, "stderr: {}", pass_res.stderr);
    let pass_json = assert_single_json_stdout(&pass_res);
    assert_eq!(pass_json.get("ok").and_then(JsonValue::as_bool), Some(true));
    assert_eq!(pass_json.get("pass").and_then(JsonValue::as_bool), Some(true));
    assert_eq!(pass_json.get("exit_code").and_then(JsonValue::as_i64), Some(0));
    assert!(
        pass_json
            .get("violations")
            .and_then(JsonValue::as_array)
            .unwrap()
            .is_empty()
    );
    assert_eq!(
        pass_json
            .get("checks")
            .and_then(JsonValue::as_array)
            .unwrap()
            .len(),
        10
    );

    // Threshold failure -> exit 2
    let thresh_fail = run_mmsim(
        &[
            "verify",
            "rubber-band",
            "--duration",
            "0.2",
            "--min-rms",
            "0.99",
            "--json",
        ],
        None,
    );
    assert_eq!(thresh_fail.code, 2);
    let tf_json = assert_single_json_stdout(&thresh_fail);
    assert_eq!(tf_json.get("ok").and_then(JsonValue::as_bool), Some(false));
    assert_eq!(tf_json.get("pass").and_then(JsonValue::as_bool), Some(false));
    assert_eq!(tf_json.get("exit_code").and_then(JsonValue::as_i64), Some(2));
    assert!(!tf_json
        .get("violations")
        .and_then(JsonValue::as_array)
        .unwrap()
        .is_empty());

    // Silent zero-pluck failure -> exit 2
    let silent_fail = run_mmsim(
        &[
            "verify",
            "rubber-band",
            "--duration",
            "0.2",
            "--param",
            "pluck_mm=0",
            "--json",
        ],
        None,
    );
    assert_eq!(silent_fail.code, 2);
    let sf_json = assert_single_json_stdout(&silent_fail);
    assert_eq!(sf_json.get("exit_code").and_then(JsonValue::as_i64), Some(2));
    assert_eq!(sf_json.get("pass").and_then(JsonValue::as_bool), Some(false));

    // run --verify failure -> exit 2 with embedded verification block
    let run_verify_fail = run_mmsim(
        &[
            "run",
            "rubber-band",
            "--duration",
            "0.2",
            "--param",
            "pluck_mm=0",
            "--verify",
            "--json",
        ],
        None,
    );
    assert_eq!(run_verify_fail.code, 2);
    let rvf_json = assert_single_json_stdout(&run_verify_fail);
    assert_eq!(rvf_json.get("ok").and_then(JsonValue::as_bool), Some(false));
    assert_eq!(rvf_json.get("exit_code").and_then(JsonValue::as_i64), Some(2));
    assert_eq!(
        rvf_json
            .get("verification")
            .and_then(|v| v.get("pass"))
            .and_then(JsonValue::as_bool),
        Some(false)
    );

    // Driven snap_fracture fails passive energy_passivity (exit 2), waived by --allow-blowup (exit 0)
    let driven_fail = run_mmsim(
        &[
            "verify",
            "rubber-band",
            "--param",
            "scenario=snap_fracture",
            "--duration",
            "0.25",
            "--json",
        ],
        None,
    );
    assert_eq!(driven_fail.code, 2);
    let df_json = assert_single_json_stdout(&driven_fail);
    assert_eq!(df_json.get("exit_code").and_then(JsonValue::as_i64), Some(2));

    let driven_waived = run_mmsim(
        &[
            "verify",
            "rubber-band",
            "--param",
            "scenario=snap_fracture",
            "--duration",
            "0.25",
            "--allow-blowup",
            "--json",
        ],
        None,
    );
    assert_eq!(driven_waived.code, 0, "stderr: {}", driven_waived.stderr);
    let dw_json = assert_single_json_stdout(&driven_waived);
    assert_eq!(dw_json.get("pass").and_then(JsonValue::as_bool), Some(true));
}

#[test]
fn cli_params_json_file_and_human_outputs() {
    let dir = make_temp_dir("params_file");
    let params_path = dir.join("params.json");
    fs::write(
        &params_path,
        r#"{"preset":"thick_packaging","span_mm":155,"pluck_mm":12}"#,
    )
    .expect("write params.json");
    let params_str = params_path.to_string_lossy().into_owned();

    let res = run_mmsim(
        &[
            "run",
            "rubber-band",
            "--params-json",
            &params_str,
            "--duration",
            "0.15",
            "--json",
        ],
        None,
    );
    assert_eq!(res.code, 0, "stderr: {}", res.stderr);
    let payload = assert_single_json_stdout(&res);
    let rp = payload.get("resolved_params").unwrap();
    assert_eq!(rp.get("preset").and_then(JsonValue::as_str), Some("thick_packaging"));
    assert!((rp.get("span_mm").and_then(JsonValue::as_f64).unwrap() - 155.0).abs() < 1e-6);

    for args in [
        &["list"][..],
        &["schema", "rubber-band"][..],
        &["version"][..],
        &["--help"][..],
    ] {
        let h = run_mmsim(args, None);
        assert_eq!(h.code, 0, "human cmd {:?} failed: {}", args, h.stderr);
        assert!(!h.stdout.trim().is_empty());
    }

    let _ = fs::remove_dir_all(&dir);
}

#[test]
fn cli_build_web_check_only_and_deterministic_seed() {
    let bw = run_mmsim(&["build-web", "rubber-band", "--check-only", "--json"], None);
    assert_eq!(bw.code, 0, "stderr: {}", bw.stderr);
    let bw_json = assert_single_json_stdout(&bw);
    assert_eq!(bw_json.get("ok").and_then(JsonValue::as_bool), Some(true));
    assert_eq!(bw_json.get("ready").and_then(JsonValue::as_bool), Some(true));
    assert_eq!(
        bw_json
            .get("toolchain")
            .and_then(|t| t.get("cargo"))
            .and_then(|c| c.get("available"))
            .and_then(JsonValue::as_bool),
        Some(true)
    );

    let r1 = run_mmsim(
        &[
            "run",
            "rubber-band",
            "--seed",
            "42",
            "--duration",
            "0.15",
            "--json",
        ],
        None,
    );
    let r2 = run_mmsim(
        &[
            "run",
            "rubber-band",
            "--seed",
            "42",
            "--duration",
            "0.15",
            "--json",
        ],
        None,
    );
    assert_eq!(r1.code, 0);
    assert_eq!(r2.code, 0);
    let j1 = assert_single_json_stdout(&r1);
    let j2 = assert_single_json_stdout(&r2);
    assert_eq!(
        j1.get("acoustics").and_then(|a| a.get("rms")),
        j2.get("acoustics").and_then(|a| a.get("rms"))
    );
    assert_eq!(
        j1.get("physics").and_then(|p| p.get("final_energy_j")),
        j2.get("physics").and_then(|p| p.get("final_energy_j"))
    );
}
