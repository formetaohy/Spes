use spes_geometry::Rect;
use wgpu::TextureFormat;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum FrameStage {
    CpuEncode,
    Compute,
    Layer,
    Present,
}

impl FrameStage {
    pub fn name(self) -> &'static str {
        match self {
            Self::CpuEncode => "cpu_encode",
            Self::Compute => "compute",
            Self::Layer => "layer",
            Self::Present => "present",
        }
    }
}

#[derive(Clone, Debug, PartialEq)]
pub struct FrameMarker {
    pub label: String,
    pub rect: Rect,
    pub color: [f32; 4],
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct FrameBudget {
    pub target_nanos: u64,
    pub frame_nanos: u64,
    pub cpu_encode_nanos: u64,
    pub gpu_nanos: u64,
    pub over_budget_nanos: u64,
    pub dominant_stage: Option<FrameStage>,
    pub dropped: bool,
    pub consecutive_dropped_frames: u32,
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct FrameTiming {
    pub frame_nanos: u64,
    pub target_nanos: Option<u64>,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct RenderDiagnosticsConfig {
    pub enabled: bool,
    pub markers: bool,
}

impl RenderDiagnosticsConfig {
    pub const fn enabled() -> Self {
        Self {
            enabled: true,
            markers: true,
        }
    }

    pub const fn off() -> Self {
        Self {
            enabled: false,
            markers: false,
        }
    }
}

impl Default for RenderDiagnosticsConfig {
    fn default() -> Self {
        Self::off()
    }
}

#[derive(Clone, Debug, PartialEq)]
pub struct CapturedFrame {
    width: u32,
    height: u32,
    format: TextureFormat,
    pixels: Vec<u8>,
}

impl CapturedFrame {
    pub(crate) fn new(width: u32, height: u32, format: TextureFormat, pixels: Vec<u8>) -> Self {
        assert!(
            width > 0 && height > 0,
            "a captured frame has a non-zero size"
        );
        let bytes_per_pixel = format
            .block_copy_size(None)
            .expect("a captured frame format has a block size")
            as usize;
        assert_eq!(
            pixels.len(),
            width as usize * height as usize * bytes_per_pixel,
            "captured frame pixels are tightly packed"
        );
        Self {
            width,
            height,
            format,
            pixels,
        }
    }

    pub fn width(&self) -> u32 {
        self.width
    }

    pub fn height(&self) -> u32 {
        self.height
    }

    pub fn format(&self) -> TextureFormat {
        self.format
    }

    pub fn pixels(&self) -> &[u8] {
        &self.pixels
    }

    pub fn to_rgba8(&self) -> Vec<u8> {
        match self.format {
            TextureFormat::Rgba8UnormSrgb | TextureFormat::Rgba8Unorm => self.pixels.clone(),
            TextureFormat::Bgra8UnormSrgb | TextureFormat::Bgra8Unorm => {
                let mut rgba = self.pixels.clone();
                for pixel in rgba.as_chunks_mut::<4>().0 {
                    pixel.swap(0, 2);
                }
                rgba
            }
            other => panic!("captured frame format {other:?} is not an 8-bit color format"),
        }
    }
}
