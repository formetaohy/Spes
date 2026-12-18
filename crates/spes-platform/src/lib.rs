mod accessibility;
mod clipboard;
mod input;
mod motion;
pub mod schedule;
pub mod state;

pub use clipboard::{Clipboard, RuntimeContext};
pub use schedule::FramePacer;
use schedule::earliest_deadline;
pub use state::{MonitorRect, WindowState, clamp_position};

use spes_document::NodeId;
use spes_geometry::{Point, Size};
use spes_gpu::{AcquiredSurface, ColorSpacePreference, GpuDevice, SurfaceOptions};
use spes_render::{RenderFrame, RenderTarget, Renderer};
use spes_ui::{GestureInput, KeyInput, PointerEvent, PointerPhase, Ui, UiEvent};
use std::collections::HashMap;
use std::path::PathBuf;
use std::sync::Arc;
use std::time::Instant;
use winit::application::ApplicationHandler;
use winit::dpi::{LogicalSize, PhysicalPosition, PhysicalSize};
use winit::event::{ElementState, MouseButton, TouchPhase, WindowEvent};
use winit::event_loop::{ActiveEventLoop, ControlFlow, EventLoop, EventLoopProxy};
use winit::keyboard::{Key as WinitKey, ModifiersState};
use winit::window::{Window, WindowId};

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub struct ViewId(u32);

impl ViewId {
    pub fn raw(self) -> u32 {
        self.0
    }
}

pub enum RuntimeEvent {
    AccessKit(accesskit_winit::Event),
    OpenWindow(WindowOptions),
    CloseWindow(ViewId),
    Wake,
}

impl From<accesskit_winit::Event> for RuntimeEvent {
    fn from(event: accesskit_winit::Event) -> Self {
        Self::AccessKit(event)
    }
}

pub struct WindowOptions {
    pub title: String,
    pub width: u32,
    pub height: u32,
    pub debug_stats: bool,
    pub color_space: ColorSpacePreference,
    pub state_file: Option<PathBuf>,
    pub reduce_motion: Option<bool>,
}

impl Default for WindowOptions {
    fn default() -> Self {
        Self {
            title: "Spes".to_string(),
            width: 800,
            height: 600,
            debug_stats: false,
            color_space: ColorSpacePreference::Auto,
            state_file: None,
            reduce_motion: None,
        }
    }
}

pub trait Application: 'static {
    fn open(&mut self, view: ViewId, options: &WindowOptions);

    fn ui(&mut self, view: ViewId) -> &mut Ui;

    fn event(&mut self, view: ViewId, event: UiEvent, context: &mut RuntimeContext) {
        let _ = (view, event, context);
    }

    fn frame(&mut self, view: ViewId, stats: &spes_render::FrameStats) {
        let _ = (view, stats);
    }

    fn close(&mut self, view: ViewId) {
        let _ = view;
    }
}

enum FrameOutcome {
    Rendered,
    Outdated,
    Lost,
    Skipped,
}

struct ViewEntry {
    window: Arc<Window>,
    accessibility: accesskit_winit::Adapter,
    accessibility_key: Option<(u64, Option<NodeId>, u32)>,
    accessibility_snapshot: Option<accessibility::Snapshot>,
    surface: Option<spes_gpu::Surface>,
    color_space: ColorSpacePreference,
    state_file: Option<PathBuf>,
    modifiers: ModifiersState,
    cursor: PhysicalPosition<f64>,
    primary_touch: Option<u64>,
    last_frame: Instant,
    smoothed_frame_nanos: f64,
    ime_allowed: bool,
    debug_stats: bool,
    pacer: FramePacer,
    occluded: bool,
}

struct Runtime<A: Application> {
    application: A,
    context: RuntimeContext,
    proxy: EventLoopProxy<RuntimeEvent>,
    initial: Vec<WindowOptions>,
    views: HashMap<ViewId, ViewEntry>,
    windows: HashMap<WindowId, ViewId>,
    next_view: u32,
    gpu: Option<GpuDevice>,
    renderer: Option<Renderer>,
}

pub fn run(application: impl Application, windows: Vec<WindowOptions>) {
    assert!(
        !windows.is_empty(),
        "the runtime starts with at least one window"
    );
    let event_loop = EventLoop::<RuntimeEvent>::with_user_event()
        .build()
        .expect("the event loop initializes");
    event_loop.set_control_flow(ControlFlow::Wait);
    let proxy = event_loop.create_proxy();
    let mut context = RuntimeContext::new();
    context.attach(proxy.clone());
    let mut runtime = Runtime {
        application,
        context,
        proxy,
        initial: windows,
        views: HashMap::new(),
        windows: HashMap::new(),
        next_view: 0,
        gpu: None,
        renderer: None,
    };
    event_loop
        .run_app(&mut runtime)
        .expect("the event loop runs");
}

