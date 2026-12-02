//! Main-thread JS <-> Bevy bridge for `wasm32`:
//! - Receives 60 Hz packed `RenderSnapshot` buffers streamed from `AudioWorkletProcessor`
//! - Exports full `RubberSim` state synchronously for zero-pop first-click Worklet handover
//! - Forwards Bevy pointer/pin/keyboard `SimCommand` packets to JS -> AudioWorklet `MessagePort`
//! - Applies HTML slider/preset changes seamlessly in both `LocalFallback` and `ExternalWorklet` modes

use std::cell::RefCell;

use bevy::prelude::*;
use js_sys::Float64Array;
use rubber_core::{
    BandParams, RenderSnapshot,
    command::{preset_from_id, preset_to_id},
};
use wasm_bindgen::prelude::*;

use crate::bridge::{BridgeMode, SimBridge, SimCommand};

#[derive(Default)]
struct WebMailbox {
    /// Latest snapshot unpacked from AudioWorklet (if any arrived since last Bevy frame).
    latest_worklet_snapshot: Option<RenderSnapshot>,
    /// Latest local-sim full state blob mirrored every frame (so JS can read it synchronously
    /// on first gesture without borrowing the Bevy ECS World directly!).
    cached_handover_state: Vec<f64>,
    /// True once JS has taken over simulation inside AudioWorklet.
    worklet_active: bool,
    /// Pending UI commands pushed from HTML sliders/buttons.
    incoming_ui_commands: Vec<SimCommand>,
    /// JS callback invoked whenever Bevy emits a `SimCommand` in `ExternalWorklet` mode.
    command_sink: Option<js_sys::Function>,
    /// JS callback invoked when keyboard preset shortcuts (`1`/`2`/`3`) change params inside Bevy.
    preset_sync_sink: Option<js_sys::Function>,
    /// Latest telemetry vector `[mean_T, max_T, max_stretch, est_f1, broken, contacts, phys_hz, cfl]`.
    cached_telemetry: [f32; 8],
    /// Last preset id notified to JS to avoid redundant DOM writes.
    last_notified_params: Option<[f64; 6]>,
}

thread_local! {
    static MAILBOX: RefCell<WebMailbox> = RefCell::new(WebMailbox::default());
}

/// Registers the JS callback that forwards Bevy `SimCommand` packets (`Float64Array`) to AudioWorklet.
#[wasm_bindgen]
pub fn set_command_sink(callback: js_sys::Function) {
    MAILBOX.with(|m| {
        m.borrow_mut().command_sink = Some(callback);
    });
}

/// Registers the JS callback notified when keyboard shortcuts inside Bevy change band parameters.
#[wasm_bindgen]
pub fn set_params_sync_sink(callback: js_sys::Function) {
    MAILBOX.with(|m| {
        m.borrow_mut().preset_sync_sink = Some(callback);
    });
}

/// Feeds a 60 Hz packed `RenderSnapshot` (`Float32Array` ~2.7 KB) from AudioWorklet into Bevy.
#[wasm_bindgen]
pub fn push_worklet_snapshot(packed: &[f32]) {
    if let Some(snap) = RenderSnapshot::unpack_f32(packed) {
        MAILBOX.with(|m| {
            let mut mb = m.borrow_mut();
            mb.cached_telemetry[0] = snap.mean_tension_n;
            mb.cached_telemetry[1] = snap.max_tension_n;
            mb.cached_telemetry[2] = snap.max_stretch;
            mb.cached_telemetry[3] = snap.estimated_freq_hz;
            mb.cached_telemetry[4] = if snap.is_broken { 1.0 } else { 0.0 };
            mb.cached_telemetry[5] = snap.active_self_contacts as f32;
            mb.latest_worklet_snapshot = Some(snap);
        });
    }
}

/// Exports the latest exact `RubberSim` state (positions, velocities, frames, pins, params)
/// and switches Bevy's `SimBridge` into `ExternalWorklet` mode for seamless first-click handover.
#[wasm_bindgen]
pub fn export_state_and_switch_to_worklet() -> Vec<f64> {
    MAILBOX.with(|m| {
        let mut mb = m.borrow_mut();
        mb.worklet_active = true;
        mb.cached_handover_state.clone()
    })
}

/// Updates parametric rubber properties from the HTML overlay sliders.
#[wasm_bindgen]
pub fn ui_set_params(
    circumference: f64,
    width: f64,
    thickness: f64,
    youngs_modulus: f64,
    viscosity: f64,
    break_stretch: f64,
) {
    MAILBOX.with(|m| {
        let mut mb = m.borrow_mut();
        mb.last_notified_params = Some([
            circumference,
            width,
            thickness,
            youngs_modulus,
            viscosity,
            break_stretch,
        ]);
        let p = BandParams {
            circumference,
            width,
            thickness,
            youngs_modulus,
            viscosity,
            break_stretch,
            ..BandParams::default()
        };
        mb.incoming_ui_commands.push(SimCommand::SetParams(p));
    });
}

/// Applies one of the 3 built-in presets (`0` = ThinStationery, `1` = ThickPackaging, `2` = AgedStiff).
#[wasm_bindgen]
pub fn ui_apply_preset(preset_id: u32) {
    let preset = preset_from_id(preset_id);
    let p = BandParams::from_preset(preset);
    MAILBOX.with(|m| {
        let mut mb = m.borrow_mut();
        mb.last_notified_params = Some([
            p.circumference,
            p.width,
            p.thickness,
            p.youngs_modulus,
            p.viscosity,
            p.break_stretch,
        ]);
        mb.incoming_ui_commands.push(SimCommand::ApplyPreset(preset));
    });
}

