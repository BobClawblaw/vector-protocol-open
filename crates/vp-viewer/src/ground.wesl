// AAA Procedural Tri-Planar Geological + Micro-Detail Terrain Shader:
// - Crisp world-space multi-octave grass/soil/pebble detail even at extreme close-up
// - Slope-driven natural granite/slate cliff faces with subtle geological bedding & crevice patina
// - Altitude + slope-driven sunlit alpine snow dusting strictly on high ridge crests
// - Natural alpine scree/heather transition and drifting atmospheric cloud shadows

import bevy_pbr::render::{
    pbr_fragment::pbr_input_from_standard_material,
    pbr_functions::{apply_pbr_lighting, main_pass_post_lighting_processing},
    forward_io::{VertexOutput, FragmentOutput},
    mesh_view_bindings::view,
};

// x: tile repeats, y: detail strength, z: fade distance, w: cloud shadow time
@group(constants::MATERIAL_BIND_GROUP) @binding(100) var<uniform> detail_params: vec4<f32>;
@group(constants::MATERIAL_BIND_GROUP) @binding(101) var detail_texture: texture_2d<f32>;
@group(constants::MATERIAL_BIND_GROUP) @binding(102) var detail_sampler: sampler;
// rgb: linear cliff rock albedo, w: volcanic magma vein intensity
@group(constants::MATERIAL_BIND_GROUP) @binding(103) var<uniform> rock_color: vec4<f32>;
// rgb: linear alpine snow / highland caprock albedo, w: snow-line elevation Y
@group(constants::MATERIAL_BIND_GROUP) @binding(104) var<uniform> snow_color: vec4<f32>;

fn hash21(p: vec2<f32>) -> f32 {
    var p3 = fract(vec3<f32>(p.x, p.y, p.x) * 0.1031);
    p3 += dot(p3, p3.yzx + 33.33);
    return fract((p3.x + p3.y) * p3.z);
}

fn vnoise2(p: vec2<f32>) -> f32 {
    let i = floor(p);
    let f = fract(p);
    let u = f * f * (3.0 - 2.0 * f);
    let a = hash21(i);
    let b = hash21(i + vec2<f32>(1.0, 0.0));
    let c = hash21(i + vec2<f32>(0.0, 1.0));
    let d = hash21(i + vec2<f32>(1.0, 1.0));
    return mix(mix(a, b, u.x), mix(c, d, u.x), u.y);
}

fn fbm2(p: vec2<f32>) -> f32 {
    var v = 0.0;
    var a = 0.5;
    var q = p;
    for (var i = 0; i < 4; i++) {
        v += a * vnoise2(q);
        q = vec2<f32>(q.x * 1.68 - q.y * 1.12, q.x * 1.12 + q.y * 1.68) + vec2<f32>(13.7, 7.3);
        a *= 0.5;
    }
    return v;
}

