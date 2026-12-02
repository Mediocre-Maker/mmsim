use rubber_core::{
    BandParams, BandPreset, RenderSnapshot, RubberSim, Vec3, encode_wav_i16_mono,
    material::{contracted_cross_section, gent_stress_and_energy, gent_tangent_modulus},
};

/// Simple Goertzel / DFT magnitude at `freq_hz` over a windowed PCM slice.
fn dft_magnitude(samples: &[f32], sample_rate: f64, freq_hz: f64) -> f64 {
    let n = samples.len() as f64;
    let omega = 2.0 * core::f64::consts::PI * freq_hz / sample_rate;
    let mut re = 0.0;
    let mut im = 0.0;
    for (k, &s) in samples.iter().enumerate() {
        // Hann window to suppress spectral leakage
        let w = 0.5 * (1.0 - (2.0 * core::f64::consts::PI * (k as f64) / n).cos());
        let x = (s as f64) * w;
        let phase = omega * (k as f64);
        re += x * phase.cos();
        im -= x * phase.sin();
    }
    (re * re + im * im).sqrt() / n
}

/// Finds the dominant frequency peak in `[f_min, f_max]` with fine parabolic refinement.
fn dominant_frequency(samples: &[f32], sample_rate: f64, f_min: f64, f_max: f64, step_hz: f64) -> (f64, f64) {
    let mut best_f = f_min;
    let mut best_mag = -1.0;
    let mut f = f_min;
    while f <= f_max {
        let mag = dft_magnitude(samples, sample_rate, f);
        if mag > best_mag {
            best_mag = mag;
            best_f = f;
        }
        f += step_hz;
    }
    // Fine local scan around peak
    let fine_step = step_hz * 0.1;
    let mut fine_best_f = best_f;
    let mut fine_best_mag = best_mag;
    let mut ff = (best_f - step_hz).max(f_min);
    while ff <= (best_f + step_hz).min(f_max) {
        let mag = dft_magnitude(samples, sample_rate, ff);
        if mag > fine_best_mag {
            fine_best_mag = mag;
            fine_best_f = ff;
        }
        ff += fine_step;
    }
    (fine_best_f, fine_best_mag)
}

/// Computes band energy ratio above `split_hz` vs `[50 Hz, 4000 Hz]`.
fn high_freq_ratio(samples: &[f32], sample_rate: f64, split_hz: f64) -> f64 {
    let mut low_e = 0.0;
    let mut high_e = 0.0;
    let mut f = 60.0;
    while f <= 4000.0 {
        let mag = dft_magnitude(samples, sample_rate, f);
        let e = mag * mag;
        if f < split_hz {
            low_e += e;
        } else {
            high_e += e;
        }
        f += 25.0;
    }
    high_e / (low_e + high_e + 1e-30)
}

#[test]
fn cfl_stability_across_presets_and_extremes() {
    let presets = [
        BandPreset::ThinStationery,
        BandPreset::ThickPackaging,
        BandPreset::AgedStiff,
    ];
    for preset in presets {
        let params = BandParams::from_preset(preset);
        let cfl_rest = params.cfl_diagnostics(1.0);
        let cfl_high = params.cfl_diagnostics(0.8 * params.break_stretch);
        assert!(
            cfl_rest.stable && cfl_high.stable,
            "Preset {:?} CFL unstable: rest={:?}, high={:?}",
            preset,
            cfl_rest,
            cfl_high
        );

        let mut sim = RubberSim::new(params);
        sim.setup_two_pin_stretch(0.45 * params.circumference * 1.8, 0.004, 0.035, 0.015);
        sim.displace_span_for_pluck(2, 24, Vec3::new(0.0, 0.0, 0.012));
        for _ in 0..4800 {
            let s = sim.step_sample();
            assert!(s.is_finite(), "Non-finite PCM for preset {:?}", preset);
        }
        assert!(sim.is_finite(), "Non-finite physics state for preset {:?}", preset);
    }

    // Extreme slider corners: short, stiff, high-N, heavy viscosity
    let extreme = BandParams {
        circumference: 0.070,
        width: 0.010,
        thickness: 0.0006,
        youngs_modulus: 9.0e6,
        viscosity: 280.0,
        node_count: 96,
        ..BandParams::default()
    };
    let cfl = extreme.cfl_diagnostics(2.5);
    assert!(cfl.stable, "Extreme parameters should auto-substep to remain CFL-stable: {:?}", cfl);
    let mut sim = RubberSim::new(extreme);
    sim.setup_two_pin_stretch(0.06, 0.003, 0.03, 0.015);
    for _ in 0..2400 {
        let s = sim.step_sample();
        assert!(s.is_finite());
    }
    assert!(sim.is_finite());
}

