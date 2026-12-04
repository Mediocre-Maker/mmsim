//! Simulation registry, workspace root discovery, and self-describing schema builder.

use std::path::{Path, PathBuf};

use crate::error::{CliError, LICENSE_ID, REPO_URL, SCHEMA_VERSION, TOOL_NAME};
use crate::json::{JsonObject, JsonValue};

/// Registered digital-twin simulation entry.
#[derive(Clone, Copy, Debug)]
pub struct SimEntry {
    pub id: &'static str,
    pub title: &'static str,
    pub domain: &'static str,
    pub description: &'static str,
    pub capabilities: &'static [&'static str],
    pub path: &'static str,
    pub default_duration_s: f64,
    pub default_sample_rate_hz: u32,
}

const SIMULATIONS: &[SimEntry] = &[SimEntry {
    id: "rubber-band",
    title: "Cosserat Elastic Ribbon Rubber Band",
    domain: "elastodynamics+acoustics",
    description: "Zero-allocation 48-96 kHz Cosserat elastic ribbon dynamics (Gent hyperelasticity, anisotropic bending/torsion, Kelvin-Voigt viscoelasticity, contacts/self-collision, fracture) with physics-emergent air dipole and structural anchor acoustics.",
    capabilities: &["headless", "audio", "web"],
    path: "rubber-band",
    default_duration_s: 0.5,
    default_sample_rate_hz: 48_000,
}];

/// Returns all registered simulations.
pub fn all_simulations() -> &'static [SimEntry] {
    SIMULATIONS
}

/// Looks up a simulation entry by ID, returning exit code `1` error if unknown.
pub fn find_simulation(id: &str) -> Result<&'static SimEntry, CliError> {
    SIMULATIONS
        .iter()
        .find(|s| s.id == id)
        .ok_or_else(|| CliError::unknown_simulation(id))
}

/// Locates the `mmsim` repository root without relying on hardcoded local machine paths.
pub fn find_workspace_root() -> PathBuf {
    if let Ok(root_env) = std::env::var("MMSIM_ROOT")
        && !root_env.is_empty()
    {
        let p = PathBuf::from(root_env);
        if p.is_dir() {
            return p;
        }
    }

    if let Ok(cwd) = std::env::current_dir()
        && let Some(found) = walk_up_for_marker(&cwd)
    {
        return found;
    }

    if let Ok(exe) = std::env::current_exe()
        && let Some(parent) = exe.parent()
        && let Some(found) = walk_up_for_marker(parent)
    {
        return found;
    }

    std::env::current_dir().unwrap_or_else(|_| PathBuf::from("."))
}

fn walk_up_for_marker(start: &Path) -> Option<PathBuf> {
    let mut cur = Some(start);
    while let Some(dir) = cur {
        if dir.join("rubber-band").join("Cargo.toml").is_file() {
            return Some(dir.to_path_buf());
        }
        cur = dir.parent();
    }
    None
}

fn sim_entry_to_json(entry: &SimEntry) -> JsonValue {
    let caps: Vec<JsonValue> = entry
        .capabilities
        .iter()
        .map(|c| JsonValue::Str((*c).to_owned()))
        .collect();
    JsonObject::new()
        .field("id", entry.id)
        .field("title", entry.title)
        .field("domain", entry.domain)
        .field("description", entry.description)
        .field("capabilities", caps)
        .field("path", entry.path)
        .field("default_duration_s", entry.default_duration_s)
        .field("default_sample_rate_hz", entry.default_sample_rate_hz)
        .into_value()
}

/// Builds the JSON payload for `mmsim list --json`.
pub fn build_list_json() -> JsonValue {
    let sims: Vec<JsonValue> = SIMULATIONS.iter().map(sim_entry_to_json).collect();
    JsonObject::new()
        .field("ok", true)
        .field("exit_code", 0)
        .field("tool", TOOL_NAME)
        .field("version", env!("CARGO_PKG_VERSION"))
        .field("count", sims.len())
        .field("simulations", sims)
        .into_value()
}

