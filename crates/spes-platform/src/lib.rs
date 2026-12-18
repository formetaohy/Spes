mod accessibility;
mod clipboard;
mod input;

pub use clipboard::{Clipboard, RuntimeContext};

use spes_document::NodeId;
use spes_geometry::{Point, Size};
use spes_gpu::{AcquiredSurface, GpuDevice};
use spes_render::Renderer;
use spes_ui::{KeyInput, Ui, UiEvent};
use std::sync::Arc;
use std::time::Instant;
use winit::application::ApplicationHandler;
use winit::dpi::{LogicalSize, PhysicalPosition, PhysicalSize};
use winit::event::{ElementState, MouseButton, MouseScrollDelta, WindowEvent};
use winit::event_loop::{ActiveEventLoop, ControlFlow, EventLoop, EventLoopProxy};
use winit::keyboard::{Key as WinitKey, ModifiersState};
use winit::window::{Window, WindowId};

enum RuntimeEvent {
    AccessKit(accesskit_winit::Event),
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
}

impl Default for WindowOptions {
    fn default() -> Self {
        Self {
            title: "Spes".to_string(),
            width: 800,
            height: 600,
            debug_stats: false,
        }
    }
}

pub trait Application: 'static {
    fn ui(&mut self) -> &mut Ui;

    fn event(&mut self, event: UiEvent, context: &mut RuntimeContext) {
        let _ = (event, context);
    }

    fn frame(&mut self, stats: &spes_render::FrameStats) {
        let _ = stats;
    }
}

enum FrameOutcome {
    Rendered,
    Outdated,
    Lost,
    Skipped,
}

struct Runtime<A: Application> {
    application: A,
    options: WindowOptions,
    context: RuntimeContext,
    proxy: EventLoopProxy<RuntimeEvent>,
    window: Option<Arc<Window>>,
    accessibility: Option<accesskit_winit::Adapter>,
    accessibility_state: Option<(u64, Option<NodeId>)>,
    gpu: Option<GpuDevice>,
    surface: Option<spes_gpu::Surface>,
    renderer: Option<Renderer>,
    modifiers: ModifiersState,
    cursor: Point,
    last_frame: Instant,
    smoothed_frame_nanos: f64,
    ime_allowed: bool,
}

pub fn run(application: impl Application, options: WindowOptions) {
    assert!(
        options.width > 0 && options.height > 0,
        "the window has a non-zero logical size"
    );
    let event_loop = EventLoop::<RuntimeEvent>::with_user_event()
        .build()
        .expect("the event loop initializes");
    event_loop.set_control_flow(ControlFlow::Wait);
    let proxy = event_loop.create_proxy();
    let mut runtime = Runtime {
        application,
        options,
        context: RuntimeContext::new(),
        proxy,
        window: None,
        accessibility: None,
        accessibility_state: None,
        gpu: None,
        surface: None,
        renderer: None,
        modifiers: ModifiersState::empty(),
        cursor: Point::ZERO,
        last_frame: Instant::now(),
        smoothed_frame_nanos: 0.0,
        ime_allowed: false,
    };
    event_loop
        .run_app(&mut runtime)
        .expect("the event loop runs");
}

impl<A: Application> Runtime<A> {
    fn ensure_surface(&mut self) {
        let window = Arc::clone(self.window.as_ref().expect("the window exists"));
        let physical = window.inner_size();
        let width = physical.width.max(1);
        let height = physical.height.max(1);
        let gpu = self.gpu.as_ref().expect("the gpu is initialized");
        let surface = gpu.create_surface(window, width, height);
        let renderer = Renderer::new(gpu, surface.format());
        self.surface = Some(surface);
        self.renderer = Some(renderer);
    }

    fn recreate_gpu(&mut self) {
        self.surface = None;
        self.renderer = None;
        self.gpu = Some(GpuDevice::open());
        self.ensure_surface();
    }

    fn recreate_surface(&mut self) {
        self.surface = None;
        self.renderer = None;
        if self.gpu.as_ref().is_none_or(GpuDevice::is_lost) {
            self.recreate_gpu();
        } else {
            self.ensure_surface();
        }
    }

    fn sync_viewport(&mut self, window: &Window, scale: f32) {
        let physical = window.inner_size();
        if physical.width == 0 || physical.height == 0 {
            return;
        }
        if let (Some(surface), Some(gpu)) = (self.surface.as_mut(), self.gpu.as_ref()) {
            let (current_width, current_height) = surface.size();
            if current_width != physical.width || current_height != physical.height {
                surface.resize(gpu.device(), physical.width, physical.height);
            }
        }
        let ui = self.application.ui();
        ui.set_scale(scale);
        ui.set_viewport(Size::new(
            physical.width as f32 / scale,
            physical.height as f32 / scale,
        ));
    }