fn monitor_refresh(window: &Window) -> Option<u32> {
    window
        .current_monitor()
        .and_then(|monitor| monitor.refresh_rate_millihertz())
}

fn monitor_rects(event_loop: &ActiveEventLoop) -> Vec<MonitorRect> {
    event_loop
        .available_monitors()
        .map(|monitor| MonitorRect {
            position: monitor.position(),
            size: monitor.size(),
        })
        .collect()
}

fn persist_state(entry: &ViewEntry) {
    let Some(path) = &entry.state_file else {
        return;
    };
    let physical = entry.window.inner_size();
    if physical.width == 0 || physical.height == 0 {
        return;
    }
    let scale = entry.window.scale_factor();
    let state = WindowState {
        logical_size: LogicalSize::new(
            f64::from(physical.width) / scale,
            f64::from(physical.height) / scale,
        ),
        position: entry.window.outer_position().ok(),
        maximized: entry.window.is_maximized(),
    };
    state.save(path);
}

impl<A: Application> Runtime<A> {
    fn cursor_point(&mut self, id: ViewId) -> Point {
        let scale = self.application.ui(id).scale();
        self.views.get(&id).map_or(Point::ZERO, |entry| {
            Point::new(entry.cursor.x as f32 / scale, entry.cursor.y as f32 / scale)
        })
    }

    fn sync_monitor(&mut self, id: ViewId) {
        let Some(entry) = self.views.get_mut(&id) else {
            return;
        };
        entry.pacer.refresh(monitor_refresh(&entry.window));
    }

    fn sync_surface_display(&mut self, id: ViewId) {
        let Runtime { gpu, views, .. } = self;
        let Some(gpu) = gpu.as_ref() else {
            return;
        };
        let Some(entry) = views.get_mut(&id) else {
            return;
        };
        if let Some(surface) = entry.surface.as_mut()
            && surface.renegotiate(gpu)
        {
            entry.window.request_redraw();
        }
    }

    fn spawn_window(&mut self, event_loop: &ActiveEventLoop, options: WindowOptions) {
        assert!(
            options.width > 0 && options.height > 0,
            "the window has a non-zero logical size"
        );
        let saved = options
            .state_file
            .as_ref()
            .and_then(|path| WindowState::load(path));
        let logical = saved.as_ref().map_or_else(
            || LogicalSize::new(f64::from(options.width), f64::from(options.height)),
            |state| state.logical_size,
        );
        let attributes = Window::default_attributes()
            .with_title(options.title.clone())
            .with_inner_size(logical)
            .with_visible(false);
        let window = Arc::new(
            event_loop
                .create_window(attributes)
                .expect("the operating system creates a window"),
        );
        if let Some(position) = saved.as_ref().and_then(|state| state.position) {
            let scale = window.scale_factor();
            let physical = window.inner_size();
            let size = if physical.width > 0 && physical.height > 0 {
                physical
            } else {
                PhysicalSize::new(
                    (logical.width * scale).round().max(1.0) as u32,
                    (logical.height * scale).round().max(1.0) as u32,
                )
            };
            let monitors = monitor_rects(event_loop);
            window.set_outer_position(clamp_position(position, size, &monitors));
        }
        let accessibility = accesskit_winit::Adapter::with_event_loop_proxy(
            event_loop,
            &window,
            self.proxy.clone(),
        );
        let id = ViewId(self.next_view);
        self.next_view += 1;
        self.application.open(id, &options);
        let reduce_motion = options
            .reduce_motion
            .unwrap_or_else(motion::system_reduce_motion);
        self.application.ui(id).set_reduce_motion(reduce_motion);
        let proxy = self.proxy.clone();
        self.application
            .ui(id)
            .resources()
            .lock()
            .expect("ui resources are not borrowed recursively")
            .set_image_notifier(move || {
                let _ = proxy.send_event(RuntimeEvent::Wake);
            });
        let scale = window.scale_factor() as f32;
        let physical = window.inner_size();
        let width = physical.width.max(1);
        let height = physical.height.max(1);
        {
            let ui = self.application.ui(id);
            ui.set_scale(scale);
            ui.set_viewport(Size::new(width as f32 / scale, height as f32 / scale));
        }
        let gpu = self.gpu.as_ref().expect("the gpu is initialized");
        let surface = gpu.create_surface(
            Arc::clone(&window),
            width,
            height,
            SurfaceOptions {
                color_space: options.color_space,
            },
        );
        let window_id = window.id();
        let mut pacer = FramePacer::default();
        pacer.refresh(monitor_refresh(&window));
        let entry = ViewEntry {
            window: Arc::clone(&window),
            accessibility,
            accessibility_key: None,
            accessibility_snapshot: None,
            surface: Some(surface),
            color_space: options.color_space,
            state_file: options.state_file.clone(),
            modifiers: ModifiersState::empty(),
            cursor: PhysicalPosition::new(0.0, 0.0),
            primary_touch: None,
            last_frame: Instant::now(),
            smoothed_frame_nanos: 0.0,
            ime_allowed: false,
            debug_stats: options.debug_stats,
            pacer,
            occluded: false,
        };
        self.windows.insert(window_id, id);
        self.views.insert(id, entry);
        window.set_visible(true);
        if saved.as_ref().is_some_and(|state| state.maximized) {
            window.set_maximized(true);
        }
        self.sync_ime(id);
        self.sync_accessibility(id);
        window.request_redraw();
    }

