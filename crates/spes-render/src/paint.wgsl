struct Uniforms {
    viewport: vec2<f32>,
    scale: f32,
    count: u32,
    atlas_size: f32,
    pad0: f32,
    pad1: f32,
    pad2: f32,
};

struct Instance {
    rect: vec4<f32>,
    clip: vec4<f32>,
    radii: vec4<f32>,
    color: vec4<f32>,
    color2: vec4<f32>,
    border_color: vec4<f32>,
    uv: vec4<f32>,
    border_width: f32,
    kind: u32,
    gradient: u32,
    flags: u32,
};

@group(0) @binding(0) var<uniform> uniforms: Uniforms;
@group(0) @binding(1) var<storage, read> instances: array<Instance>;
@group(0) @binding(2) var<storage, read> visible_indices: array<u32>;
@group(0) @binding(3) var atlas_texture: texture_2d<f32>;
@group(0) @binding(4) var atlas_sampler: sampler;

struct VertexOut {
    @builtin(position) position: vec4<f32>,
    @location(0) @interpolate(flat) rect: vec4<f32>,
    @location(1) @interpolate(flat) clip: vec4<f32>,
    @location(2) @interpolate(flat) radii: vec4<f32>,
    @location(3) @interpolate(flat) color: vec4<f32>,
    @location(4) @interpolate(flat) color2: vec4<f32>,
    @location(5) @interpolate(flat) border_color: vec4<f32>,
    @location(6) logical: vec2<f32>,
    @location(7) texture_uv: vec2<f32>,
    @location(8) @interpolate(flat) border_width: f32,
    @location(9) @interpolate(flat) kind: u32,
    @location(10) @interpolate(flat) gradient: u32,
    @location(11) @interpolate(flat) flags: u32,
};

var<private> CORNERS: array<vec2<f32>, 6> = array<vec2<f32>, 6>(
    vec2<f32>(0.0, 0.0),
    vec2<f32>(1.0, 0.0),
    vec2<f32>(0.0, 1.0),
    vec2<f32>(1.0, 0.0),
    vec2<f32>(1.0, 1.0),
    vec2<f32>(0.0, 1.0),
);

@vertex
fn vs_main(@builtin(vertex_index) vertex: u32, @builtin(instance_index) instance_index: u32) -> VertexOut {
    let index = visible_indices[instance_index];
    let instance = instances[index];
    let corner = CORNERS[vertex];
    let logical = instance.rect.xy + corner * instance.rect.zw;
    let physical = logical * uniforms.scale;
    let viewport = uniforms.viewport * uniforms.scale;
    var out: VertexOut;
    out.position = vec4<f32>(
        physical.x / viewport.x * 2.0 - 1.0,
        1.0 - physical.y / viewport.y * 2.0,
        0.0,
        1.0,
    );
    out.rect = instance.rect;
    out.clip = instance.clip;
    out.radii = instance.radii;
    out.color = instance.color;
    out.color2 = instance.color2;
    out.border_color = instance.border_color;
    out.logical = logical;
    out.texture_uv = mix(instance.uv.xy, instance.uv.zw, corner);
    out.border_width = instance.border_width;
    out.kind = instance.kind;
    out.gradient = instance.gradient;
    out.flags = instance.flags;
    return out;
}

fn rounded_box_distance(point: vec2<f32>, half_size: vec2<f32>, radii: vec4<f32>) -> f32 {
    var radius = radii.x;
    if (point.x > 0.0 && point.y < 0.0) {
        radius = radii.y;
    } else if (point.x > 0.0 && point.y >= 0.0) {
        radius = radii.z;
    } else if (point.x <= 0.0 && point.y >= 0.0) {
        radius = radii.w;
    }
    let q = abs(point) - half_size + vec2<f32>(radius, radius);
    return min(max(q.x, q.y), 0.0) + length(max(q, vec2<f32>(0.0, 0.0))) - radius;
}

@fragment
fn fs_main(input: VertexOut) -> @location(0) vec4<f32> {
    if (
        input.logical.x < input.clip.x
        || input.logical.y < input.clip.y
        || input.logical.x >= input.clip.x + input.clip.z
        || input.logical.y >= input.clip.y + input.clip.w
    ) {
        discard;
    }
    if (input.kind == 1u) {
        let sample = textureSampleLevel(
            atlas_texture,
            atlas_sampler,
            input.texture_uv / uniforms.atlas_size,
            0.0,
        );
        if ((input.flags & 1u) != 0u) {
            let alpha = sample.a * input.color.a;
            return vec4<f32>(sample.rgb * input.color.rgb * alpha, alpha);
        }
        let alpha = sample.r * input.color.a;
        return vec4<f32>(input.color.rgb * alpha, alpha);
    }
    let center = input.rect.xy + input.rect.zw * 0.5;
    let half_size = input.rect.zw * 0.5;
    let point = input.logical - center;
    let limit = min(half_size.x, half_size.y);
    let radii = min(input.radii, vec4<f32>(limit, limit, limit, limit));
    let distance = rounded_box_distance(point, half_size, radii);
    let outer = clamp(0.5 - distance * uniforms.scale, 0.0, 1.0);
    if (outer <= 0.0) {
        discard;
    }
    var fill = input.color;
    if (input.gradient == 1u) {
        let t = clamp((input.logical.y - input.rect.y) / input.rect.w, 0.0, 1.0);
        fill = mix(input.color, input.color2, t);
    } else if (input.gradient == 2u) {
        let t = clamp((input.logical.x - input.rect.x) / input.rect.z, 0.0, 1.0);
        fill = mix(input.color, input.color2, t);
    }
    let fill_premultiplied = vec4<f32>(fill.rgb * fill.a, fill.a);
    var surface = fill_premultiplied;
    if (input.border_width > 0.0) {
        let inner = clamp(0.5 - (distance + input.border_width) * uniforms.scale, 0.0, 1.0);
        let border_premultiplied = vec4<f32>(
            input.border_color.rgb * input.border_color.a,
            input.border_color.a,
        );
        surface = mix(border_premultiplied, fill_premultiplied, inner);
    }
    return surface * outer;
}
