use crate::source::{ImageData, ImageSource, ImageStore, rasterize_svg};
use spes_geometry::Size;
use std::collections::HashMap;
use std::sync::atomic::{AtomicU64, Ordering};

pub const IMAGE_ATLAS_SIZE: u32 = 1024;
pub const MAX_IMAGE_ATLAS_SIZE: u32 = 4096;

#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct AtlasImage {
    pub uv: [f32; 4],
    pub width: u32,
    pub height: u32,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
struct ImageKey {
    asset: u64,
    width: u32,
    height: u32,
}

struct Entry {
    image: AtlasImage,
    alloc: [u32; 4],
    last_used: u64,
}

impl Default for ImageAtlas {
    fn default() -> Self {
        Self::new(IMAGE_ATLAS_SIZE)
    }
}

pub struct ImageAtlas {
    id: u64,
    size: u32,
    pixels: Vec<u8>,
    cursor_x: u32,
    cursor_y: u32,
    row_height: u32,
    free: Vec<[u32; 4]>,
    entries: HashMap<ImageKey, Entry>,
    revision: u64,
    placement: u64,
    frame: u64,
    max_size: u32,
    max_alloc_height: u32,
}

impl ImageAtlas {
    pub fn new(size: u32) -> Self {
        assert!(
            size.is_power_of_two(),
            "the image atlas size is a power of two"
        );
        assert!(
            size <= MAX_IMAGE_ATLAS_SIZE,
            "the image atlas initial size does not exceed the maximum"
        );
        static NEXT_ID: AtomicU64 = AtomicU64::new(1);
        Self {
            id: NEXT_ID.fetch_add(1, Ordering::Relaxed),
            size,
            pixels: vec![0; size as usize * size as usize * 4],
            cursor_x: 0,
            cursor_y: 0,
            row_height: 0,
            free: Vec::new(),
            entries: HashMap::new(),
            revision: 1,
            placement: 0,
            frame: 0,
            max_size: MAX_IMAGE_ATLAS_SIZE,
            max_alloc_height: 0,
        }
    }

    pub fn begin_frame(&mut self) {
        self.frame += 1;
        if self.entries.is_empty() {
            return;
        }
        let bottom = self.cursor_y + self.row_height;
        let has_row_room = self.size.saturating_sub(bottom) >= self.max_alloc_height;
        if (!self.free.is_empty() || !has_row_room) && self.compact() {
            let bottom = self.cursor_y + self.row_height;
            let has_row_room = self.size.saturating_sub(bottom) >= self.max_alloc_height;
            if !has_row_room {
                self.clear();
            }
        }
    }

    pub fn id(&self) -> u64 {
        self.id
    }

    pub fn size(&self) -> u32 {
        self.size
    }

    pub fn pixels(&self) -> &[u8] {
        &self.pixels
    }

    pub fn revision(&self) -> u64 {
        self.revision
    }

    pub fn placement(&self) -> u64 {
        self.placement
    }

    pub fn touch(&mut self, store: &ImageStore, name: &str, target: Option<Size>) -> bool {
        let Some(asset) = store.asset(name) else {
            return false;
        };
        let key = match &asset.source {
            ImageSource::Raster(_) => ImageKey {
                asset: asset.id,
                width: 0,
                height: 0,
            },
            ImageSource::Vector(_) => {
                let target = target.unwrap_or(asset.size);
                let mut width = target.width.max(1.0).round() as u32;
                let mut height = target.height.max(1.0).round() as u32;
                let limit = self.max_size;
                if width > limit || height > limit {
                    let scale = (limit as f32 / width as f32).min(limit as f32 / height as f32);
                    width = ((width as f32 * scale).floor() as u32).max(1);
                    height = ((height as f32 * scale).floor() as u32).max(1);
                }
                ImageKey {
                    asset: asset.id,
                    width,
                    height,
                }
            }
        };
        match self.entries.get_mut(&key) {
            Some(entry) => {
                entry.last_used = self.frame;
                true
            }
            None => false,
        }
    }

