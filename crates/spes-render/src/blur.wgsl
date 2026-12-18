struct Uniforms {
    physical_size: vec2<f32>,
    direction: vec2<f32>,
    source_origin: vec2<f32>,
    source_span: vec2<f32>,
    sigma: f32,
    pad0: f32,
    pad1: f32,
    pad2: f32,
};

@group(0) @binding(0) var<uniform> params: Uniforms;
@group(0) @binding(1) var source_texture: texture_2d<f32>;
@group(0) @binding(2) var tex_sampler: sampler;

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

@fragment
fn fs_main(input: VertexOut) -> @location(0) vec4<f32> {
    let sigma = max(params.sigma, 0.0001);
    let support = ceil(3.0 * sigma);
    let stride = max(1.0, support / 32.0);
    let tap_count = u32(ceil(support / stride));
    let base = params.source_origin + input.uv * params.source_span;
    let step_uv = params.direction * params.source_span * (stride / params.physical_size);
    let inverse = 1.0 / (2.0 * sigma * sigma);
    var total = textureSampleLevel(source_texture, tex_sampler, base, 0.0);
    var weight_sum = 1.0;
    var tap = 1u;
    loop {
        if (tap > tap_count) {
            break;
        }
        let distance = f32(tap) * stride;
        let weight = exp(-distance * distance * inverse);
        let delta = step_uv * f32(tap);
        total = total
            + (
                textureSampleLevel(source_texture, tex_sampler, base + delta, 0.0)
                + textureSampleLevel(source_texture, tex_sampler, base - delta, 0.0)
            )
                * weight;
        weight_sum = weight_sum + 2.0 * weight;
        tap = tap + 1u;
    }
    return total / weight_sum;
}
