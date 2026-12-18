mod target;

pub use target::{OFFSCREEN_FORMAT, Offscreen};

use bytemuck::{Pod, Zeroable};
use spes_geometry::Size;
use spes_gpu::GpuDevice;
use spes_paint::Scene;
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
    padding: [f32; 3],
}

struct Resources {
    uniforms: Buffer,
    instances: Buffer,
    indices: Buffer,
    draw_args: Buffer,
    compute_group: BindGroup,
    render_group: BindGroup,
}

impl Resources {
    fn new(
        device: &Device,
        compute_layout: &BindGroupLayout,
        render_layout: &BindGroupLayout,
        atlas_view: &TextureView,
        sampler: &wgpu::Sampler,
        capacity: usize,
    ) -> Self {
        let blocks = capacity.div_ceil(WORKGROUP_SIZE as usize) as u64;
        let uniform_buffer = device.create_buffer(&BufferDescriptor {
            label: Some("spes.uniforms"),
            size: size_of::<Uniforms>() as u64,
            usage: BufferUsages::UNIFORM | BufferUsages::COPY_DST,
            mapped_at_creation: false,
        });
        let instance_buffer = device.create_buffer(&BufferDescriptor {
            label: Some("spes.instances"),
            size: (capacity * size_of::<spes_paint::Instance>()) as u64,
            usage: BufferUsages::STORAGE | BufferUsages::COPY_DST,
            mapped_at_creation: false,
        });
        let index_buffer = storage_buffer(device, "spes.visible_indices", capacity as u64 * 4);
        let rank_buffer = storage_buffer(device, "spes.block_ranks", capacity as u64 * 4);
        let sum_buffer = storage_buffer(device, "spes.block_sums", blocks * 4);
        let offset_buffer = storage_buffer(device, "spes.block_offsets", blocks * 4);
        let args_buffer = device.create_buffer(&BufferDescriptor {
            label: Some("spes.draw_args"),
            size: 16,
            usage: BufferUsages::STORAGE | BufferUsages::INDIRECT | BufferUsages::COPY_DST,
            mapped_at_creation: false,
        });
        let compute_group = device.create_bind_group(&BindGroupDescriptor {
            label: Some("spes.compute.group"),
            layout: compute_layout,
            entries: &[
                BindGroupEntry {
                    binding: 0,
                    resource: uniform_buffer.as_entire_binding(),
                },
                BindGroupEntry {
                    binding: 1,
                    resource: instance_buffer.as_entire_binding(),
                },
                BindGroupEntry {
                    binding: 2,
                    resource: index_buffer.as_entire_binding(),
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
                    resource: args_buffer.as_entire_binding(),
                },
            ],
        });
        let render_group = render_bind_group(
            device,
            render_layout,
            &uniform_buffer,
            &instance_buffer,
            &index_buffer,
            atlas_view,
            sampler,
        );
        Self {
            uniforms: uniform_buffer,
            instances: instance_buffer,
            indices: index_buffer,
            draw_args: args_buffer,
            compute_group,
            render_group,
        }
    }

    fn rebind_atlas(
        &mut self,
        device: &Device,
        render_layout: &BindGroupLayout,
        atlas_view: &TextureView,
        sampler: &wgpu::Sampler,
    ) {
        self.render_group = render_bind_group(
            device,
            render_layout,
            &self.uniforms,
            &self.instances,
            &self.indices,
            atlas_view,
            sampler,
        );
    }
}

fn render_bind_group(
    device: &Device,
    layout: &BindGroupLayout,
    uniforms: &Buffer,
    instances: &Buffer,
    indices: &Buffer,
    atlas_view: &TextureView,
    sampler: &wgpu::Sampler,
) -> BindGroup {
    device.create_bind_group(&BindGroupDescriptor {
        label: Some("spes.render.group"),
        layout,
        entries: &[
            BindGroupEntry {
                binding: 0,
                resource: uniforms.as_entire_binding(),
            },
            BindGroupEntry {
                binding: 1,
                resource: instances.as_entire_binding(),
            },
            BindGroupEntry {
                binding: 2,
                resource: indices.as_entire_binding(),
            },
            BindGroupEntry {
                binding: 3,
                resource: BindingResource::TextureView(atlas_view),
            },
            BindGroupEntry {
                binding: 4,
                resource: BindingResource::Sampler(sampler),
            },
        ],
    })
}