/// Formats human-readable output for `mmsim list`.
pub fn format_list_human() -> String {
    let mut out = String::from("Available mmsim simulations:\n");
    for s in SIMULATIONS {
        let caps = s.capabilities.join(", ");
        out.push_str(&format!(
            "  - {} ({})\n    domain: {} | capabilities: [{}] | path: {} | default: {:.2}s @ {} Hz\n",
            s.id, s.title, s.domain, caps, s.path, s.default_duration_s, s.default_sample_rate_hz
        ));
    }
    out
}

/// Builds the JSON payload for `mmsim version --json`.
pub fn build_version_json() -> JsonValue {
    JsonObject::new()
        .field("ok", true)
        .field("exit_code", 0)
        .field("tool", TOOL_NAME)
        .field("version", env!("CARGO_PKG_VERSION"))
        .field("schema_version", SCHEMA_VERSION)
        .field("license", LICENSE_ID)
        .field("repository", REPO_URL)
        .field("headless", true)
        .field("gui_dependencies", JsonValue::Array(Vec::new()))
        .into_value()
}

/// Formats human-readable output for `mmsim version`.
pub fn format_version_human() -> String {
    format!(
        "mmsim {} ({} license, schema {})\nrepository: {}\nmode: pure-Rust headless physics + acoustics (zero GUI/Bevy dependencies)\n",
        env!("CARGO_PKG_VERSION"),
        LICENSE_ID,
        SCHEMA_VERSION,
        REPO_URL
    )
}

fn flag_schema(
    name: &str,
    value_type: &str,
    default: JsonValue,
    unit: Option<&str>,
    description: &str,
) -> JsonValue {
    let mut obj = JsonObject::new()
        .field("name", name)
        .field("type", value_type)
        .field("default", default);
    if let Some(u) = unit {
        obj.push("unit", u);
    }
    obj.push("description", description);
    obj.into_value()
}

fn arg_schema(name: &str, required: bool, value_type: &str, description: &str) -> JsonValue {
    JsonObject::new()
        .field("name", name)
        .field("required", required)
        .field("type", value_type)
        .field("description", description)
        .into_value()
}

fn param_num(
    name: &str,
    value_type: &str,
    unit: &str,
    default: JsonValue,
    min: JsonValue,
    max: JsonValue,
    aliases: &[&str],
    description: &str,
) -> JsonValue {
    let alias_vals: Vec<JsonValue> = aliases.iter().map(|a| JsonValue::from(*a)).collect();
    JsonObject::new()
        .field("name", name)
        .field("type", value_type)
        .field("unit", unit)
        .field("default", default)
        .field("min", min)
        .field("max", max)
        .field("aliases", alias_vals)
        .field("description", description)
        .into_value()
}

fn param_bool(name: &str, default: bool, description: &str) -> JsonValue {
    JsonObject::new()
        .field("name", name)
        .field("type", "bool")
        .field("unit", "boolean")
        .field("default", default)
        .field("description", description)
        .into_value()
}

fn param_enum(
    name: &str,
    default: &str,
    allowed: &[&str],
    aliases: &[&str],
    description: &str,
) -> JsonValue {
    let allowed_vals: Vec<JsonValue> = allowed.iter().map(|v| JsonValue::from(*v)).collect();
    let alias_vals: Vec<JsonValue> = aliases.iter().map(|a| JsonValue::from(*a)).collect();
    JsonObject::new()
        .field("name", name)
        .field("type", "enum")
        .field("unit", "categorical")
        .field("default", default)
        .field("allowed_values", allowed_vals)
        .field("aliases", alias_vals)
        .field("description", description)
        .into_value()
}

fn metric_schema(name: &str, value_type: &str, unit: &str, description: &str) -> JsonValue {
    JsonObject::new()
        .field("name", name)
        .field("type", value_type)
        .field("unit", unit)
        .field("description", description)
        .into_value()
}

fn invariant_schema(name: &str, criterion: &str, unit: &str, description: &str) -> JsonValue {
    JsonObject::new()
        .field("name", name)
        .field("criterion", criterion)
        .field("unit", unit)
        .field("description", description)
        .into_value()
}

