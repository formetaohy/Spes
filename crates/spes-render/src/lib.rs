mod diagnostics;
mod pool;
mod target;

pub use diagnostics::{
    CapturedFrame, FrameBudget, FrameMarker, FrameStage, FrameTiming, RenderDiagnosticsConfig,
};
pub use target::{OFFSCREEN_FORMAT, Offscreen, RenderTarget, supports_output};

use bytemuck::{Pod, Zeroable};
use pool::{LAYER_FORMAT, PooledTexture, TexturePool};
use spes_color::ColorSpace;
use spes_document::BlendMode;
use spes_geometry::{Rect, Size};
use spes_gpu::GpuDevice;
use spes_image::ImageAtlas;
use spes_paint::{
    Backdrop, ClipData, GradientInfo, GradientStopData, Instance, KIND_IMAGE, LayerItem, MaskLayer,
    Scene,
};
use spes_text::GlyphAtlas;
use std::collections::{HashMap, VecDeque};
use std::mem::size_of;
use std::num::NonZeroU64;
use std::sync::mpsc::{Receiver, TryRecvError, channel};
use std::time::Instant;
use wgpu::{
    BindGroup, BindGroupDescriptor, BindGroupEntry, BindGroupLayout, BindGroupLayoutDescriptor,
    BindGroupLayoutEntry, BindingResource, BindingType, BlendComponent, BlendFactor,
    BlendOperation, BlendState, Buffer, BufferAsyncError, BufferBinding, BufferBindingType,
    BufferDescriptor, BufferUsages, ColorTargetState, ColorWrites, CommandEncoder,
    CommandEncoderDescriptor, ComputePassDescriptor, ComputePipeline, ComputePipelineDescriptor,
    Device, Extent3d, FragmentState, LoadOp, MapMode, MultisampleState, Operations, Origin3d,
    PipelineLayout, PipelineLayoutDescriptor, PollType, PrimitiveState, PrimitiveTopology,
    QuerySet, QuerySetDescriptor, QueryType, RenderPassColorAttachment, RenderPassDescriptor,
    RenderPipeline, RenderPipelineDescriptor, SamplerBindingType, SamplerDescriptor,
    ShaderModuleDescriptor, ShaderSource, ShaderStages, StoreOp, TextureAspect, TextureDescriptor,
    TextureDimension, TextureFormat, TextureSampleType, TextureUsages, TextureView,
    TextureViewDescriptor, TextureViewDimension, VertexState,
};

const INITIAL_CAPACITY: usize = 256;
const INITIAL_CLIPS: usize = 64;
const INITIAL_PATHS: usize = 512;
const INITIAL_GRADIENTS: usize = 32;
const INITIAL_STOPS: usize = 128;
const INITIAL_BATCHES: usize = 32;
const WORKGROUP_SIZE: u32 = 64;
const UNIFORM_SLOT: usize = 512;
const INITIAL_COMPOSITE_SLOTS: usize = 16;
const INITIAL_BLUR_SLOTS: usize = 64;
const GPU_READBACK_SLOTS: usize = 3;
const STATS_BUFFER_BYTES: usize = 32;
const TIMESTAMP_QUERY_COUNT: u32 = 4;
const TIMESTAMP_BYTES: usize = 32;
const READBACK_BYTES: usize = 64;

const PREMULTIPLIED: BlendState = BlendState {
    color: BlendComponent {
        src_factor: BlendFactor::One,
        dst_factor: BlendFactor::OneMinusSrcAlpha,
        operation: BlendOperation::Add,
    },
    alpha: BlendComponent {
        src_factor: BlendFactor::One,
        dst_factor: BlendFactor::OneMinusSrcAlpha,
        operation: BlendOperation::Add,
    },
};

#[repr(C)]
#[derive(Clone, Copy, Pod, Zeroable)]
struct Uniforms {
    viewport: [f32; 2],
    scale: f32,
    count: u32,
    atlas_size: f32,
    image_atlas_size: f32,
    batch_count: u32,
    flags: u32,
}

#[repr(C)]
#[derive(Clone, Copy, Pod, Zeroable)]
struct LayerUniforms {
    origin: [f32; 2],
    size: [f32; 2],
}

#[repr(C)]
#[derive(Clone, Copy, Pod, Zeroable)]
struct CompositeUniforms {
    viewport: [f32; 2],
    scale: f32,
    opacity: f32,
    clip_index: u32,
    blend_mode: u32,
    has_backdrop: u32,
    filter_flags: u32,
    backdrop_shape: [f32; 4],
    backdrop_radii: [f32; 4],
    backdrop_corner_shape: [f32; 4],
    target_origin: [f32; 2],
    target_size: [f32; 2],
    layer_origin: [f32; 2],
    layer_size: [f32; 2],
    backdrop_origin: [f32; 2],
    backdrop_size: [f32; 2],
    blur_origin: [f32; 2],
    blur_size: [f32; 2],
    backdrop_inverse: [f32; 4],
    backdrop_inverse_translate: [f32; 4],
    layer_filter: [[f32; 4]; 3],
    backdrop_filter: [[f32; 4]; 3],
    mask_params: [u32; 4],
    mask_inverse: [f32; 4],
    mask_inverse_translate: [f32; 4],
    mask_rect: [f32; 4],
}

const _: () = assert!(size_of::<CompositeUniforms>() <= UNIFORM_SLOT);

#[repr(C)]
#[derive(Clone, Copy, Pod, Zeroable)]
struct BlurUniforms {
    target_origin: [f32; 2],
    target_size: [f32; 2],
    source_origin: [f32; 2],
    source_size: [f32; 2],
    direction: [f32; 2],
    sigma: f32,
    pad: [f32; 3],
}

#[repr(C)]
#[derive(Clone, Copy, Pod, Zeroable)]
struct BlitUniforms {
    pq_scale: f32,
    hlg_scale: f32,
    pad: [f32; 2],
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
struct BlitKey {
    format: TextureFormat,
    color_space: ColorSpace,
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct GpuStats {
    pub visible_instances: u32,
    pub drawn_instances: u32,
    pub compute_nanos: u64,
    pub layer_nanos: u64,
    pub present_nanos: u64,
    pub total_nanos: u64,
    pub timestamp_valid: bool,
}

#[derive(Clone, Debug, Default, PartialEq)]
pub struct FrameStats {
    pub instances: usize,
    pub batches: usize,
    pub layers: usize,
    pub active_layers: usize,
    pub draw_calls: usize,
    pub composite_passes: usize,
    pub blur_passes: usize,
    pub layer_pixels: u64,
    pub composite_pixels: u64,
    pub blur_pixels: u64,
    pub cpu_encode_nanos: u64,
    pub frame_nanos: u64,
    pub smoothed_frame_nanos: f64,
    pub gpu: GpuStats,
    pub markers: Vec<FrameMarker>,
    pub budget: Option<FrameBudget>,
    pub diagnostics: bool,
}

struct ReadbackSlot {
    readback: Buffer,
    resolve: Option<Buffer>,
    query_set: Option<QuerySet>,
    receiver: Option<Receiver<Result<(), BufferAsyncError>>>,
    timestamp_period: f32,
    has_timestamps: bool,
}

struct FrameCapturePlan {
    texture: wgpu::Texture,
    view: TextureView,
    buffer: Buffer,
    bytes_per_row: u32,
    bytes_per_pixel: u32,
}

struct CaptureSlot {
    buffer: Buffer,
    _texture: wgpu::Texture,
    receiver: Receiver<Result<(), BufferAsyncError>>,
    width: u32,
    height: u32,
    format: TextureFormat,
    bytes_per_row: u32,
    bytes_per_pixel: u32,
}

struct DiagnosticsState {
    config: RenderDiagnosticsConfig,
    readback_free: Vec<ReadbackSlot>,
    readback_pending: VecDeque<ReadbackSlot>,
    capture_requested: bool,
    capture_pending: Option<CaptureSlot>,
    capture_done: Option<CapturedFrame>,
    dropped_frames: u32,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
struct Capacities {
    instances: usize,
    clips: usize,
    paths: usize,
    gradients: usize,
    stops: usize,
    batches: usize,
}

impl Capacities {
    fn initial() -> Self {
        Self {
            instances: INITIAL_CAPACITY,
            clips: INITIAL_CLIPS,
            paths: INITIAL_PATHS,
            gradients: INITIAL_GRADIENTS,
            stops: INITIAL_STOPS,
            batches: INITIAL_BATCHES,
        }
    }

    fn fit(
        self,
        instances: usize,
        clips: usize,
        paths: usize,
        gradients: usize,
        stops: usize,
        batches: usize,
    ) -> Self {
        fn grow(current: usize, required: usize, minimum: usize) -> usize {
            if required <= current {
                current
            } else {
                required.next_power_of_two().max(minimum)
            }
        }
        Self {
            instances: grow(self.instances, instances, INITIAL_CAPACITY),
            clips: grow(self.clips, clips, INITIAL_CLIPS),
            paths: grow(self.paths, paths, INITIAL_PATHS),
            gradients: grow(self.gradients, gradients, INITIAL_GRADIENTS),
            stops: grow(self.stops, stops, INITIAL_STOPS),
            batches: grow(self.batches, batches, INITIAL_BATCHES),
        }
    }
}

struct Buffers {
    uniforms: Buffer,
    instances: Buffer,
    clips: Buffer,
    paths: Buffer,
    gradients: Buffer,
    gradient_stops: Buffer,
    indices: Buffer,
    draw_args: Buffer,
    batches: Buffer,
    stats: Buffer,
}

struct Resources {
    buffers: Buffers,
    compute_group: BindGroup,
    render_group: BindGroup,
}

struct ResourceInputs<'a> {
    compute_layout: &'a BindGroupLayout,
    render_layout: &'a BindGroupLayout,
    layer_uniforms: &'a Buffer,
    atlas_view: &'a TextureView,
    image_view: &'a TextureView,
    sampler: &'a wgpu::Sampler,
}

impl Resources {
    fn new(device: &Device, inputs: ResourceInputs<'_>, capacities: Capacities) -> Self {
        let ResourceInputs {
            compute_layout,
            render_layout,
            layer_uniforms,
            atlas_view,
            image_view,
            sampler,
        } = inputs;
        let blocks = capacities.instances.div_ceil(WORKGROUP_SIZE as usize) as u64;
        let uniform_buffer = device.create_buffer(&BufferDescriptor {
            label: Some("spes.uniforms"),
            size: size_of::<Uniforms>() as u64,
            usage: BufferUsages::UNIFORM | BufferUsages::COPY_DST,
            mapped_at_creation: false,
        });
        let instance_buffer = device.create_buffer(&BufferDescriptor {
            label: Some("spes.instances"),
            size: (capacities.instances * size_of::<Instance>()) as u64,
            usage: BufferUsages::STORAGE | BufferUsages::COPY_DST,
            mapped_at_creation: false,
        });
        let clip_buffer = device.create_buffer(&BufferDescriptor {
            label: Some("spes.clips"),
            size: (capacities.clips * size_of::<ClipData>()) as u64,
            usage: BufferUsages::STORAGE | BufferUsages::COPY_DST,
            mapped_at_creation: false,
        });
        let path_buffer = device.create_buffer(&BufferDescriptor {
            label: Some("spes.path_edges"),
            size: (capacities.paths * size_of::<spes_paint::PathEdge>()) as u64,
            usage: BufferUsages::STORAGE | BufferUsages::COPY_DST,
            mapped_at_creation: false,
        });
        let gradient_buffer = device.create_buffer(&BufferDescriptor {
            label: Some("spes.gradients"),
            size: (capacities.gradients * size_of::<GradientInfo>()) as u64,
            usage: BufferUsages::STORAGE | BufferUsages::COPY_DST,
            mapped_at_creation: false,
        });
        let stop_buffer = device.create_buffer(&BufferDescriptor {
            label: Some("spes.gradient_stops"),
            size: (capacities.stops * size_of::<GradientStopData>()) as u64,
            usage: BufferUsages::STORAGE | BufferUsages::COPY_DST,
            mapped_at_creation: false,
        });
        let batch_buffer = device.create_buffer(&BufferDescriptor {
            label: Some("spes.batches"),
            size: (capacities.batches * size_of::<spes_paint::Batch>()) as u64,
            usage: BufferUsages::STORAGE | BufferUsages::COPY_DST,
            mapped_at_creation: false,
        });
        let index_buffer = storage_buffer(
            device,
            "spes.visible_indices",
            capacities.instances as u64 * 4,
        );
        let rank_buffer =
            storage_buffer(device, "spes.block_ranks", capacities.instances as u64 * 4);
        let sum_buffer = storage_buffer(device, "spes.block_sums", blocks * 4);
        let offset_buffer = storage_buffer(device, "spes.block_offsets", (blocks + 1) * 4);
        let args_buffer = device.create_buffer(&BufferDescriptor {
            label: Some("spes.draw_args"),
            size: capacities.batches as u64 * 16,
            usage: BufferUsages::STORAGE | BufferUsages::INDIRECT | BufferUsages::COPY_DST,
            mapped_at_creation: false,
        });
        let stats_buffer = device.create_buffer(&BufferDescriptor {
            label: Some("spes.stats"),
            size: 32,
            usage: BufferUsages::STORAGE | BufferUsages::COPY_DST | BufferUsages::COPY_SRC,
            mapped_at_creation: false,
        });
        let buffers = Buffers {
            uniforms: uniform_buffer,
            instances: instance_buffer,
            clips: clip_buffer,
            paths: path_buffer,
            gradients: gradient_buffer,
            gradient_stops: stop_buffer,
            indices: index_buffer,
            draw_args: args_buffer,
            batches: batch_buffer,
            stats: stats_buffer,
        };
        let compute_group = device.create_bind_group(&BindGroupDescriptor {
            label: Some("spes.compute.group"),
            layout: compute_layout,
            entries: &[
                BindGroupEntry {
                    binding: 0,
                    resource: buffers.uniforms.as_entire_binding(),
                },
                BindGroupEntry {
                    binding: 1,
                    resource: buffers.instances.as_entire_binding(),
                },
                BindGroupEntry {
                    binding: 2,
                    resource: buffers.indices.as_entire_binding(),
                },
                BindGroupEntry {
                    binding: 3,
                    resource: rank_buffer.as_entire_binding(),
                },
                BindGroupEntry {
                    binding: 4,
                    resource: sum_buffer.as_entire_binding(),
                },
                BindGroupEntry {
                    binding: 5,
                    resource: offset_buffer.as_entire_binding(),
                },
                BindGroupEntry {
                    binding: 6,
                    resource: buffers.draw_args.as_entire_binding(),
                },
                BindGroupEntry {
                    binding: 7,
                    resource: buffers.batches.as_entire_binding(),
                },
                BindGroupEntry {
                    binding: 8,
                    resource: buffers.stats.as_entire_binding(),
                },
            ],
        });
        let render_group = render_bind_group(
            device,
            render_layout,
            &buffers,
            layer_uniforms,
            atlas_view,
            image_view,
            sampler,
        );
        Self {
            buffers,
            compute_group,
            render_group,
        }
    }

