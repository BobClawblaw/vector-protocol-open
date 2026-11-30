// Volumetric Domain-Warped Fluid Smoke Ribbon Shader:
// - Zero discrete circles or dots: renders continuous 3D curl-advected fluid streams
// - 2-pass domain-warped 3D fBm carves swirling Kelvin-Helmholtz eddies & soft wispy edges
// - Volumetric directional sunlight self-shadowing + golden-hour rim scattering
// - Incandescent thermal exhaust/fire core cooling smoothly into dense lit smoke

import bevy_pbr::render::forward_io::VertexOutput;

// x: elapsed seconds, y: turbulence strength, z: sun scatter strength, w: unused
@group(constants::MATERIAL_BIND_GROUP) @binding(0) var<uniform> smoke_params: vec4<f32>;

fn hash31(p: vec3<f32>) -> f32 {
    var p3 = fract(p * 0.1031);
    p3 += dot(p3, p3.yzx + 33.33);
    return fract((p3.x + p3.y) * p3.z);
}

fn vnoise3(p: vec3<f32>) -> f32 {
    let i = floor(p);
    let f = fract(p);
    let u = f * f * (3.0 - 2.0 * f);
    let n000 = hash31(i + vec3<f32>(0.0, 0.0, 0.0));
    let n100 = hash31(i + vec3<f32>(1.0, 0.0, 0.0));
    let n010 = hash31(i + vec3<f32>(0.0, 1.0, 0.0));
    let n110 = hash31(i + vec3<f32>(1.0, 1.0, 0.0));
    let n001 = hash31(i + vec3<f32>(0.0, 0.0, 1.0));
    let n101 = hash31(i + vec3<f32>(1.0, 0.0, 1.0));
    let n011 = hash31(i + vec3<f32>(0.0, 1.0, 1.0));
    let n111 = hash31(i + vec3<f32>(1.0, 1.0, 1.0));
    let nx00 = mix(n000, n100, u.x);
    let nx10 = mix(n010, n110, u.x);
    let nx01 = mix(n001, n101, u.x);
    let nx11 = mix(n011, n111, u.x);
    let nxy0 = mix(nx00, nx10, u.y);
    let nxy1 = mix(nx01, nx11, u.y);
    return mix(nxy0, nxy1, u.z);
}

fn fbm3(p: vec3<f32>) -> f32 {
    var sum = 0.0;
    var amp = 0.54;
    var q = p;
    for (var i = 0; i < 3; i++) {
        sum += amp * vnoise3(q);
        q = q * 2.09 + vec3<f32>(17.3, -11.7, 9.1);
        amp *= 0.48;
    }
    return sum;
}

@fragment
fn fragment(in: VertexOutput) -> @location(0) vec4<f32> {
    let t = smoke_params.x;
    let wp = in.world_position.xyz;
    let arc = in.uv.x;
    let across = in.uv.y;
    let maturity_alpha = clamp(in.color.a, 0.0, 1.0);

    if maturity_alpha <= 0.004 {
        discard;
    }

    // Continuous 3D fluid coordinate advected with ambient breeze & stream arc
    let wind = vec3<f32>(t * 0.42, -t * 0.54, -t * 0.26);
    let p = wp * 0.175 + vec3<f32>(arc * 0.08, 0.0, 0.0) + wind;

    // 2-pass domain-warped turbulence: shears ribbon into rolling Kelvin-Helmholtz billows
    let wx = fbm3(p) - 0.5;
    let wy = fbm3(p + vec3<f32>(5.2, 1.3, 8.7)) - 0.5;
    let wz = fbm3(p + vec3<f32>(-3.8, 7.1, 2.4)) - 0.5;
    let warp = vec3<f32>(wx, wy, wz) * (2.05 * smoke_params.y);
    let n = fbm3(p + warp);

    // Cylindrical volume profile eroded by domain-warped eddies so edges dissolve into wisps
    let v_dist = abs(across * 2.0 - 1.0);
    let cyl = max(1.0 - v_dist * v_dist, 0.0);
    let cyl_thick = sqrt(cyl);
    let edge_erode = clamp(cyl - (0.64 - n) * 0.84, 0.0, 1.0);
    let d = smoothstep(0.04, 0.65, edge_erode * (0.52 + 0.96 * n));

    if d <= 0.004 {
        discard;
    }

    // Volumetric self-shadowing: sample warped density offset toward golden-hour sun
    let sun_dir = normalize(vec3<f32>(0.56, 0.56, 0.61));
    let n_sun = fbm3(p + sun_dir * 0.68 + warp);
    let d_sun = smoothstep(0.04, 0.65, clamp(cyl - (0.64 - n_sun) * 0.84, 0.0, 1.0) * (0.52 + 0.96 * n_sun));
    let sun_trans = clamp(0.50 + (d - d_sun) * 2.55 * smoke_params.z + (across - 0.5) * 0.28, 0.14, 1.42);

    // Warm golden-hour sunlight on sunlit billow crests + cool azure-slate volume shadow
    let shadow_tint = vec3<f32>(0.32, 0.39, 0.54);
    let sunlit_tint = vec3<f32>(1.24, 1.14, 1.00);
    let light_col = mix(shadow_tint, sunlit_tint, clamp((sun_trans - 0.14) / 1.12, 0.0, 1.0));

    // Decode optional incandescent thermal heat encoded above 1.0 in vertex R channel
    let heat = max(in.color.r - 1.0, 0.0);
    let base_rgb = select(in.color.rgb, vec3<f32>(in.color.g, in.color.g, in.color.b), heat > 0.001);
    var lit_rgb = base_rgb * light_col * (0.80 + 0.34 * cyl_thick);

    // Subtle sunlit silver-gold rim scattering along thin wispy outer edges
    let rim = pow(1.0 - cyl_thick, 1.8) * d * clamp(sun_trans, 0.0, 1.0);
    lit_rgb += vec3<f32>(0.38, 0.34, 0.26) * rim * base_rgb * smoke_params.z;

    // Incandescent molten core inside hot rocket exhaust & fire/explosion bases
    if heat > 0.01 {
        let core_mask = smoothstep(0.18, 0.78, cyl_thick) * d;
        let fire_col = mix(vec3<f32>(2.4, 0.72, 0.12), vec3<f32>(3.6, 2.55, 1.2), clamp(heat * 0.65, 0.0, 1.0));
        lit_rgb += fire_col * heat * core_mask * 1.45;
    }

    let final_a = clamp(d * maturity_alpha, 0.0, 0.90);
    // Premultiplied alpha output
    return vec4<f32>(min(lit_rgb * final_a, vec3<f32>(5.5)), final_a);
}