#[test]
fn symplectic_energy_conservation_without_damping() {
    let params = BandParams {
        viscosity: 0.0,
        air_drag_scale: 0.0,
        gravity: 0.0,
        self_collision: false,
        fracture_enabled: false,
        min_substeps_per_sample: 2,
        ..BandParams::from_preset(BandPreset::ThinStationery)
    };
    let mut sim = RubberSim::new(params);
    sim.floor_enabled = false;
    sim.reset_twisted_circle(Vec3::ZERO, false, 0.0, 0.001);

    // Spin the free-floating 3D rubber band so centrifugal force keeps it smoothly in the
    // taut C^infinity hyperelastic Gent regime (lambda > 1.05) while simultaneously exciting
    // nonlinear radial breathing, out-of-plane 3D bending, Cosserat shear, and torsion.
    let n = sim.node_count();
    let spin_omega = 1_100.0; // rad/s -> centrifugal stretch equilibrium around lambda ~ 1.25
    for i in 0..n {
        let theta = 2.0 * core::f64::consts::PI * (i as f64) / (n as f64);
        sim.pos[i].x *= 1.30;
        sim.pos[i].z *= 1.22;
        sim.pos[i].y += 0.0018 * (2.0 * theta).cos();
        let p = sim.pos[i];
        // Rigid spin velocity v = omega_y x p plus 3D bending/breathing perturbation
        let v_spin = Vec3::new(0.0, spin_omega, 0.0).cross(p);
        sim.vel[i] = v_spin + Vec3::new(0.15 * theta.sin(), 0.35 * (2.0 * theta).sin(), -0.12 * theta.cos());
        sim.ang_vel[i] = Vec3::new(2.0 * theta.cos(), spin_omega + 2.0 * theta.sin(), 5.0 * (2.0 * theta).sin());
    }
    sim.invalidate_forces();
    sim.step_sample();

    let e0 = sim.energy_breakdown().total();
    assert!(e0 > 1e-3, "Initial mechanical energy should be significant: {}", e0);

    // Integrate 48,000 audio samples (= 96,000 symplectic Velocity-Verlet + DLM SO(3) substeps = 1.0 s)
    let mut max_rel_err = 0.0f64;
    let mut min_lam_seen = f64::INFINITY;
    let mut snap_dbg = RenderSnapshot::default();
    for k in 0..48_000 {
        sim.step_sample();
        if k % 480 == 0 {
            let e = sim.energy_breakdown().total();
            let rel = (e - e0).abs() / e0;
            max_rel_err = max_rel_err.max(rel);
            sim.write_snapshot(&mut snap_dbg);
            for i in 0..n {
                min_lam_seen = min_lam_seen.min(snap_dbg.nodes[i].stretch as f64);
            }
        }
    }
    let e_end = sim.energy_breakdown().total();
    let end_rel = (e_end - e0).abs() / e0;
    eprintln!(
        "[symplectic energy] 96k substeps: e0={:.6} J, e_end={:.6} J, end_rel={:.6}, max_rel={:.6}, min_lam={:.4}",
        e0, e_end, end_rel, max_rel_err, min_lam_seen
    );
    assert!(min_lam_seen > 1.0, "Spinning ring stayed cleanly in smooth taut regime: min_lam={}", min_lam_seen);
    assert!(
        max_rel_err < 0.002,
        "Symplectic Velocity-Verlet + DLM SO(3) energy drift exceeded 0.2%: e0={:.6}, e_end={:.6}, end_rel={:.6}, max_rel={:.6}",
        e0,
        e_end,
        end_rel,
        max_rel_err
    );
}