    fn close_view(&mut self, event_loop: &ActiveEventLoop, id: ViewId) {
        let Some(entry) = self.views.remove(&id) else {
            return;
        };
        persist_state(&entry);
        self.windows.remove(&entry.window.id());
        drop(entry);
        self.application.close(id);
        if self.views.is_empty() {
            event_loop.exit();
        }
    }

    fn ensure_surface(&mut self, id: ViewId) {
        let Runtime { gpu, views, .. } = self;
        let gpu = gpu.as_ref().expect("the gpu is initialized");
        let Some(entry) = views.get_mut(&id) else {
            return;
        };
        let physical = entry.window.inner_size();
        let width = physical.width.max(1);
        let height = physical.height.max(1);
        entry.surface = Some(gpu.create_surface(
            Arc::clone(&entry.window),
            width,
            height,
            SurfaceOptions {
                color_space: entry.color_space,
            },
        ));
        entry.ime_allowed = false;
    }

    fn recreate_gpu(&mut self) {
        for entry in self.views.values_mut() {
            entry.surface = None;
            entry.ime_allowed = false;
        }
        self.renderer = None;
        let gpu = GpuDevice::open();
        let renderer = Renderer::new(&gpu);
        self.gpu = Some(gpu);
        self.renderer = Some(renderer);
        let ids: Vec<ViewId> = self.views.keys().copied().collect();
        for id in ids {
            self.ensure_surface(id);
        }
    }

    fn recreate_surface(&mut self, id: ViewId) {
        if self.gpu.as_ref().is_none_or(GpuDevice::is_lost) {
            self.recreate_gpu();
        } else {
            self.ensure_surface(id);
        }
    }

    fn sync_viewport(&mut self, id: ViewId, scale: f32) {
        let Some(entry) = self.views.get_mut(&id) else {
            return;
        };
        let physical = entry.window.inner_size();
        if physical.width == 0 || physical.height == 0 {
            return;
        }
        if let (Some(surface), Some(gpu)) = (entry.surface.as_mut(), self.gpu.as_ref()) {
            let (current_width, current_height) = surface.size();
            if current_width != physical.width || current_height != physical.height {
                surface.resize(gpu, physical.width, physical.height);
            }
        }
        let ui = self.application.ui(id);
        ui.set_scale(scale);
        ui.set_viewport(Size::new(
            physical.width as f32 / scale,
            physical.height as f32 / scale,
        ));
    }

    fn sync_accessibility(&mut self, id: ViewId) {
        let key = {
            let ui = self.application.ui(id);
            (ui.generation(), ui.focused(), ui.scale().to_bits())
        };
        let changed = self
            .views
            .get(&id)
            .is_some_and(|entry| entry.accessibility_key != Some(key));
        if !changed {
            return;
        }
        let semantics = self.application.ui(id).semantics();
        let scale = self.application.ui(id).scale();
        let Some(entry) = self.views.get_mut(&id) else {
            return;
        };
        let previous = entry.accessibility_snapshot.take();
        let mut next = None;
        entry.accessibility.update_if_active(|| {
            let (update, snapshot) =
                accessibility::update_tree(previous.as_ref(), &semantics, scale, false);
            next = Some(snapshot);
            update
        });
        if let Some(snapshot) = next {
            entry.accessibility_key = Some(key);
            entry.accessibility_snapshot = Some(snapshot);
        } else {
            entry.accessibility_snapshot = previous;
        }
    }

