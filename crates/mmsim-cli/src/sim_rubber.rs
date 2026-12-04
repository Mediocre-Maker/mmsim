//! Headless runner, parameter resolver (including `mmcad` JSON mapping),
//! and physical verification suite for the `rubber-band` simulation.

use std::collections::BTreeMap;
use std::f64::consts::PI;
use std::fs;
use std::path::Path;
use std::time::Instant;

use rubber_core::{
    BandParams, BandPreset, EnergyBreakdown, RubberSim, Vec3, encode_wav_i16_mono,
};

use crate::error::{CliError, TOOL_NAME};
use crate::fft::{AcousticAnalysis, analyze_acoustics};
use crate::json::{JsonObject, JsonValue, parse_json};

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ScenarioKind {
    Pluck,
    PitchDrop,
    FloorDrop,
    TwistBuckle,
    SnapFracture,
}

impl ScenarioKind {
    pub fn as_str(self) -> &'static str {
        match self {
            ScenarioKind::Pluck => "pluck",
            ScenarioKind::PitchDrop => "pitch_drop",
            ScenarioKind::FloorDrop => "floor_drop",
            ScenarioKind::TwistBuckle => "twist_buckle",
            ScenarioKind::SnapFracture => "snap_fracture",
        }
    }

    pub fn parse(raw: &str) -> Result<Self, CliError> {
        match raw.trim().to_ascii_lowercase().as_str() {
            "pluck" => Ok(ScenarioKind::Pluck),
            "pitch_drop" | "pitch-drop" => Ok(ScenarioKind::PitchDrop),
            "floor_drop" | "floor-drop" => Ok(ScenarioKind::FloorDrop),
            "twist_buckle" | "twist-buckle" | "plectoneme" => Ok(ScenarioKind::TwistBuckle),
            "snap_fracture" | "snap-fracture" | "fracture" => Ok(ScenarioKind::SnapFracture),
            _ => Err(CliError::invalid_parameter(format!(
                "invalid scenario '{raw}'; expected one of: pluck, pitch_drop, floor_drop, twist_buckle, snap_fracture"
            ))),
        }
    }
}

pub fn preset_to_str(preset: BandPreset) -> &'static str {
    match preset {
        BandPreset::ThinStationery => "thin_stationery",
        BandPreset::ThickPackaging => "thick_packaging",
        BandPreset::AgedStiff => "aged_stiff",
    }
}

pub fn parse_preset(raw: &str) -> Result<BandPreset, CliError> {
    match raw.trim().to_ascii_lowercase().as_str() {
        "thin_stationery" | "thin-stationery" | "thin" | "stationery" | "#16" => {
            Ok(BandPreset::ThinStationery)
        }
        "thick_packaging" | "thick-packaging" | "thick" | "packaging" | "#64" => {
            Ok(BandPreset::ThickPackaging)
        }
        "aged_stiff" | "aged-stiff" | "aged" | "stiff" => Ok(BandPreset::AgedStiff),
        _ => Err(CliError::invalid_parameter(format!(
            "invalid preset '{raw}'; expected one of: thin_stationery, thick_packaging, aged_stiff"
        ))),
    }
}

#[derive(Clone, Debug)]
pub struct MmcadGeometryMapping {
    pub source_field: String,
    pub size_mm: [f64; 3],
    pub unit_detected: Option<String>,
    pub mapped_span_mm: f64,
}

#[derive(Clone, Debug)]
pub struct ResolvedRubberConfig {
    pub preset: BandPreset,
    pub scenario: ScenarioKind,
    pub band: BandParams,
    pub span_mm: f64,
    pub pin_radius_mm: f64,
    pub pluck_mm: f64,
    pub twist_turns: f64,
    pub drop_height_mm: f64,
    pub pull_speed_m_s: f64,
    pub duration_s: f64,
    pub seed: u64,
    pub sources: Vec<String>,
    pub mmcad_geometry: Option<MmcadGeometryMapping>,
    pub explicit_overrides: BTreeMap<String, JsonValue>,
}

/// Execution options for `mmsim run rubber-band`.
#[derive(Clone, Debug)]
pub struct RunOptions {
    pub params_cli: Vec<(String, String)>,
    pub params_json: Option<String>,
    pub duration_s: Option<f64>,
    pub sample_rate: Option<u32>,
    pub seed: u64,
    pub out_wav: Option<String>,
    pub out_json: Option<String>,
    pub verify: bool,
}

/// Execution options for `mmsim verify rubber-band`.
#[derive(Clone, Debug)]
pub struct VerifyOptions {
    pub params_cli: Vec<(String, String)>,
    pub params_json: Option<String>,
    pub duration_s: f64,
    pub sample_rate: u32,
    pub seed: u64,
    pub max_dc: f64,
    pub min_rms: f64,
    pub max_energy_growth: f64,
    pub allow_blowup: bool,
}

#[derive(Clone, Debug)]
pub struct CheckResult {
    pub name: &'static str,
    pub pass: bool,
    pub measured: JsonValue,
    pub expected: String,
    pub unit: &'static str,
}

#[derive(Clone, Debug)]
pub struct PhysicsSummary {
    pub initial_energy_j: f64,
    pub final_energy_j: f64,
    pub min_energy_j: f64,
    pub max_energy_j: f64,
    pub energy_decay_ratio: f64,
    pub energy_growth_ratio: f64,
    pub peak_displacement_m: f64,
    pub peak_velocity_m_s: f64,
    pub peak_tension_n: f64,
    pub mean_tension_n: f64,
    pub peak_stretch: f64,
    pub non_finite_state_count: usize,
    pub step_count: usize,
    pub total_substeps: u64,
    pub substeps_per_sample: u32,
    pub physics_rate_hz: f64,
    pub max_elastic_cfl: f64,
    pub cfl_stable: bool,
    pub fracture_count: u32,
    pub is_broken: bool,
    pub max_self_contacts: usize,
    pub peak_dipole_pa: f64,
    pub peak_anchor_pa: f64,
    pub final_energy_breakdown: EnergyBreakdown,
    pub theoretical_fundamental_hz: f64,
}

#[derive(Clone, Debug)]
pub struct SimRunData {
    pub config: ResolvedRubberConfig,
    pub physics: PhysicsSummary,
    pub acoustics: AcousticAnalysis,
    pub pcm: Vec<f32>,
}

const MMCAD_ENVELOPE_KEYS: &[&str] = &[
    "ok",
    "exit_code",
    "tool",
    "command",
    "elapsed_ms",
    "parts",
    "print_check",
    "bbox_mm",
    "bbox",
    "size_mm",
    "dimensions_mm",
    "unit",
    "mesh",
    "volume_mm3",
    "manifold",
    "watertight",
    "vertices",
    "faces",
    "schema_version",
    "version",
    "params",
    "parameters",
    "diff",
    "tags",
    "name",
    "file",
    "path",
];

const KNOWN_SIM_PARAM_KEYS: &[&str] = &[
    "preset",
    "scenario",
    "circumference_mm",
    "circumference_m",
    "width_mm",
    "width_m",
    "thickness_mm",
    "thickness_m",
    "span_mm",
    "pin_radius_mm",
    "pluck_mm",
    "density",
    "youngs_modulus_mpa",
    "youngs_modulus",
    "viscosity",
    "poisson_ratio",
    "break_stretch",
    "node_count",
    "friction_static",
    "friction_kinetic",
    "gravity",
    "air_drag_scale",
    "self_collision",
    "fracture_enabled",
    "min_substeps_per_sample",
    "twist_turns",
    "drop_height_mm",
    "pull_speed_m_s",
];

fn is_known_sim_param(key: &str) -> bool {
    KNOWN_SIM_PARAM_KEYS.contains(&key)
}

fn is_mmcad_envelope_key(key: &str) -> bool {
    MMCAD_ENVELOPE_KEYS.contains(&key)
}

fn read_json_input(source: &str, stdin_text: &str) -> Result<JsonValue, CliError> {
    let raw = if source == "-" {
        stdin_text.to_owned()
    } else {
        fs::read_to_string(source).map_err(|e| {
            CliError::io(format!("failed to read --params-json file '{source}': {e}"))
        })?
    };

    let parsed = parse_json(&raw)
        .map_err(|e| CliError::invalid_json(format!("failed to parse JSON from '{source}': {e}")))?;

    if parsed.as_obj().is_none() {
        return Err(CliError::invalid_json(format!(
            "JSON input from '{source}' must be a JSON object"
        )));
    }
    Ok(parsed)
}

fn extract_vec3(val: &JsonValue) -> Option<[f64; 3]> {
    if let Some(arr) = val.as_array()
        && arr.len() >= 3
    {
        let x = arr[0].as_f64()?;
        let y = arr[1].as_f64()?;
        let z = arr[2].as_f64()?;
        return Some([x, y, z]);
    }
    if let Some(obj) = val.as_obj() {
        let get_axis = |k: &str| {
            obj.iter()
                .find(|(key, _)| key == k)
                .and_then(|(_, v)| v.as_f64())
        };
        let x = get_axis("x")?;
        let y = get_axis("y")?;
        let z = get_axis("z")?;
        return Some([x, y, z]);
    }
    None
}

