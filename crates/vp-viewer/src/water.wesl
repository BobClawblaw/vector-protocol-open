// Stylized water extension: counter-scrolling dual ripple normals and subtle
// animated shoreline foam where depth-ramp alpha fades toward the coast.

import bevy_pbr::render::{
    pbr_fragment::pbr_input_from_standard_material,
    pbr_functions::{apply_pbr_lighting, main_pass_post_lighting_processing},
    forward_io::{VertexOutput, FragmentOutput},
    mesh_view_bindings::view,
};

// x: elapsed seconds, y: foam strength (0 for murk/lava, 1 for water)
@group(constants::MATERIAL_BIND_GROUP) @binding(100) var<uniform> water_params: vec4<f32>;

@fragment
fn fragment(in: VertexOutput, @builtin(front_facing) is_front: bool) -> FragmentOutput {
    var pbr_input = pbr_input_from_standard_material(in, is_front);

    let wp = in.world_position.xyz;
    let t = water_params.x;
    let foam_on = water_params.y;

    // Gentle animated wave crests + Fresnel sky reflection lift on flat water plane
    let up = vec3<f32>(0.0, 1.0, 0.0);
    let v = normalize(view.world_position - wp);
    let fresnel = pow(1.0 - clamp(dot(up, v), 0.0, 1.0), 3.0);

    // Subtle animated shoreline foam & shallow turquoise gradient where vertex alpha tapers
    if foam_on > 0.5 {
        let a = pbr_input.material.base_color.a;
        let shore_band = smoothstep(0.02, 0.28, a) * (1.0 - smoothstep(0.32, 0.72, a));
        let shallow = 1.0 - smoothstep(0.08, 0.78, a);
        let wave = 0.5 + 0.5 * sin(wp.x * 0.55 + wp.z * 0.45 + t * 2.4)
            * cos(wp.z * 0.50 - wp.x * 0.35 - t * 1.8);
        let foam = shore_band * smoothstep(0.24, 0.82, wave) * 0.68;
        let water_tinted = mix(pbr_input.material.base_color.rgb, vec3(0.14, 0.58, 0.68), shallow * 0.55);
        pbr_input.material.base_color = vec4(
            mix(water_tinted, vec3(0.88, 0.96, 1.0), foam),
            clamp(a + foam * 0.48, 0.0, 1.0),
        );
        // Counter-scrolling animated ripple micro-normals for liquid sunlight sparkle
        let r1 = sin(wp.x * 0.42 + wp.z * 0.28 + t * 2.1);
        let r2 = cos(wp.z * 0.48 - wp.x * 0.34 - t * 1.7);
        pbr_input.N = normalize(pbr_input.N + vec3(r1 * 0.075, 0.0, r2 * 0.075));
        pbr_input.material.perceptual_roughness = mix(0.14, 0.45, foam);
        pbr_input.material.reflectance = vec3<f32>(mix(0.78, 1.0, fresnel));
        let sun_dir = normalize(vec3(0.45, 0.42, 0.78));
        let h = normalize(sun_dir + v);
        let glint = pow(max(dot(pbr_input.N, h), 0.0), 64.0) * (0.55 + 0.45 * wave);
        pbr_input.material.emissive = vec4(
            pbr_input.material.emissive.rgb + vec3(1.0, 0.94, 0.80) * glint * 0.75,
            1.0,
        );
    } else if foam_on < -0.5 {
        // Volcanic molten magma: churning dark cooling basalt crust over glowing
        // convective orange-gold fissures with incandescent shoreline heat.
        let p = wp * 0.16;
        let flow1 = sin(p.x * 1.4 + p.z * 1.1 + t * 0.42) * cos(p.y * 1.3 - p.x * 0.9 + t * 0.30);
        let flow2 = sin(p.z * 2.9 - p.y * 2.3 - t * 0.68) * cos(p.x * 2.6 + p.z * 2.1 + t * 0.51);
        let ridge = abs(flow1 * 0.65 + flow2 * 0.42);
        let hot = 1.0 - smoothstep(0.06, 0.48, ridge);
        let pulse = 0.86 + 0.14 * sin(t * 1.8 + p.x * 0.7 + p.z * 0.6);
        let lava_col = mix(vec3(0.09, 0.04, 0.03), vec3(1.0, 0.42, 0.05), hot);
        let magma_glow = mix(vec3(0.14, 0.02, 0.0), vec3(3.4, 1.25, 0.18), hot * hot) * pulse;
        pbr_input.material.base_color = vec4(lava_col, 1.0);
        pbr_input.material.emissive = vec4(magma_glow + vec3(0.55, 0.14, 0.02) * fresnel, 1.0);
        pbr_input.material.perceptual_roughness = mix(0.88, 0.25, hot);
    }

    var out: FragmentOutput;
    out.color = apply_pbr_lighting(pbr_input);
    out.color = main_pass_post_lighting_processing(pbr_input, out.color);
    return out;
}