    fn sync_motion_preference(&mut self, id: ViewId, reduce: bool) {
        self.application.ui(id).set_reduce_motion(reduce);
    }

    fn sync_ime(&mut self, id: ViewId) {
        let (wants, area) = {
            let ui = self.application.ui(id);
            let wants = ui.wants_ime();
            let area = if wants {
                ui.focused()
                    .and_then(|node| ui.bounds(node).map(|rect| (*rect, ui.scale())))
            } else {
                None
            };
            (wants, area)
        };
        let Some(entry) = self.views.get_mut(&id) else {
            return;
        };
        if wants != entry.ime_allowed {
            entry.window.set_ime_allowed(wants);
            entry.ime_allowed = wants;
        }
        if let Some((rect, scale)) = area {
            entry.window.set_ime_cursor_area(
                PhysicalPosition::new(
                    f64::from(rect.origin.x * scale),
                    f64::from(rect.origin.y * scale),
                ),
                PhysicalSize::new(
                    f64::from(rect.size.width * scale),
                    f64::from(rect.size.height * scale),
                ),
            );
        }
    }

    fn emit(&mut self, id: ViewId, event: Option<UiEvent>) {
        self.emit_many(id, event.into_iter().collect());
    }

    fn emit_many(&mut self, id: ViewId, events: Vec<UiEvent>) {
        let signature = self.resource_signature(id);
        for event in events {
            self.application.event(id, event, &mut self.context);
        }
        self.application.ui(id).update();
        loop {
            let pending = self.application.ui(id).take_events();
            if pending.is_empty() {
                break;
            }
            for event in pending {
                self.application.event(id, event, &mut self.context);
            }
            self.application.ui(id).update();
        }
        self.sync_ime(id);
        if let Some(entry) = self.views.get(&id) {
            entry.window.request_redraw();
        }
        if self.resource_signature(id) != signature {
            self.request_all_redraw();
        }
        self.sync_accessibility(id);
    }

    fn resource_signature(&mut self, id: ViewId) -> (u64, u64, u64) {
        let handle = self.application.ui(id).resources();
        let resources = handle
            .lock()
            .expect("ui resources are not borrowed recursively");
        (
            resources.atlas().placement(),
            resources.image_atlas().placement(),
            resources.image_revision(),
        )
    }

    fn request_all_redraw(&self) {
        for entry in self.views.values() {
            entry.window.request_redraw();
        }
    }

    fn handle_keyboard(&mut self, id: ViewId, event: &winit::event::KeyEvent) {
        let modifiers = self
            .views
            .get(&id)
            .map_or_else(ModifiersState::empty, |entry| entry.modifiers);
        if event.state == ElementState::Pressed
            && modifiers.control_key()
            && !modifiers.alt_key()
            && self.application.ui(id).is_editing()
            && let WinitKey::Character(character) = &event.logical_key
        {
            match character.to_ascii_lowercase().as_str() {
                "c" => {
                    let copied = self.application.ui(id).copy_selection();
                    if let Some(text) = copied {
                        self.context.clipboard().write_text(&text);
                    }
                    self.emit(id, Some(UiEvent::Copy));
                    return;
                }
                "x" => {
                    let cut = self.application.ui(id).cut_selection();
                    if let Some(text) = cut {
                        self.context.clipboard().write_text(&text);
                    }
                    self.emit(id, Some(UiEvent::Cut));
                    return;
                }
                "v" => {
                    let text = self.context.clipboard().read_text();
                    if let Some(text) = &text {
                        self.application.ui(id).paste_text(text);
                    }
                    self.emit(id, text.map(UiEvent::Paste));
                    return;
                }
                _ => {}
            }
        }
        let input = KeyInput {
            key: input::key(&event.logical_key),
            state: input::key_state(event.state),
            modifiers: input::modifiers(modifiers),
            repeat: event.repeat,
        };
        let produced = self.application.ui(id).key(input);
        self.emit(id, produced);
    }

