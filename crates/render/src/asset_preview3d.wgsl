// Offscreen gamma-space RGBA8, integer PAL/VPL, real triangle depth.
struct Uniform {
    view_projection: mat4x4<f32>, model: mat4x4<f32>, normal_model: mat4x4<f32>,
    eye: vec4<f32>, light: vec4<f32>, ambient: vec4<f32>, options: vec4<u32>,
    pages: array<vec4<u32>, 64>, ramp: array<vec4<u32>, 4>,
};
@group(0) @binding(0) var<uniform> params: Uniform;
@group(0) @binding(1) var<storage, read> tables: array<u32>;

fn srgb_to_linear(c: vec3<f32>) -> vec3<f32> {
    return select(pow((c + vec3(0.055)) / 1.055, vec3(2.4)), c / 12.92, c <= vec3(0.04045));
}
fn linear_to_srgb(c: vec3<f32>) -> vec3<f32> {
    let x = max(c, vec3(0.0));
    return select(1.055 * pow(x, vec3(1.0 / 2.4)) - vec3(0.055), x * 12.92, x <= vec3(0.0031308));
}
fn unit(v: vec3<f32>, fallback: vec3<f32>) -> vec3<f32> {
    // Scale before squaring: finite normals may be too large/small for dot(v,v).
    let scale = max(max(abs(v.x), abs(v.y)), abs(v.z));
    if scale > 0.0 && scale <= 3.402823466e+38 {
        let scaled = v / scale;
        let n = dot(scaled, scaled);
        if n > 0.0 && n <= 3.0 { return scaled * inverseSqrt(n); }
    }
    return fallback;
}
fn unpack_rgba(word: u32) -> vec4<f32> {
    return vec4<f32>(f32(word & 255u), f32((word >> 8u) & 255u), f32((word >> 16u) & 255u), f32(word >> 24u)) / 255.0;
}
struct VertexInput {
    @location(0) position: vec3<f32>, @location(1) normal: vec3<f32>,
    @location(2) game_normal: vec3<f32>, @location(3) color_index: u32, @location(4) normal_index: u32,
};
struct VertexOutput {
    @builtin(position) clip: vec4<f32>, @location(0) world: vec3<f32>,
    @location(1) normal: vec3<f32>, @location(2) game_normal: vec3<f32>,
    @location(3) @interpolate(flat) color_index: u32,
    @location(4) @interpolate(flat) normal_index: u32,
};
@vertex fn vs_geometry(v: VertexInput) -> VertexOutput {
    let world = params.model * vec4(v.position, 1.0);
    var out: VertexOutput;
    out.clip = params.view_projection * world;
    out.world = world.xyz;
    out.normal = (params.normal_model * vec4(v.normal, 0.0)).xyz;
    out.game_normal = (params.normal_model * vec4(v.game_normal, 0.0)).xyz;
    out.color_index = min(v.color_index, 255u);
    out.normal_index = min(v.normal_index, 255u);
    return out;
}
@fragment fn fs_geometry(v: VertexOutput) -> @location(0) vec4<f32> {
    var index = v.color_index;
    if params.options.x == 0u && params.options.y > 0u {
        let page = min(params.pages[v.normal_index / 4u][v.normal_index % 4u], params.options.y - 1u);
        // Match the engine VplFile lookup: clamp bright pages to the last page.
        index = tables[256u + page * 256u + index];
    }
    // Raw source index zero is valid: only the final VPL result is transparent.
    if index == 0u { discard; }
    var color = unpack_rgba(tables[index]);
    if params.options.z != 0u && index >= 16u && index < 32u {
        let ramp_index = index - 16u;
        color = unpack_rgba(params.ramp[ramp_index / 4u][ramp_index % 4u]);
    }
    if color.a <= 0.0 { discard; }
    // Depth-writing geometry is intentionally opaque/cutout, not ordered glass.
    // PAL byte alpha serves only as a zero-alpha cutout mask.
    let fallback = unit(v.game_normal, vec3(0.0, 0.0, 1.0));
    var normal = unit(v.normal, fallback);
    if params.options.x == 3u { return vec4(normal * 0.5 + vec3(0.5), 1.0); }
    // Two-sided geometry survives reflected HVA bases and inconsistent winding.
    // Face the viewer for two-sided Studio inspection without trusting winding.
    let viewer = unit(params.eye.xyz - v.world, vec3(0.0, 0.0, 1.0));
    if dot(normal, viewer) < 0.0 { normal = -normal; }
    if params.options.x == 1u {
        let main = unit(params.light.xyz, vec3(0.4, -0.6, 0.75));
        let fill = unit(vec3(-0.65, 0.35, 0.7), vec3(0.0, 0.0, 1.0));
        let diffuse = max(dot(normal, main), 0.0) * params.light.w;
        let fill_amount = max(dot(normal, fill), 0.0) * 0.22;
        let halfway = unit(main + viewer, main);
        let specular = pow(max(dot(normal, halfway), 0.0), 36.0) * 0.16 * params.light.w;
        let linear = srgb_to_linear(color.rgb) * (params.ambient.x + diffuse + fill_amount) + vec3(specular);
        return vec4(clamp(linear_to_srgb(linear), vec3(0.0), vec3(1.0)), 1.0);
    }
    return vec4(color.rgb, 1.0);
}
struct AuxiliaryInput { @location(0) position: vec3<f32>, @location(1) color: vec4<f32> };
struct AuxiliaryOutput { @builtin(position) position: vec4<f32>, @location(0) color: vec4<f32> };
@vertex fn vs_auxiliary(v: AuxiliaryInput) -> AuxiliaryOutput {
    var out: AuxiliaryOutput;
    out.position = params.view_projection * vec4(v.position, 1.0);
    out.color = v.color;
    return out;
}
@fragment fn fs_auxiliary(v: AuxiliaryOutput) -> @location(0) vec4<f32> { return v.color; }

