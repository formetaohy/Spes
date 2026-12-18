use spes_color::{ColorSpace, OutputEncoding};
use spes_gpu::GpuDevice;
use wgpu::{BufferUsages, Extent3d, TextureFormat, TextureUsages, TextureView};

pub const OFFSCREEN_FORMAT: TextureFormat = TextureFormat::Rgba8UnormSrgb;

pub fn supports_output(format: TextureFormat, encoding: OutputEncoding) -> bool {
    match encoding.color_space {
        ColorSpace::Srgb => matches!(
            format,
            TextureFormat::Rgba8UnormSrgb
                | TextureFormat::Bgra8UnormSrgb
                | TextureFormat::Rgba8Unorm
                | TextureFormat::Bgra8Unorm
                | TextureFormat::Rgba16Float
                | TextureFormat::Rgb10a2Unorm
        ),
        ColorSpace::DisplayP3 => {
            matches!(
                format,
                TextureFormat::Rgba8Unorm | TextureFormat::Bgra8Unorm
            )
        }
        ColorSpace::ExtendedSrgbLinear
        | ColorSpace::ExtendedSrgb
        | ColorSpace::ExtendedDisplayP3 => format == TextureFormat::Rgba16Float,
        ColorSpace::Bt2100Pq | ColorSpace::Bt2100Hlg => {
            matches!(
                format,
                TextureFormat::Rgb10a2Unorm | TextureFormat::Rgba16Float
            )
        }
    }
}

#[derive(Clone, Copy)]
pub struct RenderTarget<'a> {
    view: &'a TextureView,
    format: TextureFormat,
    encoding: OutputEncoding,
}

impl<'a> RenderTarget<'a> {
    pub fn new(view: &'a TextureView, format: TextureFormat, encoding: OutputEncoding) -> Self {
        assert!(
            supports_output(format, encoding),
            "the target format {format:?} cannot represent {}",
            encoding.color_space.name()
        );
        Self {
            view,
            format,
            encoding,
        }
    }

    pub fn view(&self) -> &'a TextureView {
        self.view
    }

    pub fn format(&self) -> TextureFormat {
        self.format
    }

    pub fn encoding(&self) -> OutputEncoding {
        self.encoding
    }
}

pub struct Offscreen {
    texture: wgpu::Texture,
    view: wgpu::TextureView,
    width: u32,
    height: u32,
    format: TextureFormat,
    encoding: OutputEncoding,
}

impl Offscreen {
    pub fn new(device: &wgpu::Device, width: u32, height: u32) -> Self {
        Self::with_output(
            device,
            width,
            height,
            OFFSCREEN_FORMAT,
            OutputEncoding::srgb(),
        )
    }

    pub fn with_format(
        device: &wgpu::Device,
        width: u32,
        height: u32,
        format: TextureFormat,
    ) -> Self {
        Self::with_output(device, width, height, format, OutputEncoding::srgb())
    }

    pub fn with_output(
        device: &wgpu::Device,
        width: u32,
        height: u32,
        format: TextureFormat,
        encoding: OutputEncoding,
    ) -> Self {
        assert!(
            width > 0 && height > 0,
            "an offscreen target has a non-zero size"
        );
        assert!(
            matches!(
                format,
                TextureFormat::Rgba8UnormSrgb
                    | TextureFormat::Rgba8Unorm
                    | TextureFormat::Rgba16Float
                    | TextureFormat::Rgb10a2Unorm
            ),
            "an offscreen target uses a supported RGBA format"
        );
        assert!(
            supports_output(format, encoding),
            "the offscreen format {format:?} cannot represent {}",
            encoding.color_space.name()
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
            encoding,
        }
    }

