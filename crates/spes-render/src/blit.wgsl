struct OutputUniforms {
    pq_scale: f32,
    hlg_scale: f32,
    pad0: f32,
    pad1: f32,
}

@group(0) @binding(0) var source_texture: texture_2d<f32>;
@group(0) @binding(1) var tex_sampler: sampler;
@group(0) @binding(2) var<uniform> output: OutputUniforms;

struct VertexOut {
    @builtin(position) position: vec4<f32>,
    @location(0) uv: vec2<f32>,
};

@vertex
fn vs_main(@builtin(vertex_index) vertex: u32) -> VertexOut {
    var positions = array<vec2<f32>, 3>(
        vec2<f32>(-1.0, -1.0),
        vec2<f32>(3.0, -1.0),
        vec2<f32>(-1.0, 3.0),
    );
    let position = positions[vertex];
    var out: VertexOut;
    out.position = vec4<f32>(position, 0.0, 1.0);
    out.uv = vec2<f32>((position.x + 1.0) * 0.5, (1.0 - position.y) * 0.5);
    return out;
}

fn sample(input: VertexOut) -> vec4<f32> {
    return textureSampleLevel(source_texture, tex_sampler, input.uv, 0.0);
}

fn srgb_oetf(channel: f32) -> f32 {
    let magnitude = abs(channel);
    let encoded = select(
        12.92 * magnitude,
        1.055 * pow(magnitude, 1.0 / 2.4) - 0.055,
        magnitude > 0.0031308,
    );
    return encoded * select(-1.0, 1.0, channel >= 0.0);
}

fn srgb_oetf_sdr(channel: f32) -> f32 {
    let value = clamp(channel, 0.0, 1.0);
    return select(
        12.92 * value,
        1.055 * pow(value, 1.0 / 2.4) - 0.055,
        value > 0.0031308,
    );
}

fn srgb_to_p3(color: vec3<f32>) -> vec3<f32> {
    return vec3<f32>(
        0.82246197 * color.r + 0.17753803 * color.g,
        0.03319420 * color.r + 0.96680580 * color.g,
        0.01708263 * color.r + 0.07239744 * color.g + 0.91051993 * color.b,
    );
}

fn srgb_to_bt2020(color: vec3<f32>) -> vec3<f32> {
    return vec3<f32>(
        0.62740390 * color.r + 0.32928304 * color.g + 0.04331307 * color.b,
        0.06909729 * color.r + 0.91954040 * color.g + 0.01136232 * color.b,
        0.01639144 * color.r + 0.08801331 * color.g + 0.89559525 * color.b,
    );
}

fn pq_oetf(normalized_nits: f32) -> f32 {
    let m1 = 2610.0 / 16384.0;
    let m2 = 2523.0 / 4096.0 * 128.0;
    let c1 = 3424.0 / 4096.0;
    let c2 = 2413.0 / 4096.0 * 32.0;
    let c3 = 2392.0 / 4096.0 * 32.0;
    let power = pow(clamp(normalized_nits, 0.0, 1.0), m1);
    return pow((c1 + c2 * power) / (1.0 + c3 * power), m2);
}

fn hlg_oetf(scene: f32) -> f32 {
    let value = clamp(scene, 0.0, 1.0);
    if (value <= 1.0 / 12.0) {
        return sqrt(3.0 * value);
    }
    let a = 0.17883277;
    let b = 0.28466892;
    let c = 0.55991073;
    return a * log(12.0 * value - b) + c;
}

fn encode_sdr_srgb(color: vec3<f32>) -> vec3<f32> {
    return vec3<f32>(
        srgb_oetf_sdr(color.r),
        srgb_oetf_sdr(color.g),
        srgb_oetf_sdr(color.b),
    );
}

fn encode_extended_srgb(color: vec3<f32>) -> vec3<f32> {
    return vec3<f32>(
        srgb_oetf(color.r),
        srgb_oetf(color.g),
        srgb_oetf(color.b),
    );
}

@fragment
fn fs_main(input: VertexOut) -> @location(0) vec4<f32> {
    return sample(input);
}

@fragment
fn fs_linear(input: VertexOut) -> @location(0) vec4<f32> {
    return sample(input);
}

@fragment
fn fs_srgb(input: VertexOut) -> @location(0) vec4<f32> {
    let color = sample(input);
    let rgb = encode_sdr_srgb(color.rgb);
    return vec4<f32>(rgb, color.a);
}

@fragment
fn fs_display_p3(input: VertexOut) -> @location(0) vec4<f32> {
    let color = sample(input);
    let rgb = encode_sdr_srgb(srgb_to_p3(color.rgb));
    return vec4<f32>(rgb, color.a);
}

@fragment
fn fs_extended_srgb(input: VertexOut) -> @location(0) vec4<f32> {
    let color = sample(input);
    let rgb = encode_extended_srgb(color.rgb);
    return vec4<f32>(rgb, color.a);
}

@fragment
fn fs_extended_display_p3(input: VertexOut) -> @location(0) vec4<f32> {
    let color = sample(input);
    let rgb = encode_extended_srgb(srgb_to_p3(color.rgb));
    return vec4<f32>(rgb, color.a);
}

@fragment
fn fs_bt2100_pq(input: VertexOut) -> @location(0) vec4<f32> {
    let color = sample(input);
    let bt2020 = max(srgb_to_bt2020(color.rgb), vec3<f32>(0.0)) * output.pq_scale;
    let rgb = vec3<f32>(
        pq_oetf(bt2020.r),
        pq_oetf(bt2020.g),
        pq_oetf(bt2020.b),
    );
    return vec4<f32>(rgb, color.a);
}

@fragment
fn fs_bt2100_hlg(input: VertexOut) -> @location(0) vec4<f32> {
    let color = sample(input);
    let bt2020 = max(srgb_to_bt2020(color.rgb), vec3<f32>(0.0)) * output.hlg_scale;
    let rgb = vec3<f32>(
        hlg_oetf(bt2020.r),
        hlg_oetf(bt2020.g),
        hlg_oetf(bt2020.b),
    );
    return vec4<f32>(rgb, color.a);
}
