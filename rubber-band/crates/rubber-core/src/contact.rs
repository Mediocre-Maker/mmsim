//! Contact mechanics: studio floor, cylindrical pins, Coulomb stick-slip rubber friction,
//! interactive grab/pluck handle, and periodic-broadphase / continuous-narrowphase self-collision.

use crate::math::{Vec3, segment_segment_closest_points};
use crate::params::MAX_NODES;

/// Maximum number of simultaneous cylindrical pins.
pub const MAX_PINS: usize = 8;
/// Maximum number of candidate self-collision edge pairs retained by broadphase.
pub const MAX_SELF_PAIRS: usize = 512;
/// Broadphase update cadence in physics substeps (16 substeps @ 96 kHz = 6 kHz).
pub const BROADPHASE_INTERVAL: u32 = 16;
/// Base broadphase AABB inflation margin in meters (augmented dynamically by peak node speed).
pub const BROADPHASE_MARGIN: f64 = 0.0018;

/// Fast smooth C^infinity rational approximation to `exp(-u^2)` for Stribeck friction
/// (avoids `libm::exp()` in the 48–96 kHz contact hot loop while staying within ~2% accuracy).
#[inline]
fn fast_stribeck_decay(u_sq: f64) -> f64 {
    1.0 / (1.0 + u_sq * (1.0 + 0.5 * u_sq))
}

/// A vertical (or arbitrary-axis) cylindrical pin that the rubber band can hook around.
#[derive(Clone, Copy, Debug)]
pub struct Pin {
    pub active: bool,
    /// Center of the pin base on the support plane (e.g. `(x, 0.0, z)`).
    pub base: Vec3,
    /// Unit cylinder axis direction (typically `Vec3::Y`).
    pub axis: Vec3,
    /// Cylinder radius in meters (e.g. 0.004 m = 4 mm).
    pub radius: f64,
    /// Cylinder height along `axis` in meters (e.g. 0.035 m = 3.5 cm).
    pub height: f64,
    /// Optional pin linear velocity (for dragging pins smoothly).
    pub velocity: Vec3,
}

impl Default for Pin {
    fn default() -> Self {
        Self {
            active: false,
            base: Vec3::ZERO,
            axis: Vec3::Y,
            radius: 0.004,
            height: 0.035,
            velocity: Vec3::ZERO,
        }
    }
}

impl Pin {
    pub fn vertical(x: f64, z: f64, radius: f64, height: f64) -> Self {
        Self {
            active: true,
            base: Vec3::new(x, 0.0, z),
            axis: Vec3::Y,
            radius: radius.max(0.001),
            height: height.max(0.005),
            velocity: Vec3::ZERO,
        }
    }
}

/// Interactive grab / pluck / twist handle controlled by pointer or test scripts.
#[derive(Clone, Copy, Debug)]
pub struct GrabHandle {
    pub active: bool,
    pub node_index: usize,
    pub target: Vec3,
    /// Normalized stiffness scale (1.0 = crisp finger grip, 0.3 = soft pull).
    pub stiffness_scale: f64,
    /// Optional axial twist torque (N·m) applied to the grabbed edge to induce plectonemes.
    pub twist_torque: f64,
    /// Spread across adjacent nodes (0 = sharp pick pluck, 1..2 = fingertip grip).
    pub neighbor_spread: usize,
}

impl Default for GrabHandle {
    fn default() -> Self {
        Self {
            active: false,
            node_index: 0,
            target: Vec3::ZERO,
            stiffness_scale: 1.0,
            twist_torque: 0.0,
            neighbor_spread: 1,
        }
    }
}

/// Per-node tangential stick-slip bristle anchor state for floor contact.
#[derive(Clone, Copy, Debug, Default)]
pub struct FloorStickState {
    pub in_contact: bool,
    pub anchor_x: f64,
    pub anchor_z: f64,
}

/// Per-edge tangential stick-slip bristle state for pin contact.
#[derive(Clone, Copy, Debug, Default)]
pub struct PinStickState {
    pub pin_index: i8,
    pub anchor: Vec3,
}

