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
    border_styles: u32,
    path_first: u32,
    path_count: u32,
    border_gradient: u32,
    pad0: u32,
    pad1: u32,
    pad2: u32,
    corner_shape: vec4<f32>,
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
    shape_kind: u32,
    path_first: u32,
    path_count: u32,
    corner_shape: vec4<f32>,
};

struct PathEdge {
    a: vec2<f32>,
    b: vec2<f32>,
};

struct GradientInfo {
    first_stop: u32,
    stop_count: u32,
    kind: u32,
    angle: f32,
    center: vec2<f32>,
    radius: f32,
    repeating: u32,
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
@group(0) @binding(11) var<storage, read> path_edges: array<PathEdge>;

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

fn box_field(point: vec2<f32>, half_size: vec2<f32>) -> ShapeField {
    let q = abs(point) - half_size;
    if (q.x > 0.0 && q.y > 0.0) {
        let gradient = normalize(vec2<f32>(
            select(-1.0, 1.0, point.x >= 0.0) * q.x,
            select(-1.0, 1.0, point.y >= 0.0) * q.y,
        ));
        return ShapeField(length(q), gradient);
    }
    if (q.x > q.y) {
        return ShapeField(
            q.x,
            vec2<f32>(select(-1.0, 1.0, point.x >= 0.0), 0.0),
        );
    }
    return ShapeField(q.y, vec2<f32>(0.0, select(-1.0, 1.0, point.y >= 0.0)));
}

fn shape_field(
    local: vec2<f32>,
    shape: vec4<f32>,
    radii_input: vec4<f32>,
    shapes: vec4<f32>,
) -> ShapeField {
    let center = shape.xy + shape.zw * 0.5;
    let half_size = shape.zw * 0.5;
    let limit = min(half_size.x, half_size.y);
    let radii = min(radii_input, vec4<f32>(limit, limit, limit, limit));
    let point = local - center;
    var radius = radii.x;
    var k = shapes.x;
    if (point.x > 0.0 && point.y < 0.0) {
        radius = radii.y;
        k = shapes.y;
    } else if (point.x > 0.0 && point.y >= 0.0) {
        radius = radii.z;
        k = shapes.z;
    } else if (point.x <= 0.0 && point.y >= 0.0) {
        radius = radii.w;
        k = shapes.w;
    }
    if (radius <= 0.0 || k >= 8.0) {
        return box_field(point, half_size);
    }
    let q = abs(point) - half_size + vec2<f32>(radius, radius);
    if (q.x <= 0.0 || q.y <= 0.0) {
        if (q.x > q.y) {
            return ShapeField(
                q.x - radius,
                vec2<f32>(select(-1.0, 1.0, point.x >= 0.0), 0.0),
            );
        }
        return ShapeField(
            q.y - radius,
            vec2<f32>(0.0, select(-1.0, 1.0, point.y >= 0.0)),
        );
    }
    if (k <= -8.0) {
        let distance = min(q.x, q.y);
        if (q.x < q.y) {
            return ShapeField(
                distance,
                vec2<f32>(select(-1.0, 1.0, point.x >= 0.0), 0.0),
            );
        }
        return ShapeField(
            distance,
            vec2<f32>(0.0, select(-1.0, 1.0, point.y >= 0.0)),
        );
    }
    if (abs(k - 1.0) <= 0.0001) {
        let distance = length(q) - radius;
        let gradient = normalize(vec2<f32>(
            select(-1.0, 1.0, point.x >= 0.0) * q.x,
            select(-1.0, 1.0, point.y >= 0.0) * q.y,
        ));
        return ShapeField(distance, gradient);
    }
    let u = q.x / radius;
    let v = q.y / radius;
    var signed_distance = 0.0;
    var alignment = vec2<f32>(0.0, 1.0);
    if (k >= 0.0) {
        if (u > 1.0 || v > 1.0) {
            return box_field(point, half_size);
        }
        let exponent = exp2(clamp(k, 0.0, 8.0));
        let value = pow(u, exponent) + pow(v, exponent) - 1.0;
        let derivative = exponent - 1.0;
        let gx = exponent * pow(max(u, 0.000001), derivative);
        let gy = exponent * pow(max(v, 0.000001), derivative);
        let magnitude = max(length(vec2<f32>(gx, gy)), 0.00001);
        signed_distance = value * radius / magnitude;
        alignment = normalize(vec2<f32>(
            select(-1.0, 1.0, point.x >= 0.0) * gx + 0.0000001,
            select(-1.0, 1.0, point.y >= 0.0) * gy + 0.0000001,
        ));
    } else {
        let exponent = exp2(clamp(-k, 0.0, 8.0));
        let a = 1.0 - min(u, 1.0);
        let b = 1.0 - min(v, 1.0);
        let value = 1.0 - pow(a, exponent) - pow(b, exponent);
        let derivative = exponent - 1.0;
        let gx = exponent * pow(max(a, 0.000001), derivative);
        let gy = exponent * pow(max(b, 0.000001), derivative);
        let magnitude = max(length(vec2<f32>(gx, gy)), 0.00001);
        signed_distance = value * radius / magnitude;
        alignment = normalize(vec2<f32>(
            select(-1.0, 1.0, point.x >= 0.0) * gx + 0.0000001,
            select(-1.0, 1.0, point.y >= 0.0) * gy + 0.0000001,
        ));
    }
    return ShapeField(signed_distance, alignment);
}

fn path_field(point: vec2<f32>, first: u32, count: u32, even_odd: bool) -> ShapeField {
    var winding = 0;
    var min_dist_sq = 1e20;
    var gradient = vec2<f32>(0.0, 1.0);
    for (var i = 0u; i < count; i = i + 1u) {
        let edge = path_edges[first + i];
        let a = edge.a;
        let b = edge.b;
        let ab = b - a;
        let ap = point - a;
        if (a.y <= point.y) {
            if (b.y > point.y && ab.x * ap.y - ab.y * ap.x > 0.0) {
                winding = winding + 1;
            }
        } else {
            if (b.y <= point.y && ab.x * ap.y - ab.y * ap.x < 0.0) {
                winding = winding - 1;
            }
        }
        let length_sq = dot(ab, ab);
        var t = 0.0;
        if (length_sq > 0.0000001) {
            t = clamp(dot(ap, ab) / length_sq, 0.0, 1.0);
        }
        let delta = point - (a + ab * t);
        let distance_sq = dot(delta, delta);
        if (distance_sq < min_dist_sq) {
            min_dist_sq = distance_sq;
            if (distance_sq > 0.0000000001) {
                gradient = delta / sqrt(distance_sq);
            } else if (length_sq > 0.0000001) {
                gradient = vec2<f32>(-ab.y, ab.x) / sqrt(length_sq);
            }
        }
    }
    let distance = sqrt(min_dist_sq);
    let inside = select(winding != 0, winding % 2 != 0, even_odd);
    return ShapeField(select(distance, -distance, inside), gradient);
}

fn border_side_width(widths: vec4<f32>, side: u32) -> f32 {
    if (side == 0u) {
        return widths.x;
    }
    if (side == 1u) {
        return widths.y;
    }
    if (side == 2u) {
        return widths.z;
    }
    return widths.w;
}

fn border_perimeter(local: vec2<f32>, shape: vec4<f32>, radii_input: vec4<f32>) -> f32 {
    let half_size = shape.zw * 0.5;
    let limit = min(half_size.x, half_size.y);
    let radii = min(radii_input, vec4<f32>(limit, limit, limit, limit));
    let x0 = shape.x;
    let y0 = shape.y;
    let x1 = shape.x + shape.z;
    let y1 = shape.y + shape.w;
    let quarter = 1.5707963267948966;
    let top_len = max(shape.z - radii.x - radii.y, 0.0);
    let right_len = max(shape.w - radii.y - radii.z, 0.0);
    let bottom_len = max(shape.z - radii.z - radii.w, 0.0);
    let left_len = max(shape.w - radii.w - radii.x, 0.0);
    let arc_tr = radii.y * quarter;
    let arc_br = radii.z * quarter;
    let arc_bl = radii.w * quarter;
    let arc_tl = radii.x * quarter;
    let total = top_len + arc_tr + right_len + arc_br + bottom_len + arc_bl + left_len + arc_tl;
    if (total <= 0.0001) {
        return 0.0;
    }
    if (local.x < x0 + radii.x && local.y < y0 + radii.x) {
        let corner = vec2<f32>(x0 + radii.x, y0 + radii.x);
        let delta = local - corner;
        let t = atan2(delta.x, -delta.y);
        let progress = clamp((t + quarter) / quarter, 0.0, 1.0);
        return total - arc_tl + progress * arc_tl;
    }
    if (local.x > x1 - radii.y && local.y < y0 + radii.y) {
        let corner = vec2<f32>(x1 - radii.y, y0 + radii.y);
        let delta = local - corner;
        let angle = atan2(delta.y, delta.x);
        let progress = clamp((angle + quarter) / quarter, 0.0, 1.0);
        return top_len + progress * arc_tr;
    }
    if (local.x > x1 - radii.z && local.y > y1 - radii.z) {
        let corner = vec2<f32>(x1 - radii.z, y1 - radii.z);
        let delta = local - corner;
        let angle = atan2(delta.y, delta.x);
        let progress = clamp(angle / quarter, 0.0, 1.0);
        return top_len + arc_tr + right_len + progress * arc_br;
    }
    if (local.x < x0 + radii.w && local.y > y1 - radii.w) {
        let corner = vec2<f32>(x0 + radii.w, y1 - radii.w);
        let delta = local - corner;
        let angle = atan2(delta.y, delta.x);
        let progress = clamp((angle - quarter) / quarter, 0.0, 1.0);
        return top_len + arc_tr + right_len + arc_br + bottom_len + progress * arc_bl;
    }
    let left_d = abs(local.x - x0);
    let right_d = abs(x1 - local.x);
    let top_d = abs(local.y - y0);
    let bottom_d = abs(y1 - local.y);
    let nearest = min(min(left_d, right_d), min(top_d, bottom_d));
    if (nearest == top_d) {
        return clamp(local.x - (x0 + radii.x), 0.0, top_len);
    }
    if (nearest == right_d) {
        return top_len + arc_tr + clamp(local.y - (y0 + radii.y), 0.0, right_len);
    }
    if (nearest == bottom_d) {
        return top_len
            + arc_tr
            + right_len
            + arc_br
            + clamp((x1 - radii.z) - local.x, 0.0, bottom_len);
    }
    return top_len
        + arc_tr
        + right_len
        + arc_br
        + bottom_len
        + arc_bl
        + clamp((y1 - radii.w) - local.y, 0.0, left_len);
}

fn border_pattern(
    perimeter: f32,
    across: f32,
    widths: vec4<f32>,
    styles: u32,
    side: u32,
    local_pixel: f32,
) -> f32 {
    let code = (styles >> (side * 2u)) & 3u;
    if (code == 0u) {
        return 1.0;
    }
    let width = max(border_side_width(widths, side), 0.0001);
    if (code == 1u) {
        let period = width * 4.0;
        let pos = perimeter - floor(perimeter / period) * period;
        let dash = width * 3.0;
        let signed = select(
            -min(pos - dash, period - pos),
            min(pos, dash - pos),
            pos < dash,
        );
        let aa = max(local_pixel, 0.0001) * 0.75;
        return clamp(signed / aa + 0.5, 0.0, 1.0);
    }
    let period = width * 2.0;
    let pos = perimeter - floor(perimeter / period) * period;
    let along = abs(pos - period * 0.5);
    let radial = length(vec2<f32>(along, across)) - width * 0.45;
    let aa = max(local_pixel, 0.0001) * 0.75;
    return clamp(0.5 - radial / aa, 0.0, 1.0);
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
        var field = shape_field(local, clip.rect, clip.radii, clip.corner_shape);
        if (clip.shape_kind >= 1u) {
            field = path_field(
                local,
                clip.path_first,
                clip.path_count,
                clip.shape_kind == 2u,
            );
        }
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
    if (info.repeating != 0u) {
        let last = gradient_stops[info.first_stop + info.stop_count - 1u];
        let period = last.position - first.position;
        if (period > 0.000001 && period < 0.999999) {
            let offset = t - first.position;
            t = first.position + (offset - floor(offset / period) * period);
        }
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
        var field = shape_field(local, instance.shape, instance.radii, instance.corner_shape);
        if (instance.path_count > 0u) {
            field = path_field(
                local,
                instance.path_first,
                instance.path_count,
                (instance.flags & 2u) != 0u,
            );
        }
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
        let field = shape_field(local, instance.shape, instance.radii, instance.corner_shape);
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
    if (instance.kind == 4u) {
        let clip_field = shape_field(local, instance.shape, instance.radii, instance.corner_shape);
        let inner_mask = field_coverage(clip_field, instance.inverse, 0.0);
        if (inner_mask <= 0.0) {
            discard;
        }
        let spread = instance.params.w;
        let hole_size = max(
            instance.shape.zw - vec2<f32>(spread * 2.0, spread * 2.0),
            vec2<f32>(0.0, 0.0),
        );
        let hole_shape = vec4<f32>(
            instance.shape.xy + instance.params.xy + vec2<f32>(spread, spread),
            hole_size.x,
            hole_size.y,
        );
        let hole_radii = max(instance.radii - vec4<f32>(spread), vec4<f32>(0.0));
        var hole_cov = 0.0;
        if (hole_size.x > 0.0 && hole_size.y > 0.0) {
            let hole_field = shape_field(local, hole_shape, hole_radii, instance.corner_shape);
            let sigma = instance.params.z * 0.5;
            if (sigma > 0.01) {
                hole_cov = 0.5
                    * (1.0
                        - erf_approx(hole_field.distance / (sigma * 1.41421356)));
            } else {
                hole_cov = field_coverage(hole_field, instance.inverse, 0.0);
            }
        }
        let coverage = inner_mask * clamp(1.0 - hole_cov, 0.0, 1.0);
        if (coverage <= 0.0) {
            discard;
        }
        let color = instance.color;
        return vec4<f32>(color.rgb * color.a, color.a) * coverage * clip_cov;
    }
    if (instance.kind == 5u) {
        let field = path_field(
            local,
            instance.path_first,
            instance.path_count,
            (instance.flags & 2u) != 0u,
        );
        let outer = field_coverage(field, instance.inverse, 0.0);
        if (outer <= 0.0) {
            discard;
        }
        var fill = instance.color;
        if (instance.gradient != 0u) {
            fill = gradient_color(instance.gradient - 1u, local, instance.shape);
        }
        let premultiplied = vec4<f32>(fill.rgb * fill.a, fill.a);
        return premultiplied * outer * clip_cov;
    }
    let field = shape_field(local, instance.shape, instance.radii, instance.corner_shape);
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
        let inner_field = shape_field(local, inner_shape, inner_radii, instance.corner_shape);
        var inner_cov = 0.0;
        if (inner_size.x > 0.0 && inner_size.y > 0.0) {
            inner_cov = field_coverage(inner_field, instance.inverse, 0.0);
        }
        var border_color = instance.border_top;
        var side = 0u;
        if (abs(inner_field.gradient.x) > abs(inner_field.gradient.y)) {
            if (inner_field.gradient.x >= 0.0) {
                border_color = instance.border_right;
                side = 1u;
            } else {
                border_color = instance.border_left;
                side = 3u;
            }
        } else if (inner_field.gradient.y >= 0.0) {
            border_color = instance.border_bottom;
            side = 2u;
        }
        if (instance.border_gradient != 0u) {
            border_color = gradient_color(instance.border_gradient - 1u, local, instance.shape);
        }
        let inverse = instance.inverse;
        let local_pixel = max(
            length(vec2<f32>(inverse.x, inverse.z)),
            length(vec2<f32>(inverse.y, inverse.w)),
        ) / max(uniforms.scale, 0.0001);
        let pattern = border_pattern(
            border_perimeter(local, instance.shape, instance.radii),
            (inner_field.distance + field.distance) * 0.5,
            widths,
            instance.border_styles,
            side,
            local_pixel,
        );
        let border_premultiplied = vec4<f32>(
            border_color.rgb * border_color.a,
            border_color.a,
        );
        let over_fill = border_premultiplied + fill_premultiplied * (1.0 - border_color.a);
        let border_weight = clamp(1.0 - inner_cov, 0.0, 1.0) * pattern;
        surface = mix(fill_premultiplied, over_fill, border_weight);
    }
    return surface * outer * clip_cov;
}
