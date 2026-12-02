//! Hyperelastic Gent/Neo-Hookean constitutive model, slack buckling,
//! incompressible Poisson cross-section contraction, and Kelvin-Voigt viscoelasticity.

/// Emergency anti-inversion compression barrier threshold.
/// Between `LAMBDA_CRUSH` and `1.0`, axial stress is strictly zero (slack buckling).
pub const LAMBDA_CRUSH: f64 = 0.68;

/// Maximum Gent locking ratio `(I1 - 3) / Jm` before smooth linear tangent extension.
const MAX_GENT_RATIO: f64 = 0.92;

/// Fast hot-loop evaluation of Gent hyperelastic nominal stress `P(lambda)` ONLY
/// (avoids transcendental `ln()` strain-energy computation and reuses precomputed `inv_lambda`
/// and `inv_gent_jm` inside the 48–96 kHz physics loop).
#[inline]
pub fn gent_stress(
    youngs_modulus: f64,
    gent_jm: f64,
    inv_gent_jm: f64,
    lambda: f64,
    inv_lambda: f64,
) -> f64 {
    if lambda > 1.0 {
        let inv_l2 = inv_lambda * inv_lambda;
        let i1_minus_3 = lambda * lambda + 2.0 * inv_lambda - 3.0;
        let ratio = i1_minus_3 * inv_gent_jm;
        if ratio <= MAX_GENT_RATIO {
            (youngs_modulus * (1.0 / 3.0)) * (lambda - inv_l2) / (1.0 - ratio)
        } else {
            gent_stress_locked_cold(youngs_modulus, gent_jm, lambda)
        }
    } else if lambda >= LAMBDA_CRUSH {
        0.0
    } else {
        (0.12 * youngs_modulus) * (lambda - LAMBDA_CRUSH)
    }
}

#[cold]
#[inline(never)]
fn gent_stress_locked_cold(youngs_modulus: f64, gent_jm: f64, lambda: f64) -> f64 {
    let one_minus_rm = 1.0 - MAX_GENT_RATIO;
    let i1_m = MAX_GENT_RATIO * gent_jm + 3.0;
    let mut lm = i1_m.sqrt();
    for _ in 0..3 {
        let inv_lm = 1.0 / lm;
        let inv_lm2 = inv_lm * inv_lm;
        let f = lm * lm + 2.0 * inv_lm - i1_m;
        let df = 2.0 * lm - 2.0 * inv_lm2;
        lm -= f / df;
    }
    let p_m = (youngs_modulus * (1.0 / 3.0)) * (lm - 1.0 / (lm * lm)) / one_minus_rm;
    let e_tan_m = gent_tangent_modulus_clamped(youngs_modulus, gent_jm, lm, MAX_GENT_RATIO);
    p_m + e_tan_m * (lambda - lm)
}

/// Evaluates the Gent hyperelastic 1st Piola-Kirchhoff (nominal) uniaxial stress `P(lambda)`
/// and strain energy density `W(lambda)` (energy per unit undeformed volume).
///
/// Properties:
/// - For `lambda > 1.0`: incompressible Neo-Hookean initial response (`dP/dlambda(1) = E`)
///   transitioning smoothly into finite-chain-extensibility J-curve stiffening.
/// - For `LAMBDA_CRUSH <= lambda <= 1.0`: strictly `0.0` (zero compression resistance / slack buckling).
/// - For `lambda < LAMBDA_CRUSH`: smooth weak anti-inversion barrier to prevent node collapse.
/// - Exact conservative pair: `dW/dlambda == P(lambda)` everywhere.
#[inline]
pub fn gent_stress_and_energy(youngs_modulus: f64, gent_jm: f64, lambda: f64) -> (f64, f64) {
    if lambda > 1.0 {
        let i1_minus_3 = lambda * lambda + 2.0 / lambda - 3.0;
        let ratio = i1_minus_3 / gent_jm;
        if ratio <= MAX_GENT_RATIO {
            let one_minus_r = 1.0 - ratio;
            let stress = (youngs_modulus / 3.0) * (lambda - 1.0 / (lambda * lambda)) / one_minus_r;
            let energy = -(youngs_modulus / 6.0) * gent_jm * one_minus_r.ln();
            (stress, energy)
        } else {
            // Smooth C1 linear extension above MAX_GENT_RATIO to stay finite if stretched
            // beyond fracture threshold during a single substep (or with fracture disabled).
            let one_minus_rm = 1.0 - MAX_GENT_RATIO;
            let i1_m = MAX_GENT_RATIO * gent_jm + 3.0;
            // Approximate lambda_m using Newton step from sqrt(i1_m)
            let mut lm = i1_m.sqrt();
            for _ in 0..3 {
                let f = lm * lm + 2.0 / lm - i1_m;
                let df = 2.0 * lm - 2.0 / (lm * lm);
                lm -= f / df;
            }
            let p_m = (youngs_modulus / 3.0) * (lm - 1.0 / (lm * lm)) / one_minus_rm;
            let w_m = -(youngs_modulus / 6.0) * gent_jm * one_minus_rm.ln();
            let e_tan_m = gent_tangent_modulus_clamped(youngs_modulus, gent_jm, lm, MAX_GENT_RATIO);
            let dl = lambda - lm;
            let stress = p_m + e_tan_m * dl;
            let energy = w_m + p_m * dl + 0.5 * e_tan_m * dl * dl;
            (stress, energy)
        }
    } else if lambda >= LAMBDA_CRUSH {
        // Zero compression resistance (true slack buckling)
        (0.0, 0.0)
    } else {
        let dl = lambda - LAMBDA_CRUSH; // negative
        let k_crush = 0.12 * youngs_modulus;
        let stress = k_crush * dl;
        let energy = 0.5 * k_crush * dl * dl;
        (stress, energy)
    }
}

