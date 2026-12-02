//! Closed-loop Cosserat elastic ribbon simulation with explicit symplectic Velocity-Verlet
//! integration at 48–96 kHz, hyperelastic J-curve tension, anisotropic bending/torsion,
//! Poisson cross-section contraction, Kelvin-Voigt viscoelasticity, contacts, self-collision,
//! fracture/whipback, and direct physics-emergent acoustic output.

use crate::acoustics::{AIR_DENSITY, AcousticRadiator, AcousticSample};
use crate::contact::{
    BROADPHASE_INTERVAL, FloorStickState, GrabHandle, MAX_PINS, Pin, PinStickState,
    SelfCollisionCache, apply_floor_contacts, apply_pin_contacts, apply_self_collisions,
};
use crate::material::{
    contracted_cross_section_fast, gent_stress, gent_stress_and_energy,
};
use crate::math::{Quat, Vec3};
use crate::params::{BandParams, CflDiagnostics, DerivedProps, MAX_NODES};
use crate::snapshot::{NodeSnapshot, PinSnapshot, RenderSnapshot};

/// Energy decomposition for conservative Velocity-Verlet verification.
#[derive(Clone, Copy, Debug, Default)]
pub struct EnergyBreakdown {
    pub kinetic_linear: f64,
    pub kinetic_rotational: f64,
    pub elastic_stretch: f64,
    pub elastic_bend_twist: f64,
    pub elastic_shear: f64,
    pub potential_gravity: f64,
}

impl EnergyBreakdown {
    #[inline]
    pub fn total(&self) -> f64 {
        self.kinetic_linear
            + self.kinetic_rotational
            + self.elastic_stretch
            + self.elastic_bend_twist
            + self.elastic_shear
            + self.potential_gravity
    }
}

/// Complete authoritative rubber band physics + acoustics simulator.
///
/// All arrays are fixed-capacity (`MAX_NODES = 96`) so `step_sample` and `step_block`
/// perform **zero heap allocations**.
#[derive(Clone, Debug)]
pub struct RubberSim {
    params: BandParams,
    derived: DerivedProps,

    // Nodal translational state (0..node_count)
    pub pos: [Vec3; MAX_NODES],
    pub vel: [Vec3; MAX_NODES],
    forces: [Vec3; MAX_NODES],
    last_accel: [Vec3; MAX_NODES],

    // Edge rotational Cosserat state (edge e connects node e -> (e + 1) % n)
    pub quat: [Quat; MAX_NODES],
    pub ang_vel: [Vec3; MAX_NODES], // body-frame angular velocity Omega
    body_torques: [Vec3; MAX_NODES],
    pub edge_active: [bool; MAX_NODES],
    /// Deterministic microscopic per-edge strength factor (~0.985..1.015) so uniform
    /// overstretching initiates a clean single-point fracture instead of shattering all edges.
    edge_strength_factor: [f64; MAX_NODES],

    // Cached per-edge geometric/material state (updated every substep, reused by contacts/acoustics/snapshots)
    edge_d1: [Vec3; MAX_NODES],
    edge_d2: [Vec3; MAX_NODES],
    edge_stretch: [f64; MAX_NODES],
    edge_tension: [f64; MAX_NODES],
    edge_width_cur: [f64; MAX_NODES],
    edge_thick_cur: [f64; MAX_NODES],
    edge_pin_radius: [f64; MAX_NODES],
    node_half_height: [f64; MAX_NODES],

    // Environment & interaction
    pub floor_y: f64,
    pub floor_enabled: bool,
    pub pins: [Pin; MAX_PINS],
    pub grab: GrabHandle,
    floor_stick: [FloorStickState; MAX_NODES],
    pin_stick: [PinStickState; MAX_NODES],
    self_collision: SelfCollisionCache,

    // Acoustics & telemetry
    pub acoustics: AcousticRadiator,
    pub sim_time_s: f64,
    pub total_substeps: u64,
    pub fracture_count: u32,
    pub last_fracture_time_s: f64,
    pub last_self_contacts: usize,
    pub last_anchor_force: Vec3,
    pub last_acoustic: AcousticSample,
    forces_valid: bool,
}

impl RubberSim {
    /// Creates a new simulator initialized as a stress-free circular rubber band
    /// resting just above the floor (`y = 0`).
    pub fn new(params: BandParams) -> Self {
        let params = params.sanitized();
        let derived = params.derived();
        let mut edge_strength_factor = [1.0; MAX_NODES];
        for (i, slot) in edge_strength_factor.iter_mut().enumerate() {
            // Deterministic pseudo-variation +/-1.5% so symmetric over-stretch snaps cleanly at one weakest link
            let phase = (i as f64) * 2.399_963_229_7;
            *slot = 1.0 + 0.015 * (phase * 7.3).sin();
        }

        let mut sim = Self {
            acoustics: AcousticRadiator::new(params.sample_rate),
            params,
            derived,
            pos: [Vec3::ZERO; MAX_NODES],
            vel: [Vec3::ZERO; MAX_NODES],
            forces: [Vec3::ZERO; MAX_NODES],
            last_accel: [Vec3::ZERO; MAX_NODES],
            quat: [Quat::IDENTITY; MAX_NODES],
            ang_vel: [Vec3::ZERO; MAX_NODES],
            body_torques: [Vec3::ZERO; MAX_NODES],
            edge_active: [true; MAX_NODES],
            edge_strength_factor,
            edge_d1: [Vec3::X; MAX_NODES],
            edge_d2: [Vec3::Y; MAX_NODES],
            edge_stretch: [1.0; MAX_NODES],
            edge_tension: [0.0; MAX_NODES],
            edge_width_cur: [params.width; MAX_NODES],
            edge_thick_cur: [params.thickness; MAX_NODES],
            edge_pin_radius: [0.5 * params.thickness; MAX_NODES],
            node_half_height: [0.5 * params.thickness; MAX_NODES],
            floor_y: 0.0,
            floor_enabled: true,
            pins: [Pin::default(); MAX_PINS],
            grab: GrabHandle::default(),
            floor_stick: [FloorStickState::default(); MAX_NODES],
            pin_stick: [PinStickState { pin_index: -1, anchor: Vec3::ZERO }; MAX_NODES],
            self_collision: SelfCollisionCache::default(),
            sim_time_s: 0.0,
            total_substeps: 0,
            fracture_count: 0,
            last_fracture_time_s: -1.0,
            last_self_contacts: 0,
            last_anchor_force: Vec3::ZERO,
            last_acoustic: AcousticSample::default(),
            forces_valid: false,
        };

        sim.reset_circle(Vec3::new(0.0, 0.008, 0.0), false);
        sim
    }

    #[inline]
    pub fn params(&self) -> &BandParams {
        &self.params
    }

    #[inline]
    pub fn derived(&self) -> &DerivedProps {
        &self.derived
    }

    #[inline]
    pub fn node_count(&self) -> usize {
        self.params.node_count
    }

    #[inline]
    pub fn is_broken(&self) -> bool {
        self.fracture_count > 0
    }

    /// Updates physical parameters smoothly in real time without resetting band positions
    /// (unless `node_count` or `sample_rate` changed).
    pub fn set_params(&mut self, new_params: BandParams) {
        let sanitized = new_params.sanitized();
        let node_count_changed = sanitized.node_count != self.params.node_count;
        let sample_rate_changed = sanitized.sample_rate != self.params.sample_rate;

        self.params = sanitized;
        self.derived = self.params.derived();

        if sample_rate_changed {
            self.acoustics = AcousticRadiator::new(self.params.sample_rate);
        }

        if node_count_changed {
            self.reset_circle(Vec3::new(0.0, 0.008, 0.0), false);
        } else {
            self.forces_valid = false;
        }
    }

