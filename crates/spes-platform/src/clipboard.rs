use crate::{RuntimeEvent, ViewId, WindowOptions};
use spes_render::RenderDiagnosticsConfig;
use spes_transfer::{TransferData, TransferError};
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::mpsc::{Receiver, RecvTimeoutError, Sender, channel};
use std::sync::{Arc, Mutex};
use std::time::Duration;
use winit::event_loop::EventLoopProxy;

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub struct ClipboardRequestId(u64);

#[derive(Clone, Debug, PartialEq)]
pub enum ClipboardEvent {
    Changed,
    Read {
        request: ClipboardRequestId,
        data: Option<TransferData>,
    },
}

enum ClipboardCommand {
    Write(TransferData),
    Read(ClipboardRequestId),
    Watch,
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
        std::thread::Builder::new()
            .name("spes-clipboard".to_string())
            .spawn(move || clipboard_worker(receiver, worker_notifier))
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
        if self.sender.send(ClipboardCommand::Write(data)).is_err() {
            panic!("the clipboard worker is running");
        }
        Ok(())
    }

    pub fn read(&self) -> ClipboardRequestId {
        let id = ClipboardRequestId(self.next_request.fetch_add(1, Ordering::Relaxed));
        if self.sender.send(ClipboardCommand::Read(id)).is_err() {
            panic!("the clipboard worker is running");
        }
        id
    }

    pub fn watch(&self) {
        if self.sender.send(ClipboardCommand::Watch).is_err() {
            panic!("the clipboard worker is running");
        }
    }
}

fn clipboard_worker(
    receiver: Receiver<ClipboardCommand>,
    notifier: Arc<Mutex<Option<EventLoopProxy<RuntimeEvent>>>>,
) {
    let mut clipboard: Option<arboard::Clipboard> = None;
    let mut monitoring = false;
    let mut last_token: Option<u64> = None;
    loop {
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
            ClipboardCommand::Read(request) => {
                let clipboard = ensure_clipboard(&mut clipboard);
                let data = read_transfer(clipboard);
                notify(&notifier, ClipboardEvent::Read { request, data });
            }
            ClipboardCommand::Watch => {
                monitoring = true;
                last_token = change_token(ensure_clipboard(&mut clipboard));
            }
        }
    }
}

fn ensure_clipboard(clipboard: &mut Option<arboard::Clipboard>) -> &mut arboard::Clipboard {
    clipboard.get_or_insert_with(|| {
        arboard::Clipboard::new().expect("the system clipboard is available")
    })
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

fn read_transfer(clipboard: &mut arboard::Clipboard) -> Option<TransferData> {
    let text = match clipboard.get_text() {
        Ok(text) => Some(text),
        Err(arboard::Error::ContentNotAvailable) => None,
        Err(error) => panic!("the system clipboard text is readable: {error}"),
    };
    let html = match clipboard.get().html() {
        Ok(html) => Some(html),
        Err(arboard::Error::ContentNotAvailable) => None,
        Err(error) => panic!("the system clipboard HTML is readable: {error}"),
    };
    let files = match clipboard.get().file_list() {
        Ok(files) => files,
        Err(arboard::Error::ContentNotAvailable) => Vec::new(),
        Err(error) => panic!("the system clipboard file list is readable: {error}"),
    };
    TransferData::from_parts(text, html, None, files)
}

fn write_transfer(clipboard: &mut arboard::Clipboard, data: &TransferData) {
    if !data.files().is_empty() {
        clipboard
            .set()
            .file_list(data.files())
            .expect("the system clipboard accepts files");
        return;
    }
    if let Some(html) = data.html() {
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
    match clipboard.get_text() {
        Ok(text) => {
            let mut hasher = std::collections::hash_map::DefaultHasher::new();
            text.hash(&mut hasher);
            Some(hasher.finish())
        }
        Err(arboard::Error::ContentNotAvailable) => None,
        Err(error) => panic!("the system clipboard text is readable: {error}"),
    }
}

#[cfg(not(any(target_os = "windows", target_os = "macos", target_os = "linux")))]
fn change_token(_clipboard: &mut arboard::Clipboard) -> Option<u64> {
    None
}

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

    pub fn open_window(&self, options: WindowOptions) {
        if self
            .proxy("window creation")
            .send_event(RuntimeEvent::OpenWindow(options))
            .is_err()
        {
            panic!("the event loop accepts window creation");
        }
    }

    pub fn close_window(&self, view: ViewId) {
        if self
            .proxy("window closure")
            .send_event(RuntimeEvent::CloseWindow(view))
            .is_err()
        {
            panic!("the event loop accepts window closure");
        }
    }

    pub fn request_capture(&self, view: ViewId) {
        if self
            .proxy("frame capture")
            .send_event(RuntimeEvent::RequestCapture(view))
            .is_err()
        {
            panic!("the event loop accepts frame capture requests");
        }
    }

    pub fn set_diagnostics(&self, config: RenderDiagnosticsConfig) {
        if self
            .proxy("diagnostics")
            .send_event(RuntimeEvent::SetDiagnostics(config))
            .is_err()
        {
            panic!("the event loop accepts diagnostics switches");
        }
    }
}
