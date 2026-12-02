//! Raycast-based pointer interactions: grab/pull/lift/pluck/twist rubber band, drag/add/remove
//! studio pins, orbital camera control, and keyboard shortcuts.

use bevy::{
    input::mouse::{MouseMotion, MouseWheel},
    prelude::*,
    window::PrimaryWindow,
};
use rubber_core::{BandPreset, MAX_PINS};

use crate::{
    bridge::{SimBridge, SimCommand},
    scene::{GrabIndicator, StudioCamera},
};

/// Active pointer drag state machine.
#[derive(Resource, Default)]
pub struct InteractionState {
    pub active_drag: DragTarget,
    /// Current drag height `y` when pulling a rubber band node (adjustable via Shift / Wheel).
    pub grab_height_y: f32,
    pub last_pointer_world: Option<Vec3>,
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum DragTarget {
    #[default]
    None,
    BandNode(usize),
    Pin(usize),
    OrbitCamera,
}

/// Ray-plane intersection against horizontal plane `y = plane_y`.
fn intersect_horizontal_plane(ray: Ray3d, plane_y: f32) -> Option<Vec3> {
    let denom = ray.direction.y;
    if denom.abs() < 1e-5 {
        return None;
    }
    let t = (plane_y - ray.origin.y) / denom;
    if t > 0.0 && t < 8.0 {
        Some(ray.origin + *ray.direction * t)
    } else {
        None
    }
}

/// Closest distance from a 3D point `p` to a `Ray3d`.
fn point_ray_distance(p: Vec3, ray: Ray3d) -> (f32, f32) {
    let rel = p - ray.origin;
    let t = rel.dot(*ray.direction).max(0.0);
    let closest = ray.origin + *ray.direction * t;
    ((p - closest).length(), t)
}

/// Finds the closest active pin intersected by `ray` within `pin.radius + margin`.
fn pick_pin(ray: Ray3d, bridge: &SimBridge, margin: f32) -> Option<usize> {
    let mut best: Option<(usize, f32)> = None;
    for i in 0..MAX_PINS {
        let pin = bridge.snapshot.pins[i];
        if pin.active == 0 {
            continue;
        }
        // Sample 5 points along pin shaft height to robustly pick vertical cylinders from any angle
        let base = Vec3::from_array(pin.base);
        let hit_radius = pin.radius + margin;
        for step in 0..=4 {
            let h = pin.height * (step as f32) * 0.25;
            let pt = base + Vec3::Y * h;
            let (dist, ray_t) = point_ray_distance(pt, ray);
            if dist <= hit_radius && best.is_none_or(|(_, bt)| ray_t < bt) {
                best = Some((i, ray_t));
            }
        }
    }
    best.map(|(idx, _)| idx)
}

/// Finds the closest rubber band node to `ray` within `max_dist`.
fn pick_band_node(ray: Ray3d, bridge: &SimBridge, max_dist: f32) -> Option<(usize, Vec3)> {
    let n = bridge.snapshot.node_count as usize;
    let mut best: Option<(usize, f32, Vec3)> = None;
    for i in 0..n {
        let p = Vec3::from_array(bridge.snapshot.nodes[i].pos);
        let (dist, _) = point_ray_distance(p, ray);
        if dist <= max_dist && best.is_none_or(|(_, bd, _)| dist < bd) {
            best = Some((i, dist, p));
        }
    }
    best.map(|(idx, _, pos)| (idx, pos))
}

type IndicatorQuery<'w, 's> =
    Query<'w, 's, (&'static mut Transform, &'static mut Visibility), (With<GrabIndicator>, Without<StudioCamera>)>;

/// Main pointer, camera, pin, and keyboard interaction system.
#[allow(clippy::too_many_arguments)]
pub fn handle_interactions(
    time: Res<Time>,
    mouse_buttons: Res<ButtonInput<MouseButton>>,
    keys: Res<ButtonInput<KeyCode>>,
    mut motion_events: MessageReader<MouseMotion>,
    mut wheel_events: MessageReader<MouseWheel>,
    window_q: Query<&Window, With<PrimaryWindow>>,
    mut camera_q: Query<(&Camera, &GlobalTransform, &mut Transform, &mut StudioCamera)>,
    mut indicator_q: IndicatorQuery,
    mut state: ResMut<InteractionState>,
    mut bridge: ResMut<SimBridge>,
) {
    // Accumulate mouse motion & wheel scroll deltas
    let mut mouse_delta = Vec2::ZERO;
    for ev in motion_events.read() {
        mouse_delta += ev.delta;
    }
    let mut scroll_y = 0.0f32;
    for ev in wheel_events.read() {
        scroll_y += ev.y;
    }

    // --- Keyboard shortcuts (pluck, presets, floor drop, twist plectoneme, reset) ---
    if keys.just_pressed(KeyCode::Space) {
        bridge.send(SimCommand::PluckDefaultSpan { amplitude: 0.016 });
    }
    if keys.just_pressed(KeyCode::KeyR) {
        state.active_drag = DragTarget::None;
        bridge.send(SimCommand::ReleaseGrab);
        bridge.send(SimCommand::ResetTwoPins);
    }
    if keys.just_pressed(KeyCode::KeyF) {
        state.active_drag = DragTarget::None;
        bridge.send(SimCommand::ReleaseGrab);
        bridge.send(SimCommand::ResetFloorDrop);
    }
    if keys.just_pressed(KeyCode::KeyP) {
        state.active_drag = DragTarget::None;
        bridge.send(SimCommand::ReleaseGrab);
        bridge.send(SimCommand::ResetTwistedLoop { full_twists: 4.0 });
    }
    if keys.just_pressed(KeyCode::Digit1) {
        bridge.send(SimCommand::ApplyPreset(BandPreset::ThinStationery));
    }
    if keys.just_pressed(KeyCode::Digit2) {
        bridge.send(SimCommand::ApplyPreset(BandPreset::ThickPackaging));
    }
    if keys.just_pressed(KeyCode::Digit3) {
        bridge.send(SimCommand::ApplyPreset(BandPreset::AgedStiff));
    }

    let Ok(window) = window_q.single() else {
        return;
    };
    let Ok((camera, cam_gtf, mut cam_tf, mut cam_state)) = camera_q.single_mut() else {
        return;
    };

    let cursor_ray = window
        .cursor_position()
        .and_then(|pos| camera.viewport_to_world(cam_gtf, pos).ok());

    let alt_held = keys.pressed(KeyCode::AltLeft) || keys.pressed(KeyCode::AltRight);
    let shift_held = keys.pressed(KeyCode::ShiftLeft) || keys.pressed(KeyCode::ShiftRight);

    // --- Scroll wheel: lift grabbed band node OR zoom camera ---
    if scroll_y.abs() > 1e-4 {
        if let DragTarget::BandNode(_) = state.active_drag {
            state.grab_height_y = (state.grab_height_y + scroll_y * 0.0045).clamp(0.003, 0.085);
        } else {
            cam_state.distance = (cam_state.distance * (1.0 - scroll_y * 0.07)).clamp(0.11, 0.68);
            *cam_tf = cam_state.compute_transform();
        }
    }

    // --- Right-click: toggle (place or remove) studio vertical pins on the tabletop ---
    if mouse_buttons.just_pressed(MouseButton::Right)
        && let Some(ray) = cursor_ray
    {
        if let Some(pin_idx) = pick_pin(ray, &bridge, 0.006) {
            bridge.send(SimCommand::RemovePin { index: pin_idx });
        } else if let Some(hit) = intersect_horizontal_plane(ray, 0.0)
            && hit.x.abs() < 0.24
            && hit.z.abs() < 0.24
            && let Some(free_slot) =
                (0..MAX_PINS).find(|&i| bridge.snapshot.pins[i].active == 0)
        {
            let r = bridge.default_pin_radius;
            let h = bridge.default_pin_height;
            bridge.send(SimCommand::SetPin {
                index: free_slot,
                x: hit.x as f64,
                z: hit.z as f64,
                radius: r,
                height: h,
            });
        }
    }

    // --- Begin drag (Middle-click or Left-click) ---
    if mouse_buttons.just_pressed(MouseButton::Middle) {
        state.active_drag = DragTarget::OrbitCamera;
    } else if mouse_buttons.just_pressed(MouseButton::Left) {
        if alt_held {
            state.active_drag = DragTarget::OrbitCamera;
        } else if let Some(ray) = cursor_ray {
            // Prioritize grabbing the rubber band if close, then pins, else orbit camera
            if let Some((node_idx, node_pos)) = pick_band_node(ray, &bridge, 0.015) {
                state.active_drag = DragTarget::BandNode(node_idx);
                state.grab_height_y = node_pos.y.clamp(0.005, 0.075);
                state.last_pointer_world = Some(node_pos);
                bridge.send(SimCommand::GrabNode {
                    node_index: node_idx,
                    target: [node_pos.x as f64, node_pos.y as f64, node_pos.z as f64],
                    stiffness: 1.0,
                });
            } else if let Some(pin_idx) = pick_pin(ray, &bridge, 0.006) {
                state.active_drag = DragTarget::Pin(pin_idx);
            } else {
                state.active_drag = DragTarget::OrbitCamera;
            }
        }
    }

    // --- Release drag ---
    let left_released = mouse_buttons.just_released(MouseButton::Left);
    let mid_released = mouse_buttons.just_released(MouseButton::Middle);
    if (left_released && state.active_drag != DragTarget::OrbitCamera)
        || (left_released && !mouse_buttons.pressed(MouseButton::Middle))
        || (mid_released && !mouse_buttons.pressed(MouseButton::Left))
    {
        if matches!(state.active_drag, DragTarget::BandNode(_)) {
            bridge.send(SimCommand::ReleaseGrab);
        }
        state.active_drag = DragTarget::None;
    }

    // --- Update active drag ---
    match state.active_drag {
        DragTarget::BandNode(_) => {
            if shift_held && mouse_delta.y.abs() > 0.0 {
                // Holding Shift lifts/lowers the grabbed band smoothly (for hooking over pins!)
                state.grab_height_y =
                    (state.grab_height_y - mouse_delta.y * 0.00045).clamp(0.003, 0.085);
            }
            if let Some(ray) = cursor_ray
                && let Some(mut hit) = intersect_horizontal_plane(ray, state.grab_height_y)
            {
                hit.x = hit.x.clamp(-0.36, 0.36);
                hit.z = hit.z.clamp(-0.36, 0.36);
                state.last_pointer_world = Some(hit);
                bridge.send(SimCommand::MoveGrab {
                    target: [hit.x as f64, hit.y as f64, hit.z as f64],
                });
            }
            // Hold T (or Shift+T for opposite direction) while grabbing to wind clean twist turns
            // scaled dynamically to the band's actual torsional stiffness C_t / L (~2–3 turns).
            let twist_torque = if keys.pressed(KeyCode::KeyT) {
                let d = bridge.params.derived();
                let dir = if shift_held { -1.0 } else { 1.0 };
                dir * (24.0 * d.twist_stiff / bridge.params.circumference).clamp(1e-6, 0.02)
            } else {
                0.0
            };
            bridge.send(SimCommand::SetGrabTwist { torque_nm: twist_torque });
        }
        DragTarget::Pin(pin_idx) => {
            if let Some(ray) = cursor_ray
                && let Some(mut hit) = intersect_horizontal_plane(ray, 0.0)
            {
                hit.x = hit.x.clamp(-0.32, 0.32);
                hit.z = hit.z.clamp(-0.32, 0.32);
                bridge.send(SimCommand::MovePin {
                    index: pin_idx,
                    x: hit.x as f64,
                    z: hit.z as f64,
                    dt_ui: time.delta_secs_f64().max(1.0 / 120.0),
                });
            }
        }
        DragTarget::OrbitCamera => {
            if mouse_delta.length_squared() > 0.0 {
                cam_state.yaw -= mouse_delta.x * 0.0055;
                cam_state.pitch = (cam_state.pitch + mouse_delta.y * 0.0055).clamp(0.14, 1.46);
                *cam_tf = cam_state.compute_transform();
            }
        }
        DragTarget::None => {}
    }

    // --- Update subtle tactile hover / grab indicator sphere ---
    if let Ok((mut ind_tf, mut ind_vis)) = indicator_q.single_mut() {
        match state.active_drag {
            DragTarget::BandNode(node_idx) => {
                let n = bridge.snapshot.node_count as usize;
                let p = Vec3::from_array(bridge.snapshot.nodes[node_idx % n].pos);
                ind_tf.translation = p;
                ind_tf.scale = Vec3::splat(1.25);
                *ind_vis = Visibility::Visible;
            }
            DragTarget::None => {
                if let Some(ray) = cursor_ray {
                    if let Some((_, p)) = pick_band_node(ray, &bridge, 0.014) {
                        ind_tf.translation = p;
                        ind_tf.scale = Vec3::splat(0.95);
                        *ind_vis = Visibility::Visible;
                    } else {
                        *ind_vis = Visibility::Hidden;
                    }
                } else {
                    *ind_vis = Visibility::Hidden;
                }
            }
            _ => {
                *ind_vis = Visibility::Hidden;
            }
        }
    }
}
