// Custom Bevy 0.20 WESL/WGSL shader for photorealistic stationery natural yellow latex rubber.
//
// Features:
// 1. Natural ochre/mustard vulcanized latex base albedo with subtle organic vulcanization mottling
// 2. Strain-induced crystallization (SIC) stress whitening: pale creamy lemon shift + roughness drop
// 3. Thin-shell subsurface scattering (backlit translucency boosted as Poisson contraction thins wall)
// 4. Fine anti-tack powder matte roughness, screen-space micro-bump, and coarser die-cut side-wall grain

import bevy_pbr::render::{
    forward_io::{VertexOutput, FragmentOutput},
    mesh_functions,
    mesh_view_bindings::{lights, view},
    pbr_fragment::pbr_input_from_standard_material,
    pbr_functions::{apply_pbr_lighting, main_pass_post_lighting_processing},
    pbr_types::STANDARD_MATERIAL_FLAGS_UNLIT_BIT,
    view_transformations::position_world_to_clip,
};

struct RubberLatexUniform {
    base_color: vec4<f32>,
    whitened_color: vec4<f32>,
    sss_color_and_strength: vec4<f32>,
    surface_params: vec4<f32>,
    texture_params: vec4<f32>,
    backlight_dir_and_weight: vec4<f32>,
};

@group(constants::MATERIAL_BIND_GROUP) @binding(100)
var<uniform> rubber: RubberLatexUniform;

struct RubberVertex {
    @builtin(instance_index) instance_index: u32,
    @location(0) position: vec3<f32>,
    @location(1) normal: vec3<f32>,
    @location(2) uv: vec2<f32>,
    // x = engineering strain (lambda - 1), y = die-cut side mask [0..1],
    // z = Poisson thickness ratio (t_cur / t_0), w = material arc coordinate
    @location(8) rubber_data: vec4<f32>,
};

struct RubberVertexOutput {
    @builtin(position) position: vec4<f32>,
    @location(0) world_position: vec4<f32>,
    @location(1) world_normal: vec3<f32>,
    @location(2) uv: vec2<f32>,
    @location(6) @interpolate(flat) instance_index: u32,
    @location(8) rubber_data: vec4<f32>,
};

@vertex
fn vertex(in: RubberVertex) -> RubberVertexOutput {
    var out: RubberVertexOutput;
    let world_from_local = mesh_functions::get_world_from_local(in.instance_index);
    out.world_position =
        mesh_functions::mesh_position_local_to_world(world_from_local, vec4<f32>(in.position, 1.0));
    out.position = position_world_to_clip(out.world_position.xyz);
    out.world_normal =
        mesh_functions::mesh_normal_local_to_world(in.normal, in.instance_index);
    out.uv = in.uv;
    out.instance_index = in.instance_index;
    out.rubber_data = in.rubber_data;
    return out;
}

// Fast 2D hash & smooth value noise (WebGL2 & WebGPU friendly, zero texture fetches)
fn hash21(p: vec2<f32>) -> f32 {
    var p3 = fract(vec3<f32>(p.x, p.y, p.x) * 0.1031);
    p3 += dot(p3, p3.yzx + 33.33);
    return fract((p3.x + p3.y) * p3.z);
}

fn value_noise(p: vec2<f32>) -> f32 {
    let i = floor(p);
    let f = fract(p);
    let u = f * f * (3.0 - 2.0 * f);
    let a = hash21(i + vec2<f32>(0.0, 0.0));
    let b = hash21(i + vec2<f32>(1.0, 0.0));
    let c = hash21(i + vec2<f32>(0.0, 1.0));
    let d = hash21(i + vec2<f32>(1.0, 1.0));
    return mix(mix(a, b, u.x), mix(c, d, u.x), u.y);
}

fn fbm2(p: vec2<f32>) -> f32 {
    var v = 0.0;
    var a = 0.5;
    var q = p;
    for (var i = 0; i < 3; i = i + 1) {
        v += a * value_noise(q);
        q = q * 2.07 + vec2<f32>(13.7, 7.3);
        a *= 0.5;
    }
    return v;
}

