// Planetary atmosphere limb shader: Rayleigh-like cyan/blue Fresnel halo on
// the day side, warm golden sunset band along the terminator, and soft
// twilight fade on the night side. Drawn on the inside of a shell slightly
// larger than the planet (Face::Front culled) with additive blending.

import bevy_pbr::render::{
    forward_io::VertexOutput,
    mesh_view_bindings::view,
};

// rgb: atmosphere colour, a: intensity
@group(constants::MATERIAL_BIND_GROUP) @binding(0) var<uniform> atmo_color: vec4<f32>;
// xyz: direction toward the sun
@group(constants::MATERIAL_BIND_GROUP) @binding(1) var<uniform> sun_dir: vec4<f32>;

@fragment
fn fragment(in: VertexOutput) -> @location(0) vec4<f32> {
    let n = normalize(in.world_position.xyz);
    let v = normalize(view.world_position - in.world_position.xyz);
    let ndotv = clamp(abs(dot(n, v)), 0.0, 1.0);
    // Peaks brightly at grazing horizon limb, fades cleanly over open ground
    let rim = pow(1.0 - ndotv, 3.2) * smoothstep(0.0, 0.20, ndotv);
    // Keep surface close-ups crisp; bring in the full limb halo as you zoom out.
    let cam_alt = length(view.world_position) - 800.0;
    let alt_fade = smoothstep(45.0, 190.0, cam_alt);

    let s = dot(n, normalize(sun_dir.xyz));
    let day = smoothstep(-0.28, 0.35, s);
    let terminator = exp(-s * s * 11.0);

    let sunset = vec3(1.15, 0.48, 0.16);
    let col = mix(atmo_color.rgb * 0.22, atmo_color.rgb, day)
        + sunset * terminator * 0.42;

    let glow = col * rim * atmo_color.a * alt_fade;
    return vec4(glow, 0.0);
}
