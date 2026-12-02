//! Parametric physical properties, presets, derived cross-section mechanics, and CFL diagnostics.

/// Hard compile-time upper bound on Cosserat rod nodes (fits entirely in L1 cache).
pub const MAX_NODES: usize = 96;
/// Minimum supported node count.
pub const MIN_NODES: usize = 24;
/// Default audio sample rate (Hz).
pub const DEFAULT_SAMPLE_RATE: u32 = 48_000;

/// Built-in physical presets for real-world yellow rubber bands.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum BandPreset {
    /// Standard #16 stationery yellow natural-latex rubber band (얇은 문구용).
    ThinStationery,
    /// Heavy #64 wide parcel/packaging rubber band (두꺼운 포장용).
    ThickPackaging,
    /// Oxidized, stiffer, heavily damped, brittle rubber band (낡고 뻣뻣한 고무줄).
    AgedStiff,
}

/// User-facing parametric physical configuration for the rubber band.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct BandParams {
    /// Unstretched circumference `L` in meters (e.g. 0.125 m = 12.5 cm).
    pub circumference: f64,
    /// Unstretched ribbon width `w` in meters (e.g. 0.0016 m = 1.6 mm).
    pub width: f64,
    /// Unstretched ribbon thickness `t` in meters (e.g. 0.0011 m = 1.1 mm).
    pub thickness: f64,
    /// Material mass density `rho` in kg/m³ (natural latex rubber ~940 kg/m³).
    pub density: f64,
    /// Initial Young's modulus `E` in Pa (natural latex ~1.2–2.5 MPa; aged ~4–7 MPa).
    pub youngs_modulus: f64,
    /// Kelvin-Voigt extensional viscosity `eta` in Pa·s (`sigma_visc = eta * eps_dot`).
    pub viscosity: f64,
    /// Poisson's ratio `nu` (nearly incompressible natural rubber ~0.49).
    pub poisson_ratio: f64,
    /// Fracture stretch limit `lambda_break = l / l0` (e.g. 5.0 = 400% strain).
    pub break_stretch: f64,
    /// Number of discrete nodes/edges in the closed Cosserat loop (`64..=96` typical).
    pub node_count: usize,
    /// Static friction coefficient against floor/pins (`mu_s ~ 1.0–1.2`).
    pub friction_static: f64,
    /// Kinetic friction coefficient against floor/pins (`mu_k ~ 0.8–0.95`).
    pub friction_kinetic: f64,
    /// Gravity acceleration magnitude along `-Y` (m/s²; 9.81 normal, 0.0 zero-G).
    pub gravity: f64,
    /// Aerodynamic drag multiplier (`1.0` physical air, `0.0` vacuum for conservative tests).
    pub air_drag_scale: f64,
    /// Enable edge-to-edge self-collision.
    pub self_collision: bool,
    /// Enable fracture when local stretch exceeds `break_stretch`.
    pub fracture_enabled: bool,
    /// Audio output sample rate in Hz (default 48_000).
    pub sample_rate: u32,
    /// Minimum physics substeps per audio sample (1 = 48 kHz, 2 = 96 kHz oversampling).
    /// Adaptive CFL guard may raise effective substeps automatically for extreme stiffness.
    pub min_substeps_per_sample: u32,
}

impl Default for BandParams {
    fn default() -> Self {
        Self::from_preset(BandPreset::ThinStationery)
    }
}

