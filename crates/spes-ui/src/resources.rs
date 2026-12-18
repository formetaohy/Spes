use spes_image::{ImageAtlas, ImageSource, ImageStore};
use spes_text::{GlyphAtlas, TextEngine};
use std::sync::{Arc, Mutex};

pub struct UiResources {
    pub(crate) text: TextEngine,
    pub(crate) atlas: GlyphAtlas,
    pub(crate) images: ImageStore,
    pub(crate) image_atlas: ImageAtlas,
    pub(crate) image_revision: u64,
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
        Self {
            text: TextEngine::new(),
            atlas: GlyphAtlas::default(),
            images,
            image_atlas: ImageAtlas::default(),
            image_revision: 1,
        }
    }

    pub fn shared() -> Arc<Mutex<Self>> {
        Arc::new(Mutex::new(Self::new()))
    }

    pub fn shared_with_images(images: ImageStore) -> Arc<Mutex<Self>> {
        Arc::new(Mutex::new(Self::with_images(images)))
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

    pub fn define_image(&mut self, name: impl Into<String>, source: ImageSource) {
        self.images.insert(name, source);
        self.image_revision += 1;
    }

    pub fn remove_image(&mut self, name: &str) -> bool {
        if !self.images.remove(name) {
            return false;
        }
        self.image_revision += 1;
        true
    }
}
