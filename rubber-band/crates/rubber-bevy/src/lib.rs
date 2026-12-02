//! `rubber-bevy` — Minimal Bevy 0.20 3D scene renderer with custom WESL/WGSL natural latex
//! rubber shader (`MaterialExtension`), beveled dynamic ribbon mesh, studio pegs/shadows,
//! and raycast-based pointer interactions.

pub mod bridge;
pub mod interaction;
pub mod latex_material;
pub mod ribbon_mesh;
pub mod scene;
#[cfg(target_arch = "wasm32")]
pub mod web_bridge;

use bevy::prelude::*;
#[cfg(target_arch = "wasm32")]
use wasm_bindgen::prelude::*;

use bridge::SimBridge;
use interaction::{InteractionState, handle_interactions};
use latex_material::RubberLatexMaterialPlugin;
use scene::{setup_studio_scene, sync_scene_from_snapshot};

/// Core Bevy plugin mounting the rubber-band 3D studio renderer and interaction systems.
pub struct RubberBandRendererPlugin;

impl Plugin for RubberBandRendererPlugin {
    fn build(&self, app: &mut App) {
        app.init_resource::<SimBridge>()
            .init_resource::<InteractionState>()
            .add_plugins(RubberLatexMaterialPlugin)
            .add_systems(Startup, setup_studio_scene);

        #[cfg(target_arch = "wasm32")]
        app.add_systems(
            Update,
            (
                handle_interactions,
                web_bridge::poll_web_bridge,
                sync_scene_from_snapshot,
                web_bridge::cache_fallback_handover_state,
            )
                .chain(),
        );

        #[cfg(not(target_arch = "wasm32"))]
        app.add_systems(
            Update,
            (handle_interactions, sync_scene_from_snapshot).chain(),
        );
    }
}

/// Configures and builds the Bevy `App` targeting either a native window or a web `<canvas>`.
pub fn build_app(canvas_selector: Option<String>) -> App {
    let mut app = App::new();

    let primary_window = Window {
        title: "Parametric Yellow Rubber Band — Cosserat Physics & Acoustics".into(),
        canvas: canvas_selector,
        fit_canvas_to_parent: true,
        prevent_default_event_handling: true,
        ..default()
    };

    app.add_plugins(
        DefaultPlugins
            .set(WindowPlugin {
                primary_window: Some(primary_window),
                ..default()
            })
            .set(AssetPlugin {
                // Embedded shader assets require no HTTP `.meta` sidecar files on static web hosts
                meta_check: bevy::asset::AssetMetaCheck::Never,
                ..default()
            }),
    )
    .add_plugins(RubberBandRendererPlugin);

    app
}

/// WebAssembly entrypoint invoked from `web/index.html` to mount the Bevy canvas.
#[cfg(target_arch = "wasm32")]
#[wasm_bindgen]
pub fn start_rubber_bevy(canvas_selector: &str) {
    build_app(Some(canvas_selector.to_string())).run();
}