    fn rebind_textures(
        &mut self,
        device: &Device,
        render_layout: &BindGroupLayout,
        layer_uniforms: &Buffer,
        atlas_view: &TextureView,
        image_view: &TextureView,
        sampler: &wgpu::Sampler,
    ) {
        self.render_group = render_bind_group(
            device,
            render_layout,
            &self.buffers,
            layer_uniforms,
            atlas_view,
            image_view,
            sampler,
        );
    }
}

fn render_bind_group(
    device: &Device,
    layout: &BindGroupLayout,
    buffers: &Buffers,
    layer_uniforms: &Buffer,
    atlas_view: &TextureView,
    image_view: &TextureView,
    sampler: &wgpu::Sampler,
) -> BindGroup {
    device.create_bind_group(&BindGroupDescriptor {
        label: Some("spes.render.group"),
        layout,
        entries: &[
            BindGroupEntry {
                binding: 0,
                resource: buffers.uniforms.as_entire_binding(),
            },
            BindGroupEntry {
                binding: 1,
                resource: buffers.instances.as_entire_binding(),
            },
            BindGroupEntry {
                binding: 2,
                resource: buffers.indices.as_entire_binding(),
            },
            BindGroupEntry {
                binding: 3,
                resource: BindingResource::TextureView(atlas_view),
            },
            BindGroupEntry {
                binding: 4,
                resource: BindingResource::Sampler(sampler),
            },
            BindGroupEntry {
                binding: 5,
                resource: buffers.clips.as_entire_binding(),
            },
            BindGroupEntry {
                binding: 6,
                resource: buffers.gradients.as_entire_binding(),
            },
            BindGroupEntry {
                binding: 7,
                resource: buffers.gradient_stops.as_entire_binding(),
            },
            BindGroupEntry {
                binding: 8,
                resource: BindingResource::TextureView(image_view),
            },
            BindGroupEntry {
                binding: 9,
                resource: BindingResource::Sampler(sampler),
            },
            BindGroupEntry {
                binding: 10,
                resource: BindingResource::Buffer(BufferBinding {
                    buffer: layer_uniforms,
                    offset: 0,
                    size: Some(
                        NonZeroU64::new(size_of::<LayerUniforms>() as u64)
                            .expect("a uniform struct is non-empty"),
                    ),
                }),
            },
            BindGroupEntry {
                binding: 11,
                resource: buffers.paths.as_entire_binding(),
            },
        ],
    })
}

fn texture(
    device: &Device,
    label: &str,
    size: u32,
    format: TextureFormat,
) -> (wgpu::Texture, TextureView) {
    let texture = device.create_texture(&TextureDescriptor {
        label: Some(label),
        size: Extent3d {
            width: size,
            height: size,
            depth_or_array_layers: 1,
        },
        mip_level_count: 1,
        sample_count: 1,
        dimension: TextureDimension::D2,
        format,
        usage: TextureUsages::TEXTURE_BINDING | TextureUsages::COPY_DST,
        view_formats: &[],
    });
    let view = texture.create_view(&TextureViewDescriptor::default());
    (texture, view)
}

fn glyph_texture(device: &Device, size: u32, pages: u32) -> (wgpu::Texture, TextureView) {
    let texture = device.create_texture(&TextureDescriptor {
        label: Some("spes.atlas"),
        size: Extent3d {
            width: size,
            height: size,
            depth_or_array_layers: pages.max(1),
        },
        mip_level_count: 1,
        sample_count: 1,
        dimension: TextureDimension::D2,
        format: TextureFormat::Rgba8Unorm,
        usage: TextureUsages::TEXTURE_BINDING | TextureUsages::COPY_DST,
        view_formats: &[],
    });
    let view = texture.create_view(&TextureViewDescriptor {
        dimension: Some(TextureViewDimension::D2Array),
        ..Default::default()
    });
    (texture, view)
}

pub struct RenderFrame<'a> {
    pub scene: &'a Scene,
    pub atlas: &'a GlyphAtlas,
    pub images: Option<&'a ImageAtlas>,
    pub timing: FrameTiming,
}

pub struct Renderer {
    compute_layout: BindGroupLayout,
    render_layout: BindGroupLayout,
    composite_layout: BindGroupLayout,
    blur_layout: BindGroupLayout,
    blit_layout: BindGroupLayout,
    blit_pipeline_layout: PipelineLayout,
    blit_shader: wgpu::ShaderModule,
    blit_pipelines: HashMap<BlitKey, RenderPipeline>,
    blit_uniforms: Buffer,
    cull_pipeline: ComputePipeline,
    scan_pipeline: ComputePipeline,
    batch_pipeline: ComputePipeline,
    scatter_pipeline: ComputePipeline,
    render_pipeline: RenderPipeline,
    composite_pipeline: RenderPipeline,
    blur_pipeline: RenderPipeline,
    atlas_texture: wgpu::Texture,
    atlas_view: TextureView,
    atlas_id: u64,
    atlas_size: u32,
    atlas_pages: u32,
    atlas_page_revisions: Vec<u64>,
    image_texture: wgpu::Texture,
    image_view: TextureView,
    image_id: u64,
    sampler: wgpu::Sampler,
    capacities: Capacities,
    resources: Resources,
    composite_uniforms: Buffer,
    composite_slots: usize,
    blur_uniforms: Buffer,
    blur_slots: usize,
    layer_uniforms: Buffer,
    layer_uniform_slots: usize,
    last_stats: FrameStats,
    gpu_stats: GpuStats,
    diagnostics: Option<DiagnosticsState>,
    pool: TexturePool,
    image_revision: u64,
    image_size: u32,
}

impl Renderer {
    pub fn new(gpu: &GpuDevice) -> Self {
        let device = gpu.device();
        let compute_shader = device.create_shader_module(ShaderModuleDescriptor {
            label: Some("spes.gpu_driven"),
            source: ShaderSource::Wgsl(include_str!("gpu_driven.wgsl").into()),
        });
        let paint_shader = device.create_shader_module(ShaderModuleDescriptor {
            label: Some("spes.paint"),
            source: ShaderSource::Wgsl(include_str!("paint.wgsl").into()),
        });
        let composite_shader = device.create_shader_module(ShaderModuleDescriptor {
            label: Some("spes.composite"),
            source: ShaderSource::Wgsl(include_str!("composite.wgsl").into()),
        });
        let blur_shader = device.create_shader_module(ShaderModuleDescriptor {
            label: Some("spes.blur"),
            source: ShaderSource::Wgsl(include_str!("blur.wgsl").into()),
        });
        let blit_shader = device.create_shader_module(ShaderModuleDescriptor {
            label: Some("spes.blit"),
            source: ShaderSource::Wgsl(include_str!("blit.wgsl").into()),
        });
        let compute_layout = device.create_bind_group_layout(&BindGroupLayoutDescriptor {
            label: Some("spes.compute.layout"),
            entries: &[
                uniform_entry(0, ShaderStages::COMPUTE),
                storage_entry(
                    1,
                    BufferBindingType::Storage { read_only: true },
                    ShaderStages::COMPUTE,
                ),
                storage_entry(
                    2,
                    BufferBindingType::Storage { read_only: false },
                    ShaderStages::COMPUTE,
                ),
                storage_entry(
                    3,
                    BufferBindingType::Storage { read_only: false },
                    ShaderStages::COMPUTE,
                ),
                storage_entry(
                    4,
                    BufferBindingType::Storage { read_only: false },
                    ShaderStages::COMPUTE,
                ),
                storage_entry(
                    5,
                    BufferBindingType::Storage { read_only: false },
                    ShaderStages::COMPUTE,
                ),
                storage_entry(
                    6,
                    BufferBindingType::Storage { read_only: false },
                    ShaderStages::COMPUTE,
                ),
                storage_entry(
                    7,
                    BufferBindingType::Storage { read_only: true },
                    ShaderStages::COMPUTE,
                ),
                storage_entry(
                    8,
                    BufferBindingType::Storage { read_only: false },
                    ShaderStages::COMPUTE,
                ),
            ],
        });
        let render_layout = device.create_bind_group_layout(&BindGroupLayoutDescriptor {
            label: Some("spes.render.layout"),
            entries: &[
                uniform_entry(0, ShaderStages::VERTEX_FRAGMENT),
                storage_entry(
                    1,
                    BufferBindingType::Storage { read_only: true },
                    ShaderStages::VERTEX_FRAGMENT,
                ),
                storage_entry(
                    2,
                    BufferBindingType::Storage { read_only: true },
                    ShaderStages::VERTEX,
                ),
                texture_array_entry(3),
                sampler_entry(4),
                storage_entry(
                    5,
                    BufferBindingType::Storage { read_only: true },
                    ShaderStages::FRAGMENT,
                ),
                storage_entry(
                    6,
                    BufferBindingType::Storage { read_only: true },
                    ShaderStages::FRAGMENT,
                ),
                storage_entry(
                    7,
                    BufferBindingType::Storage { read_only: true },
                    ShaderStages::FRAGMENT,
                ),
                texture_entry(8),
                sampler_entry(9),
                dynamic_uniform_entry(10, ShaderStages::VERTEX),
                storage_entry(
                    11,
                    BufferBindingType::Storage { read_only: true },
                    ShaderStages::FRAGMENT,
                ),
            ],
        });
        let composite_layout = device.create_bind_group_layout(&BindGroupLayoutDescriptor {
            label: Some("spes.composite.layout"),
            entries: &[
                dynamic_uniform_entry(0, ShaderStages::FRAGMENT),
                texture_entry(1),
                texture_entry(2),
                texture_entry(3),
                storage_entry(
                    4,
                    BufferBindingType::Storage { read_only: true },
                    ShaderStages::FRAGMENT,
                ),
                sampler_entry(5),
                storage_entry(
                    6,
                    BufferBindingType::Storage { read_only: true },
                    ShaderStages::FRAGMENT,
                ),
                storage_entry(
                    7,
                    BufferBindingType::Storage { read_only: true },
                    ShaderStages::FRAGMENT,
                ),
                storage_entry(
                    8,
                    BufferBindingType::Storage { read_only: true },
                    ShaderStages::FRAGMENT,
                ),
            ],
        });
        let blur_layout = device.create_bind_group_layout(&BindGroupLayoutDescriptor {
            label: Some("spes.blur.layout"),
            entries: &[
                dynamic_uniform_entry(0, ShaderStages::FRAGMENT),
                texture_entry(1),
                sampler_entry(2),
            ],
        });
        let blit_layout = device.create_bind_group_layout(&BindGroupLayoutDescriptor {
            label: Some("spes.blit.layout"),
            entries: &[
                texture_entry(0),
                sampler_entry(1),
                uniform_entry(2, ShaderStages::FRAGMENT),
            ],
        });
        let compute_pipeline_layout = device.create_pipeline_layout(&PipelineLayoutDescriptor {
            label: Some("spes.compute.pipeline_layout"),
            bind_group_layouts: &[Some(&compute_layout)],
            immediate_size: 0,
        });
        let render_pipeline_layout = device.create_pipeline_layout(&PipelineLayoutDescriptor {
            label: Some("spes.render.pipeline_layout"),
            bind_group_layouts: &[Some(&render_layout)],
            immediate_size: 0,
        });
        let composite_pipeline_layout = device.create_pipeline_layout(&PipelineLayoutDescriptor {
            label: Some("spes.composite.pipeline_layout"),
            bind_group_layouts: &[Some(&composite_layout)],
            immediate_size: 0,
        });
        let blur_pipeline_layout = device.create_pipeline_layout(&PipelineLayoutDescriptor {
            label: Some("spes.blur.pipeline_layout"),
            bind_group_layouts: &[Some(&blur_layout)],
            immediate_size: 0,
        });
        let blit_pipeline_layout = device.create_pipeline_layout(&PipelineLayoutDescriptor {
            label: Some("spes.blit.pipeline_layout"),
            bind_group_layouts: &[Some(&blit_layout)],
            immediate_size: 0,
        });
        let cull_pipeline = compute_pipeline(
            device,
            &compute_pipeline_layout,
            &compute_shader,
            "spes.cull",
            "cull",
        );
        let scan_pipeline = compute_pipeline(
            device,
            &compute_pipeline_layout,
            &compute_shader,
            "spes.scan",
            "scan_blocks",
        );
        let batch_pipeline = compute_pipeline(
            device,
            &compute_pipeline_layout,
            &compute_shader,
            "spes.batch_args",
            "batch_args",
        );
        let scatter_pipeline = compute_pipeline(
            device,
            &compute_pipeline_layout,
            &compute_shader,
            "spes.scatter",
            "scatter",
        );
        let render_pipeline = device.create_render_pipeline(&RenderPipelineDescriptor {
            label: Some("spes.render"),
            layout: Some(&render_pipeline_layout),
            vertex: VertexState {
                module: &paint_shader,
                entry_point: Some("vs_main"),
                compilation_options: Default::default(),
                buffers: &[],
            },
            primitive: PrimitiveState {
                topology: PrimitiveTopology::TriangleList,
                cull_mode: None,
                ..Default::default()
            },
            depth_stencil: None,
            multisample: MultisampleState::default(),
            fragment: Some(FragmentState {
                module: &paint_shader,
                entry_point: Some("fs_main"),
                compilation_options: Default::default(),
                targets: &[Some(ColorTargetState {
                    format: LAYER_FORMAT,
                    blend: Some(PREMULTIPLIED),
                    write_mask: ColorWrites::ALL,
                })],
            }),
            multiview_mask: None,
            cache: None,
        });
        let composite_pipeline = fullscreen_pipeline(
            device,
            &composite_pipeline_layout,
            &composite_shader,
            "spes.composite",
            "vs_main",
            "fs_main",
            LAYER_FORMAT,
        );
        let blur_pipeline = fullscreen_pipeline(
            device,
            &blur_pipeline_layout,
            &blur_shader,
            "spes.blur",
            "vs_main",
            "fs_main",
            LAYER_FORMAT,
        );
        let (atlas_texture, atlas_view) = glyph_texture(device, spes_text::ATLAS_SIZE, 1);
        let (image_texture, image_view) =
            texture(device, "spes.image_atlas", 1, TextureFormat::Rgba8UnormSrgb);
        let sampler = device.create_sampler(&SamplerDescriptor {
            label: Some("spes.atlas.sampler"),
            address_mode_u: wgpu::AddressMode::ClampToEdge,
            address_mode_v: wgpu::AddressMode::ClampToEdge,
            mag_filter: wgpu::FilterMode::Linear,
            min_filter: wgpu::FilterMode::Linear,
            ..Default::default()
        });
        let capacities = Capacities::initial();
        let layer_uniforms =
            dynamic_uniform_buffer(device, "spes.layer_uniforms", INITIAL_COMPOSITE_SLOTS);
        let resources = Resources::new(
            device,
            ResourceInputs {
                compute_layout: &compute_layout,
                render_layout: &render_layout,
                layer_uniforms: &layer_uniforms,
                atlas_view: &atlas_view,
                image_view: &image_view,
                sampler: &sampler,
            },
            capacities,
        );
        let composite_uniforms =
            dynamic_uniform_buffer(device, "spes.composite_uniforms", INITIAL_COMPOSITE_SLOTS);
        let blur_uniforms =
            dynamic_uniform_buffer(device, "spes.blur_uniforms", INITIAL_BLUR_SLOTS);
        let blit_uniforms = device.create_buffer(&BufferDescriptor {
            label: Some("spes.blit_uniforms"),
            size: size_of::<BlitUniforms>() as u64,
            usage: BufferUsages::UNIFORM | BufferUsages::COPY_DST,
            mapped_at_creation: false,
        });
        Self {
            compute_layout,
            render_layout,
            composite_layout,
            blur_layout,
            blit_layout,
            blit_pipeline_layout,
            blit_shader,
            blit_pipelines: HashMap::new(),
            blit_uniforms,
            cull_pipeline,
            scan_pipeline,
            batch_pipeline,
            scatter_pipeline,
            render_pipeline,
            composite_pipeline,
            blur_pipeline,
            atlas_texture,
            atlas_view,
            atlas_id: 0,
            atlas_size: spes_text::ATLAS_SIZE,
            atlas_pages: 1,
            atlas_page_revisions: vec![0],
            image_texture,
            image_view,
            image_id: 0,
            sampler,
            capacities,
            resources,
            composite_uniforms,
            composite_slots: INITIAL_COMPOSITE_SLOTS,
            blur_uniforms,
            blur_slots: INITIAL_BLUR_SLOTS,
            layer_uniforms,
            layer_uniform_slots: INITIAL_COMPOSITE_SLOTS,
            last_stats: FrameStats::default(),
            gpu_stats: GpuStats::default(),
            diagnostics: None,
            pool: TexturePool::default(),
            image_revision: 0,
            image_size: 1,
        }
    }

    pub fn stats(&self) -> &FrameStats {
        &self.last_stats
    }

    pub fn gpu_stats(&self) -> &GpuStats {
        &self.gpu_stats
    }

    pub fn diagnostics_config(&self) -> RenderDiagnosticsConfig {
        self.diagnostics
            .as_ref()
            .map_or(RenderDiagnosticsConfig::off(), |state| state.config)
    }

    pub fn diagnostics_enabled(&self) -> bool {
        self.diagnostics.is_some()
    }

    pub fn set_diagnostics(&mut self, gpu: &GpuDevice, config: RenderDiagnosticsConfig) {
        if !config.enabled {
            self.diagnostics = None;
            self.gpu_stats = GpuStats::default();
            return;
        }
        if let Some(state) = self.diagnostics.as_mut() {
            state.config = config;
            return;
        }
        let device = gpu.device();
        let timestamps = gpu.supports_timestamp_profiling();
        let readback_free = (0..GPU_READBACK_SLOTS)
            .map(|_| {
                let readback = device.create_buffer(&BufferDescriptor {
                    label: Some("spes.frame.readback"),
                    size: READBACK_BYTES as u64,
                    usage: BufferUsages::COPY_DST | BufferUsages::MAP_READ,
                    mapped_at_creation: false,
                });
                let (query_set, resolve) = if timestamps {
                    let query_set = device.create_query_set(&QuerySetDescriptor {
                        label: Some("spes.frame.timestamps"),
                        ty: QueryType::Timestamp,
                        count: TIMESTAMP_QUERY_COUNT,
                    });
                    let resolve = device.create_buffer(&BufferDescriptor {
                        label: Some("spes.frame.resolve"),
                        size: TIMESTAMP_BYTES as u64,
                        usage: BufferUsages::QUERY_RESOLVE | BufferUsages::COPY_SRC,
                        mapped_at_creation: false,
                    });
                    (Some(query_set), Some(resolve))
                } else {
                    (None, None)
                };
                ReadbackSlot {
                    readback,
                    resolve,
                    query_set,
                    receiver: None,
                    timestamp_period: 0.0,
                    has_timestamps: false,
                }
            })
            .collect();
        self.diagnostics = Some(DiagnosticsState {
            config,
            readback_free,
            readback_pending: VecDeque::new(),
            capture_requested: false,
            capture_pending: None,
            capture_done: None,
            dropped_frames: 0,
        });
    }

    pub fn enable_diagnostics(&mut self, gpu: &GpuDevice) {
        self.set_diagnostics(gpu, RenderDiagnosticsConfig::enabled());
    }

    pub fn disable_diagnostics(&mut self) {
        self.diagnostics = None;
        self.gpu_stats = GpuStats::default();
    }

    pub fn request_capture(&mut self) -> bool {
        let Some(state) = self.diagnostics.as_mut() else {
            return false;
        };
        if state.capture_requested
            || state.capture_pending.is_some()
            || state.capture_done.is_some()
        {
            return false;
        }
        state.capture_requested = true;
        true
    }

    pub fn take_capture(&mut self, gpu: &GpuDevice) -> Option<CapturedFrame> {
        self.poll_stats(gpu);
        self.diagnostics
            .as_mut()
            .and_then(|state| state.capture_done.take())
    }

    pub fn capture_pending(&self) -> bool {
        self.diagnostics
            .as_ref()
            .is_some_and(|state| state.capture_requested || state.capture_pending.is_some())
    }

    pub fn poll_gpu_stats(&mut self, gpu: &GpuDevice) -> GpuStats {
        self.poll_stats(gpu);
        self.gpu_stats
    }

    fn poll_stats(&mut self, gpu: &GpuDevice) {
        let (diagnostics, gpu_stats) = (&mut self.diagnostics, &mut self.gpu_stats);
        let Some(state) = diagnostics.as_mut() else {
            return;
        };
        if state.readback_pending.is_empty() && state.capture_pending.is_none() {
            return;
        }
        gpu.device()
            .poll(PollType::Poll)
            .expect("the device polls for completed readbacks");
        let mut updated: Option<GpuStats> = None;
        let mut completed = Vec::new();
        for (index, slot) in state.readback_pending.iter_mut().enumerate() {
            let mut outcome = None;
            if let Some(receiver) = slot.receiver.as_ref() {
                match receiver.try_recv() {
                    Ok(result) => outcome = Some(result),
                    Err(TryRecvError::Empty) => continue,
                    Err(TryRecvError::Disconnected) => {
                        panic!("the frame readback callback channel disconnects");
                    }
                }
            }
            let Some(result) = outcome else {
                continue;
            };
            result.expect("the frame readback buffer maps");
            slot.receiver = None;
            let mapped = slot
                .readback
                .slice(..)
                .get_mapped_range()
                .expect("the mapped readback range is readable");
            let mut stats = GpuStats {
                visible_instances: u32::from_ne_bytes(
                    mapped[0..4].try_into().expect("a four-byte counter"),
                ),
                drawn_instances: u32::from_ne_bytes(
                    mapped[4..8].try_into().expect("a four-byte counter"),
                ),
                ..GpuStats::default()
            };
            if slot.has_timestamps {
                let read = |offset: usize| {
                    u64::from_ne_bytes(
                        mapped[offset..offset + 8]
                            .try_into()
                            .expect("an eight-byte timestamp"),
                    )
                };
                let start = read(STATS_BUFFER_BYTES);
                let compute_end = read(STATS_BUFFER_BYTES + 8);
                let layer_end = read(STATS_BUFFER_BYTES + 16);
                let end = read(STATS_BUFFER_BYTES + 24);
                if end > start {
                    let period = f64::from(slot.timestamp_period);
                    let nanos = |ticks: u64| (ticks as f64 * period).round() as u64;
                    stats.compute_nanos = nanos(compute_end.saturating_sub(start));
                    stats.layer_nanos = nanos(layer_end.saturating_sub(compute_end));
                    stats.present_nanos = nanos(end.saturating_sub(layer_end));
                    stats.total_nanos = nanos(end.saturating_sub(start));
                    stats.timestamp_valid = true;
                }
            }
            drop(mapped);
            updated = Some(stats);
            completed.push(index);
        }
        if let Some(stats) = updated {
            *gpu_stats = stats;
        }
        for index in completed.into_iter().rev() {
            let slot = state
                .readback_pending
                .remove(index)
                .expect("the completed readback slot exists");
            slot.readback.unmap();
            state.readback_free.push(slot);
        }
        let capture_outcome = match state.capture_pending.as_ref() {
            None => None,
            Some(capture) => match capture.receiver.try_recv() {
                Ok(result) => Some(result),
                Err(TryRecvError::Empty) => None,
                Err(TryRecvError::Disconnected) => {
                    panic!("the capture callback channel disconnects");
                }
            },
        };
        if let Some(result) = capture_outcome {
            result.expect("the captured frame buffer maps");
            let capture = state
                .capture_pending
                .take()
                .expect("the capture slot exists");
            let mapped = capture
                .buffer
                .slice(..)
                .get_mapped_range()
                .expect("the mapped capture range is readable");
            let row_bytes = capture.width * capture.bytes_per_pixel;
            let mut pixels = Vec::with_capacity((row_bytes * capture.height) as usize);
            for row in 0..capture.height {
                let start = (row * capture.bytes_per_row) as usize;
                pixels.extend_from_slice(&mapped[start..start + row_bytes as usize]);
            }
            drop(mapped);
            capture.buffer.unmap();
            state.capture_done = Some(CapturedFrame::new(
                capture.width,
                capture.height,
                capture.format,
                pixels,
            ));
        }
    }

