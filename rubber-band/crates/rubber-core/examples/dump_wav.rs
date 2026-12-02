//! Generates real 48 kHz WAV verification clips directly from `rubber-core` physics:
//! - `pluck_stationery.wav`    (standard #16 yellow band gentle & medium plucks)
//! - `pluck_pitch_drop.wav`    (big amplitude "뜅~" nonlinear pitch glide pluck)
//! - `pluck_thick_parcel.wav`  (wide #64 packaging band)
//! - `snap_fracture.wav`       (over-stretch -> fracture crack + whipback slap)
//! - `floor_drop.wav`          (rubber band dropped onto desk floor)
//!
//! Also benchmarks 128-sample AudioWorklet block CPU time!

use std::fs;
use std::path::{Path, PathBuf};
use std::time::Instant;

use rubber_core::{BandParams, BandPreset, RenderSnapshot, RubberSim, Vec3, encode_wav_i16_mono};

fn write_wav(dir: &Path, name: &str, sample_rate: u32, samples: &[f32]) {
    let bytes = encode_wav_i16_mono(sample_rate, samples);
    let path = dir.join(name);
    fs::write(&path, bytes).expect("failed to write wav file");
    let peak = samples.iter().map(|v| v.abs()).fold(0.0f32, f32::max);
    let rms = (samples.iter().map(|v| (*v as f64) * (*v as f64)).sum::<f64>()
        / (samples.len().max(1) as f64))
        .sqrt();
    let peak_db = 20.0 * (peak.max(1e-6) as f64).log10();
    let rms_db = 20.0 * (rms.max(1e-6)).log10();
    println!(
        "  wrote {:<24} | {:.2}s | peak={:.3} ({:+.1} dBFS) | rms={:.4} ({:+.1} dBFS)",
        name,
        samples.len() as f64 / sample_rate as f64,
        peak,
        peak_db,
        rms,
        rms_db
    );
}