fn unit_to_mm_scale(unit: Option<&str>) -> Result<f64, CliError> {
    match unit.map(|s| s.trim().to_ascii_lowercase()).as_deref() {
        None | Some("mm") | Some("millimeter") | Some("millimeters") => Ok(1.0),
        Some("cm") | Some("centimeter") | Some("centimeters") => Ok(10.0),
        Some("m") | Some("meter") | Some("meters") => Ok(1000.0),
        Some("in") | Some("inch") | Some("inches") => Ok(25.4),
        Some(other) => Err(CliError::invalid_parameter(format!(
            "unsupported geometry unit '{other}' in --params-json; expected mm, cm, m, or in"
        ))),
    }
}

fn extract_mmcad_geometry(root: &JsonValue) -> Result<Option<MmcadGeometryMapping>, CliError> {
    let unit_detected = root
        .get("unit")
        .and_then(JsonValue::as_str)
        .map(str::to_owned);
    let scale = unit_to_mm_scale(unit_detected.as_deref())?;

    let mut found: Option<(&str, [f64; 3])> = None;

    if let Some(v) = root.get("size_mm").and_then(extract_vec3) {
        found = Some(("size_mm", v));
    } else if let Some(v) = root
        .get("print_check")
        .and_then(|pc| pc.get("size_mm"))
        .and_then(extract_vec3)
    {
        found = Some(("print_check.size_mm", v));
    } else if let Some(bbox) = root.get("bbox_mm") {
        if let Some(v) = bbox.get("size").and_then(extract_vec3) {
            found = Some(("bbox_mm.size", v));
        } else if let (Some(min_v), Some(max_v)) = (
            bbox.get("min").and_then(extract_vec3),
            bbox.get("max").and_then(extract_vec3),
        ) {
            found = Some((
                "bbox_mm.max-min",
                [max_v[0] - min_v[0], max_v[1] - min_v[1], max_v[2] - min_v[2]],
            ));
        } else if let Some(v) = extract_vec3(bbox) {
            found = Some(("bbox_mm", v));
        }
    } else if let Some(parts) = root.get("parts").and_then(JsonValue::as_array)
        && let Some(first) = parts.first()
    {
        if let Some(v) = first.get("size_mm").and_then(extract_vec3) {
            found = Some(("parts[0].size_mm", v));
        } else if let Some(v) = first.get("size").and_then(extract_vec3) {
            found = Some((
                "parts[0].size",
                [v[0] * scale, v[1] * scale, v[2] * scale],
            ));
        } else if let Some(bbox) = first.get("bbox_mm")
            && let Some(v) = bbox.get("size").and_then(extract_vec3)
        {
            found = Some(("parts[0].bbox_mm.size", v));
        }
    } else if let Some(v) = root.get("dimensions_mm").and_then(extract_vec3) {
        found = Some(("dimensions_mm", v));
    }

    let Some((source_field, size_mm)) = found else {
        return Ok(None);
    };

    if !size_mm.iter().all(|x| x.is_finite() && *x > 0.0) {
        return Err(CliError::invalid_parameter(format!(
            "mmcad geometry field '{source_field}' must contain positive finite dimensions, got {:?}",
            size_mm
        )));
    }

    let longest_mm = size_mm[0].max(size_mm[1]).max(size_mm[2]);
    Ok(Some(MmcadGeometryMapping {
        source_field: source_field.to_owned(),
        size_mm,
        unit_detected,
        mapped_span_mm: longest_mm,
    }))
}

fn validate_range(name: &str, val: f64, min: f64, max: f64, unit: &str) -> Result<f64, CliError> {
    if !val.is_finite() || val < min || val > max {
        return Err(CliError::invalid_parameter(format!(
            "parameter '{name}' value {val} {unit} is out of valid range [{min}, {max}] {unit}"
        )));
    }
    Ok(val)
}

fn parse_f64_str(name: &str, raw: &str) -> Result<f64, CliError> {
    let v: f64 = raw.trim().parse().map_err(|_| {
        CliError::invalid_parameter(format!("parameter '{name}' expects a number, got '{raw}'"))
    })?;
    if !v.is_finite() {
        return Err(CliError::invalid_parameter(format!(
            "parameter '{name}' must be finite, got '{raw}'"
        )));
    }
    Ok(v)
}

fn parse_usize_str(name: &str, raw: &str) -> Result<usize, CliError> {
    raw.trim().parse::<usize>().map_err(|_| {
        CliError::invalid_parameter(format!(
            "parameter '{name}' expects a non-negative integer, got '{raw}'"
        ))
    })
}

fn parse_u32_str(name: &str, raw: &str) -> Result<u32, CliError> {
    raw.trim().parse::<u32>().map_err(|_| {
        CliError::invalid_parameter(format!(
            "parameter '{name}' expects a non-negative integer, got '{raw}'"
        ))
    })
}

fn parse_bool_str(name: &str, raw: &str) -> Result<bool, CliError> {
    match raw.trim().to_ascii_lowercase().as_str() {
        "true" | "1" | "yes" | "on" => Ok(true),
        "false" | "0" | "no" | "off" => Ok(false),
        _ => Err(CliError::invalid_parameter(format!(
            "parameter '{name}' expects a boolean (true/false), got '{raw}'"
        ))),
    }
}

fn json_as_f64(name: &str, v: &JsonValue) -> Result<f64, CliError> {
    v.as_f64().ok_or_else(|| {
        CliError::invalid_parameter(format!("parameter '{name}' expects a finite JSON number"))
    })
}

fn json_as_usize(name: &str, v: &JsonValue) -> Result<usize, CliError> {
    let i = v.as_u64().ok_or_else(|| {
        CliError::invalid_parameter(format!("parameter '{name}' expects a non-negative integer"))
    })?;
    usize::try_from(i).map_err(|_| {
        CliError::invalid_parameter(format!("parameter '{name}' integer value overflow"))
    })
}

fn json_as_u32(name: &str, v: &JsonValue) -> Result<u32, CliError> {
    let i = v.as_u64().ok_or_else(|| {
        CliError::invalid_parameter(format!("parameter '{name}' expects a non-negative integer"))
    })?;
    u32::try_from(i).map_err(|_| {
        CliError::invalid_parameter(format!("parameter '{name}' integer value overflow"))
    })
}

fn json_as_bool(name: &str, v: &JsonValue) -> Result<bool, CliError> {
    v.as_bool().ok_or_else(|| {
        CliError::invalid_parameter(format!("parameter '{name}' expects a JSON boolean"))
    })
}

#[derive(Default)]
struct WorkingFields {
    circumference_mm: Option<f64>,
    width_mm: Option<f64>,
    thickness_mm: Option<f64>,
    span_mm: Option<f64>,
    pin_radius_mm: Option<f64>,
    pluck_mm: Option<f64>,
    density: Option<f64>,
    youngs_modulus_mpa: Option<f64>,
    viscosity: Option<f64>,
    poisson_ratio: Option<f64>,
    break_stretch: Option<f64>,
    node_count: Option<usize>,
    friction_static: Option<f64>,
    friction_kinetic: Option<f64>,
    gravity: Option<f64>,
    air_drag_scale: Option<f64>,
    self_collision: Option<bool>,
    fracture_enabled: Option<bool>,
    min_substeps_per_sample: Option<u32>,
    twist_turns: Option<f64>,
    drop_height_mm: Option<f64>,
    pull_speed_m_s: Option<f64>,
}