    /// Computes CFL diagnostics at the current peak stretch across active edges.
    pub fn current_cfl(&self) -> CflDiagnostics {
        let mut max_lambda = 1.0f64;
        for e in 0..self.params.node_count {
            if self.edge_active[e] {
                max_lambda = max_lambda.max(self.edge_stretch[e]);
            }
        }
        self.params.cfl_diagnostics(max_lambda)
    }

    /// Clears all pins.
    pub fn clear_pins(&mut self) {
        for pin in &mut self.pins {
            pin.active = false;
        }
        for s in &mut self.pin_stick {
            s.pin_index = -1;
        }
        self.forces_valid = false;
    }

    /// Sets a vertical cylindrical pin at slot `index` (`0..MAX_PINS`).
    pub fn set_pin(&mut self, index: usize, pin: Pin) {
        if index < MAX_PINS {
            self.pins[index] = pin;
            self.forces_valid = false;
        }
    }

    /// Moves an existing pin (updating its velocity for smooth drag physics).
    pub fn move_pin(&mut self, index: usize, new_base: Vec3, dt_ui: f64) {
        if index < MAX_PINS && self.pins[index].active {
            if dt_ui > 1e-6 {
                self.pins[index].velocity = (new_base - self.pins[index].base) / dt_ui;
            } else {
                self.pins[index].velocity = Vec3::ZERO;
            }
            self.pins[index].base = new_base;
        }
    }

    /// Activates the interactive grab handle on the specified node.
    pub fn grab_node(&mut self, node_index: usize, target: Vec3, stiffness_scale: f64) {
        let n = self.params.node_count;
        self.grab = GrabHandle {
            active: true,
            node_index: node_index % n,
            target,
            stiffness_scale: stiffness_scale.clamp(0.05, 3.0),
            twist_torque: 0.0,
            neighbor_spread: 1,
        };
    }

    /// Updates grab handle target position.
    pub fn move_grab(&mut self, target: Vec3) {
        if self.grab.active {
            self.grab.target = target;
        }
    }

    /// Sets axial twist torque on the grabbed segment (induces twisting & figure-8 plectonemes).
    pub fn set_grab_twist_torque(&mut self, torque_nm: f64) {
        if self.grab.active {
            self.grab.twist_torque = torque_nm;
        }
    }

    /// Cleanly releases the grab handle (for snapping/plucking).
    pub fn release_grab(&mut self) {
        self.grab.active = false;
        self.grab.twist_torque = 0.0;
    }

    /// Finds the nearest node to a 3D world point.
    pub fn nearest_node(&self, point: Vec3) -> (usize, f64) {
        let mut best_idx = 0;
        let mut best_d2 = f64::INFINITY;
        for i in 0..self.params.node_count {
            let d2 = (self.pos[i] - point).length_sq();
            if d2 < best_d2 {
                best_d2 = d2;
                best_idx = i;
            }
        }
        (best_idx, best_d2.sqrt())
    }

    /// Resets the band to a smooth circular loop in the XZ plane at `center`.
    ///
    /// - `standing_on_edge = false`: lies flat (thickness normal `d2 = +Y`, width radial).
    /// - `standing_on_edge = true`: stands on edge like a freshly cut latex ring (`d1 = +Y`, thickness radial).
    pub fn reset_circle(&mut self, center: Vec3, standing_on_edge: bool) {
        self.reset_twisted_circle(center, standing_on_edge, 0.0, 0.0);
    }

    /// Resets the band to a circular loop with `full_twists` turns of initial twist around `d3`
    /// and optional small out-of-plane perturbation amplitude `perturb_y` (for plectoneme testing).
    pub fn reset_twisted_circle(
        &mut self,
        center: Vec3,
        standing_on_edge: bool,
        full_twists: f64,
        perturb_y: f64,
    ) {
        let n = self.params.node_count;
        let l0 = self.derived.l0;
        // Exact polygon circumradius so chord length == l0 identically (lambda = 1.000000)
        let d_theta = 2.0 * core::f64::consts::PI / (n as f64);
        let radius = l0 / (2.0 * (0.5 * d_theta).sin());

        self.clear_dynamic_state();

        for i in 0..n {
            let theta = (i as f64) * d_theta;
            let py = perturb_y * (2.0 * theta).sin();
            self.pos[i] = Vec3::new(
                center.x + radius * theta.cos(),
                center.y + py,
                center.z + radius * theta.sin(),
            );
            self.vel[i] = Vec3::ZERO;
            self.edge_active[i] = true;
        }

        // Closed non-Möbius ribbon requires an integer number of full 2*pi twist turns so
        // frame 0 and frame N-1 meet seamlessly with zero discontinuity.
        let twists_int = full_twists.round();

        // Build edge material frames aligned to actual edge tangents, applying requested twist
        for e in 0..n {
            let n0 = e;
            let n1 = (e + 1) % n;
            let d3 = (self.pos[n1] - self.pos[n0]).normalize_or(Vec3::Z);
            let mid_theta = ((e as f64) + 0.5) * d_theta;

            let (base_d1, base_d2) = if standing_on_edge {
                // d1 along +Y (re-orthogonalized against d3), d2 = d3 x d1
                let d1 = (Vec3::Y - d3 * Vec3::Y.dot(d3)).normalize_or(Vec3::Y);
                let d2 = d3.cross(d1).normalize_or(Vec3::X);
                (d1, d2)
            } else {
                // d2 along +Y (flat on floor), d1 = d2 x d3
                let d2 = (Vec3::Y - d3 * Vec3::Y.dot(d3)).normalize_or(Vec3::Y);
                let d1 = d2.cross(d3).normalize_or(Vec3::X);
                (d1, d2)
            };

            let twist_angle = twists_int * mid_theta;
            let ct = twist_angle.cos();
            let st = twist_angle.sin();
            let d1 = base_d1 * ct + base_d2 * st;
            let d2 = base_d2 * ct - base_d1 * st;
            self.quat[e] = Quat::from_basis(d1, d2, d3);
            self.ang_vel[e] = Vec3::ZERO;
        }

        self.refresh_initial_forces();
    }

