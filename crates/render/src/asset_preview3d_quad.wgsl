// egui typically uses gamma-space UNORM. For an sRGB host target decode once,
// so hardware re-encoding restores the same displayed sRGB palette/studio RGB.
@group(0) @binding(0) var image: texture_2d<f32>;
@group(0) @binding(1) var image_sampler: sampler;
@group(0) @binding(2) var<uniform> options: vec4<u32>;
struct VertexOutput { @builtin(position) position: vec4<f32>, @location(0) uv: vec2<f32> };
@vertex fn vs_main(@builtin(vertex_index) index: u32) -> VertexOutput {
    let corners = array<vec2<f32>, 6>(vec2(0.0, 0.0), vec2(1.0, 0.0), vec2(0.0, 1.0), vec2(0.0, 1.0), vec2(1.0, 0.0), vec2(1.0, 1.0));
    var out: VertexOutput;
    out.uv = corners[index];
    out.position = vec4(out.uv.x * 2.0 - 1.0, 1.0 - out.uv.y * 2.0, 0.0, 1.0);
    return out;
}
@fragment fn fs_main(v: VertexOutput) -> @location(0) vec4<f32> {
    var color = textureSample(image, image_sampler, v.uv);
    if options.x != 0u {
        let straight = color.rgb / max(color.a, 0.000001);
        let low = straight / 12.92;
        let high = pow((straight + vec3(0.055)) / 1.055, vec3(2.4));
        color = vec4(select(high, low, straight <= vec3(0.04045)) * color.a, color.a);
    }
    return color;
}