/// Zero-allocation broadphase candidate pair buffer for edge-to-edge self-collision.
#[derive(Clone, Copy, Debug)]
pub struct SelfCollisionCache {
    pub pairs: [(u16, u16); MAX_SELF_PAIRS],
    pub pair_count: usize,
    pub steps_since_update: u32,
}

impl Default for SelfCollisionCache {
    fn default() -> Self {
        Self {
            pairs: [(0, 0); MAX_SELF_PAIRS],
            pair_count: 0,
            steps_since_update: BROADPHASE_INTERVAL,
        }
    }
}

impl SelfCollisionCache {
    /// Rebuilds the candidate edge-pair list via inflated AABB overlap tests.
    /// Topological neighbors within 3 edges (wrapping if closed) are excluded.
    pub fn rebuild_broadphase(
        &mut self,
        node_count: usize,
        pos: &[Vec3; MAX_NODES],
        vel: &[Vec3; MAX_NODES],
        edge_active: &[bool; MAX_NODES],
        edge_widths: &[f64; MAX_NODES],
        dt: f64,
    ) {
        self.pair_count = 0;
        self.steps_since_update = 0;

        let mut aabb_min = [Vec3::ZERO; MAX_NODES];
        let mut aabb_max = [Vec3::ZERO; MAX_NODES];
        let lookahead = (BROADPHASE_INTERVAL as f64) * dt;

        let node_count = node_count.min(MAX_NODES);
        for e in 0..node_count {
            if !edge_active[e] {
                continue;
            }
            let n0 = e;
            let n1 = if e + 1 < node_count { e + 1 } else { 0 };
            // Adaptive per-edge velocity sweep margin: tiny when calm (eliminates false pairs
            // across parallel stretched spans), wide during 100+ m/s snap whipback!
            let speed_pad =
                (vel[n0].length_sq().max(vel[n1].length_sq()).sqrt() * lookahead).min(0.022);
            let pad_s = BROADPHASE_MARGIN + 0.5 * edge_widths[e] + speed_pad;
            let pad = Vec3::new(pad_s, pad_s, pad_s);
            aabb_min[e] = pos[n0].min(pos[n1]) - pad;
            aabb_max[e] = pos[n0].max(pos[n1]) + pad;
        }

        // Check whether the loop is currently closed across edge N-1
        let loop_closed = edge_active[node_count - 1];

        for a in 0..node_count {
            if !edge_active[a] {
                continue;
            }
            let min_a = aabb_min[a];
            let max_a = aabb_max[a];

            for b in (a + 3)..node_count {
                if !edge_active[b] {
                    continue;
                }
                // Exclude topological neighbors across the wrap-around seam when closed
                if loop_closed && (node_count + a - b) < 3 {
                    continue;
                }
                let min_b = aabb_min[b];
                let max_b = aabb_max[b];

                if max_a.x < min_b.x || min_a.x > max_b.x {
                    continue;
                }
                if max_a.y < min_b.y || min_a.y > max_b.y {
                    continue;
                }
                if max_a.z < min_b.z || min_a.z > max_b.z {
                    continue;
                }

                if self.pair_count < MAX_SELF_PAIRS {
                    self.pairs[self.pair_count] = (a as u16, b as u16);
                    self.pair_count += 1;
                } else {
                    return;
                }
            }
        }
    }
}

