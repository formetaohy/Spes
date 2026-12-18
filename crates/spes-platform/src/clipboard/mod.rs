use crate::{RuntimeEvent, ViewId, WindowChrome, WindowOptions};
use spes_render::RenderDiagnosticsConfig;
use spes_transfer::{
    TransferData, TransferError, TransferFormats, TransferImage, html_to_markdown,
};
use std::io::Cursor;
use std::sync::atomic::{AtomicU64, Ordering};
#[cfg(not(target_os = "linux"))]
use std::sync::mpsc::RecvTimeoutError;
use std::sync::mpsc::{Receiver, Sender, channel};
use std::sync::{Arc, Mutex};
#[cfg(not(target_os = "linux"))]
use std::time::Duration;
use winit::event_loop::EventLoopProxy;

#[cfg(target_os = "linux")]
mod linux;
#[cfg(target_os = "macos")]
mod macos;
#[cfg(target_os = "windows")]
pub(crate) mod windows;

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub struct ClipboardRequestId(u64);

#[derive(Clone, Debug, PartialEq)]
pub enum ClipboardEvent {
    Changed,
    Read {
        request: ClipboardRequestId,
        data: Option<TransferData>,
    },
    Formats {
        request: ClipboardRequestId,
        formats: TransferFormats,
    },
}

enum ClipboardCommand {
    Write(TransferData),
    Read {
        request: ClipboardRequestId,
        formats: TransferFormats,
    },
    Formats(ClipboardRequestId),
    Watch,
    #[cfg(target_os = "linux")]
    NativeChange,
}

#[derive(Clone)]
pub struct Clipboard {
    sender: Sender<ClipboardCommand>,
    next_request: Arc<AtomicU64>,
    notifier: Arc<Mutex<Option<EventLoopProxy<RuntimeEvent>>>>,
}

impl Default for Clipboard {
    fn default() -> Self {
        Self::new()
    }
}

impl Clipboard {
    pub fn new() -> Self {
        let (sender, receiver) = channel();
        let notifier = Arc::new(Mutex::new(None));
        let worker_notifier = Arc::clone(&notifier);
        let worker_sender = sender.clone();
        std::thread::Builder::new()
            .name("spes-clipboard".to_string())
            .spawn(move || clipboard_worker(receiver, worker_sender, worker_notifier))
            .expect("the clipboard worker starts");
        Self {
            sender,
            next_request: Arc::new(AtomicU64::new(1)),
            notifier,
        }
    }

    pub(crate) fn attach(&self, proxy: EventLoopProxy<RuntimeEvent>) {
        *self
            .notifier
            .lock()
            .expect("the clipboard notifier is not poisoned") = Some(proxy);
    }

    pub fn write(&self, data: TransferData) -> Result<(), TransferError> {
        data.validate()?;
        self.send(ClipboardCommand::Write(data));
        Ok(())
    }

    pub fn read(&self, formats: TransferFormats) -> ClipboardRequestId {
        assert!(
            !formats.is_empty(),
            "a clipboard read requests at least one format"
        );
        let id = ClipboardRequestId(self.next_request.fetch_add(1, Ordering::Relaxed));
        self.send(ClipboardCommand::Read {
            request: id,
            formats,
        });
        id
    }

    pub fn read_all(&self) -> ClipboardRequestId {
        self.read(TransferFormats::ALL)
    }

    pub fn query_formats(&self) -> ClipboardRequestId {
        let id = ClipboardRequestId(self.next_request.fetch_add(1, Ordering::Relaxed));
        self.send(ClipboardCommand::Formats(id));
        id
    }

    pub fn watch(&self) {
        self.send(ClipboardCommand::Watch);
    }

    fn send(&self, command: ClipboardCommand) {
        if self.sender.send(command).is_err() {
            panic!("the clipboard worker is running");
        }
    }
}

