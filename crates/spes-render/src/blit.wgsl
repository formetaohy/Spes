@group(0) @binding(0) var source_texture: texture_2d<f32>;
@group(0) @binding(1) var tex_sampler: sampler;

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

fn encode_srgb(channel: f32) -> f32 {
    if (channel <= 0.0031308) {
        return channel * 12.92;
    }
    return 1.055 * pow(channel, 1.0 / 2.4) - 0.055;
}

@fragment
fn fs_main(input: VertexOut) -> @location(0) vec4<f32> {
    return textureSampleLevel(source_texture, tex_sampler, input.uv, 0.0);
}

@fragment
fn fs_encode(input: VertexOut) -> @location(0) vec4<f32> {
    let color = textureSampleLevel(source_texture, tex_sampler, input.uv, 0.0);
    return vec4<f32>(
        encode_srgb(color.r),
        encode_srgb(color.g),
        encode_srgb(color.b),
        color.a,
    );
}