impl WorkingFields {
    fn apply_json_entry(
        &mut self,
        key: &str,
        val: &JsonValue,
        overrides: &mut BTreeMap<String, JsonValue>,
    ) -> Result<(), CliError> {
        match key {
            "preset" | "scenario" => {
                // Already resolved first, but still validate type here
                let s = val.as_str().ok_or_else(|| {
                    CliError::invalid_parameter(format!("parameter '{key}' expects a string"))
                })?;
                if key == "preset" {
                    parse_preset(s)?;
                } else {
                    ScenarioKind::parse(s)?;
                }
                overrides.insert(key.to_owned(), JsonValue::Str(s.to_owned()));
            }
            "circumference_mm" => {
                let v = validate_range(key, json_as_f64(key, val)?, 50.0, 500.0, "mm")?;
                self.circumference_mm = Some(v);
                overrides.insert("circumference_mm".to_owned(), JsonValue::Float(v));
            }
            "circumference_m" => {
                let v = validate_range(key, json_as_f64(key, val)?, 0.05, 0.50, "m")?;
                self.circumference_mm = Some(v * 1000.0);
                overrides.insert("circumference_mm".to_owned(), JsonValue::Float(v * 1000.0));
            }
            "width_mm" => {
                let v = validate_range(key, json_as_f64(key, val)?, 0.5, 15.0, "mm")?;
                self.width_mm = Some(v);
                overrides.insert("width_mm".to_owned(), JsonValue::Float(v));
            }
            "width_m" => {
                let v = validate_range(key, json_as_f64(key, val)?, 0.0005, 0.015, "m")?;
                self.width_mm = Some(v * 1000.0);
                overrides.insert("width_mm".to_owned(), JsonValue::Float(v * 1000.0));
            }
            "thickness_mm" => {
                let v = validate_range(key, json_as_f64(key, val)?, 0.4, 6.0, "mm")?;
                self.thickness_mm = Some(v);
                overrides.insert("thickness_mm".to_owned(), JsonValue::Float(v));
            }
            "thickness_m" => {
                let v = validate_range(key, json_as_f64(key, val)?, 0.0004, 0.006, "m")?;
                self.thickness_mm = Some(v * 1000.0);
                overrides.insert("thickness_mm".to_owned(), JsonValue::Float(v * 1000.0));
            }
            "span_mm" => {
                let v = validate_range(key, json_as_f64(key, val)?, 20.0, 450.0, "mm")?;
                self.span_mm = Some(v);
                overrides.insert("span_mm".to_owned(), JsonValue::Float(v));
            }
            "pin_radius_mm" => {
                let v = validate_range(key, json_as_f64(key, val)?, 1.0, 25.0, "mm")?;
                self.pin_radius_mm = Some(v);
                overrides.insert("pin_radius_mm".to_owned(), JsonValue::Float(v));
            }
            "pluck_mm" => {
                let v = validate_range(key, json_as_f64(key, val)?, 0.0, 60.0, "mm")?;
                self.pluck_mm = Some(v);
                overrides.insert("pluck_mm".to_owned(), JsonValue::Float(v));
            }
            "density" => {
                let v = validate_range(key, json_as_f64(key, val)?, 600.0, 2000.0, "kg/m^3")?;
                self.density = Some(v);
                overrides.insert("density".to_owned(), JsonValue::Float(v));
            }
            "youngs_modulus_mpa" => {
                let v = validate_range(key, json_as_f64(key, val)?, 0.2, 20.0, "MPa")?;
                self.youngs_modulus_mpa = Some(v);
                overrides.insert("youngs_modulus_mpa".to_owned(), JsonValue::Float(v));
            }
            "youngs_modulus" => {
                let v = validate_range(key, json_as_f64(key, val)?, 0.2e6, 20.0e6, "Pa")?;
                self.youngs_modulus_mpa = Some(v / 1e6);
                overrides.insert("youngs_modulus_mpa".to_owned(), JsonValue::Float(v / 1e6));
            }
            "viscosity" => {
                let v = validate_range(key, json_as_f64(key, val)?, 0.0, 500.0, "Pa*s")?;
                self.viscosity = Some(v);
                overrides.insert("viscosity".to_owned(), JsonValue::Float(v));
            }
            "poisson_ratio" => {
                let v = validate_range(key, json_as_f64(key, val)?, 0.30, 0.499, "")?;
                self.poisson_ratio = Some(v);
                overrides.insert("poisson_ratio".to_owned(), JsonValue::Float(v));
            }
            "break_stretch" => {
                let v = validate_range(key, json_as_f64(key, val)?, 1.4, 9.0, "ratio")?;
                self.break_stretch = Some(v);
                overrides.insert("break_stretch".to_owned(), JsonValue::Float(v));
            }
            "node_count" => {
                let n = json_as_usize(key, val)?;
                if !(24..=96).contains(&n) {
                    return Err(CliError::invalid_parameter(format!(
                        "parameter 'node_count' value {n} is out of valid range [24, 96]"
                    )));
                }
                self.node_count = Some(n);
                overrides.insert("node_count".to_owned(), JsonValue::from(n));
            }
            "friction_static" => {
                let v = validate_range(key, json_as_f64(key, val)?, 0.0, 2.5, "")?;
                self.friction_static = Some(v);
                overrides.insert("friction_static".to_owned(), JsonValue::Float(v));
            }
            "friction_kinetic" => {
                let v = validate_range(key, json_as_f64(key, val)?, 0.0, 2.5, "")?;
                self.friction_kinetic = Some(v);
                overrides.insert("friction_kinetic".to_owned(), JsonValue::Float(v));
            }
            "gravity" => {
                let v = validate_range(key, json_as_f64(key, val)?, 0.0, 30.0, "m/s^2")?;
                self.gravity = Some(v);
                overrides.insert("gravity".to_owned(), JsonValue::Float(v));
            }
            "air_drag_scale" => {
                let v = validate_range(key, json_as_f64(key, val)?, 0.0, 5.0, "")?;
                self.air_drag_scale = Some(v);
                overrides.insert("air_drag_scale".to_owned(), JsonValue::Float(v));
            }
            "self_collision" => {
                let b = json_as_bool(key, val)?;
                self.self_collision = Some(b);
                overrides.insert("self_collision".to_owned(), JsonValue::Bool(b));
            }
            "fracture_enabled" => {
                let b = json_as_bool(key, val)?;
                self.fracture_enabled = Some(b);
                overrides.insert("fracture_enabled".to_owned(), JsonValue::Bool(b));
            }
            "min_substeps_per_sample" => {
                let s = json_as_u32(key, val)?;
                if !(1..=8).contains(&s) {
                    return Err(CliError::invalid_parameter(format!(
                        "parameter 'min_substeps_per_sample' value {s} is out of valid range [1, 8]"
                    )));
                }
                self.min_substeps_per_sample = Some(s);
                overrides.insert("min_substeps_per_sample".to_owned(), JsonValue::from(s));
            }
            "twist_turns" => {
                let v = validate_range(key, json_as_f64(key, val)?, 0.0, 12.0, "turns")?;
                self.twist_turns = Some(v);
                overrides.insert("twist_turns".to_owned(), JsonValue::Float(v));
            }
            "drop_height_mm" => {
                let v = validate_range(key, json_as_f64(key, val)?, 5.0, 500.0, "mm")?;
                self.drop_height_mm = Some(v);
                overrides.insert("drop_height_mm".to_owned(), JsonValue::Float(v));
            }
            "pull_speed_m_s" => {
                let v = validate_range(key, json_as_f64(key, val)?, 0.01, 2.0, "m/s")?;
                self.pull_speed_m_s = Some(v);
                overrides.insert("pull_speed_m_s".to_owned(), JsonValue::Float(v));
            }
            unknown => {
                return Err(CliError::invalid_parameter(format!(
                    "unknown parameter '{unknown}'; run `mmsim schema rubber-band --json` for valid parameters"
                )));
            }
        }
        Ok(())
    }

    fn apply_cli_entry(
        &mut self,
        key: &str,
        raw: &str,
        overrides: &mut BTreeMap<String, JsonValue>,
    ) -> Result<(), CliError> {
        let json_val = match key {
            "preset" | "scenario" => JsonValue::Str(raw.to_owned()),
            "node_count" => {
                let n = parse_usize_str(key, raw)?;
                JsonValue::from(n)
            }
            "min_substeps_per_sample" => {
                let s = parse_u32_str(key, raw)?;
                JsonValue::from(s)
            }
            "self_collision" | "fracture_enabled" => {
                let b = parse_bool_str(key, raw)?;
                JsonValue::Bool(b)
            }
            other if is_known_sim_param(other) => {
                let v = parse_f64_str(other, raw)?;
                JsonValue::Float(v)
            }
            unknown => {
                return Err(CliError::invalid_parameter(format!(
                    "unknown parameter '{unknown}'; run `mmsim schema rubber-band --json` for valid parameters"
                )));
            }
        };
        self.apply_json_entry(key, &json_val, overrides)
    }
}