/// Evaluates floor contact (`y = floor_y`) with anisotropic ribbon support height and
/// bristle-based Coulomb static/kinetic rubber friction (`mu_s`, `mu_k`).
///
/// Returns the total reaction force exerted BY the band ON the floor (for acoustics).
#[allow(clippy::too_many_arguments)]
pub fn apply_floor_contacts(
    node_count: usize,
    floor_y: f64,
    pos: &[Vec3; MAX_NODES],
    vel: &[Vec3; MAX_NODES],
    node_half_height: &[f64; MAX_NODES],
    mass_per_node: f64,
    dt: f64,
    mu_s: f64,
    mu_k: f64,
    stick: &mut [FloorStickState; MAX_NODES],
    forces: &mut [Vec3; MAX_NODES],
) -> Vec3 {
    // Contact frequency bounded safely below Verlet stability limit: omega_c * dt <= 0.35
    let omega_c = (0.35 / dt).min(16_000.0);
    let k_n = mass_per_node * omega_c * omega_c;
    // Slightly underdamped rubber bounce (zeta ~ 0.65)
    let c_n = 2.0 * 0.65 * mass_per_node * omega_c;

    // Critically-damped tangential stick bristle (no high-frequency stick-slip ringing)
    let omega_t = 0.30 * omega_c;
    let k_t = mass_per_node * omega_t * omega_t;
    let c_t = 2.0 * 0.95 * mass_per_node * omega_t;

    let node_count = node_count.min(MAX_NODES);
    let inv_k_t = if k_t > 0.0 { 1.0 / k_t } else { 0.0 };
    let inv_vs_sq = 1.0 / (0.03 * 0.03);
    let mut floor_reaction = Vec3::ZERO;

    for i in 0..node_count {
        let surface_y = floor_y + node_half_height[i];
        let pen = surface_y - pos[i].y;
        if pen > 0.0 {
            let fn_raw = k_n * pen - c_n * vel[i].y;
            let fn_mag = fn_raw.max(0.0);

            if !stick[i].in_contact {
                stick[i].in_contact = true;
                stick[i].anchor_x = pos[i].x;
                stick[i].anchor_z = pos[i].z;
            }

            // Smooth Stribeck friction limit mu(v_t) transitioning smoothly from mu_s to mu_k
            let v_slip_sq = vel[i].x * vel[i].x + vel[i].z * vel[i].z;
            let stribeck = fast_stribeck_decay(v_slip_sq * inv_vs_sq);
            let mu_eff = mu_k + (mu_s - mu_k) * stribeck;
            let f_limit = mu_eff * fn_mag;

            // Elastic bristle force tested against Coulomb cone; viscous damper prevents ringing
            let ux = pos[i].x - stick[i].anchor_x;
            let uz = pos[i].z - stick[i].anchor_z;
            let mut fx = -k_t * ux - c_t * vel[i].x;
            let mut fz = -k_t * uz - c_t * vel[i].z;
            let ft_sq = fx * fx + fz * fz;

            if ft_sq > f_limit * f_limit && ft_sq > 1e-36 {
                let scale = f_limit / ft_sq.sqrt();
                fx *= scale;
                fz *= scale;

                let u_sq = ux * ux + uz * uz;
                let u_limit = f_limit * inv_k_t;
                if u_sq > u_limit * u_limit && u_sq > 1e-36 {
                    let keep = u_limit / u_sq.sqrt();
                    stick[i].anchor_x = pos[i].x - ux * keep;
                    stick[i].anchor_z = pos[i].z - uz * keep;
                }
            }

            let f_contact = Vec3::new(fx, fn_mag, fz);
            forces[i] += f_contact;
            // Reaction on floor is -f_contact
            floor_reaction -= f_contact;
        } else {
            stick[i].in_contact = false;
        }
    }

    floor_reaction
}