#[test]
fn hyperelastic_gent_j_curve_and_slack_buckling() {
    let e_mod = 1.6e6;
    let params = BandParams::from_preset(BandPreset::ThinStationery);
    let jm = params.derived().gent_jm;

    // 1. Exact slack buckling: zero stress in compression above LAMBDA_CRUSH
    for &lam in &[0.70, 0.80, 0.90, 0.99, 1.0] {
        let (p, w) = gent_stress_and_energy(e_mod, jm, lam);
        assert_eq!(p, 0.0, "Slack band at lambda={} must have zero compressive stress", lam);
        assert_eq!(w, 0.0);
    }

    // 2. Initial tangent slope dP/dlambda(1) == E
    let eps = 1e-5;
    let (p_eps, _) = gent_stress_and_energy(e_mod, jm, 1.0 + eps);
    let slope_1 = p_eps / eps;
    assert!(
        (slope_1 - e_mod).abs() / e_mod < 1e-3,
        "Initial tangent modulus mismatch: got {}, expected {}",
        slope_1,
        e_mod
    );

    // 3. Soft Neo-Hookean mid-region transitioning into J-curve stiffening
    let et_2 = gent_tangent_modulus(e_mod, jm, 2.0);
    let et_45 = gent_tangent_modulus(e_mod, jm, 4.5);
    assert!(et_2 < e_mod, "Mid-stretch Neo-Hookean should soften relative to E: {}", et_2);
    assert!(et_45 > 1.8 * e_mod, "High-stretch Gent J-curve should stiffen strongly: {}", et_45);

    // 4. Exact conservative derivative dW/dlambda == P(lambda)
    for &lam in &[0.55, 1.15, 2.0, 3.5, 4.8] {
        let h = 1e-6;
        let (_, w_plus) = gent_stress_and_energy(e_mod, jm, lam + h);
        let (_, w_minus) = gent_stress_and_energy(e_mod, jm, lam - h);
        let dw_dl = (w_plus - w_minus) / (2.0 * h);
        let (p, _) = gent_stress_and_energy(e_mod, jm, lam);
        let rel = (dw_dl - p).abs() / (p.abs() + 1.0);
        assert!(rel < 1e-5, "dW/dlambda != P at lambda={}: dw={}, p={}", lam, dw_dl, p);
    }
}

#[test]
fn poisson_cross_section_contraction_preserves_volume() {
    let w0 = 0.002;
    let t0 = 0.0012;
    let nu = 0.49;
    let lambda = 2.25;
    let (w, t) = contracted_cross_section(w0, t0, nu, lambda);
    // Expected ~ 1 / sqrt(2.25) = 0.6667
    let expected_ratio = lambda.powf(-nu);
    assert!((w / w0 - expected_ratio).abs() < 1e-6);
    assert!((t / t0 - expected_ratio).abs() < 1e-6);
    // Nearly incompressible volume ratio V / V0 = lambda^(1 - 2*nu) ~ 1.016
    let vol_ratio = (w * t * lambda) / (w0 * t0);
    assert!((vol_ratio - 1.0).abs() < 0.025, "Volume ratio drift: {}", vol_ratio);
}