/// Resolves preset, scenario, `--params-json` (direct or `mmcad`), and CLI `--param` flags.
pub fn resolve_rubber_config(
    params_cli: &[(String, String)],
    params_json: Option<&str>,
    duration_s: f64,
    sample_rate: u32,
    seed: u64,
    stdin_text: &str,
) -> Result<ResolvedRubberConfig, CliError> {
    if !duration_s.is_finite() || duration_s <= 0.0 || duration_s > 30.0 {
        return Err(CliError::invalid_parameter(format!(
            "duration {duration_s} s is out of valid range (0.0, 30.0] s"
        )));
    }
    if !(24_000..=192_000).contains(&sample_rate) {
        return Err(CliError::invalid_parameter(format!(
            "sample_rate {sample_rate} Hz is out of valid range [24000, 192000] Hz"
        )));
    }

    let json_root = match params_json {
        Some(src) => Some(read_json_input(src, stdin_text)?),
        None => None,
    };

    let mut sources = Vec::new();

    // 1. Resolve preset first (CLI > nested JSON params > top-level JSON > default)
    let mut preset = BandPreset::ThinStationery;
    if let Some(root) = &json_root {
        if let Some(v) = root.get("preset") {
            let s = v.as_str().ok_or_else(|| {
                CliError::invalid_parameter("JSON field 'preset' must be a string")
            })?;
            preset = parse_preset(s)?;
        }
        for container_key in ["params", "parameters"] {
            if let Some(sub) = root.get(container_key) {
                if sub.as_obj().is_none() {
                    return Err(CliError::invalid_parameter(format!(
                        "JSON field '{container_key}' must be an object"
                    )));
                }
                if let Some(v) = sub.get("preset") {
                    let s = v.as_str().ok_or_else(|| {
                        CliError::invalid_parameter("JSON field 'params.preset' must be a string")
                    })?;
                    preset = parse_preset(s)?;
                }
            }
        }
    }
    for (k, v) in params_cli {
        if k == "preset" {
            preset = parse_preset(v)?;
        }
    }
    sources.push(format!("preset:{}", preset_to_str(preset)));

    // 2. Resolve scenario (CLI > nested JSON params > top-level JSON > default)
    let mut scenario = ScenarioKind::Pluck;
    if let Some(root) = &json_root {
        if let Some(v) = root.get("scenario") {
            let s = v.as_str().ok_or_else(|| {
                CliError::invalid_parameter("JSON field 'scenario' must be a string")
            })?;
            scenario = ScenarioKind::parse(s)?;
        }
        for container_key in ["params", "parameters"] {
            if let Some(sub) = root.get(container_key)
                && let Some(v) = sub.get("scenario")
            {
                let s = v.as_str().ok_or_else(|| {
                    CliError::invalid_parameter("JSON field 'params.scenario' must be a string")
                })?;
                scenario = ScenarioKind::parse(s)?;
            }
        }
    }
    for (k, v) in params_cli {
        if k == "scenario" {
            scenario = ScenarioKind::parse(v)?;
        }
    }
    sources.push(format!("scenario:{}", scenario.as_str()));

    let mut working = WorkingFields::default();
    let mut overrides = BTreeMap::new();
    let mut mmcad_geometry: Option<MmcadGeometryMapping> = None;

    // 3. Apply --params-json (geometry mapping -> nested params -> top-level params)
    if let (Some(src), Some(root)) = (params_json, &json_root) {
        sources.push(format!("params_json:{src}"));
        let obj = root.as_obj().ok_or_else(|| {
            CliError::invalid_json("params JSON root must be an object")
        })?;

        let is_envelope = obj.iter().any(|(k, _)| {
            matches!(
                k.as_str(),
                "size_mm"
                    | "bbox_mm"
                    | "parts"
                    | "print_check"
                    | "tool"
                    | "params"
                    | "parameters"
                    | "mesh"
                    | "dimensions_mm"
            )
        });

        if let Some(mapping) = extract_mmcad_geometry(root)? {
            sources.push(format!("mmcad_geometry:{}", mapping.source_field));
            working.span_mm = Some(mapping.mapped_span_mm);
            mmcad_geometry = Some(mapping);
        }

        if is_envelope {
            for (k, v) in obj {
                if is_known_sim_param(k) {
                    working.apply_json_entry(k, v, &mut overrides)?;
                } else if !is_mmcad_envelope_key(k) {
                    return Err(CliError::invalid_parameter(format!(
                        "unknown parameter '{k}' in --params-json"
                    )));
                }
            }
            for container_key in ["params", "parameters"] {
                if let Some(sub) = root.get(container_key) {
                    let sub_obj = sub.as_obj().ok_or_else(|| {
                        CliError::invalid_parameter(format!(
                            "JSON field '{container_key}' must be an object"
                        ))
                    })?;
                    for (k, v) in sub_obj {
                        working.apply_json_entry(k, v, &mut overrides)?;
                    }
                }
            }
        } else {
            for (k, v) in obj {
                working.apply_json_entry(k, v, &mut overrides)?;
            }
        }
    }

    // 4. Apply CLI --param key=value overrides (highest precedence)
    if !params_cli.is_empty() {
        sources.push("cli:--param".to_owned());
    }
    for (k, v) in params_cli {
        working.apply_cli_entry(k, v, &mut overrides)?;
    }

    // Validate mapped span_mm if it was supplied via mmcad geometry and not overridden
    let mut band = BandParams::from_preset(preset);
    if let Some(c) = working.circumference_mm {
        band.circumference = c * 1e-3;
    }
    if let Some(w) = working.width_mm {
        band.width = w * 1e-3;
    }
    if let Some(t) = working.thickness_mm {
        band.thickness = t * 1e-3;
    }
    if let Some(d) = working.density {
        band.density = d;
    }
    if let Some(e) = working.youngs_modulus_mpa {
        band.youngs_modulus = e * 1e6;
    }
    if let Some(v) = working.viscosity {
        band.viscosity = v;
    }
    if let Some(p) = working.poisson_ratio {
        band.poisson_ratio = p;
    }
    if let Some(b) = working.break_stretch {
        band.break_stretch = b;
    }
    if let Some(n) = working.node_count {
        band.node_count = n;
    }
    if let Some(fs) = working.friction_static {
        band.friction_static = fs;
    }
    if let Some(fk) = working.friction_kinetic {
        band.friction_kinetic = fk;
    }
    if band.friction_kinetic > band.friction_static {
        return Err(CliError::invalid_parameter(format!(
            "friction_kinetic ({}) cannot exceed friction_static ({})",
            band.friction_kinetic, band.friction_static
        )));
    }
    if let Some(g) = working.gravity {
        band.gravity = g;
    } else if scenario == ScenarioKind::TwistBuckle {
        band.gravity = 0.0;
    }
    if let Some(ad) = working.air_drag_scale {
        band.air_drag_scale = ad;
    }
    if let Some(sc) = working.self_collision {
        band.self_collision = sc;
    }
    if let Some(fe) = working.fracture_enabled {
        band.fracture_enabled = fe;
    }
    if let Some(ms) = working.min_substeps_per_sample {
        band.min_substeps_per_sample = ms;
    }
    band.sample_rate = sample_rate;

    let circumference_mm = band.circumference * 1e3;
    let default_span_mm = match scenario {
        ScenarioKind::PitchDrop => (0.448 * circumference_mm).clamp(20.0, 450.0),
        _ => (0.92 * circumference_mm).clamp(20.0, 450.0),
    };
    let span_mm = match working.span_mm {
        Some(s) => validate_range("span_mm", s, 20.0, 450.0, "mm")?,
        None => default_span_mm,
    };

    let pin_radius_mm = working.pin_radius_mm.unwrap_or(4.0);
    let default_pluck_mm = match scenario {
        ScenarioKind::PitchDrop => 22.0,
        _ => 10.0,
    };
    let pluck_mm = working.pluck_mm.unwrap_or(default_pluck_mm);
    let twist_turns = working.twist_turns.unwrap_or(4.0);
    let drop_height_mm = working.drop_height_mm.unwrap_or(80.0);
    let pull_speed_m_s = working.pull_speed_m_s.unwrap_or(0.25);

    Ok(ResolvedRubberConfig {
        preset,
        scenario,
        band,
        span_mm,
        pin_radius_mm,
        pluck_mm,
        twist_turns,
        drop_height_mm,
        pull_speed_m_s,
        duration_s,
        seed,
        sources,
        mmcad_geometry,
        explicit_overrides: overrides,
    })
}

fn splitmix64(x: &mut u64) -> f64 {
    *x = x.wrapping_add(0x9E37_79B9_7F4A_7C15);
    let mut z = *x;
    z = (z ^ (z >> 30)).wrapping_mul(0xBF58_476D_1CE4_E5B9);
    z = (z ^ (z >> 27)).wrapping_mul(0x94D0_49BB_1331_11EB);
    z ^= z >> 31;
    // Map to [-1.0, 1.0]
    let unit = (z >> 11) as f64 / ((1u64 << 53) as f64);
    2.0 * unit - 1.0
}

fn setup_rubber_sim(cfg: &ResolvedRubberConfig) -> (RubberSim, [Vec3; rubber_core::MAX_NODES]) {
    let mut sim = RubberSim::new(cfg.band);
    let sr = f64::from(cfg.band.sample_rate);
    let span_m = cfg.span_mm * 1e-3;
    let pin_r_m = cfg.pin_radius_mm * 1e-3;
    let pluck_m = cfg.pluck_mm * 1e-3;

    match cfg.scenario {
        ScenarioKind::Pluck | ScenarioKind::PitchDrop => {
            let band_y = (pluck_m + 0.010).max(0.015);
            let pin_h = band_y + pluck_m + 0.025;
            sim.setup_two_pin_stretch(span_m, pin_r_m, pin_h, band_y);
            let settle_steps = ((0.020 * sr).round() as usize).clamp(240, 1920);
            for _ in 0..settle_steps {
                sim.step_sample();
            }
            sim.acoustics.reset();
            let rest_pos = sim.pos;
            if pluck_m > 0.0 {
                let n = sim.node_count();
                let start_node = (n / 24).max(1);
                let end_node = (n / 2)
                    .saturating_sub((n / 16).max(2))
                    .max(start_node + 3)
                    .min(n - 1);
                sim.displace_span_for_pluck(start_node, end_node, Vec3::new(0.0, pluck_m, 0.0));
            }
            (sim, rest_pos)
        }
        ScenarioKind::FloorDrop => {
            sim.clear_pins();
            sim.reset_circle(Vec3::new(0.0, cfg.drop_height_mm * 1e-3, 0.0), false);
            let rest_pos = sim.pos;
            (sim, rest_pos)
        }
        ScenarioKind::TwistBuckle => {
            sim.clear_pins();
            sim.floor_enabled = false;
            sim.reset_twisted_circle(Vec3::ZERO, true, cfg.twist_turns, 0.0003);
            let rest_pos = sim.pos;
            (sim, rest_pos)
        }
        ScenarioKind::SnapFracture => {
            sim.setup_two_pin_stretch(span_m, pin_r_m, 0.036, 0.015);
            let settle_steps = ((0.020 * sr).round() as usize).clamp(240, 1920);
            for _ in 0..settle_steps {
                sim.step_sample();
            }
            sim.acoustics.reset();
            let rest_pos = sim.pos;
            (sim, rest_pos)
        }
    }
}

