//! Dynamic beveled/rounded flat-ribbon mesh builder driven directly by `RenderSnapshot`.
//!
//! Features:
//! - Rounded/beveled rectangular cross-section (12 perimeter vertices per ring) so specular
//!   highlights catch the chamfered latex edges realistically.
//! - Real-time incompressible Poisson cross-section contraction (`w, t ~ lambda^(-nu)`).
//! - Custom vertex attribute `ATTRIBUTE_RUBBER_DATA` (`Float32x4`) passing:
//!   - `x`: local engineering strain `max(stretch - 1.0, 0.0)` (drives stress whitening)
//!   - `y`: cut side-wall mask (`0.0` on smooth flat faces, `1.0` on die-cut side edges)
//!   - `z`: thickness ratio `t_cur / t_0` (drives thin-shell SSS backlit transmission)
//!   - `w`: material arc-length coordinate `u` (keeps micro-powder texture anchored to rubber)
//! - Clean fracture handling: fractured seams disconnect smoothly and display capped torn ends.
//! - Zero per-frame heap allocation after initial mesh creation (in-place vertex buffer updates).

use bevy::{
    asset::RenderAssetUsages,
    mesh::{Indices, MeshVertexAttribute, PrimitiveTopology, VertexAttributeValues},
    prelude::*,
    render::render_resource::VertexFormat,
};
use rubber_core::{MAX_NODES, RenderSnapshot};

/// Custom vertex attribute delivering per-vertex `[strain, side_mask, thickness_ratio, arc_u]`
/// to `rubber_latex.wesl` at `@location(8)`.
pub const ATTRIBUTE_RUBBER_DATA: MeshVertexAttribute =
    MeshVertexAttribute::new("RubberData", 0x5255_4253, VertexFormat::Float32x4);

/// Number of vertices around each rounded-bevel cross-section ring (plus 1 seam duplicate for UV).
const RING_SEGMENTS: usize = 12;
const RING_VERTS: usize = RING_SEGMENTS + 1;

/// Precomputed unit-box cross-section profile with chamfered/rounded corners.
///
/// Each entry holds `(x_w, y_t, nx_w, ny_t, side_mask, v_uv)` where:
/// - `x_w in [-0.5, 0.5]` scales by current width `w_cur` along `d1`
/// - `y_t in [-0.5, 0.5]` scales by current thickness `t_cur` along `d2`
/// - `(nx_w, ny_t)` is the outward local normal direction (scaled by `(1/w, 1/t)` or bevel angle)
/// - `side_mask` is `0.0` on flat faces (`±d2`), `1.0` on cut side walls (`±d1`), `0.5` on bevels.
#[derive(Clone, Copy)]
struct ProfilePoint {
    xw: f32,
    yt: f32,
    nx: f32,
    ny: f32,
    side_mask: f32,
    v_uv: f32,
}

/// 12-segment beveled rectangular cross-section (13 entries closing `v = 0..1`).
/// Corner bevel sits at ~18% inset for a crisp yet soft natural latex edge.
const CROSS_SECTION: [ProfilePoint; RING_VERTS] = [
    // Top flat face (+d2, side_mask = 0.0)
    ProfilePoint { xw: -0.36, yt:  0.50, nx:  0.000, ny:  1.000, side_mask: 0.0, v_uv: 0.000 },
    ProfilePoint { xw:  0.00, yt:  0.50, nx:  0.000, ny:  1.000, side_mask: 0.0, v_uv: 0.100 },
    ProfilePoint { xw:  0.36, yt:  0.50, nx:  0.000, ny:  1.000, side_mask: 0.0, v_uv: 0.200 },
    // Top-right bevel
    ProfilePoint { xw:  0.48, yt:  0.34, nx:  0.707, ny:  0.707, side_mask: 0.5, v_uv: 0.260 },
    // Right cut side wall (+d1, side_mask = 1.0)
    ProfilePoint { xw:  0.50, yt:  0.00, nx:  1.000, ny:  0.000, side_mask: 1.0, v_uv: 0.340 },
    // Bottom-right bevel
    ProfilePoint { xw:  0.48, yt: -0.34, nx:  0.707, ny: -0.707, side_mask: 0.5, v_uv: 0.420 },
    // Bottom flat face (-d2, side_mask = 0.0)
    ProfilePoint { xw:  0.36, yt: -0.50, nx:  0.000, ny: -1.000, side_mask: 0.0, v_uv: 0.480 },
    ProfilePoint { xw:  0.00, yt: -0.50, nx:  0.000, ny: -1.000, side_mask: 0.0, v_uv: 0.580 },
    ProfilePoint { xw: -0.36, yt: -0.50, nx:  0.000, ny: -1.000, side_mask: 0.0, v_uv: 0.680 },
    // Bottom-left bevel
    ProfilePoint { xw: -0.48, yt: -0.34, nx: -0.707, ny: -0.707, side_mask: 0.5, v_uv: 0.740 },
    // Left cut side wall (-d1, side_mask = 1.0)
    ProfilePoint { xw: -0.50, yt:  0.00, nx: -1.000, ny:  0.000, side_mask: 1.0, v_uv: 0.820 },
    // Top-left bevel
    ProfilePoint { xw: -0.48, yt:  0.34, nx: -0.707, ny:  0.707, side_mask: 0.5, v_uv: 0.900 },
    // Close back to top-left flat start
    ProfilePoint { xw: -0.36, yt:  0.50, nx:  0.000, ny:  1.000, side_mask: 0.0, v_uv: 1.000 },
];