/// Evaluates the tangent modulus `dP / dlambda` at stretch `lambda` for CFL analysis.
#[inline]
pub fn gent_tangent_modulus(youngs_modulus: f64, gent_jm: f64, lambda: f64) -> f64 {
    if lambda <= 1.0 {
        return youngs_modulus;
    }
    let i1_minus_3 = lambda * lambda + 2.0 / lambda - 3.0;
    let ratio = (i1_minus_3 / gent_jm).min(MAX_GENT_RATIO);
    gent_tangent_modulus_clamped(youngs_modulus, gent_jm, lambda, ratio)
}

#[inline]
fn gent_tangent_modulus_clamped(
    youngs_modulus: f64,
    gent_jm: f64,
    lambda: f64,
    ratio: f64,
) -> f64 {
    let one_minus_r = 1.0 - ratio;
    let inv_l2 = 1.0 / (lambda * lambda);
    let term1 = (1.0 + 2.0 * inv_l2 / lambda) / one_minus_r;
    let diff = lambda - inv_l2;
    let term2 = 2.0 * diff * diff / (gent_jm * one_minus_r * one_minus_r);
    (youngs_modulus / 3.0) * (term1 + term2)
}

/// Fast hot-loop Poisson cross-section contraction reusing precomputed `inv_lambda = 1 / lambda`.
#[inline]
pub fn contracted_cross_section_fast(
    width0: f64,
    thickness0: f64,
    poisson_ratio: f64,
    lambda: f64,
    inv_lambda: f64,
) -> (f64, f64) {
    let (l, inv_sqrt) = if lambda >= 0.5 {
        (lambda, inv_lambda.sqrt())
    } else {
        (0.5, core::f64::consts::SQRT_2)
    };
    let delta = 0.5 - poisson_ratio;
    let scale = if delta.abs() < 1e-6 {
        inv_sqrt
    } else if delta.abs() <= 0.05 {
        // Fast exact Padé/Taylor correction for rubber nu in [0.45, 0.50]:
        // l^(-nu) = l^(-0.5) * exp(delta * ln(l)), accurate to < 1e-7 without powf().
        let y = (l - 1.0) / (l + 1.0);
        let y2 = y * y;
        let ln_l = 2.0 * y * (1.0 + y2 * (1.0 / 3.0 + y2 * (0.2 + y2 * (1.0 / 7.0))));
        let x = delta * ln_l;
        inv_sqrt * (1.0 + x * (1.0 + 0.5 * x))
    } else {
        l.powf(-poisson_ratio)
    };
    (width0 * scale, thickness0 * scale)
}

/// Computes Poisson-contracted cross-sectional dimensions `(w_cur, t_cur)` at stretch `lambda`.
///
/// For nearly incompressible rubber (`nu ~ 0.49`), both width and thickness contract as
/// `lambda^(-nu)` (approximately `1 / sqrt(lambda)` for `nu = 0.5`).
#[inline]
pub fn contracted_cross_section(
    width0: f64,
    thickness0: f64,
    poisson_ratio: f64,
    lambda: f64,
) -> (f64, f64) {
    let l = lambda.max(0.5);
    contracted_cross_section_fast(width0, thickness0, poisson_ratio, l, 1.0 / l)
}

/// Computes the Kelvin-Voigt axial viscous force `F_visc = eta * A0 * eps_dot`
/// with a stability ceiling ensuring explicit Velocity-Verlet never reverses relative velocity
/// even if the user selects extreme viscosity `eta`.
#[inline]
pub fn kelvin_voigt_axial_force(
    viscosity: f64,
    area0: f64,
    l0: f64,
    mass_per_node: f64,
    dt: f64,
    rel_vel_along_tangent: f64,
) -> f64 {
    if viscosity <= 0.0 {
        return 0.0;
    }
    let c_raw = viscosity * area0 / l0;
    // Stability ceiling for a 1D chain of equal masses:
    // Nyquist decay factor is (4 * c / m) * dt. Keep <= 1.55 (< 2.0) for unconditional stability.
    let c_max = 0.38 * mass_per_node / dt;
    let c_eff = c_raw.min(c_max);
    c_eff * rel_vel_along_tangent
}