/// Executes a configured `rubber-band` simulation headlessly and collects telemetry + audio.
pub fn execute_rubber_sim(cfg: &ResolvedRubberConfig) -> SimRunData {
    let (mut sim, rest_pos) = setup_rubber_sim(cfg);

    if cfg.seed != 0 {
        let mut rng = cfg.seed;
        for i in 0..sim.node_count() {
            let jitter = 1e-6 * splitmix64(&mut rng);
            sim.pos[i].y += jitter;
        }
        sim.invalidate_forces();
    }

    let sr = cfg.band.sample_rate;
    let sr_f64 = f64::from(sr);
    let total_samples = ((cfg.duration_s * sr_f64).round().max(1.0)) as usize;
    let monitor_stride = (sr as usize / 200).max(1);
    let dt_sample = 1.0 / sr_f64;

    let initial_energy = sim.energy_breakdown().total();
    let mut min_energy = initial_energy;
    let mut max_energy = initial_energy;
    let mut peak_displacement = 0.0f64;
    let mut peak_velocity = 0.0f64;
    let mut peak_tension = 0.0f64;
    let mut peak_stretch = 1.0f64;
    let mut max_self_contacts = 0usize;
    let mut non_finite_state_count = if sim.is_finite() { 0 } else { 1 };
    let mut peak_dipole_pa = 0.0f64;
    let mut peak_anchor_pa = 0.0f64;
    let mut max_elastic_cfl = sim.current_cfl().max_elastic_cfl;

    let mut pcm = Vec::with_capacity(total_samples);
    let mut snap = rubber_core::RenderSnapshot::default();
    sim.write_snapshot(&mut snap);
    let mut theoretical_f1 = f64::from(snap.estimated_freq_hz);

    for idx in 0..total_samples {
        if cfg.scenario == ScenarioKind::SnapFracture {
            if !sim.is_broken() {
                let target = sim.pins[1].base + Vec3::new(cfg.pull_speed_m_s * dt_sample, 0.0, 0.0);
                sim.move_pin(1, target, dt_sample);
            } else {
                sim.pins[1].velocity = Vec3::ZERO;
            }
        }

        let s = sim.step_sample();
        pcm.push(s);

        peak_dipole_pa = peak_dipole_pa.max(sim.last_acoustic.dipole_pa.abs());
        peak_anchor_pa = peak_anchor_pa.max(sim.last_acoustic.anchor_pa.abs());
        max_self_contacts = max_self_contacts.max(sim.last_self_contacts);

        if idx % monitor_stride == 0 || idx + 1 == total_samples {
            if !sim.is_finite() {
                non_finite_state_count += 1;
            }
            let e = sim.energy_breakdown().total();
            if e.is_finite() {
                min_energy = min_energy.min(e);
                max_energy = max_energy.max(e);
            } else {
                non_finite_state_count += 1;
            }
            for i in 0..sim.node_count() {
                let disp = (sim.pos[i] - rest_pos[i]).length();
                let vel = sim.vel[i].length();
                if disp.is_finite() {
                    peak_displacement = peak_displacement.max(disp);
                }
                if vel.is_finite() {
                    peak_velocity = peak_velocity.max(vel);
                }
            }
            sim.write_snapshot(&mut snap);
            peak_tension = peak_tension.max(f64::from(snap.max_tension_n));
            peak_stretch = peak_stretch.max(f64::from(snap.max_stretch));
            if theoretical_f1 <= 0.0 && snap.estimated_freq_hz > 0.0 {
                theoretical_f1 = f64::from(snap.estimated_freq_hz);
            }
            let cfl_now = sim.current_cfl();
            if cfl_now.max_elastic_cfl.is_finite() {
                max_elastic_cfl = max_elastic_cfl.max(cfl_now.max_elastic_cfl);
            }
        }
    }

    let final_eb = sim.energy_breakdown();
    let final_energy = final_eb.total();
    let final_cfl = sim.current_cfl();
    sim.write_snapshot(&mut snap);

    let energy_decay_ratio = if initial_energy > 1e-12 {
        final_energy / initial_energy
    } else {
        1.0
    };
    let energy_growth_ratio = if initial_energy > 1e-4 {
        max_energy / initial_energy
    } else if max_energy <= 1e-4 {
        1.0
    } else {
        max_energy / 1e-4
    };

    let acoustics = analyze_acoustics(&pcm, sr);

    let physics = PhysicsSummary {
        initial_energy_j: initial_energy,
        final_energy_j: final_energy,
        min_energy_j: min_energy,
        max_energy_j: max_energy,
        energy_decay_ratio,
        energy_growth_ratio,
        peak_displacement_m: peak_displacement,
        peak_velocity_m_s: peak_velocity,
        peak_tension_n: peak_tension,
        mean_tension_n: f64::from(snap.mean_tension_n),
        peak_stretch,
        non_finite_state_count,
        step_count: total_samples,
        total_substeps: sim.total_substeps,
        substeps_per_sample: final_cfl.substeps_per_sample,
        physics_rate_hz: final_cfl.physics_rate_hz,
        max_elastic_cfl,
        cfl_stable: max_elastic_cfl < 0.95 && non_finite_state_count == 0,
        fracture_count: sim.fracture_count,
        is_broken: sim.is_broken(),
        max_self_contacts,
        peak_dipole_pa,
        peak_anchor_pa,
        final_energy_breakdown: final_eb,
        theoretical_fundamental_hz: theoretical_f1,
    };

    SimRunData {
        config: cfg.clone(),
        physics,
        acoustics,
        pcm,
    }
}

fn check_symplectic_energy_drift(band: BandParams) -> (f64, bool) {
    let mut p = band;
    p.viscosity = 0.0;
    p.air_drag_scale = 0.0;
    p.gravity = 0.0;
    p.self_collision = false;
    p.fracture_enabled = false;
    p.min_substeps_per_sample = p.min_substeps_per_sample.max(2);

    let mut sim = RubberSim::new(p);
    sim.floor_enabled = false;
    sim.reset_twisted_circle(Vec3::ZERO, false, 0.0, 0.001);

    let n = sim.node_count();
    let d_theta = 2.0 * PI / (n as f64);
    let radius = sim.derived().l0 / (2.0 * (0.5 * d_theta).sin());
    // Scale angular spin so centrifugal stretch stays cleanly in the taut Gent regime (~1.25)
    let spin_omega = (0.30 * p.youngs_modulus / p.density).sqrt() / radius;

    for i in 0..n {
        let theta = 2.0 * PI * (i as f64) / (n as f64);
        sim.pos[i].x *= 1.30;
        sim.pos[i].z *= 1.22;
        sim.pos[i].y += 0.0015 * (2.0 * theta).cos();
        let pos_i = sim.pos[i];
        let v_spin = Vec3::new(0.0, spin_omega, 0.0).cross(pos_i);
        sim.vel[i] =
            v_spin + Vec3::new(0.12 * theta.sin(), 0.25 * (2.0 * theta).sin(), -0.10 * theta.cos());
        sim.ang_vel[i] = Vec3::new(
            2.0 * theta.cos(),
            spin_omega + 2.0 * theta.sin(),
            4.0 * (2.0 * theta).sin(),
        );
    }
    sim.invalidate_forces();
    sim.step_sample();

    let e0 = sim.energy_breakdown().total();
    if !e0.is_finite() || e0 <= 1e-9 {
        return (f64::NAN, false);
    }

    let steps = (p.sample_rate / 10).max(2_400) as usize;
    let mut max_rel_err = 0.0f64;
    for k in 0..steps {
        sim.step_sample();
        if k % 240 == 0 || k + 1 == steps {
            let e = sim.energy_breakdown().total();
            if !e.is_finite() {
                return (f64::NAN, false);
            }
            max_rel_err = max_rel_err.max((e - e0).abs() / e0);
        }
    }
    (max_rel_err, sim.is_finite() && max_rel_err < 0.005)
}