    /// Initializes the band stretched cleanly around two vertical pins located at
    /// `(-pin_sep/2, 0, 0)` and `(+pin_sep/2, 0, 0)` as a uniform-stretch stadium loop.
    ///
    /// Returns the approximate uniform initial stretch `lambda_init`.
    pub fn setup_two_pin_stretch(
        &mut self,
        pin_sep: f64,
        pin_radius: f64,
        pin_height: f64,
        band_y: f64,
    ) -> f64 {
        let n = self.params.node_count;
        self.clear_dynamic_state();
        self.clear_pins();

        let half_sep = 0.5 * pin_sep.max(2.5 * pin_radius);
        self.pins[0] = Pin::vertical(-half_sep, 0.0, pin_radius, pin_height);
        self.pins[1] = Pin::vertical(half_sep, 0.0, pin_radius, pin_height);

        // Compute exact stadium perimeter with band centerline sitting cleanly outside pin surface
        let r_wrap = pin_radius + 0.52 * self.params.thickness;
        let straight_len = 2.0 * half_sep;
        let arc_len = core::f64::consts::PI * r_wrap;
        let total_perim = 2.0 * straight_len + 2.0 * arc_len;

        // Place N nodes at uniform arc-length spacing around the stadium:
        // Segment 0: top straight (+Z = +r_wrap) from x = -half_sep to +half_sep
        // Segment 1: right semicircle around (+half_sep, 0) from angle +pi/2 down to -pi/2
        // Segment 2: bottom straight (-Z = -r_wrap) from x = +half_sep to -half_sep
        // Segment 3: left semicircle around (-half_sep, 0) from angle -pi/2 down to -3pi/2
        for i in 0..n {
            let s = (i as f64) * (total_perim / (n as f64));
            let (x, z) = if s < straight_len {
                (-half_sep + s, r_wrap)
            } else if s < straight_len + arc_len {
                let a = (s - straight_len) / r_wrap; // 0..pi
                let theta = 0.5 * core::f64::consts::PI - a;
                (half_sep + r_wrap * theta.cos(), r_wrap * theta.sin())
            } else if s < 2.0 * straight_len + arc_len {
                let u = s - (straight_len + arc_len);
                (half_sep - u, -r_wrap)
            } else {
                let a = (s - (2.0 * straight_len + arc_len)) / r_wrap;
                let theta = -0.5 * core::f64::consts::PI - a;
                (-half_sep + r_wrap * theta.cos(), r_wrap * theta.sin())
            };
            self.pos[i] = Vec3::new(x, band_y, z);
            self.vel[i] = Vec3::ZERO;
            self.edge_active[i] = true;
        }

        // Standing-on-edge frames (width axis d1 = +Y, wrapping cleanly around vertical pins!)
        for e in 0..n {
            let n0 = e;
            let n1 = (e + 1) % n;
            let d3 = (self.pos[n1] - self.pos[n0]).normalize_or(Vec3::X);
            let d1 = (Vec3::Y - d3 * Vec3::Y.dot(d3)).normalize_or(Vec3::Y);
            let d2 = d3.cross(d1).normalize_or(Vec3::Z);
            self.quat[e] = Quat::from_basis(d1, d2, d3);
            self.ang_vel[e] = Vec3::ZERO;
        }

        self.refresh_initial_forces();
        total_perim / self.params.circumference
    }

    /// Applies an instantaneous smooth triangular/sinusoidal pluck displacement to a span
    /// (typically one half-span of a two-pin stretched band) and zeroes velocities so
    /// the band releases cleanly on the next step.
    pub fn displace_span_for_pluck(
        &mut self,
        start_node: usize,
        end_node: usize,
        peak_displacement: Vec3,
    ) {
        let n = self.params.node_count;
        if start_node >= n || end_node >= n || end_node <= start_node + 1 {
            return;
        }
        let span = (end_node - start_node) as f64;
        for i in (start_node + 1)..end_node {
            let u = ((i - start_node) as f64) / span;
            // Smooth plucked-string profile (sin(pi * u)^1.15 mixes fundamental + rich low harmonics)
            let shape = (core::f64::consts::PI * u).sin();
            self.pos[i] += peak_displacement * shape;
        }
        // Re-align directors along displaced tangents so initial shear is zero
        for e in start_node..end_node {
            let n0 = e;
            let n1 = (e + 1) % n;
            let d3 = (self.pos[n1] - self.pos[n0]).normalize_or(Vec3::X);
            let (old_d1, _, _) = self.quat[e].directors();
            let d1 = (old_d1 - d3 * old_d1.dot(d3)).normalize_or(Vec3::Y);
            let d2 = d3.cross(d1).normalize_or(Vec3::Z);
            self.quat[e] = Quat::from_basis(d1, d2, d3);
        }
        self.forces_valid = false;
        self.refresh_initial_forces();
    }

    /// Advances the physics by one audio sample (`substeps_per_sample` internal symplectic steps)
    /// and synthesizes the corresponding physics-emergent 48 kHz acoustic sample.
    ///
    /// Performs **zero heap allocations**.
    #[inline]
    pub fn step_sample(&mut self) -> f32 {
        if !self.forces_valid {
            self.refresh_initial_forces();
        }
        if (self.total_substeps & 63) == 0 {
            self.update_adaptive_substeps();
        }

        let substeps = self.derived.substeps_per_sample;
        let dt = self.derived.dt;
        let inv_sub = 1.0 / (substeps as f64);

        let mut anchor_force_sum = Vec3::ZERO;
        for _ in 0..substeps {
            anchor_force_sum += self.substep(dt);
        }

        // Compute aeroacoustic dipole radiation once per audio sample (48 kHz output)
        let (dipole_far, dipole_near) = self.compute_dipole_radiation();

        // Boxcar anti-aliasing average of anchor force over substeps
        let sample = self.acoustics.process_sample(
            dipole_far,
            dipole_near,
            anchor_force_sum * inv_sub,
        );
        self.last_acoustic = sample;
        sample.pcm
    }

    /// Fills an output audio block (e.g. 128 samples in AudioWorklet) with zero allocations.
    /// Dynamically adapts `substeps_per_sample` (48 kHz base -> 96 kHz+ when stretched into
    /// steep J-curve stiffening) so CPU stays low at rest and CFL stays guaranteed stable under load.
    pub fn step_block(&mut self, out_pcm: &mut [f32]) {
        self.update_adaptive_substeps();
        for slot in out_pcm.iter_mut() {
            *slot = self.step_sample();
        }
    }

    /// Re-evaluates the minimum CFL-safe `substeps_per_sample` from the current peak edge stretch.
    #[inline]
    fn update_adaptive_substeps(&mut self) {
        let mut max_lambda = 1.0f64;
        for e in 0..self.params.node_count {
            if self.edge_active[e] {
                max_lambda = max_lambda.max(self.edge_stretch[e]);
            }
        }
        // Include 1.25x safety headroom for sudden stretch spikes within the 2.67 ms audio block
        let check_lambda = (max_lambda * 1.22).min(self.params.break_stretch * 1.05);
        let needed = BandParams::compute_substeps_for_stretch(
            self.params.youngs_modulus,
            self.derived.gent_jm,
            self.params.density,
            self.derived.l0,
            self.params.sample_rate,
            self.params.min_substeps_per_sample,
            check_lambda,
        );
        if needed != self.derived.substeps_per_sample {
            self.derived.substeps_per_sample = needed;
            self.derived.dt = (1.0 / (self.params.sample_rate as f64)) / (needed as f64);
        }
    }

    /// Computes exact mechanical energy breakdown (kinetic + stretch + bend/twist + shear + gravity).
    pub fn energy_breakdown(&self) -> EnergyBreakdown {
        let n = self.params.node_count;
        let d = &self.derived;
        let m = d.mass_per_node;
        let mut eb = EnergyBreakdown::default();

        for i in 0..n {
            eb.kinetic_linear += 0.5 * m * self.vel[i].length_sq();
            eb.potential_gravity += m * self.params.gravity * (self.pos[i].y - self.floor_y);
        }

        for e in 0..n {
            if !self.edge_active[e] {
                continue;
            }
            let w = self.ang_vel[e];
            eb.kinetic_rotational += 0.5
                * (d.rot_inertia_1 * w.x * w.x
                    + d.rot_inertia_2 * w.y * w.y
                    + d.rot_inertia_3 * w.z * w.z);

            let n0 = e;
            let n1 = (e + 1) % n;
            let edge_vec = self.pos[n1] - self.pos[n0];
            let len = edge_vec.length().max(1e-12);
            let lambda = len / d.l0;
            let (_, energy_density) =
                gent_stress_and_energy(self.params.youngs_modulus, d.gent_jm, lambda);
            eb.elastic_stretch += energy_density * d.area0 * d.l0;

            let tangent = edge_vec * (1.0 / len);
            let (d1, d2, d3) = self.quat[e].directors();
            let s1 = d1.dot(tangent);
            let s2 = d2.dot(tangent);
            let s3 = d3.dot(tangent);
            eb.elastic_shear +=
                0.5 * d.l0 * (d.shear_stiff_1 * s1 * s1 + d.shear_stiff_2 * s2 * s2);
            if s3 < 0.0 {
                let k_flip = d.shear_stiff_1.min(d.shear_stiff_2);
                eb.elastic_shear += k_flip * d.l0 * s3 * s3;
            }
        }

        for i in 0..n {
            let e_prev = (i + n - 1) % n;
            let e_next = i;
            if !self.edge_active[e_prev] || !self.edge_active[e_next] {
                continue;
            }
            let mut q_rel = self.quat[e_prev].conjugate().mul_quat(self.quat[e_next]);
            if q_rel.w < 0.0 {
                q_rel = Quat::new(-q_rel.w, -q_rel.x, -q_rel.y, -q_rel.z);
            }
            let v = q_rel.imag();
            eb.elastic_bend_twist += (2.0 / d.l0)
                * (d.bend_stiff_1 * v.x * v.x
                    + d.bend_stiff_2 * v.y * v.y
                    + d.twist_stiff * v.z * v.z);
        }

        eb
    }