fn clipboard_worker(
    receiver: Receiver<ClipboardCommand>,
    _sender: Sender<ClipboardCommand>,
    notifier: Arc<Mutex<Option<EventLoopProxy<RuntimeEvent>>>>,
) {
    let mut clipboard: Option<arboard::Clipboard> = None;
    let mut monitoring = false;
    let mut last_token: Option<u64> = None;
    #[cfg(target_os = "linux")]
    let mut watcher_started = false;
    loop {
        #[cfg(not(target_os = "linux"))]
        let command = if monitoring {
            match receiver.recv_timeout(Duration::from_millis(250)) {
                Ok(command) => Some(command),
                Err(RecvTimeoutError::Timeout) => {
                    let token = change_token(ensure_clipboard(&mut clipboard));
                    if token != last_token {
                        if last_token.is_some() {
                            notify(&notifier, ClipboardEvent::Changed);
                        }
                        last_token = token;
                    }
                    None
                }
                Err(RecvTimeoutError::Disconnected) => break,
            }
        } else {
            match receiver.recv() {
                Ok(command) => Some(command),
                Err(_) => break,
            }
        };
        #[cfg(target_os = "linux")]
        let command = match receiver.recv() {
            Ok(command) => Some(command),
            Err(_) => break,
        };
        let Some(command) = command else {
            continue;
        };
        match command {
            ClipboardCommand::Write(data) => {
                let clipboard = ensure_clipboard(&mut clipboard);
                write_transfer(clipboard, &data);
                if monitoring {
                    last_token = change_token(clipboard);
                }
            }
            ClipboardCommand::Read { request, formats } => {
                let clipboard = ensure_clipboard(&mut clipboard);
                let data = read_transfer(clipboard, formats);
                notify(&notifier, ClipboardEvent::Read { request, data });
            }
            ClipboardCommand::Formats(request) => {
                let clipboard = ensure_clipboard(&mut clipboard);
                let formats = probe_formats(clipboard);
                notify(&notifier, ClipboardEvent::Formats { request, formats });
            }
            ClipboardCommand::Watch => {
                monitoring = true;
                last_token = change_token(ensure_clipboard(&mut clipboard));
                #[cfg(target_os = "linux")]
                if !watcher_started {
                    watcher_started = true;
                    linux::spawn_watcher(_sender.clone());
                }
            }
            #[cfg(target_os = "linux")]
            ClipboardCommand::NativeChange => {
                if monitoring {
                    let clipboard = ensure_clipboard(&mut clipboard);
                    let token = change_token(clipboard);
                    if token != last_token {
                        if last_token.is_some() {
                            notify(&notifier, ClipboardEvent::Changed);
                        }
                        last_token = token;
                    }
                }
            }
        }
    }
}

fn ensure_clipboard(clipboard: &mut Option<arboard::Clipboard>) -> &mut arboard::Clipboard {
    clipboard.get_or_insert_with(|| {
        arboard::Clipboard::new().expect("the system clipboard is available")
    })
}

pub(crate) fn available() -> bool {
    #[cfg(target_os = "windows")]
    {
        let opened = unsafe { windows_sys::Win32::System::DataExchange::OpenClipboard(0) } != 0;
        if opened {
            unsafe {
                let _ = windows_sys::Win32::System::DataExchange::CloseClipboard();
            }
        }
        opened
    }
    #[cfg(not(target_os = "windows"))]
    {
        true
    }
}

fn notify(notifier: &Arc<Mutex<Option<EventLoopProxy<RuntimeEvent>>>>, event: ClipboardEvent) {
    if let Some(proxy) = notifier
        .lock()
        .expect("the clipboard notifier is not poisoned")
        .as_ref()
        && proxy.send_event(RuntimeEvent::Clipboard(event)).is_err()
    {
        panic!("the event loop accepts clipboard events");
    }
}

#[cfg(target_os = "macos")]
fn read_image(_clipboard: &mut arboard::Clipboard) -> Option<TransferImage> {
    macos::read_image()
}

#[cfg(not(target_os = "macos"))]
fn read_image(clipboard: &mut arboard::Clipboard) -> Option<TransferImage> {
    match clipboard.get_image() {
        Ok(image) => {
            let width = u32::try_from(image.width).expect("the clipboard image width fits in u32");
            let height =
                u32::try_from(image.height).expect("the clipboard image height fits in u32");
            Some(TransferImage::from_rgba(
                width,
                height,
                image.bytes.into_owned(),
            ))
        }
        Err(arboard::Error::ContentNotAvailable | arboard::Error::ConversionFailure) => None,
        Err(error) => panic!("the system clipboard image is readable: {error}"),
    }
}