    pub fn image(&mut self, store: &ImageStore, name: &str, target: Option<Size>) -> AtlasImage {
        let asset = store
            .asset(name)
            .unwrap_or_else(|| panic!("the image {name:?} is registered"));
        let (key, bitmap) = match &asset.source {
            ImageSource::Raster(_) => (
                ImageKey {
                    asset: asset.id,
                    width: 0,
                    height: 0,
                },
                None,
            ),
            ImageSource::Vector(svg) => {
                let target = target.unwrap_or(asset.size);
                let mut width = target.width.max(1.0).round() as u32;
                let mut height = target.height.max(1.0).round() as u32;
                let limit = self.max_size;
                if width > limit || height > limit {
                    let scale = (limit as f32 / width as f32).min(limit as f32 / height as f32);
                    width = ((width as f32 * scale).floor() as u32).max(1);
                    height = ((height as f32 * scale).floor() as u32).max(1);
                }
                let key = ImageKey {
                    asset: asset.id,
                    width,
                    height,
                };
                if let Some(entry) = self.entries.get_mut(&key) {
                    entry.last_used = self.frame;
                    return entry.image;
                }
                let data = rasterize_svg(svg, width, height);
                (key, Some(data))
            }
        };
        if let Some(entry) = self.entries.get_mut(&key) {
            entry.last_used = self.frame;
            return entry.image;
        }
        let data = match bitmap {
            Some(data) => data,
            None => match &asset.source {
                ImageSource::Raster(data) => data.clone(),
                ImageSource::Vector(_) => unreachable!("vector images rasterize before placement"),
            },
        };
        self.insert(key, &data)
    }

    fn insert(&mut self, key: ImageKey, data: &ImageData) -> AtlasImage {
        let alloc_width = data.width() + 1;
        let alloc_height = data.height() + 1;
        self.max_alloc_height = self.max_alloc_height.max(alloc_height);
        let (x, y) = self.place(alloc_width, alloc_height);
        self.write(x, y, data);
        let image = AtlasImage {
            uv: [
                x as f32,
                y as f32,
                (x + data.width()) as f32,
                (y + data.height()) as f32,
            ],
            width: data.width(),
            height: data.height(),
        };
        self.entries.insert(
            key,
            Entry {
                image,
                alloc: [x, y, alloc_width, alloc_height],
                last_used: self.frame,
            },
        );
        self.revision += 1;
        image
    }

    fn place(&mut self, width: u32, height: u32) -> (u32, u32) {
        loop {
            if width > self.max_size || height > self.max_size {
                panic!(
                    "the image atlas cannot hold a {width}x{height} image; the maximum is {}",
                    self.max_size
                );
            }
            if let Some(position) = self.place_free(width, height) {
                return position;
            }
            if let Some(position) = self.place_shelf(width, height) {
                return position;
            }
            if self.size < self.max_size {
                let required = width.max(height).next_power_of_two();
                let next = (self.size * 2).max(required).min(self.max_size);
                if next > self.size {
                    self.grow(next);
                    continue;
                }
            }
            if self.evict() {
                if self.entries.is_empty() {
                    self.cursor_x = 0;
                    self.cursor_y = 0;
                    self.row_height = 0;
                    self.free.clear();
                }
                continue;
            }
            panic!(
                "the image atlas of size {} cannot hold a {width}x{height} image",
                self.size
            );
        }
    }

    fn place_free(&mut self, width: u32, height: u32) -> Option<(u32, u32)> {
        let index = self
            .free
            .iter()
            .enumerate()
            .filter(|(_, rect)| rect[2] >= width && rect[3] >= height)
            .min_by_key(|(_, rect)| rect[2] * rect[3])
            .map(|(index, _)| index)?;
        let [x, y, free_width, free_height] = self.free.swap_remove(index);
        if free_width > width {
            self.free
                .push([x + width, y, free_width - width, free_height]);
        }
        if free_height > height {
            self.free.push([x, y + height, width, free_height - height]);
        }
        Some((x, y))
    }

    fn place_shelf(&mut self, width: u32, height: u32) -> Option<(u32, u32)> {
        if self.cursor_x + width > self.size {
            self.cursor_x = 0;
            self.cursor_y += self.row_height;
            self.row_height = 0;
        }
        if self.cursor_y + height > self.size {
            return None;
        }
        let position = (self.cursor_x, self.cursor_y);
        self.cursor_x += width;
        self.row_height = self.row_height.max(height);
        Some(position)
    }

