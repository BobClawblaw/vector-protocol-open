// Menu planet atmosphere halo: Rayleigh cyan-blue day rim + fiery golden
// sunset along the terminator, rendered on the inside of an outer shell.

import bevy_pbr::render::{
    forward_io::VertexOutput,
    mesh_view_bindings::view,
};

@group(constants::MATERIAL_BIND_GROUP) @binding(0) var<uniform> atmo_color: vec4<f32>;
@group(constants::MATERIAL_BIND_GROUP) @binding(1) var<uniform> sun_dir: vec4<f32>;

@fragment
fn fragment(in: VertexOutput) -> @location(0) vec4<f32> {
    let n = normalize(in.world_position.xyz);
    let v = normalize(view.world_position - in.world_position.xyz);
    let ndotv = clamp(abs(dot(n, v)), 0.0, 1.0);
    // Smoothly feathered Rayleigh limb that dissolves cleanly into space
    let rim = pow(ndotv, 2.2) * pow(1.0 - ndotv, 2.4) * 7.5;

    let s = dot(n, normalize(sun_dir.xyz));
    let day = smoothstep(-0.22, 0.42, s);
    let terminator = exp(-s * s * 9.5);

    let sunset = vec3(1.45, 0.54, 0.16);
    let col = mix(atmo_color.rgb * 0.14, atmo_color.rgb, day)
        + sunset * terminator * 0.72;

    let glow = col * rim * atmo_color.a;
    return vec4(glow, 0.0);
}
