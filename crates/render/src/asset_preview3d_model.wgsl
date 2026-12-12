// Shared Rgba8Unorm target holds display-sRGB RGB premultiplied by alpha.
// Opaque/cutout survivors have alpha=1; discarded pixels keep the parent's
// premultiplied background. No alpha blending or extra sRGB target conversion.
struct Draw {
    view_projection: mat4x4<f32>,
    model: mat4x4<f32>,
    normal_model: mat4x4<f32>,
    eye: vec4<f32>,
    light: vec4<f32>,
    shading: vec4<f32>,
};
struct Material {
    factor: vec4<f32>,
    alpha: vec4<f32>,
    emissive: vec4<f32>,
    flags: vec4<u32>,
};
struct MaterialFrame {
    flags: vec4<u32>,
    ramp: array<vec4<f32>, 16>,
    native_from_preview: mat4x4<f32>,
    pages: array<vec4<f32>, 8>,
};
@group(0) @binding(0) var<uniform> draw: Draw;
@group(0) @binding(1) var<uniform> material_frame: MaterialFrame;
@group(1) @binding(0) var<uniform> material: Material;
@group(1) @binding(1) var base_texture: texture_2d<f32>;
@group(1) @binding(2) var material_sampler: sampler;
@group(1) @binding(3) var emissive_texture: texture_2d<f32>;
@group(1) @binding(4) var mask_texture: texture_2d<f32>;
@group(1) @binding(5) var normal_texture: texture_2d<f32>;

