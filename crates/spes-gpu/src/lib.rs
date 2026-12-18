use spes_color::{ColorSpace, OutputEncoding};
use std::fmt::{self, Display, Formatter};
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum Backend {
    Dx12,
    Vulkan,
    Metal,
}

impl Backend {
    pub const ALL: [Self; 3] = [Self::Dx12, Self::Vulkan, Self::Metal];

    pub fn wgpu(self) -> wgpu::Backends {
        match self {
            Self::Dx12 => wgpu::Backends::DX12,
            Self::Vulkan => wgpu::Backends::VULKAN,
            Self::Metal => wgpu::Backends::METAL,
        }
    }

    pub fn from_wgpu(backend: wgpu::Backend) -> Option<Self> {
        match backend {
            wgpu::Backend::Dx12 => Some(Self::Dx12),
            wgpu::Backend::Vulkan => Some(Self::Vulkan),
            wgpu::Backend::Metal => Some(Self::Metal),
            _ => None,
        }
    }

    pub fn name(self) -> &'static str {
        match self {
            Self::Dx12 => "dx12",
            Self::Vulkan => "vulkan",
            Self::Metal => "metal",
        }
    }
}

pub const MODERN_BACKENDS: wgpu::Backends = wgpu::Backends::DX12
    .union(wgpu::Backends::VULKAN)
    .union(wgpu::Backends::METAL);

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum AdapterKind {
    Hardware,
    Software,
}

impl AdapterKind {
    pub const ALL: [Self; 2] = [Self::Hardware, Self::Software];

    pub fn name(self) -> &'static str {
        match self {
            Self::Hardware => "hardware",
            Self::Software => "software",
        }
    }
}

#[derive(Debug)]
pub enum GpuError {
    NoAdapter(String),
    NoDevice(String),
    NoSurface(String),
}

impl Display for GpuError {
    fn fmt(&self, out: &mut Formatter<'_>) -> fmt::Result {
        match self {
            Self::NoAdapter(detail) => write!(out, "no graphics adapter: {detail}"),
            Self::NoDevice(detail) => write!(out, "no graphics device: {detail}"),
            Self::NoSurface(detail) => write!(out, "no present surface: {detail}"),
        }
    }
}

impl std::error::Error for GpuError {}

pub struct GpuDevice {
    instance: wgpu::Instance,
    adapter: wgpu::Adapter,
    device: wgpu::Device,
    queue: wgpu::Queue,
    info: wgpu::AdapterInfo,
    lost: Arc<AtomicBool>,
}

impl GpuDevice {
    pub fn open() -> Self {
        Self::request(
            MODERN_BACKENDS,
            wgpu::PowerPreference::HighPerformance,
            AdapterKind::Hardware,
            false,
        )
        .or_else(|_| {
            Self::request(
                MODERN_BACKENDS,
                wgpu::PowerPreference::HighPerformance,
                AdapterKind::Software,
                true,
            )
        })
        .expect("a modern graphics backend is available")
    }

    pub fn open_backend(backend: Backend) -> Result<Self, GpuError> {
        Self::open_adapter(backend, AdapterKind::Hardware)
    }

    pub fn open_software(backend: Backend) -> Result<Self, GpuError> {
        Self::open_adapter(backend, AdapterKind::Software)
    }

    pub fn open_adapter(backend: Backend, kind: AdapterKind) -> Result<Self, GpuError> {
        match kind {
            AdapterKind::Hardware => Self::request(
                backend.wgpu(),
                wgpu::PowerPreference::HighPerformance,
                AdapterKind::Hardware,
                false,
            ),
            AdapterKind::Software => Self::request(
                backend.wgpu(),
                wgpu::PowerPreference::HighPerformance,
                AdapterKind::Software,
                true,
            ),
        }
    }