/// Maximum allocated rings (`MAX_NODES + 1` for closed seam + 2 end-cap fans for fracture).
const MAX_RINGS: usize = MAX_NODES + 1;
const MAX_TUBE_VERTS: usize = MAX_RINGS * RING_VERTS;
/// 2 end-cap fans (center + 12 rim vertices each) used whenever an edge breaks.
const CAP_VERTS_PER_END: usize = 1 + RING_SEGMENTS;
const TOTAL_VERTS: usize = MAX_TUBE_VERTS + 2 * CAP_VERTS_PER_END;
const MAX_TUBE_TRIS: usize = MAX_NODES * RING_SEGMENTS * 2;
const MAX_CAP_TRIS: usize = 2 * RING_SEGMENTS;
const TOTAL_INDICES: usize = (MAX_TUBE_TRIS + MAX_CAP_TRIS) * 3;

/// Creates the pre-allocated dynamic ribbon `Mesh` with custom `ATTRIBUTE_RUBBER_DATA`.
pub fn create_ribbon_mesh(initial_snap: &RenderSnapshot) -> Mesh {
    let mut mesh = Mesh::new(
        PrimitiveTopology::TriangleList,
        RenderAssetUsages::MAIN_WORLD | RenderAssetUsages::RENDER_WORLD,
    );

    mesh.insert_attribute(Mesh::ATTRIBUTE_POSITION, vec![[0.0f32; 3]; TOTAL_VERTS]);
    mesh.insert_attribute(Mesh::ATTRIBUTE_NORMAL, vec![[0.0f32, 1.0, 0.0]; TOTAL_VERTS]);
    mesh.insert_attribute(Mesh::ATTRIBUTE_UV_0, vec![[0.0f32; 2]; TOTAL_VERTS]);
    mesh.insert_attribute(ATTRIBUTE_RUBBER_DATA, vec![[0.0f32, 0.0, 1.0, 0.0]; TOTAL_VERTS]);
    mesh.insert_indices(Indices::U32(vec![0u32; TOTAL_INDICES]));

    update_ribbon_mesh(&mut mesh, initial_snap);
    mesh
}

