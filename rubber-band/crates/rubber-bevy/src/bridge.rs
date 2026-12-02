//! Authoritative simulation bridge between `rubber-bevy` and either:
//! - `LocalFallback`: runs `rubber-core::RubberSim` on the main thread (used in M2, native preview,
//!   and in M3 prior to the user's first gesture unlocking `AudioContext`).
//! - `ExternalWorklet`: receives 60 Hz `RenderSnapshot` buffers from `rubber-audio-wasm` running
//!   inside `AudioWorkletProcessor` and queues user interaction commands back out (wired in M3).

use bevy::prelude::*;
use rubber_core::{
    BandParams, BandPreset, Pin, RenderSnapshot, RubberSim, Vec3 as SimVec3,
    command::{
        CMD_APPLY_PRESET, CMD_GRAB_NODE, CMD_MOVE_GRAB, CMD_MOVE_PIN, CMD_PLUCK_DEFAULT_SPAN,
        CMD_RELEASE_GRAB, CMD_REMOVE_PIN, CMD_RESET_FLOOR_DROP, CMD_RESET_TWISTED_LOOP,
        CMD_RESET_TWO_PINS, CMD_SET_GRAB_TWIST, CMD_SET_PARAMS, CMD_SET_PIN, preset_to_id,
    },
};

/// Commands emitted by pointer/keyboard/UI interactions that mutate the authoritative simulation.
#[derive(Clone, Debug)]
pub enum SimCommand {
    SetParams(BandParams),
    ApplyPreset(BandPreset),
    ResetTwoPins,
    ResetFloorDrop,
    ResetTwistedLoop { full_twists: f64 },
    PluckDefaultSpan { amplitude: f64 },
    GrabNode { node_index: usize, target: [f64; 3], stiffness: f64 },
    MoveGrab { target: [f64; 3] },
    SetGrabTwist { torque_nm: f64 },
    ReleaseGrab,
    SetPin { index: usize, x: f64, z: f64, radius: f64, height: f64 },
    MovePin { index: usize, x: f64, z: f64, dt_ui: f64 },
    RemovePin { index: usize },
}

impl SimCommand {
    /// Encodes this command into the compact numeric wire array consumed by `rubber-audio-wasm`.
    pub fn to_wire_vec(&self) -> Vec<f64> {
        match *self {
            SimCommand::SetParams(p) => vec![
                CMD_SET_PARAMS,
                p.circumference,
                p.width,
                p.thickness,
                p.youngs_modulus,
                p.viscosity,
                p.break_stretch,
            ],
            SimCommand::ApplyPreset(preset) => vec![CMD_APPLY_PRESET, preset_to_id(preset) as f64],
            SimCommand::ResetTwoPins => vec![CMD_RESET_TWO_PINS],
            SimCommand::ResetFloorDrop => vec![CMD_RESET_FLOOR_DROP],
            SimCommand::ResetTwistedLoop { full_twists } => {
                vec![CMD_RESET_TWISTED_LOOP, full_twists]
            }
            SimCommand::PluckDefaultSpan { amplitude } => vec![CMD_PLUCK_DEFAULT_SPAN, amplitude],
            SimCommand::GrabNode { node_index, target, stiffness } => vec![
                CMD_GRAB_NODE,
                node_index as f64,
                target[0],
                target[1],
                target[2],
                stiffness,
            ],
            SimCommand::MoveGrab { target } => vec![CMD_MOVE_GRAB, target[0], target[1], target[2]],
            SimCommand::SetGrabTwist { torque_nm } => vec![CMD_SET_GRAB_TWIST, torque_nm],
            SimCommand::ReleaseGrab => vec![CMD_RELEASE_GRAB],
            SimCommand::SetPin { index, x, z, radius, height } => {
                vec![CMD_SET_PIN, index as f64, x, z, radius, height]
            }
            SimCommand::MovePin { index, x, z, dt_ui } => {
                vec![CMD_MOVE_PIN, index as f64, x, z, dt_ui]
            }
            SimCommand::RemovePin { index } => vec![CMD_REMOVE_PIN, index as f64],
        }
    }
}

/// Active simulation execution mode.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum BridgeMode {
    /// Main-thread fallback simulation (native demo + pre-unlock web session).
    LocalFallback,
    /// Authoritative `AudioWorklet` simulation streaming 60 Hz snapshots via MessagePort (M3).
    ExternalWorklet,
}

/// Bevy resource holding the latest `RenderSnapshot` and routing simulation commands.
#[derive(Resource)]
pub struct SimBridge {
    pub mode: BridgeMode,
    pub local_sim: RubberSim,
    pub snapshot: RenderSnapshot,
    pub params: BandParams,
    pub outgoing_commands: Vec<SimCommand>,
    /// Accumulator for fixed-step fallback simulation on main thread.
    time_accum_s: f64,
    /// Default two-pin layout spacing (meters).
    pub default_pin_sep: f64,
    pub default_pin_radius: f64,
    pub default_pin_height: f64,
    pub default_band_y: f64,
}