#[test]
fn anisotropic_ribbon_buckles_into_plectoneme_under_twist() {
    // Anisotropic flat ribbon (w/t = 2.3 -> B2/B1 = 5.2x) twisted above the Michell
    // critical twist threshold (n_crit ~ 3.0 turns) in zero-G.
    let params = BandParams {
        circumference: 0.130,
        width: 0.0025,
        thickness: 0.0011,
        youngs_modulus: 1.8e6,
        viscosity: 18.0,
        gravity: 0.0,
        air_drag_scale: 0.6,
        self_collision: true,
        fracture_enabled: false,
        ..BandParams::from_preset(BandPreset::ThinStationery)
    };
    let mut sim = RubberSim::new(params);
    sim.floor_enabled = false;
    // Seed with 4 full turns of supercritical twist + tiny 0.3 mm saddle imperfection
    let seed_y = 0.0003;
    sim.reset_twisted_circle(Vec3::ZERO, true, 4.0, seed_y);

    // Allow Michell instability (~5-8 Hz bending timescale) 0.55 s to snap into figure-8 writhe
    let mut max_y = 0.0f64;
    let mut saw_self_contact = false;
    for _ in 0..26_400 {
        sim.step_sample();
        if sim.last_self_contacts > 0 {
            saw_self_contact = true;
        }
        for i in 0..sim.node_count() {
            max_y = max_y.max(sim.pos[i].y.abs());
        }
    }

    assert!(sim.is_finite(), "Plectoneme buckling stayed finite");
    eprintln!(
        "[plectoneme] max_y = {:.2} mm (seed {:.2} mm, growth {:.1}x), saw_self_contact = {}",
        max_y * 1e3,
        seed_y * 1e3,
        max_y / seed_y,
        saw_self_contact
    );
    assert!(
        max_y > 0.008,
        "Supercritical twisted ribbon should buckle strongly out of plane into figure-8 plectoneme: max_y={:.4} m (seed={:.4} m)",
        max_y,
        seed_y
    );
}

#[test]
fn floor_stick_slip_rubber_friction() {
    let params = BandParams::from_preset(BandPreset::ThinStationery);
    let mut sim = RubberSim::new(params);
    // Standing on edge is the true minimum-energy physical resting pose of a cut latex ring (I1 < I2)
    sim.reset_circle(Vec3::new(0.0, 0.001, 0.0), true);

    // Settle onto floor for 0.15 s
    for _ in 0..7200 {
        sim.step_sample();
    }
    let com_start = {
        let mut s = Vec3::ZERO;
        for i in 0..sim.node_count() {
            s += sim.pos[i];
        }
        s / (sim.node_count() as f64)
    };
    assert!(com_start.y < 0.003 && com_start.y > 0.0, "Band settled on floor: y={}", com_start.y);

    // Pull gently on one node well within static friction capacity: other side should remain anchored
    let anchor_node = sim.node_count() / 2;
    let anchor_start = sim.pos[anchor_node];
    let grab_target = sim.pos[0] + Vec3::new(0.0005, 0.0, 0.0);
    sim.grab_node(0, grab_target, 0.2);
    for _ in 0..2400 {
        sim.step_sample();
    }
    let anchor_shift_small = (sim.pos[anchor_node] - anchor_start).length();
    assert!(
        anchor_shift_small < 0.0005,
        "Opposite side should stay stuck under sub-static pull: shift={:.5} m",
        anchor_shift_small
    );

    // Pull strongly across the desk well beyond static friction -> entire band slides
    sim.move_grab(sim.pos[0] + Vec3::new(0.08, 0.0, 0.0));
    for _ in 0..9600 {
        sim.step_sample();
    }
    let anchor_shift_large = (sim.pos[anchor_node] - anchor_start).length();
    assert!(
        anchor_shift_large > 0.015,
        "Band should slip cleanly when pull exceeds mu_s * N: shift={:.4} m",
        anchor_shift_large
    );
}