impl BandParams {
    pub fn from_preset(preset: BandPreset) -> Self {
        match preset {
            BandPreset::ThinStationery => Self {
                circumference: 0.125,
                width: 0.0016,
                thickness: 0.0011,
                density: 940.0,
                youngs_modulus: 1.6e6,
                viscosity: 32.0,
                poisson_ratio: 0.49,
                break_stretch: 5.2,
                node_count: 64,
                friction_static: 1.10,
                friction_kinetic: 0.85,
                gravity: 9.81,
                air_drag_scale: 1.0,
                self_collision: true,
                fracture_enabled: true,
                sample_rate: DEFAULT_SAMPLE_RATE,
                min_substeps_per_sample: 1, // 48 kHz base; auto-upscales to 96 kHz+ when CFL requires
            },
            BandPreset::ThickPackaging => Self {
                circumference: 0.180,
                width: 0.0060,
                thickness: 0.0014,
                density: 960.0,
                youngs_modulus: 1.8e6,
                viscosity: 48.0,
                poisson_ratio: 0.49,
                break_stretch: 5.5,
                node_count: 64,
                friction_static: 1.15,
                friction_kinetic: 0.90,
                gravity: 9.81,
                air_drag_scale: 1.0,
                self_collision: true,
                fracture_enabled: true,
                sample_rate: DEFAULT_SAMPLE_RATE,
                min_substeps_per_sample: 1,
            },
            BandPreset::AgedStiff => Self {
                circumference: 0.125,
                width: 0.0016,
                thickness: 0.0011,
                density: 980.0,
                youngs_modulus: 4.2e6,
                viscosity: 110.0,
                poisson_ratio: 0.48,
                break_stretch: 2.4,
                node_count: 64,
                friction_static: 0.95,
                friction_kinetic: 0.78,
                gravity: 9.81,
                air_drag_scale: 1.0,
                self_collision: true,
                fracture_enabled: true,
                sample_rate: DEFAULT_SAMPLE_RATE,
                min_substeps_per_sample: 1,
            },
        }
    }

    /// Sanitizes parameters into physically valid, numerically safe ranges.
    pub fn sanitized(mut self) -> Self {
        self.circumference = self.circumference.clamp(0.05, 0.50);
        self.width = self.width.clamp(0.0005, 0.015);
        self.thickness = self.thickness.clamp(0.0004, 0.006);
        self.density = self.density.clamp(600.0, 2000.0);
        self.youngs_modulus = self.youngs_modulus.clamp(0.2e6, 20.0e6);
        self.viscosity = self.viscosity.clamp(0.0, 500.0);
        self.poisson_ratio = self.poisson_ratio.clamp(0.30, 0.499);
        self.break_stretch = self.break_stretch.clamp(1.4, 9.0);
        self.node_count = self.node_count.clamp(MIN_NODES, MAX_NODES);
        self.friction_static = self.friction_static.clamp(0.0, 2.5);
        self.friction_kinetic = self.friction_kinetic.clamp(0.0, self.friction_static);
        self.gravity = self.gravity.clamp(0.0, 30.0);
        self.air_drag_scale = self.air_drag_scale.clamp(0.0, 5.0);
        self.sample_rate = self.sample_rate.clamp(24_000, 192_000);
        self.min_substeps_per_sample = self.min_substeps_per_sample.clamp(1, 8);
        self
    }