impl Default for SimBridge {
    fn default() -> Self {
        let params = BandParams::from_preset(BandPreset::ThinStationery);
        let mut local_sim = RubberSim::new(params);
        let default_pin_sep = 0.105;
        let default_pin_radius = 0.0042;
        let default_pin_height = 0.036;
        let default_band_y = 0.014;
        local_sim.setup_two_pin_stretch(
            default_pin_sep,
            default_pin_radius,
            default_pin_height,
            default_band_y,
        );
        // Settle briefly so initial frame starts completely calm
        for _ in 0..480 {
            local_sim.step_sample();
        }
        let mut snapshot = RenderSnapshot::default();
        local_sim.write_snapshot(&mut snapshot);

        Self {
            mode: BridgeMode::LocalFallback,
            local_sim,
            snapshot,
            params,
            outgoing_commands: Vec::with_capacity(32),
            time_accum_s: 0.0,
            default_pin_sep,
            default_pin_radius,
            default_pin_height,
            default_band_y,
        }
    }
}

impl SimBridge {
    /// Enqueues a simulation command (executes immediately in `LocalFallback` mode,
    /// or buffers in `outgoing_commands` for JS/Worklet transport in `ExternalWorklet` mode).
    pub fn send(&mut self, cmd: SimCommand) {
        match self.mode {
            BridgeMode::LocalFallback => self.apply_local_command(cmd),
            BridgeMode::ExternalWorklet => {
                if let SimCommand::SetParams(p) = &cmd {
                    self.params = p.sanitized();
                } else if let SimCommand::ApplyPreset(preset) = &cmd {
                    self.params = BandParams::from_preset(*preset);
                }
                self.outgoing_commands.push(cmd);
            }
        }
    }

    /// Injects a freshly received snapshot from `AudioWorklet` (used in M3).
    pub fn ingest_external_snapshot(&mut self, snap: RenderSnapshot) {
        self.snapshot = snap;
    }

    /// Steps the local fallback physics cleanly in sync with Bevy's frame delta.
    pub fn step_local_frame(&mut self, delta_secs: f64) {
        if self.mode != BridgeMode::LocalFallback {
            return;
        }
        // Clamp frame delta to avoid spiral of death on tab switch or slow startup frames
        let clamped_dt = delta_secs.clamp(0.0, 1.0 / 30.0);
        self.time_accum_s += clamped_dt;

        let sr = self.local_sim.params().sample_rate as f64;
        // Cap samples per render frame (~12 ms of sim max per frame in debug/fallback)
        let samples_to_run = ((self.time_accum_s * sr).floor() as usize).min(960);
        if samples_to_run > 0 {
            self.time_accum_s -= (samples_to_run as f64) / sr;
            for _ in 0..samples_to_run {
                self.local_sim.step_sample();
            }
        }
        self.local_sim.write_snapshot(&mut self.snapshot);
    }

    fn apply_local_command(&mut self, cmd: SimCommand) {
        match cmd {
            SimCommand::SetParams(p) => {
                let s = p.sanitized();
                self.params = s;
                self.local_sim.set_params(s);
            }
            SimCommand::ApplyPreset(preset) => {
                let p = BandParams::from_preset(preset);
                self.params = p;
                self.local_sim.set_params(p);
                self.reset_two_pins_local();
            }
            SimCommand::ResetTwoPins => {
                self.reset_two_pins_local();
            }
            SimCommand::ResetFloorDrop => {
                self.local_sim.clear_pins();
                self.local_sim
                    .reset_circle(SimVec3::new(0.0, 0.042, 0.0), false);
            }
            SimCommand::ResetTwistedLoop { full_twists } => {
                self.local_sim.clear_pins();
                self.local_sim.reset_twisted_circle(
                    SimVec3::new(0.0, 0.032, 0.0),
                    true,
                    full_twists,
                    0.001,
                );
            }
            SimCommand::PluckDefaultSpan { amplitude } => {
                if !self.local_sim.is_broken() {
                    let n = self.local_sim.node_count();
                    let span_end = (n / 2).saturating_sub(4).max(4);
                    self.local_sim.displace_span_for_pluck(
                        2,
                        span_end,
                        SimVec3::new(0.0, amplitude, 0.0),
                    );
                }
            }
            SimCommand::GrabNode { node_index, target, stiffness } => {
                self.local_sim.grab_node(
                    node_index,
                    SimVec3::from_array(target),
                    stiffness,
                );
            }
            SimCommand::MoveGrab { target } => {
                self.local_sim.move_grab(SimVec3::from_array(target));
            }
            SimCommand::SetGrabTwist { torque_nm } => {
                self.local_sim.set_grab_twist_torque(torque_nm);
            }
            SimCommand::ReleaseGrab => {
                self.local_sim.release_grab();
            }
            SimCommand::SetPin { index, x, z, radius, height } => {
                self.local_sim
                    .set_pin(index, Pin::vertical(x, z, radius, height));
            }
            SimCommand::MovePin { index, x, z, dt_ui } => {
                self.local_sim
                    .move_pin(index, SimVec3::new(x, 0.0, z), dt_ui);
            }
            SimCommand::RemovePin { index } => {
                if index < rubber_core::MAX_PINS {
                    self.local_sim.pins[index].active = false;
                }
            }
        }
        self.local_sim.write_snapshot(&mut self.snapshot);
    }

    fn reset_two_pins_local(&mut self) {
        // Scale default pin spacing smoothly with circumference so any preset starts nicely taut (lam ~ 1.85)
        let sep = (0.43 * self.params.circumference * 1.95).clamp(0.06, 0.22);
        self.default_pin_sep = sep;
        self.local_sim.setup_two_pin_stretch(
            sep,
            self.default_pin_radius,
            self.default_pin_height,
            self.default_band_y,
        );
        for _ in 0..320 {
            self.local_sim.step_sample();
        }
    }
}