fn build_commands_schema() -> JsonValue {
    JsonObject::new()
        .field(
            "list",
            JsonObject::new()
                .field("summary", "Discover available simulation projects and digital twins")
                .field("args", Vec::<JsonValue>::new())
                .field(
                    "flags",
                    vec![flag_schema(
                        "--json",
                        "bool",
                        JsonValue::Bool(false),
                        None,
                        "Emit a single compact JSON object to stdout",
                    )],
                )
                .field(
                    "examples",
                    vec![JsonValue::from("mmsim list --json")],
                ),
        )
        .field(
            "schema",
            JsonObject::new()
                .field(
                    "summary",
                    "Emit machine-readable CLI, parameter, metric, and invariant schema",
                )
                .field(
                    "args",
                    vec![arg_schema(
                        "sim",
                        false,
                        "string",
                        "Optional simulation ID (e.g. rubber-band) to return focused schema",
                    )],
                )
                .field(
                    "flags",
                    vec![flag_schema(
                        "--json",
                        "bool",
                        JsonValue::Bool(false),
                        None,
                        "Emit a single compact JSON object to stdout",
                    )],
                )
                .field(
                    "examples",
                    vec![
                        JsonValue::from("mmsim schema --json"),
                        JsonValue::from("mmsim schema rubber-band --json"),
                    ],
                ),
        )
        .field(
            "run",
            JsonObject::new()
                .field(
                    "summary",
                    "Run deterministic pure-Rust headless physics and acoustics simulation",
                )
                .field(
                    "args",
                    vec![arg_schema("sim", true, "string", "Simulation ID to execute")],
                )
                .field(
                    "flags",
                    vec![
                        flag_schema(
                            "--param",
                            "key=value",
                            JsonValue::Null,
                            None,
                            "Override simulation parameter (repeatable; alias -p)",
                        ),
                        flag_schema(
                            "--params-json",
                            "path|-",
                            JsonValue::Null,
                            None,
                            "Load JSON parameters or mmcad inspect/eval JSON from file or stdin (-)",
                        ),
                        flag_schema(
                            "--duration",
                            "f64",
                            JsonValue::Float(0.5),
                            Some("s"),
                            "Simulation duration in seconds (0 < duration <= 30)",
                        ),
                        flag_schema(
                            "--sample-rate",
                            "u32",
                            JsonValue::Int(48_000),
                            Some("Hz"),
                            "Audio/simulation output sample rate in Hz (24000..=192000)",
                        ),
                        flag_schema(
                            "--seed",
                            "u64",
                            JsonValue::Int(0),
                            None,
                            "Deterministic seed (0 = unperturbed canonical state)",
                        ),
                        flag_schema(
                            "--out-wav",
                            "path",
                            JsonValue::Null,
                            None,
                            "Write mono 16-bit PCM RIFF/WAVE audio file",
                        ),
                        flag_schema(
                            "--out-json",
                            "path",
                            JsonValue::Null,
                            None,
                            "Write full structured telemetry JSON file",
                        ),
                        flag_schema(
                            "--verify",
                            "bool",
                            JsonValue::Bool(false),
                            None,
                            "Run physical conservation, stability, and acoustic checks (exits 2 on failure)",
                        ),
                        flag_schema(
                            "--json",
                            "bool",
                            JsonValue::Bool(false),
                            None,
                            "Emit a single compact JSON object to stdout",
                        ),
                    ],
                )
                .field(
                    "examples",
                    vec![
                        JsonValue::from("mmsim run rubber-band --param span_mm=120 --duration 0.5 --out-wav pluck.wav --out-json out.json --json"),
                        JsonValue::from("mmcad inspect fixture.glb --json | mmsim run rubber-band --params-json - --verify --json"),
                    ],
                ),
        )
        .field(
            "verify",
            JsonObject::new()
                .field(
                    "summary",
                    "Run physics conservation, numerical stability, acoustic sanity, and pitch monotonicity verification gates",
                )
                .field(
                    "args",
                    vec![arg_schema("sim", true, "string", "Simulation ID to verify")],
                )
                .field(
                    "flags",
                    vec![
                        flag_schema(
                            "--param",
                            "key=value",
                            JsonValue::Null,
                            None,
                            "Override simulation parameter (repeatable; alias -p)",
                        ),
                        flag_schema(
                            "--params-json",
                            "path|-",
                            JsonValue::Null,
                            None,
                            "Load JSON parameters or mmcad inspect/eval JSON from file or stdin (-)",
                        ),
                        flag_schema(
                            "--duration",
                            "f64",
                            JsonValue::Float(0.25),
                            Some("s"),
                            "Verification simulation duration in seconds",
                        ),
                        flag_schema(
                            "--sample-rate",
                            "u32",
                            JsonValue::Int(48_000),
                            Some("Hz"),
                            "Sample rate in Hz (24000..=192000)",
                        ),
                        flag_schema(
                            "--seed",
                            "u64",
                            JsonValue::Int(0),
                            None,
                            "Deterministic seed",
                        ),
                        flag_schema(
                            "--max-dc",
                            "f64",
                            JsonValue::Float(0.02),
                            Some("normalized_pcm"),
                            "Maximum allowed absolute DC offset",
                        ),
                        flag_schema(
                            "--min-rms",
                            "f64",
                            JsonValue::Float(1e-3),
                            Some("normalized_pcm"),
                            "Minimum required acoustic RMS for non-zero excitation",
                        ),
                        flag_schema(
                            "--max-energy-growth",
                            "f64",
                            JsonValue::Float(1.05),
                            Some("ratio"),
                            "Maximum allowed peak-to-initial mechanical energy ratio",
                        ),
                        flag_schema(
                            "--allow-blowup",
                            "bool",
                            JsonValue::Bool(false),
                            None,
                            "Waive energy growth passivity gate (finite and CFL checks still enforced)",
                        ),
                        flag_schema(
                            "--json",
                            "bool",
                            JsonValue::Bool(false),
                            None,
                            "Emit a single compact JSON object to stdout",
                        ),
                    ],
                )
                .field(
                    "examples",
                    vec![
                        JsonValue::from("mmsim verify rubber-band --json"),
                        JsonValue::from("mmsim verify rubber-band --param preset=thick_packaging --max-dc 0.01 --json"),
                    ],
                ),
        )
        .field(
            "build-web",
            JsonObject::new()
                .field(
                    "summary",
                    "Reproducible static WASM/WebGL2 web bundle wrapper for simulations with web capability",
                )
                .field(
                    "args",
                    vec![arg_schema("sim", true, "string", "Simulation ID to build web bundle for")],
                )
                .field(
                    "flags",
                    vec![
                        flag_schema(
                            "--out-dir",
                            "path",
                            JsonValue::Null,
                            None,
                            "Optional destination directory to copy the static web bundle into",
                        ),
                        flag_schema(
                            "--check-only",
                            "bool",
                            JsonValue::Bool(false),
                            None,
                            "Verify web target files and WASM build toolchain without rebuilding",
                        ),
                        flag_schema(
                            "--json",
                            "bool",
                            JsonValue::Bool(false),
                            None,
                            "Emit a single compact JSON object to stdout",
                        ),
                    ],
                )
                .field(
                    "examples",
                    vec![
                        JsonValue::from("mmsim build-web rubber-band --check-only --json"),
                        JsonValue::from("mmsim build-web rubber-band --out-dir /tmp/web_dist --json"),
                    ],
                ),
        )
        .field(
            "version",
            JsonObject::new()
                .field("summary", "Emit CLI version and MIT license metadata")
                .field("args", Vec::<JsonValue>::new())
                .field(
                    "flags",
                    vec![flag_schema(
                        "--json",
                        "bool",
                        JsonValue::Bool(false),
                        None,
                        "Emit a single compact JSON object to stdout",
                    )],
                )
                .field("examples", vec![JsonValue::from("mmsim version --json")]),
        )
        .into_value()
}