    fn render_frame(&mut self, id: ViewId, frame_nanos: u64) -> FrameOutcome {
        let Some(entry) = self.views.get(&id) else {
            return FrameOutcome::Skipped;
        };
        let physical = entry.window.inner_size();
        if physical.width == 0 || physical.height == 0 {
            return FrameOutcome::Skipped;
        }
        let Some(surface) = entry.surface.as_ref() else {
            return FrameOutcome::Skipped;
        };
        let format = surface.format();
        let encoding = surface.encoding();
        let acquired = {
            let entry = self.views.get_mut(&id).expect("the view exists");
            let surface = entry.surface.as_mut().expect("the surface exists");
            surface.acquire()
        };
        match acquired {
            AcquiredSurface::Frame(frame) => {
                let view = frame
                    .texture
                    .create_view(&wgpu::TextureViewDescriptor::default());
                let Runtime {
                    application,
                    views,
                    gpu,
                    renderer,
                    ..
                } = self;
                let gpu = gpu.as_ref().expect("the gpu is initialized");
                let renderer = renderer.as_mut().expect("the renderer is initialized");
                let entry = views.get_mut(&id).expect("the view exists");
                if entry.debug_stats {
                    let stats = renderer.stats().clone();
                    let gpu_stats = stats.gpu;
                    let gpu_timing = if gpu_stats.timestamp_valid {
                        format!(
                            "gpu {:.3} ms  compute {:.3}  layers {:.3}  present {:.3}",
                            gpu_stats.total_nanos as f64 / 1e6,
                            gpu_stats.compute_nanos as f64 / 1e6,
                            gpu_stats.layer_nanos as f64 / 1e6,
                            gpu_stats.present_nanos as f64 / 1e6,
                        )
                    } else {
                        "gpu timing unavailable".to_string()
                    };
                    let text = format!(
                        "frame {:.2} ms  smooth {:.2} ms  cpu encode {:.3} ms\n{}\ninstances {}  batches {}  layers {}  draw calls {}\ngpu visible {}  drawn {}",
                        frame_nanos as f64 / 1e6,
                        entry.smoothed_frame_nanos / 1e6,
                        stats.cpu_encode_nanos as f64 / 1e6,
                        gpu_timing,
                        stats.instances,
                        stats.batches,
                        stats.layers,
                        stats.draw_calls,
                        gpu_stats.visible_instances,
                        gpu_stats.drawn_instances,
                    );
                    application.ui(id).debug_overlay(Some(&text));
                }
                let ui = application.ui(id);
                let resource_handle = ui.resources();
                let resources = resource_handle
                    .lock()
                    .expect("ui resources are not borrowed recursively");
                renderer.render_with_images(
                    gpu,
                    RenderTarget::new(&view, format, encoding),
                    ui.viewport(),
                    ui.scale(),
                    RenderFrame {
                        scene: ui.scene(),
                        atlas: resources.atlas(),
                        images: Some(resources.image_atlas()),
                    },
                );
                let mut stats = renderer.stats().clone();
                stats.frame_nanos = frame_nanos;
                stats.smoothed_frame_nanos = entry.smoothed_frame_nanos;
                drop(resources);
                application.frame(id, &stats);
                gpu.queue().present(frame);
                FrameOutcome::Rendered
            }
            AcquiredSurface::Outdated => FrameOutcome::Outdated,
            AcquiredSurface::Lost => FrameOutcome::Lost,
            AcquiredSurface::Skipped => FrameOutcome::Skipped,
        }
    }

    fn render(&mut self, window_id: WindowId) {
        let Some(id) = self.windows.get(&window_id).copied() else {
            return;
        };
        if self.gpu.as_ref().is_some_and(GpuDevice::is_lost) {
            self.recreate_gpu();
        }
        let now = Instant::now();
        let (seconds, frame_nanos) = {
            let entry = self.views.get_mut(&id).expect("the view exists");
            if entry.occluded {
                entry.pacer.cancel();
                entry.last_frame = now;
                return;
            }
            let physical = entry.window.inner_size();
            if physical.width == 0 || physical.height == 0 {
                entry.pacer.cancel();
                entry.last_frame = now;
                return;
            }
            let seconds = now.duration_since(entry.last_frame).as_secs_f32();
            entry.last_frame = now;
            let frame_nanos = (f64::from(seconds) * 1e9).round() as u64;
            if entry.smoothed_frame_nanos == 0.0 {
                entry.smoothed_frame_nanos = frame_nanos as f64;
            } else {
                entry.smoothed_frame_nanos =
                    entry.smoothed_frame_nanos * 0.9 + frame_nanos as f64 * 0.1;
            }
            (seconds, frame_nanos)
        };
        let signature = self.resource_signature(id);
        let animating = {
            let ui = self.application.ui(id);
            ui.update();
            ui.advance(seconds)
        };
        if let Some(entry) = self.views.get_mut(&id) {
            entry.pacer.schedule(now, animating);
        }
        let render_signature = self.resource_signature(id);
        let shared_changed = render_signature != signature;
        match self.render_frame(id, frame_nanos) {
            FrameOutcome::Rendered => {}
            FrameOutcome::Outdated => {
                if let (Some(entry), Some(gpu)) = (self.views.get_mut(&id), self.gpu.as_ref())
                    && let Some(surface) = entry.surface.as_mut()
                {
                    surface.reconfigure(gpu);
                }
                if let Some(entry) = self.views.get(&id) {
                    entry.window.request_redraw();
                }
            }
            FrameOutcome::Lost => {
                self.recreate_surface(id);
                if let Some(entry) = self.views.get(&id) {
                    entry.window.request_redraw();
                }
            }
            FrameOutcome::Skipped => {}
        }
        if shared_changed || self.resource_signature(id) != render_signature {
            self.request_all_redraw();
        }
        if !animating {
            self.sync_accessibility(id);
        }
    }

