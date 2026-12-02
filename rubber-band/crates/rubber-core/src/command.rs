//! Compact numeric command wire protocol shared between `rubber-bevy`, `rubber-audio-wasm`,
//! and the thin JS/AudioWorklet MessagePort bridge (zero JSON or string parsing in audio hot path).

use crate::{BandParams, BandPreset, MAX_PINS, Pin, RubberSim, Vec3};

pub const CMD_SET_PARAMS: f64 = 1.0;
pub const CMD_APPLY_PRESET: f64 = 2.0;
pub const CMD_RESET_TWO_PINS: f64 = 3.0;
pub const CMD_RESET_FLOOR_DROP: f64 = 4.0;
pub const CMD_RESET_TWISTED_LOOP: f64 = 5.0;
pub const CMD_PLUCK_DEFAULT_SPAN: f64 = 6.0;
pub const CMD_GRAB_NODE: f64 = 7.0;
pub const CMD_MOVE_GRAB: f64 = 8.0;
pub const CMD_SET_GRAB_TWIST: f64 = 9.0;
pub const CMD_RELEASE_GRAB: f64 = 10.0;
pub const CMD_SET_PIN: f64 = 11.0;
pub const CMD_MOVE_PIN: f64 = 12.0;
pub const CMD_REMOVE_PIN: f64 = 13.0;

pub fn preset_from_id(id: u32) -> BandPreset {
    match id {
        1 => BandPreset::ThickPackaging,
        2 => BandPreset::AgedStiff,
        _ => BandPreset::ThinStationery,
    }
}

pub fn preset_to_id(preset: BandPreset) -> u32 {
    match preset {
        BandPreset::ThinStationery => 0,
        BandPreset::ThickPackaging => 1,
        BandPreset::AgedStiff => 2,
    }
}

/// Resets `sim` cleanly onto two default vertical pegs scaled to the band's circumference.
pub fn reset_sim_two_pins(sim: &mut RubberSim) {
    let sep = (0.43 * sim.params().circumference * 1.95).clamp(0.06, 0.22);
    sim.setup_two_pin_stretch(sep, 0.0042, 0.036, 0.014);
    for _ in 0..320 {
        sim.step_sample();
    }
    sim.acoustics.reset();
}

/// Decodes and applies a flat numeric command slice directly onto `RubberSim` with zero allocations.
pub fn apply_wire_command(sim: &mut RubberSim, cmd: &[f64]) {
    let Some(&tag) = cmd.first() else {
        return;
    };
    let tag_u = tag.round() as i32;

    match tag_u {
        1 if cmd.len() >= 7 => {
            let mut p = *sim.params();
            p.circumference = cmd[1];
            p.width = cmd[2];
            p.thickness = cmd[3];
            p.youngs_modulus = cmd[4];
            p.viscosity = cmd[5];
            p.break_stretch = cmd[6];
            sim.set_params(p);
        }
        2 if cmd.len() >= 2 => {
            let sr = sim.params().sample_rate;
            let mut p = BandParams::from_preset(preset_from_id(cmd[1].round() as u32));
            p.sample_rate = sr;
            sim.set_params(p);
            reset_sim_two_pins(sim);
        }
        3 => {
            reset_sim_two_pins(sim);
        }
        4 => {
            sim.clear_pins();
            sim.reset_circle(Vec3::new(0.0, 0.042, 0.0), false);
        }
        5 if cmd.len() >= 2 => {
            sim.clear_pins();
            sim.reset_twisted_circle(Vec3::new(0.0, 0.032, 0.0), true, cmd[1], 0.001);
        }
        6 if cmd.len() >= 2 => {
            if !sim.is_broken() {
                let n = sim.node_count();
                let span_end = (n / 2).saturating_sub(4).max(4);
                sim.displace_span_for_pluck(2, span_end, Vec3::new(0.0, cmd[1], 0.0));
            }
        }
        7 if cmd.len() >= 6 => {
            let node_idx = cmd[1].max(0.0).round() as usize;
            sim.grab_node(node_idx, Vec3::new(cmd[2], cmd[3], cmd[4]), cmd[5]);
        }
        8 if cmd.len() >= 4 => {
            sim.move_grab(Vec3::new(cmd[1], cmd[2], cmd[3]));
        }
        9 if cmd.len() >= 2 => {
            sim.set_grab_twist_torque(cmd[1]);
        }
        10 => {
            sim.release_grab();
        }
        11 if cmd.len() >= 6 => {
            let idx = cmd[1].max(0.0).round() as usize;
            sim.set_pin(idx, Pin::vertical(cmd[2], cmd[3], cmd[4], cmd[5]));
        }
        12 if cmd.len() >= 5 => {
            let idx = cmd[1].max(0.0).round() as usize;
            sim.move_pin(idx, Vec3::new(cmd[2], 0.0, cmd[3]), cmd[4]);
        }
        13 if cmd.len() >= 2 => {
            let idx = cmd[1].max(0.0).round() as usize;
            if idx < MAX_PINS {
                sim.pins[idx].active = false;
                sim.invalidate_forces();
            }
        }
        _ => {}
    }
}