struct VertexInput {
    @location(0) position: vec3<f32>,
    @location(1) normal: vec3<f32>,
    @location(2) uv: vec2<f32>,
    @location(3) color: vec4<f32>,
};
struct VertexOutput {
    @builtin(position) position: vec4<f32>,
    @location(0) world: vec3<f32>,
    @location(1) normal: vec3<f32>,
    @location(2) uv: vec2<f32>,
    @location(3) color: vec4<f32>,
};
@vertex fn vs_main(v: VertexInput) -> VertexOutput {
    let world = draw.model * vec4(v.position, 1.0);
    var out: VertexOutput;
    out.position = draw.view_projection * world;
    // Geometry/projection stays in preview space. ONLY Game's derivative
    // varying is transformed into the caller's fixed native lighting space.
    out.world = world.xyz;
    if draw.shading.y == 0.0 {
        out.world = (material_frame.native_from_preview * world).xyz;
    }
    out.normal = (draw.normal_model * vec4(v.normal, 0.0)).xyz;
    out.uv = v.uv;
    out.color = v.color;
    return out;
}
fn max_abs(v: vec3<f32>) -> f32 {
    return max(max(abs(v.x), abs(v.y)), abs(v.z));
}
fn unit(value: vec3<f32>, fallback: vec3<f32>) -> vec3<f32> {
    let magnitude = max_abs(value);
    if magnitude > 0.0 {
        let bounded = value / magnitude;
        return bounded * inverseSqrt(dot(bounded, bounded));
    }
    return fallback;
}
// Locked VERA cotangent frame: second axis is +V, normal-map +Y is -V.
// Common positive rescaling bounds intermediates WITHOUT independently
// normalizing dp1/dp2 or tangent/bitangent (which would lose their ratio).
fn bent_normal(n: vec3<f32>, t: vec3<f32>, dp1: vec3<f32>, dp2: vec3<f32>, duv1: vec2<f32>, duv2: vec2<f32>) -> vec3<f32> {
    let position_scale = max(max_abs(dp1), max_abs(dp2));
    let uv_scale = max(max(abs(duv1.x), abs(duv1.y)), max(abs(duv2.x), abs(duv2.y)));
    if position_scale <= 0.0 || uv_scale <= 0.0 { return n; }
    let a = cross(dp2 / position_scale, n);
    let b = cross(n, dp1 / position_scale);
    let uv1 = duv1 / uv_scale;
    let uv2 = duv2 / uv_scale;
    let tangent = a * uv1.x + b * uv2.x;
    let bitangent = a * uv1.y + b * uv2.y;
    let frame_scale = max(max_abs(tangent), max_abs(bitangent));
    if frame_scale <= 0.0 { return n; }
    let tx = tangent / frame_scale;
    let ty = bitangent / frame_scale;
    let scale = inverseSqrt(max(dot(tx, tx), dot(ty, ty)));
    let bent = mat3x3<f32>(tx * scale, ty * scale, n) * vec3(t.x, -t.y, t.z);
    if length(bent) <= 1e-6 { return n; }
    return unit(bent, n);
}
// Locked core Game cotangent frame, no Studio normalization/fallback.
fn game_bent_normal(n: vec3<f32>, t: vec3<f32>, dp1: vec3<f32>, dp2: vec3<f32>, duv1: vec2<f32>, duv2: vec2<f32>) -> vec3<f32> {
    let dp2_perp = cross(dp2, n);
    let dp1_perp = cross(n, dp1);
    let tangent = dp2_perp * duv1.x + dp1_perp * duv2.x;
    let bitangent = dp2_perp * duv1.y + dp1_perp * duv2.y;
    let size = max(dot(tangent, tangent), dot(bitangent, bitangent));
    if size == 0.0 { return n; }
    // Outside the explicit finite cotangent-frame domain return a sentinel;
    // the Game caller discards it instead of hiding overflow as flat lighting.
    if !(size >= 1e-30 && size <= 1e30) { return vec3(3.0); }
    let scale = inverseSqrt(size);
    let bent = mat3x3<f32>(tangent * scale, bitangent * scale, n) * vec3(t.x, -t.y, t.z);
    let length_bent = length(bent);
    if !(length_bent <= 1e12) { return vec3(3.0); }
    if length_bent <= 1e-6 { return n; }
    return bent / length_bent;
}
fn srgb_to_linear(encoded: vec3<f32>) -> vec3<f32> {
    let c = clamp(encoded, vec3(0.0), vec3(1.0));
    return select(pow((c + vec3(0.055)) / 1.055, vec3(2.4)), c / 12.92, c <= vec3(0.04045));
}
fn vpl_page(page: u32) -> f32 {
    return material_frame.pages[page / 4u][page % 4u];
}
fn linear_to_srgb(value: vec3<f32>) -> vec3<f32> {
    let color = clamp(value, vec3(0.0), vec3(1.0));
    let low = color * 12.92;
    let high = 1.055 * pow(color, vec3(1.0 / 2.4)) - vec3(0.055);
    return select(high, low, color <= vec3(0.0031308));
}
@fragment fn fs_main(v: VertexOutput) -> @location(0) vec4<f32> {
    // All samples/derivatives precede divergent discard/style branches.
    // Colour textures decode sRGB; factors and COLOR_0 are already linear.
    let base = textureSample(base_texture, material_sampler, v.uv) * material.factor * v.color;
    let emissive = textureSample(emissive_texture, material_sampler, v.uv).rgb * material.emissive.rgb;
    let mask = textureSample(mask_texture, material_sampler, v.uv);
    let normal_sample = textureSample(normal_texture, material_sampler, v.uv).xyz * 2.0 - vec3(1.0);
    let dx = dpdx(v.world);
    let dy = dpdy(v.world);
    let uv_dx = dpdx(v.uv);
    let uv_dy = dpdy(v.uv);
    let flat = unit(cross(unit(dx, vec3(0.0)), unit(dy, vec3(0.0))), vec3(0.0, 0.0, 1.0));
    var normal = unit(v.normal, flat);
    if draw.shading.y == 0.0 {
        // Full UNSCALED inverse-transpose, no per-vertex normalization, no
        // Studio face flip. Preserve core epsilon even for tiny/zero normals.
        normal = v.normal / max(length(v.normal), 1e-6);
    }
    if material.alpha.x != 0.0 && base.a < material.alpha.y { discard; }
    if draw.shading.y == 3.0 {
        // Geometry-normal diagnostic, matching the parent's existing UI label.
        return vec4(clamp(normal * 0.5 + vec3(0.5), vec3(0.0), vec3(1.0)), 1.0);
    }
    var color = base.rgb;
    var lit = true;
    if mask.r >= 0.5 {
        // Red takes priority even with no ramp: never fall through to green.
        if material_frame.flags.x != 0u {
            let encoded = linear_to_srgb(color);
            let brightness = max(max(encoded.r, encoded.g), encoded.b) * 255.0;
            let step = min(u32((255.0 - brightness) / 17.0), 15u);
            color = material_frame.ramp[step].rgb;
        }
    } else if mask.g >= 0.5 {
        lit = false;
    }
    // VERA emissive is a thresholded REPLACEMENT, not additive emission.
    if max(max(emissive.r, emissive.g), emissive.b) >= 0.5 {
        color = emissive;
        lit = false;
    }
    if draw.shading.y == 0.0 && lit {
        if material.flags.x != 0u {
            normal = game_bent_normal(normal, normal_sample, dx, dy, uv_dx, uv_dy);
        }
        // Fail closed on degenerate/overflowed derivative arithmetic rather
        // than inventing an ambient/Studio fallback. NaN comparisons fail.
        if !all(abs(normal) <= vec3(2.0)) { discard; }
        let diffuse = max(dot(normal, draw.light.xyz), 0.0);
        let half_vector = normalize(draw.light.xyz + draw.eye.xyz);
        let h = dot(half_vector, normal);
        let specular = select(max(h / (3.0 - 2.0 * h), 0.0), 0.0, material_frame.flags.y != 0u);
        let page = clamp((diffuse + specular) * 16.0, 0.0, 31.0);
        let low = u32(floor(page));
        let brightness = mix(vpl_page(low), vpl_page(min(low + 1u, 31u)), page - f32(low));
        // VPL brightness relights ENCODED bytes, not linear diffuse/ambient.
        color = srgb_to_linear(linear_to_srgb(color) * brightness);
    }
    if draw.shading.y == 1.0 && lit {
        if material.flags.x != 0u {
            normal = bent_normal(normal, normal_sample, dx, dy, uv_dx, uv_dy);
        }
        let viewer = unit(draw.eye.xyz - v.world, vec3(0.0, 0.0, 1.0));
        if dot(normal, viewer) < 0.0 { normal = -normal; }
        let main = unit(draw.light.xyz, vec3(0.4, -0.6, 0.75));
        let fill = unit(vec3(-0.65, 0.35, 0.7), vec3(0.0, 0.0, 1.0));
        let diffuse = max(dot(normal, main), 0.0) * draw.light.w;
        let fill_amount = max(dot(normal, fill), 0.0) * 0.22;
        let halfway = unit(main + viewer, main);
        let specular = pow(max(dot(normal, halfway), 0.0), 36.0) * 0.16 * draw.light.w;
        color = color * (draw.shading.x + diffuse + fill_amount) + vec3(specular);
    }
    // Surviving fragments are opaque: alpha=1 is premultiplied by definition.
    return vec4(linear_to_srgb(color), 1.0);
}

// Projected unit shadow uses the same callback-private model and camera matrices.
@vertex fn vs_shadow(v: VertexInput) -> @builtin(position) vec4<f32> {
    return draw.view_projection * draw.model * vec4(v.position, 1.0);
}
@fragment fn fs_shadow() -> @location(0) vec4<f32> {
    // Binary stencil coverage blends once, independent of mesh overlap.
    // The isolated preview halves its background; terrain replay belongs to the map renderer.
    return vec4(0.0, 0.0, 0.0, 0.5);
}