@fragment
fn fragment(
    in: RubberVertexOutput,
    @builtin(front_facing) is_front: bool,
) -> FragmentOutput {
    // Reconstruct Bevy's standard forward VertexOutput to leverage full PBR lighting & shadows
    var vo: VertexOutput;
    vo.position = in.position;
    vo.world_position = in.world_position;
    vo.world_normal = in.world_normal;
@if(VERTEX_UVS_A)
    vo.uv = in.uv;
@if(VERTEX_OUTPUT_INSTANCE_INDEX)
    vo.instance_index = in.instance_index;

    var pbr_input = pbr_input_from_standard_material(vo, is_front);

    let strain = max(in.rubber_data.x, 0.0);
    let side_mask = clamp(in.rubber_data.y, 0.0, 1.0);
    let thickness_ratio = clamp(in.rubber_data.z, 0.30, 1.25);
    let arc_u = in.rubber_data.w;

    let base_rough = rubber.surface_params.x;
    let stretched_rough = rubber.surface_params.y;
    let break_strain = max(rubber.surface_params.z, 0.8);
    let side_rough_boost = rubber.surface_params.w;

    let grain_freq = rubber.texture_params.x;
    let bump_strength = rubber.texture_params.y;
    let chalk_sheen = rubber.texture_params.z;
    let age_factor = clamp(rubber.texture_params.w, 0.0, 1.0);

    // 1. Procedural latex micro-texture in material coordinates with analytical filter AA
    //    (prevents sub-pixel speckle on narrow 1.6 mm bands while preserving crisp macro grain!)
    let uv_mat = vec2<f32>(arc_u, in.uv.y * 2.6);
    let uv_fw = max(length(fwidth(uv_mat)), 0.0005);
    let aa_fine = clamp(0.32 / (uv_fw * grain_freq), 0.0, 1.0);
    let aa_mid = clamp(0.45 / (uv_fw * grain_freq * 0.37), 0.0, 1.0);

    // Low-frequency organic vulcanization mottling
    let mottle = (fbm2(uv_mat * 0.55) - 0.5) * 0.65;
    // Fine chalk/talc powder grain on flat faces (anti-aliased cleanly to 0.5 at distance)
    let powder_fine = mix(0.5, value_noise(uv_mat * grain_freq), aa_fine);
    let powder_mid = mix(0.5, value_noise(uv_mat * (grain_freq * 0.37) + vec2<f32>(5.2, 1.9)), aa_mid);
    let powder_height = 0.60 * powder_fine + 0.40 * powder_mid;

    // Anisotropic die-cut striations on the sliced side walls (+/- d1)
    let cut_striation = mix(
        0.5,
        value_noise(vec2<f32>(arc_u * grain_freq * 0.22, in.uv.y * grain_freq * 1.4)),
        aa_mid,
    );
    let cut_coarse = mix(
        0.5,
        value_noise(vec2<f32>(arc_u * grain_freq * 0.55, in.uv.y * grain_freq * 0.8)),
        aa_fine,
    );
    let side_height = 0.55 * cut_striation + 0.45 * cut_coarse;

    let micro_h = mix(powder_height, side_height, side_mask);

    // 2. Strain-induced crystallization (stress whitening)
    // Begins noticeably above ~30% strain, smoothly turning creamy pale lemon as tension builds
    let norm_strain = clamp(strain / break_strain, 0.0, 1.2);
    let whiten_curve = smoothstep(0.30, 2.80, strain) * 0.68 + smoothstep(0.45, 1.0, norm_strain) * 0.32;
    let whiten = clamp(whiten_curve * rubber.whitened_color.w, 0.0, 0.94);

    // Base natural ochre-mustard latex, subtly darkened & browned when aged/oxidized
    let aged_tint = vec3<f32>(0.42, 0.24, 0.055);
    var latex_albedo = mix(rubber.base_color.rgb, aged_tint, age_factor * 0.75);
    // Subtle organic rubber mottling + powder dust brightening + slightly darker cut side edges
    latex_albedo *= (1.0 + mottle * 0.07);
    latex_albedo = mix(latex_albedo, latex_albedo * 0.87, side_mask * (1.0 - 0.45 * whiten));
    latex_albedo += vec3<f32>(0.020, 0.018, 0.014) * (powder_height - 0.5) * (1.0 - 0.65 * whiten);

    // Apply stress whitening -> creamy pale lemon-ivory
    let final_albedo = mix(latex_albedo, rubber.whitened_color.rgb, whiten);
    pbr_input.material.base_color = vec4<f32>(final_albedo, 1.0);

    // 3. Roughness: powdery matte at rest -> taut smooth satin under tension; rougher on cut sides
    let strain_smooth = smoothstep(0.20, 2.4, strain);
    var rough = mix(base_rough, stretched_rough, strain_smooth);
    rough += side_rough_boost * side_mask;
    rough += (micro_h - 0.5) * 0.09;
    rough += age_factor * 0.06;
    pbr_input.material.perceptual_roughness = clamp(rough, 0.26, 0.96);
    pbr_input.material.metallic = 0.0;
    pbr_input.material.reflectance = vec3<f32>(mix(0.42, 0.58, strain_smooth));

    // 4. Anti-aliased screen-space derivative micro-bump (smooth at medium distance, tactile up close)
    let dpdx_pos = dpdx(in.world_position.xyz);
    let dpdy_pos = dpdy(in.world_position.xyz);
    let dhdx = dpdx(micro_h);
    let dhdy = dpdy(micro_h);
    let n_base = normalize(pbr_input.N);
    let r1 = cross(dpdy_pos, n_base);
    let r2 = cross(n_base, dpdx_pos);
    let det = dot(dpdx_pos, r1);
    let bump_aa = aa_fine * aa_mid;
    if abs(det) > 1e-8 && bump_aa > 0.02 {
        let surf_grad = (r1 * dhdx + r2 * dhdy) * (sign(det) / max(abs(det), 1e-5));
        let grad_len = length(surf_grad);
        let safe_grad = select(surf_grad, surf_grad * (1.5 / grad_len), grad_len > 1.5);
        let bump_amp = bump_strength * bump_aa * (1.0 + 0.85 * side_mask) * (1.0 - 0.45 * strain_smooth);
        pbr_input.N = normalize(n_base - safe_grad * clamp(bump_amp, 0.0, 0.18));
    }

    // 5. Evaluate full Bevy PBR direct + shadow + ambient lighting
    var out: FragmentOutput;
    if (pbr_input.material.flags & STANDARD_MATERIAL_FLAGS_UNLIT_BIT) == 0u {
        out.color = apply_pbr_lighting(pbr_input);
    } else {
        out.color = pbr_input.material.base_color;
    }

    // 6. Thin-shell Subsurface Scattering (SSS) & backlit golden-amber translucency
    // As the band stretches, Poisson contraction reduces thickness_ratio -> transmission rises!
    let V = normalize(pbr_input.V);
    let N = normalize(pbr_input.N);
    let n_dot_v = clamp(dot(N, V), 0.0, 1.0);

    // Optical transmission factor grows strongly as thickness_ratio drops from 1.0 -> 0.45
    let thinness = clamp((1.15 / thickness_ratio) - 0.72, 0.28, 2.25);
    // Aged oxidized rubber is more opaque; fresh latex glows warmly when stretched thin
    let sss_strength = rubber.sss_color_and_strength.w * thinness * (1.0 - 0.55 * age_factor);
    let sss_tint = mix(rubber.sss_color_and_strength.rgb, vec3<f32>(1.0, 0.90, 0.48), whiten * 0.55);

    var sss_accum = vec3<f32>(0.0);
    let wall_trans = mix(1.0, 0.55, side_mask);
    let n_dir = min(lights.n_directional_lights, u32(constants::MAX_DIRECTIONAL_LIGHTS));
    for (var i: u32 = 0u; i < n_dir; i = i + 1u) {
        let light = lights.directional_lights[i];
        let L = normalize(light.direction_to_light);
        let light_col = light.color.rgb;

        // Forward-scattered backlit glow when light comes from behind the thin latex ribbon
        let back_dir = normalize(-L + N * 0.42);
        let back_scatter = pow(clamp(dot(V, back_dir), 0.0, 1.0), 3.0);

        // Soft wrap diffuse across shadow terminator (thin translucent edge warmth)
        let n_dot_l = dot(N, L);
        let wrap = clamp((n_dot_l + 0.48) / 1.48, 0.0, 1.0);
        let wrap_extra = max(wrap - max(n_dot_l, 0.0), 0.0);

        // Slight rim enhancement on thin edges facing across the light
        let rim = pow(1.0 - n_dot_v, 2.2) * (0.35 + 0.65 * clamp(-n_dot_l + 0.5, 0.0, 1.0));

        let scatter = (back_scatter * 0.95 + wrap_extra * 0.36 + rim * 0.22) * wall_trans;
        sss_accum += light_col * sss_tint * scatter;
    }

    // Dedicated warm studio rear backlight contribution (works identically on WebGL2 where
    // MAX_DIRECTIONAL_LIGHTS == 1 and rear lighting is provided by a PointLight).
    let L_back = normalize(rubber.backlight_dir_and_weight.xyz);
    let back_vec = normalize(-L_back + N * 0.38);
    let rear_trans = pow(clamp(dot(V, back_vec), 0.0, 1.0), 2.6);
    let rear_wrap = clamp((dot(N, L_back) + 0.52) / 1.52, 0.0, 1.0);
    let rear_rim = pow(1.0 - n_dot_v, 2.0);
    let rear_scatter = (rear_trans * 1.05 + rear_wrap * 0.24 + rear_rim * 0.28)
        * wall_trans
        * rubber.backlight_dir_and_weight.w;
    let rear_radiance = sss_tint * vec3<f32>(1.0, 0.91, 0.76) * (rear_scatter * 0.28 * sss_strength);

    // Convert directional illuminance -> exposed scene radiance matching Bevy's apply_pbr_lighting()
    let sss_radiance = sss_accum * (view.exposure * 0.31830989 * sss_strength) + rear_radiance;
    out.color = vec4<f32>(out.color.rgb + sss_radiance, out.color.a);

    // 7. Powdery anti-tack chalk sheen at grazing angles (characteristic dry matte latex look)
    let fresnel_chalk = pow(1.0 - n_dot_v, 3.6);
    let chalk_color = mix(vec3<f32>(0.92, 0.84, 0.62), vec3<f32>(0.98, 0.96, 0.86), whiten);
    let chalk_amp = chalk_sheen * (1.0 - 0.50 * strain_smooth) * (0.75 + 0.5 * powder_fine);
    out.color = vec4<f32>(
        out.color.rgb + chalk_color * (fresnel_chalk * chalk_amp * 0.14),
        out.color.a
    );

    // 8. In-shader post-processing (fog, tonemapping, debanding)
    out.color = main_pass_post_lighting_processing(pbr_input, out.color);
    return out;
}