    /// Populates a compact `RenderSnapshot` (~2.5 KB when packed) for Bevy rendering & HUD.
    pub fn write_snapshot(&self, snap: &mut RenderSnapshot) {
        let n = self.params.node_count;
        snap.node_count = n as u32;
        snap.base_width = self.params.width as f32;
        snap.base_thickness = self.params.thickness as f32;
        snap.poisson_ratio = self.params.poisson_ratio as f32;
        snap.break_stretch = self.params.break_stretch as f32;
        snap.sim_time_s = self.sim_time_s;
        snap.is_broken = self.is_broken();
        snap.active_self_contacts = self.last_self_contacts as u32;

        let mut max_stretch = 0.0f64;
        let mut max_tension = 0.0f64;
        let mut taut_tension_sum = 0.0f64;
        let mut taut_stretch_sum = 0.0f64;
        let mut taut_count = 0usize;

        for i in 0..n {
            snap.edge_active[i] = if self.edge_active[i] { 1 } else { 0 };

            // Average adjacent active edge frames for smooth vertex shading normals
            let e_prev = (i + n - 1) % n;
            let e_next = i;
            let (d1, d2, stretch) = match (self.edge_active[e_prev], self.edge_active[e_next]) {
                (true, true) => {
                    let d1_avg = (self.edge_d1[e_prev] + self.edge_d1[e_next])
                        .normalize_or(self.edge_d1[e_next]);
                    let d2_avg = (self.edge_d2[e_prev] + self.edge_d2[e_next])
                        .normalize_or(self.edge_d2[e_next]);
                    let s = 0.5 * (self.edge_stretch[e_prev] + self.edge_stretch[e_next]);
                    (d1_avg, d2_avg, s)
                }
                (true, false) => (self.edge_d1[e_prev], self.edge_d2[e_prev], self.edge_stretch[e_prev]),
                (false, true) => (self.edge_d1[e_next], self.edge_d2[e_next], self.edge_stretch[e_next]),
                (false, false) => (Vec3::X, Vec3::Y, 1.0),
            };

            snap.nodes[i] = NodeSnapshot {
                pos: self.pos[i].to_f32_array(),
                d1: d1.to_f32_array(),
                d2: d2.to_f32_array(),
                stretch: stretch as f32,
            };

            if self.edge_active[i] {
                let s = self.edge_stretch[i];
                let t = self.edge_tension[i];
                max_stretch = max_stretch.max(s);
                max_tension = max_tension.max(t);
                if t > 1e-4 {
                    taut_tension_sum += t;
                    taut_stretch_sum += s;
                    taut_count += 1;
                }
            }
        }

        for (pi, pin) in self.pins.iter().enumerate() {
            snap.pins[pi] = PinSnapshot {
                active: if pin.active { 1 } else { 0 },
                _pad: [0; 3],
                base: pin.base.to_f32_array(),
                radius: pin.radius as f32,
                height: pin.height as f32,
            };
        }

        snap.max_stretch = max_stretch as f32;
        snap.max_tension_n = max_tension as f32;
        if taut_count > 0 {
            let mean_t = taut_tension_sum / (taut_count as f64);
            let mean_l = taut_stretch_sum / (taut_count as f64);
            snap.mean_tension_n = mean_t as f32;
            // Theoretical fundamental of a stretched half-loop span: f1 = (1 / L0) * sqrt(T / (rho * A0 * lambda))
            let f1 = (1.0 / self.params.circumference)
                * (mean_t / (self.params.density * self.derived.area0 * mean_l.max(1.0))).sqrt();
            snap.estimated_freq_hz = f1 as f32;
        } else {
            snap.mean_tension_n = 0.0;
            snap.estimated_freq_hz = 0.0;
        }
    }

    /// Checks that all node positions, velocities, quaternions, and angular velocities are finite.
    pub fn is_finite(&self) -> bool {
        for i in 0..self.params.node_count {
            if !self.pos[i].is_finite()
                || !self.vel[i].is_finite()
                || !self.quat[i].is_finite()
                || !self.ang_vel[i].is_finite()
            {
                return false;
            }
        }
        true
    }

    /// Exports the full physical simulation state as a flat `Vec<f64>` (~10 KB) for lossless
    /// main-thread -> `AudioWorklet` handover on the user's first gesture.
    pub fn export_state_f64(&self) -> Vec<f64> {
        let n = self.params.node_count;
        let p = &self.params;
        // Header (22) + pins (MAX_PINS * 12) + grab (8) + nodes (n * 14)
        let mut out = Vec::with_capacity(22 + MAX_PINS * 12 + 8 + n * 14);

        // Version magic + BandParams
        out.push(1.0);
        out.push(p.circumference);
        out.push(p.width);
        out.push(p.thickness);
        out.push(p.density);
        out.push(p.youngs_modulus);
        out.push(p.viscosity);
        out.push(p.poisson_ratio);
        out.push(p.break_stretch);
        out.push(p.node_count as f64);
        out.push(p.friction_static);
        out.push(p.friction_kinetic);
        out.push(p.gravity);
        out.push(p.air_drag_scale);
        out.push(if p.self_collision { 1.0 } else { 0.0 });
        out.push(if p.fracture_enabled { 1.0 } else { 0.0 });
        out.push(p.sample_rate as f64);
        out.push(p.min_substeps_per_sample as f64);

        // Global dynamic state
        out.push(self.sim_time_s);
        out.push(self.fracture_count as f64);
        out.push(self.floor_y);
        out.push(if self.floor_enabled { 1.0 } else { 0.0 });

        // Pins (MAX_PINS * 12)
        for pin in &self.pins {
            out.push(if pin.active { 1.0 } else { 0.0 });
            out.push(pin.base.x);
            out.push(pin.base.y);
            out.push(pin.base.z);
            out.push(pin.axis.x);
            out.push(pin.axis.y);
            out.push(pin.axis.z);
            out.push(pin.radius);
            out.push(pin.height);
            out.push(pin.velocity.x);
            out.push(pin.velocity.y);
            out.push(pin.velocity.z);
        }

        // Grab handle (8)
        out.push(if self.grab.active { 1.0 } else { 0.0 });
        out.push(self.grab.node_index as f64);
        out.push(self.grab.target.x);
        out.push(self.grab.target.y);
        out.push(self.grab.target.z);
        out.push(self.grab.stiffness_scale);
        out.push(self.grab.twist_torque);
        out.push(self.grab.neighbor_spread as f64);

        // Per-node & per-edge state (n * 14)
        for i in 0..n {
            out.push(self.pos[i].x);
            out.push(self.pos[i].y);
            out.push(self.pos[i].z);
            out.push(self.vel[i].x);
            out.push(self.vel[i].y);
            out.push(self.vel[i].z);
            out.push(self.quat[i].w);
            out.push(self.quat[i].x);
            out.push(self.quat[i].y);
            out.push(self.quat[i].z);
            out.push(self.ang_vel[i].x);
            out.push(self.ang_vel[i].y);
            out.push(self.ang_vel[i].z);
            out.push(if self.edge_active[i] { 1.0 } else { 0.0 });
        }

        out
    }

