// Particle quads. Colour comes in the vertex colour; the output is
// premultiplied, so blended and additive particles share one blend state.
// The `_clip` shaders of the source game erode a noise puff into organic
// billowing fire rather than hard-edged disks or thin rings.

import bevy_pbr::render::forward_io::VertexOutput;

// x: 1 to dissolve (clip), y: 1 to add
@group(constants::MATERIAL_BIND_GROUP) @binding(0) var<uniform> params: vec4<f32>;
@group(constants::MATERIAL_BIND_GROUP) @binding(1) var particle_texture: texture_2d<f32>;
@group(constants::MATERIAL_BIND_GROUP) @binding(2) var particle_sampler: sampler;

@fragment
fn fragment(in: VertexOutput) -> @location(0) vec4<f32> {
    let t = textureSample(particle_texture, particle_sampler, in.uv);
    var a = t.a * in.color.a;
    var rgb = in.color.rgb * t.rgb;

    if params.x > 0.5 {
        let life_fade = smoothstep(0.0, 0.22, in.color.a);
        let cut = 1.0 - in.color.a;
        let erode = smoothstep(cut - 0.16, cut + 0.36, t.a);
        a = erode * t.a * life_fade;
        let core = smoothstep(cut + 0.05, cut + 0.55, t.a);
        rgb = rgb * mix(vec3(0.55, 0.28, 0.12), vec3(1.1, 1.0, 0.88), core);
    }

    let out_rgb = min(rgb * a, vec3(6.0, 6.0, 6.0));
    return vec4(out_rgb, select(a, 0.0, params.y > 0.5));
}