fn atlas_texture(device: &Device, size: u32) -> (wgpu::Texture, TextureView) {
    let texture = device.create_texture(&TextureDescriptor {
        label: Some("spes.atlas"),
        size: Extent3d {
            width: size,
            height: size,
            depth_or_array_layers: 1,
        },
        mip_level_count: 1,
        sample_count: 1,
        dimension: TextureDimension::D2,
        format: TextureFormat::Rgba8Unorm,
        usage: TextureUsages::TEXTURE_BINDING | TextureUsages::COPY_DST,
        view_formats: &[],
    });
    let view = texture.create_view(&TextureViewDescriptor::default());
    (texture, view)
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
    sampler: wgpu::Sampler,
    capacity: usize,
    resources: Resources,
    atlas_revision: u64,
    atlas_size: u32,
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
                    ShaderStages::VERTEX,
                ),
                storage_entry(
                    2,
                    BufferBindingType::Storage { read_only: true },
                    ShaderStages::VERTEX,
                ),
                BindGroupLayoutEntry {
                    binding: 3,
                    visibility: ShaderStages::FRAGMENT,
                    ty: BindingType::Texture {
                        sample_type: TextureSampleType::Float { filterable: true },
                        view_dimension: TextureViewDimension::D2,
                        multisampled: false,
                    },
                    count: None,
                },
                BindGroupLayoutEntry {
                    binding: 4,
                    visibility: ShaderStages::FRAGMENT,
                    ty: BindingType::Sampler(SamplerBindingType::Filtering),
                    count: None,
                },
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
        let (atlas_texture, atlas_view) = atlas_texture(device, ATLAS_SIZE);
        let sampler = device.create_sampler(&SamplerDescriptor {
            label: Some("spes.atlas.sampler"),
            address_mode_u: wgpu::AddressMode::ClampToEdge,
            address_mode_v: wgpu::AddressMode::ClampToEdge,
            mag_filter: wgpu::FilterMode::Linear,
            min_filter: wgpu::FilterMode::Linear,
            ..Default::default()
        });
        let resources = Resources::new(
            device,
            &compute_layout,
            &render_layout,
            &atlas_view,
            &sampler,
            INITIAL_CAPACITY,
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
            sampler,
            capacity: INITIAL_CAPACITY,
            resources,
            atlas_revision: 0,
            atlas_size: ATLAS_SIZE,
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
        assert!(
            viewport.width > 0.0 && viewport.height > 0.0,
            "the viewport has a non-zero area"
        );
        assert!(scale > 0.0, "the display scale is positive");
        let device = gpu.device();
        let queue = gpu.queue();
        if atlas.size() != self.atlas_size {
            let (texture, view) = atlas_texture(device, atlas.size());
            self.atlas_texture = texture;
            self.atlas_view = view;
            self.atlas_size = atlas.size();
            self.resources.rebind_atlas(
                device,
                &self.render_layout,
                &self.atlas_view,
                &self.sampler,
            );
            self.atlas_revision = 0;
        }
        let count = scene.instances().len();
        if count > self.capacity {
            self.capacity = count.next_power_of_two().max(INITIAL_CAPACITY);
            self.resources = Resources::new(
                device,
                &self.compute_layout,
                &self.render_layout,
                &self.atlas_view,
                &self.sampler,
                self.capacity,
            );
        }
        let uniforms = Uniforms {
            viewport: [viewport.width, viewport.height],
            scale,
            count: count as u32,
            atlas_size: atlas.size() as f32,
            padding: [0.0; 3],
        };
        queue.write_buffer(&self.resources.uniforms, 0, bytemuck::bytes_of(&uniforms));
        if count > 0 {
            queue.write_buffer(
                &self.resources.instances,
                0,
                bytemuck::cast_slice(scene.instances()),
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
            pass.draw_indirect(&self.resources.draw_args, 0);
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
    use spes_layout::LayoutEngine;
    use spes_paint::{PaintInput, Painter};
    use spes_text::TextEngine;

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
        let scene = Painter::new(PaintInput {
            document: &file.document,
            resolved: &resolved,
            layout: &layout,
            editors: &mut editors,
            focused: None,
            text: &mut engine,
            atlas: &mut atlas,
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