    /// Restores full physical simulation state exported by `export_state_f64`.
    /// Preserves the target `sample_rate` if `override_sample_rate` is `Some(sr)`.
    pub fn import_state_f64(&mut self, data: &[f64], override_sample_rate: Option<u32>) -> bool {
        let base_len = 22 + MAX_PINS * 12 + 8;
        if data.len() < base_len || (data[0] - 1.0).abs() > 0.1 {
            return false;
        }
        let n = (data[9].round() as usize).clamp(crate::params::MIN_NODES, MAX_NODES);
        if data.len() < base_len + n * 14 {
            return false;
        }

        let imported_sr = override_sample_rate.unwrap_or(data[16].round() as u32);
        let new_params = BandParams {
            circumference: data[1],
            width: data[2],
            thickness: data[3],
            density: data[4],
            youngs_modulus: data[5],
            viscosity: data[6],
            poisson_ratio: data[7],
            break_stretch: data[8],
            node_count: n,
            friction_static: data[10],
            friction_kinetic: data[11],
            gravity: data[12],
            air_drag_scale: data[13],
            self_collision: data[14] > 0.5,
            fracture_enabled: data[15] > 0.5,
            sample_rate: imported_sr,
            min_substeps_per_sample: data[17].round() as u32,
        }
        .sanitized();

        self.params = new_params;
        self.derived = self.params.derived();
        self.acoustics = AcousticRadiator::new(self.params.sample_rate);
        self.clear_dynamic_state();

        self.sim_time_s = data[18];
        self.fracture_count = data[19].max(0.0).round() as u32;
        self.floor_y = data[20];
        self.floor_enabled = data[21] > 0.5;

        let mut cursor = 22;
        for pi in 0..MAX_PINS {
            self.pins[pi] = Pin {
                active: data[cursor] > 0.5,
                base: Vec3::new(data[cursor + 1], data[cursor + 2], data[cursor + 3]),
                axis: Vec3::new(data[cursor + 4], data[cursor + 5], data[cursor + 6])
                    .normalize_or(Vec3::Y),
                radius: data[cursor + 7].max(0.001),
                height: data[cursor + 8].max(0.005),
                velocity: Vec3::new(data[cursor + 9], data[cursor + 10], data[cursor + 11]),
            };
            cursor += 12;
        }

        self.grab = GrabHandle {
            active: data[cursor] > 0.5,
            node_index: (data[cursor + 1].round() as usize) % n,
            target: Vec3::new(data[cursor + 2], data[cursor + 3], data[cursor + 4]),
            stiffness_scale: data[cursor + 5].clamp(0.05, 3.0),
            twist_torque: data[cursor + 6],
            neighbor_spread: data[cursor + 7].max(0.0).round() as usize,
        };
        cursor += 8;

        for i in 0..n {
            self.pos[i] = Vec3::new(data[cursor], data[cursor + 1], data[cursor + 2]);
            self.vel[i] = Vec3::new(data[cursor + 3], data[cursor + 4], data[cursor + 5]);
            self.quat[i] =
                Quat::new(data[cursor + 6], data[cursor + 7], data[cursor + 8], data[cursor + 9])
                    .normalize();
            self.ang_vel[i] = Vec3::new(data[cursor + 10], data[cursor + 11], data[cursor + 12]);
            self.edge_active[i] = data[cursor + 13] > 0.5;
            cursor += 14;
        }

        self.refresh_initial_forces();
        true
    }

    fn clear_dynamic_state(&mut self) {
        self.sim_time_s = 0.0;
        self.total_substeps = 0;
        self.fracture_count = 0;
        self.last_fracture_time_s = -1.0;
        self.last_self_contacts = 0;
        self.last_anchor_force = Vec3::ZERO;
        self.last_acoustic = AcousticSample::default();
        self.grab = GrabHandle::default();
        for i in 0..MAX_NODES {
            self.forces[i] = Vec3::ZERO;
            self.last_accel[i] = Vec3::ZERO;
            self.body_torques[i] = Vec3::ZERO;
            self.floor_stick[i] = FloorStickState::default();
            self.pin_stick[i] = PinStickState { pin_index: -1, anchor: Vec3::ZERO };
        }
        self.self_collision = SelfCollisionCache::default();
        self.acoustics.reset();
        self.forces_valid = false;
    }

    /// Forces re-evaluation of cached forces on the next step (call after manually mutating `pos`).
    pub fn invalidate_forces(&mut self) {
        self.forces_valid = false;
    }

    fn refresh_initial_forces(&mut self) {
        // Compute current stretches first so adaptive substeps match the newly configured pose
        let n = self.params.node_count;
        for e in 0..n {
            if self.edge_active[e] {
                let len = (self.pos[(e + 1) % n] - self.pos[e]).length().max(1e-9);
                self.edge_stretch[e] = len / self.derived.l0;
            }
        }
        self.update_adaptive_substeps();
        let dt = self.derived.dt;
        self.evaluate_forces_and_torques(dt, false);
        self.forces_valid = true;
    }

    /// Performs a single exact symplectic Velocity-Verlet substep on `R^3 x T*SO(3)`.
    ///
    /// Rotational degrees of freedom use the Dullweber–Leimkuhler–McLachlan (1997)
    /// Lie-Poisson Strang splitting in body angular momentum `Pi = J * Omega`, which
    /// preserves `||Pi||^2` and free-body rotational energy to machine precision with
    /// zero secular drift.
    #[inline]
    fn substep(&mut self, dt: f64) -> Vec3 {
        let n = self.params.node_count.min(MAX_NODES);
        let d = self.derived;
        let half_dt = 0.5 * dt;
        let half_dt_inv_m = half_dt * d.inv_mass;
        let inv_j = Vec3::new(d.inv_rot_inertia_1, d.inv_rot_inertia_2, d.inv_rot_inertia_3);

        // 1+2. Fused half-step velocity kick + full-step position & exact DLM (1997) SO(3) drift
        for i in 0..n {
            let v_half = self.vel[i] + self.forces[i] * half_dt_inv_m;
            self.vel[i] = v_half;
            self.pos[i] += v_half * dt;
        }
        for e in 0..n {
            if self.edge_active[e] {
                let w_half = self.ang_vel[e] + self.body_torques[e].component_mul(inv_j) * half_dt;
                let (q_new, omega_new) = dlm_free_rigid_drift(
                    self.quat[e],
                    w_half,
                    d.rot_inertia_1,
                    d.rot_inertia_2,
                    d.rot_inertia_3,
                    d.inv_rot_inertia_1,
                    d.inv_rot_inertia_2,
                    d.inv_rot_inertia_3,
                    dt,
                );
                self.quat[e] = q_new;
                self.ang_vel[e] = omega_new;
            } else {
                self.ang_vel[e] = Vec3::ZERO;
            }
        }

        // 3. Re-evaluate conservative + viscoelastic + contact forces at (x_{k+1}, q_{k+1}, v_{k+1/2})
        let anchor_force = self.evaluate_forces_and_torques(dt, true);

        // 4. Fused second half-step linear & rotational kick; capture nodal accelerations for dipole radiation
        let inv_m = d.inv_mass;
        for i in 0..n {
            let accel = self.forces[i] * inv_m;
            self.last_accel[i] = accel;
            self.vel[i] += accel * half_dt;
            if self.edge_active[i] {
                self.ang_vel[i] += self.body_torques[i].component_mul(inv_j) * half_dt;
            }
        }

        self.sim_time_s += dt;
        self.total_substeps += 1;
        self.last_anchor_force = anchor_force;

        anchor_force
    }