    /// Computes all derived mechanical invariants from the parametric inputs.
    pub fn derived(&self) -> DerivedProps {
        let p = self.sanitized();
        let n = p.node_count;
        let l0 = p.circumference / (n as f64);
        let area0 = p.width * p.thickness;
        let mass_per_node = p.density * area0 * l0;
        let total_mass = p.density * area0 * p.circumference;

        // Rectangular cross-section second moments of area:
        // d1 = width axis, d2 = thickness normal, d3 = tangent
        // Bending around d1 bends the thin thickness `t` -> I1 = w * t^3 / 12 (easy axis)
        // Bending around d2 bends the wide width `w`     -> I2 = t * w^3 / 12 (stiff axis)
        let i1 = p.width * p.thickness.powi(3) / 12.0;
        let i2 = p.thickness * p.width.powi(3) / 12.0;
        let i_polar = i1 + i2;

        // Saint-Venant rectangular torsion constant J_t (exact within 0.3% for all aspect ratios)
        let a = p.width.max(p.thickness);
        let b = p.width.min(p.thickness);
        let ratio = b / a;
        let j_torsion = a * b.powi(3) * (1.0 / 3.0 - 0.21 * ratio * (1.0 - ratio.powi(4) / 12.0));

        let shear_modulus = p.youngs_modulus / (2.0 * (1.0 + p.poisson_ratio));

        let bend_stiff_1 = p.youngs_modulus * i1;
        let bend_stiff_2 = p.youngs_modulus * i2;
        let twist_stiff = shear_modulus * j_torsion;

        // Cross-section rotary inertia per edge
        let rot_inertia_1 = p.density * i1 * l0;
        let rot_inertia_2 = p.density * i2 * l0;
        let rot_inertia_3 = p.density * i_polar * l0;

        // Longitudinal and shear wave speeds at rest
        let c_long = (p.youngs_modulus / p.density).sqrt();
        let c_shear = (shear_modulus / p.density).sqrt();
        let c_twist = (twist_stiff / (p.density * i_polar)).sqrt();

        // Anisotropic Cosserat shear stiffnesses:
        // Physical Timoshenko shear is kappa_s * G * A0 (kappa_s = 5/6), bounded so the
        // coupled bending + shear optical frequency stays well inside the longitudinal Verlet CFL
        // limit even during high-speed compression, while remaining stiffer than Nyquist bending.
        let timoshenko_ga = (5.0 / 6.0) * shear_modulus * area0;
        // s1 = d1 . t couples to rotation around d2 (rot_inertia_2, bend_stiff_2)
        let shear_stiff_1 = timoshenko_ga.min(2.0 * bend_stiff_2 / (l0 * l0));
        // s2 = d2 . t couples to rotation around d1 (rot_inertia_1, bend_stiff_1)
        let shear_stiff_2 = timoshenko_ga.min(2.0 * bend_stiff_1 / (l0 * l0));

        // Gent hyperelastic locking invariant J_m placed safely above break_stretch
        let lambda_lock = (p.break_stretch * 1.22).max(2.6);
        let gent_jm = lambda_lock * lambda_lock + 2.0 / lambda_lock - 3.0;

        // Kelvin-Voigt retardation time tau_KV = eta / E
        let tau_kv = p.viscosity / p.youngs_modulus;

        // Compute needed substeps for a given stretch level (adaptive 48 kHz base -> 96 kHz+ when taut/stiff)
        let lambda_rest_design = (0.55 * p.break_stretch).clamp(1.3, 2.8);
        let substeps_per_sample = Self::compute_substeps_for_stretch(
            p.youngs_modulus,
            gent_jm,
            p.density,
            l0,
            p.sample_rate,
            p.min_substeps_per_sample,
            lambda_rest_design,
        );
        let dt = (1.0 / (p.sample_rate as f64)) / (substeps_per_sample as f64);

        DerivedProps {
            l0,
            inv_l0: 1.0 / l0,
            area0,
            mass_per_node,
            inv_mass: 1.0 / mass_per_node,
            total_mass,
            i1,
            i2,
            i_polar,
            j_torsion,
            shear_modulus,
            bend_stiff_1,
            bend_stiff_2,
            twist_stiff,
            rot_inertia_1,
            rot_inertia_2,
            rot_inertia_3,
            inv_rot_inertia_1: 1.0 / rot_inertia_1,
            inv_rot_inertia_2: 1.0 / rot_inertia_2,
            inv_rot_inertia_3: 1.0 / rot_inertia_3,
            shear_stiff_1,
            shear_stiff_2,
            c_long,
            c_shear,
            c_twist,
            gent_jm,
            inv_gent_jm: 1.0 / gent_jm,
            tau_kv,
            substeps_per_sample,
            dt,
        }
    }

    /// Computes the minimum safe integer `substeps_per_sample` for an active stretch `lambda_check`,
    /// guaranteeing both longitudinal stretch and coupled Cosserat bending-shear optical modes stay
    /// comfortably inside the explicit Velocity-Verlet CFL stability bound (`omega_max * dt <= 1.32`).
    #[inline]
    pub fn compute_substeps_for_stretch(
        youngs_modulus: f64,
        gent_jm: f64,
        density: f64,
        l0: f64,
        sample_rate: u32,
        min_substeps: u32,
        lambda_check: f64,
    ) -> u32 {
        let e_tan = crate::material::gent_tangent_modulus(youngs_modulus, gent_jm, lambda_check.max(1.0));
        let c_peak = (e_tan / density).sqrt();
        let c_long = (youngs_modulus / density).sqrt();
        let omega_stretch = 2.0 * c_peak / l0;
        // Coupled Cosserat bending + shear Nyquist optical frequency: sqrt(4 + 2) * c_long / l0
        let omega_optical = 2.449_489_742_783_178 * c_long / l0;
        let omega_max = omega_stretch.max(omega_optical);
        let dt_audio = 1.0 / (sample_rate as f64);
        let needed = ((omega_max * dt_audio) / 1.32).ceil() as u32;
        min_substeps.max(needed).clamp(1, 8)
    }