/// Updates all ribbon vertices, normals, Poisson-contracted cross-sections, `strain` attributes,
/// and fractured end caps **in-place** with zero heap allocations.
pub fn update_ribbon_mesh(mesh: &mut Mesh, snap: &RenderSnapshot) {
    let n = (snap.node_count as usize).clamp(3, MAX_NODES);
    let w0 = snap.base_width.max(0.0004);
    let t0 = snap.base_thickness.max(0.0003);
    let nu = snap.poisson_ratio;

    // Visual scaling note: real rubber band width/thickness are 1.1..6.0 mm (authentic SI scale).
    // Build ring vertices for rings `0..=n` (ring `n` duplicates ring `0` with `u = 1.0` for seamless UV).
    let mut ring_pos = [[0.0f32; 3]; TOTAL_VERTS];
    let mut ring_nrm = [[0.0f32, 1.0, 0.0]; TOTAL_VERTS];
    let mut ring_uv = [[0.0f32; 2]; TOTAL_VERTS];
    let mut ring_data = [[0.0f32, 0.0, 1.0, 0.0]; TOTAL_VERTS];

    // Precompute material arc-length UV scaling so procedural grain looks isotropic across widths
    let arc_uv_scale = (n as f32) * 0.28;

    for ring_idx in 0..=n {
        let node_idx = ring_idx % n;
        let nd = snap.nodes[node_idx];
        let center = Vec3::from_array(nd.pos);
        let d1 = Vec3::from_array(nd.d1).normalize_or(Vec3::X);
        let d2 = Vec3::from_array(nd.d2).normalize_or(Vec3::Y);
        let stretch = nd.stretch.max(0.5);

        // Incompressible Poisson cross-section contraction: w(lam), t(lam) = (w0, t0) * lam^(-nu)
        let poison_scale = stretch.powf(-nu);
        let w_cur = w0 * poison_scale;
        let t_cur = t0 * poison_scale;
        let strain = (stretch - 1.0).max(0.0);
        let u_norm = (ring_idx as f32) / (n as f32);
        let arc_u = u_norm * arc_uv_scale;

        let base_v = ring_idx * RING_VERTS;
        for (k, prof) in CROSS_SECTION.iter().enumerate() {
            let offset = d1 * (prof.xw * w_cur) + d2 * (prof.yt * t_cur);
            let p = center + offset;
            // Outward normal in world space
            let nrm = (d1 * prof.nx + d2 * prof.ny).normalize_or(d2);

            let vi = base_v + k;
            ring_pos[vi] = p.to_array();
            ring_nrm[vi] = nrm.to_array();
            ring_uv[vi] = [arc_u, prof.v_uv];
            ring_data[vi] = [strain, prof.side_mask, poison_scale, arc_u];
        }
    }

    // Write triangle indices: active edges form tube quads; fractured edges collapse cleanly
    // into zero-area degenerate triangles and spawn two sealed torn end-caps!
    let mut indices = [0u32; TOTAL_INDICES];
    let mut idx_cursor = 0usize;
    let mut cap_slot = 0usize;
    let cap_vert_base = MAX_TUBE_VERTS;

    for e in 0..n {
        let r0 = e;
        let r1 = e + 1; // For e = n - 1, ring n is the UV-seam duplicate of node 0
        if snap.edge_active[e] != 0 {
            let b0 = (r0 * RING_VERTS) as u32;
            let b1 = (r1 * RING_VERTS) as u32;
            for k in 0..RING_SEGMENTS {
                let k_u32 = k as u32;
                let i00 = b0 + k_u32;
                let i01 = b0 + k_u32 + 1;
                let i10 = b1 + k_u32;
                let i11 = b1 + k_u32 + 1;

                // Outward-facing CCW winding around edge tangent d3 = d1 x d2
                indices[idx_cursor] = i00;
                indices[idx_cursor + 1] = i10;
                indices[idx_cursor + 2] = i11;
                indices[idx_cursor + 3] = i00;
                indices[idx_cursor + 4] = i11;
                indices[idx_cursor + 5] = i01;
                idx_cursor += 6;
            }
        } else if cap_slot == 0 {
            // Broken seam between node `e` (tail end) and node `(e + 1) % n` (head end):
            // Emit two flat rubber tear caps facing outward along +/- tangent.
            cap_slot += 1;

            let n_tail = e;
            let n_head = (e + 1) % n;

            // End cap 0 at tail node `e` (outward normal points along +d3; flip CW ring to face +d3)
            let nd_t = snap.nodes[n_tail];
            let d1_t = Vec3::from_array(nd_t.d1).normalize_or(Vec3::X);
            let d2_t = Vec3::from_array(nd_t.d2).normalize_or(Vec3::Y);
            let d3_t = d1_t.cross(d2_t).normalize_or(Vec3::Z);
            emit_end_cap(
                &nd_t,
                d1_t,
                d2_t,
                d3_t,
                w0,
                t0,
                nu,
                true,
                cap_vert_base,
                &mut ring_pos,
                &mut ring_nrm,
                &mut ring_uv,
                &mut ring_data,
                &mut indices,
                &mut idx_cursor,
            );

            // End cap 1 at head node `(e + 1) % n` (outward normal points along -d3)
            let nd_h = snap.nodes[n_head];
            let d1_h = Vec3::from_array(nd_h.d1).normalize_or(Vec3::X);
            let d2_h = Vec3::from_array(nd_h.d2).normalize_or(Vec3::Y);
            let d3_h = -d1_h.cross(d2_h).normalize_or(Vec3::Z);
            emit_end_cap(
                &nd_h,
                d1_h,
                d2_h,
                d3_h,
                w0,
                t0,
                nu,
                false,
                cap_vert_base + CAP_VERTS_PER_END,
                &mut ring_pos,
                &mut ring_nrm,
                &mut ring_uv,
                &mut ring_data,
                &mut indices,
                &mut idx_cursor,
            );
        }
    }

    // Copy into Mesh buffers in-place (zero Vec reallocation!)
    if let Some(VertexAttributeValues::Float32x3(dst)) =
        mesh.attribute_mut(Mesh::ATTRIBUTE_POSITION)
    {
        dst.copy_from_slice(&ring_pos);
    }
    if let Some(VertexAttributeValues::Float32x3(dst)) =
        mesh.attribute_mut(Mesh::ATTRIBUTE_NORMAL)
    {
        dst.copy_from_slice(&ring_nrm);
    }
    if let Some(VertexAttributeValues::Float32x2(dst)) = mesh.attribute_mut(Mesh::ATTRIBUTE_UV_0) {
        dst.copy_from_slice(&ring_uv);
    }
    if let Some(VertexAttributeValues::Float32x4(dst)) = mesh.attribute_mut(ATTRIBUTE_RUBBER_DATA) {
        dst.copy_from_slice(&ring_data);
    }
    if let Some(Indices::U32(dst)) = mesh.indices_mut() {
        dst.copy_from_slice(&indices);
    }
}