    fn compact(&mut self) -> bool {
        self.placement += 1;
        let old_pixels = std::mem::take(&mut self.pixels);
        let size = self.size as usize;
        let stride = size * 4;
        self.pixels = vec![0; size * size * 4];
        self.cursor_x = 0;
        self.cursor_y = 0;
        self.row_height = 0;
        self.free.clear();
        let entries = std::mem::take(&mut self.entries);
        let mut placed = HashMap::with_capacity(entries.len());
        for (key, mut entry) in entries {
            let alloc_width = entry.alloc[2];
            let alloc_height = entry.alloc[3];
            if alloc_width > 0 && alloc_height > 0 {
                let Some((x, y)) = self.place_shelf(alloc_width, alloc_height) else {
                    self.entries.clear();
                    self.cursor_x = 0;
                    self.cursor_y = 0;
                    self.row_height = 0;
                    self.pixels.fill(0);
                    self.revision += 1;
                    return false;
                };
                let width = entry.image.width as usize;
                let height = entry.image.height as usize;
                for row in 0..height {
                    let source =
                        (entry.alloc[1] as usize + row) * stride + entry.alloc[0] as usize * 4;
                    let target = (y as usize + row) * stride + x as usize * 4;
                    let length = width * 4;
                    self.pixels[target..target + length]
                        .copy_from_slice(&old_pixels[source..source + length]);
                }
                entry.alloc = [x, y, alloc_width, alloc_height];
                entry.image.uv = [
                    x as f32,
                    y as f32,
                    (x + entry.image.width) as f32,
                    (y + entry.image.height) as f32,
                ];
            }
            placed.insert(key, entry);
        }
        self.entries = placed;
        self.revision += 1;
        true
    }

    fn clear(&mut self) {
        self.placement += 1;
        self.entries.clear();
        self.cursor_x = 0;
        self.cursor_y = 0;
        self.row_height = 0;
        self.free.clear();
        self.revision += 1;
    }

    fn grow(&mut self, new_size: u32) {
        let old_size = self.size;
        let old_stride = old_size as usize * 4;
        let new_stride = new_size as usize * 4;
        let mut pixels = vec![0; new_size as usize * new_size as usize * 4];
        for row in 0..old_size as usize {
            let source = row * old_stride;
            let target = row * new_stride;
            pixels[target..target + old_stride]
                .copy_from_slice(&self.pixels[source..source + old_stride]);
        }
        self.size = new_size;
        self.pixels = pixels;
        self.revision += 1;
    }

    fn evict(&mut self) -> bool {
        let victim = self
            .entries
            .iter()
            .filter(|(_, entry)| entry.last_used < self.frame)
            .min_by_key(|(_, entry)| entry.last_used)
            .map(|(key, _)| *key);
        let Some(key) = victim else {
            return false;
        };
        let entry = self.entries.remove(&key).expect("the evicted entry exists");
        if entry.alloc[2] > 0 && entry.alloc[3] > 0 {
            self.free.push(entry.alloc);
        }
        self.revision += 1;
        self.placement += 1;
        true
    }

    fn write(&mut self, x: u32, y: u32, data: &ImageData) {
        let stride = self.size as usize * 4;
        for row in 0..data.height() {
            let source = (row * data.width() * 4) as usize;
            let target = (y + row) as usize * stride + x as usize * 4;
            let length = data.width() as usize * 4;
            self.pixels[target..target + length]
                .copy_from_slice(&data.pixels()[source..source + length]);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn packs_rasters_and_vectors_and_tracks_revision() {
        let mut store = ImageStore::new();
        let pixels = vec![
            255, 0, 0, 255, 0, 255, 0, 255, 0, 0, 255, 255, 255, 255, 0, 255,
        ];
        store.insert("tile", ImageSource::Raster(ImageData::new(2, 2, pixels)));
        let svg = r##"<svg xmlns="http://www.w3.org/2000/svg" width="8" height="8"><rect width="8" height="8" fill="#00ff00"/></svg>"##;
        store.insert("icon", ImageSource::Vector(svg.into()));
        let mut atlas = ImageAtlas::new(16);
        atlas.begin_frame();
        let before = atlas.revision();
        let tile = atlas.image(&store, "tile", None);
        assert_eq!((tile.width, tile.height), (2, 2));
        let icon = atlas.image(&store, "icon", Some(Size::new(8.0, 8.0)));
        assert_eq!((icon.width, icon.height), (8, 8));
        assert!(icon.uv[2] <= 16.0 && icon.uv[3] <= 16.0);
        assert!(atlas.revision() > before);
        let after = atlas.revision();
        assert_eq!(atlas.image(&store, "icon", Some(Size::new(8.0, 8.0))), icon);
        assert_eq!(atlas.revision(), after);
    }
}
