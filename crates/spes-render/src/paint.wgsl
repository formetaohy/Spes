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
    border_top: vec4<f32>,
    border_right: vec4<f32>,
    border_bottom: vec4<f32>,
    border_left: vec4<f32>,
    uv: vec4<f32>,
    params: vec4<f32>,
    border_widths: vec4<f32>,
    kind: u32,
    gradient: u32,
    flags: u32,
    clip_index: u32,
    page: u32,
    pad0: u32,
    pad1: u32,
    pad2: u32,
    bounds: vec4<f32>,
    transform: vec4<f32>,
    translate: vec4<f32>,
    inverse: vec4<f32>,
    inverse_translate: vec4<f32>,
};

struct ClipData {
    rect: vec4<f32>,
    radii: vec4<f32>,
    inverse: vec4<f32>,
    inverse_translate: vec4<f32>,
    parent: u32,
    pad0: u32,
    pad1: u32,
    pad2: u32,
};

struct GradientInfo {
    first_stop: u32,
    stop_count: u32,
    kind: u32,
    angle: f32,
    center: vec2<f32>,
    radius: f32,
    pad: u32,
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

struct ShapeField {
    distance: f32,
    gradient: vec2<f32>,
};

var<private> CORNERS: array<vec2<f32>, 6> = array<vec2<f32>, 6>(
    vec2<f32>(0.0, 0.0),
    vec2<f32>(1.0, 0.0),
    vec2<f32>(0.0, 1.0),
    vec2<f32>(1.0, 0.0),
    vec2<f32>(1.0, 1.0),
    vec2<f32>(0.0, 1.0),
);

fn apply_forward(transform: vec4<f32>, translate: vec4<f32>, point: vec2<f32>) -> vec2<f32> {
    return vec2<f32>(
        transform.x * point.x + transform.y * point.y + translate.x,
        transform.z * point.x + transform.w * point.y + translate.y,
    );
}

fn apply_inverse(inverse: vec4<f32>, translate: vec4<f32>, point: vec2<f32>) -> vec2<f32> {
    return vec2<f32>(
        inverse.x * point.x + inverse.y * point.y + translate.x,
        inverse.z * point.x + inverse.w * point.y + translate.y,
    );
}

@vertex
fn vs_main(@builtin(vertex_index) vertex: u32, @builtin(instance_index) instance_index: u32) -> VertexOut {
    let index = visible_indices[instance_index];
    let instance = instances[index];
    let corner = CORNERS[vertex];
    let local = instance.rect.xy + corner * instance.rect.zw;
    let logical = apply_forward(instance.transform, instance.translate, local);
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

fn shape_field(local: vec2<f32>, shape: vec4<f32>, radii_input: vec4<f32>) -> ShapeField {
    let center = shape.xy + shape.zw * 0.5;
    let half_size = shape.zw * 0.5;
    let limit = min(half_size.x, half_size.y);
    let radii = min(radii_input, vec4<f32>(limit, limit, limit, limit));
    let point = local - center;
    var radius = radii.x;
    if (point.x > 0.0 && point.y < 0.0) {
        radius = radii.y;
    } else if (point.x > 0.0 && point.y >= 0.0) {
        radius = radii.z;
    } else if (point.x <= 0.0 && point.y >= 0.0) {
        radius = radii.w;
    }
    let q = abs(point) - half_size + vec2<f32>(radius, radius);
    var distance = 0.0;
    var gradient = vec2<f32>(0.0, 1.0);
    if (q.x > 0.0 && q.y > 0.0) {
        distance = length(q) - radius;
        gradient = normalize(vec2<f32>(
            select(-1.0, 1.0, point.x >= 0.0) * q.x,
            select(-1.0, 1.0, point.y >= 0.0) * q.y,
        ));
    } else if (q.x > q.y) {
        distance = q.x - radius;
        gradient = vec2<f32>(select(-1.0, 1.0, point.x >= 0.0), 0.0);
    } else {
        distance = q.y - radius;
        gradient = vec2<f32>(0.0, select(-1.0, 1.0, point.y >= 0.0));
    }
    return ShapeField(distance, gradient);
}

fn world_gradient(gradient: vec2<f32>, inverse: vec4<f32>) -> vec2<f32> {
    return vec2<f32>(
        inverse.x * gradient.x + inverse.z * gradient.y,
        inverse.y * gradient.x + inverse.w * gradient.y,
    );
}

fn field_coverage(field: ShapeField, inverse: vec4<f32>, offset: f32) -> f32 {
    let magnitude = length(world_gradient(field.gradient, inverse));
    let world_distance = (field.distance + offset) / max(magnitude, 0.000001);
    return clamp(0.5 - world_distance * uniforms.scale, 0.0, 1.0);
}

fn clip_coverage(clip_index: u32, logical: vec2<f32>) -> f32 {
    var coverage = 1.0;
    var current = clip_index;
    loop {
        if (current == 0xffffffffu) {
            break;
        }
        let clip = clips[current];
        let local = apply_inverse(clip.inverse, clip.inverse_translate, logical);
        let field = shape_field(local, clip.rect, clip.radii);
        coverage = min(coverage, field_coverage(field, clip.inverse, 0.0));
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

fn gradient_color(index: u32, local: vec2<f32>, shape: vec4<f32>) -> vec4<f32> {
    let info = gradients[index];
    let center = shape.xy + shape.zw * info.center;
    var t = 0.0;
    if (info.kind == 1u) {
        let extent = max(min(shape.z, shape.w) * info.radius, 0.0001);
        t = clamp(length(local - center) / extent, 0.0, 1.0);
    } else if (info.kind == 2u) {
        let delta = local - center;
        let turn = atan2(delta.x, -delta.y) / 6.283185307179586;
        let start = info.angle / 6.283185307179586;
        t = fract(turn - start);
    } else {
        let direction = vec2<f32>(sin(info.angle), -cos(info.angle));
        let span = abs(direction.x) * shape.z + abs(direction.y) * shape.w;
        t = clamp(dot(local - center, direction) / max(span, 0.0001) + 0.5, 0.0, 1.0);
    }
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
            let local_t = clamp((t - previous.position) / delta, 0.0, 1.0);
            return mix(previous.color, current.color, local_t);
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
    let local = apply_inverse(instance.inverse, instance.inverse_translate, input.logical);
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
        let field = shape_field(local, instance.shape, instance.radii);
        let outer = field_coverage(field, instance.inverse, 0.0);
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
        let field = shape_field(local, instance.shape, instance.radii);
        let sigma = instance.params.x * 0.5;
        var coverage = 0.0;
        if (sigma > 0.01) {
            coverage = 0.5
                * (1.0 - erf_approx(field.distance / (sigma * 1.41421356)));
        } else {
            coverage = field_coverage(field, instance.inverse, 0.0);
        }
        if (coverage <= 0.0) {
            discard;
        }
        let color = instance.color;
        return vec4<f32>(color.rgb * color.a, color.a) * coverage * clip_cov;
    }
    let field = shape_field(local, instance.shape, instance.radii);
    let outer = field_coverage(field, instance.inverse, 0.0);
    if (outer <= 0.0) {
        discard;
    }
    var fill = instance.color;
    if (instance.gradient != 0u) {
        fill = gradient_color(instance.gradient - 1u, local, instance.shape);
    }
    let fill_premultiplied = vec4<f32>(fill.rgb * fill.a, fill.a);
    var surface = fill_premultiplied;
    let widths = instance.border_widths;
    if (widths.x > 0.0 || widths.y > 0.0 || widths.z > 0.0 || widths.w > 0.0) {
        let inner_size = vec2<f32>(
            max(instance.shape.z - widths.y - widths.w, 0.0),
            max(instance.shape.w - widths.x - widths.z, 0.0),
        );
        let inner_shape = vec4<f32>(
            instance.shape.x + widths.w,
            instance.shape.y + widths.x,
            inner_size.x,
            inner_size.y,
        );
        let inner_radii = vec4<f32>(
            max(instance.radii.x - max(widths.x, widths.w), 0.0),
            max(instance.radii.y - max(widths.x, widths.y), 0.0),
            max(instance.radii.z - max(widths.z, widths.y), 0.0),
            max(instance.radii.w - max(widths.z, widths.w), 0.0),
        );
        let inner_field = shape_field(local, inner_shape, inner_radii);
        var inner_cov = 0.0;
        if (inner_size.x > 0.0 && inner_size.y > 0.0) {
            inner_cov = field_coverage(inner_field, instance.inverse, 0.0);
        }
        var border_color = instance.border_top;
        if (abs(inner_field.gradient.x) > abs(inner_field.gradient.y)) {
            if (inner_field.gradient.x >= 0.0) {
                border_color = instance.border_right;
            } else {
                border_color = instance.border_left;
            }
        } else if (inner_field.gradient.y >= 0.0) {
            border_color = instance.border_bottom;
        }
        let border_premultiplied = vec4<f32>(
            border_color.rgb * border_color.a,
            border_color.a,
        );
        let over_fill = border_premultiplied + fill_premultiplied * (1.0 - border_color.a);
        surface = mix(fill_premultiplied, over_fill, clamp(1.0 - inner_cov, 0.0, 1.0));
    }
    return surface * outer * clip_cov;
}