fn main() {
    let out_dir = PathBuf::from("target/wav_out");
    fs::create_dir_all(&out_dir).expect("failed to create wav output dir");

    println!("=== rubber-core M1 Physics & Acoustics WAV Verification ===");

    // 1. Standard #16 stationery band pluck (3 stretches: loose, medium, tight)
    {
        let params = BandParams::from_preset(BandPreset::ThinStationery);
        let cfl = params.cfl_diagnostics(3.0);
        println!(
            "\n[Preset: ThinStationery] L={:.0}mm w={:.1}mm t={:.1}mm E={:.1}MPa eta={:.0} | physics={}Hz (substeps={}) CFL_max={:.3}",
            params.circumference * 1e3,
            params.width * 1e3,
            params.thickness * 1e3,
            params.youngs_modulus * 1e-6,
            params.viscosity,
            cfl.physics_rate_hz as u32,
            cfl.substeps_per_sample,
            cfl.max_elastic_cfl
        );

        let mut all_pcm = Vec::new();
        for &(sep, disp, label) in &[
            (0.085, 0.010, "loose (lam~1.5)"),
            (0.115, 0.012, "medium (lam~2.0)"),
            (0.175, 0.014, "tight (lam~3.0)"),
        ] {
            let mut sim = RubberSim::new(params);
            let lam = sim.setup_two_pin_stretch(sep, 0.004, 0.035, 0.015);
            for _ in 0..960 {
                sim.step_sample();
            }
            let mut snap = RenderSnapshot::default();
            sim.write_snapshot(&mut snap);
            println!(
                "  {:<18}: lam={:.2}, mean_T={:.2}N, est_f1={:.1}Hz",
                label, lam, snap.mean_tension_n, snap.estimated_freq_hz
            );
            let span_end = sim.node_count() / 2 - 4;
            sim.displace_span_for_pluck(2, span_end, Vec3::new(0.0, 0.0, disp));
            let mut buf = vec![0.0f32; 43_200]; // 0.9 s per pluck
            sim.step_block(&mut buf);
            all_pcm.extend_from_slice(&buf);
        }
        write_wav(&out_dir, "pluck_stationery.wav", params.sample_rate, &all_pcm);
    }

    // 2. Large-amplitude "뜅~" pitch-drop pluck (low pre-stretch lambda ~ 1.12)
    {
        let params = BandParams::from_preset(BandPreset::ThinStationery);
        let mut sim = RubberSim::new(params);
        sim.setup_two_pin_stretch(0.056, 0.004, 0.055, 0.028);
        for _ in 0..960 {
            sim.step_sample();
        }
        let span_end = sim.node_count() / 2 - 4;
        sim.displace_span_for_pluck(2, span_end, Vec3::new(0.0, 0.022, 0.0));
        let mut buf = vec![0.0f32; 57_600]; // 1.2 s
        sim.step_block(&mut buf);
        write_wav(&out_dir, "pluck_pitch_drop.wav", params.sample_rate, &buf);
    }

    // 3. Thick #64 packaging band pluck
    {
        let params = BandParams::from_preset(BandPreset::ThickPackaging);
        let mut sim = RubberSim::new(params);
        sim.setup_two_pin_stretch(0.165, 0.005, 0.040, 0.018);
        for _ in 0..960 {
            sim.step_sample();
        }
        let span_end = sim.node_count() / 2 - 4;
        sim.displace_span_for_pluck(2, span_end, Vec3::new(0.0, 0.0, 0.018));
        let mut buf = vec![0.0f32; 57_600];
        sim.step_block(&mut buf);
        write_wav(&out_dir, "pluck_thick_parcel.wav", params.sample_rate, &buf);
    }

    // 4. Over-stretch -> fracture crack + whipback slap
    {
        let params = BandParams::from_preset(BandPreset::AgedStiff);
        let mut sim = RubberSim::new(params);
        sim.setup_two_pin_stretch(0.115, 0.004, 0.035, 0.015);
        for _ in 0..1920 {
            sim.step_sample();
        }
        let dt_s = 1.0 / (params.sample_rate as f64);
        let mut buf = Vec::with_capacity(38_400);
        let mut frac_at = None;
        for idx in 0..38_400 {
            if !sim.is_broken() {
                let target = sim.pins[1].base + Vec3::new(0.22 * dt_s, 0.0, 0.0);
                sim.move_pin(1, target, dt_s);
            } else {
                sim.pins[1].velocity = Vec3::ZERO;
                if frac_at.is_none() {
                    frac_at = Some(idx as f64 * dt_s);
                }
            }
            buf.push(sim.step_sample());
        }
        println!("  [snap_fracture] fractured at t={:?}s (count={})", frac_at, sim.fracture_count);
        write_wav(&out_dir, "snap_fracture.wav", params.sample_rate, &buf);
    }

    // 5. Floor drop bounce
    {
        let params = BandParams::from_preset(BandPreset::ThinStationery);
        let mut sim = RubberSim::new(params);
        sim.reset_circle(Vec3::new(0.0, 0.08, 0.0), false);
        let mut buf = vec![0.0f32; 28_800]; // 0.6 s
        sim.step_block(&mut buf);
        write_wav(&out_dir, "floor_drop.wav", params.sample_rate, &buf);
    }

    // 6. Real-time AudioWorklet 128-sample block CPU benchmark
    {
        let params = BandParams::from_preset(BandPreset::ThinStationery);
        let mut sim = RubberSim::new(params);
        sim.setup_two_pin_stretch(0.115, 0.004, 0.035, 0.015);
        sim.displace_span_for_pluck(2, 28, Vec3::new(0.0, 0.0, 0.015));

        let mut block = [0.0f32; 128];
        let blocks = 1000;
        let t0 = Instant::now();
        for _ in 0..blocks {
            sim.step_block(&mut block);
        }
        let elapsed_ms = t0.elapsed().as_secs_f64() * 1000.0;
        let per_block_ms = elapsed_ms / (blocks as f64);
        let budget_ms = 128.0 / 48.0; // 2.667 ms
        let phys_hz = params.sample_rate * sim.derived().substeps_per_sample;
        println!(
            "\n[Benchmark] 128-sample block @ {}Hz physics (N={}): {:.3} ms / {:.3} ms budget ({:.1}% CPU)",
            phys_hz,
            params.node_count,
            per_block_ms,
            budget_ms,
            100.0 * per_block_ms / budget_ms
        );
    }
}
