mod accessibility;
mod chrome;
mod clipboard;
mod context;
mod contrast;
mod drag;
mod drag_source;
mod input;
mod motion;
mod notification;
pub mod schedule;
mod shell;
mod spelling;
pub mod state;
mod system;
mod taskbar;

pub use chrome::{BackdropMaterial, ThemePreference, WindowChrome};
pub use clipboard::{Clipboard, ClipboardEvent, ClipboardRequestId};
pub use context::RuntimeContext;
pub use drag::DragEvent;
use drag::Shared as DragShared;
pub use schedule::FramePacer;
use schedule::earliest_deadline;
pub use shell::TrayOptions;
pub use spes_image::ImageData;
pub use spes_locale::{Locale, system_locale};
pub use state::{MonitorRect, WindowConstraints, WindowState, clamp_position};
pub use system::{
    DesktopCapabilities, FileDialogFilter, FileDialogKind, FileDialogOptions, FileDialogResult,
    MessageDialogButtons, MessageDialogLevel, MessageDialogOptions, MessageDialogResult,
    NotificationAction, NotificationOptions, NotificationResult, SystemError, SystemEvent,
    SystemRequestId, TaskbarBadge, TaskbarOperation, TaskbarProgress, TaskbarResult,
    desktop_capabilities,
};

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum AttentionRequest {
    None,
    Informational,
    Critical,
}

impl AttentionRequest {
    fn winit(self) -> Option<winit::window::UserAttentionType> {
        match self {
            Self::None => None,
            Self::Informational => Some(winit::window::UserAttentionType::Informational),
            Self::Critical => Some(winit::window::UserAttentionType::Critical),
        }
    }
}

pub fn native_app_menu_supported() -> bool {
    shell::Shell::native_app_menu_supported()
}

#[cfg(feature = "automation")]
pub mod automation {
    use crate::{
        FileDialogResult, FrameOutcome, MessageDialogResult, RuntimeContext, RuntimeEvent,
        SystemError, SystemEvent, SystemRequestId, ViewId,
    };

    #[derive(Clone, Copy, Debug, PartialEq, Eq)]
    pub enum SurfaceFault {
        Outdated,
        Lost,
        Skipped,
    }

    impl SurfaceFault {
        pub(crate) fn outcome(self) -> FrameOutcome {
            match self {
                Self::Outdated => FrameOutcome::Outdated,
                Self::Lost => FrameOutcome::Lost,
                Self::Skipped => FrameOutcome::Skipped,
            }
        }
    }

    pub fn os_clipboard_available() -> bool {
        crate::clipboard::available()
    }

    impl RuntimeContext {
        pub fn inject_surface_fault(&self, view: ViewId, fault: Option<SurfaceFault>) {
            self.send(RuntimeEvent::InjectSurfaceFault { view, fault });
        }

        pub fn trigger_menu(&self, id: &str) {
            self.send(RuntimeEvent::Menu(muda::MenuEvent {
                id: muda::MenuId::new(id),
            }));
        }

        pub fn inject_file_dialog(
            &self,
            view: ViewId,
            result: FileDialogResult,
        ) -> SystemRequestId {
            let request = self.allocate_system_request();
            self.send(RuntimeEvent::System(SystemEvent::Dialog {
                request,
                view,
                result,
            }));
            request
        }

        pub fn inject_message_dialog(
            &self,
            view: ViewId,
            result: MessageDialogResult,
        ) -> SystemRequestId {
            let request = self.allocate_system_request();
            self.send(RuntimeEvent::System(SystemEvent::MessageDialog {
                request,
                view,
                result,
            }));
            request
        }

        pub fn inject_notification(
            &self,
            view: ViewId,
            result: crate::NotificationResult,
        ) -> SystemRequestId {
            let request = self.allocate_system_request();
            self.send(RuntimeEvent::System(SystemEvent::Notification {
                request,
                view,
                result,
            }));
            request
        }

        pub fn inject_taskbar(
            &self,
            view: ViewId,
            operation: crate::TaskbarOperation,
            result: crate::TaskbarResult,
        ) -> SystemRequestId {
            let request = self.allocate_system_request();
            self.send(RuntimeEvent::System(SystemEvent::Taskbar {
                request,
                view,
                operation,
                result,
            }));
            request
        }

        pub fn inject_open_url(
            &self,
            view: ViewId,
            result: Result<(), SystemError>,
        ) -> SystemRequestId {
            let request = self.allocate_system_request();
            self.send(RuntimeEvent::System(SystemEvent::OpenUrl {
                request,
                view,
                result,
            }));
            request
        }

        pub fn inject_reveal_path(
            &self,
            view: ViewId,
            result: Result<(), SystemError>,
        ) -> SystemRequestId {
            let request = self.allocate_system_request();
            self.send(RuntimeEvent::System(SystemEvent::RevealPath {
                request,
                view,
                result,
            }));
            request
        }

        pub fn inject_close_request(&self, view: ViewId) {
            self.send(RuntimeEvent::RequestWindowClose(view));
        }
    }
}
use spes_document::{NodeId, WindowAction};
use spes_geometry::{Point, Size};
use spes_gpu::{AcquiredSurface, ColorSpacePreference, GpuDevice, SurfaceOptions};
use spes_render::{FrameTiming, RenderDiagnosticsConfig, RenderFrame, RenderTarget, Renderer};
use spes_transfer::{DropEffect, TransferData, TransferFormats};
use spes_ui::{GestureInput, KeyInput, PointerEvent, PointerPhase, Ui, UiEvent};
use std::collections::HashMap;
use std::path::PathBuf;
use std::sync::Arc;
use std::time::{Duration, Instant};
use winit::application::ApplicationHandler;
use winit::dpi::{LogicalSize, PhysicalPosition, PhysicalSize};
use winit::event::{ElementState, MouseButton, TouchPhase, WindowEvent};
use winit::event_loop::{ActiveEventLoop, ControlFlow, EventLoop, EventLoopProxy};
use winit::keyboard::{Key as WinitKey, ModifiersState};
use winit::window::{
    Cursor, CursorIcon, CustomCursor, Fullscreen, ResizeDirection, Window, WindowId, WindowLevel,
};

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub struct ViewId(u32);

impl ViewId {
    pub fn raw(self) -> u32 {
        self.0
    }
}

#[derive(Clone, Debug, PartialEq)]
pub struct MonitorStatus {
    pub name: Option<String>,
    pub position: PhysicalPosition<i32>,
    pub size: PhysicalSize<u32>,
    pub scale_factor: f64,
    pub refresh_rate_millihertz: Option<u32>,
}

#[derive(Clone, Debug, PartialEq)]
pub struct WindowStatus {
    pub title: String,
    pub icon: Option<(u32, u32)>,
    pub fullscreen: bool,
    pub maximized: bool,
    pub focused: bool,
    pub scale_factor: f64,
    pub inner_size: PhysicalSize<u32>,
    pub position: Option<PhysicalPosition<i32>>,
    pub monitor: Option<MonitorStatus>,
    pub constraints: WindowConstraints,
}

