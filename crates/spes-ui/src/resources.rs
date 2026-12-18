use spes_image::{ImageAtlas, ImageSource, ImageState, ImageStore};
use spes_text::{GlyphAtlas, TextEngine};
use std::io::Read;
use std::path::PathBuf;
use std::sync::{Arc, Mutex};

pub const DEFAULT_IMAGE_BUDGET: usize = 128 * 1024 * 1024;

pub struct UiResources {
    pub(crate) text: TextEngine,
    pub(crate) atlas: GlyphAtlas,
    pub(crate) images: ImageStore,
    pub(crate) image_atlas: ImageAtlas,
    pub(crate) image_revision: u64,
    pub(crate) image_budget: usize,
    pub(crate) font_revision: u64,
}

impl Default for UiResources {
    fn default() -> Self {
        Self::new()
    }
}

impl UiResources {
    pub fn new() -> Self {
        Self::with_images(ImageStore::new())
    }

    pub fn with_images(images: ImageStore) -> Self {
        Self::with_atlas(images, ImageAtlas::default())
    }

    pub fn with_atlas(images: ImageStore, image_atlas: ImageAtlas) -> Self {
        Self {
            text: TextEngine::new(),
            atlas: GlyphAtlas::default(),
            images,
            image_atlas,
            image_revision: 1,
            image_budget: DEFAULT_IMAGE_BUDGET,
            font_revision: 1,
        }
    }

    pub fn shared() -> Arc<Mutex<Self>> {
        Arc::new(Mutex::new(Self::new()))
    }

    pub fn shared_with_images(images: ImageStore) -> Arc<Mutex<Self>> {
        Arc::new(Mutex::new(Self::with_images(images)))
    }

    pub fn shared_with_atlas(images: ImageStore, image_atlas: ImageAtlas) -> Arc<Mutex<Self>> {
        Arc::new(Mutex::new(Self::with_atlas(images, image_atlas)))
    }

    pub fn atlas(&self) -> &GlyphAtlas {
        &self.atlas
    }

    pub fn image_atlas(&self) -> &ImageAtlas {
        &self.image_atlas
    }

    pub fn images(&self) -> &ImageStore {
        &self.images
    }

    pub fn image_revision(&self) -> u64 {
        self.image_revision
    }

    pub fn image_budget(&self) -> usize {
        self.image_budget
    }

    pub fn image_store_memory(&self) -> usize {
        self.images.memory_bytes()
    }

    pub fn image_atlas_memory(&self) -> usize {
        self.image_atlas.memory_bytes()
    }

    pub fn image_memory_usage(&self) -> usize {
        self.images.memory_bytes() + self.image_atlas.memory_bytes()
    }

    pub fn set_image_budget(&mut self, bytes: usize) {
        assert!(bytes > 0, "the image memory budget is positive");
        self.image_budget = bytes;
        self.enforce_image_budget();
    }

    pub fn set_image_notifier(&mut self, notify: impl Fn() + Send + Sync + 'static) {
        self.images.set_notifier(notify);
    }

    pub fn image_state(&self, name: &str) -> Option<ImageState> {
        self.images.state(name)
    }

    pub fn font_revision(&self) -> u64 {
        self.font_revision
    }

    pub fn register_font(&mut self, data: impl AsRef<[u8]>) -> Vec<String> {
        let families = self.text.register_font(data);
        self.font_revision += 1;
        families
    }

    pub fn register_font_as(&mut self, data: impl AsRef<[u8]>, family: &str) -> Vec<String> {
        let families = self.text.register_font_as(data, family);
        self.font_revision += 1;
        families
    }

    pub fn register_font_path(&mut self, path: impl AsRef<std::path::Path>) -> Vec<String> {
        let families = self.text.register_font_path(path);
        self.font_revision += 1;
        families
    }

    pub fn font_families(&mut self) -> Vec<String> {
        self.text.font_families()
    }

    pub fn load_image(&mut self, name: impl Into<String>, source: ImageSource) {
        match source {
            ImageSource::Vector(svg) => self.images.load_vector(name, svg),
            source => self.images.insert(name, source),
        }
        self.image_revision += 1;
    }

    pub fn define_image(&mut self, name: impl Into<String>, source: ImageSource) {
        self.load_image(name, source);
    }

    pub fn load_image_path(&mut self, name: impl Into<String>, path: impl Into<PathBuf>) {
        self.images.load_path(name, path);
        self.image_revision += 1;
    }

    pub fn watch_image_path(&mut self, name: impl Into<String>, path: impl Into<PathBuf>) {
        self.images.watch_path(name, path);
        self.image_revision += 1;
    }

    pub fn load_image_stream(
        &mut self,
        name: impl Into<String>,
        reader: Box<dyn Read + Send>,
        total: Option<u64>,
    ) {
        self.images.load_stream(name, reader, total);
        self.image_revision += 1;
    }

    pub fn reload_image(&mut self, name: &str) -> bool {
        if !self.images.reload(name) {
            return false;
        }
        self.image_revision += 1;
        true
    }

    pub fn remove_image(&mut self, name: &str) -> bool {
        if !self.images.remove(name) {
            return false;
        }
        self.image_atlas.prune(&self.images);
        self.image_revision += 1;
        true
    }

    pub fn poll_images(&mut self) -> bool {
        let changed = self.images.poll();
        if changed {
            self.image_atlas.prune(&self.images);
            self.image_revision += 1;
        }
        self.enforce_image_budget();
        changed
    }

    pub(crate) fn enforce_image_budget(&mut self) -> bool {
        let mut changed = false;
        loop {
            let used = self.images.memory_bytes() + self.image_atlas.memory_bytes();
            if used <= self.image_budget {
                break;
            }
            if self.images.evict_oldest() {
                changed = true;
                continue;
            }
            let remaining = self.image_budget.saturating_sub(self.images.memory_bytes());
            if self.image_atlas.reclaim(remaining) {
                changed = true;
                continue;
            }
            break;
        }
        changed
    }
}