    pub fn read_gpu_stats(&self, gpu: &GpuDevice) -> GpuStats {
        let device = gpu.device();
        let buffer = device.create_buffer(&BufferDescriptor {
            label: Some("spes.stats.readback"),
            size: STATS_BUFFER_BYTES as u64,
            usage: BufferUsages::COPY_DST | BufferUsages::MAP_READ,
            mapped_at_creation: false,
        });
        let mut encoder = device.create_command_encoder(&CommandEncoderDescriptor {
            label: Some("spes.stats.readback"),
        });
        encoder.copy_buffer_to_buffer(
            &self.resources.buffers.stats,
            0,
            &buffer,
            0,
            STATS_BUFFER_BYTES as u64,
        );
        gpu.queue().submit([encoder.finish()]);
        let slice = buffer.slice(..8);
        let (sender, receiver) = std::sync::mpsc::channel();
        slice.map_async(MapMode::Read, move |result| {
            let _ = sender.send(result);
        });
        device
            .poll(PollType::wait_indefinitely())
            .expect("the device completes the stats readback");
        receiver
            .recv()
            .expect("the stats readback callback reports")
            .expect("the stats buffer maps");
        let mapped = slice
            .get_mapped_range()
            .expect("the mapped stats range is readable");
        let visible_instances =
            u32::from_ne_bytes(mapped[0..4].try_into().expect("a four-byte counter"));
        let drawn_instances =
            u32::from_ne_bytes(mapped[4..8].try_into().expect("a four-byte counter"));
        drop(mapped);
        buffer.unmap();
        GpuStats {
            visible_instances,
            drawn_instances,
            ..GpuStats::default()
        }
    }

    pub fn render(
        &mut self,
        gpu: &GpuDevice,
        target: RenderTarget<'_>,
        viewport: Size,
        scale: f32,
        scene: &Scene,
        atlas: &GlyphAtlas,
    ) {
        self.render_frame(
            gpu,
            target,
            viewport,
            scale,
            RenderFrame {
                scene,
                atlas,
                images: None,
                timing: FrameTiming::default(),
            },
        );
    }

    pub fn render_with_images(
        &mut self,
        gpu: &GpuDevice,
        target: RenderTarget<'_>,
        viewport: Size,
        scale: f32,
        frame: RenderFrame<'_>,
    ) {
        self.render_frame(gpu, target, viewport, scale, frame);
    }

    fn render_frame(
        &mut self,
        gpu: &GpuDevice,
        target: RenderTarget<'_>,
        viewport: Size,
        scale: f32,
        frame: RenderFrame<'_>,
    ) {
        self.poll_stats(gpu);
        let started = Instant::now();
        assert!(
            viewport.width > 0.0 && viewport.height > 0.0,
            "the viewport has a non-zero area"
        );
        assert!(scale > 0.0, "the display scale is positive");
        let RenderFrame {
            scene,
            atlas,
            images,
            timing,
        } = frame;
        let diagnostics_config = self.diagnostics.as_ref().map(|state| state.config);
        let diagnostics_enabled = diagnostics_config.is_some();
        let markers_enabled = diagnostics_config.is_some_and(|config| config.markers);
        assert!(
            images.is_some()
                || !scene
                    .instances()
                    .iter()
                    .any(|instance| instance.kind == KIND_IMAGE),
            "a scene with image instances renders through render_with_images"
        );
        let device = gpu.device();
        let queue = gpu.queue();
        let target_format = target.format();
        let encoding = target.encoding();
        let blit_key = BlitKey {
            format: target_format,
            color_space: encoding.color_space,
        };
        let blit_pipeline = if let Some(pipeline) = self.blit_pipelines.get(&blit_key) {
            pipeline.clone()
        } else {
            let pipeline = fullscreen_pipeline(
                device,
                &self.blit_pipeline_layout,
                &self.blit_shader,
                "spes.blit",
                "vs_main",
                blit_fragment(target_format, encoding.color_space),
                target_format,
            );
            self.blit_pipelines.insert(blit_key, pipeline.clone());
            pipeline
        };
        queue.write_buffer(
            &self.blit_uniforms,
            0,
            bytemuck::bytes_of(&BlitUniforms {
                pq_scale: encoding.reference_white_nits / 10_000.0,
                hlg_scale: encoding.reference_white_nits / encoding.peak_nits,
                pad: [0.0; 2],
            }),
        );
        let mut textures_changed = false;
        let pages = atlas.page_count().max(1);
        let atlas_switched = atlas.id() != self.atlas_id;
        let same_atlas_shape = atlas.size() == self.atlas_size && pages == self.atlas_pages;
        if atlas_switched || !same_atlas_shape {
            if same_atlas_shape {
                self.atlas_page_revisions = vec![0; pages as usize];
            } else {
                let (created, view) = glyph_texture(device, atlas.size(), pages);
                self.atlas_texture = created;
                self.atlas_view = view;
                self.atlas_size = atlas.size();
                self.atlas_pages = pages;
                self.atlas_page_revisions = vec![0; pages as usize];
                textures_changed = true;
            }
            self.atlas_id = atlas.id();
        }
        let image_atlas_size = if let Some(images) = images {
            let image_switched = images.id() != self.image_id;
            if images.size() != self.image_size {
                let (created, view) = texture(
                    device,
                    "spes.image_atlas",
                    images.size(),
                    TextureFormat::Rgba8UnormSrgb,
                );
                self.image_texture = created;
                self.image_view = view;
                self.image_size = images.size();
                self.image_revision = 0;
                textures_changed = true;
            } else if image_switched {
                self.image_revision = 0;
            }
            self.image_id = images.id();
            images.size() as f32
        } else {
            self.image_size as f32
        };
        let count = scene.instances().len();
        let layer_count = scene.layers().len();
        let composite_needed = layer_count.max(1);
        let blur_needed = (layer_count * 4).max(2);
        let layer_uniform_slots_before = self.layer_uniform_slots;
        ensure_uniform_slots(
            device,
            &mut self.layer_uniforms,
            &mut self.layer_uniform_slots,
            layer_count.max(1),
            INITIAL_COMPOSITE_SLOTS,
            "spes.layer_uniforms",
        );
        let layer_uniforms_changed = self.layer_uniform_slots != layer_uniform_slots_before;
        let capacities = self.capacities.fit(
            count,
            scene.clips().len(),
            scene.path_edges().len(),
            scene.gradients().len(),
            scene.gradient_stops().len(),
            scene.batches().len(),
        );
        if capacities != self.capacities {
            self.capacities = capacities;
            self.resources = Resources::new(
                device,
                ResourceInputs {
                    compute_layout: &self.compute_layout,
                    render_layout: &self.render_layout,
                    layer_uniforms: &self.layer_uniforms,
                    atlas_view: &self.atlas_view,
                    image_view: &self.image_view,
                    sampler: &self.sampler,
                },
                self.capacities,
            );
            if textures_changed {
                self.image_revision = 0;
            }
        } else if textures_changed || layer_uniforms_changed {
            self.resources.rebind_textures(
                device,
                &self.render_layout,
                &self.layer_uniforms,
                &self.atlas_view,
                &self.image_view,
                &self.sampler,
            );
            if textures_changed {
                self.image_revision = 0;
            }
        }
        ensure_uniform_slots(
            device,
            &mut self.composite_uniforms,
            &mut self.composite_slots,
            composite_needed,
            INITIAL_COMPOSITE_SLOTS,
            "spes.composite_uniforms",
        );
        ensure_uniform_slots(
            device,
            &mut self.blur_uniforms,
            &mut self.blur_slots,
            blur_needed,
            INITIAL_BLUR_SLOTS,
            "spes.blur_uniforms",
        );
        let uniforms = Uniforms {
            viewport: [viewport.width, viewport.height],
            scale,
            count: count as u32,
            atlas_size: atlas.size() as f32,
            image_atlas_size,
            batch_count: scene.batches().len() as u32,
            flags: u32::from(diagnostics_enabled),
        };
        queue.write_buffer(
            &self.resources.buffers.uniforms,
            0,
            bytemuck::bytes_of(&uniforms),
        );
        if diagnostics_enabled {
            queue.write_buffer(&self.resources.buffers.stats, 0, &[0u8; 32]);
        }
        if count > 0 {
            queue.write_buffer(
                &self.resources.buffers.instances,
                0,
                bytemuck::cast_slice(scene.instances()),
            );
        }
        if !scene.clips().is_empty() {
            queue.write_buffer(
                &self.resources.buffers.clips,
                0,
                bytemuck::cast_slice(scene.clips()),
            );
        }
        if !scene.path_edges().is_empty() {
            queue.write_buffer(
                &self.resources.buffers.paths,
                0,
                bytemuck::cast_slice(scene.path_edges()),
            );
        }
        if !scene.gradients().is_empty() {
            queue.write_buffer(
                &self.resources.buffers.gradients,
                0,
                bytemuck::cast_slice(scene.gradients()),
            );
        }
        if !scene.gradient_stops().is_empty() {
            queue.write_buffer(
                &self.resources.buffers.gradient_stops,
                0,
                bytemuck::cast_slice(scene.gradient_stops()),
            );
        }
        if !scene.batches().is_empty() {
            queue.write_buffer(
                &self.resources.buffers.batches,
                0,
                bytemuck::cast_slice(scene.batches()),
            );
        }
        for page in 0..pages {
            let revision = atlas.page_revision(page);
            if self.atlas_page_revisions[page as usize] != revision || revision == 0 {
                queue.write_texture(
                    wgpu::TexelCopyTextureInfo {
                        texture: &self.atlas_texture,
                        mip_level: 0,
                        origin: Origin3d {
                            x: 0,
                            y: 0,
                            z: page,
                        },
                        aspect: TextureAspect::All,
                    },
                    atlas.page_pixels(page),
                    wgpu::TexelCopyBufferLayout {
                        offset: 0,
                        bytes_per_row: Some(atlas.size() * 4),
                        rows_per_image: Some(atlas.size()),
                    },
                    Extent3d {
                        width: atlas.size(),
                        height: atlas.size(),
                        depth_or_array_layers: 1,
                    },
                );
                self.atlas_page_revisions[page as usize] = revision;
            }
        }
        if let Some(images) = images
            && images.revision() != self.image_revision
        {
            queue.write_texture(
                wgpu::TexelCopyTextureInfo {
                    texture: &self.image_texture,
                    mip_level: 0,
                    origin: Origin3d::ZERO,
                    aspect: TextureAspect::All,
                },
                images.pixels(),
                wgpu::TexelCopyBufferLayout {
                    offset: 0,
                    bytes_per_row: Some(images.size() * 4),
                    rows_per_image: Some(images.size()),
                },
                Extent3d {
                    width: images.size(),
                    height: images.size(),
                    depth_or_array_layers: 1,
                },
            );
            self.image_revision = images.revision();
        }
        let physical_width = (viewport.width * scale).round().max(1.0) as u32;
        let physical_height = (viewport.height * scale).round().max(1.0) as u32;
        let viewport_px = [physical_width, physical_height];
        let areas = layer_areas(scene, viewport_px, scale);
        let flags = if markers_enabled {
            scene
                .markers()
                .iter()
                .map(|marker| FrameMarker {
                    label: marker.label.clone(),
                    rect: marker.rect,
                    color: marker.color,
                })
                .collect()
        } else {
            Vec::new()
        };
        let mut stats = FrameStats {
            instances: count,
            batches: scene.batches().len(),
            layers: layer_count,
            gpu: self.gpu_stats,
            markers: flags,
            diagnostics: diagnostics_enabled,
            ..FrameStats::default()
        };
        let mut composite_data = Vec::with_capacity(composite_needed);
        let mut blur_data = Vec::with_capacity(blur_needed);
        let mut layer_uniform_data = vec![
            LayerUniforms {
                origin: [0.0, 0.0],
                size: [1.0, 1.0],
            };
            layer_count.max(1)
        ];
        let capture_requested = self.diagnostics.as_mut().is_some_and(|state| {
            let requested = state.capture_requested;
            state.capture_requested = false;
            requested
        });
        let capture_plan = capture_requested.then(|| {
            let bytes_per_pixel = target_format
                .block_copy_size(None)
                .expect("the capture format has a pixel size");
            let bytes_per_row = (physical_width * bytes_per_pixel).div_ceil(256) * 256;
            let buffer = device.create_buffer(&BufferDescriptor {
                label: Some("spes.capture.buffer"),
                size: u64::from(bytes_per_row) * u64::from(physical_height),
                usage: BufferUsages::COPY_DST | BufferUsages::MAP_READ,
                mapped_at_creation: false,
            });
            let texture = device.create_texture(&wgpu::TextureDescriptor {
                label: Some("spes.capture"),
                size: Extent3d {
                    width: physical_width,
                    height: physical_height,
                    depth_or_array_layers: 1,
                },
                mip_level_count: 1,
                sample_count: 1,
                dimension: TextureDimension::D2,
                format: target_format,
                usage: TextureUsages::RENDER_ATTACHMENT | TextureUsages::COPY_SRC,
                view_formats: &[],
            });
            let view = texture.create_view(&TextureViewDescriptor::default());
            FrameCapturePlan {
                texture,
                view,
                buffer,
                bytes_per_row,
                bytes_per_pixel,
            }
        });
        let mut encoder = device.create_command_encoder(&CommandEncoderDescriptor {
            label: Some("spes.frame"),
        });
        if markers_enabled {
            encoder.push_debug_group("spes.frame");
            for marker in scene.markers() {
                encoder.insert_debug_marker(&marker.label);
            }
        }
        let mut readback_slot = self
            .diagnostics
            .as_mut()
            .and_then(|state| state.readback_free.pop());
        if let Some(slot) = readback_slot.as_ref()
            && let Some(query_set) = slot.query_set.as_ref()
        {
            encoder.write_timestamp(query_set, 0);
        }
        {
            let mut pass = encoder.begin_compute_pass(&ComputePassDescriptor {
                label: Some("spes.gpu_driven"),
                timestamp_writes: None,
            });
            pass.set_bind_group(0, &self.resources.compute_group, &[]);
            let blocks = (count as u32).div_ceil(WORKGROUP_SIZE);
            let batch_groups = uniforms.batch_count.div_ceil(WORKGROUP_SIZE);
            if blocks > 0 {
                pass.set_pipeline(&self.cull_pipeline);
                pass.dispatch_workgroups(blocks, 1, 1);
            }
            pass.set_pipeline(&self.scan_pipeline);
            pass.dispatch_workgroups(1, 1, 1);
            if batch_groups > 0 {
                pass.set_pipeline(&self.batch_pipeline);
                pass.dispatch_workgroups(batch_groups, 1, 1);
            }
            if blocks > 0 {
                pass.set_pipeline(&self.scatter_pipeline);
                pass.dispatch_workgroups(blocks, 1, 1);
            }
        }
        if let Some(slot) = readback_slot.as_ref()
            && let Some(query_set) = slot.query_set.as_ref()
        {
            encoder.write_timestamp(query_set, 1);
        }
        let root = if layer_count == 0 {
            let texture = self.pool.acquire(device, physical_width, physical_height);
            clear_layer(&mut encoder, texture.view());
            texture
        } else {
            let mut state = EncodeState {
                viewport_px,
                viewport,
                scale,
                areas: &areas,
                layer_uniforms: &mut layer_uniform_data,
                composite: &mut composite_data,
                blur: &mut blur_data,
                stats: &mut stats,
            };
            self.encode_layer(&mut encoder, device, scene, 0, &mut state)
        };
        if let Some(slot) = readback_slot.as_ref()
            && let Some(query_set) = slot.query_set.as_ref()
        {
            encoder.write_timestamp(query_set, 2);
        }
        let blit_group = device.create_bind_group(&BindGroupDescriptor {
            label: Some("spes.blit.group"),
            layout: &self.blit_layout,
            entries: &[
                BindGroupEntry {
                    binding: 0,
                    resource: BindingResource::TextureView(root.view()),
                },
                BindGroupEntry {
                    binding: 1,
                    resource: BindingResource::Sampler(&self.sampler),
                },
                BindGroupEntry {
                    binding: 2,
                    resource: self.blit_uniforms.as_entire_binding(),
                },
            ],
        });
        {
            let mut pass = encoder.begin_render_pass(&RenderPassDescriptor {
                label: Some("spes.present"),
                color_attachments: &[Some(RenderPassColorAttachment {
                    view: target.view(),
                    depth_slice: None,
                    resolve_target: None,
                    ops: Operations {
                        load: LoadOp::Clear(wgpu::Color::TRANSPARENT),
                        store: StoreOp::Store,
                    },
                })],
                ..Default::default()
            });
            pass.set_pipeline(&blit_pipeline);
            pass.set_bind_group(0, &blit_group, &[]);
            pass.draw(0..3, 0..1);
        }
        if let Some(slot) = readback_slot.as_ref()
            && let Some(query_set) = slot.query_set.as_ref()
        {
            encoder.write_timestamp(query_set, 3);
        }
        if let Some(capture) = capture_plan.as_ref() {
            let mut pass = encoder.begin_render_pass(&RenderPassDescriptor {
                label: Some("spes.capture"),
                color_attachments: &[Some(RenderPassColorAttachment {
                    view: &capture.view,
                    depth_slice: None,
                    resolve_target: None,
                    ops: Operations {
                        load: LoadOp::Clear(wgpu::Color::TRANSPARENT),
                        store: StoreOp::Store,
                    },
                })],
                ..Default::default()
            });
            pass.set_pipeline(&blit_pipeline);
            pass.set_bind_group(0, &blit_group, &[]);
            pass.draw(0..3, 0..1);
        }
        if markers_enabled {
            encoder.pop_debug_group();
        }
        self.pool.release(root);
        for (slot, uniform) in layer_uniform_data.iter().enumerate() {
            queue.write_buffer(
                &self.layer_uniforms,
                (slot * UNIFORM_SLOT) as u64,
                bytemuck::bytes_of(uniform),
            );
        }
        for (slot, uniform) in composite_data.iter().enumerate() {
            queue.write_buffer(
                &self.composite_uniforms,
                (slot * UNIFORM_SLOT) as u64,
                bytemuck::bytes_of(uniform),
            );
        }
        for (slot, uniform) in blur_data.iter().enumerate() {
            queue.write_buffer(
                &self.blur_uniforms,
                (slot * UNIFORM_SLOT) as u64,
                bytemuck::bytes_of(uniform),
            );
        }
        if let Some(slot) = readback_slot.as_mut() {
            encoder.copy_buffer_to_buffer(
                &self.resources.buffers.stats,
                0,
                &slot.readback,
                0,
                STATS_BUFFER_BYTES as u64,
            );
            if let (Some(query_set), Some(resolve)) =
                (slot.query_set.as_ref(), slot.resolve.as_ref())
            {
                encoder.resolve_query_set(query_set, 0..TIMESTAMP_QUERY_COUNT, resolve, 0);
                encoder.copy_buffer_to_buffer(
                    resolve,
                    0,
                    &slot.readback,
                    STATS_BUFFER_BYTES as u64,
                    TIMESTAMP_BYTES as u64,
                );
            }
        }
        if let Some(capture) = capture_plan.as_ref() {
            encoder.copy_texture_to_buffer(
                wgpu::TexelCopyTextureInfo {
                    texture: &capture.texture,
                    mip_level: 0,
                    origin: Origin3d::ZERO,
                    aspect: TextureAspect::All,
                },
                wgpu::TexelCopyBufferInfo {
                    buffer: &capture.buffer,
                    layout: wgpu::TexelCopyBufferLayout {
                        offset: 0,
                        bytes_per_row: Some(capture.bytes_per_row),
                        rows_per_image: Some(physical_height),
                    },
                },
                Extent3d {
                    width: physical_width,
                    height: physical_height,
                    depth_or_array_layers: 1,
                },
            );
        }
        queue.submit([encoder.finish()]);
        stats.cpu_encode_nanos = started.elapsed().as_nanos() as u64;
        if let Some(mut slot) = readback_slot {
            let slice = slot.readback.slice(..);
            let (sender, receiver) = channel();
            slice.map_async(MapMode::Read, move |result| {
                let _ = sender.send(result);
            });
            slot.receiver = Some(receiver);
            slot.timestamp_period = queue.get_timestamp_period();
            slot.has_timestamps = slot.query_set.is_some();
            let state = self
                .diagnostics
                .as_mut()
                .expect("diagnostics remain enabled during the frame");
            state.readback_pending.push_back(slot);
        }
        if let Some(capture) = capture_plan {
            let slice = capture.buffer.slice(..);
            let (sender, receiver) = channel();
            slice.map_async(MapMode::Read, move |result| {
                let _ = sender.send(result);
            });
            let state = self
                .diagnostics
                .as_mut()
                .expect("diagnostics remain enabled during the frame");
            assert!(
                state.capture_pending.is_none(),
                "a capture completes before another capture starts"
            );
            state.capture_pending = Some(CaptureSlot {
                buffer: capture.buffer,
                _texture: capture.texture,
                receiver,
                width: physical_width,
                height: physical_height,
                format: target_format,
                bytes_per_row: capture.bytes_per_row,
                bytes_per_pixel: capture.bytes_per_pixel,
            });
        }
        if let (Some(state), Some(target_nanos)) = (self.diagnostics.as_mut(), timing.target_nanos)
        {
            let gpu_nanos = if stats.gpu.timestamp_valid {
                stats.gpu.total_nanos
            } else {
                0
            };
            let stages = [
                (FrameStage::CpuEncode, stats.cpu_encode_nanos),
                (FrameStage::Compute, stats.gpu.compute_nanos),
                (FrameStage::Layer, stats.gpu.layer_nanos),
                (FrameStage::Present, stats.gpu.present_nanos),
            ];
            let mut dominant_stage = None;
            let mut dominant_nanos = 0u64;
            for (stage, nanos) in stages {
                if nanos > dominant_nanos {
                    dominant_nanos = nanos;
                    dominant_stage = Some(stage);
                }
            }
            let frame_nanos = timing.frame_nanos;
            let dropped = frame_nanos > target_nanos;
            if dropped {
                state.dropped_frames = state.dropped_frames.saturating_add(1);
            } else {
                state.dropped_frames = 0;
            }
            stats.budget = Some(FrameBudget {
                target_nanos,
                frame_nanos,
                cpu_encode_nanos: stats.cpu_encode_nanos,
                gpu_nanos,
                over_budget_nanos: frame_nanos.saturating_sub(target_nanos),
                dominant_stage,
                dropped,
                consecutive_dropped_frames: state.dropped_frames,
            });
        }
        self.pool.end_frame();
        self.last_stats = stats;
    }