#[allow(clippy::too_many_arguments)]
fn emit_end_cap(
    nd: &rubber_core::NodeSnapshot,
    d1: Vec3,
    d2: Vec3,
    cap_normal: Vec3,
    w0: f32,
    t0: f32,
    nu: f32,
    flip_winding: bool,
    vert_start: usize,
    pos_buf: &mut [[f32; 3]; TOTAL_VERTS],
    nrm_buf: &mut [[f32; 3]; TOTAL_VERTS],
    uv_buf: &mut [[f32; 2]; TOTAL_VERTS],
    data_buf: &mut [[f32; 4]; TOTAL_VERTS],
    idx_buf: &mut [u32; TOTAL_INDICES],
    idx_cursor: &mut usize,
) {
    let center = Vec3::from_array(nd.pos);
    let stretch = nd.stretch.max(0.5);
    let p_scale = stretch.powf(-nu);
    let w_cur = w0 * p_scale;
    let t_cur = t0 * p_scale;
    let strain = (stretch - 1.0).max(0.0);

    // Center vertex of torn cross-section (side_mask = 1.0 for rough torn latex texture)
    pos_buf[vert_start] = center.to_array();
    nrm_buf[vert_start] = cap_normal.to_array();
    uv_buf[vert_start] = [0.5, 0.5];
    data_buf[vert_start] = [strain, 1.0, p_scale, 0.0];

    for (k, prof) in CROSS_SECTION.iter().enumerate().take(RING_SEGMENTS) {
        let p = center + d1 * (prof.xw * w_cur) + d2 * (prof.yt * t_cur);
        let vi = vert_start + 1 + k;
        pos_buf[vi] = p.to_array();
        nrm_buf[vi] = cap_normal.to_array();
        uv_buf[vi] = [0.5 + prof.xw, 0.5 + prof.yt];
        data_buf[vi] = [strain, 1.0, p_scale, prof.v_uv];
    }

    let c_idx = vert_start as u32;
    for k in 0..RING_SEGMENTS {
        let a = (vert_start + 1 + k) as u32;
        let b = (vert_start + 1 + (k + 1) % RING_SEGMENTS) as u32;
        if *idx_cursor + 3 <= TOTAL_INDICES {
            if flip_winding {
                idx_buf[*idx_cursor] = c_idx;
                idx_buf[*idx_cursor + 1] = b;
                idx_buf[*idx_cursor + 2] = a;
            } else {
                idx_buf[*idx_cursor] = c_idx;
                idx_buf[*idx_cursor + 1] = a;
                idx_buf[*idx_cursor + 2] = b;
            }
            *idx_cursor += 3;
        }
    }
}
