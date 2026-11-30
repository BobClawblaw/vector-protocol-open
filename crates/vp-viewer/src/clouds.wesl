// Planetary drifting cloud deck (`ThreeOctaveCloudNoise`) with seamless
// triplanar sampling, sunlit silver-white tops, warm terminator sunset glow,
// and altitude-based fade so tactical ground close-ups stay crystal clear.

import bevy_pbr::render::{
    forward_io::VertexOutput,
    mesh_view_bindings::view,
};

// x: elapsed seconds, y: cloud coverage (0..1), z: opacity, w: unused
@group(constants::MATERIAL_BIND_GROUP) @binding(0) var<uniform> cloud_params: vec4<f32>;
// xyz: direction toward the sun
@group(constants::MATERIAL_BIND_GROUP) @binding(1) var<uniform> sun_dir: vec4<f32>;
// rgb: atmosphere tint
@group(constants::MATERIAL_BIND_GROUP) @binding(2) var<uniform> atmo_tint: vec4<f32>;
@group(constants::MATERIAL_BIND_GROUP) @binding(3) var cloud_tex: texture_2d<f32>;
@group(constants::MATERIAL_BIND_GROUP) @binding(4) var cloud_sampler: sampler;

fn sample_triplanar(dir: vec3<f32>, scale: f32, drift: vec2<f32>) -> f32 {
    let w = pow(abs(dir), vec3<f32>(4.0));
    let wsum = max(w.x + w.y + w.z, 1e-4);
    let sx = textureSample(cloud_tex, cloud_sampler, dir.zy * scale + drift).r;
    let sy = textureSample(cloud_tex, cloud_sampler, dir.xz * scale + drift * vec2(1.0, -0.7)).r;
    let sz = textureSample(cloud_tex, cloud_sampler, dir.xy * scale + drift * vec2(-0.8, 1.0)).r;
    return (sx * w.x + sy * w.y + sz * w.z) / wsum;
}

@fragment
fn fragment(in: VertexOutput) -> @location(0) vec4<f32> {
    let dir = normalize(in.world_position.xyz);
    let t = cloud_params.x;
    let coverage = cloud_params.y;
    let max_alpha = cloud_params.z;

    // Fade clouds out when zoomed down to surface combat; reveal fully in orbit & swoops.
    let cam_alt = length(view.world_position) - 800.0;
    let alt_fade = smoothstep(85.0, 220.0, cam_alt);
    if alt_fade < 0.005 {
        discard;
    }

    // Two drifting layers of shipped 3-octave cloud noise for organic wispy swirls.
    let n1 = sample_triplanar(dir, 1.35, vec2(t * 0.0042, t * 0.0014));
    let n2 = sample_triplanar(dir, 2.85, vec2(-t * 0.0028, t * 0.0022));
    let density = n1 * 0.68 + n2 * 0.32;

    let thresh = mix(0.66, 0.44, coverage);
    let mask = smoothstep(thresh, thresh + 0.24, density);
    if mask < 0.005 {
        discard;
    }

    // Day/terminator/night illumination with warm golden sunset edges
    let s = dot(dir, normalize(sun_dir.xyz));
    let day = smoothstep(-0.22, 0.32, s);
    let terminator = exp(-s * s * 10.0);

    let v = normalize(view.world_position - in.world_position.xyz);
    let limb = pow(1.0 - clamp(dot(dir, v), 0.0, 1.0), 2.2);

    let lit = vec3(1.02, 1.01, 0.99);
    let night = atmo_tint.rgb * 0.14 + vec3(0.03, 0.04, 0.08);
    let sunset = vec3(1.15, 0.56, 0.26);
    let col = mix(night, lit, day) + sunset * terminator * 0.45 + atmo_tint.rgb * limb * 0.22;

    let alpha = mask * max_alpha * alt_fade * (1.0 - limb * 0.35);
    return vec4(col, clamp(alpha, 0.0, 0.85));
}