#[test]
fn fracture_and_whipback_produce_snap_transient() {
    // Use AgedStiff preset (breaks around lambda ~ 2.4) for fast deterministic snap test
    let params = BandParams::from_preset(BandPreset::AgedStiff);
    let mut sim = RubberSim::new(params);
    // Start stretched to lambda ~ 2.0 on two pins
    let lam0 = sim.setup_two_pin_stretch(0.115, 0.004, 0.035, 0.015);
    assert!(lam0 > 1.8 && lam0 < 2.25, "Initial stretch: {}", lam0);

    // Settle briefly (0.04 s)
    for _ in 0..1920 {
        sim.step_sample();
    }
    assert!(!sim.is_broken());

    // Pull pin 1 smoothly outward until fracture occurs, then record 0.15 s of whipback
    let dt_sample = 1.0 / (params.sample_rate as f64);
    let pull_speed = 0.25; // m/s
    let mut pcm = Vec::with_capacity(24_000);
    let mut fracture_sample_idx: Option<usize> = None;
    let mut peak_whip_speed = 0.0f64;
    let mut peak_dipole_pa = 0.0f64;

    for s_idx in 0..20_000 {
        if !sim.is_broken() {
            let new_base = sim.pins[1].base + Vec3::new(pull_speed * dt_sample, 0.0, 0.0);
            sim.move_pin(1, new_base, dt_sample);
        } else {
            sim.pins[1].velocity = Vec3::ZERO;
        }
        let sample = sim.step_sample();
        pcm.push(sample);

        if sim.is_broken() && fracture_sample_idx.is_none() {
            fracture_sample_idx = Some(s_idx);
        }
        if let Some(f_idx) = fracture_sample_idx {
            peak_dipole_pa = peak_dipole_pa.max(sim.last_acoustic.dipole_pa.abs());
            for i in 0..sim.node_count() {
                peak_whip_speed = peak_whip_speed.max(sim.vel[i].length());
            }
            if s_idx > f_idx + 7200 {
                break;
            }
        }
    }

    let f_idx = fracture_sample_idx.expect("Band must fracture when stretched past break_stretch");
    assert!(sim.is_finite(), "Post-fracture whipback remained completely finite");
    assert!(
        peak_whip_speed > 15.0,
        "Broken band should recoil with realistic whipback speed (>15 m/s), got {:.2} m/s",
        peak_whip_speed
    );

    // Measure pre-fracture RMS vs snap-window peak PCM
    let pre_start = f_idx.saturating_sub(1000);
    let pre_peak = pcm[pre_start..f_idx].iter().map(|v| v.abs()).fold(0.0f32, f32::max);
    let post_end = (f_idx + 2400).min(pcm.len());
    let snap_peak = pcm[f_idx..post_end].iter().map(|v| v.abs()).fold(0.0f32, f32::max);

    eprintln!(
        "[snap] fracture_sample={}, peak_whip={:.1} m/s, pre_peak={:.4}, snap_peak={:.4}, dipole_peak={:.4} Pa",
        f_idx, peak_whip_speed, pre_peak, snap_peak, peak_dipole_pa
    );
    assert!(
        snap_peak > 0.25 && snap_peak > pre_peak * 4.0,
        "Snap fracture must produce a strong acoustic crack transient: pre={}, snap={}",
        pre_peak,
        snap_peak
    );
    assert!(peak_dipole_pa > 0.005, "Snap whipback should radiate measurable air dipole pressure");
}

