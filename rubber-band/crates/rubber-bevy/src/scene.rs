//! Studio 3D scene setup: matte tabletop floor, tight-cascade millimeter shadows,
//! backlit SSS rim lighting, machined studio pins, orbital camera, and ribbon mesh sync.

use bevy::{
    camera::visibility::NoFrustumCulling,
    core_pipeline::tonemapping::Tonemapping,
    light::{CascadeShadowConfigBuilder, GlobalAmbientLight, ShadowFilteringMethod},
    prelude::*,
};
use rubber_core::MAX_PINS;

use crate::{
    bridge::SimBridge,
    latex_material::{RubberLatexExtension, RubberLatexMaterial, RubberLatexUniform},
    ribbon_mesh::{create_ribbon_mesh, update_ribbon_mesh},
};

/// Marker for the primary dynamic rubber band entity.
#[derive(Component)]
pub struct RubberBandMesh;

/// Marker linking a spawned pin visual entity to its slot in `RenderSnapshot::pins`.
#[derive(Component)]
pub struct PinVisual {
    pub index: usize,
}

/// Marker for the subtle hover/grab indicator sphere on the band.
#[derive(Component)]
pub struct GrabIndicator;

/// Orbital studio camera state.
#[derive(Component)]
pub struct StudioCamera {
    pub target: Vec3,
    pub yaw: f32,
    pub pitch: f32,
    pub distance: f32,
}

impl StudioCamera {
    pub fn compute_transform(&self) -> Transform {
        let cp = self.pitch.cos();
        let sp = self.pitch.sin();
        let sy = self.yaw.sin();
        let cy = self.yaw.cos();
        let offset = Vec3::new(cp * sy, sp, cp * cy) * self.distance;
        Transform::from_translation(self.target + offset).looking_at(self.target, Vec3::Y)
    }
}

