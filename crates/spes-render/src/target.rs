use spes_gpu::GpuDevice;
use wgpu::{BufferUsages, Extent3d, TextureFormat, TextureUsages, TextureView};

pub const OFFSCREEN_FORMAT: TextureFormat = TextureFormat::Rgba8UnormSrgb;

#[derive(Clone, Copy)]
pub struct RenderTarget<'a> {
    view: &'a TextureView,
    format: TextureFormat,
}

impl<'a> RenderTarget<'a> {
    pub fn new(view: &'a TextureView, format: TextureFormat) -> Self {
        Self { view, format }
    }

    pub fn view(&self) -> &'a TextureView {
        self.view
    }

    pub fn format(&self) -> TextureFormat {
        self.format
    }
}

pub struct Offscreen {
    texture: wgpu::Texture,
    view: wgpu::TextureView,
    width: u32,
    height: u32,
    format: TextureFormat,
}

impl Offscreen {
    pub fn new(device: &wgpu::Device, width: u32, height: u32) -> Self {
        Self::with_format(device, width, height, OFFSCREEN_FORMAT)
    }

    pub fn with_format(
        device: &wgpu::Device,
        width: u32,
        height: u32,
        format: TextureFormat,
    ) -> Self {
        assert!(
            width > 0 && height > 0,
            "an offscreen target has a non-zero size"
        );
        assert!(
            matches!(
                format,
                TextureFormat::Rgba8UnormSrgb | TextureFormat::Rgba8Unorm
            ),
            "an offscreen target uses an RGBA8 format"
        );
        let texture = device.create_texture(&wgpu::TextureDescriptor {
            label: Some("spes.offscreen"),
            size: Extent3d {
                width,
                height,
                depth_or_array_layers: 1,
            },
            mip_level_count: 1,
            sample_count: 1,
            dimension: wgpu::TextureDimension::D2,
            format,
            usage: TextureUsages::RENDER_ATTACHMENT | TextureUsages::COPY_SRC,
            view_formats: &[],
        });
        let view = texture.create_view(&wgpu::TextureViewDescriptor::default());
        Self {
            texture,
            view,
            width,
            height,
            format,
        }
    }

    pub fn target(&self) -> RenderTarget<'_> {
        RenderTarget::new(&self.view, self.format)
    }

    pub fn format(&self) -> TextureFormat {
        self.format
    }

    pub fn view(&self) -> &wgpu::TextureView {
        &self.view
    }

    pub fn width(&self) -> u32 {
        self.width
    }

    pub fn height(&self) -> u32 {
        self.height
    }

    pub fn read_rgba8(&self, gpu: &GpuDevice) -> Vec<u8> {
        let device = gpu.device();
        let bytes_per_row = (self.width * 4).div_ceil(256) * 256;
        let buffer = device.create_buffer(&wgpu::BufferDescriptor {
            label: Some("spes.readback"),
            size: u64::from(bytes_per_row) * u64::from(self.height),
            usage: BufferUsages::COPY_DST | BufferUsages::MAP_READ,
            mapped_at_creation: false,
        });
        let mut encoder = device.create_command_encoder(&wgpu::CommandEncoderDescriptor {
            label: Some("spes.readback"),
        });
        encoder.copy_texture_to_buffer(
            wgpu::TexelCopyTextureInfo {
                texture: &self.texture,
                mip_level: 0,
                origin: wgpu::Origin3d::ZERO,
                aspect: wgpu::TextureAspect::All,
            },
            wgpu::TexelCopyBufferInfo {
                buffer: &buffer,
                layout: wgpu::TexelCopyBufferLayout {
                    offset: 0,
                    bytes_per_row: Some(bytes_per_row),
                    rows_per_image: Some(self.height),
                },
            },
            Extent3d {
                width: self.width,
                height: self.height,
                depth_or_array_layers: 1,
            },
        );
        gpu.queue().submit([encoder.finish()]);
        let slice = buffer.slice(..);
        let (sender, receiver) = std::sync::mpsc::channel();
        slice.map_async(wgpu::MapMode::Read, move |result| {
            let _ = sender.send(result);
        });
        device
            .poll(wgpu::PollType::wait_indefinitely())
            .expect("the device completes the readback");
        receiver
            .recv()
            .expect("the readback callback reports")
            .expect("the readback buffer maps");
        let mapped = slice
            .get_mapped_range()
            .expect("the mapped readback range is readable");
        let mut pixels = Vec::with_capacity((self.width * self.height * 4) as usize);
        for row in 0..self.height {
            let start = (row * bytes_per_row) as usize;
            pixels.extend_from_slice(&mapped[start..start + (self.width * 4) as usize]);
        }
        drop(mapped);
        buffer.unmap();
        pixels
    }
}