#[test]
fn pluck_acoustics_pitch_pitch_drop_and_viscoelastic_timbre() {
    let sr = 48_000.0;

    // --- 1. Fundamental pitch matches continuum mechanics prediction ---
    let params = BandParams::from_preset(BandPreset::ThinStationery);
    let mut sim = RubberSim::new(params);
    // Stretch L=0.125m around 2 pins separated by 0.115 m (lambda ~ 2.0)
    sim.setup_two_pin_stretch(0.115, 0.004, 0.035, 0.015);
    // Settle 20 ms
    for _ in 0..960 {
        sim.step_sample();
    }
    let mut snap = RenderSnapshot::default();
    sim.write_snapshot(&mut snap);
    let theoretical_f1 = snap.estimated_freq_hz as f64;

    // Gentle out-of-plane (+Y) pluck on the +Z straight span so front & back strands vibrate cleanly
    let n = sim.node_count();
    let span_end = n / 2 - 4;
    sim.displace_span_for_pluck(2, span_end, Vec3::new(0.0, 0.007, 0.0));

    let mut gentle_pcm = vec![0.0f32; 36_000];
    sim.step_block(&mut gentle_pcm);

    let (measured_f1, peak_mag) = dominant_frequency(&gentle_pcm[1200..24_000], sr, 60.0, 450.0, 2.0);
    let peak_amp = gentle_pcm.iter().map(|v| v.abs()).fold(0.0f32, f32::max);
    eprintln!(
        "[pluck gentle] theoretical_f1={:.1} Hz, measured_f1={:.1} Hz, peak_amp={:.3}, spec_mag={:.5}",
        theoretical_f1, measured_f1, peak_amp, peak_mag
    );
    assert!(peak_amp > 0.04, "Pluck should produce clearly audible PCM: {}", peak_amp);
    assert!(
        (measured_f1 - theoretical_f1).abs() / theoretical_f1 < 0.22,
        "Emergent acoustic fundamental ({:.1} Hz) should track continuum prediction ({:.1} Hz)",
        measured_f1,
        theoretical_f1
    );

    // --- 2. Large-amplitude pluck exhibits genuine downward pitch drop ("뜅~") ---
    // At low pre-stretch (lambda ~ 1.12, classic loose rubber band between two pegs),
    // transverse pluck amplitude strongly increases instantaneous stretch and tension,
    // creating the unmistakable downward "boing / 뜅~" pitch glide as amplitude decays.
    let mut sim_big = RubberSim::new(params);
    let lam_loose = sim_big.setup_two_pin_stretch(0.056, 0.004, 0.055, 0.028);
    for _ in 0..960 {
        sim_big.step_sample();
    }
    sim_big.displace_span_for_pluck(2, span_end, Vec3::new(0.0, 0.022, 0.0));
    let mut big_pcm = vec![0.0f32; 43_200];
    sim_big.step_block(&mut big_pcm);

    // Measure early attack window (3..38 ms, ~5 cycles at high amplitude) vs settled tail (180..450 ms)
    let (f_early, _) = dominant_frequency(&big_pcm[150..1850], sr, 60.0, 450.0, 1.5);
    let (f_late, _) = dominant_frequency(&big_pcm[8_600..21_600], sr, 60.0, 450.0, 1.5);
    eprintln!(
        "[pitch drop] lam0={:.2} | early_f={:.1} Hz -> late_f={:.1} Hz (drop={:+.1} Hz)",
        lam_loose,
        f_early,
        f_late,
        f_early - f_late
    );
    assert!(
        f_early > f_late + 5.0,
        "Large pluck should exhibit downward nonlinear pitch glide ('boing'): early={:.1} Hz, late={:.1} Hz",
        f_early,
        f_late
    );

    // --- 3. Higher Young's modulus E raises emergent pitch ---
    let stiff_params = BandParams {
        youngs_modulus: params.youngs_modulus * 2.25, // ~1.5x higher pitch
        ..params
    };
    let mut sim_stiff = RubberSim::new(stiff_params);
    sim_stiff.setup_two_pin_stretch(0.115, 0.004, 0.035, 0.015);
    for _ in 0..960 {
        sim_stiff.step_sample();
    }
    sim_stiff.displace_span_for_pluck(2, span_end, Vec3::new(0.0, 0.007, 0.0));
    let mut stiff_pcm = vec![0.0f32; 24_000];
    sim_stiff.step_block(&mut stiff_pcm);
    let (stiff_f1, _) = dominant_frequency(&stiff_pcm[1000..18_000], sr, 80.0, 600.0, 2.0);
    eprintln!(
        "[stiffness pitch] E={:.1}MPa -> {:.1} Hz vs E={:.1}MPa -> {:.1} Hz (ratio={:.2})",
        params.youngs_modulus * 1e-6,
        measured_f1,
        stiff_params.youngs_modulus * 1e-6,
        stiff_f1,
        stiff_f1 / measured_f1
    );
    assert!(
        stiff_f1 > measured_f1 * 1.30,
        "2.25x stiffer modulus must raise emergent pitch by ~1.5x: {} vs {}",
        stiff_f1,
        measured_f1
    );

    // --- 4. Higher Kelvin-Voigt viscosity eta rolls off high frequencies (warmer rubber timbre) ---
    let low_eta = BandParams { viscosity: 2.0, ..params };
    let high_eta = BandParams { viscosity: 120.0, ..params };

    let mut sim_low = RubberSim::new(low_eta);
    sim_low.setup_two_pin_stretch(0.115, 0.004, 0.035, 0.015);
    for _ in 0..960 {
        sim_low.step_sample();
    }
    sim_low.displace_span_for_pluck(2, span_end, Vec3::new(0.0, 0.015, 0.0));
    let mut pcm_low = vec![0.0f32; 16_000];
    sim_low.step_block(&mut pcm_low);

    let mut sim_high = RubberSim::new(high_eta);
    sim_high.setup_two_pin_stretch(0.115, 0.004, 0.035, 0.015);
    for _ in 0..960 {
        sim_high.step_sample();
    }
    sim_high.displace_span_for_pluck(2, span_end, Vec3::new(0.0, 0.015, 0.0));
    let mut pcm_high = vec![0.0f32; 16_000];
    sim_high.step_block(&mut pcm_high);

    let hf_low = high_freq_ratio(&pcm_low[400..12_000], sr, 750.0);
    let hf_high = high_freq_ratio(&pcm_high[400..12_000], sr, 750.0);
    eprintln!("[viscoelastic timbre] HF(>750Hz) ratio: eta=2 -> {:.4}, eta=120 -> {:.4}", hf_low, hf_high);
    assert!(
        hf_high < hf_low,
        "Higher Kelvin-Voigt viscosity should damp high frequencies more strongly: high_eta={:.4} vs low_eta={:.4}",
        hf_high,
        hf_low
    );

    // --- 5. Snapshot packing stays ~2.7 KB (nodes + pins) and round-trips cleanly ---
    let mut pack_buf = [0.0f32; 1024];
    let packed_f32s = snap.pack_f32(&mut pack_buf);
    let packed_bytes = packed_f32s * 4;
    assert_eq!(packed_bytes, 2800, "64-node + 8-pin snapshot should be ~2.73 KB (2800 B)");
    let unpacked = RenderSnapshot::unpack_f32(&pack_buf[..packed_f32s]).unwrap();
    assert_eq!(unpacked.node_count, snap.node_count);
    assert!((unpacked.nodes[10].pos[0] - snap.nodes[10].pos[0]).abs() < 1e-6);
    assert_eq!(unpacked.pins[0].active, 1);
    assert_eq!(unpacked.pins[1].active, 1);

    // --- 5b. Full state export/import handover preserves exact pose & velocities ---
    let state_blob = sim.export_state_f64();
    let mut sim_clone = RubberSim::new(BandParams::default());
    assert!(sim_clone.import_state_f64(&state_blob, Some(48_000)));
    assert_eq!(sim_clone.node_count(), sim.node_count());
    assert!((sim_clone.pos[15] - sim.pos[15]).length() < 1e-12);
    assert!((sim_clone.vel[15] - sim.vel[15]).length() < 1e-12);
    assert_eq!(sim_clone.pins[0].active, sim.pins[0].active);

    // --- 6. WAV encoding header sanity ---
    let wav = encode_wav_i16_mono(48_000, &gentle_pcm[..4800]);
    assert_eq!(&wav[0..4], b"RIFF");
    assert_eq!(&wav[8..12], b"WAVE");
    assert_eq!(wav.len(), 44 + 4800 * 2);
}

