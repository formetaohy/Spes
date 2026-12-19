use crate::clipboard::Clipboard;
use crate::system::{
    FileDialogOptions, MessageDialogOptions, NotificationOptions, SystemRequestId, TaskbarBadge,
    TaskbarOperation, TaskbarProgress, validate_url,
};
use crate::{AttentionRequest, RuntimeEvent, ViewId, WindowChrome, WindowOptions};
use spes_image::ImageData;
use spes_locale::Locale;
use spes_render::RenderDiagnosticsConfig;
use std::path::PathBuf;
use std::sync::Arc;
use std::sync::atomic::{AtomicU64, Ordering};
use winit::event_loop::EventLoopProxy;

#[derive(Clone)]
pub struct RuntimeContext {
    clipboard: Clipboard,
    proxy: Option<EventLoopProxy<RuntimeEvent>>,
    next_system_request: Arc<AtomicU64>,
}

impl Default for RuntimeContext {
    fn default() -> Self {
        Self::new()
    }
}

impl RuntimeContext {
    pub fn new() -> Self {
        Self {
            clipboard: Clipboard::new(),
            proxy: None,
            next_system_request: Arc::new(AtomicU64::new(1)),
        }
    }

    pub(crate) fn attach(&mut self, proxy: EventLoopProxy<RuntimeEvent>) {
        self.clipboard.attach(proxy.clone());
        self.proxy = Some(proxy);
    }

    pub fn clipboard(&mut self) -> &mut Clipboard {
        &mut self.clipboard
    }

    fn proxy(&self, message: &str) -> &EventLoopProxy<RuntimeEvent> {
        self.proxy
            .as_ref()
            .unwrap_or_else(|| panic!("the runtime context belongs to an event loop: {message}"))
    }

    pub(crate) fn allocate_system_request(&self) -> SystemRequestId {
        SystemRequestId::from_raw(self.next_system_request.fetch_add(1, Ordering::Relaxed))
    }

    pub fn send(&self, event: RuntimeEvent) {
        if self.proxy("runtime events").send_event(event).is_err() {
            panic!("the event loop accepts runtime events");
        }
    }

    pub fn open_window(&self, options: WindowOptions) {
        self.send(RuntimeEvent::OpenWindow(options));
    }

    pub fn close_window(&self, view: ViewId) {
        self.send(RuntimeEvent::CloseWindow(view));
    }

    pub fn resize_window(&self, view: ViewId, width: u32, height: u32) {
        assert!(
            width > 0 && height > 0,
            "a window resize has a non-zero logical size"
        );
        self.send(RuntimeEvent::ResizeWindow {
            view,
            width,
            height,
        });
    }

    pub fn set_chrome(&self, view: ViewId, chrome: WindowChrome) {
        self.send(RuntimeEvent::SetWindowChrome { view, chrome });
    }

    pub fn set_locale(&self, view: ViewId, locale: Locale) {
        self.send(RuntimeEvent::SetLocale { view, locale });
    }

    pub fn set_high_contrast(&self, view: ViewId, high_contrast: bool) {
        self.send(RuntimeEvent::SetHighContrast {
            view,
            high_contrast,
        });
    }

    pub fn set_fullscreen(&self, view: ViewId, fullscreen: bool) {
        self.send(RuntimeEvent::SetFullscreen { view, fullscreen });
    }

    pub fn toggle_fullscreen(&self, view: ViewId) {
        self.send(RuntimeEvent::ToggleFullscreen { view });
    }

    pub fn set_window_title(&self, view: ViewId, title: impl Into<String>) {
        self.send(RuntimeEvent::SetWindowTitle {
            view,
            title: title.into(),
        });
    }

    pub fn set_window_icon(&self, view: ViewId, icon: Option<ImageData>) {
        self.send(RuntimeEvent::SetWindowIcon { view, icon });
    }

    pub fn open_file_dialog(&self, view: ViewId, options: FileDialogOptions) -> SystemRequestId {
        let request = self.allocate_system_request();
        self.send(RuntimeEvent::RequestFileDialog {
            request,
            view,
            options,
        });
        request
    }

    pub fn show_message_dialog(
        &self,
        view: ViewId,
        options: MessageDialogOptions,
    ) -> SystemRequestId {
        let request = self.allocate_system_request();
        self.send(RuntimeEvent::RequestMessageDialog {
            request,
            view,
            options,
        });
        request
    }

    pub fn show_notification(&self, view: ViewId, options: NotificationOptions) -> SystemRequestId {
        let request = self.allocate_system_request();
        self.send(RuntimeEvent::RequestNotification {
            request,
            view,
            options,
        });
        request
    }

    fn set_taskbar_operation(&self, view: ViewId, operation: TaskbarOperation) -> SystemRequestId {
        let request = self.allocate_system_request();
        self.send(RuntimeEvent::RequestTaskbar {
            request,
            view,
            operation,
        });
        request
    }

    pub fn set_taskbar_progress(&self, view: ViewId, progress: TaskbarProgress) -> SystemRequestId {
        progress.validate();
        self.set_taskbar_operation(view, TaskbarOperation::Progress(progress))
    }

    pub fn clear_taskbar_progress(&self, view: ViewId) -> SystemRequestId {
        self.set_taskbar_progress(view, TaskbarProgress::None)
    }

    pub fn set_taskbar_badge(&self, view: ViewId, badge: Option<TaskbarBadge>) -> SystemRequestId {
        self.set_taskbar_operation(view, TaskbarOperation::Badge(badge))
    }

    pub fn add_recent_document(&self, view: ViewId, path: impl Into<PathBuf>) -> SystemRequestId {
        let path = path.into();
        assert!(
            !path.as_os_str().is_empty(),
            "a recent document path is not empty"
        );
        self.set_taskbar_operation(view, TaskbarOperation::RecentDocument(path))
    }

    pub fn request_attention(&self, view: ViewId, attention: AttentionRequest) {
        self.send(RuntimeEvent::RequestAttention { view, attention });
    }

    pub fn open_url(&self, view: ViewId, url: &str) -> SystemRequestId {
        let url = validate_url(url);
        let request = self.allocate_system_request();
        self.send(RuntimeEvent::RequestOpenUrl { request, view, url });
        request
    }

    pub fn open_path(&self, view: ViewId, path: impl Into<PathBuf>) -> SystemRequestId {
        let path = path.into();
        assert!(!path.as_os_str().is_empty(), "an opened path is not empty");
        let request = self.allocate_system_request();
        self.send(RuntimeEvent::RequestOpenPath {
            request,
            view,
            path,
        });
        request
    }

    pub fn reveal_path(&self, view: ViewId, path: impl Into<PathBuf>) -> SystemRequestId {
        let path = path.into();
        assert!(!path.as_os_str().is_empty(), "a revealed path is not empty");
        let request = self.allocate_system_request();
        self.send(RuntimeEvent::RequestRevealPath {
            request,
            view,
            path,
        });
        request
    }

    pub fn request_redraw(&self, view: ViewId) {
        self.send(RuntimeEvent::RequestRedraw(view));
    }

    pub fn request_capture(&self, view: ViewId) {
        self.send(RuntimeEvent::RequestCapture(view));
    }

    pub fn set_diagnostics(&self, config: RenderDiagnosticsConfig) {
        self.send(RuntimeEvent::SetDiagnostics(config));
    }

    pub fn set_tray(&self, options: crate::TrayOptions) {
        self.send(RuntimeEvent::SetTray(options));
    }

    pub fn exit(&self) {
        self.send(RuntimeEvent::Exit);
    }
}