fn measure_pluck_fundamental(mut band: BandParams, span_m: f64) -> f64 {
    band.fracture_enabled = false;
    let mut sim = RubberSim::new(band);
    let pin_r = 0.004;
    sim.setup_two_pin_stretch(span_m, pin_r, 0.036, 0.015);
    let settle = (band.sample_rate / 50).clamp(240, 960);
    for _ in 0..settle {
        sim.step_sample();
    }
    sim.acoustics.reset();
    let n = sim.node_count();
    let start = (n / 24).max(1);
    let end = (n / 2).saturating_sub((n / 16).max(2)).max(start + 3).min(n - 1);
    sim.displace_span_for_pluck(start, end, Vec3::new(0.0, 0.007, 0.0));

    let len = (band.sample_rate / 4).max(8_000) as usize;
    let mut pcm = vec![0.0f32; len];
    sim.step_block(&mut pcm);
    analyze_acoustics(&pcm, band.sample_rate).estimated_fundamental_hz
}

fn span_for_target_stretch(circumference_m: f64, thickness_m: f64, pin_r_m: f64, target_lam: f64) -> f64 {
    let r_wrap = pin_r_m + 0.52 * thickness_m;
    let arc_perim = 2.0 * PI * r_wrap;
    let target_perim = target_lam * circumference_m;
    (0.5 * (target_perim - arc_perim)).clamp(0.020, 0.450)
}

/// Evaluates all physical conservation, numerical stability, acoustic sanity, and pitch monotonicity checks.
pub fn evaluate_verification(
    data: &SimRunData,
    max_dc: f64,
    min_rms: f64,
    max_energy_growth: f64,
    allow_blowup: bool,
) -> (Vec<CheckResult>, Vec<(String, String)>, bool) {
    let mut checks = Vec::new();
    let mut violations = Vec::new();

    let mut push_check = |name: &'static str,
                          pass: bool,
                          measured: JsonValue,
                          expected: String,
                          unit: &'static str,
                          violation_msg: String| {
        if !pass {
            violations.push((name.to_owned(), violation_msg));
        }
        checks.push(CheckResult {
            name,
            pass,
            measured,
            expected,
            unit,
        });
    };

    // 1. Finite physics state
    let finite_state_ok = data.physics.non_finite_state_count == 0;
    push_check(
        "finite_physics_state",
        finite_state_ok,
        JsonValue::from(data.physics.non_finite_state_count),
        "== 0".to_owned(),
        "count",
        format!(
            "detected {} non-finite physics state samples",
            data.physics.non_finite_state_count
        ),
    );

    // 2. Finite audio samples
    let finite_audio_ok = data.acoustics.non_finite_samples == 0;
    push_check(
        "finite_audio_samples",
        finite_audio_ok,
        JsonValue::from(data.acoustics.non_finite_samples),
        "== 0".to_owned(),
        "samples",
        format!(
            "detected {} non-finite PCM audio samples",
            data.acoustics.non_finite_samples
        ),
    );

    // 3. CFL numerical stability
    let cfl_ok = data.physics.max_elastic_cfl.is_finite() && data.physics.max_elastic_cfl < 0.95;
    push_check(
        "cfl_stability",
        cfl_ok,
        JsonValue::Float(data.physics.max_elastic_cfl),
        "< 0.95".to_owned(),
        "dimensionless",
        format!(
            "peak elastic Courant number {:.4} exceeded stability threshold 0.95",
            data.physics.max_elastic_cfl
        ),
    );

    // 4. Energy passivity / boundedness
    let energy_finite = data.physics.max_energy_j.is_finite()
        && data.physics.final_energy_j.is_finite()
        && data.physics.energy_growth_ratio.is_finite();
    let energy_ok = if allow_blowup {
        true
    } else {
        energy_finite && data.physics.energy_growth_ratio <= max_energy_growth
    };
    let expected_energy = if allow_blowup {
        "waived (--allow-blowup)".to_owned()
    } else {
        format!("<= {max_energy_growth}")
    };
    push_check(
        "energy_passivity",
        energy_ok,
        JsonValue::Float(data.physics.energy_growth_ratio),
        expected_energy,
        "ratio",
        format!(
            "energy growth ratio {:.4} exceeded maximum {:.4}",
            data.physics.energy_growth_ratio, max_energy_growth
        ),
    );

    // 5. Symplectic Velocity-Verlet + DLM SO(3) zero-damping conservation check
    let (symp_drift, symp_ok) = check_symplectic_energy_drift(data.config.band);
    push_check(
        "symplectic_energy_conservation",
        symp_ok,
        JsonValue::Float(symp_drift),
        "< 0.005".to_owned(),
        "ratio",
        format!(
            "symplectic zero-damping energy drift {:.6} exceeded 0.005",
            symp_drift
        ),
    );

    // 6. Acoustic amplitude bounds (zero clipping)
    let bounds_ok = data.acoustics.clipping_samples == 0
        && data.acoustics.peak_amplitude.is_finite()
        && data.acoustics.peak_amplitude <= 1.0;
    push_check(
        "acoustic_bounds",
        bounds_ok,
        JsonValue::Float(data.acoustics.peak_amplitude),
        "<= 1.0 (0 clipped)".to_owned(),
        "normalized_pcm",
        format!(
            "acoustic peak {:.4} with {} clipped samples exceeded [-1.0, 1.0]",
            data.acoustics.peak_amplitude, data.acoustics.clipping_samples
        ),
    );

    // 7. DC offset check
    let abs_dc = data.acoustics.dc_offset.abs();
    let dc_ok = abs_dc.is_finite() && abs_dc <= max_dc;
    push_check(
        "acoustic_dc_offset",
        dc_ok,
        JsonValue::Float(abs_dc),
        format!("<= {max_dc}"),
        "normalized_pcm",
        format!("absolute DC offset {:.6} exceeded max_dc {:.6}", abs_dc, max_dc),
    );

    // 8. Audible RMS check
    let rms_ok = data.acoustics.rms.is_finite() && data.acoustics.rms >= min_rms;
    push_check(
        "acoustic_audible_response",
        rms_ok,
        JsonValue::Float(data.acoustics.rms),
        format!(">= {min_rms}"),
        "normalized_pcm",
        format!(
            "acoustic RMS {:.6} below minimum required {:.6}",
            data.acoustics.rms, min_rms
        ),
    );

    // 9. Tension -> pitch monotonicity
    let base = data.config.band;
    let lam_low = 1.25_f64.min(0.60 * base.break_stretch).max(1.08);
    let lam_high = (lam_low + 0.75).min(0.82 * base.break_stretch).max(lam_low + 0.25);
    let span_low = span_for_target_stretch(base.circumference, base.thickness, 0.004, lam_low);
    let span_high = span_for_target_stretch(base.circumference, base.thickness, 0.004, lam_high);
    let f_low = measure_pluck_fundamental(base, span_low);
    let f_high = measure_pluck_fundamental(base, span_high);
    let tension_ratio = if f_low > 1e-6 { f_high / f_low } else { 0.0 };
    let tension_ok = f_low > 20.0 && f_high > f_low * 1.10;
    push_check(
        "tension_pitch_monotonicity",
        tension_ok,
        JsonObject::new()
            .field("f_low_hz", f_low)
            .field("f_high_hz", f_high)
            .field("ratio", tension_ratio)
            .into_value(),
        "f_high_hz > 1.10 * f_low_hz".to_owned(),
        "Hz",
        format!(
            "higher stretch did not raise fundamental pitch sufficiently: low={f_low:.2} Hz, high={f_high:.2} Hz"
        ),
    );

    // 10. Span (circumference) -> pitch monotonicity
    let matched_lam = 1.85_f64.min(0.75 * base.break_stretch).max(1.25);
    let mut long_band = base;
    long_band.circumference = 0.160;
    let mut short_band = base;
    short_band.circumference = 0.090;
    let long_span = span_for_target_stretch(long_band.circumference, long_band.thickness, 0.004, matched_lam);
    let short_span = span_for_target_stretch(short_band.circumference, short_band.thickness, 0.004, matched_lam);
    let f_long = measure_pluck_fundamental(long_band, long_span);
    let f_short = measure_pluck_fundamental(short_band, short_span);
    let span_ratio = if f_long > 1e-6 { f_short / f_long } else { 0.0 };
    let span_ok = f_long > 20.0 && f_short > f_long * 1.35;
    push_check(
        "span_pitch_monotonicity",
        span_ok,
        JsonObject::new()
            .field("f_long_hz", f_long)
            .field("f_short_hz", f_short)
            .field("ratio", span_ratio)
            .into_value(),
        "f_short_hz > 1.35 * f_long_hz".to_owned(),
        "Hz",
        format!(
            "shorter circumference did not raise fundamental pitch sufficiently: long={f_long:.2} Hz, short={f_short:.2} Hz"
        ),
    );

    let all_pass = violations.is_empty();
    (checks, violations, all_pass)
}