    /// Computes detailed CFL stability diagnostics for the current parameters and stretch level.
    pub fn cfl_diagnostics(&self, peak_stretch: f64) -> CflDiagnostics {
        let p = self.sanitized();
        let d = p.derived();
        let substeps = Self::compute_substeps_for_stretch(
            p.youngs_modulus,
            d.gent_jm,
            p.density,
            d.l0,
            p.sample_rate,
            p.min_substeps_per_sample,
            peak_stretch.max(1.0),
        );
        let dt = (1.0 / (p.sample_rate as f64)) / (substeps as f64);
        let e_tan = crate::material::gent_tangent_modulus(p.youngs_modulus, d.gent_jm, peak_stretch.max(1.0));
        let c_peak = (e_tan / p.density).sqrt();

        // Velocity-Verlet stability limit is omega_max * dt < 2.0 -> cfl = (omega_max * dt) / 2.0 < 1.0
        let omega_stretch = 2.0 * c_peak / d.l0;
        let omega_bend = 2.0 * d.c_long / d.l0;
        let omega_twist = 2.0 * d.c_twist / d.l0;
        let omega_shear_1 = (d.shear_stiff_1 * d.l0 / d.rot_inertia_2).sqrt();
        let omega_shear_2 = (d.shear_stiff_2 * d.l0 / d.rot_inertia_1).sqrt();
        let omega_shear = omega_shear_1.max(omega_shear_2);

        let cfl_stretch = 0.5 * omega_stretch * dt;
        let cfl_bend = 0.5 * omega_bend * dt;
        let cfl_twist = 0.5 * omega_twist * dt;
        let cfl_shear = 0.5 * omega_shear * dt;

        // Viscous Nyquist Courant number: gamma_max * dt / 2 where gamma_max = 4 * eta / (rho * l0^2)
        let gamma_visc = 4.0 * p.viscosity / (p.density * d.l0 * d.l0);
        let cfl_visc_raw = 0.5 * gamma_visc * dt;

        let max_elastic_cfl = cfl_stretch.max(cfl_bend).max(cfl_twist).max(cfl_shear);

        CflDiagnostics {
            dt,
            substeps_per_sample: substeps,
            physics_rate_hz: (p.sample_rate as f64) * (substeps as f64),
            cfl_stretch,
            cfl_bend,
            cfl_twist,
            cfl_shear,
            cfl_visc_raw,
            max_elastic_cfl,
            stable: max_elastic_cfl < 0.95,
        }
    }
}

/// Precomputed continuum-mechanics invariants derived from `BandParams`.
#[derive(Clone, Copy, Debug)]
pub struct DerivedProps {
    pub l0: f64,
    pub inv_l0: f64,
    pub area0: f64,
    pub mass_per_node: f64,
    pub inv_mass: f64,
    pub total_mass: f64,
    pub i1: f64,
    pub i2: f64,
    pub i_polar: f64,
    pub j_torsion: f64,
    pub shear_modulus: f64,
    pub bend_stiff_1: f64,
    pub bend_stiff_2: f64,
    pub twist_stiff: f64,
    pub rot_inertia_1: f64,
    pub rot_inertia_2: f64,
    pub rot_inertia_3: f64,
    pub inv_rot_inertia_1: f64,
    pub inv_rot_inertia_2: f64,
    pub inv_rot_inertia_3: f64,
    pub shear_stiff_1: f64,
    pub shear_stiff_2: f64,
    pub c_long: f64,
    pub c_shear: f64,
    pub c_twist: f64,
    pub gent_jm: f64,
    pub inv_gent_jm: f64,
    pub tau_kv: f64,
    pub substeps_per_sample: u32,
    pub dt: f64,
}

/// Stability diagnostics across every continuum wave mode.
#[derive(Clone, Copy, Debug)]
pub struct CflDiagnostics {
    pub dt: f64,
    pub substeps_per_sample: u32,
    pub physics_rate_hz: f64,
    /// Stretch mode Courant number (`< 1.0` required for Velocity-Verlet).
    pub cfl_stretch: f64,
    /// Bending mode Courant number (`< 1.0` required).
    pub cfl_bend: f64,
    /// Torsional mode Courant number (`< 1.0` required).
    pub cfl_twist: f64,
    /// Optical shear-rotation Courant number (`< 1.0` required).
    pub cfl_shear: f64,
    /// Raw uncapped viscous Nyquist rate ratio (internally stabilized when `> 0.85`).
    pub cfl_visc_raw: f64,
    pub max_elastic_cfl: f64,
    pub stable: bool,
}