@fragment
fn fragment(in: VertexOutput, @builtin(front_facing) is_front: bool) -> FragmentOutput {
    var pbr_input = pbr_input_from_standard_material(in, is_front);

    let wp = in.world_position.xyz;
    let dist = length(view.world_position - wp);
    let close_fade = 1.0 - smoothstep(detail_params.z * 0.22, detail_params.z * 1.35, dist);
    let micro_fade = 1.0 - smoothstep(75.0, 310.0, dist);

    // 1. Multi-scale biome texture + razor-sharp world-space micro-detail
    let uv = in.uv * detail_params.x;
    let uv2 = vec2<f32>(uv.y, -uv.x) * 0.43 + 0.31;
    let uv3 = uv * 3.1 + vec2<f32>(0.17, 0.63);
    let a = textureSample(detail_texture, detail_sampler, uv).r;
    let b = textureSample(detail_texture, detail_sampler, uv2).r;
    let c3 = textureSample(detail_texture, detail_sampler, uv3).r;
    let tex_detail = a * 0.46 + b * 0.26 + c3 * 0.28;

    let n_macro = fbm2(wp.xz * 0.042);
    let n_mid = fbm2(wp.xz * 0.19 + vec2<f32>(4.2, -9.1));
    let n_grain = vnoise2(wp.xz * 1.45) * 0.65 + vnoise2(wp.xz * 3.80) * 0.35;

    let ground_k = max(
        1.0
            + (tex_detail - 0.5) * 1.65 * detail_params.y * close_fade
            + (n_mid - 0.5) * 0.26
            + (n_grain - 0.5) * 0.22 * micro_fade,
        0.18,
    );
    var albedo = pbr_input.material.base_color.rgb * ground_k;
    var rough = pbr_input.material.perceptual_roughness;
    var emissive = pbr_input.material.emissive.rgb;

    // 2. Natural Geological Mountain Shading (Granite Crags + Alpine Moss + Subtle Ridge Snow)
    let geom_n = normalize(in.world_normal);
    let slope = 1.0 - clamp(geom_n.y, 0.0, 1.0);
    let alt = wp.y;

    // Subtle organic weathered granite variation (no harsh high-contrast zebra stripes!)
    let rock_f = fbm2(vec2<f32>(wp.x * 0.09 + wp.y * 0.06, wp.z * 0.09 - wp.y * 0.05));
    let rock_fine = vnoise2(vec2<f32>(wp.x * 0.42 + wp.y * 0.22, wp.z * 0.42 + wp.y * 0.18));
    let strata_soft = 0.5 + 0.5 * sin(alt * 0.42 + n_macro * 4.8 + rock_f * 2.2);
    let rock_shade = 0.68 + 0.26 * rock_f + 0.14 * rock_fine + 0.12 * strata_soft;

    // Blend cool slate-granite in crevices with warm sunlit mineral-granite on upper faces
    let rock_cool = rock_color.rgb * vec3<f32>(0.82, 0.88, 0.98) * rock_shade;
    let rock_warm = rock_color.rgb * vec3<f32>(1.18, 1.08, 0.94) * rock_shade;
    let rock_col = mix(rock_cool, rock_warm, smoothstep(0.32, 0.72, n_macro * 0.6 + rock_f * 0.4));

    // Organic grassy-scree / heather foothill transition around mountain bases (alt 3..14)
    let foothill = smoothstep(0.06, 0.20, slope + smoothstep(4.0, 13.0, alt) * 0.14)
        * (1.0 - smoothstep(0.20, 0.36, slope));
    let scree_col = mix(albedo * 0.84, rock_col * 0.94, 0.48 + 0.22 * rock_fine);
    albedo = mix(albedo, scree_col, foothill * 0.85);

    // Exposed granite crags on steep mountain flanks & rocky ridges
    let cliff_mask = smoothstep(0.14, 0.34, slope + smoothstep(10.0, 22.0, alt) * 0.16 + (rock_f - 0.5) * 0.12);
    albedo = mix(albedo, rock_col, cliff_mask);
    rough = mix(rough, 0.88 - 0.10 * rock_fine, cliff_mask);

    // Volcanic magma veins inside deep mountain fissures on Lava worlds
    if rock_color.w > 0.5 && cliff_mask > 0.12 {
        let crack = 1.0 - smoothstep(0.0, 0.18, abs(rock_f - 0.5));
        let vein = crack * smoothstep(0.45, 0.78, n_mid) * cliff_mask;
        emissive += vec3<f32>(3.0, 0.82, 0.14) * vein * rock_color.w;
    }

    // Crisp alpine snow dusting strictly on high ridges & gentler summit ledges
    let snow_line = snow_color.w;
    if snow_line > 0.0 && alt > snow_line - 6.0 {
        let snow_alt = smoothstep(snow_line - 3.5, snow_line + 10.0, alt + (n_macro - 0.5) * 9.0 + (rock_f - 0.5) * 5.0);
        // Sheer vertical crags stay exposed dark granite; summits & shelves catch snow!
        let snow_slope = 1.0 - smoothstep(0.22, 0.52, slope - smoothstep(snow_line + 8.0, snow_line + 20.0, alt) * 0.18);
        let snow_mask = clamp(snow_alt * snow_slope, 0.0, 0.92);
        let snow_col = snow_color.rgb * (0.94 + 0.10 * n_grain);
        albedo = mix(albedo, snow_col, snow_mask);
        rough = mix(rough, 0.52, snow_mask);
    }

    // 3. Drifting Atmospheric Cloud Shadows across sunlit battlefield
    var cloud_shadow = 1.0;
    if detail_params.w > 0.0 {
        let t = detail_params.w;
        let w1 = sin(wp.x * 0.008 + t * 0.065) * cos(wp.z * 0.010 - t * 0.042);
        let w2 = sin((wp.x * 0.72 + wp.z * 0.55) * 0.013 - t * 0.05) * cos((wp.z - wp.x * 0.5) * 0.012 + t * 0.036);
        let cl = smoothstep(0.18, 0.78, (w1 * 0.58 + w2 * 0.42) * 0.5 + 0.5);
        cloud_shadow = mix(1.0, 0.84, cl);
    }

    pbr_input.material.base_color = vec4<f32>(albedo * cloud_shadow, pbr_input.material.base_color.a);
    pbr_input.material.perceptual_roughness = rough;
    pbr_input.material.emissive = vec4<f32>(emissive, 1.0);

    // 4. Clean physically-valid normal perturbation (never flips cliff normals into black bands!)
    let eps = 0.006;
    let ax = textureSample(detail_texture, detail_sampler, uv + vec2<f32>(eps, 0.0)).r;
    let ay = textureSample(detail_texture, detail_sampler, uv + vec2<f32>(0.0, eps)).r;
    let cx = textureSample(detail_texture, detail_sampler, uv3 + vec2<f32>(eps * 2.0, 0.0)).r;
    let cy = textureSample(detail_texture, detail_sampler, uv3 + vec2<f32>(0.0, eps * 2.0)).r;

    var n_perturb = vec3<f32>(0.0);
    if close_fade > 0.01 && detail_params.y > 0.0 {
        let dx = (a - ax) * 0.55 + (c3 - cx) * 0.42;
        let dy = (a - ay) * 0.55 + (c3 - cy) * 0.42;
        n_perturb += vec3<f32>(dx, 0.0, -dy) * (1.20 * close_fade * (1.0 - cliff_mask * 0.65));
    }
    if micro_fade > 0.01 {
        let gx = vnoise2((wp.xz + vec2<f32>(0.45, 0.0)) * 1.45) - vnoise2((wp.xz - vec2<f32>(0.45, 0.0)) * 1.45);
        let gz = vnoise2((wp.xz + vec2<f32>(0.0, 0.45)) * 1.45) - vnoise2((wp.xz - vec2<f32>(0.0, 0.45)) * 1.45);
        n_perturb += vec3<f32>(gx, 0.0, gz) * (0.36 * micro_fade);
    }
    if cliff_mask > 0.02 {
        // Subtle tactile granite surface crags without inverting shadow-side normals
        let rx = (rock_f - 0.5) * 0.16;
        let rz = (rock_fine - 0.5) * 0.16;
        let ry = (strata_soft - 0.5) * 0.09;
        n_perturb += vec3<f32>(rx, ry, rz) * cliff_mask;
    }
    pbr_input.N = normalize(pbr_input.N + n_perturb);

    var out: FragmentOutput;
    out.color = apply_pbr_lighting(pbr_input);
    out.color = main_pass_post_lighting_processing(pbr_input, out.color);
    return out;
}