pub fn resolved_params_to_json(cfg: &ResolvedRubberConfig) -> JsonValue {
    JsonObject::new()
        .field("preset", preset_to_str(cfg.preset))
        .field("scenario", cfg.scenario.as_str())
        .field("circumference_mm", cfg.band.circumference * 1e3)
        .field("width_mm", cfg.band.width * 1e3)
        .field("thickness_mm", cfg.band.thickness * 1e3)
        .field("span_mm", cfg.span_mm)
        .field("pin_radius_mm", cfg.pin_radius_mm)
        .field("pluck_mm", cfg.pluck_mm)
        .field("density_kg_m3", cfg.band.density)
        .field("youngs_modulus_mpa", cfg.band.youngs_modulus / 1e6)
        .field("viscosity_pa_s", cfg.band.viscosity)
        .field("poisson_ratio", cfg.band.poisson_ratio)
        .field("break_stretch", cfg.band.break_stretch)
        .field("node_count", cfg.band.node_count)
        .field("friction_static", cfg.band.friction_static)
        .field("friction_kinetic", cfg.band.friction_kinetic)
        .field("gravity_m_s2", cfg.band.gravity)
        .field("air_drag_scale", cfg.band.air_drag_scale)
        .field("self_collision", cfg.band.self_collision)
        .field("fracture_enabled", cfg.band.fracture_enabled)
        .field("sample_rate_hz", cfg.band.sample_rate)
        .field("min_substeps_per_sample", cfg.band.min_substeps_per_sample)
        .field("duration_s", cfg.duration_s)
        .field("seed", cfg.seed)
        .field("twist_turns", cfg.twist_turns)
        .field("drop_height_mm", cfg.drop_height_mm)
        .field("pull_speed_m_s", cfg.pull_speed_m_s)
        .into_value()
}

fn param_resolution_to_json(cfg: &ResolvedRubberConfig) -> JsonValue {
    let sources: Vec<JsonValue> = cfg.sources.iter().map(|s| JsonValue::from(s.as_str())).collect();
    let mmcad_val = match &cfg.mmcad_geometry {
        Some(m) => {
            let mut obj = JsonObject::new()
                .field("source_field", m.source_field.as_str())
                .field(
                    "size_mm",
                    vec![
                        JsonValue::Float(m.size_mm[0]),
                        JsonValue::Float(m.size_mm[1]),
                        JsonValue::Float(m.size_mm[2]),
                    ],
                )
                .field(
                    "mapped_params",
                    JsonObject::new().field("span_mm", m.mapped_span_mm),
                );
            if let Some(u) = &m.unit_detected {
                obj.push("unit", u.as_str());
            }
            obj.into_value()
        }
        None => JsonValue::Null,
    };

    let mut overrides_obj = JsonObject::new();
    for (k, v) in &cfg.explicit_overrides {
        overrides_obj.push(k.as_str(), v.clone());
    }

    JsonObject::new()
        .field("sources", sources)
        .field("mmcad_geometry", mmcad_val)
        .field("overrides", overrides_obj)
        .into_value()
}

fn physics_to_json(p: &PhysicsSummary) -> JsonValue {
    let eb = JsonObject::new()
        .field("kinetic_linear_j", p.final_energy_breakdown.kinetic_linear)
        .field("kinetic_rotational_j", p.final_energy_breakdown.kinetic_rotational)
        .field("elastic_stretch_j", p.final_energy_breakdown.elastic_stretch)
        .field("elastic_bend_twist_j", p.final_energy_breakdown.elastic_bend_twist)
        .field("elastic_shear_j", p.final_energy_breakdown.elastic_shear)
        .field("potential_gravity_j", p.final_energy_breakdown.potential_gravity)
        .into_value();

    JsonObject::new()
        .field("initial_energy_j", p.initial_energy_j)
        .field("final_energy_j", p.final_energy_j)
        .field("min_energy_j", p.min_energy_j)
        .field("max_energy_j", p.max_energy_j)
        .field("energy_decay_ratio", p.energy_decay_ratio)
        .field("energy_growth_ratio", p.energy_growth_ratio)
        .field("peak_displacement_m", p.peak_displacement_m)
        .field("peak_velocity_m_s", p.peak_velocity_m_s)
        .field("peak_tension_n", p.peak_tension_n)
        .field("mean_tension_n", p.mean_tension_n)
        .field("peak_stretch", p.peak_stretch)
        .field("non_finite_state_count", p.non_finite_state_count)
        .field("step_count", p.step_count)
        .field("total_substeps", p.total_substeps)
        .field("substeps_per_sample", p.substeps_per_sample)
        .field("physics_rate_hz", p.physics_rate_hz)
        .field("max_elastic_cfl", p.max_elastic_cfl)
        .field("cfl_stable", p.cfl_stable)
        .field("fracture_count", p.fracture_count)
        .field("is_broken", p.is_broken)
        .field("max_self_contacts", p.max_self_contacts)
        .field("peak_dipole_pa", p.peak_dipole_pa)
        .field("peak_anchor_pa", p.peak_anchor_pa)
        .field("theoretical_fundamental_hz", p.theoretical_fundamental_hz)
        .field("final_energy_breakdown", eb)
        .into_value()
}

fn acoustics_to_json(a: &AcousticAnalysis, theoretical_f1_hz: f64) -> JsonValue {
    let harmonics: Vec<JsonValue> = a
        .top_harmonics
        .iter()
        .map(|h| {
            JsonObject::new()
                .field("freq_hz", h.freq_hz)
                .field("rel_magnitude", h.rel_magnitude)
                .into_value()
        })
        .collect();

    JsonObject::new()
        .field("sample_rate_hz", a.sample_rate_hz)
        .field("duration_s", a.duration_s)
        .field("sample_count", a.sample_count)
        .field("peak_amplitude", a.peak_amplitude)
        .field("peak_dbfs", a.peak_dbfs)
        .field("rms", a.rms)
        .field("rms_dbfs", a.rms_dbfs)
        .field("dc_offset", a.dc_offset)
        .field("clipping_samples", a.clipping_samples)
        .field("non_finite_samples", a.non_finite_samples)
        .field("estimated_fundamental_hz", a.estimated_fundamental_hz)
        .field("theoretical_fundamental_hz", theoretical_f1_hz)
        .field("spectral_centroid_hz", a.spectral_centroid_hz)
        .field("high_freq_ratio", a.high_freq_ratio)
        .field("top_harmonics", harmonics)
        .into_value()
}

fn checks_and_violations_to_json(
    checks: &[CheckResult],
    violations: &[(String, String)],
) -> (Vec<JsonValue>, Vec<JsonValue>) {
    let checks_json = checks
        .iter()
        .map(|c| {
            JsonObject::new()
                .field("name", c.name)
                .field("pass", c.pass)
                .field("measured", c.measured.clone())
                .field("expected", c.expected.as_str())
                .field("unit", c.unit)
                .into_value()
        })
        .collect();

    let violations_json = violations
        .iter()
        .map(|(check, message)| {
            JsonObject::new()
                .field("check", check.as_str())
                .field("message", message.as_str())
                .into_value()
        })
        .collect();

    (checks_json, violations_json)
}

fn ensure_parent_dir(path: &Path) -> Result<(), CliError> {
    if let Some(parent) = path.parent()
        && !parent.as_os_str().is_empty()
    {
        fs::create_dir_all(parent).map_err(|e| {
            CliError::io(format!(
                "failed to create output directory '{}': {e}",
                parent.display()
            ))
        })?;
    }
    Ok(())
}