    fn request(
        backends: wgpu::Backends,
        power: wgpu::PowerPreference,
        kind: AdapterKind,
        fallback: bool,
    ) -> Result<Self, GpuError> {
        let backends = backends & MODERN_BACKENDS;
        assert!(
            !backends.is_empty(),
            "at least one of dx12, vulkan or metal is requested"
        );
        let instance = wgpu::Instance::new(wgpu::InstanceDescriptor {
            backends,
            flags: wgpu::InstanceFlags::default(),
            memory_budget_thresholds: Default::default(),
            backend_options: Default::default(),
            display: None,
        });
        let adapter = pollster::block_on(instance.request_adapter(&wgpu::RequestAdapterOptions {
            power_preference: power,
            force_fallback_adapter: fallback,
            compatible_surface: None,
            apply_limit_buckets: false,
        }))
        .map_err(|error| GpuError::NoAdapter(error.to_string()))?;
        let info = adapter.get_info();
        assert!(
            Backend::from_wgpu(info.backend).is_some(),
            "the adapter uses a modern backend: {:?}",
            info.backend
        );
        let software = info.device_type == wgpu::DeviceType::Cpu;
        let matched = match kind {
            AdapterKind::Hardware => !software,
            AdapterKind::Software => software,
        };
        if !matched {
            return Err(GpuError::NoAdapter(format!(
                "the {} adapter selection returned {}",
                kind.name(),
                info.name
            )));
        }
        let required_features = wgpu::Features::INDIRECT_FIRST_INSTANCE;
        assert!(
            adapter.features().contains(required_features),
            "the adapter supports indirect first-instance draws"
        );
        let available = adapter.features();
        let optional = available
            & (wgpu::Features::TIMESTAMP_QUERY | wgpu::Features::TIMESTAMP_QUERY_INSIDE_ENCODERS);
        let (device, queue) = pollster::block_on(adapter.request_device(&wgpu::DeviceDescriptor {
            label: Some("spes"),
            required_features: required_features | optional,
            required_limits: adapter.limits(),
            ..Default::default()
        }))
        .map_err(|error| GpuError::NoDevice(error.to_string()))?;
        let lost = Arc::new(AtomicBool::new(false));
        let lost_flag = Arc::clone(&lost);
        device.set_device_lost_callback(move |_reason, _message| {
            lost_flag.store(true, Ordering::Relaxed);
        });
        Ok(Self {
            instance,
            adapter,
            device,
            queue,
            info,
            lost,
        })
    }

    pub fn is_lost(&self) -> bool {
        self.lost.load(Ordering::Relaxed)
    }

    pub fn device(&self) -> &wgpu::Device {
        &self.device
    }

    pub fn queue(&self) -> &wgpu::Queue {
        &self.queue
    }

    pub fn adapter(&self) -> &wgpu::Adapter {
        &self.adapter
    }

    pub fn info(&self) -> &wgpu::AdapterInfo {
        &self.info
    }

    pub fn supports_timestamp_profiling(&self) -> bool {
        self.device.features().contains(
            wgpu::Features::TIMESTAMP_QUERY | wgpu::Features::TIMESTAMP_QUERY_INSIDE_ENCODERS,
        )
    }

    pub fn backend(&self) -> Backend {
        Backend::from_wgpu(self.info.backend).expect("the device uses a modern backend")
    }

    pub fn create_surface(
        &self,
        target: impl Into<wgpu::SurfaceTarget<'static>>,
        width: u32,
        height: u32,
        options: SurfaceOptions,
    ) -> Surface {
        assert!(
            width > 0 && height > 0,
            "a surface has a non-zero pixel size"
        );
        let surface = self
            .instance
            .create_surface(target)
            .expect("the window provides a present surface");
        let capabilities = surface.get_capabilities(&self.adapter);
        let hdr_info = surface.display_hdr_info(&self.adapter);
        let choice = select_output(&capabilities, &hdr_info, options.color_space)
            .expect("the present surface supports a renderable color space");
        let config = wgpu::SurfaceConfiguration {
            usage: wgpu::TextureUsages::RENDER_ATTACHMENT,
            format: choice.format,
            color_space: to_wgpu_color_space(choice.color_space),
            width,
            height,
            present_mode: wgpu::PresentMode::Fifo,
            desired_maximum_frame_latency: 2,
            alpha_mode: wgpu::CompositeAlphaMode::Auto,
            view_formats: Vec::new(),
        };
        surface.configure(&self.device, &config);
        Surface {
            surface,
            config,
            color_space: choice.color_space,
            encoding: output_encoding(choice.color_space, &hdr_info),
            preference: options.color_space,
            hdr_info,
        }
    }
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash)]
pub struct SurfaceOptions {
    pub color_space: ColorSpacePreference,
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash)]
pub enum ColorSpacePreference {
    #[default]
    Auto,
    Srgb,
    WideGamut,
    Hdr,
}

