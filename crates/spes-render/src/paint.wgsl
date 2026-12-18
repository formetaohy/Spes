struct Uniforms {
    viewport: vec2<f32>,
    scale: f32,
    count: u32,
    atlas_size: f32,
    image_atlas_size: f32,
    pad0: f32,
    pad1: f32,
};

struct Instance {
    rect: vec4<f32>,
    shape: vec4<f32>,
    clip: vec4<f32>,
    radii: vec4<f32>,
    color: vec4<f32>,
    border_color: vec4<f32>,
    uv: vec4<f32>,
    params: vec4<f32>,
    border_width: f32,
    kind: u32,
    gradient: u32,
    flags: u32,
    clip_index: u32,
    page: u32,
    pad0: u32,
    pad1: u32,
};

struct ClipData {
    rect: vec4<f32>,
    radii: vec4<f32>,
    parent: u32,
    pad0: u32,
    pad1: u32,
    pad2: u32,
};

struct GradientInfo {
    first_stop: u32,
    stop_count: u32,
    angle: f32,
    kind: u32,
};

struct GradientStopData {
    position: f32,
    pad0: f32,
    pad1: f32,
    pad2: f32,
    color: vec4<f32>,
};

@group(0) @binding(0) var<uniform> uniforms: Uniforms;
@group(0) @binding(1) var<storage, read> instances: array<Instance>;
@group(0) @binding(2) var<storage, read> visible_indices: array<u32>;
@group(0) @binding(3) var atlas_texture: texture_2d_array<f32>;
@group(0) @binding(4) var atlas_sampler: sampler;
@group(0) @binding(5) var<storage, read> clips: array<ClipData>;
@group(0) @binding(6) var<storage, read> gradients: array<GradientInfo>;
@group(0) @binding(7) var<storage, read> gradient_stops: array<GradientStopData>;
@group(0) @binding(8) var image_texture: texture_2d<f32>;
@group(0) @binding(9) var image_sampler: sampler;

struct LayerUniforms {
    origin: vec2<f32>,
    size: vec2<f32>,
};

@group(0) @binding(10) var<uniform> layer: LayerUniforms;