    fn handle_accessibility_event(&mut self, event: accesskit_winit::Event) {
        let Some(&id) = self.windows.get(&event.window_id) else {
            return;
        };
        match event.window_event {
            accesskit_winit::WindowEvent::InitialTreeRequested => {
                let key = {
                    let ui = self.application.ui(id);
                    (ui.generation(), ui.focused(), ui.scale().to_bits())
                };
                let semantics = self.application.ui(id).semantics();
                let scale = self.application.ui(id).scale();
                let (update, snapshot) = accessibility::update_tree(None, &semantics, scale, true);
                let Some(entry) = self.views.get_mut(&id) else {
                    return;
                };
                let mut stored = None;
                entry.accessibility.update_if_active(|| {
                    stored = Some(snapshot);
                    update
                });
                if let Some(snapshot) = stored {
                    entry.accessibility_key = Some(key);
                    entry.accessibility_snapshot = Some(snapshot);
                }
            }
            accesskit_winit::WindowEvent::ActionRequested(request) => {
                let Some(action) = accessibility::action(request.action, request.data.as_ref())
                else {
                    return;
                };
                let node = accessibility::document_node_id(request.target_node);
                if !self.application.ui(id).document().contains(node) {
                    return;
                }
                let produced = self.application.ui(id).semantic_action(node, action);
                self.emit(id, produced);
            }
            accesskit_winit::WindowEvent::AccessibilityDeactivated => {
                if let Some(entry) = self.views.get_mut(&id) {
                    entry.accessibility_key = None;
                    entry.accessibility_snapshot = None;
                }
            }
        }
    }
}

impl<A: Application> ApplicationHandler<RuntimeEvent> for Runtime<A> {
    fn resumed(&mut self, event_loop: &ActiveEventLoop) {
        if self.gpu.as_ref().is_none_or(GpuDevice::is_lost) {
            if self.views.is_empty() {
                let gpu = GpuDevice::open();
                let renderer = Renderer::new(&gpu);
                self.gpu = Some(gpu);
                self.renderer = Some(renderer);
            } else {
                self.recreate_gpu();
            }
        } else if self.renderer.is_none() {
            let gpu = self.gpu.as_ref().expect("the gpu is initialized");
            self.renderer = Some(Renderer::new(gpu));
        }
        if self.views.is_empty() {
            let initial = std::mem::take(&mut self.initial);
            for options in initial {
                self.spawn_window(event_loop, options);
            }
            return;
        }
        let ids: Vec<ViewId> = self.views.keys().copied().collect();
        for id in ids {
            if self
                .views
                .get(&id)
                .is_some_and(|entry| entry.surface.is_none())
            {
                self.ensure_surface(id);
            }
            let scale = self
                .views
                .get(&id)
                .map_or(1.0, |entry| entry.window.scale_factor() as f32);
            self.sync_viewport(id, scale);
            if let Some(entry) = self.views.get(&id) {
                entry.window.request_redraw();
            }
        }
    }

    fn suspended(&mut self, _event_loop: &ActiveEventLoop) {
        for entry in self.views.values_mut() {
            entry.surface = None;
            entry.ime_allowed = false;
        }
        self.renderer = None;
    }

    fn user_event(&mut self, event_loop: &ActiveEventLoop, event: RuntimeEvent) {
        match event {
            RuntimeEvent::AccessKit(event) => self.handle_accessibility_event(event),
            RuntimeEvent::OpenWindow(options) => self.spawn_window(event_loop, options),
            RuntimeEvent::CloseWindow(id) => self.close_view(event_loop, id),
            RuntimeEvent::Wake => {
                let ids: Vec<ViewId> = self.views.keys().copied().collect();
                for id in ids {
                    self.application.ui(id).update();
                    self.sync_ime(id);
                    self.sync_accessibility(id);
                    if let Some(entry) = self.views.get(&id) {
                        entry.window.request_redraw();
                    }
                }
            }
        }
    }

