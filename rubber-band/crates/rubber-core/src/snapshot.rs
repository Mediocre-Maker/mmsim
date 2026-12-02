//! Compact ~2.5 KB render snapshots for 60 Hz AudioWorklet -> Bevy MessagePort transport,
//! plus telemetry metrics for the web HUD.

use crate::contact::MAX_PINS;
use crate::params::MAX_NODES;

/// Per-node compact GPU-ready snapshot (`40 bytes` per node; 64 nodes = `2,560 bytes`!).
#[repr(C)]
#[derive(Clone, Copy, Debug, Default)]
pub struct NodeSnapshot {
    /// World-space centerline position `[x, y, z]` (meters).
    pub pos: [f32; 3],
    /// Material width director `d1` (unit vector).
    pub d1: [f32; 3],
    /// Material thickness normal `d2` (unit vector).
    pub d2: [f32; 3],
    /// Local stretch ratio `lambda = l / l0` (used for Poisson contraction & stress whitening).
    pub stretch: f32,
}

/// Compact pin snapshot for rendering pin pegs in Bevy.
#[repr(C)]
#[derive(Clone, Copy, Debug, Default)]
pub struct PinSnapshot {
    pub active: u8,
    pub _pad: [u8; 3],
    pub base: [f32; 3],
    pub radius: f32,
    pub height: f32,
}

/// Complete 60 Hz visual + telemetry snapshot passed from `rubber-audio-wasm` to `rubber-bevy`.
///
/// Designed to be copied into a flat `f32`/`u8` buffer without heap allocation (~2.6 KB active payload).
#[derive(Clone, Copy, Debug)]
pub struct RenderSnapshot {
    pub node_count: u32,
    /// Bitmask / boolean per edge (`1` = intact, `0` = fractured).
    pub edge_active: [u8; MAX_NODES],
    pub nodes: [NodeSnapshot; MAX_NODES],
    pub pins: [PinSnapshot; MAX_PINS],
    /// Unstretched reference width `w0` and thickness `t0` (meters).
    pub base_width: f32,
    pub base_thickness: f32,
    pub poisson_ratio: f32,
    pub break_stretch: f32,
    /// Instantaneous telemetry for HUD display.
    pub sim_time_s: f64,
    pub max_stretch: f32,
    pub mean_tension_n: f32,
    pub max_tension_n: f32,
    pub estimated_freq_hz: f32,
    pub is_broken: bool,
    pub active_self_contacts: u32,
}

impl Default for RenderSnapshot {
    fn default() -> Self {
        Self {
            node_count: 64,
            edge_active: [1; MAX_NODES],
            nodes: [NodeSnapshot::default(); MAX_NODES],
            pins: [PinSnapshot::default(); MAX_PINS],
            base_width: 0.0016,
            base_thickness: 0.0011,
            poisson_ratio: 0.49,
            break_stretch: 5.2,
            sim_time_s: 0.0,
            max_stretch: 1.0,
            mean_tension_n: 0.0,
            max_tension_n: 0.0,
            estimated_freq_hz: 0.0,
            is_broken: false,
            active_self_contacts: 0,
        }
    }
}

/// Maximum packed `f32` length for `RenderSnapshot::pack_f32` (`12 + MAX_NODES * 10 + MAX_PINS * 6`).
pub const MAX_PACKED_SNAPSHOT_FLOATS: usize = 12 + MAX_NODES * 10 + MAX_PINS * 6;