    pub fn target(&self) -> RenderTarget<'_> {
        RenderTarget::new(&self.view, self.format, self.encoding)
    }

    pub fn format(&self) -> TextureFormat {
        self.format
    }

    pub fn encoding(&self) -> OutputEncoding {
        self.encoding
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
        assert!(
            matches!(
                self.format,
                TextureFormat::Rgba8UnormSrgb | TextureFormat::Rgba8Unorm
            ),
            "read_rgba8 requires an RGBA8 target"
        );
        self.read_raw(gpu, 4)
    }

    pub fn read_rgba16_float(&self, gpu: &GpuDevice) -> Vec<[f32; 4]> {
        assert_eq!(
            self.format,
            TextureFormat::Rgba16Float,
            "read_rgba16_float requires an Rgba16Float target"
        );
        let raw = self.read_raw(gpu, 8);
        raw.as_chunks::<8>()
            .0
            .iter()
            .map(|pixel| {
                [
                    half_to_f32(u16::from_le_bytes([pixel[0], pixel[1]])),
                    half_to_f32(u16::from_le_bytes([pixel[2], pixel[3]])),
                    half_to_f32(u16::from_le_bytes([pixel[4], pixel[5]])),
                    half_to_f32(u16::from_le_bytes([pixel[6], pixel[7]])),
                ]
            })
            .collect()
    }

    pub fn read_rgb10a2(&self, gpu: &GpuDevice) -> Vec<[f32; 4]> {
        assert_eq!(
            self.format,
            TextureFormat::Rgb10a2Unorm,
            "read_rgb10a2 requires an Rgb10a2Unorm target"
        );
        let raw = self.read_raw(gpu, 4);
        raw.as_chunks::<4>()
            .0
            .iter()
            .map(|pixel| {
                let packed = u32::from_le_bytes([pixel[0], pixel[1], pixel[2], pixel[3]]);
                [
                    (packed & 0x3ff) as f32 / 1023.0,
                    ((packed >> 10) & 0x3ff) as f32 / 1023.0,
                    ((packed >> 20) & 0x3ff) as f32 / 1023.0,
                    ((packed >> 30) & 0x3) as f32 / 3.0,
                ]
            })
            .collect()
    }

    fn read_raw(&self, gpu: &GpuDevice, bytes_per_pixel: u32) -> Vec<u8> {
        let device = gpu.device();
        let row_bytes = self.width * bytes_per_pixel;
        let bytes_per_row = row_bytes.div_ceil(256) * 256;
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
        let mut pixels = Vec::with_capacity((row_bytes * self.height) as usize);
        for row in 0..self.height {
            let start = (row * bytes_per_row) as usize;
            pixels.extend_from_slice(&mapped[start..start + row_bytes as usize]);
        }
        drop(mapped);
        buffer.unmap();
        pixels
    }
}

fn half_to_f32(bits: u16) -> f32 {
    let sign = u32::from(bits >> 15) << 31;
    let exponent = (bits >> 10) & 0x1f;
    let mantissa = u32::from(bits & 0x3ff);
    if exponent == 0 {
        if mantissa == 0 {
            return f32::from_bits(sign);
        }
        let mut value = mantissa;
        let mut shift = 0u32;
        while value & 0x400 == 0 {
            value <<= 1;
            shift += 1;
        }
        value &= 0x3ff;
        let exponent_bits = (127 - 15 - shift + 1) << 23;
        return f32::from_bits(sign | exponent_bits | (value << 13));
    }
    if exponent == 0x1f {
        if mantissa == 0 {
            return f32::from_bits(sign | 0x7f80_0000);
        }
        return f32::from_bits(sign | 0x7fc0_0000 | (mantissa << 13));
    }
    let exponent_bits = (u32::from(exponent) + (127 - 15)) << 23;
    f32::from_bits(sign | exponent_bits | (mantissa << 13))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn half_precision_values_decode_to_f32() {
        assert_eq!(half_to_f32(0x0000), 0.0);
        assert_eq!(half_to_f32(0x3c00), 1.0);
        assert_eq!(half_to_f32(0x4000), 2.0);
        assert_eq!(half_to_f32(0xbc00), -1.0);
        assert_eq!(half_to_f32(0x3800), 0.5);
        assert_eq!(half_to_f32(0x0001), 2.0_f32.powi(-24));
        assert_eq!(half_to_f32(0x7c00), f32::INFINITY);
        assert!(half_to_f32(0x7e00).is_nan());
    }
}
