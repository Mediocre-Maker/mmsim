//! Custom Bevy 0.20 `MaterialExtension` for realistic stationery natural yellow latex rubber.
//!
//! Renders:
//! - Ochre/mustard natural vulcanized latex albedo
//! - Strain-induced crystallization **stress whitening** (pale creamy lemon shift + roughness drop)
//! - **Thin-shell subsurface scattering** (backlit golden-amber translucency increasing as Poisson
//!   contraction thins the stretched band)
//! - Fine **anti-tack powder matte roughness & micro-bump** + coarser **die-cut side-wall texture**

use bevy::{
    asset::embedded_asset,
    mesh::MeshVertexBufferLayoutRef,
    pbr::{ExtendedMaterial, MaterialExtension, MaterialExtensionKey, MaterialExtensionPipeline, MeshPipelineKey},
    prelude::*,
    render::render_resource::{
        AsBindGroup, RenderPipelineDescriptor, ShaderType, SpecializedMeshPipelineError,
    },
    shader::ShaderRef,
};

use crate::ribbon_mesh::ATTRIBUTE_RUBBER_DATA;

const SHADER_PATH: &str = "embedded://rubber_bevy/shaders/rubber_latex.wesl";

/// 16-byte WebGL2-aligned uniform block driving the custom natural latex shader.
#[derive(Clone, Copy, Debug, ShaderType, Reflect)]
pub struct RubberLatexUniform {
    /// Unstretched natural ochre-mustard latex linear RGB + alpha (`w = 1.0`).
    pub base_color: Vec4,
    /// Stress-whitened pale creamy lemon linear RGB + max whitening blend weight (`w`).
    pub whitened_color: Vec4,
    /// Subsurface scatter warm honey-amber linear RGB + overall SSS strength (`w`).
    pub sss_color_and_strength: Vec4,
    /// `x`: resting matte roughness (~0.84)
    /// `y`: stretched satin roughness (~0.38)
    /// `z`: reference break engineering strain (`break_stretch - 1.0`)
    /// `w`: die-cut side-wall extra roughness (+0.11)
    pub surface_params: Vec4,
    /// `x`: powder micro-grain frequency
    /// `y`: procedural micro-bump strength
    /// `z`: grazing chalky Fresnel sheen strength
    /// `w`: subtle aged/oxidized tint shift (0.0 = fresh yellow, 1.0 = aged brownish-amber)
    pub texture_params: Vec4,
    /// `xyz`: unit direction toward the rear warm studio rim backlight (for WebGL2-safe SSS)
    /// `w`: relative backlight SSS intensity weight
    pub backlight_dir_and_weight: Vec4,
}

impl Default for RubberLatexUniform {
    fn default() -> Self {
        let back_dir = Vec3::new(0.22, 0.28, -0.52).normalize();
        Self {
            // Authentic warm golden-ochre / mustard natural latex (linear RGB ~ sRGB #D9A136)
            base_color: Vec4::new(0.69, 0.37, 0.042, 1.0),
            // Creamy pale lemon-ivory under strain-induced crystallization (linear RGB ~ sRGB #F8F1C4)
            whitened_color: Vec4::new(0.95, 0.89, 0.54, 0.94),
            // Warm honey-amber thin-shell backlit scatter
            sss_color_and_strength: Vec4::new(1.0, 0.62, 0.10, 0.85),
            surface_params: Vec4::new(0.82, 0.34, 4.2, 0.12),
            texture_params: Vec4::new(26.0, 0.045, 0.20, 0.0),
            backlight_dir_and_weight: Vec4::new(back_dir.x, back_dir.y, back_dir.z, 1.25),
        }
    }
}

/// Custom `MaterialExtension` paired with `StandardMaterial`.
#[derive(Asset, AsBindGroup, Reflect, Debug, Clone, Default)]
pub struct RubberLatexExtension {
    #[uniform(100)]
    pub params: RubberLatexUniform,
}

pub type RubberLatexMaterial = ExtendedMaterial<StandardMaterial, RubberLatexExtension>;

impl MaterialExtension for RubberLatexExtension {
    fn vertex_shader() -> ShaderRef {
        SHADER_PATH.into()
    }

    fn fragment_shader() -> ShaderRef {
        SHADER_PATH.into()
    }

    fn specialize(
        _pipeline: &MaterialExtensionPipeline,
        descriptor: &mut RenderPipelineDescriptor,
        layout: &MeshVertexBufferLayoutRef,
        key: MaterialExtensionKey<Self>,
    ) -> Result<(), SpecializedMeshPipelineError> {
        // Keep Bevy's default shadow / depth prepass vertex layout intact; only specialize
        // the forward/deferred material pass that uses `rubber_latex.wesl`.
        if descriptor.fragment.is_none()
            || key.mesh_key.contains(MeshPipelineKey::DEPTH_PREPASS)
            || key.mesh_key.contains(MeshPipelineKey::NORMAL_PREPASS)
        {
            return Ok(());
        }

        let vertex_layout = layout.0.get_layout(&[
            Mesh::ATTRIBUTE_POSITION.at_shader_location(0),
            Mesh::ATTRIBUTE_NORMAL.at_shader_location(1),
            Mesh::ATTRIBUTE_UV_0.at_shader_location(2),
            ATTRIBUTE_RUBBER_DATA.at_shader_location(8),
        ])?;
        descriptor.vertex.buffers = vec![vertex_layout];
        Ok(())
    }
}

/// Plugin registering the embedded `rubber_latex.wesl` shader and `RubberLatexMaterial`.
pub struct RubberLatexMaterialPlugin;

impl Plugin for RubberLatexMaterialPlugin {
    fn build(&self, app: &mut App) {
        embedded_asset!(app, "shaders/rubber_latex.wesl");
        app.add_plugins(MaterialPlugin::<RubberLatexMaterial>::default());
    }
}
