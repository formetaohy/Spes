mod target;

pub use target::{OFFSCREEN_FORMAT, Offscreen};

use bytemuck::{Pod, Zeroable};
use spes_geometry::Size;
use spes_gpu::GpuDevice;
use spes_image::ImageAtlas;
use spes_paint::{ClipData, GradientInfo, GradientStopData, Instance, KIND_IMAGE, Scene};
use spes_text::{ATLAS_SIZE, GlyphAtlas};
use std::mem::size_of;
use wgpu::{
    BindGroup, BindGroupDescriptor, BindGroupEntry, BindGroupLayout, BindGroupLayoutDescriptor,
    BindGroupLayoutEntry, BindingResource, BindingType, BlendComponent, BlendFactor,
    BlendOperation, BlendState, Buffer, BufferBindingType, BufferDescriptor, BufferUsages,
    ColorTargetState, ColorWrites, CommandEncoderDescriptor, ComputePassDescriptor,
    ComputePipeline, ComputePipelineDescriptor, Device, Extent3d, FragmentState, LoadOp,
    MultisampleState, Operations, Origin3d, PipelineLayout, PipelineLayoutDescriptor,
    PrimitiveState, PrimitiveTopology, RenderPassColorAttachment, RenderPassDescriptor,
    RenderPipeline, RenderPipelineDescriptor, SamplerBindingType, SamplerDescriptor,
    ShaderModuleDescriptor, ShaderSource, ShaderStages, StoreOp, TextureAspect, TextureDescriptor,
    TextureDimension, TextureFormat, TextureSampleType, TextureUsages, TextureView,
    TextureViewDescriptor, TextureViewDimension, VertexState,
};

const INITIAL_CAPACITY: usize = 256;
const INITIAL_CLIPS: usize = 64;
const INITIAL_GRADIENTS: usize = 32;
const INITIAL_STOPS: usize = 128;
const WORKGROUP_SIZE: u32 = 64;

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
    padding: [f32; 2],
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
struct Capacities {
    instances: usize,
    clips: usize,
    gradients: usize,
    stops: usize,
}

impl Capacities {
    fn initial() -> Self {
        Self {
            instances: INITIAL_CAPACITY,
            clips: INITIAL_CLIPS,
            gradients: INITIAL_GRADIENTS,
            stops: INITIAL_STOPS,
        }
    }

    fn fit(self, instances: usize, clips: usize, gradients: usize, stops: usize) -> Self {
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
            gradients: grow(self.gradients, gradients, INITIAL_GRADIENTS),
            stops: grow(self.stops, stops, INITIAL_STOPS),
        }
    }
}

struct Buffers {
    uniforms: Buffer,
    instances: Buffer,
    clips: Buffer,
    gradients: Buffer,
    gradient_stops: Buffer,
    indices: Buffer,
    draw_args: Buffer,
}

struct Resources {
    buffers: Buffers,
    compute_group: BindGroup,
    render_group: BindGroup,
}