    fn encode_layer(
        &mut self,
        encoder: &mut CommandEncoder,
        device: &Device,
        scene: &Scene,
        layer_index: usize,
        state: &mut EncodeState<'_>,
    ) -> PooledTexture {
        let area = state.areas[layer_index].content;
        let accumulator_area = if area.is_empty() {
            PixelRect::new(0, 0, 1, 1)
        } else {
            state.stats.active_layers += 1;
            state.stats.layer_pixels += area.pixels();
            area
        };
        let mut accumulator =
            self.pool
                .acquire(device, accumulator_area.width, accumulator_area.height);
        clear_layer(encoder, accumulator.view());
        state.layer_uniforms[layer_index] = LayerUniforms {
            origin: if area.is_empty() {
                [0.0, 0.0]
            } else {
                area.origin_f()
            },
            size: if area.is_empty() {
                [1.0, 1.0]
            } else {
                area.size_f()
            },
        };
        let items = &scene.layers()[layer_index].items;
        let mut cursor = 0;
        while cursor < items.len() {
            match items[cursor] {
                LayerItem::Draw(_) => {
                    if area.is_empty() {
                        while cursor < items.len() && matches!(items[cursor], LayerItem::Draw(_)) {
                            cursor += 1;
                        }
                        continue;
                    }
                    let mut pass = encoder.begin_render_pass(&RenderPassDescriptor {
                        label: Some("spes.paint"),
                        color_attachments: &[Some(RenderPassColorAttachment {
                            view: accumulator.view(),
                            depth_slice: None,
                            resolve_target: None,
                            ops: Operations {
                                load: LoadOp::Load,
                                store: StoreOp::Store,
                            },
                        })],
                        ..Default::default()
                    });
                    pass.set_pipeline(&self.render_pipeline);
                    pass.set_bind_group(
                        0,
                        &self.resources.render_group,
                        &[(layer_index * UNIFORM_SLOT) as u32],
                    );
                    while cursor < items.len() {
                        if let LayerItem::Draw(batch) = items[cursor] {
                            pass.draw_indirect(
                                &self.resources.buffers.draw_args,
                                u64::from(batch) * 16,
                            );
                            state.stats.draw_calls += 1;
                            cursor += 1;
                        } else {
                            break;
                        }
                    }
                }
                LayerItem::Layer(child) => {
                    cursor += 1;
                    let child_index = child as usize;
                    let child_areas = state.areas[child_index];
                    if child_areas.effect.is_empty() {
                        continue;
                    }
                    let layer = &scene.layers()[child_index];
                    let opacity = layer.opacity;
                    let blur = layer.blur;
                    let filter = layer.filter;
                    let blend = layer.blend;
                    let backdrop = layer.backdrop;
                    let clip_index = layer.clip_index;
                    let child_texture =
                        self.encode_layer(encoder, device, scene, child_index, state);
                    let (source_texture, source_area) = if blur > 0.0
                        && !child_areas.content.is_empty()
                        && !child_areas.blur.is_empty()
                    {
                        let blurred = self.encode_gaussian(
                            encoder,
                            device,
                            BlurRequest {
                                source: child_texture.view(),
                                source_area: child_areas.content,
                                target_area: child_areas.blur,
                                sigma: blur * state.scale,
                            },
                            state,
                        );
                        self.pool.release(child_texture);
                        (blurred, child_areas.blur)
                    } else {
                        (child_texture, child_areas.content)
                    };
                    let blurred_backdrop = if let Some(filter) = backdrop
                        && filter.blur > 0.0
                    {
                        let shape =
                            PixelRect::from_logical(filter.bounds, state.scale, state.viewport_px);
                        let padding = (filter.blur * state.scale * 3.0).ceil() as u32;
                        let target_area = shape
                            .and_then(|shape| shape.expand(padding).intersection(accumulator_area));
                        if let Some(target_area) = target_area {
                            Some((
                                self.encode_gaussian(
                                    encoder,
                                    device,
                                    BlurRequest {
                                        source: accumulator.view(),
                                        source_area: accumulator_area,
                                        target_area,
                                        sigma: filter.blur * state.scale,
                                    },
                                    state,
                                ),
                                target_area,
                            ))
                        } else {
                            None
                        }
                    } else {
                        None
                    };
                    let scissor = {
                        let mut region = child_areas.effect;
                        if let Some(filter) = backdrop
                            && let Some(shape) = PixelRect::from_logical(
                                filter.bounds,
                                state.scale,
                                state.viewport_px,
                            )
                        {
                            region = region.union(shape);
                        }
                        region
                            .intersection(accumulator_area)
                            .unwrap_or(PixelRect::EMPTY)
                    };
                    let output =
                        self.pool
                            .acquire(device, accumulator_area.width, accumulator_area.height);
                    copy_layer(encoder, &accumulator, &output, accumulator_area);
                    if !scissor.is_empty() {
                        state.stats.composite_passes += 1;
                        state.stats.composite_pixels += scissor.pixels();
                        let blurred_view = blurred_backdrop
                            .as_ref()
                            .map_or(accumulator.view(), |(texture, _)| texture.view());
                        let blur_area = blurred_backdrop
                            .as_ref()
                            .map_or(PixelRect::EMPTY, |(_, area)| *area);
                        self.record_composite(
                            encoder,
                            device,
                            output.view(),
                            CompositeSpec {
                                backdrop_view: accumulator.view(),
                                layer_view: source_texture.view(),
                                blurred_view,
                                viewport: state.viewport,
                                scale: state.scale,
                                opacity,
                                clip_index,
                                blend,
                                filter,
                                backdrop,
                                backdrop_blurred: blurred_backdrop.is_some(),
                                mask: layer.mask,
                                target_area: accumulator_area,
                                layer_area: source_area,
                                backdrop_area: accumulator_area,
                                blur_area,
                                scissor,
                            },
                            state.composite,
                        );
                    }
                    self.pool.release(source_texture);
                    if let Some((texture, _)) = blurred_backdrop {
                        self.pool.release(texture);
                    }
                    self.pool.release(accumulator);
                    accumulator = output;
                }
            }
        }
        accumulator
    }

    fn encode_gaussian(
        &mut self,
        encoder: &mut CommandEncoder,
        device: &Device,
        request: BlurRequest<'_>,
        state: &mut EncodeState<'_>,
    ) -> PooledTexture {
        let BlurRequest {
            source,
            source_area,
            target_area,
            sigma,
        } = request;
        let downsample = if sigma >= 1.0 {
            1u32 << (sigma.log2().floor() as u32).min(3)
        } else {
            1
        };
        let width = target_area.width.div_ceil(downsample).max(1);
        let height = target_area.height.div_ceil(downsample).max(1);
        let scratch = self.pool.acquire(device, width, height);
        let output = self.pool.acquire(device, width, height);
        state.stats.blur_passes += 2;
        state.stats.blur_pixels += u64::from(width) * u64::from(height) * 2;
        let target_origin = target_area.origin_f();
        let target_size = target_area.size_f();
        let horizontal = state.blur.len();
        state.blur.push(BlurUniforms {
            target_origin,
            target_size,
            source_origin: source_area.origin_f(),
            source_size: source_area.size_f(),
            direction: [1.0, 0.0],
            sigma,
            pad: [0.0; 3],
        });
        let horizontal_group = self.blur_group(device, source);
        self.blur_pass(
            encoder,
            &horizontal_group,
            scratch.view(),
            horizontal * UNIFORM_SLOT,
        );
        let vertical = state.blur.len();
        state.blur.push(BlurUniforms {
            target_origin,
            target_size,
            source_origin: target_origin,
            source_size: target_size,
            direction: [0.0, 1.0],
            sigma,
            pad: [0.0; 3],
        });
        let vertical_group = self.blur_group(device, scratch.view());
        self.blur_pass(
            encoder,
            &vertical_group,
            output.view(),
            vertical * UNIFORM_SLOT,
        );
        self.pool.release(scratch);
        output
    }

    fn blur_group(&self, device: &Device, source: &TextureView) -> BindGroup {
        device.create_bind_group(&BindGroupDescriptor {
            label: Some("spes.blur.group"),
            layout: &self.blur_layout,
            entries: &[
                BindGroupEntry {
                    binding: 0,
                    resource: BindingResource::Buffer(BufferBinding {
                        buffer: &self.blur_uniforms,
                        offset: 0,
                        size: Some(
                            NonZeroU64::new(size_of::<BlurUniforms>() as u64)
                                .expect("a uniform struct is non-empty"),
                        ),
                    }),
                },
                BindGroupEntry {
                    binding: 1,
                    resource: BindingResource::TextureView(source),
                },
                BindGroupEntry {
                    binding: 2,
                    resource: BindingResource::Sampler(&self.sampler),
                },
            ],
        })
    }

    fn blur_pass(
        &self,
        encoder: &mut CommandEncoder,
        group: &BindGroup,
        target: &TextureView,
        offset: usize,
    ) {
        let mut pass = encoder.begin_render_pass(&RenderPassDescriptor {
            label: Some("spes.blur"),
            color_attachments: &[Some(RenderPassColorAttachment {
                view: target,
                depth_slice: None,
                resolve_target: None,
                ops: Operations {
                    load: LoadOp::Clear(wgpu::Color::TRANSPARENT),
                    store: StoreOp::Store,
                },
            })],
            ..Default::default()
        });
        pass.set_pipeline(&self.blur_pipeline);
        pass.set_bind_group(0, group, &[offset as u32]);
        pass.draw(0..3, 0..1);
    }

    fn record_composite(
        &self,
        encoder: &mut CommandEncoder,
        device: &Device,
        output: &TextureView,
        spec: CompositeSpec<'_>,
        composite_data: &mut Vec<CompositeUniforms>,
    ) {
        let slot = composite_data.len();
        let (backdrop_inverse, backdrop_inverse_translate) =
            spec.backdrop
                .map_or(([1.0, 0.0, 0.0, 1.0], [0.0; 4]), |backdrop| {
                    let inverse = backdrop.transform.inverse();
                    (
                        [inverse.m11, inverse.m12, inverse.m21, inverse.m22],
                        [inverse.tx, inverse.ty, 0.0, 0.0],
                    )
                });
        let mut filter_flags = 0u32;
        if !spec.filter.is_identity() {
            filter_flags |= 1;
        }
        if spec
            .backdrop
            .is_some_and(|backdrop| !backdrop.filter.is_identity())
        {
            filter_flags |= 2;
        }
        if spec.backdrop_blurred {
            filter_flags |= 4;
        }
        let (mask_params, mask_inverse, mask_inverse_translate, mask_rect) = match spec.mask {
            Some(mask) => {
                let inverse = mask.transform.inverse();
                (
                    [
                        mask.gradient,
                        u32::from(mask.mode == spes_document::MaskMode::Luminance),
                        0,
                        0,
                    ],
                    [inverse.m11, inverse.m12, inverse.m21, inverse.m22],
                    [inverse.tx, inverse.ty, 0.0, 0.0],
                    mask.rect.as_array(),
                )
            }
            None => ([0, 0, 0, 0], [1.0, 0.0, 0.0, 1.0], [0.0; 4], [0.0; 4]),
        };
        composite_data.push(CompositeUniforms {
            viewport: [spec.viewport.width, spec.viewport.height],
            scale: spec.scale,
            opacity: spec.opacity,
            clip_index: spec.clip_index,
            blend_mode: spec.blend.index(),
            has_backdrop: u32::from(spec.backdrop.is_some()),
            filter_flags,
            backdrop_shape: spec
                .backdrop
                .map_or([0.0; 4], |backdrop| backdrop.shape.as_array()),
            backdrop_radii: spec
                .backdrop
                .map_or([0.0; 4], |backdrop| backdrop.radii.as_array()),
            backdrop_corner_shape: spec
                .backdrop
                .map_or([1.0; 4], |backdrop| backdrop.corner_shape),
            target_origin: spec.target_area.origin_f(),
            target_size: spec.target_area.size_f(),
            layer_origin: spec.layer_area.origin_f(),
            layer_size: spec.layer_area.size_f(),
            backdrop_origin: spec.backdrop_area.origin_f(),
            backdrop_size: spec.backdrop_area.size_f(),
            blur_origin: spec.blur_area.origin_f(),
            blur_size: spec.blur_area.size_f(),
            backdrop_inverse,
            backdrop_inverse_translate,
            layer_filter: spec.filter.rows(),
            backdrop_filter: spec
                .backdrop
                .map_or(spes_document::FilterMatrix::IDENTITY.rows(), |backdrop| {
                    backdrop.filter.rows()
                }),
            mask_params,
            mask_inverse,
            mask_inverse_translate,
            mask_rect,
        });
        let group = device.create_bind_group(&BindGroupDescriptor {
            label: Some("spes.composite.group"),
            layout: &self.composite_layout,
            entries: &[
                BindGroupEntry {
                    binding: 0,
                    resource: BindingResource::Buffer(BufferBinding {
                        buffer: &self.composite_uniforms,
                        offset: 0,
                        size: Some(
                            NonZeroU64::new(size_of::<CompositeUniforms>() as u64)
                                .expect("a uniform struct is non-empty"),
                        ),
                    }),
                },
                BindGroupEntry {
                    binding: 1,
                    resource: BindingResource::TextureView(spec.backdrop_view),
                },
                BindGroupEntry {
                    binding: 2,
                    resource: BindingResource::TextureView(spec.layer_view),
                },
                BindGroupEntry {
                    binding: 3,
                    resource: BindingResource::TextureView(spec.blurred_view),
                },
                BindGroupEntry {
                    binding: 4,
                    resource: self.resources.buffers.clips.as_entire_binding(),
                },
                BindGroupEntry {
                    binding: 5,
                    resource: BindingResource::Sampler(&self.sampler),
                },
                BindGroupEntry {
                    binding: 6,
                    resource: self.resources.buffers.paths.as_entire_binding(),
                },
                BindGroupEntry {
                    binding: 7,
                    resource: self.resources.buffers.gradients.as_entire_binding(),
                },
                BindGroupEntry {
                    binding: 8,
                    resource: self.resources.buffers.gradient_stops.as_entire_binding(),
                },
            ],
        });
        let scissor_x = spec.scissor.x - spec.target_area.x;
        let scissor_y = spec.scissor.y - spec.target_area.y;
        let mut pass = encoder.begin_render_pass(&RenderPassDescriptor {
            label: Some("spes.composite"),
            color_attachments: &[Some(RenderPassColorAttachment {
                view: output,
                depth_slice: None,
                resolve_target: None,
                ops: Operations {
                    load: LoadOp::Load,
                    store: StoreOp::Store,
                },
            })],
            ..Default::default()
        });
        pass.set_pipeline(&self.composite_pipeline);
        pass.set_bind_group(0, &group, &[(slot * UNIFORM_SLOT) as u32]);
        pass.set_scissor_rect(
            scissor_x,
            scissor_y,
            spec.scissor.width,
            spec.scissor.height,
        );
        pass.draw(0..3, 0..1);
    }
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
struct PixelRect {
    x: u32,
    y: u32,
    width: u32,
    height: u32,
}

impl PixelRect {
    const EMPTY: Self = Self {
        x: 0,
        y: 0,
        width: 0,
        height: 0,
    };

    const fn new(x: u32, y: u32, width: u32, height: u32) -> Self {
        Self {
            x,
            y,
            width,
            height,
        }
    }

    fn from_logical(rect: Rect, scale: f32, viewport: [u32; 2]) -> Option<Self> {
        if rect.is_empty() {
            return None;
        }
        let max_x = viewport[0] as f32;
        let max_y = viewport[1] as f32;
        let left = (rect.origin.x * scale).floor().clamp(0.0, max_x) as u32;
        let top = (rect.origin.y * scale).floor().clamp(0.0, max_y) as u32;
        let right = (rect.right() * scale).ceil().clamp(0.0, max_x) as u32;
        let bottom = (rect.bottom() * scale).ceil().clamp(0.0, max_y) as u32;
        (right > left && bottom > top).then(|| Self::new(left, top, right - left, bottom - top))
    }