impl ColorSpacePreference {
    pub fn name(self) -> &'static str {
        match self {
            Self::Auto => "auto",
            Self::Srgb => "srgb",
            Self::WideGamut => "wide-gamut",
            Self::Hdr => "hdr",
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct SurfaceOutput {
    pub format: wgpu::TextureFormat,
    pub color_space: ColorSpace,
}

pub fn select_output(
    capabilities: &wgpu::SurfaceCapabilities,
    hdr_info: &wgpu::DisplayHdrInfo,
    preference: ColorSpacePreference,
) -> Option<SurfaceOutput> {
    let hdr_order = [
        ColorSpace::Bt2100Pq,
        ColorSpace::ExtendedSrgbLinear,
        ColorSpace::ExtendedSrgb,
        ColorSpace::ExtendedDisplayP3,
        ColorSpace::Bt2100Hlg,
    ];
    let wide_order = [ColorSpace::DisplayP3];
    let sdr_order = [ColorSpace::Srgb];
    let spaces: Vec<ColorSpace> = match preference {
        ColorSpacePreference::Srgb => sdr_order.to_vec(),
        ColorSpacePreference::WideGamut => wide_order.into_iter().chain(sdr_order).collect(),
        ColorSpacePreference::Hdr => hdr_order
            .into_iter()
            .chain(wide_order)
            .chain(sdr_order)
            .collect(),
        ColorSpacePreference::Auto => {
            if hdr_is_active(hdr_info) {
                hdr_order
                    .into_iter()
                    .chain(wide_order)
                    .chain(sdr_order)
                    .collect()
            } else {
                wide_order.into_iter().chain(sdr_order).collect()
            }
        }
    };
    for color_space in spaces {
        let Some(flag) = to_wgpu_color_space(color_space).to_color_spaces() else {
            continue;
        };
        for format in format_order(color_space) {
            let supported = capabilities
                .format_capabilities
                .iter()
                .any(|entry| entry.format == *format && entry.color_spaces.contains(flag));
            if supported {
                return Some(SurfaceOutput {
                    format: *format,
                    color_space,
                });
            }
        }
    }
    None
}

fn hdr_is_active(info: &wgpu::DisplayHdrInfo) -> bool {
    info.tone_map_headroom()
        .is_some_and(|headroom| headroom > 1.0)
        || info.coarse.and_then(|coarse| coarse.high_dynamic_range) == Some(true)
}

fn format_order(color_space: ColorSpace) -> &'static [wgpu::TextureFormat] {
    use wgpu::TextureFormat;
    match color_space {
        ColorSpace::Srgb => &[
            TextureFormat::Bgra8UnormSrgb,
            TextureFormat::Rgba8UnormSrgb,
            TextureFormat::Bgra8Unorm,
            TextureFormat::Rgba8Unorm,
            TextureFormat::Rgba16Float,
            TextureFormat::Rgb10a2Unorm,
        ],
        ColorSpace::DisplayP3 => &[
            TextureFormat::Bgra8Unorm,
            TextureFormat::Rgba8Unorm,
            TextureFormat::Rgba16Float,
        ],
        ColorSpace::ExtendedSrgbLinear
        | ColorSpace::ExtendedSrgb
        | ColorSpace::ExtendedDisplayP3 => &[TextureFormat::Rgba16Float],
        ColorSpace::Bt2100Pq | ColorSpace::Bt2100Hlg => {
            &[TextureFormat::Rgb10a2Unorm, TextureFormat::Rgba16Float]
        }
    }
}

fn to_wgpu_color_space(color_space: ColorSpace) -> wgpu::SurfaceColorSpace {
    match color_space {
        ColorSpace::Srgb => wgpu::SurfaceColorSpace::Srgb,
        ColorSpace::ExtendedSrgbLinear => wgpu::SurfaceColorSpace::ExtendedSrgbLinear,
        ColorSpace::DisplayP3 => wgpu::SurfaceColorSpace::DisplayP3,
        ColorSpace::Bt2100Pq => wgpu::SurfaceColorSpace::Bt2100Pq,
        ColorSpace::Bt2100Hlg => wgpu::SurfaceColorSpace::Bt2100Hlg,
        ColorSpace::ExtendedSrgb => wgpu::SurfaceColorSpace::ExtendedSrgb,
        ColorSpace::ExtendedDisplayP3 => wgpu::SurfaceColorSpace::ExtendedDisplayP3,
    }
}

fn output_encoding(color_space: ColorSpace, hdr_info: &wgpu::DisplayHdrInfo) -> OutputEncoding {
    let reference_white_nits = hdr_info
        .luminance
        .and_then(|luminance| luminance.sdr_white_nits)
        .filter(|nits| nits.is_finite() && *nits > 0.0)
        .unwrap_or(203.0);
    let peak_nits = hdr_info
        .luminance
        .and_then(|luminance| luminance.max_nits)
        .filter(|nits| nits.is_finite() && *nits > 0.0)
        .unwrap_or(1000.0)
        .max(reference_white_nits);
    OutputEncoding::new(color_space, reference_white_nits, peak_nits)
}

pub struct Surface {
    surface: wgpu::Surface<'static>,
    config: wgpu::SurfaceConfiguration,
    color_space: ColorSpace,
    encoding: OutputEncoding,
    preference: ColorSpacePreference,
    hdr_info: wgpu::DisplayHdrInfo,
}

impl Surface {
    pub fn format(&self) -> wgpu::TextureFormat {
        self.config.format
    }