    /// Evaluates all internal Cosserat elastic/viscoelastic forces, gravity, air drag,
    /// floor/pin contacts, self-collision, and grab handle forces.
    fn evaluate_forces_and_torques(&mut self, dt: f64, allow_fracture: bool) -> Vec3 {
        let n = self.params.node_count.min(MAX_NODES);
        let p = self.params;
        let d = self.derived;

        let grav_force = Vec3::new(0.0, -d.mass_per_node * p.gravity, 0.0);
        for i in 0..n {
            self.forces[i] = grav_force;
            self.body_torques[i] = Vec3::ZERO;
            self.node_half_height[i] = 0.0;
        }

        // CFL-safe viscoelastic retardation times for coupled bending, torsion, and shear alignment:
        // Velocity-Verlet stability requires omega_opt^2 * dt^2 + 2 * (gamma_b + gamma_sh) * dt < 4.
        // Capping each path at <= 0.25 guarantees unconditional stability at 48 kHz while heavily
        // damping Nyquist modes (e^-0.5 per substep).
        let omega_b_max = 2.0 * d.c_long * d.inv_l0;
        let tau_bend = d.tau_kv.min(0.25 / (omega_b_max * omega_b_max * dt));

        let omega_t_max = (2.0 * d.c_twist * d.inv_l0).max(1.0);
        let tau_twist = d.tau_kv.min(0.25 / (omega_t_max * omega_t_max * dt));

        let omega_sh1 = (d.shear_stiff_1 * d.l0 * d.inv_rot_inertia_2).sqrt().max(1.0);
        let omega_sh2 = (d.shear_stiff_2 * d.l0 * d.inv_rot_inertia_1).sqrt().max(1.0);
        let tau_sh1 = d.tau_kv.min(0.25 / (omega_sh1 * omega_sh1 * dt));
        let tau_sh2 = d.tau_kv.min(0.25 / (omega_sh2 * omega_sh2 * dt));

        // Hoist axial Kelvin-Voigt viscous coefficient once per substep (eliminates 128 f64 divs)
        let has_visc = p.viscosity > 0.0;
        let c_axial_eff = if has_visc {
            (p.viscosity * d.area0 * d.inv_l0).min(0.38 * d.mass_per_node / dt)
        } else {
            0.0
        };
        let has_air = p.air_drag_scale > 0.0;
        let half_air_scale = 0.5 * p.air_drag_scale;
        let k_sh1_l0 = d.l0 * d.shear_stiff_1;
        let k_sh2_l0 = d.l0 * d.shear_stiff_2;
        let two_k_flip_l0 = 2.0 * d.shear_stiff_1.min(d.shear_stiff_2) * d.l0;

        // Realistic single-site fracture with 20 ms unloading-wave cooldown so lowering break_stretch
        // or over-stretching snaps cleanly at the single weakest spot instead of shattering all edges.
        let can_fracture = allow_fracture
            && p.fracture_enabled
            && (self.last_fracture_time_s < 0.0 || self.sim_time_s - self.last_fracture_time_s >= 0.020);
        let mut frac_edge: Option<usize> = None;
        let mut frac_overstress = 1.0f64;

        // --- A. Edge axial stretch, Kelvin-Voigt damping, Cosserat shear, Poisson contraction, air drag ---
        for e in 0..n {
            if !self.edge_active[e] {
                self.edge_tension[e] = 0.0;
                self.edge_stretch[e] = 1.0;
                continue;
            }
            let n0 = e;
            let n1 = if e + 1 < n { e + 1 } else { 0 };

            let edge_vec = self.pos[n1] - self.pos[n0];
            let len = edge_vec.length().max(1e-9);
            let inv_len = 1.0 / len;
            let tangent = edge_vec * inv_len;
            let lambda = len * d.inv_l0;
            let inv_lambda = d.l0 * inv_len;

            // Track the single most overstressed edge if fracture threshold is exceeded
            if can_fracture {
                let limit = p.break_stretch * self.edge_strength_factor[e];
                if lambda >= limit {
                    let ratio = lambda / limit;
                    if frac_edge.is_none() || ratio > frac_overstress {
                        frac_overstress = ratio;
                        frac_edge = Some(e);
                    }
                }
            }

            self.edge_stretch[e] = lambda;

            // 1. Fast hot-loop Gent hyperelastic tension (reuses inv_lambda & inv_gent_jm, zero ln())
            let nominal_stress =
                gent_stress(p.youngs_modulus, d.gent_jm, d.inv_gent_jm, lambda, inv_lambda);
            let f_elastic = nominal_stress * d.area0;
            self.edge_tension[e] = f_elastic.max(0.0);

            // 2. Axial Kelvin-Voigt viscoelastic damping: sigma_visc = eta * eps_dot
            let rel_v = self.vel[n1] - self.vel[n0];
            let rel_v_t = rel_v.dot(tangent);
            let f_visc = c_axial_eff * rel_v_t;

            let f_axial = tangent * (f_elastic + f_visc);
            self.forces[n0] += f_axial;
            self.forces[n1] -= f_axial;

            // 3. Extract material frame & Poisson-contracted cross-section (reuses inv_lambda)
            let (d1, d2, d3) = self.quat[e].directors();
            self.edge_d1[e] = d1;
            self.edge_d2[e] = d2;

            let (w_cur, t_cur) = contracted_cross_section_fast(
                p.width,
                p.thickness,
                p.poisson_ratio,
                lambda,
                inv_lambda,
            );
            self.edge_width_cur[e] = w_cur;
            self.edge_thick_cur[e] = t_cur;
            // Effective radius normal to pin wall (ribbon wraps flat face against pin -> thickness/2)
            self.edge_pin_radius[e] = 0.5 * t_cur;

            // Anisotropic support height above floor for endpoints (fast hardware fsqrt, zero libm::hypot)
            let hy1 = w_cur * d1.y;
            let hy2 = t_cur * d2.y;
            let h_half = (0.5 * (hy1 * hy1 + hy2 * hy2).sqrt()).max(0.5 * t_cur);
            if h_half > self.node_half_height[n0] {
                self.node_half_height[n0] = h_half;
            }
            if h_half > self.node_half_height[n1] {
                self.node_half_height[n1] = h_half;
            }

            // 4. Exact conservative Cosserat anisotropic shear + viscoelastic shear damping
            // Computed directly in the orthonormal material basis (d1, d2, d3) with zero extra
            // quaternion rotations: R^T(tangent x w_vec) == (s1, s2, s3) x (a1, a2, a3).
            let s1 = d1.dot(tangent);
            let s2 = d2.dot(tangent);
            let s3 = d3.dot(tangent);

            let (ds1, ds2) = if has_visc {
                let w = self.ang_vel[e];
                let ds1 = (w.z * s2 - w.y * s3) + (d1.dot(rel_v) - s1 * rel_v_t) * inv_len;
                let ds2 = (w.x * s3 - w.z * s1) + (d2.dot(rel_v) - s2 * rel_v_t) * inv_len;
                (ds1, ds2)
            } else {
                (0.0, 0.0)
            };

            let a1 = k_sh1_l0 * (s1 + tau_sh1 * ds1);
            let a2 = k_sh2_l0 * (s2 + tau_sh2 * ds2);
            let a3 = if s3 < 0.0 { two_k_flip_l0 * s3 } else { 0.0 };

            let w_vec = d1 * a1 + d2 * a2 + d3 * a3;
            let w_dot_t = a1 * s1 + a2 * s2 + a3 * s3;

            // Exact conservative nodal shear force & matching body-frame torque (zero net angular momentum!)
            let f_sh_n1 = -(w_vec - tangent * w_dot_t) * inv_len;
            self.forces[n1] += f_sh_n1;
            self.forces[n0] -= f_sh_n1;

            self.body_torques[e] += Vec3::new(
                s2 * a3 - s3 * a2,
                s3 * a1 - s1 * a3,
                s1 * a2 - s2 * a1,
            );

            // 5. Physical anisotropic aerodynamic drag on the thin ribbon
            if has_air {
                let v_mid = (self.vel[n0] + self.vel[n1]) * 0.5;
                let v1 = v_mid.dot(d1);
                let v2 = v_mid.dot(d2);
                let v3 = v_mid.dot(tangent);

                let rho_len = AIR_DENSITY * len;
                let rho_w_len = rho_len * w_cur;
                let rho_t_len = rho_len * t_cur;
                let f_air_2 = -(0.24 + 0.95 * v2.abs()) * rho_w_len * v2;
                let f_air_1 = -(0.24 + 0.50 * v1.abs()) * rho_t_len * v1;
                let f_air_3 = -0.04 * (rho_w_len + rho_t_len) * v3;

                let f_air = (d1 * f_air_1 + d2 * f_air_2 + tangent * f_air_3) * half_air_scale;
                self.forces[n0] += f_air;
                self.forces[n1] += f_air;

                // Subtle aerodynamic rotational drag on fluttering ribbon
                let rot_air = 0.12 * rho_w_len * (w_cur * w_cur) * p.air_drag_scale;
                self.body_torques[e] -= self.ang_vel[e] * rot_air;
            }
        }

        // Sever ONLY the single weakest overstressed edge so the band snaps into one continuous
        // whipping strip with realistic torn ends (unloading wave relaxes the remaining edges).
        if let Some(fe) = frac_edge {
            self.edge_active[fe] = false;
            self.edge_tension[fe] = 0.0;
            self.fracture_count += 1;
            self.last_fracture_time_s = self.sim_time_s;
        }

        // Fill default floor height for disconnected nodes after fracture
        let half_t0 = 0.5 * p.thickness;
        for i in 0..n {
            if self.node_half_height[i] <= 0.0 {
                self.node_half_height[i] = half_t0;
            }
        }

        // --- B. Anisotropic Bending & Torsion Joints (SO(3) exact Darboux gradient + Kelvin-Voigt) ---
        let four_over_l0 = 4.0 * d.inv_l0;
        let k_b1 = four_over_l0 * d.bend_stiff_1;
        let k_b2 = four_over_l0 * d.bend_stiff_2;
        let k_tw = four_over_l0 * d.twist_stiff;
        for i in 0..n {
            let e_prev = if i > 0 { i - 1 } else { n - 1 };
            let e_next = i;
            if !self.edge_active[e_prev] || !self.edge_active[e_next] {
                continue;
            }

            let mut q_rel = self.quat[e_prev].conjugate().mul_quat(self.quat[e_next]);
            if q_rel.w < 0.0 {
                q_rel = Quat::new(-q_rel.w, -q_rel.x, -q_rel.y, -q_rel.z);
            }
            let s = q_rel.w;
            let v = q_rel.imag();

            let g = if has_visc {
                let w_prev = self.ang_vel[e_prev];
                let w_next = self.ang_vel[e_next];
                let dv = ((w_next - w_prev) * s + v.cross(w_next + w_prev)) * 0.5;
                Vec3::new(
                    k_b1 * (v.x + tau_bend * dv.x),
                    k_b2 * (v.y + tau_bend * dv.y),
                    k_tw * (v.z + tau_twist * dv.z),
                )
            } else {
                Vec3::new(k_b1 * v.x, k_b2 * v.y, k_tw * v.z)
            };

            let g_s = g * (0.5 * s);
            let g_cross_v = g.cross(v) * 0.5;
            // Exact action-reaction in world space (zero net torque!)
            self.body_torques[e_next] -= g_s + g_cross_v;
            self.body_torques[e_prev] += g_s - g_cross_v;
        }

        // --- C. Environment Contacts & Anchor Reaction Forces ---
        let mut anchor_reaction = Vec3::ZERO;

        if self.floor_enabled {
            anchor_reaction += apply_floor_contacts(
                n,
                self.floor_y,
                &self.pos,
                &self.vel,
                &self.node_half_height,
                d.mass_per_node,
                dt,
                p.friction_static,
                p.friction_kinetic,
                &mut self.floor_stick,
                &mut self.forces,
            );
        }

        anchor_reaction += apply_pin_contacts(
            n,
            &self.pins,
            &self.pos,
            &self.vel,
            &self.edge_active,
            &self.edge_pin_radius,
            d.mass_per_node,
            dt,
            p.friction_static,
            p.friction_kinetic,
            &mut self.pin_stick,
            &mut self.forces,
        );

        // --- D. Periodic-Broadphase / Continuous-Narrowphase Self-Collision ---
        if p.self_collision {
            self.self_collision.steps_since_update += 1;
            if self.self_collision.steps_since_update >= BROADPHASE_INTERVAL {
                self.self_collision.rebuild_broadphase(
                    n,
                    &self.pos,
                    &self.vel,
                    &self.edge_active,
                    &self.edge_width_cur,
                    dt,
                );
            }
            self.last_self_contacts = apply_self_collisions(
                n,
                &self.self_collision,
                &self.pos,
                &self.vel,
                &self.edge_active,
                &self.edge_d1,
                &self.edge_d2,
                &self.edge_width_cur,
                &self.edge_thick_cur,
                d.mass_per_node,
                dt,
                p.friction_kinetic,
                &mut self.forces,
            );
        } else {
            self.last_self_contacts = 0;
        }

        // --- E. Interactive Grab / Pluck / Twist Handle ---
        if self.grab.active {
            self.apply_grab_handle(dt);
        }

        anchor_reaction
    }