    fn is_empty(self) -> bool {
        self.width == 0 || self.height == 0
    }

    fn pixels(self) -> u64 {
        u64::from(self.width) * u64::from(self.height)
    }

    fn origin_f(self) -> [f32; 2] {
        [self.x as f32, self.y as f32]
    }

    fn size_f(self) -> [f32; 2] {
        [self.width as f32, self.height as f32]
    }

    fn intersection(self, other: Self) -> Option<Self> {
        if self.is_empty() || other.is_empty() {
            return None;
        }
        let left = self.x.max(other.x);
        let top = self.y.max(other.y);
        let right = (self.x + self.width).min(other.x + other.width);
        let bottom = (self.y + self.height).min(other.y + other.height);
        (right > left && bottom > top).then(|| Self::new(left, top, right - left, bottom - top))
    }

    fn union(self, other: Self) -> Self {
        if self.is_empty() {
            return other;
        }
        if other.is_empty() {
            return self;
        }
        let left = self.x.min(other.x);
        let top = self.y.min(other.y);
        let right = (self.x + self.width).max(other.x + other.width);
        let bottom = (self.y + self.height).max(other.y + other.height);
        Self::new(left, top, right - left, bottom - top)
    }

    fn expand(self, padding: u32) -> Self {
        if self.is_empty() {
            return self;
        }
        Self::new(
            self.x.saturating_sub(padding),
            self.y.saturating_sub(padding),
            self.width + padding * 2,
            self.height + padding * 2,
        )
    }
}

#[derive(Clone, Copy, Debug, Default)]
struct LayerAreas {
    content: PixelRect,
    effect: PixelRect,
    blur: PixelRect,
}

fn layer_areas(scene: &Scene, viewport: [u32; 2], scale: f32) -> Vec<LayerAreas> {
    let full = PixelRect::new(0, 0, viewport[0], viewport[1]);
    let mut result = Vec::with_capacity(scene.layers().len());
    for (index, layer) in scene.layers().iter().enumerate() {
        if index == 0 {
            result.push(LayerAreas {
                content: full,
                effect: full,
                blur: full,
            });
            continue;
        }
        let content = PixelRect::from_logical(layer.content_bounds, scale, viewport)
            .unwrap_or(PixelRect::EMPTY);
        let effect =
            PixelRect::from_logical(layer.bounds, scale, viewport).unwrap_or(PixelRect::EMPTY);
        let blur = if layer.blur > 0.0 && !layer.content_bounds.is_empty() {
            let padding = (layer.blur * 3.0).ceil();
            let expanded = Rect::new(
                layer.content_bounds.origin.x - padding,
                layer.content_bounds.origin.y - padding,
                layer.content_bounds.size.width + padding * 2.0,
                layer.content_bounds.size.height + padding * 2.0,
            );
            let clipped = expanded
                .intersection(layer.clip_bounds)
                .unwrap_or(Rect::ZERO);
            PixelRect::from_logical(clipped, scale, viewport).unwrap_or(content)
        } else {
            content
        };
        result.push(LayerAreas {
            content,
            effect,
            blur,
        });
    }
    result
}

fn copy_layer(
    encoder: &mut CommandEncoder,
    source: &PooledTexture,
    target: &PooledTexture,
    area: PixelRect,
) {
    encoder.copy_texture_to_texture(
        wgpu::TexelCopyTextureInfo {
            texture: source.texture(),
            mip_level: 0,
            origin: Origin3d::ZERO,
            aspect: TextureAspect::All,
        },
        wgpu::TexelCopyTextureInfo {
            texture: target.texture(),
            mip_level: 0,
            origin: Origin3d::ZERO,
            aspect: TextureAspect::All,
        },
        Extent3d {
            width: area.width,
            height: area.height,
            depth_or_array_layers: 1,
        },
    );
}

struct EncodeState<'a> {
    viewport_px: [u32; 2],
    viewport: Size,
    scale: f32,
    areas: &'a [LayerAreas],
    layer_uniforms: &'a mut Vec<LayerUniforms>,
    composite: &'a mut Vec<CompositeUniforms>,
    blur: &'a mut Vec<BlurUniforms>,
    stats: &'a mut FrameStats,
}

struct BlurRequest<'a> {
    source: &'a TextureView,
    source_area: PixelRect,
    target_area: PixelRect,
    sigma: f32,
}

struct CompositeSpec<'a> {
    backdrop_view: &'a TextureView,
    layer_view: &'a TextureView,
    blurred_view: &'a TextureView,
    viewport: Size,
    scale: f32,
    opacity: f32,
    clip_index: u32,
    blend: BlendMode,
    filter: spes_document::FilterMatrix,
    backdrop: Option<Backdrop>,
    backdrop_blurred: bool,
    mask: Option<MaskLayer>,
    target_area: PixelRect,
    layer_area: PixelRect,
    backdrop_area: PixelRect,
    blur_area: PixelRect,
    scissor: PixelRect,
}

fn clear_layer(encoder: &mut CommandEncoder, view: &TextureView) {
    let _pass = encoder.begin_render_pass(&RenderPassDescriptor {
        label: Some("spes.layer.clear"),
        color_attachments: &[Some(RenderPassColorAttachment {
            view,
            depth_slice: None,
            resolve_target: None,
            ops: Operations {
                load: LoadOp::Clear(wgpu::Color::TRANSPARENT),
                store: StoreOp::Store,
            },
        })],
        ..Default::default()
    });
}

fn dynamic_uniform_buffer(device: &Device, label: &str, slots: usize) -> Buffer {
    device.create_buffer(&BufferDescriptor {
        label: Some(label),
        size: (slots * UNIFORM_SLOT) as u64,
        usage: BufferUsages::UNIFORM | BufferUsages::COPY_DST,
        mapped_at_creation: false,
    })
}

fn ensure_uniform_slots(
    device: &Device,
    buffer: &mut Buffer,
    slots: &mut usize,
    needed: usize,
    initial: usize,
    label: &str,
) {
    if needed <= *slots {
        return;
    }
    let next = needed.next_power_of_two().max(initial);
    *buffer = dynamic_uniform_buffer(device, label, next);
    *slots = next;
}

fn storage_buffer(device: &Device, label: &str, size: u64) -> Buffer {
    device.create_buffer(&BufferDescriptor {
        label: Some(label),
        size,
        usage: BufferUsages::STORAGE,
        mapped_at_creation: false,
    })
}

fn uniform_entry(binding: u32, visibility: ShaderStages) -> BindGroupLayoutEntry {
    BindGroupLayoutEntry {
        binding,
        visibility,
        ty: BindingType::Buffer {
            ty: BufferBindingType::Uniform,
            has_dynamic_offset: false,
            min_binding_size: None,
        },
        count: None,
    }
}

fn dynamic_uniform_entry(binding: u32, visibility: ShaderStages) -> BindGroupLayoutEntry {
    BindGroupLayoutEntry {
        binding,
        visibility,
        ty: BindingType::Buffer {
            ty: BufferBindingType::Uniform,
            has_dynamic_offset: true,
            min_binding_size: None,
        },
        count: None,
    }
}

fn texture_entry(binding: u32) -> BindGroupLayoutEntry {
    BindGroupLayoutEntry {
        binding,
        visibility: ShaderStages::FRAGMENT,
        ty: BindingType::Texture {
            sample_type: TextureSampleType::Float { filterable: true },
            view_dimension: TextureViewDimension::D2,
            multisampled: false,
        },
        count: None,
    }
}

fn texture_array_entry(binding: u32) -> BindGroupLayoutEntry {
    BindGroupLayoutEntry {
        binding,
        visibility: ShaderStages::FRAGMENT,
        ty: BindingType::Texture {
            sample_type: TextureSampleType::Float { filterable: true },
            view_dimension: TextureViewDimension::D2Array,
            multisampled: false,
        },
        count: None,
    }
}

fn sampler_entry(binding: u32) -> BindGroupLayoutEntry {
    BindGroupLayoutEntry {
        binding,
        visibility: ShaderStages::FRAGMENT,
        ty: BindingType::Sampler(SamplerBindingType::Filtering),
        count: None,
    }
}

fn storage_entry(
    binding: u32,
    ty: BufferBindingType,
    visibility: ShaderStages,
) -> BindGroupLayoutEntry {
    BindGroupLayoutEntry {
        binding,
        visibility,
        ty: BindingType::Buffer {
            ty,
            has_dynamic_offset: false,
            min_binding_size: None,
        },
        count: None,
    }
}

fn compute_pipeline(
    device: &Device,
    layout: &PipelineLayout,
    shader: &wgpu::ShaderModule,
    label: &str,
    entry: &str,
) -> ComputePipeline {
    device.create_compute_pipeline(&ComputePipelineDescriptor {
        label: Some(label),
        layout: Some(layout),
        module: shader,
        entry_point: Some(entry),
        compilation_options: Default::default(),
        cache: None,
    })
}

fn blit_fragment(format: TextureFormat, color_space: ColorSpace) -> &'static str {
    match (color_space, format.is_srgb()) {
        (ColorSpace::Srgb, true) => "fs_main",
        (ColorSpace::Srgb, false) => "fs_srgb",
        (ColorSpace::DisplayP3, _) => "fs_display_p3",
        (ColorSpace::ExtendedSrgbLinear, _) => "fs_linear",
        (ColorSpace::ExtendedSrgb, _) => "fs_extended_srgb",
        (ColorSpace::ExtendedDisplayP3, _) => "fs_extended_display_p3",
        (ColorSpace::Bt2100Pq, _) => "fs_bt2100_pq",
        (ColorSpace::Bt2100Hlg, _) => "fs_bt2100_hlg",
    }
}