    fn window_event(
        &mut self,
        event_loop: &ActiveEventLoop,
        window_id: WindowId,
        event: WindowEvent,
    ) {
        let Some(&id) = self.windows.get(&window_id) else {
            return;
        };
        let Some(entry) = self.views.get_mut(&id) else {
            return;
        };
        let window = Arc::clone(&entry.window);
        entry.accessibility.process_event(&window, &event);
        match event {
            WindowEvent::CloseRequested => self.close_view(event_loop, id),
            WindowEvent::Resized(size) => {
                if size.width > 0 && size.height > 0 {
                    let scale = window.scale_factor() as f32;
                    self.sync_viewport(id, scale);
                    self.sync_accessibility(id);
                    window.request_redraw();
                }
            }
            WindowEvent::ScaleFactorChanged { scale_factor, .. } => {
                self.sync_viewport(id, scale_factor as f32);
                self.sync_monitor(id);
                self.sync_surface_display(id);
                let point = self.cursor_point(id);
                let produced = self
                    .application
                    .ui(id)
                    .pointer_event(PointerEvent::mouse(PointerPhase::Moved, point));
                self.emit_many(id, produced);
                window.request_redraw();
            }
            WindowEvent::Moved(_) => {
                self.sync_monitor(id);
                self.sync_surface_display(id);
                window.request_redraw();
            }
            WindowEvent::Occluded(occluded) => {
                if let Some(entry) = self.views.get_mut(&id) {
                    entry.occluded = occluded;
                    if occluded {
                        entry.pacer.cancel();
                    } else {
                        entry.last_frame = Instant::now();
                    }
                }
                if !occluded {
                    self.sync_monitor(id);
                    self.sync_surface_display(id);
                    self.sync_ime(id);
                    window.request_redraw();
                }
            }
            WindowEvent::RedrawRequested => self.render(window_id),
            WindowEvent::CursorMoved { position, .. } => {
                if let Some(entry) = self.views.get_mut(&id) {
                    entry.cursor = position;
                }
                let point = self.cursor_point(id);
                let produced = self
                    .application
                    .ui(id)
                    .pointer_event(PointerEvent::mouse(PointerPhase::Moved, point));
                self.emit_many(id, produced);
            }
            WindowEvent::CursorLeft { .. } => {
                self.application.ui(id).pointer_leave();
                self.emit(id, None);
            }
            WindowEvent::MouseWheel { delta, phase, .. } => {
                let scale = self.application.ui(id).scale();
                let cursor = self.cursor_point(id);
                let input = input::scroll(delta, phase, scale);
                self.application.ui(id).scroll(cursor, input);
                self.emit(id, None);
            }
            WindowEvent::MouseInput {
                state,
                button: MouseButton::Left,
                ..
            } => {
                let cursor = self.cursor_point(id);
                let phase = match state {
                    ElementState::Pressed => PointerPhase::Started,
                    ElementState::Released => PointerPhase::Ended,
                };
                let produced = self
                    .application
                    .ui(id)
                    .pointer_event(PointerEvent::mouse(phase, cursor));
                self.emit_many(id, produced);
            }
            WindowEvent::Touch(touch) => {
                let scale = self.application.ui(id).scale();
                let point = Point::new(
                    touch.location.x as f32 / scale,
                    touch.location.y as f32 / scale,
                );
                let primary = {
                    let entry = self.views.get_mut(&id).expect("the view exists");
                    match touch.phase {
                        TouchPhase::Started => {
                            if entry.primary_touch.is_none() {
                                entry.primary_touch = Some(touch.id);
                            }
                            entry.primary_touch == Some(touch.id)
                        }
                        TouchPhase::Ended | TouchPhase::Cancelled => {
                            let primary = entry.primary_touch == Some(touch.id);
                            if primary {
                                entry.primary_touch = None;
                            }
                            primary
                        }
                        TouchPhase::Moved => entry.primary_touch == Some(touch.id),
                    }
                };
                let pressure = touch.force.map(|force| force.normalized() as f32);
                let event = PointerEvent::touch(
                    touch.id,
                    input::pointer_phase(touch.phase),
                    point,
                    pressure,
                    primary,
                );
                let produced = self.application.ui(id).pointer_event(event);
                self.emit_many(id, produced);
            }
            WindowEvent::PinchGesture { delta, phase, .. } => {
                let cursor = self.cursor_point(id);
                let produced = self.application.ui(id).gesture(GestureInput {
                    kind: spes_ui::GestureKind::Pinch {
                        scale: if delta.is_finite() {
                            (1.0 + delta) as f32
                        } else {
                            1.0
                        },
                    },
                    phase: input::gesture_phase(phase),
                    position: Some(cursor),
                });
                self.emit(id, produced);
            }
            WindowEvent::RotationGesture { delta, phase, .. } => {
                let cursor = self.cursor_point(id);
                let produced = self.application.ui(id).gesture(GestureInput {
                    kind: spes_ui::GestureKind::Rotate {
                        radians: if delta.is_finite() {
                            delta.to_radians()
                        } else {
                            0.0
                        },
                    },
                    phase: input::gesture_phase(phase),
                    position: Some(cursor),
                });
                self.emit(id, produced);
            }
            WindowEvent::PanGesture { delta, phase, .. } => {
                let scale = self.application.ui(id).scale();
                let cursor = self.cursor_point(id);
                let produced = self.application.ui(id).gesture(GestureInput {
                    kind: spes_ui::GestureKind::Pan {
                        delta: Point::new(delta.x / scale, delta.y / scale),
                    },
                    phase: input::gesture_phase(phase),
                    position: Some(cursor),
                });
                self.emit(id, produced);
            }
            WindowEvent::DoubleTapGesture { .. } => {
                let cursor = self.cursor_point(id);
                let produced = self.application.ui(id).gesture(GestureInput {
                    kind: spes_ui::GestureKind::DoubleTap,
                    phase: spes_ui::GesturePhase::Ended,
                    position: Some(cursor),
                });
                self.emit(id, produced);
            }
            WindowEvent::KeyboardInput {
                event,
                is_synthetic: false,
                ..
            } => self.handle_keyboard(id, &event),
            WindowEvent::ModifiersChanged(modifiers) => {
                if let Some(entry) = self.views.get_mut(&id) {
                    entry.modifiers = modifiers.state();
                }
            }
            WindowEvent::Ime(ime) => {
                let produced = self.application.ui(id).ime(input::ime(ime));
                self.emit(id, Some(produced));
            }
            WindowEvent::DroppedFile(path) => self.emit(id, Some(UiEvent::DropFile(path))),
            WindowEvent::HoveredFile(path) => {
                self.emit(id, Some(UiEvent::DragHover(Some(path))));
            }
            WindowEvent::HoveredFileCancelled => self.emit(id, Some(UiEvent::DragHover(None))),
            WindowEvent::Focused(false) => {
                if let Some(entry) = self.views.get_mut(&id) {
                    entry.modifiers = ModifiersState::empty();
                    entry.primary_touch = None;
                }
                self.application.ui(id).window_blur();
                self.emit(id, None);
            }
            WindowEvent::Focused(true) => {
                if let Some(entry) = self.views.get_mut(&id) {
                    entry.ime_allowed = false;
                }
                let reduce_motion = motion::system_reduce_motion();
                self.sync_motion_preference(id, reduce_motion);
                self.sync_monitor(id);
                self.sync_surface_display(id);
                self.sync_ime(id);
            }
            _ => {}
        }
    }

    fn about_to_wait(&mut self, event_loop: &ActiveEventLoop) {
        let now = Instant::now();
        let ids: Vec<ViewId> = self.views.keys().copied().collect();
        let mut deadlines = Vec::new();
        for id in ids {
            let animating = self.application.ui(id).is_animating();
            let Some(entry) = self.views.get_mut(&id) else {
                continue;
            };
            if entry.occluded || !animating {
                entry.pacer.cancel();
                continue;
            }
            let Some(deadline) = entry.pacer.deadline() else {
                entry.window.request_redraw();
                continue;
            };
            if entry.pacer.is_due(now) {
                entry.window.request_redraw();
            } else {
                deadlines.push(Some(deadline));
            }
        }
        if let Some(deadline) = earliest_deadline(deadlines) {
            event_loop.set_control_flow(ControlFlow::WaitUntil(deadline));
        } else {
            event_loop.set_control_flow(ControlFlow::Wait);
        }
    }

    fn exiting(&mut self, _event_loop: &ActiveEventLoop) {
        for entry in self.views.values() {
            persist_state(entry);
        }
    }
}
