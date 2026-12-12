// Each pass reads exactly one previous mip and writes the next RGBA8 mip.
// Color textureLoad decodes sRGB; the sRGB attachment encodes once. Material
// shader's explicit final-target sRGB encoder MUST NOT be used here.
@group(0) @binding(0) var source_tex: texture_2d<f32>;

@vertex
fn vs_mip(@builtin(vertex_index) index: u32) -> @builtin(position) vec4<f32> {
    let positions = array<vec2<f32>, 3>(
        vec2<f32>(-1.0, -1.0), vec2<f32>(3.0, -1.0), vec2<f32>(-1.0, 3.0));
    return vec4<f32>(positions[index], 0.0, 1.0);
}

fn load_footprint(position: vec4<f32>) -> array<vec4<f32>, 4> {
    let start = vec2<i32>(position.xy) * 2;
    let last = vec2<i32>(textureDimensions(source_tex, 0)) - vec2<i32>(1);
    // Floor-halved odd tails are intentionally discarded (locked core parity).
    // A one-texel axis duplicates samples; alpha is still divided by FOUR.
    return array<vec4<f32>, 4>(
        textureLoad(source_tex, min(start, last), 0),
        textureLoad(source_tex, min(start + vec2<i32>(1, 0), last), 0),
        textureLoad(source_tex, min(start + vec2<i32>(0, 1), last), 0),
        textureLoad(source_tex, min(start + vec2<i32>(1, 1), last), 0));
}

@fragment
fn fs_color(@builtin(position) position: vec4<f32>) -> @location(0) vec4<f32> {
    let samples = load_footprint(position);
    var weighted = vec3<f32>(0.0);
    var alpha_sum = 0u;
    for (var i = 0u; i < 4u; i += 1u) {
        let a = u32(floor(samples[i].a * 255.0 + 0.5));
        weighted += samples[i].rgb * f32(a);
        alpha_sum += a;
    }
    if alpha_sum == 0u { return vec4<f32>(0.0); }
    // Color remains alpha-weighted LINEAR RGB; sRGB attachment encodes once.
    // Quantize alpha with exact integer half-up, not a float quotient.
    let alpha = f32((alpha_sum + 2u) / 4u) / 255.0;
    return vec4<f32>(weighted / f32(alpha_sum), alpha);
}

@fragment
fn fs_data(@builtin(position) position: vec4<f32>) -> @location(0) vec4<f32> {
    let samples = load_footprint(position);
    var weighted = vec3<u32>(0u);
    var alpha_sum = 0u;
    for (var i = 0u; i < 4u; i += 1u) {
        // Recover exact UNORM8 bytes; the +/-0.5 margin here is much larger
        // than texture-load/conversion error. All subsequent math is u32.
        let bytes = vec4<u32>(floor(samples[i] * 255.0 + vec4<f32>(0.5)));
        weighted += bytes.rgb * bytes.a;
        alpha_sum += bytes.a;
    }
    if alpha_sum == 0u { return vec4<f32>(0.0); }
    // Do NOT use floor(float(N)/float(A)+0.5). DX12 float division can
    // approach a half-byte from below: 130050/1020 = 127.5 -> 127 instead
    // of 128. Exact integer half-up is floor((2*N+A)/(2*A)). Bounds:
    // A <= 1020, N <= 260100, 2*N+A <= 521220: no u32 overflow.
    let rgb = (weighted * 2u + vec3<u32>(alpha_sum)) / vec3<u32>(alpha_sum * 2u);
    let alpha = (alpha_sum + 2u) / 4u;
    // Each pass stores QUANTIZED straight-alpha RGBA8 before the next pass.
    // No normal renormalization/Y flip, mask threshold, coverage correction,
    // or premultiplication. Final float normalization is far from half-byte
    // store boundaries and cannot change the chosen integer byte.
    return vec4<f32>(vec3<f32>(rgb), f32(alpha)) / 255.0;
}