impl Resources {
    fn new(
        device: &Device,
        compute_layout: &BindGroupLayout,
        render_layout: &BindGroupLayout,
        atlas_view: &TextureView,
        image_view: &TextureView,
        sampler: &wgpu::Sampler,
        capacities: Capacities,
    ) -> Self {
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
        let index_buffer = storage_buffer(
            device,
            "spes.visible_indices",
            capacities.instances as u64 * 4,
        );
        let rank_buffer =
            storage_buffer(device, "spes.block_ranks", capacities.instances as u64 * 4);
        let sum_buffer = storage_buffer(device, "spes.block_sums", blocks * 4);
        let offset_buffer = storage_buffer(device, "spes.block_offsets", blocks * 4);
        let args_buffer = device.create_buffer(&BufferDescriptor {
            label: Some("spes.draw_args"),
            size: 16,
            usage: BufferUsages::STORAGE | BufferUsages::INDIRECT | BufferUsages::COPY_DST,
            mapped_at_creation: false,
        });
        let buffers = Buffers {
            uniforms: uniform_buffer,
            instances: instance_buffer,
            clips: clip_buffer,
            gradients: gradient_buffer,
            gradient_stops: stop_buffer,
            indices: index_buffer,
            draw_args: args_buffer,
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
            ],
        });
        let render_group = render_bind_group(
            device,
            render_layout,
            &buffers,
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
        atlas_view: &TextureView,
        image_view: &TextureView,
        sampler: &wgpu::Sampler,
    ) {
        self.render_group = render_bind_group(
            device,
            render_layout,
            &self.buffers,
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

pub struct RenderFrame<'a> {
    pub scene: &'a Scene,
    pub atlas: &'a GlyphAtlas,
    pub images: Option<&'a ImageAtlas>,
}

pub struct Renderer {
    format: TextureFormat,
    compute_layout: BindGroupLayout,
    render_layout: BindGroupLayout,
    cull_pipeline: ComputePipeline,
    scan_pipeline: ComputePipeline,
    scatter_pipeline: ComputePipeline,
    render_pipeline: RenderPipeline,
    atlas_texture: wgpu::Texture,
    atlas_view: TextureView,
    image_texture: wgpu::Texture,
    image_view: TextureView,
    sampler: wgpu::Sampler,
    capacities: Capacities,
    resources: Resources,
    atlas_revision: u64,
    atlas_size: u32,
    image_revision: u64,
    image_size: u32,
}

impl Renderer {
    pub fn new(gpu: &GpuDevice, format: TextureFormat) -> Self {
        let device = gpu.device();
        let compute_shader = device.create_shader_module(ShaderModuleDescriptor {
            label: Some("spes.gpu_driven"),
            source: ShaderSource::Wgsl(include_str!("gpu_driven.wgsl").into()),
        });
        let paint_shader = device.create_shader_module(ShaderModuleDescriptor {
            label: Some("spes.paint"),
            source: ShaderSource::Wgsl(include_str!("paint.wgsl").into()),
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
                texture_entry(3),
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
                    format,
                    blend: Some(PREMULTIPLIED),
                    write_mask: ColorWrites::ALL,
                })],
            }),
            multiview_mask: None,
            cache: None,
        });
        let (atlas_texture, atlas_view) =
            texture(device, "spes.atlas", ATLAS_SIZE, TextureFormat::Rgba8Unorm);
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
        let resources = Resources::new(
            device,
            &compute_layout,
            &render_layout,
            &atlas_view,
            &image_view,
            &sampler,
            capacities,
        );
        Self {
            format,
            compute_layout,
            render_layout,
            cull_pipeline,
            scan_pipeline,
            scatter_pipeline,
            render_pipeline,
            atlas_texture,
            atlas_view,
            image_texture,
            image_view,
            sampler,
            capacities,
            resources,
            atlas_revision: 0,
            atlas_size: ATLAS_SIZE,
            image_revision: 0,
            image_size: 1,
        }
    }

    pub fn format(&self) -> TextureFormat {
        self.format
    }

    pub fn render(
        &mut self,
        gpu: &GpuDevice,
        target: &TextureView,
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
            },
        );
    }

    pub fn render_with_images(
        &mut self,
        gpu: &GpuDevice,
        target: &TextureView,
        viewport: Size,
        scale: f32,
        frame: RenderFrame<'_>,
    ) {
        self.render_frame(gpu, target, viewport, scale, frame);
    }

    fn render_frame(
        &mut self,
        gpu: &GpuDevice,
        target: &TextureView,
        viewport: Size,
        scale: f32,
        frame: RenderFrame<'_>,
    ) {
        assert!(
            viewport.width > 0.0 && viewport.height > 0.0,
            "the viewport has a non-zero area"
        );
        assert!(scale > 0.0, "the display scale is positive");
        let RenderFrame {
            scene,
            atlas,
            images,
        } = frame;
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
        let mut textures_changed = false;
        if atlas.size() != self.atlas_size {
            let (created, view) = texture(
                device,
                "spes.atlas",
                atlas.size(),
                TextureFormat::Rgba8Unorm,
            );
            self.atlas_texture = created;
            self.atlas_view = view;
            self.atlas_size = atlas.size();
            textures_changed = true;
        }
        let image_atlas_size = if let Some(images) = images {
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
                textures_changed = true;
            }
            images.size() as f32
        } else {
            self.image_size as f32
        };
        if textures_changed {
            self.resources.rebind_textures(
                device,
                &self.render_layout,
                &self.atlas_view,
                &self.image_view,
                &self.sampler,
            );
            self.atlas_revision = 0;
            self.image_revision = 0;
        }
        let count = scene.instances().len();
        let capacities = self.capacities.fit(
            count,
            scene.clips().len(),
            scene.gradients().len(),
            scene.gradient_stops().len(),
        );
        if capacities != self.capacities {
            self.capacities = capacities;
            self.resources = Resources::new(
                device,
                &self.compute_layout,
                &self.render_layout,
                &self.atlas_view,
                &self.image_view,
                &self.sampler,
                self.capacities,
            );
        }
        let uniforms = Uniforms {
            viewport: [viewport.width, viewport.height],
            scale,
            count: count as u32,
            atlas_size: atlas.size() as f32,
            image_atlas_size,
            padding: [0.0; 2],
        };
        queue.write_buffer(
            &self.resources.buffers.uniforms,
            0,
            bytemuck::bytes_of(&uniforms),
        );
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
        if atlas.revision() != self.atlas_revision {
            queue.write_texture(
                wgpu::TexelCopyTextureInfo {
                    texture: &self.atlas_texture,
                    mip_level: 0,
                    origin: Origin3d::ZERO,
                    aspect: TextureAspect::All,
                },
                atlas.pixels(),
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
            self.atlas_revision = atlas.revision();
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
        let mut encoder = device.create_command_encoder(&CommandEncoderDescriptor {
            label: Some("spes.frame"),
        });
        {
            let mut pass = encoder.begin_compute_pass(&ComputePassDescriptor {
                label: Some("spes.gpu_driven"),
                timestamp_writes: None,
            });
            pass.set_bind_group(0, &self.resources.compute_group, &[]);
            let blocks = (count as u32).div_ceil(WORKGROUP_SIZE);
            if blocks > 0 {
                pass.set_pipeline(&self.cull_pipeline);
                pass.dispatch_workgroups(blocks, 1, 1);
            }
            pass.set_pipeline(&self.scan_pipeline);
            pass.dispatch_workgroups(1, 1, 1);
            if blocks > 0 {
                pass.set_pipeline(&self.scatter_pipeline);
                pass.dispatch_workgroups(blocks, 1, 1);
            }
        }
        {
            let mut pass = encoder.begin_render_pass(&RenderPassDescriptor {
                label: Some("spes.paint"),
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
            pass.set_pipeline(&self.render_pipeline);
            pass.set_bind_group(0, &self.resources.render_group, &[]);
            pass.draw_indirect(&self.resources.buffers.draw_args, 0);
        }
        queue.submit([encoder.finish()]);
    }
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

#[cfg(test)]
mod tests {
    use super::*;
    use spes_data::Store;
    use spes_document::parse_document;
    use spes_gpu::Backend;
    use spes_image::{ImageData, ImageSource, ImageStore};
    use spes_layout::LayoutEngine;
    use spes_paint::{PaintInput, Painter};
    use spes_text::TextEngine;
    use spes_ui::Ui;

    fn paint(text: &str, width: f32, height: f32, scale: f32) -> (Scene, GlyphAtlas) {
        let file = parse_document(text);
        let store = Store::new(file.data);
        let resolved = file.document.resolve(&store);
        let mut engine = TextEngine::new();
        let mut atlas = GlyphAtlas::new(512);
        let mut layout = LayoutEngine::new();
        layout.rebuild(
            &file.document,
            &resolved,
            &mut engine,
            Size::new(width, height),
        );
        let mut editors = std::collections::HashMap::new();
        let images = spes_image::ImageStore::new();
        let mut image_atlas = spes_image::ImageAtlas::new(256);
        let scene = Painter::new(PaintInput {
            document: &file.document,
            resolved: &resolved,
            layout: &layout,
            editors: &mut editors,
            focused: None,
            text: &mut engine,
            atlas: &mut atlas,
            images: &images,
            image_atlas: &mut image_atlas,
            scale,
            viewport: Size::new(width, height),
        })
        .paint();
        (scene, atlas)
    }

    fn open_backend(backend: Backend) -> Option<GpuDevice> {
        match GpuDevice::open_backend(backend).or_else(|_| GpuDevice::open_fallback(backend)) {
            Ok(gpu) => {
                eprintln!("rendering with {:?} on {}", gpu.backend(), gpu.info().name);
                Some(gpu)
            }
            Err(_) => None,
        }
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

    fn render_ui(ui: &mut Ui, gpu: &GpuDevice, width: u32, height: u32) -> Vec<u8> {
        let target = Offscreen::new(gpu.device(), width, height);
        let mut renderer = Renderer::new(gpu, Offscreen::format());
        renderer.render_with_images(
            gpu,
            target.view(),
            Size::new(width as f32, height as f32),
            1.0,
            RenderFrame {
                scene: ui.scene(),
                atlas: ui.atlas(),
                images: Some(ui.image_atlas()),
            },
        );
        target.read_rgba8(gpu)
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
        let mut images = ImageStore::new();
        images.insert(
            "sliced",
            ImageSource::Raster(ImageData::new(12, 12, pixels)),
        );
        let svg = r##"<svg xmlns="http://www.w3.org/2000/svg" width="10" height="10"><circle cx="5" cy="5" r="5" fill="#ff00ff"/></svg>"##;
        images.insert("dot", ImageSource::Vector(svg.into()));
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
            let mut ui = Ui::from_toml_with_images(source, Size::new(160.0, 80.0), images.clone());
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
            let mut renderer = Renderer::new(&gpu, Offscreen::format());
            renderer.render(
                &gpu,
                target.view(),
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
            let mut renderer = Renderer::new(&gpu, Offscreen::format());
            renderer.render(
                &gpu,
                target.view(),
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
}