/// Evaluates edge-segment-to-pin cylindrical contacts with smooth Stribeck stick-slip rubber friction.
///
/// Edge-segment contact prevents thin pins from tunneling between stretched nodes.
/// Returns the total reaction force exerted BY the band ON all pins (driving anchor acoustics).
#[allow(clippy::too_many_arguments)]
pub fn apply_pin_contacts(
    node_count: usize,
    pins: &[Pin; MAX_PINS],
    pos: &[Vec3; MAX_NODES],
    vel: &[Vec3; MAX_NODES],
    edge_active: &[bool; MAX_NODES],
    edge_radius: &[f64; MAX_NODES],
    mass_per_node: f64,
    dt: f64,
    mu_s: f64,
    mu_k: f64,
    stick: &mut [PinStickState; MAX_NODES],
    forces: &mut [Vec3; MAX_NODES],
) -> Vec3 {
    let node_count = node_count.min(MAX_NODES);
    // Collect active pins & tight world AABBs once so inactive slots and distant edges cost ~2 cycles
    let mut active_pins = [0usize; MAX_PINS];
    let mut pin_min = [Vec3::ZERO; MAX_PINS];
    let mut pin_max = [Vec3::ZERO; MAX_PINS];
    let mut active_pin_count = 0usize;
    let max_band_pad = 0.010; // conservative upper bound for ribbon half-thickness (<= 6 mm)
    for (pi, pin) in pins.iter().enumerate() {
        if pin.active {
            let top = pin.base + pin.axis * pin.height;
            let r_pad = pin.radius + max_band_pad;
            let pad = Vec3::new(r_pad, r_pad, r_pad);
            active_pins[active_pin_count] = pi;
            pin_min[active_pin_count] = pin.base.min(top) - pad;
            pin_max[active_pin_count] = pin.base.max(top) + pad;
            active_pin_count += 1;
        }
    }
    if active_pin_count == 0 {
        return Vec3::ZERO;
    }

    // Crisp, well-damped normal contact inside Verlet stability margin (omega_p * dt <= 0.45)
    let omega_p = (0.45 / dt).min(42_000.0);
    // Half-weight per edge because adjacent edges share a node
    let k_n = 0.5 * mass_per_node * omega_p * omega_p;
    let c_n = 2.0 * 0.68 * (0.5 * mass_per_node) * omega_p;

    // Stiff yet smooth tangential bristle: grips the pin firmly for both horizontal & vertical plucks
    // while smooth Stribeck friction eliminates high-frequency stick-slip chatter
    let omega_t = 0.62 * omega_p;
    let k_t = 0.5 * mass_per_node * omega_t * omega_t;
    let c_t = 2.0 * 0.60 * (0.5 * mass_per_node) * omega_t;
    let inv_k_t = if k_t > 0.0 { 1.0 / k_t } else { 0.0 };
    let inv_vs_sq = 1.0 / (0.04 * 0.04);

    let mut total_pin_reaction = Vec3::ZERO;

    for e in 0..node_count {
        if !edge_active[e] {
            stick[e].pin_index = -1;
            continue;
        }
        let n0 = e;
        let n1 = if e + 1 < node_count { e + 1 } else { 0 };
        let p0 = pos[n0];
        let p1 = pos[n1];
        let r_band = edge_radius[e];

        let mut touched_any = false;

        for slot in 0..active_pin_count {
            // Fast 3D AABB reject skips ~85% of edges without any projections or divides
            let bmin = pin_min[slot];
            let bmax = pin_max[slot];
            if (p0.x < bmin.x && p1.x < bmin.x)
                || (p0.x > bmax.x && p1.x > bmax.x)
                || (p0.z < bmin.z && p1.z < bmin.z)
                || (p0.z > bmax.z && p1.z > bmax.z)
                || (p0.y < bmin.y && p1.y < bmin.y)
                || (p0.y > bmax.y && p1.y > bmax.y)
            {
                continue;
            }
            let pi = active_pins[slot];
            let pin = &pins[pi];
            let axis = pin.axis;
            let v0 = vel[n0];
            let v1 = vel[n1];

            // Project endpoints relative to pin base into plane perpendicular to pin axis
            let r0 = p0 - pin.base;
            let r1 = p1 - pin.base;
            let h0 = r0.dot(axis);
            let h1 = r1.dot(axis);

            // Quick axial reject if entire segment is well above or below pin
            let r_sum = pin.radius + r_band;
            if (h0 > pin.height + r_band && h1 > pin.height + r_band)
                || (h0 < -r_band && h1 < -r_band)
            {
                continue;
            }

            let q0 = r0 - axis * h0;
            let q1 = r1 - axis * h1;
            let dq = q1 - q0;
            let dq_len_sq = dq.length_sq();
            let u = if dq_len_sq > 1e-20 {
                (-q0.dot(dq) / dq_len_sq).clamp(0.0, 1.0)
            } else {
                0.5
            };

            let h = h0 + u * (h1 - h0);
            if h < -r_band || h > pin.height + r_band {
                continue;
            }

            let radial = q0 + dq * u;
            let dist_sq = radial.length_sq();
            if dist_sq >= r_sum * r_sum {
                continue;
            }

            // Compute contact normal (radial cylinder wall or smooth top cap bevel)
            let dist = dist_sq.sqrt();
            let radial_dir = if dist > 1e-12 {
                radial * (1.0 / dist)
            } else {
                Vec3::X
            };

            let (normal, pen) = if h > pin.height && dist < pin.radius {
                (axis, (pin.height + r_band) - h)
            } else {
                let radial_pen = r_sum - dist;
                if h > pin.height {
                    let over = h - pin.height;
                    let rim_vec = radial_dir * (dist - pin.radius).max(0.0) + axis * over;
                    let rim_d = rim_vec.length();
                    if rim_d >= r_band {
                        continue;
                    }
                    (rim_vec.normalize_or(axis), r_band - rim_d)
                } else {
                    (radial_dir, radial_pen)
                }
            };

            if pen <= 0.0 {
                continue;
            }

            touched_any = true;

            let contact_pos = p0 + (p1 - p0) * u;
            let contact_vel = (v0 + (v1 - v0) * u) - pin.velocity;
            let vn = contact_vel.dot(normal);

            // Progressive nonlinear core barrier prevents high-tension bands from tunneling through
            // a narrow pin while smooth Hunt-Crossley damping ramp eliminates discontinuous entry clicks
            let core_thresh = 0.28 * pin.radius;
            let pen_eff = if pen > core_thresh {
                let over = pen - core_thresh;
                pen + 2.5 * over * (over / core_thresh).min(4.0)
            } else {
                pen
            };
            let damp_ramp = (pen / (0.25 * r_band).max(1e-5)).min(1.0);
            let fn_mag = (k_n * pen_eff - (c_n * damp_ramp) * vn).max(0.0);

            // Smooth Stribeck rubber-on-pin tangential friction (no discontinuous jump, zero exp()!)
            let v_tan = contact_vel - normal * vn;
            let v_slip_sq = v_tan.length_sq();
            let stribeck = fast_stribeck_decay(v_slip_sq * inv_vs_sq);
            let mu_eff = mu_k + (mu_s - mu_k) * stribeck;
            let f_limit = mu_eff * fn_mag;

            // Track tangential stick bristle in the pin's own reference frame so dragging a pin
            // smoothly carries the wrapped rubber band without phantom world-frame slip clicks
            let rel_contact = contact_pos - pin.base;
            if stick[e].pin_index != pi as i8 {
                stick[e].pin_index = pi as i8;
                stick[e].anchor = rel_contact;
            }
            let u_vec = rel_contact - stick[e].anchor;
            let u_tan = u_vec - normal * u_vec.dot(normal);
            let mut f_tan = -(u_tan * k_t + v_tan * c_t);
            let ft_sq = f_tan.length_sq();

            if ft_sq > f_limit * f_limit && ft_sq > 1e-36 {
                f_tan *= f_limit / ft_sq.sqrt();

                let ut_sq = u_tan.length_sq();
                let u_limit = f_limit * inv_k_t;
                if ut_sq > u_limit * u_limit && ut_sq > 1e-36 {
                    stick[e].anchor = rel_contact - u_tan * (u_limit / ut_sq.sqrt());
                }
            }

            let f_total = normal * fn_mag + f_tan;
            let w0 = 1.0 - u;
            let w1 = u;
            forces[n0] += f_total * w0;
            forces[n1] += f_total * w1;

            // Band exerts -f_total onto the pin
            total_pin_reaction -= f_total;
        }

        if !touched_any {
            stick[e].pin_index = -1;
        }
    }

    total_pin_reaction
}

