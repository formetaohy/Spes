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
        }
    }

    pub fn clipboard(&mut self) -> &mut Clipboard {
        &mut self.clipboard
    }
}
