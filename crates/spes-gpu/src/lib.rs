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
    ) -> Surface {
        let surface = self
            .instance
            .create_surface(target)
            .expect("the window provides a present surface");
        let capabilities = surface.get_capabilities(&self.adapter);
        let format = capabilities
            .formats
            .iter()
            .copied()
            .find(wgpu::TextureFormat::is_srgb)
            .or_else(|| capabilities.formats.first().copied())
            .expect("the surface supports at least one texture format");
        let config = wgpu::SurfaceConfiguration {
            usage: wgpu::TextureUsages::RENDER_ATTACHMENT,
            format,
            color_space: wgpu::SurfaceColorSpace::Auto,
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
            format,
        }
    }
}

pub struct Surface {
    surface: wgpu::Surface<'static>,
    config: wgpu::SurfaceConfiguration,
    format: wgpu::TextureFormat,
}

impl Surface {
    pub fn format(&self) -> wgpu::TextureFormat {
        self.format
    }

    pub fn size(&self) -> (u32, u32) {
        (self.config.width, self.config.height)
    }

    pub fn resize(&mut self, device: &wgpu::Device, width: u32, height: u32) {
        assert!(width > 0 && height > 0, "a surface has a non-zero size");
        self.config.width = width;
        self.config.height = height;
        self.surface.configure(device, &self.config);
    }

    pub fn reconfigure(&mut self, device: &wgpu::Device) {
        self.surface.configure(device, &self.config);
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