#[test]
fn interactive_twist_winding_and_all_preset_fracture_stability() {
    // 1. Holding interactive T-key scaled twist torque winds real twist cleanly without spin blowup
    let params = BandParams::from_preset(BandPreset::ThinStationery);
    let mut sim = RubberSim::new(params);
    sim.setup_two_pin_stretch(0.085, 0.004, 0.035, 0.015);
    let d = params.derived();
    let torque = (24.0 * d.twist_stiff / params.circumference).clamp(1e-6, 0.02);
    let grab_idx = 16;
    let grab_pos = sim.pos[grab_idx];
    sim.grab_node(grab_idx, grab_pos, 1.0);
    sim.set_grab_twist_torque(torque);

    let (d1_init, _, _) = sim.quat[grab_idx].directors();
    for _ in 0..7200 {
        // 0.15 s of fingertip twist winding
        sim.step_sample();
    }
    assert!(sim.is_finite(), "Interactive twist winding must remain finite");
    let (d1_after, _, _) = sim.quat[grab_idx].directors();
    let max_omega = sim.ang_vel[..sim.node_count()]
        .iter()
        .map(|w| w.length())
        .fold(0.0f64, f64::max);
    assert!(
        d1_init.dot(d1_after) < 0.85,
        "Interactive twist torque should visibly rotate ribbon frame: dot={:.3}",
        d1_init.dot(d1_after)
    );
    assert!(
        max_omega < 8000.0,
        "Rotational damping should keep twist angular speed bounded: max_omega={:.1}",
        max_omega
    );

    // 2. Stretching every preset smoothly to fracture & whipback stays 100% finite
    for preset in [
        BandPreset::ThinStationery,
        BandPreset::ThickPackaging,
        BandPreset::AgedStiff,
    ] {
        let p = BandParams::from_preset(preset);
        let mut s = RubberSim::new(p);
        let sep0 = 0.44 * p.circumference * (0.78 * p.break_stretch);
        s.setup_two_pin_stretch(sep0, 0.0042, 0.036, 0.015);
        for _ in 0..480 {
            s.step_sample();
        }
        let dt_s = 1.0 / (p.sample_rate as f64);
        let mut broke = false;
        let mut post_steps = 0usize;
        for _ in 0..32_000 {
            if !s.is_broken() {
                let target = s.pins[1].base + Vec3::new(0.45 * dt_s, 0.0, 0.0);
                s.move_pin(1, target, dt_s);
            } else {
                broke = true;
                s.pins[1].velocity = Vec3::ZERO;
                post_steps += 1;
                if post_steps >= 4800 {
                    break;
                }
            }
            let pcm = s.step_sample();
            assert!(pcm.is_finite(), "Non-finite PCM during {:?} fracture", preset);
        }
        assert!(broke, "Preset {:?} must fracture when pin 1 is stretched past break_stretch", preset);
        assert_eq!(s.fracture_count, 1, "Preset {:?} should snap cleanly at a single weakest site", preset);
        assert!(s.is_finite(), "Preset {:?} must remain finite after whipback", preset);
    }

    // 3. Lowering break_stretch below uniform live stretch snaps cleanly at ONE weakest site (never shatters!)
    let mut p_drop = BandParams::from_preset(BandPreset::AgedStiff);
    let mut s_drop = RubberSim::new(p_drop);
    s_drop.setup_two_pin_stretch(0.110, 0.0042, 0.036, 0.014);
    for _ in 0..480 {
        s_drop.step_sample();
    }
    p_drop.break_stretch = 1.8;
    s_drop.set_params(p_drop);
    for _ in 0..4800 {
        s_drop.step_sample();
    }
    assert_eq!(
        s_drop.fracture_count, 1,
        "Lowering break_stretch under uniform load must snap cleanly at 1 site, got {}",
        s_drop.fracture_count
    );
    assert!(s_drop.is_finite());
}
