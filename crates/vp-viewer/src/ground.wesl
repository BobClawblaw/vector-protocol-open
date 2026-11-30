// The planet's ground: the baked biome maps, plus the planet's main biome
// tile at its true repeat as fine brightness & micro-normal detail near the
// camera so close-up views stay crisp and tactile instead of blurring.

import bevy_pbr::render::{
    pbr_fragment::pbr_input_from_standard_material,
    pbr_functions::{apply_pbr_lighting, main_pass_post_lighting_processing},
    forward_io::{VertexOutput, FragmentOutput},
    mesh_view_bindings::view,
};

// x: tile repeats across a cube face, y: strength, z: fade-out distance
@group(constants::MATERIAL_BIND_GROUP) @binding(100) var<uniform> detail_params: vec4<f32>;
@group(constants::MATERIAL_BIND_GROUP) @binding(101) var detail_texture: texture_2d<f32>;
@group(constants::MATERIAL_BIND_GROUP) @binding(102) var detail_sampler: sampler;

@fragment
fn fragment(in: VertexOutput, @builtin(front_facing) is_front: bool) -> FragmentOutput {
    var pbr_input = pbr_input_from_standard_material(in, is_front);

    // Fine detail tile at two rotated scales to hide repetition, plus a subtle
    // derivative bump so terrain catches crisp grazing sunlight up close.
    let uv = in.uv * detail_params.x;
    let uv2 = vec2(uv.y, -uv.x) * 0.41 + 0.3;
    let a = textureSample(detail_texture, detail_sampler, uv).r;
    let b = textureSample(detail_texture, detail_sampler, uv2).r;
    let detail = a * 0.65 + b * 0.35;

    let eps = 0.008;
    let ax = textureSample(detail_texture, detail_sampler, uv + vec2(eps, 0.0)).r;
    let ay = textureSample(detail_texture, detail_sampler, uv + vec2(0.0, eps)).r;

    let dist = length(view.world_position - in.world_position.xyz);
    let fade = 1.0 - smoothstep(detail_params.z * 0.3, detail_params.z, dist);
    let k = max(1.0 + (detail - 0.5) * 2.0 * detail_params.y * fade, 0.0);

    // Subtle drifting cloud shadows across the surface on atmospheric planets
    // (detail_params.w > 0 carries elapsed seconds; 0 disables on airless moons).
    var cloud_shadow = 1.0;
    if detail_params.w > 0.0 {
        let wp = in.world_position.xyz;
        let t = detail_params.w;
        let w1 = sin(wp.x * 0.011 + t * 0.08) * cos(wp.z * 0.013 - t * 0.05);
        let w2 = sin((wp.y + wp.x * 0.7) * 0.017 - t * 0.06) * cos((wp.z - wp.y * 0.6) * 0.015 + t * 0.04);
        let c = smoothstep(0.18, 0.78, (w1 * 0.6 + w2 * 0.4) * 0.5 + 0.5);
        cloud_shadow = mix(1.0, 0.86, c);
    }

    pbr_input.material.base_color = vec4(pbr_input.material.base_color.rgb * k * cloud_shadow, pbr_input.material.base_color.a);

    // Subtle micro-normal perturbation along flat ground plane (+X east, -Z north)
    if fade > 0.01 && detail_params.y > 0.0 {
        let east = vec3<f32>(1.0, 0.0, 0.0);
        let north = vec3<f32>(0.0, 0.0, -1.0);
        let bump = 0.55 * fade;
        pbr_input.N = normalize(pbr_input.N + (east * (a - ax) + north * (a - ay)) * bump);
    }

    var out: FragmentOutput;
    out.color = apply_pbr_lighting(pbr_input);
    out.color = main_pass_post_lighting_processing(pbr_input, out.color);
    return out;
}