    fn apply_grab_handle(&mut self, dt: f64) {
        let n = self.params.node_count;
        let m = self.derived.mass_per_node;
        let idx = self.grab.node_index % n;

        // Critically damped grab spring bounded well inside Verlet CFL
        let omega_g = (0.28 / dt).min(14_000.0) * self.grab.stiffness_scale.sqrt();
        let k_g = m * omega_g * omega_g;
        let c_g = 2.0 * 0.85 * m * omega_g;

        let disp = self.grab.target - self.pos[idx];
        self.forces[idx] += disp * k_g - self.vel[idx] * c_g;

        // Optional gentle velocity damping on immediate neighbors to mimic soft fingertip width
        if self.grab.neighbor_spread > 0 {
            let n_prev = (idx + n - 1) % n;
            let n_next = (idx + 1) % n;
            let c_nb = 0.25 * c_g;
            self.forces[n_prev] -= self.vel[n_prev] * c_nb;
            self.forces[n_next] -= self.vel[n_next] * c_nb;
        }

        if self.grab.twist_torque.abs() > 0.0 {
            // Distribute tactile fingertip twist couple smoothly across grabbed edge + neighbors
            // with rotational damping so holding T winds clean plectoneme turns without spin blowup
            let e_prev = (idx + n - 1) % n;
            let e_next = (idx + 1) % n;
            let c_rot = 0.35 * self.derived.rot_inertia_3 * omega_g;
            for &(edge_i, weight) in &[(idx, 0.55), (e_prev, 0.225), (e_next, 0.225)] {
                if self.edge_active[edge_i] {
                    self.body_torques[edge_i].z +=
                        self.grab.twist_torque * weight - self.ang_vel[edge_i].z * (c_rot * weight);
                }
            }
        }
    }

