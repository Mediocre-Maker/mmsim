use bevy::mesh::{Indices, VertexAttributeValues};
use bevy::prelude::*;
use rubber_bevy::ribbon_mesh::{ATTRIBUTE_RUBBER_DATA, create_ribbon_mesh, update_ribbon_mesh};
use rubber_core::{BandParams, BandPreset, RenderSnapshot, RubberSim};

#[test]
fn ribbon_mesh_updates_poisson_contraction_strain_and_fracture_caps() {
    let params = BandParams::from_preset(BandPreset::ThinStationery);
    let mut sim = RubberSim::new(params);
    sim.setup_two_pin_stretch(0.120, 0.004, 0.035, 0.015);
    for _ in 0..240 {
        sim.step_sample();
    }

    let mut snap = RenderSnapshot::default();
    sim.write_snapshot(&mut snap);

    let mut mesh = create_ribbon_mesh(&snap);

    // 1. Verify all positions, normals, and custom RubberData attributes are finite and physical
    let Some(VertexAttributeValues::Float32x3(positions)) =
        mesh.attribute(Mesh::ATTRIBUTE_POSITION)
    else {
        panic!("Missing ATTRIBUTE_POSITION");
    };
    let Some(VertexAttributeValues::Float32x3(normals)) = mesh.attribute(Mesh::ATTRIBUTE_NORMAL)
    else {
        panic!("Missing ATTRIBUTE_NORMAL");
    };
    let Some(VertexAttributeValues::Float32x4(rubber_data)) =
        mesh.attribute(ATTRIBUTE_RUBBER_DATA)
    else {
        panic!("Missing ATTRIBUTE_RUBBER_DATA");
    };

    assert!(!positions.is_empty());
    assert_eq!(positions.len(), normals.len());
    assert_eq!(positions.len(), rubber_data.len());

    let mut max_strain = 0.0f32;
    let mut min_thickness_ratio = 2.0f32;
    let mut saw_flat_face = false;
    let mut saw_cut_side = false;

    for i in 0..(64 * 13) {
        let p = Vec3::from_array(positions[i]);
        let n = Vec3::from_array(normals[i]);
        let rd = rubber_data[i];
        assert!(p.is_finite(), "Non-finite position at {}", i);
        assert!(n.is_finite() && (n.length() - 1.0).abs() < 1e-3, "Non-unit normal at {}", i);
        max_strain = max_strain.max(rd[0]);
        min_thickness_ratio = min_thickness_ratio.min(rd[2]);
        if rd[1] == 0.0 {
            saw_flat_face = true;
        }
        if rd[1] == 1.0 {
            saw_cut_side = true;
        }
    }

    // Stretched band (lambda ~ 2.1) must exhibit positive strain (> 0.9) and Poisson thinning (< 0.75)
    assert!(max_strain > 0.9, "Expected positive strain > 0.9, got {}", max_strain);
    assert!(
        min_thickness_ratio < 0.76,
        "Expected Poisson thinning < 0.76, got {}",
        min_thickness_ratio
    );
    assert!(saw_flat_face && saw_cut_side, "Ribbon must distinguish flat faces and die-cut sides");

    // 2. Simulate fracture on edge 10 and verify mesh updates cleanly with sealed torn end caps
    snap.edge_active[10] = 0;
    snap.is_broken = true;
    update_ribbon_mesh(&mut mesh, &snap);

    let Some(Indices::U32(indices)) = mesh.indices() else {
        panic!("Missing U32 indices");
    };
    let active_tris = indices
        .as_chunks::<3>()
        .0
        .iter()
        .filter(|tri| !(tri[0] == 0 && tri[1] == 0 && tri[2] == 0))
        .count();
    // 63 intact segments * 24 tris + 2 end caps * 12 tris = 1536 triangles
    assert_eq!(active_tris, 63 * 24 + 2 * 12);
}