fn build_rubber_band_sim_schema(entry: &SimEntry) -> JsonValue {
    let presets = vec![
        JsonObject::new()
            .field("id", "thin_stationery")
            .field("description", "Standard #16 yellow natural-latex stationery rubber band (125 mm x 1.6 mm x 1.1 mm)")
            .into_value(),
        JsonObject::new()
            .field("id", "thick_packaging")
            .field("description", "Heavy #64 wide natural-latex packaging rubber band (180 mm x 6.0 mm x 1.4 mm)")
            .into_value(),
        JsonObject::new()
            .field("id", "aged_stiff")
            .field("description", "Oxidized stiffer, more damped, lower-fracture-limit rubber band (125 mm, E=4.2 MPa)")
            .into_value(),
    ];

    let scenarios = vec![
        JsonObject::new()
            .field("id", "pluck")
            .field("description", "Stretched between two vertical cylindrical pins and plucked cleanly out-of-plane")
            .into_value(),
        JsonObject::new()
            .field("id", "pitch_drop")
            .field("description", "Low pre-stretch large-amplitude pluck exhibiting downward nonlinear pitch glide")
            .into_value(),
        JsonObject::new()
            .field("id", "floor_drop")
            .field("description", "Unpinned rubber band dropped under gravity onto the tabletop floor")
            .into_value(),
        JsonObject::new()
            .field("id", "twist_buckle")
            .field("description", "Pre-twisted closed ribbon buckling out of plane into a figure-8 plectoneme")
            .into_value(),
        JsonObject::new()
            .field("id", "snap_fracture")
            .field("description", "Pin pulled outward past break_stretch to trigger fracture crack and whipback")
            .into_value(),
    ];

    let parameters = vec![
        param_enum(
            "preset",
            "thin_stationery",
            &["thin_stationery", "thick_packaging", "aged_stiff"],
            &["thin", "stationery", "#16", "thick", "packaging", "#64", "aged", "stiff"],
            "Physical rubber band preset used as base defaults before individual overrides",
        ),
        param_enum(
            "scenario",
            "pluck",
            &["pluck", "pitch_drop", "floor_drop", "twist_buckle", "snap_fracture"],
            &[],
            "Physical excitation and boundary setup scenario",
        ),
        param_num("circumference_mm", "f64", "mm", JsonValue::Float(125.0), JsonValue::Float(50.0), JsonValue::Float(500.0), &["circumference_m"], "Unstretched closed-loop circumference"),
        param_num("width_mm", "f64", "mm", JsonValue::Float(1.6), JsonValue::Float(0.5), JsonValue::Float(15.0), &["width_m"], "Unstretched ribbon cross-section width"),
        param_num("thickness_mm", "f64", "mm", JsonValue::Float(1.1), JsonValue::Float(0.4), JsonValue::Float(6.0), &["thickness_m"], "Unstretched ribbon cross-section thickness"),
        param_num("span_mm", "f64", "mm", JsonValue::Float(115.0), JsonValue::Float(20.0), JsonValue::Float(450.0), &[], "Center-to-center distance between two anchor pins (derived from circumference_mm if omitted)"),
        param_num("pin_radius_mm", "f64", "mm", JsonValue::Float(4.0), JsonValue::Float(1.0), JsonValue::Float(25.0), &[], "Vertical cylindrical anchor pin radius"),
        param_num("pluck_mm", "f64", "mm", JsonValue::Float(10.0), JsonValue::Float(0.0), JsonValue::Float(60.0), &[], "Peak out-of-plane pluck displacement on the front span"),
        param_num("density", "f64", "kg/m^3", JsonValue::Float(940.0), JsonValue::Float(600.0), JsonValue::Float(2000.0), &[], "Bulk elastomer mass density"),
        param_num("youngs_modulus_mpa", "f64", "MPa", JsonValue::Float(1.6), JsonValue::Float(0.2), JsonValue::Float(20.0), &["youngs_modulus"], "Initial Young's modulus (alias youngs_modulus in Pa)"),
        param_num("viscosity", "f64", "Pa*s", JsonValue::Float(32.0), JsonValue::Float(0.0), JsonValue::Float(500.0), &[], "Kelvin-Voigt extensional viscosity eta"),
        param_num("poisson_ratio", "f64", "dimensionless", JsonValue::Float(0.49), JsonValue::Float(0.30), JsonValue::Float(0.499), &[], "Effective Poisson ratio controlling cross-section contraction"),
        param_num("break_stretch", "f64", "ratio", JsonValue::Float(5.2), JsonValue::Float(1.4), JsonValue::Float(9.0), &[], "Ultimate stretch ratio l/l0 at fracture"),
        param_num("node_count", "usize", "nodes", JsonValue::Int(64), JsonValue::Int(24), JsonValue::Int(96), &[], "Number of discrete Cosserat loop nodes"),
        param_num("friction_static", "f64", "dimensionless", JsonValue::Float(1.10), JsonValue::Float(0.0), JsonValue::Float(2.5), &[], "Static Coulomb friction coefficient against pins and tabletop"),
        param_num("friction_kinetic", "f64", "dimensionless", JsonValue::Float(0.85), JsonValue::Float(0.0), JsonValue::Float(2.5), &[], "Kinetic friction coefficient (must be <= friction_static)"),
        param_num("gravity", "f64", "m/s^2", JsonValue::Float(9.81), JsonValue::Float(0.0), JsonValue::Float(30.0), &[], "Gravitational acceleration along -Y"),
        param_num("air_drag_scale", "f64", "multiplier", JsonValue::Float(1.0), JsonValue::Float(0.0), JsonValue::Float(5.0), &[], "Aerodynamic drag multiplier (0.0 = vacuum)"),
        param_bool("self_collision", true, "Enable edge-to-edge ribbon self-collision"),
        param_bool("fracture_enabled", true, "Enable edge fracture when local stretch exceeds break_stretch"),
        param_num("min_substeps_per_sample", "u32", "substeps/sample", JsonValue::Int(1), JsonValue::Int(1), JsonValue::Int(8), &[], "Minimum physics substeps per audio sample (raised automatically by CFL guard)"),
        param_num("twist_turns", "f64", "turns", JsonValue::Float(4.0), JsonValue::Float(0.0), JsonValue::Float(12.0), &[], "Initial full axial twist turns for twist_buckle scenario"),
        param_num("drop_height_mm", "f64", "mm", JsonValue::Float(80.0), JsonValue::Float(5.0), JsonValue::Float(500.0), &[], "Initial release height above tabletop for floor_drop scenario"),
        param_num("pull_speed_m_s", "f64", "m/s", JsonValue::Float(0.25), JsonValue::Float(0.01), JsonValue::Float(2.0), &[], "Pin pull speed for snap_fracture scenario"),
    ];

    let mmcad_mapping = JsonObject::new()
        .field("supported_commands", vec![JsonValue::from("mmcad inspect --json"), JsonValue::from("mmcad eval --json")])
        .field(
            "size_sources_priority",
            vec![
                JsonValue::from("size_mm"),
                JsonValue::from("print_check.size_mm"),
                JsonValue::from("bbox_mm.size"),
                JsonValue::from("parts[0].size_mm"),
                JsonValue::from("dimensions_mm"),
            ],
        )
        .field("geometry_to_param_rule", "span_mm = clamp_range(max(size_mm[0], size_mm[1], size_mm[2]), 20.0..=450.0)")
        .field("override_precedence", vec![JsonValue::from("cli --param"), JsonValue::from("json params object"), JsonValue::from("mmcad geometry size_mm"), JsonValue::from("preset defaults")])
        .into_value();

    let physics_metrics = vec![
        metric_schema("initial_energy_j", "f64", "J", "Total mechanical energy right after excitation setup"),
        metric_schema("final_energy_j", "f64", "J", "Total mechanical energy at end of simulation"),
        metric_schema("min_energy_j", "f64", "J", "Minimum total mechanical energy observed"),
        metric_schema("max_energy_j", "f64", "J", "Maximum total mechanical energy observed"),
        metric_schema("energy_decay_ratio", "f64", "ratio", "final_energy_j / initial_energy_j"),
        metric_schema("energy_growth_ratio", "f64", "ratio", "max_energy_j / initial_energy_j"),
        metric_schema("peak_displacement_m", "f64", "m", "Maximum nodal displacement from initial post-settle pose"),
        metric_schema("peak_velocity_m_s", "f64", "m/s", "Maximum nodal linear velocity magnitude"),
        metric_schema("peak_tension_n", "f64", "N", "Maximum instantaneous axial tension across active edges"),
        metric_schema("mean_tension_n", "f64", "N", "Final mean axial tension across taut edges"),
        metric_schema("peak_stretch", "f64", "ratio", "Maximum axial stretch lambda = l / l0"),
        metric_schema("non_finite_state_count", "usize", "count", "Count of non-finite nodal/rotational state checks"),
        metric_schema("step_count", "usize", "samples", "Number of audio-rate simulation steps executed"),
        metric_schema("total_substeps", "u64", "substeps", "Total internal symplectic Velocity-Verlet + SO(3) substeps"),
        metric_schema("max_elastic_cfl", "f64", "dimensionless", "Peak Courant number across stretch, bending, twist, and shear modes"),
    ];

    let acoustics_metrics = vec![
        metric_schema("sample_rate_hz", "u32", "Hz", "Audio sample rate"),
        metric_schema("duration_s", "f64", "s", "Actual simulated audio duration"),
        metric_schema("sample_count", "usize", "samples", "Total mono PCM samples generated"),
        metric_schema("peak_amplitude", "f64", "normalized_pcm", "Peak |pcm| amplitude (bounded in [0, 1])"),
        metric_schema("peak_dbfs", "f64", "dBFS", "Peak level relative to digital full scale"),
        metric_schema("rms", "f64", "normalized_pcm", "Root-mean-square acoustic output"),
        metric_schema("rms_dbfs", "f64", "dBFS", "RMS level relative to digital full scale"),
        metric_schema("dc_offset", "f64", "normalized_pcm", "Arithmetic mean of audio samples"),
        metric_schema("clipping_samples", "usize", "samples", "Samples exceeding [-1.0, 1.0]"),
        metric_schema("non_finite_samples", "usize", "samples", "Non-finite NaN/Inf audio samples"),
        metric_schema("estimated_fundamental_hz", "f64", "Hz", "Dominant FFT spectral peak in [40, 2000] Hz"),
        metric_schema("theoretical_fundamental_hz", "f64", "Hz", "Continuum stretched half-span fundamental estimate"),
        metric_schema("spectral_centroid_hz", "f64", "Hz", "Power-weighted spectral centroid in [40, 8000] Hz"),
        metric_schema("high_freq_ratio", "f64", "ratio", "High-frequency (>750 Hz) to total [50..4000 Hz] spectral energy ratio"),
    ];

    let invariants = vec![
        invariant_schema("finite_physics_state", "non_finite_state_count == 0", "count", "All positions, velocities, quaternions, and angular velocities remain finite"),
        invariant_schema("finite_audio_samples", "non_finite_samples == 0", "samples", "All generated PCM samples remain finite"),
        invariant_schema("cfl_stability", "max_elastic_cfl < 0.95", "dimensionless", "Adaptive substepping keeps explicit Velocity-Verlet inside CFL bound"),
        invariant_schema("energy_passivity", "energy_growth_ratio <= max_energy_growth", "ratio", "Total mechanical energy does not spuriously blow up in passive runs"),
        invariant_schema("symplectic_energy_conservation", "max_rel_energy_drift < 0.005", "ratio", "Zero-damping Velocity-Verlet + DLM SO(3) conserves energy within 0.5%"),
        invariant_schema("acoustic_bounds", "clipping_samples == 0 && peak_amplitude <= 1.0", "normalized_pcm", "Audio output remains strictly bounded in [-1.0, 1.0]"),
        invariant_schema("acoustic_dc_offset", "|dc_offset| <= max_dc", "normalized_pcm", "Acoustic DC blocker keeps steady-state offset controlled"),
        invariant_schema("acoustic_audible_response", "rms >= min_rms", "normalized_pcm", "Non-zero excitation produces measurable acoustic output"),
        invariant_schema("tension_pitch_monotonicity", "f1(high_stretch) > 1.10 * f1(low_stretch)", "Hz", "Higher pin separation/tension raises emergent fundamental pitch"),
        invariant_schema("span_pitch_monotonicity", "f1(short_span) > 1.35 * f1(long_span)", "Hz", "Shorter rubber band circumference at matched stretch raises pitch"),
    ];

    let caps: Vec<JsonValue> = entry.capabilities.iter().map(|c| JsonValue::from(*c)).collect();
    JsonObject::new()
        .field("id", entry.id)
        .field("title", entry.title)
        .field("domain", entry.domain)
        .field("description", entry.description)
        .field("capabilities", caps)
        .field("path", entry.path)
        .field("default_duration_s", entry.default_duration_s)
        .field("default_sample_rate_hz", entry.default_sample_rate_hz)
        .field("presets", presets)
        .field("scenarios", scenarios)
        .field("parameters", parameters)
        .field("mmcad_mapping", mmcad_mapping)
        .field(
            "output_metrics",
            JsonObject::new()
                .field("physics", physics_metrics)
                .field("acoustics", acoustics_metrics),
        )
        .field("physical_invariants", invariants)
        .into_value()
}