#[cfg(target_os = "windows")]
fn read_rtf() -> Option<String> {
    windows::read_rtf()
}

#[cfg(target_os = "macos")]
fn read_rtf() -> Option<String> {
    macos::read_rtf()
}

#[cfg(target_os = "linux")]
fn read_rtf() -> Option<String> {
    linux::read_rtf()
}

#[cfg(not(any(target_os = "windows", target_os = "macos", target_os = "linux")))]
fn read_rtf() -> Option<String> {
    None
}

fn probe_formats(clipboard: &mut arboard::Clipboard) -> TransferFormats {
    let mut formats = TransferFormats::NONE;
    match clipboard.get_text() {
        Ok(_) => formats |= TransferFormats::TEXT,
        Err(arboard::Error::ContentNotAvailable) => {}
        Err(error) => panic!("the system clipboard text is readable: {error}"),
    }
    match clipboard.get().html() {
        Ok(_) => formats |= TransferFormats::HTML,
        Err(arboard::Error::ContentNotAvailable) => {}
        Err(error) => panic!("the system clipboard HTML is readable: {error}"),
    }
    if read_rtf().is_some() {
        formats |= TransferFormats::RTF;
    }
    match clipboard.get().file_list() {
        Ok(files) if !files.is_empty() => formats |= TransferFormats::FILES,
        Ok(_) | Err(arboard::Error::ContentNotAvailable) => {}
        Err(error) => panic!("the system clipboard file list is readable: {error}"),
    }
    if read_image(clipboard).is_some() {
        formats |= TransferFormats::IMAGE;
    }
    formats
}

fn read_transfer(
    clipboard: &mut arboard::Clipboard,
    formats: TransferFormats,
) -> Option<TransferData> {
    let text = if formats.intersects(TransferFormats::TEXT | TransferFormats::MARKDOWN) {
        match clipboard.get_text() {
            Ok(text) => Some(text),
            Err(arboard::Error::ContentNotAvailable) => None,
            Err(error) => panic!("the system clipboard text is readable: {error}"),
        }
    } else {
        None
    };
    let html = if formats.intersects(TransferFormats::HTML | TransferFormats::MARKDOWN) {
        match clipboard.get().html() {
            Ok(html) => Some(html),
            Err(arboard::Error::ContentNotAvailable) => None,
            Err(error) => panic!("the system clipboard HTML is readable: {error}"),
        }
    } else {
        None
    };
    let rtf = if formats.intersects(TransferFormats::RTF | TransferFormats::MARKDOWN) {
        read_rtf()
    } else {
        None
    };
    let markdown = if formats.contains(TransferFormats::MARKDOWN) {
        match (&html, &rtf, &text) {
            (Some(html), _, _) => Some(html_to_markdown(html)),
            (None, Some(rtf), _) => TransferData::from_rtf(rtf.clone(), None).markdown(),
            (None, None, Some(text)) => TransferData::from_text(text.clone()).markdown(),
            (None, None, None) => None,
        }
    } else {
        None
    };
    let files = if formats.contains(TransferFormats::FILES) {
        match clipboard.get().file_list() {
            Ok(files) => files,
            Err(arboard::Error::ContentNotAvailable) => Vec::new(),
            Err(error) => panic!("the system clipboard file list is readable: {error}"),
        }
    } else {
        Vec::new()
    };
    let image = if formats.contains(TransferFormats::IMAGE) {
        read_image(clipboard)
    } else {
        None
    };
    TransferData::from_parts(text, html, markdown, rtf, files, image)
}

pub(crate) fn encode_png(image: &TransferImage) -> Vec<u8> {
    let pixels = image::RgbaImage::from_raw(image.width(), image.height(), image.pixels().to_vec())
        .expect("the transfer image pixels match its dimensions");
    let mut bytes = Cursor::new(Vec::new());
    image::DynamicImage::ImageRgba8(pixels)
        .write_to(&mut bytes, image::ImageFormat::Png)
        .expect("the transfer image encodes as PNG");
    bytes.into_inner()
}