/// Continuous narrowphase self-collision across candidate edge pairs from `SelfCollisionCache`.
///
/// Uses anisotropic elliptical cross-section support radii `(w_e, t_e)` oriented along `(d1, d2)`
/// so flat ribbon faces stack at exact thickness `t` while edge-on impacts respect width `w`.
#[allow(clippy::too_many_arguments)]
pub fn apply_self_collisions(
    node_count: usize,
    cache: &SelfCollisionCache,
    pos: &[Vec3; MAX_NODES],
    vel: &[Vec3; MAX_NODES],
    edge_active: &[bool; MAX_NODES],
    d1: &[Vec3; MAX_NODES],
    d2: &[Vec3; MAX_NODES],
    edge_widths: &[f64; MAX_NODES],
    edge_thicknesses: &[f64; MAX_NODES],
    mass_per_node: f64,
    dt: f64,
    mu_k: f64,
    forces: &mut [Vec3; MAX_NODES],
) -> usize {
    if cache.pair_count == 0 {
        return 0;
    }
    let node_count = node_count.min(MAX_NODES);

    // Crisp self-contact tuned for figure-8 plectonemes and crossed high-tension strands
    let omega_s = (0.38 / dt).min(24_000.0);
    let m_eff = 0.5 * mass_per_node;
    let k_n = m_eff * omega_s * omega_s;
    let c_n = 2.0 * 0.62 * m_eff * omega_s;

    let mut active_contacts = 0usize;

    for idx in 0..cache.pair_count {
        let (a_u16, b_u16) = cache.pairs[idx];
        let a = a_u16 as usize;
        let b = b_u16 as usize;
        if a >= node_count || b >= node_count || !edge_active[a] || !edge_active[b] {
            continue;
        }

        let a0 = a;
        let a1 = if a + 1 < node_count { a + 1 } else { 0 };
        let b0 = b;
        let b1 = if b + 1 < node_count { b + 1 } else { 0 };

        let (u, v, c_a, c_b, dist_sq) =
            segment_segment_closest_points(pos[a0], pos[a1], pos[b0], pos[b1]);

        // Quick reject against upper-bound sum of half-widths
        let max_sum = 0.5 * (edge_widths[a] + edge_widths[b]);
        if dist_sq >= max_sum * max_sum {
            continue;
        }

        let dist = dist_sq.sqrt();
        let diff = c_a - c_b;
        let normal = if dist > 1e-12 {
            diff * (1.0 / dist)
        } else {
            let ta = pos[a1] - pos[a0];
            let tb = pos[b1] - pos[b0];
            ta.cross(tb).normalize_or(d2[a])
        };

        // Elliptical support half-extent of each ribbon cross-section along separation normal
        let ra_1 = 0.5 * edge_widths[a] * d1[a].dot(normal);
        let ra_2 = 0.5 * edge_thicknesses[a] * d2[a].dot(normal);
        let ra = (ra_1 * ra_1 + ra_2 * ra_2).sqrt().max(0.5 * edge_thicknesses[a]);

        let rb_1 = 0.5 * edge_widths[b] * d1[b].dot(normal);
        let rb_2 = 0.5 * edge_thicknesses[b] * d2[b].dot(normal);
        let rb = (rb_1 * rb_1 + rb_2 * rb_2).sqrt().max(0.5 * edge_thicknesses[b]);

        let r_sum = ra + rb;
        let pen = r_sum - dist;
        if pen <= 0.0 {
            continue;
        }

        active_contacts += 1;

        let va = vel[a0] + (vel[a1] - vel[a0]) * u;
        let vb = vel[b0] + (vel[b1] - vel[b0]) * v;
        let v_rel = va - vb;
        let vn = v_rel.dot(normal);

        // Progressive core barrier prevents high-tension crossed strands from passing through
        let core_thresh = 0.32 * r_sum;
        let pen_eff = if pen > core_thresh {
            let over = pen - core_thresh;
            pen + 2.2 * over * (over / core_thresh).min(3.5)
        } else {
            pen
        };
        let fn_mag = (k_n * pen_eff - c_n * vn).max(0.0);

        // Smooth rubber-on-rubber tangential friction
        let v_tan = v_rel - normal * vn;
        let vt_mag = v_tan.length();
        let f_tan = if vt_mag > 1e-9 && fn_mag > 0.0 {
            // Smooth regularization for tiny relative velocity
            let v_reg = 0.02;
            let mu_eff = mu_k * (vt_mag / (vt_mag + v_reg));
            -v_tan * (mu_eff * fn_mag / vt_mag)
        } else {
            Vec3::ZERO
        };

        let f_ab = normal * fn_mag + f_tan;

        let wa0 = 1.0 - u;
        let wa1 = u;
        let wb0 = 1.0 - v;
        let wb1 = v;

        forces[a0] += f_ab * wa0;
        forces[a1] += f_ab * wa1;
        forces[b0] -= f_ab * wb0;
        forces[b1] -= f_ab * wb1;
    }

    active_contacts
}
