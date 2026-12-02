//! Ultra-lightweight `wasm-bindgen` engine loaded standalone inside an `AudioWorkletProcessor`.
//!
//! Runs `rubber-core::RubberSim` as the authoritative 48–96 kHz physics + acoustics loop,
//! fills 128-sample Web Audio buffers with zero heap allocations, applies flat numeric UI/pointer
//! commands, and packs ~2.7 KB 60 Hz `RenderSnapshot` buffers for `MessagePort` transfer.

use rubber_core::{
    BandParams, BandPreset, MAX_PACKED_SNAPSHOT_FLOATS, RenderSnapshot, RubberSim,
    command::{apply_wire_command, reset_sim_two_pins},
};
use wasm_bindgen::prelude::*;

/// Authoritative AudioWorklet physics & acoustics engine instance.
#[wasm_bindgen]
pub struct RubberAudioEngine {
    sim: RubberSim,
    snap: RenderSnapshot,
    muted: bool,
    master_gain: f32,
}

#[wasm_bindgen]
impl RubberAudioEngine {
    /// Creates a new engine locked to the AudioContext's actual hardware `sample_rate` (e.g. 48000).
    #[wasm_bindgen(constructor)]
    pub fn new(sample_rate: u32) -> Self {
        let mut params = BandParams::from_preset(BandPreset::ThinStationery);
        params.sample_rate = sample_rate.clamp(24_000, 192_000);
        let mut sim = RubberSim::new(params);
        reset_sim_two_pins(&mut sim);

        let mut snap = RenderSnapshot::default();
        sim.write_snapshot(&mut snap);

        Self {
            sim,
            snap,
            muted: false,
            master_gain: 0.92,
        }
    }

    /// Restores full state exported from the main-thread Bevy fallback simulator on first click
    /// (seamless handover without visual pop or lost pins/drag).
    pub fn import_state(&mut self, state_f64: &[f64]) -> bool {
        let target_sr = self.sim.params().sample_rate;
        let ok = self.sim.import_state_f64(state_f64, Some(target_sr));
        if ok {
            self.sim.write_snapshot(&mut self.snap);
        }
        ok
    }

    /// Applies a compact numeric command packet (`[tag, arg0, ...]`) with zero allocations.
    pub fn apply_command(&mut self, cmd: &[f64]) {
        apply_wire_command(&mut self.sim, cmd);
    }

    /// Mutes/unmutes output audio while continuing authoritative physics.
    pub fn set_muted(&mut self, muted: bool) {
        self.muted = muted;
    }

    /// Sets master output gain `[0.0 .. 1.5]`.
    pub fn set_gain(&mut self, gain: f32) {
        self.master_gain = gain.clamp(0.0, 1.5);
    }

    /// Advances the Cosserat physics + physics-emergent acoustics by `out_mono.len()` samples
    /// (typically 128 samples per AudioWorklet quantum) with **zero heap allocations**.
    ///
    /// Returns the block RMS level for HUD metering.
    pub fn process_block(&mut self, out_mono: &mut [f32]) -> f32 {
        self.sim.step_block(out_mono);

        let gain = if self.muted { 0.0 } else { self.master_gain };
        let mut sum_sq = 0.0f32;
        for s in out_mono.iter_mut() {
            let v = *s * gain;
            *s = v;
            sum_sq += v * v;
        }
        let n = out_mono.len().max(1) as f32;
        (sum_sq / n).sqrt()
    }

    /// Maximum `f32` elements needed to pack a `RenderSnapshot`.
    pub fn max_snapshot_len() -> usize {
        MAX_PACKED_SNAPSHOT_FLOATS
    }

    /// Writes the current ~2.7 KB `RenderSnapshot` into a pre-allocated JS `Float32Array`
    /// with **zero heap allocations** inside the AudioWorklet hot path.
    /// Returns the number of `f32` elements written.
    pub fn write_snapshot_into(&mut self, out: &mut [f32]) -> usize {
        self.sim.write_snapshot(&mut self.snap);
        self.snap.pack_f32(out)
    }

    /// Returns the current internal physics update rate in Hz (e.g. 48_000 or 96_000).
    pub fn physics_rate_hz(&self) -> f64 {
        (self.sim.params().sample_rate as f64) * (self.sim.derived().substeps_per_sample as f64)
    }

    /// Returns the current worst-case elastic Courant number (`< 1.0`).
    pub fn cfl_max(&self) -> f64 {
        self.sim.current_cfl().max_elastic_cfl
    }
}