struct VertexOut {
    @builtin(position) position: vec4<f32>,
    @location(0) @interpolate(flat) index: u32,
    @location(1) logical: vec2<f32>,
    @location(2) texture_uv: vec2<f32>,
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
    let physical = logical * uniforms.scale - layer.origin;
    var out: VertexOut;
    out.position = vec4<f32>(
        physical.x / layer.size.x * 2.0 - 1.0,
        1.0 - physical.y / layer.size.y * 2.0,
        0.0,
        1.0,
    );
    out.index = index;
    out.logical = logical;
    out.texture_uv = mix(instance.uv.xy, instance.uv.zw, corner);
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

fn shape_distance(logical: vec2<f32>, shape: vec4<f32>, radii_input: vec4<f32>) -> f32 {
    let center = shape.xy + shape.zw * 0.5;
    let half_size = shape.zw * 0.5;
    let limit = min(half_size.x, half_size.y);
    let radii = min(radii_input, vec4<f32>(limit, limit, limit, limit));
    return rounded_box_distance(logical - center, half_size, radii);
}

fn clip_coverage(clip_index: u32, logical: vec2<f32>) -> f32 {
    var coverage = 1.0;
    var current = clip_index;
    loop {
        if (current == 0xffffffffu) {
            break;
        }
        let clip = clips[current];
        let distance = shape_distance(logical, clip.rect, clip.radii);
        coverage = min(coverage, clamp(0.5 - distance * uniforms.scale, 0.0, 1.0));
        current = clip.parent;
    }
    return coverage;
}

fn erf_approx(value: f32) -> f32 {
    let sign = select(-1.0, 1.0, value >= 0.0);
    let x = abs(value);
    let t = 1.0 / (1.0 + 0.3275911 * x);
    let y = 1.0
        - (((((1.061405429 * t - 1.453152027) * t) + 1.421413741) * t - 0.284496736) * t
            + 0.254829592)
            * t
            * exp(-x * x);
    return sign * y;
}

fn gradient_color(index: u32, logical: vec2<f32>, shape: vec4<f32>) -> vec4<f32> {
    let info = gradients[index];
    let direction = vec2<f32>(sin(info.angle), -cos(info.angle));
    let center = shape.xy + shape.zw * 0.5;
    let span = abs(direction.x) * shape.z + abs(direction.y) * shape.w;
    let t = clamp(dot(logical - center, direction) / max(span, 0.0001) + 0.5, 0.0, 1.0);
    let first = gradient_stops[info.first_stop];
    if (info.stop_count <= 1u) {
        return first.color;
    }
    var previous = first;
    var step = 1u;
    loop {
        if (step >= info.stop_count) {
            break;
        }
        let current = gradient_stops[info.first_stop + step];
        if (t <= current.position) {
            let delta = current.position - previous.position;
            if (delta <= 0.000001) {
                return current.color;
            }
            let local = clamp((t - previous.position) / delta, 0.0, 1.0);
            return mix(previous.color, current.color, local);
        }
        previous = current;
        step = step + 1u;
    }
    return previous.color;
}

@fragment
fn fs_main(input: VertexOut) -> @location(0) vec4<f32> {
    let instance = instances[input.index];
    if (
        input.logical.x < instance.clip.x
        || input.logical.y < instance.clip.y
        || input.logical.x >= instance.clip.x + instance.clip.z
        || input.logical.y >= instance.clip.y + instance.clip.w
    ) {
        discard;
    }
    let clip_cov = clip_coverage(instance.clip_index, input.logical);
    if (clip_cov <= 0.0) {
        discard;
    }
    if (instance.kind == 1u) {
        let sample = textureSampleLevel(
            atlas_texture,
            atlas_sampler,
            input.texture_uv / uniforms.atlas_size,
            i32(instance.page),
            0.0,
        );
        if ((instance.flags & 1u) != 0u) {
            let alpha = sample.a * instance.color.a;
            return vec4<f32>(sample.rgb * instance.color.rgb * alpha, alpha) * clip_cov;
        }
        let alpha = sample.r * instance.color.a;
        return vec4<f32>(instance.color.rgb * alpha, alpha) * clip_cov;
    }
    if (instance.kind == 2u) {
        let distance = shape_distance(input.logical, instance.shape, instance.radii);
        let outer = clamp(0.5 - distance * uniforms.scale, 0.0, 1.0);
        if (outer <= 0.0) {
            discard;
        }
        let sample = textureSampleLevel(
            image_texture,
            image_sampler,
            input.texture_uv / uniforms.image_atlas_size,
            0.0,
        );
        let alpha = sample.a * instance.color.a;
        let surface = vec4<f32>(sample.rgb * instance.color.rgb * alpha, alpha);
        return surface * outer * clip_cov;
    }
    if (instance.kind == 3u) {
        let distance = shape_distance(input.logical, instance.shape, instance.radii);
        let sigma = instance.params.x * 0.5;
        var coverage = 0.0;
        if (sigma > 0.01) {
            coverage = 0.5
                * (1.0 - erf_approx(distance / (sigma * 1.41421356)));
        } else {
            coverage = clamp(0.5 - distance * uniforms.scale, 0.0, 1.0);
        }
        if (coverage <= 0.0) {
            discard;
        }
        let color = instance.color;
        return vec4<f32>(color.rgb * color.a, color.a) * coverage * clip_cov;
    }
    let distance = shape_distance(input.logical, instance.shape, instance.radii);
    let outer = clamp(0.5 - distance * uniforms.scale, 0.0, 1.0);
    if (outer <= 0.0) {
        discard;
    }
    var fill = instance.color;
    if (instance.gradient != 0u) {
        fill = gradient_color(instance.gradient - 1u, input.logical, instance.shape);
    }
    let fill_premultiplied = vec4<f32>(fill.rgb * fill.a, fill.a);
    var surface = fill_premultiplied;
    if (instance.border_width > 0.0) {
        let inner = clamp(0.5 - (distance + instance.border_width) * uniforms.scale, 0.0, 1.0);
        let border_premultiplied = vec4<f32>(
            instance.border_color.rgb * instance.border_color.a,
            instance.border_color.a,
        );
        surface = mix(border_premultiplied, fill_premultiplied, inner);
    }
    return surface * outer * clip_cov;
}
