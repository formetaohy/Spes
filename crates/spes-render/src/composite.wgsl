struct Uniforms {
    viewport: vec2<f32>,
    scale: f32,
    opacity: f32,
    clip_index: u32,
    blend_mode: u32,
    has_backdrop: u32,
    filter_flags: u32,
    backdrop_shape: vec4<f32>,
    backdrop_radii: vec4<f32>,
    backdrop_corner_shape: vec4<f32>,
    target_origin: vec2<f32>,
    target_size: vec2<f32>,
    layer_origin: vec2<f32>,
    layer_size: vec2<f32>,
    backdrop_origin: vec2<f32>,
    backdrop_size: vec2<f32>,
    blur_origin: vec2<f32>,
    blur_size: vec2<f32>,
    backdrop_inverse: vec4<f32>,
    backdrop_inverse_translate: vec4<f32>,
    layer_filter: array<vec4<f32>, 3>,
    backdrop_filter: array<vec4<f32>, 3>,
    mask_params: vec4<u32>,
    mask_inverse: vec4<f32>,
    mask_inverse_translate: vec4<f32>,
    mask_rect: vec4<f32>,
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

@group(0) @binding(0) var<uniform> params: Uniforms;
@group(0) @binding(1) var backdrop_texture: texture_2d<f32>;
@group(0) @binding(2) var layer_texture: texture_2d<f32>;
@group(0) @binding(3) var blurred_texture: texture_2d<f32>;
@group(0) @binding(4) var<storage, read> clips: array<ClipData>;
@group(0) @binding(5) var tex_sampler: sampler;
@group(0) @binding(6) var<storage, read> path_edges: array<PathEdge>;
@group(0) @binding(7) var<storage, read> gradients: array<GradientInfo>;
@group(0) @binding(8) var<storage, read> gradient_stops: array<GradientStopData>;

struct VertexOut {
    @builtin(position) position: vec4<f32>,
    @location(0) uv: vec2<f32>,
};

struct ShapeField {
    distance: f32,
    gradient: vec2<f32>,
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

fn apply_inverse(inverse: vec4<f32>, translate: vec4<f32>, point: vec2<f32>) -> vec2<f32> {
    return vec2<f32>(
        inverse.x * point.x + inverse.y * point.y + translate.x,
        inverse.z * point.x + inverse.w * point.y + translate.y,
    );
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

fn field_coverage(field: ShapeField, inverse: vec4<f32>) -> f32 {
    let world = vec2<f32>(
        inverse.x * field.gradient.x + inverse.z * field.gradient.y,
        inverse.y * field.gradient.x + inverse.w * field.gradient.y,
    );
    let magnitude = length(world);
    let world_distance = field.distance / max(magnitude, 0.000001);
    return clamp(0.5 - world_distance * params.scale, 0.0, 1.0);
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
        coverage = min(coverage, field_coverage(field, clip.inverse));
        current = clip.parent;
    }
    return coverage;
}

fn screen_blend(cb: f32, cs: f32) -> f32 {
    return cb + cs - cb * cs;
}

fn hard_light(cb: f32, cs: f32) -> f32 {
    if (cs <= 0.5) {
        return cb * (2.0 * cs);
    }
    return screen_blend(cb, 2.0 * cs - 1.0);
}

fn soft_light(cb: f32, cs: f32) -> f32 {
    if (cs <= 0.5) {
        return cb - (1.0 - 2.0 * cs) * cb * (1.0 - cb);
    }
    var d = cb;
    if (cb > 0.25) {
        d = sqrt(cb);
    } else {
        d = ((16.0 * cb - 12.0) * cb + 4.0) * cb;
    }
    return cb + (2.0 * cs - 1.0) * (d - cb);
}

fn blend_channel(mode: u32, cb: f32, cs: f32) -> f32 {
    if (mode == 1u) {
        return cb * cs;
    }
    if (mode == 2u) {
        return screen_blend(cb, cs);
    }
    if (mode == 3u) {
        return hard_light(cs, cb);
    }
    if (mode == 4u) {
        return min(cb, cs);
    }
    if (mode == 5u) {
        return max(cb, cs);
    }
    if (mode == 6u) {
        if (cb <= 0.0) {
            return 0.0;
        }
        if (cs >= 1.0) {
            return 1.0;
        }
        return min(1.0, cb / (1.0 - cs));
    }
    if (mode == 7u) {
        if (cb >= 1.0) {
            return 1.0;
        }
        if (cs <= 0.0) {
            return 0.0;
        }
        return 1.0 - min(1.0, (1.0 - cb) / cs);
    }
    if (mode == 8u) {
        return hard_light(cb, cs);
    }
    if (mode == 9u) {
        return soft_light(cb, cs);
    }
    if (mode == 10u) {
        return abs(cb - cs);
    }
    if (mode == 11u) {
        return cb + cs - 2.0 * cb * cs;
    }
    return cs;
}

fn lum(c: vec3<f32>) -> f32 {
    return dot(c, vec3<f32>(0.3, 0.59, 0.11));
}

fn clip_color(c: vec3<f32>) -> vec3<f32> {
    let l = lum(c);
    let n = min(min(c.r, c.g), c.b);
    let x = max(max(c.r, c.g), c.b);
    var color = c;
    if (n < 0.0 && l - n > 0.0) {
        color = l + ((color - l) * l) / (l - n);
    }
    if (x > 1.0 && x - l > 0.0) {
        color = l + ((color - l) * (1.0 - l)) / (x - l);
    }
    return color;
}

fn set_lum(c: vec3<f32>, l: f32) -> vec3<f32> {
    return clip_color(c + vec3<f32>(l - lum(c)));
}

fn sat(c: vec3<f32>) -> f32 {
    return max(max(c.r, c.g), c.b) - min(min(c.r, c.g), c.b);
}

fn set_sat(c: vec3<f32>, s: f32) -> vec3<f32> {
    let mn = min(min(c.r, c.g), c.b);
    let mx = max(max(c.r, c.g), c.b);
    if (mx <= mn) {
        return vec3<f32>(0.0);
    }
    return (c - vec3<f32>(mn)) * (s / (mx - mn));
}

fn blend_color(mode: u32, cb: vec3<f32>, cs: vec3<f32>) -> vec3<f32> {
    if (mode >= 12u) {
        if (mode == 12u) {
            return set_lum(set_sat(cs, sat(cb)), lum(cb));
        }
        if (mode == 13u) {
            return set_lum(set_sat(cb, sat(cs)), lum(cb));
        }
        if (mode == 14u) {
            return set_lum(cs, lum(cb));
        }
        return set_lum(cb, lum(cs));
    }
    return vec3<f32>(
        blend_channel(mode, cb.r, cs.r),
        blend_channel(mode, cb.g, cs.g),
        blend_channel(mode, cb.b, cs.b),
    );
}

fn composite(backdrop: vec4<f32>, source: vec4<f32>, mode: u32) -> vec4<f32> {
    if (mode == 0u) {
        return source + backdrop * (1.0 - source.a);
    }
    let source_alpha = source.a;
    if (source_alpha <= 0.0) {
        return backdrop;
    }
    if (backdrop.a <= 0.0) {
        return vec4<f32>(source.rgb, source_alpha);
    }
    let backdrop_alpha = backdrop.a;
    let cs = source.rgb / source_alpha;
    let cb = backdrop.rgb / backdrop_alpha;
    let blended = blend_color(mode, cb, cs);
    let color = source_alpha * (1.0 - backdrop_alpha) * cs
        + source_alpha * backdrop_alpha * blended
        + (1.0 - source_alpha) * backdrop.rgb;
    let alpha = source_alpha + backdrop_alpha * (1.0 - source_alpha);
    return vec4<f32>(color, alpha);
}

fn sample_bounded(
    texture: texture_2d<f32>,
    origin: vec2<f32>,
    size: vec2<f32>,
    global_physical: vec2<f32>,
) -> vec4<f32> {
    if (size.x <= 0.0 || size.y <= 0.0) {
        return vec4<f32>(0.0);
    }
    let uv = (global_physical - origin) / size;
    if (uv.x < 0.0 || uv.y < 0.0 || uv.x > 1.0 || uv.y > 1.0) {
        return vec4<f32>(0.0);
    }
    return textureSampleLevel(texture, tex_sampler, uv, 0.0);
}

fn srgb_encode(channel: f32) -> f32 {
    let magnitude = abs(channel);
    let encoded = select(
        12.92 * magnitude,
        1.055 * pow(magnitude, 1.0 / 2.4) - 0.055,
        magnitude > 0.0031308,
    );
    return encoded * select(-1.0, 1.0, channel >= 0.0);
}

fn srgb_decode(channel: f32) -> f32 {
    let magnitude = abs(channel);
    let decoded = select(
        magnitude / 12.92,
        pow((magnitude + 0.055) / 1.055, 2.4),
        magnitude > 0.04045,
    );
    return decoded * select(-1.0, 1.0, channel >= 0.0);
}

fn apply_filter(
    color: vec4<f32>,
    first: vec4<f32>,
    second: vec4<f32>,
    third: vec4<f32>,
) -> vec4<f32> {
    if (color.a <= 0.0) {
        return vec4<f32>(0.0);
    }
    let straight = color.rgb / color.a;
    let encoded = vec3<f32>(
        srgb_encode(straight.r),
        srgb_encode(straight.g),
        srgb_encode(straight.b),
    );
    let filtered = vec3<f32>(
        max(dot(first.xyz, encoded) + first.w, 0.0),
        max(dot(second.xyz, encoded) + second.w, 0.0),
        max(dot(third.xyz, encoded) + third.w, 0.0),
    );
    let linear = vec3<f32>(
        srgb_decode(filtered.r),
        srgb_decode(filtered.g),
        srgb_decode(filtered.b),
    );
    return vec4<f32>(linear * color.a, color.a);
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

fn mask_coverage(logical: vec2<f32>) -> f32 {
    let index = params.mask_params.x;
    if (index == 0u) {
        return 1.0;
    }
    let local = apply_inverse(
        params.mask_inverse,
        params.mask_inverse_translate,
        logical,
    );
    let sample = gradient_color(index - 1u, local, params.mask_rect);
    if (params.mask_params.y == 1u) {
        return sample.a * clamp(lum(sample.rgb), 0.0, 1.0);
    }
    return sample.a;
}

@fragment
fn fs_main(input: VertexOut) -> @location(0) vec4<f32> {
    let global_physical = params.target_origin + input.uv * params.target_size;
    let logical = global_physical / params.scale;
    let backdrop = sample_bounded(
        backdrop_texture,
        params.backdrop_origin,
        params.backdrop_size,
        global_physical,
    );
    let clip_cov = clip_coverage(params.clip_index, logical);
    var base = backdrop;
    if (params.has_backdrop != 0u) {
        var sampled = backdrop;
        if ((params.filter_flags & 4u) != 0u) {
            sampled = sample_bounded(
                blurred_texture,
                params.blur_origin,
                params.blur_size,
                global_physical,
            );
        }
        if ((params.filter_flags & 2u) != 0u) {
            sampled = apply_filter(
                sampled,
                params.backdrop_filter[0],
                params.backdrop_filter[1],
                params.backdrop_filter[2],
            );
        }
        let local = apply_inverse(
            params.backdrop_inverse,
            params.backdrop_inverse_translate,
            logical,
        );
        let field = shape_field(
            local,
            params.backdrop_shape,
            params.backdrop_radii,
            params.backdrop_corner_shape,
        );
        let shape_cov = field_coverage(field, params.backdrop_inverse);
        base = mix(backdrop, sampled, shape_cov * clip_cov);
    }
    var layer = sample_bounded(
        layer_texture,
        params.layer_origin,
        params.layer_size,
        global_physical,
    );
    if ((params.filter_flags & 1u) != 0u) {
        layer = apply_filter(
            layer,
            params.layer_filter[0],
            params.layer_filter[1],
            params.layer_filter[2],
        );
    }
    let mask = mask_coverage(logical);
    let source = layer * params.opacity * clip_cov * mask;
    return composite(base, source, params.blend_mode);
}