    fn push_accessibility(&mut self) {
        let Some(mut adapter) = self.accessibility.take() else {
            return;
        };
        let ui = self.application.ui();
        adapter.update_if_active(|| {
            let semantics = ui.semantics();
            accessibility::tree_update(&semantics)
        });
        self.accessibility = Some(adapter);
    }

    fn sync_accessibility(&mut self) {
        let ui = self.application.ui();
        let key = (ui.generation(), ui.focused());
        if self.accessibility_state == Some(key) {
            return;
        }
        self.accessibility_state = Some(key);
        self.push_accessibility();
    }

    fn sync_ime(&mut self) {
        let (wants, area) = {
            let ui = self.application.ui();
            let wants = ui.wants_ime();
            let area = if wants {
                ui.focused()
                    .and_then(|id| ui.bounds(id).map(|rect| (*rect, ui.scale())))
            } else {
                None
            };
            (wants, area)
        };
        let Some(window) = self.window.as_ref() else {
            return;
        };
        if wants != self.ime_allowed {
            window.set_ime_allowed(wants);
            self.ime_allowed = wants;
        }
        if let Some((rect, scale)) = area {
            window.set_ime_cursor_area(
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

    fn emit(&mut self, event: Option<UiEvent>) {
        if let Some(event) = event {
            self.application.event(event, &mut self.context);
        }
        self.application.ui().update();
        loop {
            let pending = self.application.ui().take_events();
            if pending.is_empty() {
                break;
            }
            for event in pending {
                self.application.event(event, &mut self.context);
            }
            self.application.ui().update();
        }
        self.sync_ime();
        if let Some(window) = &self.window {
            window.request_redraw();
        }
        self.sync_accessibility();
    }

    fn handle_keyboard(&mut self, event: &winit::event::KeyEvent) {
        if event.state == ElementState::Pressed
            && self.modifiers.control_key()
            && !self.modifiers.alt_key()
            && self.application.ui().is_editing()
            && let WinitKey::Character(character) = &event.logical_key
        {
            match character.to_ascii_lowercase().as_str() {
                "c" => {
                    let copied = self.application.ui().copy_selection();
                    if let Some(text) = copied {
                        self.context.clipboard().write_text(&text);
                    }
                    self.emit(Some(UiEvent::Copy));
                    return;
                }
                "x" => {
                    let cut = self.application.ui().cut_selection();
                    if let Some(text) = cut {
                        self.context.clipboard().write_text(&text);
                    }
                    self.emit(Some(UiEvent::Cut));
                    return;
                }
                "v" => {
                    let text = self.context.clipboard().read_text();
                    if let Some(text) = &text {
                        self.application.ui().paste_text(text);
                    }
                    self.emit(text.map(UiEvent::Paste));
                    return;
                }
                _ => {}
            }
        }
        let input = KeyInput {
            key: input::key(&event.logical_key),
            state: input::key_state(event.state),
            modifiers: input::modifiers(self.modifiers),
            repeat: event.repeat,
        };
        let produced = self.application.ui().key(input);
        self.emit(produced);
    }

    fn render_frame(&mut self, window: &Window, frame_nanos: u64) -> FrameOutcome {
        let physical = window.inner_size();
        if physical.width == 0 || physical.height == 0 {
            return FrameOutcome::Skipped;
        }
        let Self {
            application,
            options,
            gpu,
            surface,
            renderer,
            smoothed_frame_nanos,
            ..
        } = self;
        let gpu = gpu.as_ref().expect("the gpu is initialized");
        let surface = surface.as_mut().expect("the surface is initialized");
        let renderer = renderer.as_mut().expect("the renderer is initialized");
        match surface.acquire() {
            AcquiredSurface::Frame(frame) => {
                let view = frame
                    .texture
                    .create_view(&wgpu::TextureViewDescriptor::default());
                let ui = application.ui();
                if options.debug_stats {
                    let stats = renderer.stats();
                    let gpu = stats.gpu;
                    let gpu_timing = if gpu.timestamp_valid {
                        format!(
                            "gpu {:.3} ms  compute {:.3}  layers {:.3}  present {:.3}",
                            gpu.total_nanos as f64 / 1e6,
                            gpu.compute_nanos as f64 / 1e6,
                            gpu.layer_nanos as f64 / 1e6,
                            gpu.present_nanos as f64 / 1e6,
                        )
                    } else {
                        "gpu timing unavailable".to_string()
                    };
                    let text = format!(
                        "frame {:.2} ms  smooth {:.2} ms  cpu encode {:.3} ms\n{}\ninstances {}  batches {}  layers {}  draw calls {}\ngpu visible {}  drawn {}",
                        frame_nanos as f64 / 1e6,
                        *smoothed_frame_nanos / 1e6,
                        stats.cpu_encode_nanos as f64 / 1e6,
                        gpu_timing,
                        stats.instances,
                        stats.batches,
                        stats.layers,
                        stats.draw_calls,
                        gpu.visible_instances,
                        gpu.drawn_instances,
                    );
                    ui.debug_overlay(Some(&text));
                }
                renderer.render_with_images(
                    gpu,
                    &view,
                    ui.viewport(),
                    ui.scale(),
                    spes_render::RenderFrame {
                        scene: ui.scene(),
                        atlas: ui.atlas(),
                        images: Some(ui.image_atlas()),
                    },
                );
                let mut stats = renderer.stats().clone();
                stats.frame_nanos = frame_nanos;
                stats.smoothed_frame_nanos = *smoothed_frame_nanos;
                application.frame(&stats);
                gpu.queue().present(frame);
                FrameOutcome::Rendered
            }
            AcquiredSurface::Outdated => FrameOutcome::Outdated,
            AcquiredSurface::Lost => FrameOutcome::Lost,
            AcquiredSurface::Skipped => FrameOutcome::Skipped,
        }
    }

    fn render(&mut self, event_loop: &ActiveEventLoop) {
        let Some(window) = self.window.clone() else {
            return;
        };
        if self.gpu.as_ref().is_some_and(GpuDevice::is_lost) {
            self.recreate_gpu();
        }
        let now = Instant::now();
        let seconds = now.duration_since(self.last_frame).as_secs_f32();
        self.last_frame = now;
        let frame_nanos = (f64::from(seconds) * 1e9).round() as u64;
        if self.smoothed_frame_nanos == 0.0 {
            self.smoothed_frame_nanos = frame_nanos as f64;
        } else {
            self.smoothed_frame_nanos = self.smoothed_frame_nanos * 0.9 + frame_nanos as f64 * 0.1;
        }
        let animating = {
            let ui = self.application.ui();
            ui.update();
            ui.advance(seconds)
        };
        match self.render_frame(&window, frame_nanos) {
            FrameOutcome::Rendered => {}
            FrameOutcome::Outdated => {
                if let (Some(surface), Some(gpu)) = (self.surface.as_mut(), self.gpu.as_ref()) {
                    surface.reconfigure(gpu.device());
                }
                window.request_redraw();
            }
            FrameOutcome::Lost => {
                self.recreate_surface();
                window.request_redraw();
            }
            FrameOutcome::Skipped => {}
        }
        if !animating {
            self.sync_accessibility();
        }
        if animating {
            event_loop.set_control_flow(ControlFlow::Poll);
            window.request_redraw();
        } else {
            event_loop.set_control_flow(ControlFlow::Wait);
        }
    }

    fn handle_accessibility_event(&mut self, event: accesskit_winit::Event) {
        if self
            .window
            .as_ref()
            .is_none_or(|window| window.id() != event.window_id)
        {
            return;
        }
        match event.window_event {
            accesskit_winit::WindowEvent::InitialTreeRequested => {
                self.push_accessibility();
            }
            accesskit_winit::WindowEvent::ActionRequested(request) => {
                let Some(action) = accessibility::action(request.action, request.data.as_ref())
                else {
                    return;
                };
                let id = NodeId::from_u64(request.target_node.0);
                if !self.application.ui().document().contains(id) {
                    return;
                }
                let produced = self.application.ui().semantic_action(id, action);
                self.emit(produced);
            }
            accesskit_winit::WindowEvent::AccessibilityDeactivated => {}
        }
    }
}

impl<A: Application> ApplicationHandler<RuntimeEvent> for Runtime<A> {
    fn resumed(&mut self, event_loop: &ActiveEventLoop) {
        if self.window.is_some() {
            self.ensure_surface();
            return;
        }
        let attributes = Window::default_attributes()
            .with_title(self.options.title.clone())
            .with_inner_size(LogicalSize::new(
                f64::from(self.options.width),
                f64::from(self.options.height),
            ))
            .with_visible(false);
        let window = Arc::new(
            event_loop
                .create_window(attributes)
                .expect("the operating system creates a window"),
        );
        let accessibility = accesskit_winit::Adapter::with_event_loop_proxy(
            event_loop,
            &window,
            self.proxy.clone(),
        );
        self.window = Some(Arc::clone(&window));
        self.accessibility = Some(accessibility);
        window.set_visible(true);
        let scale = window.scale_factor() as f32;
        self.gpu = Some(GpuDevice::open());
        self.sync_viewport(&window, scale);
        self.ensure_surface();
        self.last_frame = Instant::now();
        self.ime_allowed = false;
        self.sync_ime();
        self.sync_accessibility();
        window.request_redraw();
    }

    fn suspended(&mut self, _event_loop: &ActiveEventLoop) {
        self.surface = None;
        self.renderer = None;
    }

    fn user_event(&mut self, _event_loop: &ActiveEventLoop, event: RuntimeEvent) {
        let RuntimeEvent::AccessKit(event) = event;
        self.handle_accessibility_event(event);
    }

    fn window_event(
        &mut self,
        event_loop: &ActiveEventLoop,
        window_id: WindowId,
        event: WindowEvent,
    ) {
        let Some(window) = self.window.clone() else {
            return;
        };
        if window.id() != window_id {
            return;
        }
        if let Some(adapter) = self.accessibility.as_mut() {
            adapter.process_event(&window, &event);
        }
        match event {
            WindowEvent::CloseRequested => event_loop.exit(),
            WindowEvent::Resized(size) => {
                if size.width > 0 && size.height > 0 {
                    self.sync_viewport(&window, window.scale_factor() as f32);
                    self.sync_accessibility();
                    window.request_redraw();
                }
            }
            WindowEvent::ScaleFactorChanged { scale_factor, .. } => {
                self.sync_viewport(&window, scale_factor as f32);
                self.sync_accessibility();
                window.request_redraw();
            }
            WindowEvent::RedrawRequested => self.render(event_loop),
            WindowEvent::CursorMoved { position, .. } => {
                let scale = self.application.ui().scale();
                let point = Point::new(position.x as f32 / scale, position.y as f32 / scale);
                self.cursor = point;
                self.application.ui().pointer_move(point);
                self.emit(None);
            }
            WindowEvent::CursorLeft { .. } => {
                self.application.ui().pointer_leave();
                self.emit(None);
            }
            WindowEvent::MouseWheel { delta, .. } => {
                let scale = self.application.ui().scale();
                let scroll = match delta {
                    MouseScrollDelta::LineDelta(x, y) => Point::new(-x * 40.0, -y * 40.0),
                    MouseScrollDelta::PixelDelta(position) => {
                        Point::new(-position.x as f32 / scale, -position.y as f32 / scale)
                    }
                };
                self.application.ui().scroll_at(self.cursor, scroll);
                self.emit(None);
            }
            WindowEvent::MouseInput {
                state,
                button: MouseButton::Left,
                ..
            } => match state {
                ElementState::Pressed => {
                    self.application.ui().pointer_down(self.cursor);
                    self.emit(None);
                }
                ElementState::Released => {
                    let produced = self.application.ui().pointer_up(self.cursor);
                    self.emit(produced);
                }
            },
            WindowEvent::KeyboardInput {
                event,
                is_synthetic: false,
                ..
            } => self.handle_keyboard(&event),
            WindowEvent::ModifiersChanged(modifiers) => {
                self.modifiers = modifiers.state();
            }
            WindowEvent::Ime(ime) => {
                let produced = self.application.ui().ime(input::ime(ime));
                self.emit(Some(produced));
            }
            WindowEvent::DroppedFile(path) => self.emit(Some(UiEvent::DropFile(path))),
            WindowEvent::HoveredFile(path) => {
                self.emit(Some(UiEvent::DragHover(Some(path))));
            }
            WindowEvent::HoveredFileCancelled => self.emit(Some(UiEvent::DragHover(None))),
            WindowEvent::Focused(false) => {
                self.modifiers = ModifiersState::empty();
                self.application.ui().window_blur();
                self.emit(None);
            }
            WindowEvent::Focused(true) => {
                self.ime_allowed = false;
                self.sync_ime();
            }
            _ => {}
        }
    }

    fn about_to_wait(&mut self, event_loop: &ActiveEventLoop) {
        if self.application.ui().is_animating() {
            event_loop.set_control_flow(ControlFlow::Poll);
            if let Some(window) = &self.window {
                window.request_redraw();
            }
        } else {
            event_loop.set_control_flow(ControlFlow::Wait);
        }
    }
}
