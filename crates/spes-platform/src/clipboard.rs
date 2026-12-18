use crate::{RuntimeEvent, ViewId, WindowOptions};
use winit::event_loop::EventLoopProxy;

pub struct Clipboard {
    inner: Option<arboard::Clipboard>,
}

impl Default for Clipboard {
    fn default() -> Self {
        Self::new()
    }
}

impl Clipboard {
    pub fn new() -> Self {
        Self { inner: None }
    }

    pub fn read_text(&mut self) -> Option<String> {
        match self.inner().get_text() {
            Ok(text) => Some(text),
            Err(arboard::Error::ContentNotAvailable) => None,
            Err(error) => panic!("the system clipboard text is readable: {error}"),
        }
    }

    pub fn write_text(&mut self, text: &str) {
        self.inner()
            .set_text(text.to_string())
            .expect("the system clipboard accepts text");
    }

    fn inner(&mut self) -> &mut arboard::Clipboard {
        self.inner.get_or_insert_with(|| {
            arboard::Clipboard::new().expect("the system clipboard is available")
        })
    }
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
        self.proxy = Some(proxy);
    }

    pub fn clipboard(&mut self) -> &mut Clipboard {
        &mut self.clipboard
    }

    pub fn open_window(&self, options: WindowOptions) {
        let proxy = self
            .proxy
            .as_ref()
            .expect("the runtime context belongs to an event loop");
        if proxy.send_event(RuntimeEvent::OpenWindow(options)).is_err() {
            panic!("the event loop accepts window creation");
        }
    }

    pub fn close_window(&self, view: ViewId) {
        let proxy = self
            .proxy
            .as_ref()
            .expect("the runtime context belongs to an event loop");
        if proxy.send_event(RuntimeEvent::CloseWindow(view)).is_err() {
            panic!("the event loop accepts window closure");
        }
    }
}