pub enum RuntimeEvent {
    AccessKit(accesskit_winit::Event),
    OpenWindow(WindowOptions),
    CloseWindow(ViewId),
    ResizeWindow {
        view: ViewId,
        width: u32,
        height: u32,
    },
    SetWindowChrome {
        view: ViewId,
        chrome: WindowChrome,
    },
    SetLocale {
        view: ViewId,
        locale: Locale,
    },
    SetHighContrast {
        view: ViewId,
        high_contrast: bool,
    },
    SetFullscreen {
        view: ViewId,
        fullscreen: bool,
    },
    ToggleFullscreen {
        view: ViewId,
    },
    SetWindowTitle {
        view: ViewId,
        title: String,
    },
    SetWindowIcon {
        view: ViewId,
        icon: Option<ImageData>,
    },
    RequestFileDialog {
        request: SystemRequestId,
        view: ViewId,
        options: FileDialogOptions,
    },
    RequestMessageDialog {
        request: SystemRequestId,
        view: ViewId,
        options: MessageDialogOptions,
    },
    RequestNotification {
        request: SystemRequestId,
        view: ViewId,
        options: NotificationOptions,
    },
    RequestTaskbar {
        request: SystemRequestId,
        view: ViewId,
        operation: TaskbarOperation,
    },
    RequestAttention {
        view: ViewId,
        attention: AttentionRequest,
    },
    RequestOpenUrl {
        request: SystemRequestId,
        view: ViewId,
        url: String,
    },
    RequestOpenPath {
        request: SystemRequestId,
        view: ViewId,
        path: PathBuf,
    },
    RequestRevealPath {
        request: SystemRequestId,
        view: ViewId,
        path: PathBuf,
    },
    System(SystemEvent),
    RequestRedraw(ViewId),
    Clipboard(ClipboardEvent),
    RequestCapture(ViewId),
    SetDiagnostics(RenderDiagnosticsConfig),
    Menu(muda::MenuEvent),
    Tray(tray_icon::TrayIconEvent),
    SetTray(TrayOptions),
    Drag(DragEvent),
    SpellChecked {
        view: ViewId,
        node: NodeId,
        revision: u64,
        issues: Vec<spes_text::SpellingIssue>,
    },
    Wake,
    #[cfg(feature = "automation")]
    RequestWindowClose(ViewId),
    #[cfg(feature = "automation")]
    InjectSurfaceFault {
        view: ViewId,
        fault: Option<automation::SurfaceFault>,
    },
    Exit,
}

impl From<accesskit_winit::Event> for RuntimeEvent {
    fn from(event: accesskit_winit::Event) -> Self {
        Self::AccessKit(event)
    }
}

pub struct WindowOptions {
    pub title: String,
    pub icon: Option<ImageData>,
    pub width: u32,
    pub height: u32,
    pub fullscreen: bool,
    pub debug_stats: bool,
    pub color_space: ColorSpacePreference,
    pub state_file: Option<PathBuf>,
    pub reduce_motion: Option<bool>,
    pub high_contrast: Option<bool>,
    pub locale: Option<Locale>,
    pub chrome: WindowChrome,
    pub constraints: WindowConstraints,
}

impl Default for WindowOptions {
    fn default() -> Self {
        Self {
            title: "Spes".to_string(),
            icon: None,
            width: 800,
            height: 600,
            fullscreen: false,
            debug_stats: false,
            color_space: ColorSpacePreference::Auto,
            state_file: None,
            reduce_motion: None,
            high_contrast: None,
            locale: None,
            chrome: WindowChrome::default(),
            constraints: WindowConstraints::default(),
        }
    }
}