    /// Computes instantaneous aeroacoustic dipole force projection onto the listener direction:
    /// `(sum_e (F_air_e . n_hat) / R, sum_e (F_air_e . n_hat) / R^2)`.
    #[inline]
    fn compute_dipole_radiation(&self) -> (f64, f64) {
        let n = self.params.node_count.min(MAX_NODES);
        let listener = self.acoustics.listener_pos;
        let pi_over_4_rho = 0.25 * core::f64::consts::PI * AIR_DENSITY;
        let l0 = self.derived.l0;

        let mut far_sum = 0.0;
        let mut near_sum = 0.0;

        for e in 0..n {
            if !self.edge_active[e] {
                continue;
            }
            let n0 = e;
            let n1 = if e + 1 < n { e + 1 } else { 0 };

            let mid_pos = (self.pos[n0] + self.pos[n1]) * 0.5;
            let mid_acc = (self.last_accel[n0] + self.last_accel[n1]) * 0.5;
            let len = self.edge_stretch[e] * l0;

            let d1 = self.edge_d1[e];
            let d2 = self.edge_d2[e];
            let w = self.edge_width_cur[e];
            let t = self.edge_thick_cur[e];

            // Added-mass dipole force pushed onto surrounding air by this ribbon segment:
            // Flat face displacement ~ (pi/4) * rho_air * w^2 * len * (a . d2)
            // Thin edge displacement ~ (pi/4) * rho_air * t^2 * len * (a . d1)
            let m_air_2 = pi_over_4_rho * w * w * len;
            let m_air_1 = pi_over_4_rho * t * t * len;
            let f_air = d2 * (m_air_2 * mid_acc.dot(d2)) + d1 * (m_air_1 * mid_acc.dot(d1));

            let to_mic = listener - mid_pos;
            let r_sq = to_mic.length_sq().max(0.0025); // >= 5 cm min distance
            let inv_r2 = 1.0 / r_sq;
            let inv_r = inv_r2.sqrt();
            let f_dot_to_mic = f_air.dot(to_mic);

            // (F . (to_mic / r)) / r == (F . to_mic) / r^2
            far_sum += f_dot_to_mic * inv_r2;
            near_sum += f_dot_to_mic * inv_r2 * inv_r;
        }

        (far_sum, near_sum)
    }
}

#[cold]
#[inline(never)]
fn sin_cos_cold(half: f64) -> (f64, f64) {
    half.sin_cos()
}

/// Fast `sin_cos(half)` + exact double-angle `(sin(2*half), cos(2*half))`.
/// Uses 6th-order polynomial when `|half| < 0.08` (accurate to `< 1e-11`), with out-of-line
/// cold fallback so LLVM keeps the hot 5-stage DLM drift purely in FP registers with zero spills.
#[inline]
fn fast_half_and_full_sincos(theta: f64) -> (f64, f64, f64, f64) {
    let half = 0.5 * theta;
    let (sh, ch) = if half.abs() < 0.08 {
        let h2 = half * half;
        let s = half * (1.0 - h2 * (1.0 / 6.0 - h2 * (1.0 / 120.0)));
        let c = 1.0 - h2 * (0.5 - h2 * (1.0 / 24.0 - h2 * (1.0 / 720.0)));
        (s, c)
    } else {
        sin_cos_cold(half)
    };
    let s = 2.0 * sh * ch;
    let c = 1.0 - 2.0 * sh * sh;
    (sh, ch, s, c)
}

/// Exact symplectic, time-reversible Dullweber–Leimkuhler–McLachlan (1997) free rigid-body
/// drift on `T*SO(3)` via 5-stage symmetric Strang splitting `(R1(dt/2) R2(dt/2) R3(dt) R2(dt/2) R1(dt/2))`.
///
/// Uses precomputed `inv_j1/2/3` (zero divisions) and Newton-Raphson unit quaternion
/// normalization (zero `sqrt`/`div`) while preserving `||Pi||^2` and rotational energy to machine precision.
#[inline]
#[allow(clippy::too_many_arguments)]
fn dlm_free_rigid_drift(
    mut q: Quat,
    omega: Vec3,
    j1: f64,
    j2: f64,
    j3: f64,
    inv_j1: f64,
    inv_j2: f64,
    inv_j3: f64,
    dt: f64,
) -> (Quat, Vec3) {
    if omega.length_sq() < 1e-16 {
        return (q, omega);
    }

    let mut pi = Vec3::new(j1 * omega.x, j2 * omega.y, j3 * omega.z);
    let half_dt = 0.5 * dt;

    #[inline]
    fn rot_x(q: &mut Quat, pi: &mut Vec3, inv_j1: f64, h: f64) {
        let theta = h * pi.x * inv_j1;
        let (s_half, c_half, s, c) = fast_half_and_full_sincos(theta);
        *q = Quat::new(
            q.w * c_half - q.x * s_half,
            q.w * s_half + q.x * c_half,
            q.y * c_half + q.z * s_half,
            -q.y * s_half + q.z * c_half,
        );
        let py = c * pi.y + s * pi.z;
        let pz = -s * pi.y + c * pi.z;
        pi.y = py;
        pi.z = pz;
    }

    #[inline]
    fn rot_y(q: &mut Quat, pi: &mut Vec3, inv_j2: f64, h: f64) {
        let theta = h * pi.y * inv_j2;
        let (s_half, c_half, s, c) = fast_half_and_full_sincos(theta);
        *q = Quat::new(
            q.w * c_half - q.y * s_half,
            q.x * c_half - q.z * s_half,
            q.w * s_half + q.y * c_half,
            q.x * s_half + q.z * c_half,
        );
        let px = c * pi.x - s * pi.z;
        let pz = s * pi.x + c * pi.z;
        pi.x = px;
        pi.z = pz;
    }

    #[inline]
    fn rot_z(q: &mut Quat, pi: &mut Vec3, inv_j3: f64, h: f64) {
        let theta = h * pi.z * inv_j3;
        let (s_half, c_half, s, c) = fast_half_and_full_sincos(theta);
        *q = Quat::new(
            q.w * c_half - q.z * s_half,
            q.x * c_half + q.y * s_half,
            -q.x * s_half + q.y * c_half,
            q.w * s_half + q.z * c_half,
        );
        let px = c * pi.x + s * pi.y;
        let py = -s * pi.x + c * pi.y;
        pi.x = px;
        pi.y = py;
    }

    rot_x(&mut q, &mut pi, inv_j1, half_dt);
    rot_y(&mut q, &mut pi, inv_j2, half_dt);
    rot_z(&mut q, &mut pi, inv_j3, dt);
    rot_y(&mut q, &mut pi, inv_j2, half_dt);
    rot_x(&mut q, &mut pi, inv_j1, half_dt);

    // Fast Newton-Raphson unit quaternion polish (15-digit accurate when |q|^2 ~ 1; zero sqrt/div!)
    let n_sq = q.w * q.w + q.x * q.x + q.y * q.y + q.z * q.z;
    let q_unit = if (n_sq - 1.0).abs() < 1e-4 {
        let inv = 0.5 * (3.0 - n_sq);
        Quat::new(q.w * inv, q.x * inv, q.y * inv, q.z * inv)
    } else {
        q.normalize()
    };

    (q_unit, Vec3::new(pi.x * inv_j1, pi.y * inv_j2, pi.z * inv_j3))
}
