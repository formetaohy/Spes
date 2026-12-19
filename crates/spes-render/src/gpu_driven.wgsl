struct Uniforms {
    viewport: vec2<f32>,
    scale: f32,
    count: u32,
    atlas_size: f32,
    image_atlas_size: f32,
    batch_count: u32,
    flags: u32,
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

struct Batch {
    first: u32,
    count: u32,
    pad0: u32,
    pad1: u32,
};

struct DrawArgs {
    vertex_count: u32,
    instance_count: u32,
    first_vertex: u32,
    first_instance: u32,
};

@group(0) @binding(0) var<uniform> uniforms: Uniforms;
@group(0) @binding(1) var<storage, read> instances: array<Instance>;
@group(0) @binding(2) var<storage, read_write> visible_indices: array<u32>;
@group(0) @binding(3) var<storage, read_write> block_ranks: array<u32>;
@group(0) @binding(4) var<storage, read_write> block_sums: array<u32>;
@group(0) @binding(5) var<storage, read_write> block_offsets: array<u32>;
@group(0) @binding(6) var<storage, read_write> draw_args: array<DrawArgs>;
@group(0) @binding(7) var<storage, read> batches: array<Batch>;
@group(0) @binding(8) var<storage, read_write> stats: array<atomic<u32>, 2>;

var<workgroup> scan: array<u32, 64>;

fn is_visible(index: u32) -> bool {
    if (index >= uniforms.count) {
        return false;
    }
    let instance = instances[index];
    if (instance.bounds.z <= 0.0 || instance.bounds.w <= 0.0) {
        return false;
    }
    let has_border = instance.border_widths.x > 0.0
        || instance.border_widths.y > 0.0
        || instance.border_widths.z > 0.0
        || instance.border_widths.w > 0.0;
    let border_visible = has_border
        && (instance.border_gradient != 0u
            || (instance.border_widths.x > 0.0 && instance.border_top.a > 0.0)
            || (instance.border_widths.y > 0.0 && instance.border_right.a > 0.0)
            || (instance.border_widths.z > 0.0 && instance.border_bottom.a > 0.0)
            || (instance.border_widths.w > 0.0 && instance.border_left.a > 0.0));
    if (instance.kind == 0u || instance.kind == 5u) {
        if (instance.gradient == 0u && instance.color.a <= 0.0 && !border_visible) {
            return false;
        }
    } else if (instance.color.a <= 0.0 && !border_visible) {
        return false;
    }
    let left = max(instance.bounds.x, instance.clip.x);
    let top = max(instance.bounds.y, instance.clip.y);
    let right = min(instance.bounds.x + instance.bounds.z, instance.clip.x + instance.clip.z);
    let bottom = min(instance.bounds.y + instance.bounds.w, instance.clip.y + instance.clip.w);
    return right > left && bottom > top;
}

@compute @workgroup_size(64)
fn cull(@builtin(workgroup_id) group: vec3<u32>, @builtin(local_invocation_id) local: vec3<u32>) {
    let lane = local.x;
    let index = group.x * 64u + lane;
    let visible = is_visible(index);
    if (visible && (uniforms.flags & 1u) != 0u) {
        atomicAdd(&stats[0], 1u);
    }
    scan[lane] = select(0u, 1u, visible);
    workgroupBarrier();
    var offset = 1u;
    loop {
        if (offset >= 64u) {
            break;
        }
        var value = 0u;
        if (lane >= offset) {
            value = scan[lane - offset];
        }
        workgroupBarrier();
        scan[lane] = scan[lane] + value;
        workgroupBarrier();
        offset = offset * 2u;
    }
    let rank = scan[lane] - select(0u, 1u, visible);
    if (index < uniforms.count) {
        block_ranks[index] = rank;
    }
    if (lane == 63u) {
        block_sums[group.x] = scan[lane];
    }
}

@compute @workgroup_size(1)
fn scan_blocks() {
    let block_count = (uniforms.count + 63u) / 64u;
    var total = 0u;
    var block = 0u;
    loop {
        if (block >= block_count) {
            break;
        }
        block_offsets[block] = total;
        total = total + block_sums[block];
        block = block + 1u;
    }
    block_offsets[block_count] = total;
}

@compute @workgroup_size(64)
fn batch_args(
    @builtin(workgroup_id) group: vec3<u32>,
    @builtin(local_invocation_id) local: vec3<u32>,
) {
    let index = group.x * 64u + local.x;
    if (index >= uniforms.batch_count) {
        return;
    }
    let batch = batches[index];
    let blocks = (uniforms.count + 63u) / 64u;
    var start = block_offsets[blocks];
    let start_position = batch.first;
    if (start_position < uniforms.count) {
        start = block_offsets[start_position / 64u] + block_ranks[start_position];
    }
    var end = block_offsets[blocks];
    let end_position = batch.first + batch.count;
    if (end_position < uniforms.count) {
        end = block_offsets[end_position / 64u] + block_ranks[end_position];
    }
    draw_args[index].vertex_count = 6u;
    draw_args[index].instance_count = end - start;
    draw_args[index].first_vertex = 0u;
    draw_args[index].first_instance = start;
    if ((uniforms.flags & 1u) != 0u) {
        atomicAdd(&stats[1], end - start);
    }
}

@compute @workgroup_size(64)
fn scatter(@builtin(workgroup_id) group: vec3<u32>, @builtin(local_invocation_id) local: vec3<u32>) {
    let index = group.x * 64u + local.x;
    if (is_visible(index)) {
        let slot = block_offsets[group.x] + block_ranks[index];
        visible_indices[slot] = index;
    }
}