pub trait Application: 'static {
    fn open(&mut self, view: ViewId, options: &WindowOptions, context: &mut RuntimeContext);

    fn ui(&mut self, view: ViewId) -> &mut Ui;

    fn event(&mut self, view: ViewId, event: UiEvent, context: &mut RuntimeContext) {
        let _ = (view, event, context);
    }

    fn frame(
        &mut self,
        view: ViewId,
        stats: &spes_render::FrameStats,
        context: &mut RuntimeContext,
    ) {
        let _ = (view, stats, context);
    }

    fn frame_outcome(&mut self, view: ViewId, outcome: FrameOutcome, context: &mut RuntimeContext) {
        let _ = (view, outcome, context);
    }

    fn clipboard(&mut self, event: ClipboardEvent, context: &mut RuntimeContext) {
        let _ = (event, context);
    }

    fn capture(
        &mut self,
        view: ViewId,
        capture: &spes_render::CapturedFrame,
        context: &mut RuntimeContext,
    ) {
        let _ = (view, capture, context);
    }

    fn close(&mut self, view: ViewId, context: &mut RuntimeContext) {
        let _ = (view, context);
    }

    fn window_state(&mut self, view: ViewId, status: &WindowStatus, context: &mut RuntimeContext) {
        let _ = (view, status, context);
    }

    fn system(&mut self, event: SystemEvent, context: &mut RuntimeContext) {
        let _ = (event, context);
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum FrameOutcome {
    Rendered,
    Outdated,
    Lost,
    Skipped,
}

struct PendingDrag {
    origin: Point,
    target: NodeId,
    data: TransferData,
}

#[derive(Clone, Debug, PartialEq, Eq)]
enum CursorKey {
    Icon(CursorIcon),
    Custom {
        name: String,
        image_revision: u64,
        hotspot_x: u16,
        hotspot_y: u16,
    },
}

struct ViewEntry {
    _drop_target: Option<drag::DropTarget>,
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
    chrome: WindowChrome,
    default_constraints: WindowConstraints,
    constraints: WindowConstraints,
    title: String,
    title_override: Option<String>,
    icon: Option<ImageData>,
    icon_override: Option<Option<ImageData>>,
    metadata_revision: Option<(u64, u64, u64)>,
    cursor_key: Option<CursorKey>,
    custom_cursor: Option<(CursorKey, Cursor)>,
    cursor_inside: bool,
    cursor_generation: (u64, u64),
    windowed_state: WindowState,
    window_status: Option<WindowStatus>,
    last_title_click: Option<Instant>,
    alt_armed: bool,
    alt_used: bool,
    drag_shared: Arc<DragShared>,
    drag_files: Vec<PathBuf>,
    pending_drag: Option<PendingDrag>,
    pending_drop: Option<Vec<PathBuf>>,
    #[cfg(feature = "automation")]
    injected_surface: Option<automation::SurfaceFault>,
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
    diagnostics: RenderDiagnosticsConfig,
    pending_paste: Option<(ViewId, ClipboardRequestId)>,
    shell: shell::Shell,
    spell_worker: Option<spelling::SpellWorker>,
    active_view: Option<ViewId>,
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
    let menu_proxy = proxy.clone();
    muda::MenuEvent::set_event_handler(Some(Arc::new(move |event| {
        let _ = menu_proxy.send_event(RuntimeEvent::Menu(event));
    })));
    let tray_proxy = proxy.clone();
    tray_icon::TrayIconEvent::set_event_handler(Some(move |event| {
        let _ = tray_proxy.send_event(RuntimeEvent::Tray(event));
    }));
    let mut context = RuntimeContext::new();
    context.attach(proxy.clone());
    context.clipboard().watch();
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
        diagnostics: RenderDiagnosticsConfig::off(),
        pending_paste: None,
        shell: shell::Shell::new(),
        spell_worker: None,
        active_view: None,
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

fn window_level(always_on_top: bool) -> WindowLevel {
    if always_on_top {
        WindowLevel::AlwaysOnTop
    } else {
        WindowLevel::Normal
    }
}

fn apply_window_constraints(window: &Window, constraints: &WindowConstraints) {
    window.set_resizable(constraints.resizable);
    window.set_window_level(window_level(constraints.always_on_top));
    window.set_min_inner_size(
        constraints
            .min_size
            .map(|(width, height)| LogicalSize::new(f64::from(width), f64::from(height))),
    );
    window.set_max_inner_size(
        constraints
            .max_size
            .map(|(width, height)| LogicalSize::new(f64::from(width), f64::from(height))),
    );
    if window.fullscreen().is_some() || window.is_minimized().unwrap_or(false) {
        return;
    }
    let scale = window.scale_factor();
    let physical = window.inner_size();
    if physical.width == 0 || physical.height == 0 {
        return;
    }
    let width = physical.width as f32 / scale as f32;
    let height = physical.height as f32 / scale as f32;
    let (clamped_width, clamped_height) = constraints.clamp(width, height);
    if (clamped_width - width).abs() > 0.5 || (clamped_height - height).abs() > 0.5 {
        let _ = window.request_inner_size(LogicalSize::new(
            f64::from(clamped_width),
            f64::from(clamped_height),
        ));
    }
}

fn effective_window_constraints(
    defaults: &WindowConstraints,
    spec: &spes_document::WindowSpec,
) -> WindowConstraints {
    WindowConstraints {
        min_size: spec.min_size().or(defaults.min_size),
        max_size: spec.max_size().or(defaults.max_size),
        resizable: spec.resizable().unwrap_or(defaults.resizable),
        always_on_top: spec.always_on_top().unwrap_or(defaults.always_on_top),
        close_action: spec
            .close_action()
            .map(str::to_string)
            .or_else(|| defaults.close_action.clone()),
    }
}

fn persist_state(entry: &ViewEntry) {
    let Some(path) = &entry.state_file else {
        return;
    };
    entry.windowed_state.save(path);
}

fn update_windowed_state(entry: &mut ViewEntry) {
    if entry.window.fullscreen().is_some() || entry.window.is_minimized().unwrap_or(false) {
        return;
    }
    if entry.window.is_maximized() {
        entry.windowed_state.maximized = true;
        return;
    }
    let physical = entry.window.inner_size();
    if physical.width == 0 || physical.height == 0 {
        return;
    }
    let scale = entry.window.scale_factor();
    entry.windowed_state = WindowState {
        logical_size: LogicalSize::new(
            f64::from(physical.width) / scale,
            f64::from(physical.height) / scale,
        ),
        position: entry.window.outer_position().ok(),
        maximized: false,
    };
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

    fn sync_window_metadata(&mut self, id: ViewId) -> bool {
        if !self.views.contains_key(&id) {
            return false;
        }
        let revision = self.application.ui(id).window_metadata_revision();
        if self
            .views
            .get(&id)
            .is_some_and(|entry| entry.metadata_revision == Some(revision))
        {
            return false;
        }
        let defaults = self
            .views
            .get(&id)
            .expect("the window metadata view exists")
            .default_constraints
            .clone();
        let (title, icon, next_constraints) = {
            let ui = self.application.ui(id);
            let constraints = effective_window_constraints(&defaults, ui.document().window());
            (ui.window_title(), ui.window_icon(), constraints)
        };
        let Some(entry) = self.views.get_mut(&id) else {
            return false;
        };
        entry.metadata_revision = Some(revision);
        let mut changed = false;
        next_constraints.validate();
        if entry.constraints != next_constraints {
            apply_window_constraints(&entry.window, &next_constraints);
            entry.constraints = next_constraints;
            changed = true;
        }
        let title = entry.title_override.clone().or(title);
        if let Some(title) = title
            && entry.title != title
        {
            entry.window.set_title(&title);
            entry.title = title;
            changed = true;
        }
        if entry.icon_override.is_none()
            && let Some(icon) = icon
            && entry.icon.as_ref() != Some(&icon)
        {
            entry
                .window
                .set_window_icon(Some(chrome::window_icon(&icon)));
            entry.icon = Some(icon);
            changed = true;
        }
        changed
    }

    fn sync_window_status(&mut self, id: ViewId) {
        let status = {
            let Some(entry) = self.views.get_mut(&id) else {
                return;
            };
            let window = &entry.window;
            let monitor = window.current_monitor().map(|monitor| MonitorStatus {
                name: monitor.name(),
                position: monitor.position(),
                size: monitor.size(),
                scale_factor: monitor.scale_factor(),
                refresh_rate_millihertz: monitor.refresh_rate_millihertz(),
            });
            WindowStatus {
                title: entry.title.clone(),
                icon: entry
                    .icon
                    .as_ref()
                    .map(|icon| (icon.width(), icon.height())),
                fullscreen: window.fullscreen().is_some(),
                maximized: window.is_maximized(),
                focused: window.has_focus(),
                scale_factor: window.scale_factor(),
                inner_size: window.inner_size(),
                position: window.outer_position().ok(),
                monitor,
                constraints: entry.constraints.clone(),
            }
        };
        let changed = self
            .views
            .get(&id)
            .is_some_and(|entry| entry.window_status.as_ref() != Some(&status));
        if !changed {
            return;
        }
        if let Some(entry) = self.views.get_mut(&id) {
            entry.window_status = Some(status.clone());
        }
        self.application
            .window_state(id, &status, &mut self.context);
    }

    fn apply_fullscreen(&mut self, id: ViewId, fullscreen: bool) {
        if let Some(entry) = self.views.get_mut(&id) {
            if fullscreen {
                update_windowed_state(entry);
            }
            entry
                .window
                .set_fullscreen(fullscreen.then_some(Fullscreen::Borderless(None)));
        }
        self.sync_window_status(id);
        if let Some(entry) = self.views.get(&id) {
            entry.window.request_redraw();
        }
    }

    fn spawn_window(&mut self, event_loop: &ActiveEventLoop, options: WindowOptions) {
        assert!(
            options.width > 0 && options.height > 0,
            "the window has a non-zero logical size"
        );
        options.constraints.validate();
        let saved = options
            .state_file
            .as_ref()
            .and_then(|path| WindowState::load(path));
        let logical = saved.as_ref().map_or_else(
            || LogicalSize::new(f64::from(options.width), f64::from(options.height)),
            |state| state.logical_size,
        );
        let (clamped_width, clamped_height) = options
            .constraints
            .clamp(logical.width as f32, logical.height as f32);
        let logical = LogicalSize::new(f64::from(clamped_width), f64::from(clamped_height));
        let mut windowed_state = saved.clone().unwrap_or(WindowState {
            logical_size: logical,
            position: None,
            maximized: false,
        });
        windowed_state.logical_size = logical;
        let mut attributes = Window::default_attributes()
            .with_title(options.title.clone())
            .with_inner_size(logical)
            .with_resizable(options.constraints.resizable)
            .with_window_level(window_level(options.constraints.always_on_top))
            .with_visible(false)
            .with_fullscreen(options.fullscreen.then_some(Fullscreen::Borderless(None)));
        if let Some((min_width, min_height)) = options.constraints.min_size {
            attributes = attributes.with_min_inner_size(LogicalSize::new(
                f64::from(min_width),
                f64::from(min_height),
            ));
        }
        if let Some((max_width, max_height)) = options.constraints.max_size {
            attributes = attributes.with_max_inner_size(LogicalSize::new(
                f64::from(max_width),
                f64::from(max_height),
            ));
        }
        if let Some(icon) = &options.icon {
            attributes = attributes.with_window_icon(Some(chrome::window_icon(icon)));
        }
        let attributes = chrome::configure_attributes(attributes, &options.chrome);
        let window = Arc::new(
            event_loop
                .create_window(attributes)
                .expect("the operating system creates a window"),
        );
        chrome::apply_chrome(&window, &options.chrome);
        if let Some(position) = windowed_state.position {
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
            let clamped = clamp_position(position, size, &monitors);
            window.set_outer_position(clamped);
            windowed_state.position = Some(clamped);
        }
        let accessibility = accesskit_winit::Adapter::with_event_loop_proxy(
            event_loop,
            &window,
            self.proxy.clone(),
        );
        let id = ViewId(self.next_view);
        self.next_view += 1;
        let color_scheme = chrome::effective_scheme(options.chrome.theme, &window);
        self.application.open(id, &options, &mut self.context);
        self.application.ui(id).set_color_scheme(color_scheme);
        if let Some(locale) = options.locale.clone() {
            self.application.ui(id).set_locale(locale);
        }
        if !shell::Shell::native_app_menu_supported() {
            self.application.ui(id).set_client_menu_bar(true);
        }
        let reduce_motion = options
            .reduce_motion
            .unwrap_or_else(motion::system_reduce_motion);
        self.application.ui(id).set_reduce_motion(reduce_motion);
        let high_contrast = options
            .high_contrast
            .unwrap_or_else(contrast::system_high_contrast);
        self.application.ui(id).set_high_contrast(high_contrast);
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
        let drag_shared = Arc::new(DragShared::new());
        let drop_target =
            drag::DropTarget::register(&window, id, self.proxy.clone(), Arc::clone(&drag_shared));
        let entry = ViewEntry {
            _drop_target: drop_target,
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
            chrome: options.chrome.clone(),
            default_constraints: options.constraints.clone(),
            constraints: options.constraints.clone(),
            title: options.title.clone(),
            title_override: None,
            icon: options.icon.clone(),
            icon_override: None,
            metadata_revision: None,
            cursor_key: Some(CursorKey::Icon(CursorIcon::Default)),
            custom_cursor: None,
            cursor_inside: false,
            cursor_generation: (0, 0),
            windowed_state,
            window_status: None,
            last_title_click: None,
            alt_armed: false,
            alt_used: false,
            drag_shared,
            drag_files: Vec::new(),
            pending_drag: None,
            pending_drop: None,
            #[cfg(feature = "automation")]
            injected_surface: None,
        };
        self.windows.insert(window_id, id);
        self.views.insert(id, entry);
        self.active_view.get_or_insert(id);
        self.sync_window_metadata(id);
        let ui = self.application.ui(id);
        self.shell.attach_window(ui, &window);
        self.sync_shell();
        if options.debug_stats && !self.diagnostics.enabled {
            self.diagnostics = RenderDiagnosticsConfig::enabled();
            self.apply_renderer_diagnostics();
        }
        self.sync_diagnostic_markers();
        window.set_visible(true);
        if saved.as_ref().is_some_and(|state| state.maximized) {
            window.set_maximized(true);
        }
        if let Some(entry) = self.views.get_mut(&id) {
            update_windowed_state(entry);
        }
        self.sync_ime(id);
        self.sync_accessibility(id);
        self.sync_window_status(id);
        window.request_redraw();
    }

    fn request_close(&mut self, event_loop: &ActiveEventLoop, id: ViewId) {
        if !self.views.contains_key(&id) {
            return;
        }
        let close_action = {
            let ui = self.application.ui(id);
            ui.document().window().close_action().map(str::to_string)
        };
        let close_action = close_action.or_else(|| {
            self.views
                .get(&id)
                .and_then(|entry| entry.constraints.close_action.clone())
        });
        if let Some(action) = close_action {
            self.application.ui(id).invoke_action(&action, None);
            self.emit(id, None);
            return;
        }
        self.close_view(event_loop, id);
    }

    fn close_view(&mut self, event_loop: &ActiveEventLoop, id: ViewId) {
        let Some(entry) = self.views.remove(&id) else {
            return;
        };
        persist_state(&entry);
        self.shell.detach_window(&entry.window);
        self.windows.remove(&entry.window.id());
        drop(entry);
        if self
            .pending_paste
            .as_ref()
            .is_some_and(|(view, _)| *view == id)
        {
            self.pending_paste = None;
        }
        if self.active_view == Some(id) {
            self.active_view = self.views.keys().next().copied();
            self.shell.invalidate();
        }
        self.application.close(id, &mut self.context);
        if self.views.is_empty() {
            event_loop.exit();
        } else {
            self.sync_shell();
        }
    }

    fn active_view(&self) -> Option<ViewId> {
        self.active_view
            .filter(|id| self.views.contains_key(id))
            .or_else(|| self.views.keys().next().copied())
    }

    fn sync_shell(&mut self) {
        let Some(id) = self.active_view() else {
            return;
        };
        let ui = self.application.ui(id);
        self.shell.sync(ui);
    }

    fn invoke_shell_action(&mut self, action: String) {
        let Some(id) = self.active_view() else {
            return;
        };
        self.application.ui(id).invoke_action(&action, None);
        self.emit(id, None);
    }

    fn apply_renderer_diagnostics(&mut self) {
        let Self {
            gpu,
            renderer,
            diagnostics,
            ..
        } = self;
        if let (Some(gpu), Some(renderer)) = (gpu.as_ref(), renderer.as_mut()) {
            renderer.set_diagnostics(gpu, *diagnostics);
        }
    }

    fn sync_diagnostic_markers(&mut self) {
        let markers = self.diagnostics.enabled && self.diagnostics.markers;
        let ids: Vec<ViewId> = self.views.keys().copied().collect();
        for id in ids {
            self.application.ui(id).set_diagnostic_markers(markers);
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
        entry.surface = None;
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
        self.apply_renderer_diagnostics();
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
                ui.ime_cursor_area()
                    .map(|rect| (rect, ui.scale()))
                    .or_else(|| {
                        ui.focused()
                            .and_then(|node| ui.bounds(node).map(|rect| (*rect, ui.scale())))
                    })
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
            if let Some(event) = self.consume_ui_request(id, event) {
                self.application.event(id, event, &mut self.context);
            }
        }
        self.application.ui(id).update();
        loop {
            let pending = self.application.ui(id).take_events();
            if pending.is_empty() {
                break;
            }
            for event in pending {
                if let Some(event) = self.consume_ui_request(id, event) {
                    self.application.event(id, event, &mut self.context);
                }
            }
            self.application.ui(id).update();
        }
        self.dispatch_spelling(id);
        self.sync_ime(id);
        if let Some(entry) = self.views.get(&id) {
            entry.window.request_redraw();
        }
        if self.resource_signature(id) != signature {
            self.request_all_redraw();
        }
        self.sync_accessibility(id);
        if self.sync_window_metadata(id) {
            self.sync_window_status(id);
        }
        self.sync_shell();
    }

    fn consume_ui_request(&mut self, id: ViewId, event: UiEvent) -> Option<UiEvent> {
        match event {
            UiEvent::CopyRequested(data) => {
                self.context
                    .clipboard()
                    .write(data)
                    .expect("the copied selection is valid clipboard content");
                Some(UiEvent::Copy)
            }
            UiEvent::CutRequested(data) => {
                self.context
                    .clipboard()
                    .write(data)
                    .expect("the cut selection is valid clipboard content");
                Some(UiEvent::Cut)
            }
            UiEvent::PasteRequested => {
                self.request_paste(id);
                None
            }
            other => Some(other),
        }
    }

    fn dispatch_spelling(&mut self, id: ViewId) {
        let requests = self.application.ui(id).take_spell_requests();
        if requests.is_empty() {
            return;
        }
        let proxy = self.proxy.clone();
        let worker = self
            .spell_worker
            .get_or_insert_with(|| spelling::SpellWorker::spawn(proxy));
        for request in requests {
            worker.submit(id, request);
        }
    }

    fn request_paste(&mut self, id: ViewId) {
        if !self.views.contains_key(&id) || !self.application.ui(id).is_clipboard_active() {
            return;
        }
        let request = self.context.clipboard().read(
            TransferFormats::TEXT
                | TransferFormats::HTML
                | TransferFormats::RTF
                | TransferFormats::MARKDOWN,
        );
        self.pending_paste = Some((id, request));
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
            && (modifiers.control_key() || modifiers.super_key())
            && !modifiers.alt_key()
            && self.application.ui(id).is_clipboard_active()
            && let WinitKey::Character(character) = &event.logical_key
        {
            match character.to_ascii_lowercase().as_str() {
                "c" => {
                    let data = self.application.ui(id).selection_transfer();
                    if let Some(data) = data {
                        self.context
                            .clipboard()
                            .write(data)
                            .expect("the copied selection is valid clipboard content");
                    }
                    self.emit(id, Some(UiEvent::Copy));
                    return;
                }
                "x" => {
                    let data = self.application.ui(id).selection_transfer();
                    self.application.ui(id).cut_selection();
                    if let Some(data) = data {
                        self.context
                            .clipboard()
                            .write(data)
                            .expect("the cut selection is valid clipboard content");
                    }
                    self.emit(id, Some(UiEvent::Cut));
                    return;
                }
                "v" => {
                    self.request_paste(id);
                    return;
                }
                _ => {}
            }
        }
        if !shell::Shell::native_app_menu_supported() {
            let is_alt = matches!(
                &event.logical_key,
                WinitKey::Named(winit::keyboard::NamedKey::Alt)
            );
            if is_alt {
                if event.state == ElementState::Pressed {
                    if let Some(entry) = self.views.get_mut(&id) {
                        entry.alt_armed = true;
                        entry.alt_used = false;
                    }
                } else {
                    let open = self.views.get_mut(&id).is_some_and(|entry| {
                        let open = entry.alt_armed && !entry.alt_used;
                        entry.alt_armed = false;
                        entry.alt_used = false;
                        open
                    });
                    if open {
                        self.open_app_menu_popup(id);
                    }
                }
                return;
            }
            if let Some(entry) = self.views.get_mut(&id)
                && entry.alt_armed
            {
                entry.alt_used = true;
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

    fn open_app_menu_popup(&mut self, id: ViewId) {
        if self.application.ui(id).open_menu_bar() {
            self.emit(id, None);
            return;
        }
        let Some(name) = self
            .application
            .ui(id)
            .document()
            .app_menu()
            .map(str::to_string)
        else {
            return;
        };
        if self
            .application
            .ui(id)
            .open_menu(&name, Point::new(8.0, 8.0))
        {
            self.emit(id, None);
        }
    }

    fn render_frame(&mut self, id: ViewId, frame_nanos: u64) -> FrameOutcome {
        let Some(physical) = self.views.get(&id).map(|entry| entry.window.inner_size()) else {
            return FrameOutcome::Skipped;
        };
        self.dispatch_spelling(id);
        if physical.width == 0 || physical.height == 0 {
            return FrameOutcome::Skipped;
        }
        #[cfg(feature = "automation")]
        if let Some(entry) = self.views.get_mut(&id)
            && let Some(fault) = entry.injected_surface.take()
        {
            return fault.outcome();
        }
        let Some(entry) = self.views.get(&id) else {
            return FrameOutcome::Skipped;
        };
        let Some(surface) = entry.surface.as_ref() else {
            return FrameOutcome::Skipped;
        };
        let format = surface.format();
        let encoding = surface.encoding();
        let target_nanos = u64::try_from(entry.pacer.period().as_nanos())
            .expect("the refresh period fits in nanoseconds");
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
                    context,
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
                    let budget = stats.budget.as_ref().map_or_else(
                        || "budget unavailable".to_string(),
                        |budget| {
                            format!(
                                "budget target {:.2} ms  over {:.2} ms  dropped {}  dominant {}",
                                budget.target_nanos as f64 / 1e6,
                                budget.over_budget_nanos as f64 / 1e6,
                                budget.consecutive_dropped_frames,
                                budget.dominant_stage.map_or("none", |stage| stage.name()),
                            )
                        },
                    );
                    let text = format!(
                        "frame {:.2} ms  smooth {:.2} ms  cpu encode {:.3} ms\n{}\n{}\ninstances {}  batches {}  layers {}  draw calls {}\ngpu visible {}  drawn {}",
                        frame_nanos as f64 / 1e6,
                        entry.smoothed_frame_nanos / 1e6,
                        stats.cpu_encode_nanos as f64 / 1e6,
                        gpu_timing,
                        budget,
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
                        timing: FrameTiming {
                            frame_nanos,
                            target_nanos: Some(target_nanos),
                        },
                    },
                );
                let mut stats = renderer.stats().clone();
                stats.frame_nanos = frame_nanos;
                stats.smoothed_frame_nanos = entry.smoothed_frame_nanos;
                drop(resources);
                application.frame(id, &stats, context);
                gpu.queue().present(frame);
                if let Some(capture) = renderer.take_capture(gpu) {
                    application.capture(id, &capture, context);
                } else if renderer.capture_pending()
                    && let Some(entry) = views.get(&id)
                {
                    entry.window.request_redraw();
                }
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
        let (animating, events) = {
            let ui = self.application.ui(id);
            ui.update();
            let animating = ui.advance(seconds);
            (animating, ui.take_events())
        };
        if !events.is_empty() {
            self.emit_many(id, events);
        }
        if let Some(entry) = self.views.get_mut(&id) {
            entry.pacer.schedule(now, animating);
        }
        let render_signature = self.resource_signature(id);
        let shared_changed = render_signature != signature;
        let outcome = self.render_frame(id, frame_nanos);
        match outcome {
            FrameOutcome::Rendered | FrameOutcome::Skipped => {}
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
        }
        if self.views.contains_key(&id) {
            self.application
                .frame_outcome(id, outcome, &mut self.context);
        }
        if shared_changed || self.resource_signature(id) != render_signature {
            self.request_all_redraw();
        }
        if !animating {
            self.sync_accessibility(id);
        }
        if self.views.contains_key(&id) && self.sync_window_metadata(id) {
            self.sync_window_status(id);
        }
        self.sync_shell();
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
                let Some(snapshot) = self
                    .views
                    .get(&id)
                    .and_then(|entry| entry.accessibility_snapshot.as_ref())
                else {
                    return;
                };
                let Some((target, action)) = snapshot.action_request(
                    request.target_node,
                    request.action,
                    request.data.as_ref(),
                ) else {
                    return;
                };
                let produced = self.application.ui(id).semantic_action_id(target, action);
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

    fn handle_drag_event(&mut self, event: DragEvent) {
        match event {
            DragEvent::Enter {
                view,
                data,
                x,
                y,
                allowed,
            }
            | DragEvent::Over {
                view,
                data,
                x,
                y,
                allowed,
            } => {
                if !self.views.contains_key(&view) {
                    return;
                }
                if let Some(entry) = self.views.get_mut(&view) {
                    entry.cursor = PhysicalPosition::new(f64::from(x), f64::from(y));
                }
                let point = self.cursor_point(view);
                let effect = self.application.ui(view).drag_hover(point, &data, allowed);
                if let Some(entry) = self.views.get_mut(&view) {
                    entry.drag_shared.set_effect(effect);
                }
                self.emit(view, None);
            }
            DragEvent::Leave { view } => {
                if !self.views.contains_key(&view) {
                    return;
                }
                self.application.ui(view).drag_leave();
                if let Some(entry) = self.views.get_mut(&view) {
                    entry.drag_shared.set_effect(DropEffect::NONE);
                    entry.drag_files.clear();
                }
                self.emit(view, None);
            }
            DragEvent::Drop {
                view,
                data,
                x,
                y,
                allowed,
                effect,
            } => {
                if !self.views.contains_key(&view) {
                    return;
                }
                if let Some(entry) = self.views.get_mut(&view) {
                    entry.cursor = PhysicalPosition::new(f64::from(x), f64::from(y));
                }
                let point = self.cursor_point(view);
                let actual = self.application.ui(view).drop_data(point, data, allowed);
                let _ = effect;
                if let Some(entry) = self.views.get_mut(&view) {
                    entry.drag_shared.set_effect(actual);
                    entry.drag_files.clear();
                }
                self.emit(view, None);
            }
        }
    }

    fn flush_pending_drop(&mut self, id: ViewId, files: Vec<PathBuf>) {
        if !self.views.contains_key(&id) {
            return;
        }
        let point = self.cursor_point(id);
        let effect = self.application.ui(id).drop_data(
            point,
            TransferData::from_files(files),
            DropEffect::ALL,
        );
        if let Some(entry) = self.views.get_mut(&id) {
            entry.drag_shared.set_effect(effect);
            entry.drag_files.clear();
        }
        self.emit(id, None);
    }

    fn handle_clipboard_event(&mut self, event: ClipboardEvent) {
        if let ClipboardEvent::Read { request, data } = &event
            && self
                .pending_paste
                .as_ref()
                .is_some_and(|(_, pending)| *pending == *request)
        {
            let (view, _) = self.pending_paste.take().expect("the pending paste exists");
            if self.views.contains_key(&view) {
                match data.as_ref() {
                    Some(data) => match data.paste_text() {
                        Ok(text) => {
                            self.application
                                .ui(view)
                                .paste_transfer(data)
                                .expect("validated clipboard data pastes");
                            self.emit(view, Some(UiEvent::Paste(text)));
                        }
                        Err(error) => {
                            self.emit(view, Some(UiEvent::PasteRejected(error)));
                        }
                    },
                    None => {
                        self.emit(
                            view,
                            Some(UiEvent::PasteRejected(spes_transfer::TransferError::NoText)),
                        );
                    }
                }
            }
        }
        self.application.clipboard(event, &mut self.context);
    }

    fn reset_window_cursor(&mut self, id: ViewId) {
        let Some(entry) = self.views.get_mut(&id) else {
            return;
        };
        let key = CursorKey::Icon(CursorIcon::Default);
        if entry.cursor_key.as_ref() != Some(&key) {
            entry.window.set_cursor(CursorIcon::Default);
            entry.cursor_key = Some(key);
        }
    }

    fn refresh_window_cursor(&mut self, event_loop: &ActiveEventLoop, id: ViewId) {
        let Some(entry) = self.views.get(&id) else {
            return;
        };
        if !entry.cursor_inside
            || entry.cursor_generation == {
                let ui = self.application.ui(id);
                (ui.generation(), ui.image_revision())
            }
        {
            return;
        }
        self.sync_window_cursor(event_loop, id);
    }

    fn sync_window_cursor(&mut self, event_loop: &ActiveEventLoop, id: ViewId) {
        if !self.views.contains_key(&id) {
            return;
        }
        if let Some(direction) = self.resize_direction(id) {
            let icon = CursorIcon::from(direction);
            let key = CursorKey::Icon(icon);
            let Some(entry) = self.views.get_mut(&id) else {
                return;
            };
            if entry.cursor_key.as_ref() != Some(&key) {
                entry.window.set_cursor(icon);
                entry.cursor_key = Some(key);
            }
            return;
        }
        let point = self.cursor_point(id);
        let request = self.application.ui(id).cursor_request_at(point);
        let generation = {
            let ui = self.application.ui(id);
            (ui.generation(), ui.image_revision())
        };
        let key = match request.image() {
            Some(image) => CursorKey::Custom {
                name: image.name().to_string(),
                image_revision: image.image_revision(),
                hotspot_x: image.hotspot_x(),
                hotspot_y: image.hotspot_y(),
            },
            None => CursorKey::Icon(input::cursor(request.icon_style())),
        };
        let Some(entry) = self.views.get_mut(&id) else {
            return;
        };
        entry.cursor_generation = generation;
        if entry.cursor_key.as_ref() == Some(&key) {
            return;
        }
        match request.image() {
            Some(image) => {
                let cached = entry
                    .custom_cursor
                    .as_ref()
                    .filter(|(cached_key, _)| *cached_key == key)
                    .map(|(_, cursor)| cursor.clone());
                let cursor = cached.unwrap_or_else(|| {
                    let data = image.data();
                    let width = u16::try_from(data.width())
                        .expect("the cursor image width fits in 16 bits");
                    let height = u16::try_from(data.height())
                        .expect("the cursor image height fits in 16 bits");
                    let source = CustomCursor::from_rgba(
                        data.pixels().to_vec(),
                        width,
                        height,
                        image.hotspot_x(),
                        image.hotspot_y(),
                    )
                    .expect("the cursor image dimensions and hotspot are valid");
                    let cursor: Cursor = event_loop.create_custom_cursor(source).into();
                    entry.custom_cursor = Some((key.clone(), cursor.clone()));
                    cursor
                });
                entry.window.set_cursor(cursor);
            }
            None => {
                entry.window.set_cursor(input::cursor(request.icon_style()));
            }
        }
        entry.cursor_key = Some(key);
    }

    fn resize_direction(&self, id: ViewId) -> Option<ResizeDirection> {
        let entry = self.views.get(&id)?;
        if entry.chrome.decorations || !entry.constraints.resizable {
            return None;
        }
        let size = entry.window.inner_size();
        if size.width == 0 || size.height == 0 {
            return None;
        }
        let width = f64::from(size.width);
        let height = f64::from(size.height);
        let x = entry.cursor.x;
        let y = entry.cursor.y;
        if x < 0.0 || y < 0.0 || x > width || y > height {
            return None;
        }
        let margin = 6.0 * entry.window.scale_factor();
        let west = x < margin;
        let east = x > width - margin;
        let north = y < margin;
        let south = y > height - margin;
        match (north, south, west, east) {
            (true, _, true, _) => Some(ResizeDirection::NorthWest),
            (true, _, _, true) => Some(ResizeDirection::NorthEast),
            (_, true, true, _) => Some(ResizeDirection::SouthWest),
            (_, true, _, true) => Some(ResizeDirection::SouthEast),
            (true, _, _, _) => Some(ResizeDirection::North),
            (_, true, _, _) => Some(ResizeDirection::South),
            (_, _, true, _) => Some(ResizeDirection::West),
            (_, _, _, true) => Some(ResizeDirection::East),
            _ => None,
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
        self.apply_renderer_diagnostics();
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
            RuntimeEvent::ResizeWindow {
                view,
                width,
                height,
            } => {
                if let Some(entry) = self.views.get(&view) {
                    let (width, height) = entry.constraints.clamp(width as f32, height as f32);
                    let _ = entry
                        .window
                        .request_inner_size(LogicalSize::new(f64::from(width), f64::from(height)));
                }
            }
            RuntimeEvent::SetWindowChrome { view, chrome } => {
                let Some(entry) = self.views.get_mut(&view) else {
                    return;
                };
                entry.chrome = chrome.clone();
                chrome::apply_chrome(&entry.window, &chrome);
                let scheme = chrome::effective_scheme(chrome.theme, &entry.window);
                self.application.ui(view).set_color_scheme(scheme);
                self.emit(view, None);
            }
            RuntimeEvent::SetLocale { view, locale } => {
                if self.application.ui(view).set_locale(locale) {
                    self.emit(view, None);
                }
            }
            RuntimeEvent::SetHighContrast {
                view,
                high_contrast,
            } => {
                if self.application.ui(view).set_high_contrast(high_contrast) {
                    self.emit(view, None);
                }
            }
            RuntimeEvent::SetFullscreen { view, fullscreen } => {
                self.apply_fullscreen(view, fullscreen);
            }
            RuntimeEvent::ToggleFullscreen { view } => {
                let Some(entry) = self.views.get(&view) else {
                    return;
                };
                let fullscreen = entry.window.fullscreen().is_none();
                self.apply_fullscreen(view, fullscreen);
            }
            RuntimeEvent::SetWindowTitle { view, title } => {
                if let Some(entry) = self.views.get_mut(&view) {
                    entry.title_override = Some(title.clone());
                    entry.window.set_title(&title);
                    entry.title = title;
                }
                self.sync_window_status(view);
            }
            RuntimeEvent::SetWindowIcon { view, icon } => {
                if let Some(entry) = self.views.get_mut(&view) {
                    entry.icon_override = Some(icon.clone());
                    entry
                        .window
                        .set_window_icon(icon.as_ref().map(chrome::window_icon));
                    entry.icon = icon;
                }
                self.sync_window_status(view);
            }
            RuntimeEvent::RequestFileDialog {
                request,
                view,
                options,
            } => {
                let window = self
                    .views
                    .get(&view)
                    .map(|entry| Arc::clone(&entry.window))
                    .unwrap_or_else(|| panic!("the file dialog parent view {view:?} exists"));
                system::spawn_file_dialog(request, view, options, Some(window), self.proxy.clone());
            }
            RuntimeEvent::RequestMessageDialog {
                request,
                view,
                options,
            } => {
                let window = self
                    .views
                    .get(&view)
                    .map(|entry| Arc::clone(&entry.window))
                    .unwrap_or_else(|| panic!("the message dialog parent view {view:?} exists"));
                system::spawn_message_dialog(
                    request,
                    view,
                    options,
                    Some(window),
                    self.proxy.clone(),
                );
            }
            RuntimeEvent::RequestNotification {
                request,
                view,
                options,
            } => {
                assert!(
                    self.views.contains_key(&view),
                    "the notification view {view:?} exists"
                );
                notification::show(request, view, options, self.proxy.clone());
            }
            RuntimeEvent::RequestTaskbar {
                request,
                view,
                operation,
            } => {
                let window = self
                    .views
                    .get(&view)
                    .map(|entry| Arc::clone(&entry.window))
                    .unwrap_or_else(|| panic!("the taskbar view {view:?} exists"));
                let result = taskbar::apply(Some(window.as_ref()), &operation);
                self.context
                    .send(RuntimeEvent::System(SystemEvent::Taskbar {
                        request,
                        view,
                        operation,
                        result,
                    }));
            }
            RuntimeEvent::RequestAttention { view, attention } => {
                let Some(entry) = self.views.get(&view) else {
                    return;
                };
                entry.window.request_user_attention(attention.winit());
            }
            RuntimeEvent::RequestOpenUrl { request, view, url } => {
                assert!(
                    self.views.contains_key(&view),
                    "the external operation view {view:?} exists"
                );
                system::spawn_external(
                    request,
                    view,
                    system::ExternalOperation::OpenUrl(url),
                    self.proxy.clone(),
                );
            }
            RuntimeEvent::RequestOpenPath {
                request,
                view,
                path,
            } => {
                assert!(
                    self.views.contains_key(&view),
                    "the external operation view {view:?} exists"
                );
                system::spawn_external(
                    request,
                    view,
                    system::ExternalOperation::OpenPath(path),
                    self.proxy.clone(),
                );
            }
            RuntimeEvent::RequestRevealPath {
                request,
                view,
                path,
            } => {
                assert!(
                    self.views.contains_key(&view),
                    "the external operation view {view:?} exists"
                );
                system::spawn_external(
                    request,
                    view,
                    system::ExternalOperation::RevealPath(path),
                    self.proxy.clone(),
                );
            }
            RuntimeEvent::System(event) => {
                let view = event.view();
                self.application.system(event, &mut self.context);
                if self.views.contains_key(&view) {
                    self.application.ui(view).update();
                    if self.sync_window_metadata(view) {
                        self.sync_window_status(view);
                    }
                    if let Some(entry) = self.views.get(&view) {
                        entry.window.request_redraw();
                    }
                }
            }
            RuntimeEvent::RequestRedraw(view) => {
                if let Some(entry) = self.views.get(&view) {
                    entry.window.request_redraw();
                }
            }
            RuntimeEvent::Clipboard(event) => self.handle_clipboard_event(event),
            RuntimeEvent::RequestCapture(view) => {
                if self.views.contains_key(&view) {
                    if !self.diagnostics.enabled {
                        self.diagnostics = RenderDiagnosticsConfig {
                            enabled: true,
                            markers: false,
                        };
                        self.apply_renderer_diagnostics();
                    }
                    if let Some(renderer) = self.renderer.as_mut() {
                        renderer.request_capture();
                    }
                    if let Some(entry) = self.views.get(&view) {
                        entry.window.request_redraw();
                    }
                }
            }
            RuntimeEvent::SetDiagnostics(config) => {
                self.diagnostics = config;
                self.apply_renderer_diagnostics();
                self.sync_diagnostic_markers();
                self.request_all_redraw();
            }
            RuntimeEvent::Menu(event) => {
                if let Some(action) = self.shell.action_for(&event.id.0) {
                    self.invoke_shell_action(action);
                }
            }
            RuntimeEvent::Tray(event) => {
                if let Some(on_click) = self.shell.tray_click_action(&event) {
                    match on_click {
                        Some(action) => self.invoke_shell_action(action),
                        None => {
                            if let Some(id) = self.active_view()
                                && let Some(entry) = self.views.get(&id)
                            {
                                entry.window.focus_window();
                            }
                        }
                    }
                }
            }
            RuntimeEvent::SetTray(options) => {
                let id = self
                    .active_view()
                    .expect("a window exists for the tray menu");
                let resolved = options.menu.as_ref().map(|name| {
                    self.application
                        .ui(id)
                        .menu_state(name)
                        .unwrap_or_else(|| panic!("the tray menu {name:?} is defined"))
                });
                let ui = self.application.ui(id);
                self.shell.set_tray(ui, options, resolved.as_ref());
                self.sync_shell();
            }
            RuntimeEvent::Drag(event) => self.handle_drag_event(event),
            RuntimeEvent::SpellChecked {
                view,
                node,
                revision,
                issues,
            } => {
                if self
                    .application
                    .ui(view)
                    .apply_spell_issues(node, revision, issues)
                {
                    self.emit(view, None);
                }
            }
            #[cfg(feature = "automation")]
            RuntimeEvent::RequestWindowClose(view) => self.request_close(event_loop, view),
            #[cfg(feature = "automation")]
            RuntimeEvent::InjectSurfaceFault { view, fault } => {
                if let Some(entry) = self.views.get_mut(&view) {
                    entry.injected_surface = fault;
                    entry.window.request_redraw();
                }
            }
            RuntimeEvent::Exit => event_loop.exit(),
            RuntimeEvent::Wake => {
                let ids: Vec<ViewId> = self.views.keys().copied().collect();
                for id in ids {
                    self.application.ui(id).update();
                    self.sync_ime(id);
                    self.sync_accessibility(id);
                    if self.views.contains_key(&id) && self.sync_window_metadata(id) {
                        self.sync_window_status(id);
                    }
                    if let Some(entry) = self.views.get(&id) {
                        entry.window.request_redraw();
                    }
                }
                self.sync_shell();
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
            WindowEvent::CloseRequested => self.request_close(event_loop, id),
            WindowEvent::Resized(size) => {
                if size.width > 0 && size.height > 0 {
                    let scale = window.scale_factor() as f32;
                    self.sync_viewport(id, scale);
                    self.sync_monitor(id);
                    if let Some(entry) = self.views.get_mut(&id) {
                        update_windowed_state(entry);
                    }
                    self.sync_accessibility(id);
                    self.sync_window_status(id);
                    window.request_redraw();
                }
            }
            WindowEvent::ScaleFactorChanged { scale_factor, .. } => {
                self.sync_viewport(id, scale_factor as f32);
                self.sync_monitor(id);
                self.sync_surface_display(id);
                if let Some(entry) = self.views.get_mut(&id) {
                    update_windowed_state(entry);
                }
                let point = self.cursor_point(id);
                let modifiers = self
                    .views
                    .get(&id)
                    .map_or_else(ModifiersState::empty, |entry| entry.modifiers);
                let produced = self.application.ui(id).pointer_event(
                    PointerEvent::mouse(PointerPhase::Moved, point)
                        .with_modifiers(input::modifiers(modifiers)),
                );
                self.emit_many(id, produced);
                self.sync_window_status(id);
                window.request_redraw();
            }
            WindowEvent::Moved(_) => {
                self.sync_monitor(id);
                self.sync_surface_display(id);
                if let Some(entry) = self.views.get_mut(&id) {
                    update_windowed_state(entry);
                }
                self.sync_window_status(id);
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
            WindowEvent::RedrawRequested => {
                self.render(window_id);
                self.refresh_window_cursor(event_loop, id);
            }
            WindowEvent::CursorEntered { .. } => {
                if let Some(entry) = self.views.get_mut(&id) {
                    entry.cursor_inside = true;
                }
            }
            WindowEvent::CursorMoved { position, .. } => {
                if let Some(entry) = self.views.get_mut(&id) {
                    entry.cursor = position;
                    entry.cursor_inside = true;
                }
                let drag_point = self.cursor_point(id);
                let drag_trigger = self
                    .views
                    .get(&id)
                    .and_then(|entry| entry.pending_drag.as_ref())
                    .is_some_and(|pending| {
                        let dx = drag_point.x - pending.origin.x;
                        let dy = drag_point.y - pending.origin.y;
                        dx * dx + dy * dy >= 16.0
                    });
                if drag_trigger {
                    if let Some(pending) = self
                        .views
                        .get_mut(&id)
                        .and_then(|entry| entry.pending_drag.take())
                    {
                        let effect = drag_source::start_drag(&window, &pending.data);
                        let produced = self.application.ui(id).pointer_event(PointerEvent::mouse(
                            PointerPhase::Cancelled,
                            drag_point,
                        ));
                        self.emit_many(id, produced);
                        self.emit(
                            id,
                            Some(UiEvent::DragEnded {
                                target: pending.target,
                                effect,
                            }),
                        );
                    }
                    return;
                }
                let point = self.cursor_point(id);
                let modifiers = self
                    .views
                    .get(&id)
                    .map_or_else(ModifiersState::empty, |entry| entry.modifiers);
                let produced = self.application.ui(id).pointer_event(
                    PointerEvent::mouse(PointerPhase::Moved, point)
                        .with_modifiers(input::modifiers(modifiers)),
                );
                self.emit_many(id, produced);
                self.sync_window_cursor(event_loop, id);
            }
            WindowEvent::CursorLeft { .. } => {
                self.application.ui(id).pointer_leave();
                if let Some(entry) = self.views.get_mut(&id) {
                    entry.cursor_inside = false;
                }
                self.reset_window_cursor(id);
                self.emit(id, None);
            }
            WindowEvent::MouseWheel { delta, phase, .. } => {
                let scale = self.application.ui(id).scale();
                let cursor = self.cursor_point(id);
                let input = input::scroll(delta, phase, scale);
                self.application.ui(id).scroll(cursor, input);
                self.emit(id, None);
            }
            WindowEvent::MouseInput { state, button, .. } => {
                let cursor = self.cursor_point(id);
                if button == MouseButton::Right {
                    if state == ElementState::Pressed
                        && self.application.ui(id).open_context_menu(cursor)
                    {
                        self.emit(id, None);
                    }
                    return;
                }
                if button != MouseButton::Left {
                    return;
                }
                if let Some(entry) = self.views.get_mut(&id) {
                    entry.pending_drag = None;
                }
                if state == ElementState::Pressed && !self.application.ui(id).menu_open() {
                    if let Some(direction) = self.resize_direction(id) {
                        window
                            .drag_resize_window(direction)
                            .expect("the window starts a resize");
                        return;
                    }
                    match self.application.ui(id).window_action_at(cursor) {
                        WindowAction::None | WindowAction::NoDrag => {}
                        WindowAction::Drag => {
                            let now = Instant::now();
                            let double = self
                                .views
                                .get(&id)
                                .and_then(|entry| entry.last_title_click)
                                .is_some_and(|last| {
                                    now.duration_since(last) <= Duration::from_millis(400)
                                });
                            if double {
                                if let Some(entry) = self.views.get_mut(&id) {
                                    entry.last_title_click = None;
                                }
                                window.set_maximized(!window.is_maximized());
                            } else {
                                if let Some(entry) = self.views.get_mut(&id) {
                                    entry.last_title_click = Some(now);
                                }
                                window.drag_window().expect("the window starts a drag");
                            }
                            return;
                        }
                        WindowAction::Minimize => {
                            window.set_minimized(true);
                            return;
                        }
                        WindowAction::Maximize => {
                            window.set_maximized(true);
                            return;
                        }
                        WindowAction::ToggleMaximize => {
                            window.set_maximized(!window.is_maximized());
                            return;
                        }
                        WindowAction::ToggleFullscreen => {
                            let fullscreen = window.fullscreen().is_none();
                            self.apply_fullscreen(id, fullscreen);
                            return;
                        }
                        WindowAction::Close => {
                            self.request_close(event_loop, id);
                            return;
                        }
                    }
                }
                let phase = match state {
                    ElementState::Pressed => PointerPhase::Started,
                    ElementState::Released => PointerPhase::Ended,
                };
                if state == ElementState::Pressed
                    && !self.application.ui(id).menu_open()
                    && let Some((target, data)) = self.application.ui(id).drag_source_at(cursor)
                    && let Some(entry) = self.views.get_mut(&id)
                {
                    entry.pending_drag = Some(PendingDrag {
                        origin: cursor,
                        target,
                        data,
                    });
                }
                let modifiers = self
                    .views
                    .get(&id)
                    .map_or_else(ModifiersState::empty, |entry| entry.modifiers);
                let produced = self.application.ui(id).pointer_event(
                    PointerEvent::mouse(phase, cursor).with_modifiers(input::modifiers(modifiers)),
                );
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
                                entry.last_frame = std::time::Instant::now();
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
            WindowEvent::DroppedFile(path) => {
                if let Some(entry) = self.views.get_mut(&id) {
                    entry.pending_drop.get_or_insert_with(Vec::new).push(path);
                }
            }
            WindowEvent::HoveredFile(path) => {
                if let Some(entry) = self.views.get_mut(&id) {
                    entry.drag_files.push(path);
                }
                let files = self
                    .views
                    .get(&id)
                    .map_or_else(Vec::new, |entry| entry.drag_files.clone());
                let cursor = self.cursor_point(id);
                let data = TransferData::from_files(files);
                let effect = self
                    .application
                    .ui(id)
                    .drag_hover(cursor, &data, DropEffect::ALL);
                if let Some(entry) = self.views.get_mut(&id) {
                    entry.drag_shared.set_effect(effect);
                }
                self.emit(id, None);
            }
            WindowEvent::HoveredFileCancelled => {
                self.application.ui(id).drag_leave();
                if let Some(entry) = self.views.get_mut(&id) {
                    entry.drag_files.clear();
                    entry.drag_shared.set_effect(DropEffect::NONE);
                }
                self.emit(id, None);
            }
            WindowEvent::ThemeChanged(theme) => {
                let system = self
                    .views
                    .get(&id)
                    .is_some_and(|entry| entry.chrome.theme == ThemePreference::System);
                if system {
                    let scheme = chrome::scheme_from_theme(theme);
                    self.application.ui(id).set_color_scheme(scheme);
                    self.emit(id, None);
                }
            }
            WindowEvent::Focused(false) => {
                if let Some(entry) = self.views.get_mut(&id) {
                    entry.modifiers = ModifiersState::empty();
                    entry.primary_touch = None;
                    entry.alt_armed = false;
                    entry.pending_drag = None;
                    entry.cursor_inside = false;
                    entry.window.set_cursor(CursorIcon::Default);
                    entry.cursor_key = Some(CursorKey::Icon(CursorIcon::Default));
                }
                self.application.ui(id).window_blur();
                if self.application.ui(id).menu_open() {
                    self.application.ui(id).close_menu();
                }
                self.emit(id, None);
                self.sync_window_status(id);
            }
            WindowEvent::Focused(true) => {
                if let Some(entry) = self.views.get_mut(&id) {
                    entry.ime_allowed = false;
                    entry.window.request_user_attention(None);
                }
                if self.active_view != Some(id) {
                    self.active_view = Some(id);
                    self.shell.invalidate();
                }
                let reduce_motion = motion::system_reduce_motion();
                self.sync_motion_preference(id, reduce_motion);
                let high_contrast = contrast::system_high_contrast();
                self.application.ui(id).set_high_contrast(high_contrast);
                self.sync_monitor(id);
                self.sync_surface_display(id);
                self.sync_ime(id);
                self.sync_shell();
                self.sync_window_status(id);
            }
            _ => {}
        }
    }

    fn about_to_wait(&mut self, event_loop: &ActiveEventLoop) {
        let now = Instant::now();
        let ids: Vec<ViewId> = self.views.keys().copied().collect();
        let drops: Vec<(ViewId, Vec<PathBuf>)> = ids
            .iter()
            .filter_map(|id| {
                self.views
                    .get_mut(id)
                    .and_then(|entry| entry.pending_drop.take())
                    .map(|files| (*id, files))
            })
            .collect();
        for (id, files) in drops {
            self.flush_pending_drop(id, files);
        }
        let mut deadlines = Vec::new();
        for id in ids {
            let (animating, timer_wait) = {
                let ui = self.application.ui(id);
                (ui.is_animating(), ui.next_timer_deadline())
            };
            let Some(entry) = self.views.get_mut(&id) else {
                continue;
            };
            if entry.occluded || !animating {
                entry.pacer.cancel();
                if !entry.occluded
                    && let Some(wait) = timer_wait
                {
                    let deadline = entry.last_frame + Duration::from_secs_f64(wait.max(0.0));
                    if deadline <= now {
                        entry.window.request_redraw();
                    } else {
                        deadlines.push(Some(deadline));
                    }
                }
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
            if let Some(wait) = timer_wait {
                let deadline = entry.last_frame + Duration::from_secs_f64(wait.max(0.0));
                if deadline <= now {
                    entry.window.request_redraw();
                } else {
                    deadlines.push(Some(deadline));
                }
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
