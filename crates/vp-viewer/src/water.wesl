// AAA Animated Fresnel Water & Volcanic Magma Shader:
// - 4-octave interference wind ripples + capillary golden-hour sun sparkle
// - Realistic Beer-Lambert emerald-turquoise shallows to deep sapphire basins
// - Animated sunlit underwater caustic shimmer in shallow water
// - Dual-band lapping shoreline whitewater foam + crisp Fresnel sky reflection

import bevy_pbr::render::{
    pbr_fragment::pbr_input_from_standard_material,
    pbr_functions::{apply_pbr_lighting, main_pass_post_lighting_processing},
    forward_io::{VertexOutput, FragmentOutput},
    mesh_view_bindings::view,
};

// x: elapsed seconds, y: foam strength (1 for water, -1 for lava, 0 for murk)
@group(constants::MATERIAL_BIND_GROUP) @binding(100) var<uniform> water_params: vec4<f32>;

@fragment
fn fragment(in: VertexOutput, @builtin(front_facing) is_front: bool) -> FragmentOutput {
    var pbr_input = pbr_input_from_standard_material(in, is_front);

    let wp = in.world_position.xyz;
    let t = water_params.x;
    let foam_on = water_params.y;

    let up = vec3<f32>(0.0, 1.0, 0.0);
    let v = normalize(view.world_position - wp);
    let fresnel = pow(1.0 - clamp(dot(up, v), 0.0, 1.0), 3.2);

    if foam_on > 0.5 {
        let a = pbr_input.material.base_color.a;
        let shallow = 1.0 - smoothstep(0.06, 0.84, a);
        let deep = smoothstep(0.35, 0.96, a);

        // 4-octave animated interference wind ripples (macro swell + fine capillary glints)
        let w1 = sin(wp.x * 0.24 + wp.z * 0.19 + t * 1.45);
        let w2 = cos(wp.z * 0.31 - wp.x * 0.22 - t * 1.18);
        let w3 = sin(wp.x * 0.68 - wp.z * 0.54 + t * 2.65);
        let w4 = cos(wp.z * 0.82 + wp.x * 0.64 - t * 2.20);
        let wave = 0.5 + 0.5 * (w1 * w2 * 0.65 + w3 * w4 * 0.35);

        // Dual-band lapping shoreline foam waves where water meets the sandy beach
        let shore_outer = smoothstep(0.01, 0.16, a) * (1.0 - smoothstep(0.18, 0.44, a));
        let shore_inner = smoothstep(0.18, 0.34, a) * (1.0 - smoothstep(0.36, 0.60, a));
        let lap1 = smoothstep(0.28, 0.78, sin(a * 24.0 - t * 2.8 + w1 * 1.6) * 0.5 + 0.5);
        let foam = clamp(shore_outer * (0.45 + 0.55 * lap1) * 0.82 + shore_inner * lap1 * 0.32, 0.0, 0.92);

        // Animated golden-cyan underwater caustics shining through clear shallow water
        let c1 = abs(sin(wp.x * 0.48 + wp.z * 0.36 + t * 1.9) + cos(wp.z * 0.52 - wp.x * 0.34 - t * 1.5));
        let caustic = pow(clamp(1.0 - c1 * 0.52, 0.0, 1.0), 3.0) * shallow * (1.0 - foam);

        // Beer-Lambert color absorption: crystal turquoise shallows -> rich alpine cobalt-sapphire
        let col_shallow = vec3<f32>(0.11, 0.56, 0.64);
        let col_mid = vec3<f32>(0.04, 0.28, 0.45);
        let col_deep = vec3<f32>(0.018, 0.11, 0.24);
        var water_col = mix(col_shallow, col_mid, smoothstep(0.0, 0.55, 1.0 - shallow));
        water_col = mix(water_col, col_deep, deep);
        water_col += vec3<f32>(0.18, 0.46, 0.44) * caustic * 0.65;

        // Grazing Fresnel sky reflection (warm golden-hour horizon + azure zenith)
        let sky_refl = mix(vec3<f32>(0.24, 0.44, 0.68), vec3<f32>(0.88, 0.76, 0.58), fresnel * 0.55);
        water_col = mix(water_col, sky_refl, fresnel * 0.62);

        let final_col = mix(water_col, vec3<f32>(0.90, 0.96, 1.0), foam);
        let final_alpha = clamp(mix(0.42, 0.94, 1.0 - shallow) + foam * 0.45 + fresnel * 0.25, 0.0, 0.98)
            * smoothstep(0.0, 0.08, a);

        pbr_input.material.base_color = vec4<f32>(final_col, final_alpha);

        // Perturb surface normal with smooth dual-scale wind ripples
        let nx = w1 * 0.055 + w3 * 0.032;
        let nz = w2 * 0.055 + w4 * 0.032;
        pbr_input.N = normalize(pbr_input.N + vec3<f32>(nx, 0.0, nz));
        pbr_input.material.perceptual_roughness = mix(0.08, 0.46, foam);
        pbr_input.material.reflectance = vec3<f32>(mix(0.84, 1.0, fresnel));

        // Aligned golden-hour sun sparkle glinting cleanly off wave crests
        let sun_dir = normalize(vec3<f32>(0.56, 0.56, 0.61));
        let h = normalize(sun_dir + v);
        let glint = pow(max(dot(pbr_input.N, h), 0.0), 96.0) * (0.45 + 0.55 * wave) * (1.0 - foam);
        let broad_glint = pow(max(dot(pbr_input.N, h), 0.0), 18.0) * 0.14 * (1.0 - foam);
        pbr_input.material.emissive = vec4<f32>(
            pbr_input.material.emissive.rgb + vec3<f32>(1.0, 0.92, 0.74) * (glint * 1.35 + broad_glint),
            1.0,
        );
    } else if foam_on < -0.5 {
        // Volcanic molten magma: dark basalt crust over incandescent convective rivers
        let p = wp * 0.16;
        let flow1 = sin(p.x * 1.4 + p.z * 1.1 + t * 0.42) * cos(p.z * 1.3 - p.x * 0.9 + t * 0.30);
        let flow2 = sin(p.z * 2.9 - p.x * 2.3 - t * 0.68) * cos(p.x * 2.6 + p.z * 2.1 + t * 0.51);
        let ridge = abs(flow1 * 0.65 + flow2 * 0.42);
        let hot = 1.0 - smoothstep(0.06, 0.48, ridge);
        let pulse = 0.86 + 0.14 * sin(t * 1.8 + p.x * 0.7 + p.z * 0.6);
        let lava_col = mix(vec3<f32>(0.09, 0.04, 0.03), vec3<f32>(1.0, 0.42, 0.05), hot);
        let magma_glow = mix(vec3<f32>(0.14, 0.02, 0.0), vec3<f32>(3.6, 1.35, 0.20), hot * hot) * pulse;
        pbr_input.material.base_color = vec4<f32>(lava_col, 1.0);
        pbr_input.material.emissive = vec4<f32>(magma_glow + vec3<f32>(0.55, 0.14, 0.02) * fresnel, 1.0);
        pbr_input.material.perceptual_roughness = mix(0.88, 0.25, hot);
    }

    var out: FragmentOutput;
    out.color = apply_pbr_lighting(pbr_input);
    out.color = main_pass_post_lighting_processing(pbr_input, out.color);
    return out;
}