/// Spawns the macro studio environment, lights, camera, pegs, and dynamic rubber band mesh.
pub fn setup_studio_scene(
    mut commands: Commands,
    mut meshes: ResMut<Assets<Mesh>>,
    mut std_materials: ResMut<Assets<StandardMaterial>>,
    mut latex_materials: ResMut<Assets<RubberLatexMaterial>>,
    bridge: Res<SimBridge>,
) {
    // Clean warm-neutral studio backdrop & soft ambient fill
    commands.insert_resource(ClearColor(Color::srgb(0.86, 0.84, 0.79)));

    commands.insert_resource(GlobalAmbientLight {
        color: Color::srgb(0.96, 0.95, 0.92),
        brightness: 240.0,
        affects_lightmapped_meshes: true,
    });

    // --- Studio Tabletop Floor (y = 0.0) ---
    let floor_mesh = meshes.add(Plane3d::default().mesh().size(1.6, 1.6));
    let floor_mat = std_materials.add(StandardMaterial {
        base_color: Color::srgb(0.83, 0.80, 0.75),
        perceptual_roughness: 0.90,
        metallic: 0.0,
        reflectance: 0.24,
        ..default()
    });
    commands.spawn((
        Mesh3d(floor_mesh),
        MeshMaterial3d(floor_mat),
        Transform::from_xyz(0.0, 0.0, 0.0),
    ));

    // Recessed warm matte studio cutting-mat disc (diameter 29 cm) providing clean contrast
    // so both golden-ochre latex AND pale-lemon stress whitening stand out clearly
    let mat_ring_mesh = meshes.add(Cylinder::new(0.145, 0.0004));
    let mat_ring_mat = std_materials.add(StandardMaterial {
        base_color: Color::srgb(0.75, 0.72, 0.67),
        perceptual_roughness: 0.93,
        metallic: 0.0,
        reflectance: 0.20,
        ..default()
    });
    commands.spawn((
        Mesh3d(mat_ring_mesh),
        MeshMaterial3d(mat_ring_mat),
        Transform::from_xyz(0.0, -0.0001, 0.0),
    ));

    // --- Lighting Rig (WebGL2-safe: 1 shadow-casting DirectionalLight + 2 studio PointLights) ---
    let tight_cascades = CascadeShadowConfigBuilder {
        num_cascades: 1,
        minimum_distance: 0.02,
        first_cascade_far_bound: 0.50,
        maximum_distance: 0.50,
        overlap_proportion: 0.2,
    }
    .build();

    // Primary warm studio key light (front-top-left, clean acne-free millimeter shadows)
    commands.spawn((
        DirectionalLight {
            color: Color::srgb(1.0, 0.97, 0.91),
            illuminance: 13_500.0,
            shadow_maps_enabled: true,
            shadow_depth_bias: 0.0024,
            shadow_normal_bias: 0.0065,
            ..default()
        },
        tight_cascades,
        Transform::from_xyz(-0.32, 0.65, 0.36).looking_at(Vec3::new(0.0, 0.01, 0.0), Vec3::Y),
    ));

    // Warm golden rim backlight (rear-top-right) illuminating thin-shell SSS & glossy edges
    commands.spawn((
        PointLight {
            color: Color::srgb(1.0, 0.90, 0.74),
            intensity: 24_000.0,
            range: 2.5,
            radius: 0.08,
            shadow_maps_enabled: false,
            ..default()
        },
        Transform::from_xyz(0.22, 0.28, -0.52),
    ));

    // Subtle cool sky fill light (right-front)
    commands.spawn((
        PointLight {
            color: Color::srgb(0.84, 0.91, 1.0),
            intensity: 6_500.0,
            range: 2.5,
            radius: 0.12,
            shadow_maps_enabled: false,
            ..default()
        },
        Transform::from_xyz(0.48, 0.36, 0.34),
    ));

    // --- Orbital Macro Studio Camera (hero framing of 12–22 cm band) ---
    let cam_state = StudioCamera {
        target: Vec3::new(0.0, 0.014, 0.0),
        yaw: 0.16,
        pitch: 0.52,
        distance: 0.205,
    };
    let cam_tf = cam_state.compute_transform();
    commands.spawn((
        Camera3d::default(),
        Projection::Perspective(PerspectiveProjection {
            fov: 38.0_f32.to_radians(),
            near: 0.005,
            far: 10.0,
            ..default()
        }),
        Tonemapping::AcesFitted,
        Msaa::Sample4,
        ShadowFilteringMethod::Hardware2x2,
        cam_tf,
        cam_state,
    ));

    // --- Dynamic Beveled Rubber Band Ribbon + Custom WESL/WGSL Latex Shader ---
    let ribbon_mesh = meshes.add(create_ribbon_mesh(&bridge.snapshot));
    let latex_mat = latex_materials.add(RubberLatexMaterial {
        base: StandardMaterial {
            base_color: Color::WHITE,
            perceptual_roughness: 0.84,
            metallic: 0.0,
            ..default()
        },
        extension: RubberLatexExtension {
            params: RubberLatexUniform::default(),
        },
    });

    commands.spawn((
        Mesh3d(ribbon_mesh),
        MeshMaterial3d(latex_mat),
        Transform::IDENTITY,
        NoFrustumCulling,
        RubberBandMesh,
    ));

    // --- Studio Cylindrical Pins (Pool of MAX_PINS = 8) ---
    let pin_mesh = meshes.add(Cylinder::new(1.0, 1.0));
    let pin_cap_mesh = meshes.add(Sphere::new(1.0));
    let pin_mat = std_materials.add(StandardMaterial {
        base_color: Color::srgb(0.76, 0.68, 0.54), // satin brushed brass / warm anodized peg
        perceptual_roughness: 0.34,
        metallic: 0.65,
        ..default()
    });
    let collar_mesh = meshes.add(Cylinder::new(1.45, 0.06));
    let collar_mat = std_materials.add(StandardMaterial {
        base_color: Color::srgb(0.24, 0.24, 0.25),
        perceptual_roughness: 0.55,
        metallic: 0.4,
        ..default()
    });

    for index in 0..MAX_PINS {
        commands
            .spawn((
                Transform::default(),
                Visibility::Hidden,
                PinVisual { index },
            ))
            .with_children(|parent| {
                // Main cylindrical shaft (unit radius, unit height centered at y=0.5)
                parent.spawn((
                    Mesh3d(pin_mesh.clone()),
                    MeshMaterial3d(pin_mat.clone()),
                    Transform::from_xyz(0.0, 0.5, 0.0),
                ));
                // Rounded dome tip
                parent.spawn((
                    Mesh3d(pin_cap_mesh.clone()),
                    MeshMaterial3d(pin_mat.clone()),
                    Transform::from_xyz(0.0, 1.0, 0.0).with_scale(Vec3::new(1.0, 0.12, 1.0)),
                ));
                // Base flange collar sitting cleanly on the studio tabletop
                parent.spawn((
                    Mesh3d(collar_mesh.clone()),
                    MeshMaterial3d(collar_mat.clone()),
                    Transform::from_xyz(0.0, 0.03, 0.0),
                ));
            });
    }

    // --- Subtle Tactile Grab / Hover Indicator ---
    let ind_mesh = meshes.add(Sphere::new(0.0032));
    let ind_mat = std_materials.add(StandardMaterial {
        base_color: Color::srgba(1.0, 0.92, 0.65, 0.65),
        emissive: LinearRgba::new(0.45, 0.32, 0.08, 1.0),
        alpha_mode: AlphaMode::Blend,
        unlit: true,
        ..default()
    });
    commands.spawn((
        Mesh3d(ind_mesh),
        MeshMaterial3d(ind_mat),
        Transform::default(),
        Visibility::Hidden,
        GrabIndicator,
    ));
}

