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

    // Tri-scale fine detail tile (macro meadow variation + crisp grass/pebble grain)
    // plus strong dual-octave micro-normal perturbation so sunlit terrain feels tactile!
    let uv = in.uv * detail_params.x;
    let uv2 = vec2(uv.y, -uv.x) * 0.41 + 0.3;
    let uv3 = uv * 2.65 + vec2(0.17, 0.63);
    let a = textureSample(detail_texture, detail_sampler, uv).r;
    let b = textureSample(detail_texture, detail_sampler, uv2).r;
    let c3 = textureSample(detail_texture, detail_sampler, uv3).r;
    let detail = a * 0.48 + b * 0.27 + c3 * 0.25;

    let eps = 0.006;
    let ax = textureSample(detail_texture, detail_sampler, uv + vec2(eps, 0.0)).r;
    let ay = textureSample(detail_texture, detail_sampler, uv + vec2(0.0, eps)).r;
    let cx = textureSample(detail_texture, detail_sampler, uv3 + vec2(eps * 2.0, 0.0)).r;
    let cy = textureSample(detail_texture, detail_sampler, uv3 + vec2(0.0, eps * 2.0)).r;

    let dist = length(view.world_position - in.world_position.xyz);
    let fade = 1.0 - smoothstep(detail_params.z * 0.25, detail_params.z * 1.15, dist);
    let k = max(1.0 + (detail - 0.5) * 2.4 * detail_params.y * fade, 0.0);

    // Rich drifting cloud shadows across sunlit terrain on atmospheric planets
    var cloud_shadow = 1.0;
    if detail_params.w > 0.0 {
        let wp = in.world_position.xyz;
        let t = detail_params.w;
        let w1 = sin(wp.x * 0.009 + t * 0.07) * cos(wp.z * 0.011 - t * 0.045);
        let w2 = sin((wp.y + wp.x * 0.7) * 0.015 - t * 0.055) * cos((wp.z - wp.y * 0.6) * 0.014 + t * 0.038);
        let cl = smoothstep(0.16, 0.76, (w1 * 0.58 + w2 * 0.42) * 0.5 + 0.5);
        cloud_shadow = mix(1.0, 0.80, cl);
    }

    pbr_input.material.base_color = vec4(pbr_input.material.base_color.rgb * k * cloud_shadow, pbr_input.material.base_color.a);

    // Dual-octave micro-normal perturbation along ground plane for crisp sunlit texture
    if fade > 0.01 && detail_params.y > 0.0 {
        let east = vec3<f32>(1.0, 0.0, 0.0);
        let north = vec3<f32>(0.0, 0.0, -1.0);
        let dx = (a - ax) * 0.65 + (c3 - cx) * 0.45;
        let dy = (a - ay) * 0.65 + (c3 - cy) * 0.45;
        let bump = 1.45 * fade;
        pbr_input.N = normalize(pbr_input.N + (east * dx + north * dy) * bump);
    }

    var out: FragmentOutput;
    out.color = apply_pbr_lighting(pbr_input);
    out.color = main_pass_post_lighting_processing(pbr_input, out.color);
    return out;
}
