//! `rubber-core` — Pure-Rust, zero-allocation 48–96 kHz Cosserat elastic ribbon physics
//! and physics-emergent acoustic engine for a parametric yellow rubber band.

pub mod acoustics;
pub mod command;
pub mod contact;
pub mod material;
pub mod math;
pub mod params;
pub mod sim;
pub mod snapshot;

pub use acoustics::{AcousticRadiator, AcousticSample, encode_wav_i16_mono};
pub use contact::{GrabHandle, MAX_PINS, Pin};
pub use math::{Quat, Vec3};
pub use params::{BandParams, BandPreset, CflDiagnostics, DEFAULT_SAMPLE_RATE, DerivedProps, MAX_NODES};
pub use sim::{EnergyBreakdown, RubberSim};
pub use snapshot::{MAX_PACKED_SNAPSHOT_FLOATS, NodeSnapshot, PinSnapshot, RenderSnapshot};