/// Builds the full or simulation-focused JSON schema for `mmsim schema [sim] --json`.
pub fn build_schema_json(sim_filter: Option<&str>) -> Result<JsonValue, CliError> {
    let entries: Vec<&'static SimEntry> = match sim_filter {
        Some(sim_id) => vec![find_simulation(sim_id)?],
        None => SIMULATIONS.iter().collect(),
    };

    let sim_schemas: Vec<JsonValue> = entries
        .iter()
        .map(|e| match e.id {
            "rubber-band" => build_rubber_band_sim_schema(e),
            _ => sim_entry_to_json(e),
        })
        .collect();

    let exit_codes = JsonObject::new()
        .field("0", "Success / all verification checks passed")
        .field("1", "Usage/CLI argument error, unknown simulation, invalid parameter/JSON, I/O error, or build/runtime error")
        .field("2", "Physics conservation, numerical stability, or acoustic verification gate failure")
        .into_value();

    let global_flags = vec![flag_schema(
        "--json",
        "bool",
        JsonValue::Bool(false),
        None,
        "Emit exactly one valid compact JSON object to stdout for success and error paths; route logs to stderr",
    )];

    let mut root = JsonObject::new()
        .field("ok", true)
        .field("exit_code", 0)
        .field("tool", TOOL_NAME)
        .field("schema_version", SCHEMA_VERSION)
        .field("version", env!("CARGO_PKG_VERSION"))
        .field("license", LICENSE_ID)
        .field("repository", REPO_URL)
        .field("exit_codes", exit_codes)
        .field("global_flags", global_flags)
        .field("commands", build_commands_schema());

    if sim_filter.is_some()
        && let Some(focused) = sim_schemas.first()
    {
        root.push("simulation", focused.clone());
    }
    root.push("simulations", sim_schemas);

    Ok(root.into_value())
}

/// Formats human-readable schema summary for `mmsim schema [sim]`.
pub fn format_schema_human(sim_filter: Option<&str>) -> Result<String, CliError> {
    let entries: Vec<&'static SimEntry> = match sim_filter {
        Some(sim_id) => vec![find_simulation(sim_id)?],
        None => SIMULATIONS.iter().collect(),
    };
    let mut out = format!(
        "mmsim schema v{} (tool v{}, {} license)\nExit codes: 0=ok/pass, 1=usage/parameter/io/runtime error, 2=verification gate failure\nCommands: list, schema, run, verify, build-web, version\nSimulations:\n",
        SCHEMA_VERSION,
        env!("CARGO_PKG_VERSION"),
        LICENSE_ID
    );
    for e in entries {
        out.push_str(&format!(
            "  - {}: {} [{}] (default {:.2}s @ {} Hz)\n",
            e.id,
            e.title,
            e.capabilities.join(", "),
            e.default_duration_s,
            e.default_sample_rate_hz
        ));
    }
    out.push_str("Use `mmsim schema [sim] --json` for the complete parameter, unit, metric, and invariant specification.\n");
    Ok(out)
}