/// Triggers a discrete simulation action from HTML buttons:
/// `0` = Pluck, `1` = ResetTwoPins, `2` = FloorDrop, `3` = TwistedPlectoneme.
#[wasm_bindgen]
pub fn ui_trigger_action(action_id: u32) {
    let cmd = match action_id {
        0 => SimCommand::PluckDefaultSpan { amplitude: 0.017 },
        1 => SimCommand::ResetTwoPins,
        2 => SimCommand::ResetFloorDrop,
        3 => SimCommand::ResetTwistedLoop { full_twists: 4.0 },
        _ => return,
    };
    MAILBOX.with(|m| {
        m.borrow_mut().incoming_ui_commands.push(cmd);
    });
}

/// Returns the latest HUD telemetry array:
/// `[mean_tension_n, max_tension_n, max_stretch, estimated_freq_hz, is_broken,
///   active_self_contacts, physics_rate_hz, cfl_max]`
#[wasm_bindgen]
pub fn get_hud_telemetry() -> Vec<f32> {
    MAILBOX.with(|m| m.borrow().cached_telemetry.to_vec())
}

/// Bevy `Update` system bridging `MAILBOX` <-> `SimBridge` cleanly every frame.
/// Runs BEFORE `sync_scene_from_snapshot` (after `handle_interactions`) so user input and
/// Worklet snapshots take effect on the exact same rendered frame.
pub fn poll_web_bridge(mut bridge: ResMut<SimBridge>) {
    MAILBOX.with(|m| {
        let mut mb = m.borrow_mut();

        // 1. Activate ExternalWorklet mode on handover
        if mb.worklet_active && bridge.mode != BridgeMode::ExternalWorklet {
            bridge.mode = BridgeMode::ExternalWorklet;
        }

        // 2. Apply incoming UI slider/button commands
        if !mb.incoming_ui_commands.is_empty() {
            let ui_cmds = std::mem::take(&mut mb.incoming_ui_commands);
            for cmd in ui_cmds {
                match bridge.mode {
                    BridgeMode::LocalFallback => bridge.send(cmd),
                    BridgeMode::ExternalWorklet => {
                        // In ExternalWorklet mode, JS already posts UI commands directly to the
                        // Worklet port; keep `bridge.params` synced for shader age/break uniforms!
                        match cmd {
                            SimCommand::SetParams(p) => {
                                let mut cur = bridge.params;
                                cur.circumference = p.circumference;
                                cur.width = p.width;
                                cur.thickness = p.thickness;
                                cur.youngs_modulus = p.youngs_modulus;
                                cur.viscosity = p.viscosity;
                                cur.break_stretch = p.break_stretch;
                                bridge.params = cur.sanitized();
                            }
                            SimCommand::ApplyPreset(preset) => {
                                bridge.params = BandParams::from_preset(preset);
                            }
                            _ => {}
                        }
                    }
                }
            }
        }

        // 3. Flush Bevy pointer/pin/keyboard commands out to AudioWorklet via JS sink
        if bridge.mode == BridgeMode::ExternalWorklet && !bridge.outgoing_commands.is_empty() {
            let outgoing = std::mem::take(&mut bridge.outgoing_commands);
            if let Some(sink) = mb.command_sink.clone() {
                let this = JsValue::NULL;
                for cmd in &outgoing {
                    let wire = cmd.to_wire_vec();
                    let arr = Float64Array::from(wire.as_slice());
                    let _ = sink.call1(&this, &arr.into());
                }
            }
        }

        // 4. Ingest latest 60 Hz snapshot from AudioWorklet (if in ExternalWorklet mode)
        if bridge.mode == BridgeMode::ExternalWorklet
            && let Some(snap) = mb.latest_worklet_snapshot.take()
        {
            bridge.ingest_external_snapshot(snap);
        }

        // 5. Notify JS UI if Bevy keyboard shortcuts (1/2/3) changed parameters
        let cur_p = [
            bridge.params.circumference,
            bridge.params.width,
            bridge.params.thickness,
            bridge.params.youngs_modulus,
            bridge.params.viscosity,
            bridge.params.break_stretch,
        ];
        if mb.last_notified_params != Some(cur_p) {
            mb.last_notified_params = Some(cur_p);
            if let Some(sync_cb) = mb.preset_sync_sink.clone() {
                let arr = Float64Array::from(cur_p.as_slice());
                let _ = sync_cb.call1(&JsValue::NULL, &arr.into());
            }
        }
    });
}

/// Post-step system updating the cached handover state blob & fallback telemetry after
/// `sync_scene_from_snapshot` has stepped `local_sim` (only active while in `LocalFallback` mode).
pub fn cache_fallback_handover_state(bridge: Res<SimBridge>) {
    let snap = &bridge.snapshot;
    let cfl = bridge.params.cfl_diagnostics(snap.max_stretch.max(1.0) as f64);

    MAILBOX.with(|m| {
        let mut mb = m.borrow_mut();
        mb.cached_telemetry = [
            snap.mean_tension_n,
            snap.max_tension_n,
            snap.max_stretch,
            snap.estimated_freq_hz,
            if snap.is_broken { 1.0 } else { 0.0 },
            snap.active_self_contacts as f32,
            cfl.physics_rate_hz as f32,
            cfl.max_elastic_cfl as f32,
        ];
        if bridge.mode == BridgeMode::LocalFallback && !mb.worklet_active {
            mb.cached_handover_state = bridge.local_sim.export_state_f64();
        }
    });
}

// Keep `preset_to_id` imported cleanly even if unused in a future cfg
#[allow(dead_code)]
fn _preset_id_check() -> u32 {
    preset_to_id(rubber_core::BandPreset::ThinStationery)
}
