// Photorealistic Procedural Tri-Planar Geological + Micro-Normal Terrain Shader:
// - Naturalistic alpine meadow variation (olive-emerald clover, sunlit dry ochre, damp moss)
// - True tangent-projected finite-difference normal maps for grass blades, gravel ruts, & fractured granite
// - Multi-scale hydraulic scree transitions, weathered crag strata, & snow-filled alpine couloirs
// - Drifting cloud shadows + Rayleigh/Mie golden-hour aerial perspective haze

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

/// Sharp ridged granite fracture height for lifelike alpine cliff normal relief.
fn rock_height(wp: vec3<f32>) -> f32 {
    let p_xz = wp.xz * 0.13 + vec2<f32>(wp.y * 0.08, -wp.y * 0.07);
    let p_f = wp.xz * 0.42 + vec2<f32>(wp.y * 0.24, wp.y * 0.19);
    let macro_r = 1.0 - abs(fbm2(p_xz) * 2.0 - 1.0);
    let fine_r = 1.0 - abs(vnoise2(p_f) * 2.0 - 1.0);
    let ledge = 0.5 + 0.5 * sin(wp.y * 0.52 + macro_r * 3.2);
    return macro_r * 0.58 + fine_r * 0.28 + ledge * 0.14;
}

@fragment
fn fragment(in: VertexOutput, @builtin(front_facing) is_front: bool) -> FragmentOutput {
    var pbr_input = pbr_input_from_standard_material(in, is_front);

    let wp = in.world_position.xyz;
    let to_cam = view.world_position - wp;
    let dist = length(to_cam);
    let view_dir = to_cam / max(dist, 1e-4);
    let close_fade = 1.0 - smoothstep(detail_params.z * 0.22, detail_params.z * 1.35, dist);
    let micro_fade = 1.0 - smoothstep(85.0, 360.0, dist);

    // 1. Multi-scale biome texture + lifelike world-space soil/grass/pebble micro-detail
    let uv = in.uv * detail_params.x;
    let uv2 = vec2<f32>(uv.y, -uv.x) * 0.43 + 0.31;
    let uv3 = uv * 3.1 + vec2<f32>(0.17, 0.63);
    let a = textureSample(detail_texture, detail_sampler, uv).r;
    let b = textureSample(detail_texture, detail_sampler, uv2).r;
    let c3 = textureSample(detail_texture, detail_sampler, uv3).r;
    let tex_detail = a * 0.46 + b * 0.26 + c3 * 0.28;

    let n_macro = fbm2(wp.xz * 0.036);
    let n_patch = fbm2(wp.xz * 0.088 + vec2<f32>(-11.4, 6.7));
    let n_mid = fbm2(wp.xz * 0.21 + vec2<f32>(4.2, -9.1));
    let n_grain = vnoise2(wp.xz * 1.65) * 0.62 + vnoise2(wp.xz * 4.20) * 0.38;

    let ground_k = max(
        1.0
            + (tex_detail - 0.5) * 1.65 * detail_params.y * close_fade
            + (n_mid - 0.5) * 0.28
            + (n_grain - 0.5) * 0.24 * micro_fade,
        0.18,
    );
    var albedo = pbr_input.material.base_color.rgb * ground_k;
    var rough = pbr_input.material.perceptual_roughness;
    var emissive = pbr_input.material.emissive.rgb;

    // 1b. Naturalistic alpine meadow color grading: break uniform saturated green into
    //     lifelike olive-emerald clover, warm sun-cured ochre grass, and damp humus soil.
    let green_dom = clamp((albedo.g - max(albedo.r, albedo.b)) * 4.5, 0.0, 1.0);
    if green_dom > 0.02 {
        let luma = dot(albedo, vec3<f32>(0.299, 0.587, 0.114));
        // Soften neon grass saturation slightly into rich documentary olive-emerald
        let nat_green = mix(albedo, vec3<f32>(luma * 0.88, luma * 1.04, luma * 0.66), 0.30 * green_dom);
        // Sun-dried golden-sage patches on higher/drier swells + deep damp moss in hollows
        let dry_mask = smoothstep(0.46, 0.78, n_patch * 0.65 + n_macro * 0.35);
        let moss_mask = smoothstep(0.56, 0.82, 1.0 - n_patch);
        let dry_col = nat_green * vec3<f32>(1.28, 1.04, 0.74);
        let moss_col = nat_green * vec3<f32>(0.76, 0.88, 0.72);
        albedo = mix(nat_green, dry_col, dry_mask * 0.52 * green_dom);
        albedo = mix(albedo, moss_col, moss_mask * 0.36 * green_dom);
        // Subtle grass blade specularity vs dry matte dirt roughness variation
        rough = mix(rough, 0.82 + 0.12 * dry_mask - 0.08 * moss_mask, green_dom);
    } else {
        // Gravel & dirt roads: subtle pebble speckles and moisture roughness contrast
        let pebble = smoothstep(0.68, 0.92, n_grain) * micro_fade;
        albedo = mix(albedo, albedo * vec3<f32>(1.22, 1.18, 1.12), pebble * 0.35);
        rough = clamp(rough + (n_mid - 0.5) * 0.18 - pebble * 0.12, 0.55, 0.96);
    }

    // 2. Lifelike Geological Mountain Shading (Fractured Granite Crags + Talus Scree + Couloir Snow)
    let geom_n = normalize(in.world_normal);
    let slope = 1.0 - clamp(geom_n.y, 0.0, 1.0);
    let alt = wp.y;

    let rock_h = rock_height(wp);
    let rock_f = fbm2(vec2<f32>(wp.x * 0.09 + wp.y * 0.06, wp.z * 0.09 - wp.y * 0.05));
    let rock_fine = vnoise2(vec2<f32>(wp.x * 0.44 + wp.y * 0.24, wp.z * 0.44 + wp.y * 0.19));
    // Deep crevice darkening inside sharp fracture lines
    let crevice_ao = smoothstep(0.18, 0.68, rock_h);
    let rock_shade = (0.58 + 0.36 * crevice_ao + 0.14 * rock_fine);

    // Blend cool slate-granite in crevices with warm sunlit mineral-granite on upper faces
    let rock_cool = rock_color.rgb * vec3<f32>(0.76, 0.84, 0.96) * rock_shade;
    let rock_warm = rock_color.rgb * vec3<f32>(1.22, 1.10, 0.94) * rock_shade;
    let rock_col = mix(rock_cool, rock_warm, smoothstep(0.30, 0.72, n_macro * 0.55 + rock_h * 0.45));

    // Organic grassy-scree & heather talus apron around mountain feet (alt 2.5..14)
    let foothill = smoothstep(0.05, 0.19, slope + smoothstep(3.5, 12.5, alt) * 0.14)
        * (1.0 - smoothstep(0.19, 0.35, slope));
    let scree_col = mix(albedo * 0.80, rock_col * 0.92, 0.46 + 0.26 * rock_fine);
    albedo = mix(albedo, scree_col, foothill * 0.88);

    // Exposed fractured granite crags on steep mountain flanks & rocky ridges
    let cliff_mask = smoothstep(0.13, 0.31, slope + smoothstep(9.0, 20.0, alt) * 0.17 + (rock_f - 0.5) * 0.13);
    albedo = mix(albedo, rock_col, cliff_mask);
    rough = mix(rough, 0.86 - 0.14 * rock_fine, cliff_mask);

    // Volcanic magma veins inside deep mountain fissures on Lava worlds
    if rock_color.w > 0.5 && cliff_mask > 0.12 {
        let crack = 1.0 - smoothstep(0.0, 0.18, abs(rock_f - 0.5));
        let vein = crack * smoothstep(0.45, 0.78, n_mid) * cliff_mask;
        emissive += vec3<f32>(3.0, 0.82, 0.14) * vein * rock_color.w;
    }

    // Crisp alpine snow dusting on high ridges, shelves, & shadowed snow couloirs
    let snow_line = snow_color.w;
    if snow_line > 0.0 && alt > snow_line - 7.0 {
        let snow_alt = smoothstep(snow_line - 4.0, snow_line + 9.5, alt + (n_macro - 0.5) * 8.5 + (rock_h - 0.5) * 6.5);
        // Sheer vertical granite ribs pierce through snow; gullies & crests accumulate drift snow
        let snow_slope = 1.0 - smoothstep(0.24, 0.54, slope - smoothstep(snow_line + 7.0, snow_line + 18.0, alt) * 0.20);
        let snow_mask = clamp(snow_alt * snow_slope, 0.0, 0.94);
        // Subtle blue-white snow shadow contrast + fine sunlit sparkle grain
        let snow_col = snow_color.rgb * (0.93 + 0.12 * n_grain);
        albedo = mix(albedo, snow_col, snow_mask);
        rough = mix(rough, 0.46, snow_mask);
    }

    // 3. Drifting Atmospheric Cloud Shadows across sunlit battlefield
    var cloud_shadow = 1.0;
    if detail_params.w > 0.0 {
        let t = detail_params.w;
        let w1 = sin(wp.x * 0.008 + t * 0.065) * cos(wp.z * 0.010 - t * 0.042);
        let w2 = sin((wp.x * 0.72 + wp.z * 0.55) * 0.013 - t * 0.05) * cos((wp.z - wp.x * 0.5) * 0.012 + t * 0.036);
        let cl = smoothstep(0.20, 0.78, (w1 * 0.58 + w2 * 0.42) * 0.5 + 0.5);
        cloud_shadow = mix(1.0, 0.82, cl);
    }

    pbr_input.material.base_color = vec4<f32>(albedo * cloud_shadow, pbr_input.material.base_color.a);
    pbr_input.material.perceptual_roughness = rough;
    pbr_input.material.emissive = vec4<f32>(emissive, 1.0);

    // 4. True Tangent-Projected Finite-Difference Normal Mapping (grass blades, gravel ruts, & fractured cliffs!)
    let eps = 0.006;
    let ax = textureSample(detail_texture, detail_sampler, uv + vec2<f32>(eps, 0.0)).r;
    let ay = textureSample(detail_texture, detail_sampler, uv + vec2<f32>(0.0, eps)).r;
    let cx = textureSample(detail_texture, detail_sampler, uv3 + vec2<f32>(eps * 2.0, 0.0)).r;
    let cy = textureSample(detail_texture, detail_sampler, uv3 + vec2<f32>(0.0, eps * 2.0)).r;

    var n_grad = vec3<f32>(0.0);
    if close_fade > 0.01 && detail_params.y > 0.0 {
        let dx = (a - ax) * 0.62 + (c3 - cx) * 0.48;
        let dy = (a - ay) * 0.62 + (c3 - cy) * 0.48;
        n_grad += vec3<f32>(dx, 0.0, -dy) * (1.45 * close_fade * (1.0 - cliff_mask * 0.65));
    }
    if micro_fade > 0.01 {
        let gx = vnoise2((wp.xz + vec2<f32>(0.38, 0.0)) * 1.65) - vnoise2((wp.xz - vec2<f32>(0.38, 0.0)) * 1.65);
        let gz = vnoise2((wp.xz + vec2<f32>(0.0, 0.38)) * 1.65) - vnoise2((wp.xz - vec2<f32>(0.0, 0.38)) * 1.65);
        n_grad += vec3<f32>(gx, 0.0, gz) * (0.58 * micro_fade);
    }
    if cliff_mask > 0.02 {
        // True 3D tri-planar gradient of fractured granite rock relief (crisp sunlit crag facets!)
        let re = 0.65;
        let rh_x = rock_height(wp + vec3<f32>(re, 0.0, 0.0)) - rock_height(wp - vec3<f32>(re, 0.0, 0.0));
        let rh_y = rock_height(wp + vec3<f32>(0.0, re, 0.0)) - rock_height(wp - vec3<f32>(0.0, re, 0.0));
        let rh_z = rock_height(wp + vec3<f32>(0.0, 0.0, re)) - rock_height(wp - vec3<f32>(0.0, 0.0, re));
        n_grad += vec3<f32>(-rh_x, -rh_y, -rh_z) * (0.72 * cliff_mask);
    }
    // Project gradient onto surface tangent plane so perturbed normals NEVER flip inward!
    let n_tangent = n_grad - geom_n * dot(n_grad, geom_n);
    pbr_input.N = normalize(pbr_input.N + clamp(n_tangent, vec3<f32>(-0.55), vec3<f32>(0.55)));

    var out: FragmentOutput;
    out.color = apply_pbr_lighting(pbr_input);

    // 5. Rayleigh + Mie Golden-Hour Aerial Perspective Haze (melts distant valleys & map edge cleanly into sky!)
    let sun_dir = normalize(vec3<f32>(0.56, 0.56, 0.61));
    let mie = pow(max(dot(-view_dir, sun_dir), 0.0), 5.0);
    let edge_dist = max(abs(wp.x) - 520.0, abs(wp.z) - 440.0);
    let edge_haze = smoothstep(0.0, 145.0, edge_dist);
    let dist_haze = smoothstep(420.0, 1850.0, dist) * 0.42;
    let haze_t = clamp(max(dist_haze, edge_haze * 0.88), 0.0, 0.90);
    let haze_col = mix(vec3<f32>(0.42, 0.58, 0.78), vec3<f32>(0.96, 0.80, 0.56), mie * 0.62 + 0.16);
    out.color = vec4<f32>(mix(out.color.rgb, haze_col, haze_t), out.color.a);

    out.color = main_pass_post_lighting_processing(pbr_input, out.color);
    return out;
}