impl RenderSnapshot {
    /// Serializes the active portion of `RenderSnapshot` (header + nodes + pins) into a compact
    /// `f32` buffer for zero-copy `MessagePort` transfer in `rubber-audio-wasm`.
    ///
    /// Layout:
    /// - Header: 12 `f32` values (48 B):
    ///   `[node_count, base_width, base_thickness, poisson_ratio, break_stretch,
    ///     max_stretch, mean_tension_n, max_tension_n, estimated_freq_hz, flags,
    ///     active_self_contacts, sim_time_s]`
    /// - Per active node (`node_count * 10` `f32` values):
    ///   `[px, py, pz, d1x, d1y, d1z, d2x, d2y, d2z, stretch_signed]`
    ///   where `stretch_signed < 0.0` encodes `edge_active[i] == 0` (fractured edge).
    /// - Pins (`MAX_PINS * 6` `f32` values):
    ///   `[active, bx, by, bz, radius, height]`
    ///
    /// Total for 64 nodes: `(12 + 640 + 48) * 4 = 2,800 bytes` (~2.73 KB)!
    pub fn pack_f32(&self, out: &mut [f32]) -> usize {
        let n = self.node_count as usize;
        let needed = 12 + n * 10 + MAX_PINS * 6;
        if out.len() < needed {
            return 0;
        }
        out[0] = self.node_count as f32;
        out[1] = self.base_width;
        out[2] = self.base_thickness;
        out[3] = self.poisson_ratio;
        out[4] = self.break_stretch;
        out[5] = self.max_stretch;
        out[6] = self.mean_tension_n;
        out[7] = self.max_tension_n;
        out[8] = self.estimated_freq_hz;
        out[9] = if self.is_broken { 1.0 } else { 0.0 };
        out[10] = self.active_self_contacts as f32;
        out[11] = self.sim_time_s as f32;

        for i in 0..n {
            let base = 12 + i * 10;
            let nd = self.nodes[i];
            out[base] = nd.pos[0];
            out[base + 1] = nd.pos[1];
            out[base + 2] = nd.pos[2];
            out[base + 3] = nd.d1[0];
            out[base + 4] = nd.d1[1];
            out[base + 5] = nd.d1[2];
            out[base + 6] = nd.d2[0];
            out[base + 7] = nd.d2[1];
            out[base + 8] = nd.d2[2];
            let s = nd.stretch.max(0.01);
            out[base + 9] = if self.edge_active[i] != 0 { s } else { -s };
        }

        let pin_offset = 12 + n * 10;
        for pi in 0..MAX_PINS {
            let base = pin_offset + pi * 6;
            let p = self.pins[pi];
            out[base] = if p.active != 0 { 1.0 } else { 0.0 };
            out[base + 1] = p.base[0];
            out[base + 2] = p.base[1];
            out[base + 3] = p.base[2];
            out[base + 4] = p.radius;
            out[base + 5] = p.height;
        }

        needed
    }

    /// Unpacks a compact `f32` buffer created by `pack_f32`.
    pub fn unpack_f32(buf: &[f32]) -> Option<Self> {
        if buf.len() < 12 {
            return None;
        }
        let n = (buf[0].round() as usize).min(MAX_NODES);
        let needed = 12 + n * 10 + MAX_PINS * 6;
        if buf.len() < needed {
            return None;
        }
        let mut snap = Self {
            node_count: n as u32,
            base_width: buf[1],
            base_thickness: buf[2],
            poisson_ratio: buf[3],
            break_stretch: buf[4],
            max_stretch: buf[5],
            mean_tension_n: buf[6],
            max_tension_n: buf[7],
            estimated_freq_hz: buf[8],
            is_broken: buf[9] > 0.5,
            active_self_contacts: buf[10].max(0.0).round() as u32,
            sim_time_s: buf[11] as f64,
            ..Self::default()
        };

        for i in 0..n {
            let base = 12 + i * 10;
            let s_raw = buf[base + 9];
            snap.edge_active[i] = if s_raw >= 0.0 { 1 } else { 0 };
            snap.nodes[i] = NodeSnapshot {
                pos: [buf[base], buf[base + 1], buf[base + 2]],
                d1: [buf[base + 3], buf[base + 4], buf[base + 5]],
                d2: [buf[base + 6], buf[base + 7], buf[base + 8]],
                stretch: s_raw.abs(),
            };
        }

        let pin_offset = 12 + n * 10;
        for pi in 0..MAX_PINS {
            let base = pin_offset + pi * 6;
            snap.pins[pi] = PinSnapshot {
                active: if buf[base] > 0.5 { 1 } else { 0 },
                _pad: [0; 3],
                base: [buf[base + 1], buf[base + 2], buf[base + 3]],
                radius: buf[base + 4],
                height: buf[base + 5],
            };
        }

        Some(snap)
    }
}