/// Steps the local fallback physics (when not driven by AudioWorklet) and updates the ribbon mesh,
/// pin transforms, and dynamic latex shader uniforms every frame.
pub fn sync_scene_from_snapshot(
    time: Res<Time>,
    mut bridge: ResMut<SimBridge>,
    mut meshes: ResMut<Assets<Mesh>>,
    mut latex_materials: ResMut<Assets<RubberLatexMaterial>>,
    band_q: Query<(&Mesh3d, &MeshMaterial3d<RubberLatexMaterial>), With<RubberBandMesh>>,
    mut pin_q: Query<(&PinVisual, &mut Transform, &mut Visibility)>,
) {
    bridge.step_local_frame(time.delta_secs_f64());

    let snap = &bridge.snapshot;

    // 1. Update dynamic beveled ribbon mesh & shader uniform params
    if let Ok((mesh_handle, mat_handle)) = band_q.single() {
        if let Some(mut mesh) = meshes.get_mut(&mesh_handle.0) {
            update_ribbon_mesh(&mut mesh, snap);
        }
        if let Some(mut mat) = latex_materials.get_mut(&mat_handle.0) {
            let break_strain = (snap.break_stretch - 1.0).max(0.5);
            mat.extension.params.surface_params.z = break_strain;

            // Reflect aging/stiffening optically when user selects stiff/high-damping rubber
            let e_mpa = (bridge.params.youngs_modulus * 1e-6) as f32;
            let eta = bridge.params.viscosity as f32;
            let age_e = ((e_mpa - 2.4) / 3.0).clamp(0.0, 1.0);
            let age_eta = ((eta - 60.0) / 100.0).clamp(0.0, 1.0);
            mat.extension.params.texture_params.w = (0.55 * age_e + 0.45 * age_eta).clamp(0.0, 1.0);
        }
    }

    // 2. Sync active pin visuals from snapshot
    for (pin_vis, mut tf, mut vis) in &mut pin_q {
        let p = snap.pins[pin_vis.index];
        if p.active != 0 {
            *vis = Visibility::Visible;
            tf.translation = Vec3::from_array(p.base);
            tf.scale = Vec3::new(p.radius, p.height, p.radius);
        } else {
            *vis = Visibility::Hidden;
        }
    }
}