    pub fn color_space(&self) -> ColorSpace {
        self.color_space
    }

    pub fn encoding(&self) -> OutputEncoding {
        self.encoding
    }

    pub fn preference(&self) -> ColorSpacePreference {
        self.preference
    }

    pub fn hdr_info(&self) -> &wgpu::DisplayHdrInfo {
        &self.hdr_info
    }

    pub fn size(&self) -> (u32, u32) {
        (self.config.width, self.config.height)
    }

    pub fn resize(&mut self, gpu: &GpuDevice, width: u32, height: u32) {
        assert!(width > 0 && height > 0, "a surface has a non-zero size");
        self.config.width = width;
        self.config.height = height;
        self.surface.configure(&gpu.device, &self.config);
    }

    pub fn reconfigure(&mut self, gpu: &GpuDevice) {
        self.surface.configure(&gpu.device, &self.config);
    }

    pub fn set_color_space_preference(
        &mut self,
        gpu: &GpuDevice,
        preference: ColorSpacePreference,
    ) -> bool {
        self.preference = preference;
        self.renegotiate(gpu)
    }

    pub fn renegotiate(&mut self, gpu: &GpuDevice) -> bool {
        let capabilities = self.surface.get_capabilities(&gpu.adapter);
        let hdr_info = self.surface.display_hdr_info(&gpu.adapter);
        let choice = select_output(&capabilities, &hdr_info, self.preference)
            .expect("the present surface supports a renderable color space");
        let encoding = output_encoding(choice.color_space, &hdr_info);
        self.hdr_info = hdr_info;
        if choice.format == self.config.format && choice.color_space == self.color_space {
            self.encoding = encoding;
            return false;
        }
        self.config.format = choice.format;
        self.config.color_space = to_wgpu_color_space(choice.color_space);
        self.surface.configure(&gpu.device, &self.config);
        self.color_space = choice.color_space;
        self.encoding = encoding;
        true
    }

    pub fn acquire(&mut self) -> AcquiredSurface {
        match self.surface.get_current_texture() {
            wgpu::CurrentSurfaceTexture::Success(frame)
            | wgpu::CurrentSurfaceTexture::Suboptimal(frame) => AcquiredSurface::Frame(frame),
            wgpu::CurrentSurfaceTexture::Timeout | wgpu::CurrentSurfaceTexture::Occluded => {
                AcquiredSurface::Skipped
            }
            wgpu::CurrentSurfaceTexture::Outdated => AcquiredSurface::Outdated,
            wgpu::CurrentSurfaceTexture::Lost => AcquiredSurface::Lost,
            wgpu::CurrentSurfaceTexture::Validation => {
                panic!("the present surface failed validation");
            }
        }
    }
}

pub enum AcquiredSurface {
    Frame(wgpu::SurfaceTexture),
    Outdated,
    Lost,
    Skipped,
}

#[cfg(test)]
mod tests {
    use super::*;
    use wgpu::{
        DisplayCoarseRange, DisplayGamut, DisplayLuminance, SurfaceColorSpaces,
        SurfaceFormatCapabilities,
    };