fn fullscreen_pipeline(
    device: &Device,
    layout: &PipelineLayout,
    shader: &wgpu::ShaderModule,
    label: &str,
    vertex_entry: &str,
    fragment_entry: &str,
    format: TextureFormat,
) -> RenderPipeline {
    device.create_render_pipeline(&RenderPipelineDescriptor {
        label: Some(label),
        layout: Some(layout),
        vertex: VertexState {
            module: shader,
            entry_point: Some(vertex_entry),
            compilation_options: Default::default(),
            buffers: &[],
        },
        primitive: PrimitiveState {
            topology: PrimitiveTopology::TriangleList,
            cull_mode: None,
            ..Default::default()
        },
        depth_stencil: None,
        multisample: MultisampleState::default(),
        fragment: Some(FragmentState {
            module: shader,
            entry_point: Some(fragment_entry),
            compilation_options: Default::default(),
            targets: &[Some(ColorTargetState {
                format,
                blend: None,
                write_mask: ColorWrites::ALL,
            })],
        }),
        multiview_mask: None,
        cache: None,
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use spes_color::{Color, OutputEncoding};
    use spes_data::Store;
    use spes_document::parse_document;
    use spes_gpu::{AdapterKind, Backend};
    use spes_image::{ImageData, ImageSource, ImageStore};
    use spes_layout::LayoutEngine;
    use spes_paint::{PaintInput, Painter};
    use spes_text::TextEngine;
    use spes_ui::{Ui, UiResources};
    use std::sync::Arc;

    fn paint_with_atlas(
        text: &str,
        width: f32,
        height: f32,
        scale: f32,
        atlas: &mut GlyphAtlas,
    ) -> Scene {
        let file = parse_document(text);
        let store = Store::new(file.data);
        let resolved = file.document.resolve(&store);
        let mut engine = TextEngine::new();
        let mut layout = LayoutEngine::new();
        layout.rebuild(
            &file.document,
            &resolved,
            &mut engine,
            Size::new(width, height),
        );
        let mut editors = std::collections::HashMap::new();
        let mut images = spes_image::ImageStore::new();
        images.begin_frame();
        let mut image_atlas = spes_image::ImageAtlas::new(256);
        Painter::new(PaintInput {
            document: &file.document,
            resolved: &resolved,
            layout: &layout,
            editors: &mut editors,
            rich_editors: &mut std::collections::HashMap::new(),
            focused: None,
            focus_visible: false,
            spell: &HashMap::new(),
            search: &HashMap::new(),
            text: &mut engine,
            atlas,
            images: &mut images,
            image_atlas: &mut image_atlas,
            image_frames: &std::collections::HashMap::new(),
            color_scheme: spes_color::ColorScheme::Light,
            scale,
            viewport: Size::new(width, height),
        })
        .paint()
    }

    fn paint(text: &str, width: f32, height: f32, scale: f32) -> (Scene, GlyphAtlas) {
        let mut atlas = GlyphAtlas::new(512);
        let scene = paint_with_atlas(text, width, height, scale, &mut atlas);
        (scene, atlas)
    }

    fn open_backend(backend: Backend) -> Option<GpuDevice> {
        match GpuDevice::open_backend(backend).or_else(|_| GpuDevice::open_software(backend)) {
            Ok(gpu) => {
                eprintln!("rendering with {:?} on {}", gpu.backend(), gpu.info().name);
                Some(gpu)
            }
            Err(_) => None,
        }
    }

    fn available_devices() -> Vec<GpuDevice> {
        let mut devices = Vec::new();
        for backend in Backend::ALL {
            for kind in AdapterKind::ALL {
                if let Ok(gpu) = GpuDevice::open_adapter(backend, kind) {
                    eprintln!(
                        "validating {:?} {} adapter on {} ({:?})",
                        backend,
                        kind.name(),
                        gpu.info().name,
                        gpu.info().device_type
                    );
                    devices.push(gpu);
                }
            }
        }
        devices
    }

    fn pixel(pixels: &[u8], width: u32, x: u32, y: u32) -> [u8; 4] {
        let offset = ((y * width + x) * 4) as usize;
        [
            pixels[offset],
            pixels[offset + 1],
            pixels[offset + 2],
            pixels[offset + 3],
        ]
    }

    fn render_ui_target(
        renderer: &mut Renderer,
        ui: &Ui,
        gpu: &GpuDevice,
        target: RenderTarget<'_>,
        viewport: Size,
        scale: f32,
    ) {
        let resource_handle = ui.resources();
        let resources = resource_handle
            .lock()
            .expect("ui resources are not borrowed recursively");
        renderer.render_with_images(
            gpu,
            target,
            viewport,
            scale,
            RenderFrame {
                scene: ui.scene(),
                atlas: resources.atlas(),
                images: Some(resources.image_atlas()),
                timing: FrameTiming::default(),
            },
        );
    }

    fn render_ui(ui: &mut Ui, gpu: &GpuDevice, width: u32, height: u32) -> Vec<u8> {
        let target = Offscreen::new(gpu.device(), width, height);
        let mut renderer = Renderer::new(gpu);
        render_ui_target(
            &mut renderer,
            ui,
            gpu,
            target.target(),
            Size::new(width as f32, height as f32),
            1.0,
        );
        target.read_rgba8(gpu)
    }

    fn pixel_f32(pixels: &[[f32; 4]], width: u32, x: u32, y: u32) -> [f32; 4] {
        pixels[(y * width + x) as usize]
    }

    fn set_background(ui: &mut Ui, name: &str, color: Color) {
        let id = ui.document().find(name).expect("the styled node exists");
        let mut style = ui.document().node(id).style().clone();
        style.background = spes_document::Background::solid(color);
        ui.document_mut().set_style(id, style);
        ui.update();
    }

    #[test]
    fn renders_linear_blending_and_color_spaces_consistently_across_backends() {
        let source = r##"
            [ui]
            width = 64
            height = 64
            background = "#0000ff"

            [[ui.children]]
            name = "swatch"
            position = "absolute"
            left = 0
            top = 0
            width = 64
            height = 64
            background = "#ff000040"
            "##;
        let expected = [0.25098, 0.0, 0.74902, 1.0];
        let expected_bytes = Color::linear(expected[0], expected[1], expected[2], 1.0).to_rgba8();
        let devices = available_devices();
        assert!(
            !devices.is_empty(),
            "at least one modern hardware or software adapter is available"
        );
        for gpu in devices {
            let name = gpu.info().name.clone();
            let ui = Ui::from_toml(source, Size::new(64.0, 64.0));
            let mut renderer = Renderer::new(&gpu);
            let srgb_target = Offscreen::new(gpu.device(), 64, 64);
            render_ui_target(
                &mut renderer,
                &ui,
                &gpu,
                srgb_target.target(),
                Size::new(64.0, 64.0),
                1.0,
            );
            let srgb_bytes = srgb_target.read_rgba8(&gpu);
            let srgb_pixel = pixel(&srgb_bytes, 64, 32, 32);
            for channel in 0..3 {
                assert!(
                    i16::from(srgb_pixel[channel]).abs_diff(i16::from(expected_bytes[channel]))
                        <= 2,
                    "sRGB blending on {name}: {srgb_pixel:?} expected {expected_bytes:?}"
                );
            }
            let encoded_target = Offscreen::with_output(
                gpu.device(),
                64,
                64,
                TextureFormat::Rgba8Unorm,
                OutputEncoding::srgb(),
            );
            render_ui_target(
                &mut renderer,
                &ui,
                &gpu,
                encoded_target.target(),
                Size::new(64.0, 64.0),
                1.0,
            );
            let encoded_bytes = encoded_target.read_rgba8(&gpu);
            let encoded_pixel = pixel(&encoded_bytes, 64, 32, 32);
            for channel in 0..3 {
                assert!(
                    i16::from(encoded_pixel[channel]).abs_diff(i16::from(srgb_pixel[channel])) <= 1,
                    "encoded sRGB target on {name}: {encoded_pixel:?} vs {srgb_pixel:?}"
                );
            }
            let linear_encoding =
                OutputEncoding::new(ColorSpace::ExtendedSrgbLinear, 203.0, 1000.0);
            let linear_target = Offscreen::with_output(
                gpu.device(),
                64,
                64,
                TextureFormat::Rgba16Float,
                linear_encoding,
            );
            render_ui_target(
                &mut renderer,
                &ui,
                &gpu,
                linear_target.target(),
                Size::new(64.0, 64.0),
                1.0,
            );
            let linear_pixels = linear_target.read_rgba16_float(&gpu);
            let linear_pixel = pixel_f32(&linear_pixels, 64, 32, 32);
            for channel in 0..4 {
                assert!(
                    (linear_pixel[channel] - expected[channel]).abs() < 2e-3,
                    "linear blending on {name}: {linear_pixel:?} expected {expected:?}"
                );
            }
            let mut ui_wide = Ui::from_toml(source, Size::new(64.0, 64.0));
            set_background(&mut ui_wide, "swatch", Color::linear(1.0, 0.0, 0.0, 1.0));
            let wide_encoding = OutputEncoding::new(ColorSpace::DisplayP3, 203.0, 1000.0);
            let wide_target = Offscreen::with_output(
                gpu.device(),
                64,
                64,
                TextureFormat::Rgba8Unorm,
                wide_encoding,
            );
            render_ui_target(
                &mut renderer,
                &ui_wide,
                &gpu,
                wide_target.target(),
                Size::new(64.0, 64.0),
                1.0,
            );
            let wide_bytes = wide_target.read_rgba8(&gpu);
            let wide_pixel = pixel(&wide_bytes, 64, 32, 32);
            let expected_p3 = Color::linear(1.0, 0.0, 0.0, 1.0)
                .encode(wide_encoding)
                .map(|channel| (channel.clamp(0.0, 1.0) * 255.0).round() as u8);
            for channel in 0..3 {
                assert!(
                    i16::from(wide_pixel[channel]).abs_diff(i16::from(expected_p3[channel])) <= 2,
                    "Display P3 encoding on {name}: {wide_pixel:?} expected {expected_p3:?}"
                );
            }
            let hdr_color = Color::linear(2.0, 0.5, 0.25, 1.0);
            let mut ui_hdr = Ui::from_toml(source, Size::new(64.0, 64.0));
            set_background(&mut ui_hdr, "swatch", hdr_color);
            let extended_encoding =
                OutputEncoding::new(ColorSpace::ExtendedSrgbLinear, 203.0, 1000.0);
            let extended_target = Offscreen::with_output(
                gpu.device(),
                64,
                64,
                TextureFormat::Rgba16Float,
                extended_encoding,
            );
            render_ui_target(
                &mut renderer,
                &ui_hdr,
                &gpu,
                extended_target.target(),
                Size::new(64.0, 64.0),
                1.0,
            );
            let extended_pixels = extended_target.read_rgba16_float(&gpu);
            let extended_pixel = pixel_f32(&extended_pixels, 64, 32, 32);
            assert!(
                (extended_pixel[0] - 2.0).abs() < 3e-3,
                "extended linear HDR on {name}: {extended_pixel:?}"
            );
            for space in [ColorSpace::Bt2100Pq, ColorSpace::Bt2100Hlg] {
                let encoding = OutputEncoding::new(space, 203.0, 1000.0);
                let target = Offscreen::with_output(
                    gpu.device(),
                    64,
                    64,
                    TextureFormat::Rgb10a2Unorm,
                    encoding,
                );
                render_ui_target(
                    &mut renderer,
                    &ui_hdr,
                    &gpu,
                    target.target(),
                    Size::new(64.0, 64.0),
                    1.0,
                );
                let pixels = target.read_rgb10a2(&gpu);
                let actual = pixel_f32(&pixels, 64, 32, 32);
                let expected_encoded = hdr_color.encode(encoding);
                for channel in 0..3 {
                    assert!(
                        (actual[channel] - expected_encoded[channel]).abs() < 3.0 / 1023.0,
                        "{} encoding on {name}: {actual:?} expected {expected_encoded:?}",
                        space.name()
                    );
                }
                let decoded = encoding.decode([actual[0], actual[1], actual[2]]);
                assert!(
                    (decoded.r - 2.0).abs() < 0.06
                        && (decoded.g - 0.5).abs() < 0.03
                        && (decoded.b - 0.25).abs() < 0.02,
                    "{} decode on {name}: {decoded:?}",
                    space.name()
                );
            }
            let extended_srgb = OutputEncoding::new(ColorSpace::ExtendedSrgb, 203.0, 1000.0);
            let target = Offscreen::with_output(
                gpu.device(),
                64,
                64,
                TextureFormat::Rgba16Float,
                extended_srgb,
            );
            render_ui_target(
                &mut renderer,
                &ui_hdr,
                &gpu,
                target.target(),
                Size::new(64.0, 64.0),
                1.0,
            );
            let pixels = target.read_rgba16_float(&gpu);
            let actual = pixel_f32(&pixels, 64, 32, 32);
            let expected_encoded = hdr_color.encode(extended_srgb);
            for channel in 0..3 {
                assert!(
                    (actual[channel] - expected_encoded[channel]).abs() < 2e-3,
                    "extended sRGB encoding on {name}: {actual:?} expected {expected_encoded:?}"
                );
            }
        }
    }

    #[test]
    fn renders_multi_stop_gradients() {
        let source = r##"
            [ui]
            width = 80
            height = 120
            background = { stops = [
                { position = 0, color = "#ff0000" },
                { position = 0.5, color = "#00ff00" },
                { position = 1, color = "#0000ff" },
            ], direction = "vertical" }
            "##;
        for backend in Backend::ALL {
            let Some(gpu) = open_backend(backend) else {
                continue;
            };
            let mut ui = Ui::from_toml(source, Size::new(80.0, 120.0));
            let pixels = render_ui(&mut ui, &gpu, 80, 120);
            let top = pixel(&pixels, 80, 40, 2);
            let middle = pixel(&pixels, 80, 40, 60);
            let bottom = pixel(&pixels, 80, 40, 117);
            assert!(
                top[0] > 200 && top[1] < 80,
                "top stop on {backend:?}: {top:?}"
            );
            assert!(
                middle[1] > 200 && middle[0] < 80 && middle[2] < 80,
                "middle stop on {backend:?}: {middle:?}"
            );
            assert!(
                bottom[2] > 200 && bottom[0] < 80,
                "bottom stop on {backend:?}: {bottom:?}"
            );
        }
    }

    #[test]
    fn renders_radial_and_conic_gradients() {
        let source = r##"
            [ui]
            width = 120
            height = 120
            direction = "column"
            background = "#000000"

            [[ui.children]]
            width = 120
            height = 60
            background = { kind = "radial", center = [0.5, 0.5], radius = 0.5, from = "#ffffff", to = "#000000" }

            [[ui.children]]
            width = 120
            height = 60
            background = { kind = "conic", center = [0.5, 0.5], start_angle = 0, stops = [
                { position = 0, color = "#ff0000" },
                { position = 0.25, color = "#00ff00" },
                { position = 0.5, color = "#0000ff" },
                { position = 1, color = "#ff0000" },
            ] }
            "##;
        for backend in Backend::ALL {
            let Some(gpu) = open_backend(backend) else {
                continue;
            };
            let mut ui = Ui::from_toml(source, Size::new(120.0, 120.0));
            let pixels = render_ui(&mut ui, &gpu, 120, 120);
            let center = pixel(&pixels, 120, 60, 30);
            assert!(
                center[0] > 230 && center[1] > 230 && center[2] > 230,
                "radial center on {backend:?}: {center:?}"
            );
            let edge = pixel(&pixels, 120, 2, 30);
            assert!(
                edge[0] < 20 && edge[1] < 20 && edge[2] < 20,
                "radial edge on {backend:?}: {edge:?}"
            );
            let top = pixel(&pixels, 120, 60, 70);
            assert!(
                top[0] > 220 && top[1] < 40 && top[2] < 40,
                "conic top on {backend:?}: {top:?}"
            );
            let right = pixel(&pixels, 120, 80, 90);
            assert!(
                right[1] > 220 && right[0] < 40 && right[2] < 40,
                "conic right on {backend:?}: {right:?}"
            );
            let bottom = pixel(&pixels, 120, 60, 110);
            assert!(
                bottom[2] > 220 && bottom[0] < 40,
                "conic bottom on {backend:?}: {bottom:?}"
            );
        }
    }

    #[test]
    fn renders_shadows_and_rounded_clipping() {
        let source = r##"
            [ui]
            width = 180
            height = 130
            background = "#000000"

            [[ui.children]]
            name = "clip"
            position = "absolute"
            left = 16
            top = 16
            width = 80
            height = 80
            radius = 30
            overflow = "hidden"

            [[ui.children.children]]
            position = "absolute"
            left = 0
            top = 0
            width = 80
            height = 80
            background = "#00ff00"

            [[ui.children]]
            name = "shadowed"
            position = "absolute"
            left = 120
            top = 24
            width = 40
            height = 30
            radius = 6
            background = "#0000ff"
            box_shadow = { x = 0, y = 12, blur = 8, spread = 0, color = "#ffffffcc" }
            "##;
        for backend in Backend::ALL {
            let Some(gpu) = open_backend(backend) else {
                continue;
            };
            let mut ui = Ui::from_toml(source, Size::new(180.0, 130.0));
            let pixels = render_ui(&mut ui, &gpu, 180, 130);
            let corner = pixel(&pixels, 180, 18, 18);
            assert!(
                corner[1] < 30,
                "rounded clip corner on {backend:?}: {corner:?}"
            );
            let center = pixel(&pixels, 180, 56, 56);
            assert!(
                center[1] > 200 && center[0] < 60,
                "rounded clip center on {backend:?}: {center:?}"
            );
            let face = pixel(&pixels, 180, 140, 39);
            assert!(
                face[2] > 200 && face[0] < 60,
                "shadowed face on {backend:?}: {face:?}"
            );
            let halo = pixel(&pixels, 180, 140, 70);
            assert!(
                halo[0] > 40 && halo[1] > 40 && halo[2] > 40,
                "shadow halo on {backend:?}: {halo:?}"
            );
            let far = pixel(&pixels, 180, 140, 115);
            assert!(
                far[0] < 20 && far[1] < 20 && far[2] < 20,
                "shadow falloff on {backend:?}: {far:?}"
            );
        }
    }

    #[test]
    fn renders_rasters_svg_icons_and_nine_slice() {
        let mut pixels = vec![0u8; 12 * 12 * 4];
        for y in 0..12 {
            for x in 0..12 {
                let offset = (y * 12 + x) * 4;
                let center = (4..8).contains(&x) && (4..8).contains(&y);
                pixels[offset] = if center { 0 } else { 255 };
                pixels[offset + 1] = if center { 255 } else { 0 };
                pixels[offset + 2] = 0;
                pixels[offset + 3] = 255;
            }
        }
        let svg = r##"<svg xmlns="http://www.w3.org/2000/svg" width="10" height="10"><circle cx="5" cy="5" r="5" fill="#ff00ff"/></svg>"##;
        let source = r##"
            [ui]
            width = 160
            height = 80
            background = "#000000"

            [[ui.children]]
            name = "nine"
            position = "absolute"
            left = 4
            top = 4
            width = 60
            height = 60
            background = { image = "sliced", slice = 3 }

            [[ui.children]]
            name = "icon"
            position = "absolute"
            left = 100
            top = 10
            width = 50
            height = 50
            background = { image = "dot", fit = "contain" }
            "##;
        for backend in Backend::ALL {
            let Some(gpu) = open_backend(backend) else {
                continue;
            };
            let mut images = ImageStore::new();
            images.insert(
                "sliced",
                ImageSource::Raster(ImageData::new(12, 12, pixels.clone())),
            );
            images.insert("dot", ImageSource::Vector(svg.into()));
            let mut ui = Ui::from_toml_with_images(source, Size::new(160.0, 80.0), images);
            let deadline = Instant::now() + std::time::Duration::from_secs(5);
            loop {
                ui.update();
                let ready = ui
                    .scene()
                    .instances()
                    .iter()
                    .filter(|instance| instance.kind == spes_paint::KIND_IMAGE)
                    .count()
                    == 10;
                if ready {
                    break;
                }
                assert!(Instant::now() < deadline, "image scene became ready");
                std::thread::sleep(std::time::Duration::from_millis(1));
            }
            let rendered = render_ui(&mut ui, &gpu, 160, 80);
            let corner = pixel(&rendered, 160, 5, 5);
            assert!(
                corner[0] > 180 && corner[1] < 80,
                "nine-slice corner on {backend:?}: {corner:?}"
            );
            let center = pixel(&rendered, 160, 34, 34);
            assert!(
                center[1] > 180 && center[0] < 80,
                "nine-slice center on {backend:?}: {center:?}"
            );
            let icon_center = pixel(&rendered, 160, 125, 35);
            assert!(
                icon_center[0] > 180 && icon_center[2] > 180 && icon_center[1] < 80,
                "svg icon center on {backend:?}: {icon_center:?}"
            );
            let icon_corner = pixel(&rendered, 160, 102, 12);
            assert!(
                icon_corner[0] < 40 && icon_corner[2] < 40,
                "svg icon corner on {backend:?}: {icon_corner:?}"
            );
        }
    }

    #[test]
    fn renders_shapes_and_text_on_modern_backends() {
        let document = r##"
            [data]
            label = "Spes"

            [ui]
            width = 160
            height = 96
            background = "#202020"

            [[ui.children]]
            name = "card"
            width = 80
            height = 60
            position = "absolute"
            left = 20
            top = 20
            background = "#ff0000"
            radius = 16

            [[ui.children]]
            name = "label"
            width = 120
            height = 30
            position = "absolute"
            left = 20
            top = 56
            text = "{label}"
            color = "#ffffff"
            font_size = 20
            "##;
        let (scene, atlas) = paint(document, 160.0, 96.0, 1.0);
        for backend in Backend::ALL {
            let Some(gpu) = open_backend(backend) else {
                continue;
            };
            let target = Offscreen::new(gpu.device(), 160, 96);
            let mut renderer = Renderer::new(&gpu);
            renderer.render(
                &gpu,
                target.target(),
                Size::new(160.0, 96.0),
                1.0,
                &scene,
                &atlas,
            );
            let pixels = target.read_rgba8(&gpu);
            let corner = pixel(&pixels, 160, 21, 21);
            assert!(
                corner[3] == 0 || corner[0] > 10,
                "corner antialias on {backend:?}: {corner:?}"
            );
            let center = pixel(&pixels, 160, 60, 50);
            assert!(
                center[0] > 230 && center[1] < 20 && center[2] < 20,
                "card center on {backend:?}: {center:?}"
            );
            let outside = pixel(&pixels, 160, 150, 80);
            assert!(
                outside[0] > 20 && outside[0] < 50,
                "background on {backend:?}: {outside:?}"
            );
            let text_pixels = (0..96)
                .flat_map(|y| (0..160).map(move |x| (x, y)))
                .filter(|(x, y)| {
                    let value = pixel(&pixels, 160, *x, *y);
                    *y > 56 && value[0] > 180 && value[1] > 180 && value[2] > 180
                })
                .count();
            assert!(
                text_pixels > 10,
                "text coverage on {backend:?}: {text_pixels}"
            );
        }
    }

    #[test]
    fn renders_transformed_nodes_and_rotated_clipping() {
        let source = r##"
            [ui]
            width = 180
            height = 100
            background = "#000000"

            [[ui.children]]
            name = "rotated"
            position = "absolute"
            left = 40
            top = 40
            width = 80
            height = 20
            background = "#ff0000"
            rotate = 90

            [[ui.children]]
            name = "clipped"
            position = "absolute"
            left = 120
            top = 30
            width = 40
            height = 40
            overflow = "hidden"
            rotate = 45

            [[ui.children.children]]
            position = "absolute"
            left = 0
            top = 0
            width = 40
            height = 60
            background = "#00ff00"
            "##;
        for backend in Backend::ALL {
            let Some(gpu) = open_backend(backend) else {
                continue;
            };
            let mut ui = Ui::from_toml(source, Size::new(180.0, 100.0));
            let rendered = render_ui(&mut ui, &gpu, 180, 100);
            let rotated = pixel(&rendered, 180, 80, 20);
            assert!(
                rotated[0] > 200 && rotated[1] < 60 && rotated[2] < 60,
                "rotated fill on {backend:?}: {rotated:?}"
            );
            let outside = pixel(&rendered, 180, 50, 50);
            assert!(
                outside[0] < 30 && outside[1] < 30 && outside[2] < 30,
                "rotated outside on {backend:?}: {outside:?}"
            );
            let center = pixel(&rendered, 180, 140, 50);
            assert!(
                center[1] > 200 && center[0] < 60,
                "rotated clip center on {backend:?}: {center:?}"
            );
            let clipped = pixel(&rendered, 180, 158, 68);
            assert!(
                clipped[1] < 30 && clipped[0] < 30 && clipped[2] < 30,
                "rotated clip edge on {backend:?}: {clipped:?}"
            );
        }
    }

    #[test]
    fn renders_per_edge_border_widths_and_colors() {
        let source = r##"
            [ui]
            width = 120
            height = 80
            background = "#000000"

            [[ui.children]]
            name = "box"
            position = "absolute"
            left = 20
            top = 10
            width = 60
            height = 44
            background = "#808080"
            border_width = { top = 8, right = 6, bottom = 4, left = 2 }
            border_color = ["#ff0000", "#00ff00", "#0000ff", "#ffffff"]
            "##;
        for backend in Backend::ALL {
            let Some(gpu) = open_backend(backend) else {
                continue;
            };
            let mut ui = Ui::from_toml(source, Size::new(120.0, 80.0));
            let pixels = render_ui(&mut ui, &gpu, 120, 80);
            let top = pixel(&pixels, 120, 50, 12);
            let right = pixel(&pixels, 120, 77, 32);
            let bottom = pixel(&pixels, 120, 50, 51);
            let left = pixel(&pixels, 120, 21, 32);
            let center = pixel(&pixels, 120, 50, 32);
            assert!(
                top[0] > 200 && top[1] < 40 && top[2] < 40,
                "top border on {backend:?}: {top:?}"
            );
            assert!(
                right[1] > 200 && right[0] < 40 && right[2] < 40,
                "right border on {backend:?}: {right:?}"
            );
            assert!(
                bottom[2] > 200 && bottom[0] < 40 && bottom[1] < 40,
                "bottom border on {backend:?}: {bottom:?}"
            );
            assert!(
                left[0] > 200 && left[1] > 200 && left[2] > 200,
                "left border on {backend:?}: {left:?}"
            );
            assert!(
                (100..=160).contains(&center[0])
                    && (100..=160).contains(&center[1])
                    && (100..=160).contains(&center[2]),
                "center fill on {backend:?}: {center:?}"
            );
        }
    }

    #[test]
    fn renders_dashed_dotted_borders_and_inset_shadows() {
        let source = r##"
            [ui]
            width = 180
            height = 140
            background = "#000000"

            [[ui.children]]
            name = "dashed"
            position = "absolute"
            left = 10
            top = 10
            width = 80
            height = 40
            background = "#000000"
            border_width = 4
            border_color = "#ffffff"
            border_style = "dashed"

            [[ui.children]]
            name = "dotted"
            position = "absolute"
            left = 110
            top = 10
            width = 60
            height = 40
            background = "#000000"
            border_width = 4
            border_color = "#ff0000"
            border_style = "dotted"

            [[ui.children]]
            name = "inset"
            position = "absolute"
            left = 10
            top = 70
            width = 80
            height = 44
            background = "#ffffff"
            border_width = 4
            border_color = "#00ff00"
            box_shadow = { x = 0, y = 6, blur = 0, spread = 0, color = "#000000ff", inset = true }

            [[ui.children]]
            name = "rounded"
            position = "absolute"
            left = 110
            top = 70
            width = 60
            height = 60
            radius = 20
            background = "#000000"
            border_width = 4
            border_color = "#00ffff"
            border_style = "dashed"
            "##;
        for backend in Backend::ALL {
            let Some(gpu) = open_backend(backend) else {
                continue;
            };
            let mut ui = Ui::from_toml(source, Size::new(180.0, 140.0));
            let pixels = render_ui(&mut ui, &gpu, 180, 140);
            let dash = pixel(&pixels, 180, 16, 12);
            let gap = pixel(&pixels, 180, 24, 12);
            assert!(
                dash[0] > 200 && dash[1] > 200 && dash[2] > 200,
                "dashed border dash on {backend:?}: {dash:?}"
            );
            assert!(
                gap[0] < 40 && gap[1] < 40 && gap[2] < 40,
                "dashed border gap on {backend:?}: {gap:?}"
            );
            let dot = pixel(&pixels, 180, 114, 12);
            let between = pixel(&pixels, 180, 118, 12);
            assert!(
                dot[0] > 180 && dot[1] < 60 && dot[2] < 60,
                "dotted border dot on {backend:?}: {dot:?}"
            );
            assert!(
                between[0] < 40 && between[1] < 40 && between[2] < 40,
                "dotted border gap on {backend:?}: {between:?}"
            );
            let top_border = pixel(&pixels, 180, 50, 72);
            let shadow = pixel(&pixels, 180, 50, 77);
            let interior = pixel(&pixels, 180, 50, 95);
            assert!(
                top_border[1] > 200 && top_border[0] < 40,
                "inset border on {backend:?}: {top_border:?}"
            );
            assert!(
                shadow[0] < 40 && shadow[1] < 40 && shadow[2] < 40,
                "inset shadow band on {backend:?}: {shadow:?}"
            );
            assert!(
                interior[0] > 220 && interior[1] > 220 && interior[2] > 220,
                "inset shadow interior on {backend:?}: {interior:?}"
            );
            let rounded_dash = pixel(&pixels, 180, 132, 72);
            let rounded_gap = pixel(&pixels, 180, 144, 72);
            let rounded_arc = pixel(&pixels, 180, 164, 76);
            let rounded_outside = pixel(&pixels, 180, 112, 72);
            assert!(
                rounded_dash[1] > 200 && rounded_dash[2] > 200 && rounded_dash[0] < 60,
                "rounded dashed stroke on {backend:?}: {rounded_dash:?}"
            );
            assert!(
                rounded_gap[0] < 40 && rounded_gap[1] < 40 && rounded_gap[2] < 40,
                "rounded dashed gap on {backend:?}: {rounded_gap:?}"
            );
            assert!(
                rounded_arc[1] > 180 && rounded_arc[2] > 180 && rounded_arc[0] < 80,
                "rounded corner arc dash on {backend:?}: {rounded_arc:?}"
            );
            assert!(
                rounded_outside[0] < 40 && rounded_outside[1] < 40 && rounded_outside[2] < 40,
                "rounded corner clip on {backend:?}: {rounded_outside:?}"
            );
        }
    }

    #[test]
    fn renders_group_opacity_blur_backdrop_and_blend_modes() {
        let source = r##"
            [ui]
            width = 240
            height = 160
            background = "#000000"

            [[ui.children]]
            name = "group"
            position = "absolute"
            left = 8
            top = 8
            width = 48
            height = 48
            opacity = 0.5

            [[ui.children.children]]
            position = "absolute"
            left = 0
            top = 0
            width = 40
            height = 40
            background = "#ff0000"

            [[ui.children.children]]
            position = "absolute"
            left = 8
            top = 8
            width = 40
            height = 40
            background = "#0000ff"

            [[ui.children]]
            name = "blurred"
            position = "absolute"
            left = 72
            top = 8
            width = 40
            height = 40
            background = "#ffffff"
            blur = 5

            [[ui.children]]
            name = "stripe"
            position = "absolute"
            left = 0
            top = 64
            width = 88
            height = 80
            background = "#ffffff"

            [[ui.children]]
            name = "backdrop"
            position = "absolute"
            left = 60
            top = 70
            width = 56
            height = 60
            backdrop_blur = 6

            [[ui.children]]
            name = "multiply_base"
            position = "absolute"
            left = 140
            top = 0
            width = 60
            height = 56
            background = "#00ff00"

            [[ui.children]]
            name = "multiply"
            position = "absolute"
            left = 150
            top = 8
            width = 40
            height = 40
            background = "#ff0000"
            blend_mode = "multiply"

            [[ui.children]]
            name = "clipped"
            position = "absolute"
            left = 150
            top = 70
            width = 64
            height = 64
            radius = 32
            overflow = "hidden"

            [[ui.children.children]]
            name = "clipped_layer"
            position = "absolute"
            left = 0
            top = 0
            width = 64
            height = 64
            background = "#ff0000"
            opacity = 0.5
            "##;
        for backend in Backend::ALL {
            let Some(gpu) = open_backend(backend) else {
                continue;
            };
            let mut ui = Ui::from_toml(source, Size::new(240.0, 160.0));
            let pixels = render_ui(&mut ui, &gpu, 240, 160);
            let overlap = pixel(&pixels, 240, 28, 28);
            assert!(
                overlap[0] < 25 && overlap[2] > 140,
                "group opacity isolation on {backend:?}: {overlap:?}"
            );
            let halo = pixel(&pixels, 240, 68, 28);
            assert!(
                halo[0] > 15 && halo[0] < 230,
                "blur halo on {backend:?}: {halo:?}"
            );
            let blurred_center = pixel(&pixels, 240, 92, 28);
            assert!(
                blurred_center[0] > 100,
                "blur center on {backend:?}: {blurred_center:?}"
            );
            let backdrop_edge = pixel(&pixels, 240, 90, 100);
            assert!(
                backdrop_edge[0] > 40 && backdrop_edge[0] < 230,
                "backdrop blur edge on {backend:?}: {backdrop_edge:?}"
            );
            let sharp_white = pixel(&pixels, 240, 86, 140);
            let sharp_black = pixel(&pixels, 240, 92, 140);
            assert!(
                sharp_white[0] > 200 && sharp_black[0] < 30,
                "sharp stripe edge on {backend:?}: {sharp_white:?} {sharp_black:?}"
            );
            let multiplied = pixel(&pixels, 240, 170, 28);
            assert!(
                multiplied[0] < 30 && multiplied[1] < 30 && multiplied[2] < 30,
                "multiply blend on {backend:?}: {multiplied:?}"
            );
            let clip_corner = pixel(&pixels, 240, 152, 72);
            assert!(
                clip_corner[0] < 30 && clip_corner[1] < 30,
                "cross-layer clip corner on {backend:?}: {clip_corner:?}"
            );
            let clip_center = pixel(&pixels, 240, 182, 102);
            assert!(
                clip_center[0] > 140 && clip_center[1] < 30,
                "cross-layer clip center on {backend:?}: {clip_center:?}"
            );
        }
    }

    #[test]
    fn renders_filters_and_backdrop_filters_with_viewport_safe_layers() {
        let source = r##"
            [ui]
            width = 240
            height = 160
            background = "#000000"

            [[ui.children]]
            name = "inverted"
            position = "absolute"
            left = 8
            top = 8
            width = 40
            height = 40
            background = "#ff0000"
            filter = "invert(1)"

            [[ui.children]]
            name = "dimmed"
            position = "absolute"
            left = 56
            top = 8
            width = 40
            height = 40
            background = "#ff0000"
            filter = "invert(1) brightness(0.5)"

            [[ui.children]]
            name = "gray"
            position = "absolute"
            left = 104
            top = 8
            width = 40
            height = 40
            background = "#ff0000"
            filter = "grayscale(1)"

            [[ui.children]]
            name = "stripe"
            position = "absolute"
            left = 0
            top = 72
            width = 112
            height = 72
            background = "#ff0000"

            [[ui.children]]
            name = "backdrop_glass"
            position = "absolute"
            left = 56
            top = 84
            width = 56
            height = 48
            backdrop_filter = "grayscale(1)"

            [[ui.children]]
            name = "filtered_group"
            position = "absolute"
            left = 152
            top = 8
            width = 48
            height = 48
            background = "#000000"
            filter = "invert(1)"

            [[ui.children.children]]
            name = "child_dot"
            position = "absolute"
            left = 8
            top = 8
            width = 24
            height = 24
            background = "#ff0000"
            "##;
        for backend in Backend::ALL {
            let Some(gpu) = open_backend(backend) else {
                continue;
            };
            let mut ui = Ui::from_toml(source, Size::new(240.0, 160.0));
            let pixels = render_ui(&mut ui, &gpu, 240, 160);
            let inverted = pixel(&pixels, 240, 28, 28);
            assert!(
                inverted[0] < 40 && inverted[1] > 200 && inverted[2] > 200,
                "invert filter on {backend:?}: {inverted:?}"
            );
            let dimmed = pixel(&pixels, 240, 76, 28);
            assert!(
                dimmed[0] < 30 && dimmed[1] > 90 && dimmed[1] < 165 && dimmed[2] > 90,
                "composed filter on {backend:?}: {dimmed:?}"
            );
            let gray = pixel(&pixels, 240, 124, 28);
            assert!(
                gray[0] > 30
                    && gray[0] < 90
                    && (i32::from(gray[0]) - i32::from(gray[1])).abs() < 12
                    && (i32::from(gray[1]) - i32::from(gray[2])).abs() < 12,
                "grayscale filter on {backend:?}: {gray:?}"
            );
            let sharp = pixel(&pixels, 240, 28, 108);
            assert!(
                sharp[0] > 200 && sharp[1] < 40,
                "unfiltered backdrop on {backend:?}: {sharp:?}"
            );
            let backdrop = pixel(&pixels, 240, 84, 108);
            assert!(
                backdrop[0] > 30
                    && backdrop[0] < 90
                    && (i32::from(backdrop[0]) - i32::from(backdrop[1])).abs() < 12
                    && (i32::from(backdrop[1]) - i32::from(backdrop[2])).abs() < 12,
                "backdrop filter on {backend:?}: {backdrop:?}"
            );
            let group_background = pixel(&pixels, 240, 196, 48);
            assert!(
                group_background[0] > 200 && group_background[1] > 200 && group_background[2] > 200,
                "filtered group background on {backend:?}: {group_background:?}"
            );
            let group_child = pixel(&pixels, 240, 168, 24);
            assert!(
                group_child[0] < 40 && group_child[1] > 200 && group_child[2] > 200,
                "filtered group child on {backend:?}: {group_child:?}"
            );
        }
    }

    #[test]
    fn renders_glyphs_from_multiple_atlas_pages() {
        let document = r##"
            [ui]
            width = 800
            height = 80
            background = "#000000"

            [[ui.children]]
            width = 800
            height = 80
            text = "ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789"
            color = "#ffffff"
            font_size = 18
            wrap = "none"
            "##;
        let mut atlas = GlyphAtlas::new(64);
        let scene = paint_with_atlas(document, 800.0, 80.0, 1.0, &mut atlas);
        assert!(atlas.page_count() > 1, "glyphs spill onto more pages");
        assert!(
            scene
                .instances()
                .iter()
                .any(|instance| instance.kind == spes_paint::KIND_GLYPH && instance.page > 0),
            "at least one glyph lives on a later page"
        );
        for backend in Backend::ALL {
            let Some(gpu) = open_backend(backend) else {
                continue;
            };
            let target = Offscreen::new(gpu.device(), 800, 80);
            let mut renderer = Renderer::new(&gpu);
            renderer.render(
                &gpu,
                target.target(),
                Size::new(800.0, 80.0),
                1.0,
                &scene,
                &atlas,
            );
            let pixels = target.read_rgba8(&gpu);
            let lit = pixels
                .as_chunks::<4>()
                .0
                .iter()
                .filter(|pixel| pixel[0] > 200 && pixel[1] > 200 && pixel[2] > 200)
                .count();
            assert!(lit > 400, "multi-page glyph coverage on {backend:?}: {lit}");
        }
    }

    #[test]
    fn renders_colored_rich_text_spans() {
        let source = r##"
            [ui]
            width = 220
            height = 64
            background = "#000000"

            [[ui.children]]
            width = 220
            height = 64
            spans = [
                { text = "RED", color = "#ff0000", font_size = 30 },
                { text = "GREEN", color = "#00ff00", font_size = 30 },
            ]
            "##;
        for backend in Backend::ALL {
            let Some(gpu) = open_backend(backend) else {
                continue;
            };
            let mut ui = Ui::from_toml(source, Size::new(220.0, 64.0));
            let pixels = render_ui(&mut ui, &gpu, 220, 64);
            let mut red = 0;
            let mut green = 0;
            for pixel in pixels.as_chunks::<4>().0 {
                if pixel[0] > 150 && pixel[1] < 80 && pixel[2] < 80 {
                    red += 1;
                }
                if pixel[1] > 150 && pixel[0] < 80 && pixel[2] < 80 {
                    green += 1;
                }
            }
            assert!(red > 20, "red span coverage on {backend:?}: {red}");
            assert!(green > 20, "green span coverage on {backend:?}: {green}");
        }
    }

    #[test]
    fn bounds_offscreen_layers_blur_sampling_and_reports_gpu_stats() {
        let source = r##"
            [ui]
            width = 240
            height = 180
            background = "#000000"

            [[ui.children]]
            name = "panel"
            position = "absolute"
            left = 180
            top = 120
            width = 32
            height = 24
            opacity = 0.5
            blur = 4

            [[ui.children.children]]
            position = "absolute"
            left = 0
            top = 0
            width = 32
            height = 24
            background = "#ffffff"
            "##;
        for backend in Backend::ALL {
            let Some(gpu) = open_backend(backend) else {
                continue;
            };
            let ui = Ui::from_toml(source, Size::new(240.0, 180.0));
            let target = Offscreen::new(gpu.device(), 240, 180);
            let mut renderer = Renderer::new(&gpu);
            renderer.enable_diagnostics(&gpu);
            let resource_handle = ui.resources();
            let resources = resource_handle
                .lock()
                .expect("ui resources are not borrowed recursively");
            renderer.render_with_images(
                &gpu,
                target.target(),
                Size::new(240.0, 180.0),
                1.0,
                RenderFrame {
                    scene: ui.scene(),
                    atlas: resources.atlas(),
                    images: Some(resources.image_atlas()),
                    timing: FrameTiming::default(),
                },
            );
            drop(resources);
            let stats = renderer.stats();
            let full = 240u64 * 180u64;
            assert!(stats.layers == 2, "layer count on {backend:?}: {stats:?}");
            assert!(stats.active_layers == 2);
            assert!(
                stats.layer_pixels < full * 2,
                "layer bounds reduce offscreen pixels on {backend:?}: {stats:?}"
            );
            assert!(
                stats.composite_pixels > 0 && stats.composite_pixels < full,
                "composite is scissored on {backend:?}: {stats:?}"
            );
            assert!(
                stats.blur_passes == 2 && stats.blur_pixels > 0,
                "blur runs on {backend:?}: {stats:?}"
            );
            let gpu_stats = renderer.read_gpu_stats(&gpu);
            assert_eq!(gpu_stats.visible_instances, 2);
            assert_eq!(gpu_stats.drawn_instances, 2);
            let pixels = target.read_rgba8(&gpu);
            let face = pixel(&pixels, 240, 196, 132);
            assert!(
                face[0] > 60,
                "bounded layer content renders on {backend:?}: {face:?}"
            );
        }
    }

    #[test]
    fn reports_nonblocking_gpu_timings_and_polls_without_blocking() {
        let document = r##"
            [ui]
            width = 64
            height = 64
            background = "#000000"

            [[ui.children]]
            width = 32
            height = 32
            background = "#ff0000"

            [[ui.children]]
            width = 16
            height = 16
            left = 16
            top = 16
            background = "#00ff00"
            "##;
        let (scene, atlas) = paint(document, 64.0, 64.0, 1.0);
        for backend in Backend::ALL {
            let Some(gpu) = open_backend(backend) else {
                continue;
            };
            let target = Offscreen::new(gpu.device(), 64, 64);
            let mut renderer = Renderer::new(&gpu);
            assert!(!renderer.diagnostics_enabled());
            assert!(!renderer.request_capture());
            renderer.enable_diagnostics(&gpu);
            assert!(renderer.diagnostics_enabled());
            renderer.render(
                &gpu,
                target.target(),
                Size::new(64.0, 64.0),
                1.0,
                &scene,
                &atlas,
            );
            let mut stats = GpuStats::default();
            for _ in 0..200 {
                stats = renderer.poll_gpu_stats(&gpu);
                if stats.visible_instances == 3 && stats.drawn_instances == 3 {
                    break;
                }
                std::thread::sleep(std::time::Duration::from_millis(1));
            }
            assert_eq!(stats.visible_instances, 3, "backend {backend:?}");
            assert_eq!(stats.drawn_instances, 3, "backend {backend:?}");
            if gpu.supports_timestamp_profiling() {
                assert!(stats.timestamp_valid, "timestamps on {backend:?}");
                assert!(stats.total_nanos > 0, "gpu frame timing on {backend:?}");
                assert!(
                    stats.compute_nanos + stats.layer_nanos + stats.present_nanos
                        <= stats.total_nanos + 4,
                    "stage timings on {backend:?}: {stats:?}"
                );
            }
            renderer.render(
                &gpu,
                target.target(),
                Size::new(64.0, 64.0),
                1.0,
                &scene,
                &atlas,
            );
            assert_eq!(renderer.stats().gpu.visible_instances, 3);
            assert!(renderer.stats().cpu_encode_nanos > 0);
        }
    }

    #[test]
    fn compacts_instances_across_workgroups_in_order() {
        let mut document = String::from(
            r##"
            [ui]
            width = 64
            height = 64
            background = "#000000"
            "##,
        );
        for index in 0..300 {
            let color = if index % 2 == 0 { "#00ff00" } else { "#0000ff" };
            let left = if index == 299 { 0 } else { 80 + index };
            document.push_str(&format!(
                "\n[[ui.children]]\nwidth = 10\nheight = 10\nposition = \"absolute\"\nleft = {left}\ntop = 0\nbackground = \"{color}\"\n"
            ));
        }
        document.push_str(
            "\n[[ui.children]]\nwidth = 10\nheight = 10\nposition = \"absolute\"\nleft = 0\ntop = 0\nbackground = \"#ff0000\"\n",
        );
        let (scene, atlas) = paint(&document, 64.0, 64.0, 1.0);
        for backend in Backend::ALL {
            let Some(gpu) = open_backend(backend) else {
                continue;
            };
            let target = Offscreen::new(gpu.device(), 64, 64);
            let mut renderer = Renderer::new(&gpu);
            renderer.render(
                &gpu,
                target.target(),
                Size::new(64.0, 64.0),
                1.0,
                &scene,
                &atlas,
            );
            let pixels = target.read_rgba8(&gpu);
            let center = pixel(&pixels, 64, 5, 5);
            assert!(
                center[0] > 230 && center[1] < 20,
                "later red instance wins on {backend:?}: {center:?}"
            );
            let background = pixel(&pixels, 64, 40, 40);
            assert!(
                background[3] > 240 && background[0] < 20,
                "background on {backend:?}: {background:?}"
            );
        }
    }

    #[test]
    fn renders_shared_resources_into_multiple_views_and_formats() {
        let source_a = r##"
            [ui]
            width = 160
            height = 96
            background = "#000000"

            [[ui.children]]
            position = "absolute"
            left = 12
            top = 30
            width = 140
            height = 36
            text = "View A"
            color = "#ffffff"
            font_size = 24
            "##;
        let source_b = r##"
            [ui]
            width = 120
            height = 140
            background = "#000000"

            [[ui.children]]
            name = "card"
            position = "absolute"
            left = 16
            top = 16
            width = 88
            height = 40
            background = "#ff0000"

            [[ui.children]]
            position = "absolute"
            left = 16
            top = 76
            width = 100
            height = 36
            text = "View B"
            color = "#00ff00"
            font_size = 22
            "##;
        let devices = available_devices();
        assert!(
            !devices.is_empty(),
            "at least one modern hardware or software adapter is available"
        );
        for gpu in devices {
            let resources = UiResources::shared();
            let first = Ui::from_toml_with_resources(
                Arc::clone(&resources),
                source_a,
                Size::new(160.0, 96.0),
            );
            let second = Ui::from_toml_with_resources(
                Arc::clone(&resources),
                source_b,
                Size::new(120.0, 140.0),
            );
            let mut renderer = Renderer::new(&gpu);
            let target_a = Offscreen::new(gpu.device(), 160, 96);
            let target_b = Offscreen::new(gpu.device(), 120, 140);
            render_ui_target(
                &mut renderer,
                &first,
                &gpu,
                target_a.target(),
                Size::new(160.0, 96.0),
                1.0,
            );
            render_ui_target(
                &mut renderer,
                &second,
                &gpu,
                target_b.target(),
                Size::new(120.0, 140.0),
                1.0,
            );
            let pixels_a = target_a.read_rgba8(&gpu);
            let pixels_b = target_b.read_rgba8(&gpu);
            let white_text = pixels_a
                .as_chunks::<4>()
                .0
                .iter()
                .filter(|pixel| pixel[0] > 200 && pixel[1] > 200 && pixel[2] > 200)
                .count();
            assert!(
                white_text > 20,
                "first view text on {:?}: {white_text}",
                gpu.info().name
            );
            let card = pixel(&pixels_b, 120, 60, 36);
            assert!(
                card[0] > 230 && card[1] < 30 && card[2] < 30,
                "second view card on {:?}: {card:?}",
                gpu.info().name
            );
            let green_text = pixels_b
                .as_chunks::<4>()
                .0
                .iter()
                .filter(|pixel| pixel[1] > 180 && pixel[0] < 80 && pixel[2] < 80)
                .count();
            assert!(
                green_text > 20,
                "second view text on {:?}: {green_text}",
                gpu.info().name
            );
            let encoded = Offscreen::with_format(gpu.device(), 160, 96, TextureFormat::Rgba8Unorm);
            render_ui_target(
                &mut renderer,
                &first,
                &gpu,
                encoded.target(),
                Size::new(160.0, 96.0),
                1.0,
            );
            let encoded_pixels = encoded.read_rgba8(&gpu);
            let encoded_text = encoded_pixels
                .as_chunks::<4>()
                .0
                .iter()
                .filter(|pixel| pixel[0] > 200 && pixel[1] > 200 && pixel[2] > 200)
                .count();
            assert!(
                encoded_text > 20,
                "encoded blit target on {:?}: {encoded_text}",
                gpu.info().name
            );
        }
    }

    #[test]
    fn validates_adapters_target_recreation_and_device_loss_recovery() {
        let source = r##"
            [data]
            label = "Spes"

            [ui]
            width = "100%"
            height = "100%"
            background = { from = "#223355", to = "#aa3300", direction = "horizontal" }

            [[ui.children]]
            position = "absolute"
            left = 12
            top = 18
            width = 96
            height = 42
            text = "{label}"
            color = "#ffffff"
            font_size = 24
            "##;
        let devices = available_devices();
        assert!(
            !devices.is_empty(),
            "at least one modern hardware or software adapter is available"
        );
        for gpu in devices {
            let backend = gpu.backend();
            let name = gpu.info().name.clone();
            let kind = if gpu.info().device_type == wgpu::DeviceType::Cpu {
                AdapterKind::Software
            } else {
                AdapterKind::Hardware
            };
            let resources = UiResources::shared();
            let mut ui = Ui::from_toml_with_resources(
                Arc::clone(&resources),
                source,
                Size::new(120.0, 80.0),
            );
            let mut renderer = Renderer::new(&gpu);
            for iteration in 0..16 {
                let width = 96 + (iteration % 4) * 16;
                let height = 64 + (iteration % 3) * 16;
                ui.set_viewport(Size::new(width as f32, height as f32));
                ui.update();
                let target = if iteration % 2 == 0 {
                    Offscreen::new(gpu.device(), width, height)
                } else {
                    Offscreen::with_format(gpu.device(), width, height, TextureFormat::Rgba8Unorm)
                };
                render_ui_target(
                    &mut renderer,
                    &ui,
                    &gpu,
                    target.target(),
                    Size::new(width as f32, height as f32),
                    1.0,
                );
                let pixels = target.read_rgba8(&gpu);
                let sample = pixel(&pixels, width, width / 2, height - 4);
                assert!(
                    sample[3] > 240,
                    "target recreation on {backend:?} {name} iteration {iteration}: {sample:?}"
                );
            }
            gpu.device().destroy();
            let _ = gpu.device().poll(PollType::wait_indefinitely());
            assert!(gpu.is_lost(), "device loss callback on {backend:?} {name}");
            let recovered = GpuDevice::open_adapter(backend, kind)
                .expect("the adapter reopens after device loss");
            let mut renderer = Renderer::new(&recovered);
            let target = Offscreen::new(recovered.device(), 120, 80);
            render_ui_target(
                &mut renderer,
                &ui,
                &recovered,
                target.target(),
                Size::new(120.0, 80.0),
                1.0,
            );
            let pixels = target.read_rgba8(&recovered);
            let center = pixel(&pixels, 120, 60, 40);
            assert!(
                center[3] > 240,
                "recovered render on {backend:?} {name}: {center:?}"
            );
        }
    }

    #[test]
    fn diagnostics_toggle_markers_budget_and_frame_capture() {
        let source = r##"
            [ui]
            width = 64
            height = 64
            background = "#000000"

            [[ui.children]]
            name = "box"
            position = "absolute"
            left = 8
            top = 8
            width = 32
            height = 32
            background = "#ff0000"
            "##;
        let backend = Backend::ALL
            .into_iter()
            .find(|backend| open_backend(*backend).is_some())
            .expect("a modern backend is available");
        let gpu = open_backend(backend).expect("the backend opens");
        let mut ui = Ui::from_toml(source, Size::new(64.0, 64.0));
        ui.set_diagnostic_markers(true);
        assert!(
            ui.scene()
                .markers()
                .iter()
                .any(|marker| marker.label == "box"),
            "ui markers name visible nodes"
        );
        let target = Offscreen::new(gpu.device(), 64, 64);
        let mut renderer = Renderer::new(&gpu);
        let frame = |renderer: &mut Renderer, renderer_gpu: &GpuDevice, timing: FrameTiming| {
            let handle = ui.resources();
            let resources = handle
                .lock()
                .expect("ui resources are not borrowed recursively");
            renderer.render_with_images(
                renderer_gpu,
                target.target(),
                Size::new(64.0, 64.0),
                1.0,
                RenderFrame {
                    scene: ui.scene(),
                    atlas: resources.atlas(),
                    images: Some(resources.image_atlas()),
                    timing,
                },
            );
        };
        frame(&mut renderer, &gpu, FrameTiming::default());
        assert!(!renderer.stats().diagnostics);
        assert!(renderer.stats().markers.is_empty());
        assert!(renderer.stats().budget.is_none());
        assert!(!renderer.stats().gpu.timestamp_valid);
        assert!(!renderer.request_capture());
        assert_eq!(renderer.poll_gpu_stats(&gpu), GpuStats::default());

        renderer.set_diagnostics(&gpu, RenderDiagnosticsConfig::enabled());
        let dropped_timing = FrameTiming {
            frame_nanos: 20_000_000,
            target_nanos: Some(16_666_666),
        };
        frame(&mut renderer, &gpu, dropped_timing);
        let stats = renderer.stats();
        assert!(stats.diagnostics);
        assert!(stats.markers.iter().any(|marker| marker.label == "box"));
        let budget = stats.budget.as_ref().expect("diagnostics report a budget");
        assert!(budget.dropped);
        assert_eq!(budget.over_budget_nanos, 20_000_000 - 16_666_666);
        assert_eq!(budget.consecutive_dropped_frames, 1);
        assert!(budget.dominant_stage.is_some());

        assert!(renderer.request_capture());
        let smooth_timing = FrameTiming {
            frame_nanos: 15_000_000,
            target_nanos: Some(16_666_666),
        };
        frame(&mut renderer, &gpu, smooth_timing);
        let budget = renderer
            .stats()
            .budget
            .as_ref()
            .expect("diagnostics report a budget");
        assert!(!budget.dropped);
        assert_eq!(budget.over_budget_nanos, 0);
        assert_eq!(budget.consecutive_dropped_frames, 0);
        let mut capture = None;
        for _ in 0..200 {
            capture = renderer.take_capture(&gpu);
            if capture.is_some() {
                break;
            }
            std::thread::sleep(std::time::Duration::from_millis(1));
        }
        let capture = capture.expect("the requested frame capture completes");
        assert_eq!((capture.width(), capture.height()), (64, 64));
        assert_eq!(capture.format(), OFFSCREEN_FORMAT);
        let pixels = capture.to_rgba8();
        let red = pixel(&pixels, 64, 16, 16);
        assert!(
            red[0] > 200 && red[1] < 60 && red[2] < 60,
            "captured pixels {red:?}"
        );

        renderer.disable_diagnostics();
        frame(&mut renderer, &gpu, dropped_timing);
        assert!(!renderer.stats().diagnostics);
        assert!(renderer.stats().markers.is_empty());
        assert!(renderer.stats().budget.is_none());
        assert!(!renderer.request_capture());
    }

    #[test]
    fn renders_vector_paths_strokes_clip_paths_and_antialiasing() {
        let source = r##"
            [ui]
            width = 240
            height = 120
            background = "#000000"

            [[ui.children]]
            name = "diamond"
            position = "absolute"
            left = 10
            top = 10
            width = 100
            height = 100
            path = "M 50 0 L 100 50 L 50 100 L 0 50 Z"
            background = { from = "#ff0000", to = "#0000ff", direction = "horizontal" }
            border_width = 4
            border_color = "#00ff00"

            [[ui.children]]
            name = "wedge"
            position = "absolute"
            left = 120
            top = 10
            width = 60
            height = 60
            path = "M 30 0 L 60 30 L 30 60 L 0 30 Z"
            background = "#00ff00"

            [[ui.children]]
            name = "clip"
            position = "absolute"
            left = 190
            top = 20
            width = 40
            height = 80
            clip_path = "M 20 0 L 40 80 L 0 80 Z"

            [[ui.children.children]]
            name = "inner"
            position = "absolute"
            left = 0
            top = 0
            width = 40
            height = 80
            opacity = 0.5
            background = "#ffffff"
            "##;
        for backend in Backend::ALL {
            let Some(gpu) = open_backend(backend) else {
                continue;
            };
            let mut ui = Ui::from_toml(source, Size::new(240.0, 120.0));
            let pixels = render_ui(&mut ui, &gpu, 240, 120);
            let center = pixel(&pixels, 240, 60, 60);
            assert!(
                center[0] > 60 && center[2] > 60 && center[1] < 60,
                "path gradient center on {backend:?}: {center:?}"
            );
            let stroke = pixel(&pixels, 240, 35, 35);
            assert!(
                stroke[1] > 180 && stroke[0] < 80 && stroke[2] < 80,
                "path stroke on {backend:?}: {stroke:?}"
            );
            let corner = pixel(&pixels, 240, 12, 12);
            assert!(
                corner[0] < 40 && corner[1] < 40 && corner[2] < 40,
                "path corner outside on {backend:?}: {corner:?}"
            );
            let wedge_center = pixel(&pixels, 240, 150, 40);
            assert!(
                wedge_center[1] > 200 && wedge_center[0] < 60 && wedge_center[2] < 60,
                "filled path on {backend:?}: {wedge_center:?}"
            );
            let partial = (20..40)
                .map(|y| pixel(&pixels, 240, 133, y))
                .find(|p| p[1] > 20 && p[1] < 235);
            assert!(partial.is_some(), "antialiased path edge on {backend:?}");
            let inside = pixel(&pixels, 240, 210, 60);
            assert!(
                inside[0] > 90 && inside[1] > 90 && inside[2] > 90,
                "clip path interior on {backend:?}: {inside:?}"
            );
            let outside = pixel(&pixels, 240, 194, 30);
            assert!(
                outside[0] < 40 && outside[1] < 40 && outside[2] < 40,
                "clip path exterior on {backend:?}: {outside:?}"
            );
        }
    }

    #[test]
    fn renders_background_layers_and_gradient_borders() {
        let source = r##"
            [ui]
            width = 160
            height = 100
            background = "#000000"

            [[ui.children]]
            name = "layers"
            position = "absolute"
            left = 10
            top = 10
            width = 60
            height = 40
            background = ["#00ff0080", "#ff0000"]

            [[ui.children]]
            name = "border"
            position = "absolute"
            left = 90
            top = 10
            width = 60
            height = 60
            background = "#000000"
            border_width = 8
            border_color = "#ffffff"
            border_gradient = { from = "#ff0000", to = "#0000ff", direction = "vertical" }
            "##;
        for backend in Backend::ALL {
            let Some(gpu) = open_backend(backend) else {
                continue;
            };
            let mut ui = Ui::from_toml(source, Size::new(160.0, 100.0));
            let pixels = render_ui(&mut ui, &gpu, 160, 100);
            let layered = pixel(&pixels, 160, 40, 30);
            assert!(
                layered[0] > 120 && layered[1] > 120 && layered[2] < 50,
                "layered background on {backend:?}: {layered:?}"
            );
            let top_border = pixel(&pixels, 160, 120, 14);
            assert!(
                top_border[0] > 200 && top_border[1] < 40 && top_border[2] < 130,
                "gradient border top on {backend:?}: {top_border:?}"
            );
            let bottom_border = pixel(&pixels, 160, 120, 66);
            assert!(
                bottom_border[2] > 200 && bottom_border[0] < 130 && bottom_border[1] < 40,
                "gradient border bottom on {backend:?}: {bottom_border:?}"
            );
            let middle_border = pixel(&pixels, 160, 92, 40);
            assert!(
                middle_border[0] > 60 && middle_border[2] > 60 && middle_border[1] < 40,
                "gradient border middle on {backend:?}: {middle_border:?}"
            );
            let center = pixel(&pixels, 160, 120, 40);
            assert!(
                center[0] < 30 && center[1] < 30 && center[2] < 30,
                "border center on {backend:?}: {center:?}"
            );
        }
    }

    #[test]
    fn renders_gradient_masks_alpha_and_luminance() {
        let source = r##"
            [ui]
            width = 160
            height = 100
            background = "#000000"

            [[ui.children]]
            name = "alpha"
            position = "absolute"
            left = 20
            top = 10
            width = 120
            height = 30
            background = "#ffffff"
            mask = { direction = "horizontal", stops = [
                { position = 0.0, color = "#ffffffff" },
                { position = 1.0, color = "#ffffff00" },
            ] }

            [[ui.children]]
            name = "luminance"
            position = "absolute"
            left = 20
            top = 55
            width = 120
            height = 30
            background = "#ffffff"
            mask_mode = "luminance"
            mask = { direction = "horizontal", stops = [
                { position = 0.0, color = "#ffffffff" },
                { position = 1.0, color = "#000000ff" },
            ] }
            "##;
        for backend in Backend::ALL {
            let Some(gpu) = open_backend(backend) else {
                continue;
            };
            let mut ui = Ui::from_toml(source, Size::new(160.0, 100.0));
            let pixels = render_ui(&mut ui, &gpu, 160, 100);
            let alpha_left = pixel(&pixels, 160, 24, 25);
            let alpha_mid = pixel(&pixels, 160, 80, 25);
            let alpha_right = pixel(&pixels, 160, 137, 25);
            assert!(
                alpha_left[0] > 220,
                "alpha mask left on {backend:?}: {alpha_left:?}"
            );
            assert!(
                alpha_mid[0] > 60 && alpha_mid[0] < 230 && alpha_left[0] > alpha_mid[0] + 40,
                "alpha mask fade on {backend:?}: {alpha_left:?} {alpha_mid:?}"
            );
            assert!(
                alpha_left[0] > alpha_right[0] + 100,
                "alpha mask transparent edge on {backend:?}: {alpha_left:?} {alpha_right:?}"
            );
            let lum_left = pixel(&pixels, 160, 24, 70);
            let lum_mid = pixel(&pixels, 160, 80, 70);
            let lum_right = pixel(&pixels, 160, 137, 70);
            assert!(
                lum_left[0] > 220,
                "luminance mask left on {backend:?}: {lum_left:?}"
            );
            assert!(
                lum_mid[0] > 60 && lum_mid[0] < 230 && lum_left[0] > lum_mid[0] + 40,
                "luminance mask fade on {backend:?}: {lum_left:?} {lum_mid:?}"
            );
            assert!(
                lum_right[0] < 70,
                "luminance mask black stop on {backend:?}: {lum_right:?}"
            );
            let outside = pixel(&pixels, 160, 5, 25);
            assert!(
                outside[0] < 20,
                "masked layer outside on {backend:?}: {outside:?}"
            );
        }
    }

    #[test]
    fn renders_corner_shapes_and_css_clip_shapes() {
        let source = r##"
            [ui]
            width = 280
            height = 200
            background = "#000000"

            [[ui.children]]
            name = "squircle"
            position = "absolute"
            left = 10
            top = 10
            width = 80
            height = 80
            radius = 30
            corner_shape = "squircle"
            background = "#00ff00"

            [[ui.children]]
            name = "bevel"
            position = "absolute"
            left = 100
            top = 10
            width = 80
            height = 80
            radius = 30
            corner_shape = "bevel"
            background = "#ff0000"

            [[ui.children]]
            name = "circle"
            position = "absolute"
            left = 10
            top = 110
            width = 80
            height = 80
            background = "#0000ff"
            clip_path = "circle(40% at 50% 50%)"

            [[ui.children]]
            name = "evenodd"
            position = "absolute"
            left = 100
            top = 110
            width = 80
            height = 80
            background = "#ffff00"
            clip_path = 'path(evenodd, "M 0 0 H 80 V 80 H 0 Z M 20 20 H 60 V 60 H 20 Z")'

            [[ui.children]]
            name = "polygon"
            position = "absolute"
            left = 200
            top = 110
            width = 60
            height = 80
            background = "#ff00ff"
            clip_path = "shape(from 0 0, hline to 100%, vline to 50%, hline to 0, close)"
            "##;
        for backend in Backend::ALL {
            let Some(gpu) = open_backend(backend) else {
                continue;
            };
            let mut ui = Ui::from_toml(source, Size::new(280.0, 200.0));
            let pixels = render_ui(&mut ui, &gpu, 280, 200);
            let squircle_corner = pixel(&pixels, 280, 15, 15);
            assert!(
                squircle_corner[1] > 200,
                "squircle corner on {backend:?}: {squircle_corner:?}"
            );
            let bevel_corner = pixel(&pixels, 280, 112, 22);
            assert!(
                bevel_corner[0] < 30 && bevel_corner[1] < 30,
                "bevel cut on {backend:?}: {bevel_corner:?}"
            );
            let bevel_inside = pixel(&pixels, 280, 125, 35);
            assert!(
                bevel_inside[0] > 200 && bevel_inside[1] < 50,
                "bevel fill on {backend:?}: {bevel_inside:?}"
            );
            let circle_center = pixel(&pixels, 280, 50, 150);
            let circle_corner = pixel(&pixels, 280, 12, 112);
            assert!(
                circle_center[2] > 200 && circle_corner[2] < 30,
                "circle clip on {backend:?}: {circle_center:?} {circle_corner:?}"
            );
            let ring = pixel(&pixels, 280, 110, 150);
            let hole = pixel(&pixels, 280, 140, 150);
            assert!(
                ring[0] > 200 && ring[1] > 200 && hole[0] < 30 && hole[1] < 30,
                "even-odd clip on {backend:?}: {ring:?} {hole:?}"
            );
            let polygon_inside = pixel(&pixels, 280, 230, 130);
            let polygon_outside = pixel(&pixels, 280, 230, 170);
            assert!(
                polygon_inside[0] > 200
                    && polygon_inside[2] > 200
                    && polygon_outside[0] < 30
                    && polygon_outside[2] < 30,
                "shape clip on {backend:?}: {polygon_inside:?} {polygon_outside:?}"
            );
        }
    }
}