/// Runs `mmsim run rubber-band` and produces `(exit_code, json_value, human_text)`.
pub fn run_rubber_band_command(
    opts: &RunOptions,
    stdin_text: &str,
) -> Result<(i32, JsonValue, String), CliError> {
    let t0 = Instant::now();
    let duration_s = opts.duration_s.unwrap_or(0.5);
    let sample_rate = opts.sample_rate.unwrap_or(48_000);
    let cfg = resolve_rubber_config(
        &opts.params_cli,
        opts.params_json.as_deref(),
        duration_s,
        sample_rate,
        opts.seed,
        stdin_text,
    )?;

    let data = execute_rubber_sim(&cfg);

    let mut outputs = JsonObject::new();
    let mut wav_info: Option<(String, usize)> = None;
    if let Some(wav_path_str) = &opts.out_wav {
        let wav_path = Path::new(wav_path_str);
        ensure_parent_dir(wav_path)?;
        let sanitized: Vec<f32> = data
            .pcm
            .iter()
            .map(|&s| if s.is_finite() { s.clamp(-1.0, 1.0) } else { 0.0 })
            .collect();
        let bytes = encode_wav_i16_mono(cfg.band.sample_rate, &sanitized);
        let byte_len = bytes.len();
        fs::write(wav_path, &bytes).map_err(|e| {
            CliError::io(format!("failed to write WAV file '{wav_path_str}': {e}"))
        })?;
        outputs.push("wav_path", wav_path_str.as_str());
        outputs.push("wav_bytes", byte_len);
        wav_info = Some((wav_path_str.clone(), byte_len));
    }

    let mut verification_block: Option<JsonValue> = None;
    let mut overall_pass = true;
    if opts.verify {
        let (checks, violations, pass) = evaluate_verification(&data, 0.02, 1e-3, 1.05, false);
        overall_pass = pass;
        let (checks_json, violations_json) = checks_and_violations_to_json(&checks, &violations);
        verification_block = Some(
            JsonObject::new()
                .field("pass", pass)
                .field("checks", checks_json)
                .field("violations", violations_json)
                .into_value(),
        );
    }

    let exit_code = if overall_pass { 0 } else { 2 };
    if let Some(json_path_str) = &opts.out_json {
        outputs.push("json_path", json_path_str.as_str());
    }

    let elapsed_ms = t0.elapsed().as_secs_f64() * 1000.0;

    let build_payload = |out_obj: JsonObject, elapsed: f64| {
        let mut root = JsonObject::new()
            .field("ok", overall_pass)
            .field("exit_code", exit_code)
            .field("tool", TOOL_NAME)
            .field("command", "run")
            .field("simulation", "rubber-band")
            .field("resolved_params", resolved_params_to_json(&cfg))
            .field("param_resolution", param_resolution_to_json(&cfg))
            .field("physics", physics_to_json(&data.physics))
            .field(
                "acoustics",
                acoustics_to_json(&data.acoustics, data.physics.theoretical_fundamental_hz),
            )
            .field("outputs", out_obj)
            .field("elapsed_ms", elapsed);

        if let Some(v) = &verification_block {
            root.push("verification", v.clone());
        }
        root.into_value()
    };

    if let Some(json_path_str) = &opts.out_json {
        let json_path = Path::new(json_path_str);
        ensure_parent_dir(json_path)?;
        // First serialize to obtain exact written byte count, then finalize outputs.json_bytes
        let pre_payload = build_payload(outputs.clone(), elapsed_ms);
        let pre_bytes = pre_payload.to_compact_string().len();
        outputs.push("json_bytes", pre_bytes);
        let mut final_payload = build_payload(outputs.clone(), elapsed_ms);
        let final_str = final_payload.to_compact_string();
        if final_str.len() != pre_bytes {
            outputs.push("json_bytes", final_str.len());
            final_payload = build_payload(outputs.clone(), elapsed_ms);
        }
        let disk_str = final_payload.to_compact_string();
        fs::write(json_path, format!("{disk_str}\n")).map_err(|e| {
            CliError::io(format!("failed to write JSON file '{json_path_str}': {e}"))
        })?;
        // Ensure returned payload matches disk payload size
        outputs.push("json_bytes", disk_str.len() + 1);
    }

    let payload = build_payload(outputs, elapsed_ms);

    let mut human = format!(
        "mmsim run rubber-band [{}] preset={} scenario={} duration={:.2}s @ {} Hz ({:.1} ms)\n  physics: E0={:.5} J, E_end={:.5} J, peak_T={:.2} N, peak_lam={:.3}, cfl={:.4}, non_finite={}\n  acoustics: peak={:.4} ({:+.1} dBFS), rms={:.5}, dc={:.6}, f1={:.1} Hz (theory {:.1} Hz)\n",
        if overall_pass { "OK" } else { "VERIFY_FAIL" },
        preset_to_str(cfg.preset),
        cfg.scenario.as_str(),
        cfg.duration_s,
        cfg.band.sample_rate,
        elapsed_ms,
        data.physics.initial_energy_j,
        data.physics.final_energy_j,
        data.physics.peak_tension_n,
        data.physics.peak_stretch,
        data.physics.max_elastic_cfl,
        data.physics.non_finite_state_count,
        data.acoustics.peak_amplitude,
        data.acoustics.peak_dbfs,
        data.acoustics.rms,
        data.acoustics.dc_offset,
        data.acoustics.estimated_fundamental_hz,
        data.physics.theoretical_fundamental_hz
    );
    if let Some((wp, wb)) = wav_info {
        human.push_str(&format!("  wav: {wp} ({wb} bytes)\n"));
    }
    if let Some(jp) = &opts.out_json {
        human.push_str(&format!("  json: {jp}\n"));
    }

    Ok((exit_code, payload, human))
}

/// Runs `mmsim verify rubber-band` and produces `(exit_code, json_value, human_text)`.
pub fn verify_rubber_band_command(
    opts: &VerifyOptions,
    stdin_text: &str,
) -> Result<(i32, JsonValue, String), CliError> {
    if !opts.max_dc.is_finite() || opts.max_dc < 0.0 {
        return Err(CliError::invalid_parameter(format!(
            "--max-dc must be a finite non-negative number, got {}",
            opts.max_dc
        )));
    }
    if !opts.min_rms.is_finite() || opts.min_rms < 0.0 {
        return Err(CliError::invalid_parameter(format!(
            "--min-rms must be a finite non-negative number, got {}",
            opts.min_rms
        )));
    }
    if !opts.max_energy_growth.is_finite() || opts.max_energy_growth <= 0.0 {
        return Err(CliError::invalid_parameter(format!(
            "--max-energy-growth must be finite and > 0, got {}",
            opts.max_energy_growth
        )));
    }

    let t0 = Instant::now();
    let cfg = resolve_rubber_config(
        &opts.params_cli,
        opts.params_json.as_deref(),
        opts.duration_s,
        opts.sample_rate,
        opts.seed,
        stdin_text,
    )?;

    let data = execute_rubber_sim(&cfg);
    let (checks, violations, pass) = evaluate_verification(
        &data,
        opts.max_dc,
        opts.min_rms,
        opts.max_energy_growth,
        opts.allow_blowup,
    );
    let elapsed_ms = t0.elapsed().as_secs_f64() * 1000.0;
    let exit_code = if pass { 0 } else { 2 };

    let (checks_json, violations_json) = checks_and_violations_to_json(&checks, &violations);

    let payload = JsonObject::new()
        .field("ok", pass)
        .field("exit_code", exit_code)
        .field("tool", TOOL_NAME)
        .field("command", "verify")
        .field("simulation", "rubber-band")
        .field("pass", pass)
        .field("resolved_params", resolved_params_to_json(&cfg))
        .field("param_resolution", param_resolution_to_json(&cfg))
        .field("physics", physics_to_json(&data.physics))
        .field(
            "acoustics",
            acoustics_to_json(&data.acoustics, data.physics.theoretical_fundamental_hz),
        )
        .field("checks", checks_json)
        .field("violations", violations_json)
        .field("elapsed_ms", elapsed_ms)
        .into_value();

    let mut human = format!(
        "mmsim verify rubber-band [{}] ({:.1} ms)\n",
        if pass { "PASS" } else { "FAIL" },
        elapsed_ms
    );
    for c in &checks {
        human.push_str(&format!(
            "  [{}] {}: measured={} (expected {} {})\n",
            if c.pass { "PASS" } else { "FAIL" },
            c.name,
            c.measured.to_compact_string(),
            c.expected,
            c.unit
        ));
    }
    if !violations.is_empty() {
        human.push_str("Violations:\n");
        for (chk, msg) in &violations {
            human.push_str(&format!("  - {chk}: {msg}\n"));
        }
    }

    Ok((exit_code, payload, human))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn resolves_direct_and_mmcad_json_with_cli_precedence() {
        let mmcad_json = r#"{"ok":true,"exit_code":0,"tool":"mmcad","command":"inspect","unit":"mm","size_mm":[128.0,24.0,18.0],"volume_mm3":55296.0,"watertight":true}"#;
        let cli = vec![("width_mm".to_owned(), "2.2".to_owned())];
        let cfg = resolve_rubber_config(&cli, Some("-"), 0.25, 48_000, 0, mmcad_json).unwrap();
        assert!((cfg.span_mm - 128.0).abs() < 1e-9);
        assert!((cfg.band.width * 1e3 - 2.2).abs() < 1e-9);
        let mapping = cfg.mmcad_geometry.as_ref().unwrap();
        assert_eq!(mapping.source_field, "size_mm");

        // CLI span_mm overrides mmcad geometry
        let cli_override = vec![("span_mm".to_owned(), "140".to_owned())];
        let cfg2 = resolve_rubber_config(&cli_override, Some("-"), 0.25, 48_000, 0, mmcad_json).unwrap();
        assert!((cfg2.span_mm - 140.0).abs() < 1e-9);
    }

    #[test]
    fn rejects_out_of_range_and_unknown_parameters() {
        let bad_e = vec![("youngs_modulus_mpa".to_owned(), "-5".to_owned())];
        assert!(resolve_rubber_config(&bad_e, None, 0.25, 48_000, 0, "").is_err());

        let bad_key = vec![("nonexistent".to_owned(), "1".to_owned())];
        assert!(resolve_rubber_config(&bad_key, None, 0.25, 48_000, 0, "").is_err());

        assert!(resolve_rubber_config(&[], None, 0.0, 48_000, 0, "").is_err());
    }

    #[test]
    fn default_verify_passes_all_physics_and_acoustic_gates() {
        let cfg = resolve_rubber_config(&[], None, 0.25, 48_000, 0, "").unwrap();
        let data = execute_rubber_sim(&cfg);
        let (checks, violations, pass) = evaluate_verification(&data, 0.02, 1e-3, 1.05, false);
        assert!(pass, "violations: {:?}, checks: {:?}", violations, checks);
        assert!(violations.is_empty());
        assert_eq!(checks.len(), 10);
    }
}