fn write_transfer(clipboard: &mut arboard::Clipboard, data: &TransferData) {
    #[cfg(target_os = "windows")]
    {
        let _ = clipboard;
        windows::write_transfer(data);
    }
    #[cfg(target_os = "macos")]
    {
        let _ = clipboard;
        macos::write_transfer(data);
    }
    #[cfg(target_os = "linux")]
    {
        let _ = clipboard;
        linux::write_transfer(data);
    }
    #[cfg(not(any(target_os = "windows", target_os = "macos", target_os = "linux")))]
    write_fallback(clipboard, data);
}

#[cfg(not(any(target_os = "windows", target_os = "macos", target_os = "linux")))]
fn write_fallback(clipboard: &mut arboard::Clipboard, data: &TransferData) {
    use std::borrow::Cow;
    if !data.files().is_empty() {
        clipboard
            .set()
            .file_list(data.files())
            .expect("the system clipboard accepts files");
        return;
    }
    if let Some(image) = data.image() {
        let image = arboard::ImageData {
            width: image.width() as usize,
            height: image.height() as usize,
            bytes: Cow::Borrowed(image.pixels()),
        };
        clipboard
            .set()
            .image(image)
            .expect("the system clipboard accepts images");
        return;
    }
    if data.raw_html().is_some() || data.raw_markdown().is_some() {
        let html = data.html().expect("rich transfer data exposes HTML");
        let plain = data.plain_text();
        clipboard
            .set()
            .html(html, plain)
            .expect("the system clipboard accepts rich content");
        return;
    }
    if let Some(text) = data.plain_text() {
        clipboard
            .set()
            .text(text)
            .expect("the system clipboard accepts text");
        return;
    }
    panic!("validated clipboard data carries a payload");
}

#[cfg(target_os = "windows")]
fn change_token(_clipboard: &mut arboard::Clipboard) -> Option<u64> {
    let sequence =
        unsafe { windows_sys::Win32::System::DataExchange::GetClipboardSequenceNumber() };
    Some(u64::from(sequence))
}

#[cfg(target_os = "macos")]
fn change_token(_clipboard: &mut arboard::Clipboard) -> Option<u64> {
    let count = objc2_app_kit::NSPasteboard::generalPasteboard().changeCount();
    Some(u64::try_from(count).expect("the pasteboard change count is non-negative"))
}

#[cfg(target_os = "linux")]
fn change_token(clipboard: &mut arboard::Clipboard) -> Option<u64> {
    use std::hash::{Hash, Hasher};
    let mut hasher = std::collections::hash_map::DefaultHasher::new();
    let mut present = false;
    match clipboard.get_text() {
        Ok(text) => {
            present = true;
            text.hash(&mut hasher);
        }
        Err(arboard::Error::ContentNotAvailable) => {}
        Err(error) => panic!("the system clipboard text is readable: {error}"),
    }
    match clipboard.get().html() {
        Ok(html) => {
            present = true;
            html.hash(&mut hasher);
        }
        Err(arboard::Error::ContentNotAvailable) => {}
        Err(error) => panic!("the system clipboard HTML is readable: {error}"),
    }
    match clipboard.get().file_list() {
        Ok(files) if !files.is_empty() => {
            present = true;
            files.hash(&mut hasher);
        }
        Ok(_) | Err(arboard::Error::ContentNotAvailable) => {}
        Err(error) => panic!("the system clipboard file list is readable: {error}"),
    }
    if let Some(image) = read_image(clipboard) {
        present = true;
        image.width().hash(&mut hasher);
        image.height().hash(&mut hasher);
        image.pixels().hash(&mut hasher);
    }
    present.then(|| hasher.finish())
}

#[cfg(not(any(target_os = "windows", target_os = "macos", target_os = "linux")))]
fn change_token(_clipboard: &mut arboard::Clipboard) -> Option<u64> {
    None
}

#[derive(Clone)]
pub struct RuntimeContext {
    clipboard: Clipboard,
    proxy: Option<EventLoopProxy<RuntimeEvent>>,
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