    fn capabilities(
        entries: &[(wgpu::TextureFormat, SurfaceColorSpaces)],
    ) -> wgpu::SurfaceCapabilities {
        wgpu::SurfaceCapabilities {
            formats: entries
                .iter()
                .filter(|(_, color_spaces)| color_spaces.contains(SurfaceColorSpaces::SRGB))
                .map(|(format, _)| *format)
                .collect(),
            format_capabilities: entries
                .iter()
                .map(|(format, color_spaces)| SurfaceFormatCapabilities {
                    format: *format,
                    color_spaces: *color_spaces,
                })
                .collect(),
            present_modes: vec![wgpu::PresentMode::Fifo],
            alpha_modes: vec![wgpu::CompositeAlphaMode::Auto],
            usages: wgpu::TextureUsages::RENDER_ATTACHMENT,
        }
    }

    #[test]
    fn color_space_maps_to_wgpu_surface_spaces() {
        for space in ColorSpace::ALL {
            assert!(to_wgpu_color_space(space).is_hdr() == space.is_hdr());
            assert_ne!(to_wgpu_color_space(space), wgpu::SurfaceColorSpace::Auto);
        }
    }

    #[test]
    fn negotiates_hdr_wide_gamut_and_sdr_surfaces() {
        use wgpu::TextureFormat;
        let caps = capabilities(&[
            (TextureFormat::Bgra8UnormSrgb, SurfaceColorSpaces::SRGB),
            (
                TextureFormat::Bgra8Unorm,
                SurfaceColorSpaces::SRGB | SurfaceColorSpaces::DISPLAY_P3,
            ),
            (
                TextureFormat::Rgba16Float,
                SurfaceColorSpaces::EXTENDED_SRGB_LINEAR | SurfaceColorSpaces::EXTENDED_SRGB,
            ),
            (TextureFormat::Rgb10a2Unorm, SurfaceColorSpaces::BT2100_PQ),
        ]);
        let sdr = wgpu::DisplayHdrInfo {
            coarse: Some(DisplayCoarseRange {
                high_dynamic_range: Some(false),
                gamut: Some(DisplayGamut::DisplayP3),
            }),
            ..Default::default()
        };
        assert_eq!(
            select_output(&caps, &sdr, ColorSpacePreference::Auto),
            Some(SurfaceOutput {
                format: TextureFormat::Bgra8Unorm,
                color_space: ColorSpace::DisplayP3,
            })
        );
        assert_eq!(
            select_output(&caps, &sdr, ColorSpacePreference::Srgb),
            Some(SurfaceOutput {
                format: TextureFormat::Bgra8UnormSrgb,
                color_space: ColorSpace::Srgb,
            })
        );
        let hdr = wgpu::DisplayHdrInfo {
            luminance: Some(DisplayLuminance {
                max_nits: Some(1000.0),
                max_full_frame_nits: Some(600.0),
                min_nits: Some(0.05),
                sdr_white_nits: Some(160.0),
            }),
            coarse: Some(DisplayCoarseRange {
                high_dynamic_range: Some(true),
                gamut: Some(DisplayGamut::Rec2020),
            }),
            ..Default::default()
        };
        let choice = select_output(&caps, &hdr, ColorSpacePreference::Auto).unwrap();
        assert_eq!(choice.color_space, ColorSpace::Bt2100Pq);
        assert_eq!(choice.format, TextureFormat::Rgb10a2Unorm);
        let encoding = output_encoding(choice.color_space, &hdr);
        assert_eq!(encoding.reference_white_nits, 160.0);
        assert_eq!(encoding.peak_nits, 1000.0);
        let no_pq = capabilities(&[(
            TextureFormat::Rgba16Float,
            SurfaceColorSpaces::EXTENDED_SRGB_LINEAR,
        )]);
        assert_eq!(
            select_output(&no_pq, &hdr, ColorSpacePreference::Hdr),
            Some(SurfaceOutput {
                format: TextureFormat::Rgba16Float,
                color_space: ColorSpace::ExtendedSrgbLinear,
            })
        );
        let sdr_only = capabilities(&[(TextureFormat::Rgba8UnormSrgb, SurfaceColorSpaces::SRGB)]);
        assert_eq!(
            select_output(&sdr_only, &hdr, ColorSpacePreference::Hdr),
            Some(SurfaceOutput {
                format: TextureFormat::Rgba8UnormSrgb,
                color_space: ColorSpace::Srgb,
            })
        );
        let empty = capabilities(&[]);
        assert_eq!(
            select_output(&empty, &hdr, ColorSpacePreference::Auto),
            None
        );
    }
}
