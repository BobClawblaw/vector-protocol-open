// Under-construction holographic build shader:
// Below the active build plane (`frac < progress`), renders the real PBR unit
// material. Right at the build line, emits a crisp glowing laser seam. Above
// the build plane, renders a translucent team-coloured holographic blueprint
// with structural grid lines, animated scanlines and Fresnel edge glow.

import bevy_pbr::render::{
    pbr_fragment::pbr_input_from_standard_material,
    pbr_functions::{apply_pbr_lighting, main_pass_post_lighting_processing},
    forward_io::{VertexOutput, FragmentOutput},
    mesh_view_bindings::view,
};

// x: build progress (0..1), y: elapsed seconds, z: base radius on planet, w: model height
@group(constants::MATERIAL_BIND_GROUP) @binding(100) var<uniform> build_params: vec4<f32>;
// rgb: linear team colour
@group(constants::MATERIAL_BIND_GROUP) @binding(101) var<uniform> team_color: vec4<f32>;

@fragment
fn fragment(in: VertexOutput, @builtin(front_facing) is_front: bool) -> FragmentOutput {
    let wp = in.world_position.xyz;
    let h = wp.y - build_params.z;
    let height = max(build_params.w, 2.0);
    let frac = clamp(h / height, 0.0, 1.0);
    let prog = clamp(build_params.x, 0.02, 1.0);
    let t = build_params.y;

    let n = normalize(in.world_normal);
    let v = normalize(view.world_position - wp);
    let fresnel = pow(1.0 - clamp(abs(dot(n, v)), 0.0, 1.0), 1.8);

    // Laser seam right at the active construction height
    let dist_to_seam = abs(frac - prog);
    let seam = exp(-dist_to_seam * dist_to_seam * 900.0);

    if frac < prog {
        var pbr_input = pbr_input_from_standard_material(in, is_front);
        pbr_input.material.base_color.a = 1.0;
        var out: FragmentOutput;
        out.color = apply_pbr_lighting(pbr_input);
        out.color = vec4(out.color.rgb + team_color.rgb * seam * 3.8, 1.0);
        out.color = main_pass_post_lighting_processing(pbr_input, out.color);
        return out;
    }

    // Translucent holographic blueprint above the build plane
    let g = abs(fract(wp * 0.65) - 0.5);
    let grid_line = smoothstep(0.43, 0.49, max(g.x, max(g.y, g.z)));
    let scan = 0.5 + 0.5 * sin(h * 5.0 - t * 6.5);
    let holo_intensity = 0.45 + 0.95 * fresnel + 0.85 * grid_line + 0.25 * scan + seam * 3.5;
    let alpha = clamp(0.14 + 0.42 * fresnel + 0.32 * grid_line + 0.10 * scan + seam * 0.7, 0.0, 0.92);

    var out: FragmentOutput;
    out.color = vec4(team_color.rgb * holo_intensity * 1.4, alpha);
    return out;
}
