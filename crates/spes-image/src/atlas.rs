use crate::loader::RasterKey;
use crate::source::{ImageData, ImageStore};
use spes_geometry::Size;
use std::collections::HashMap;
use std::sync::atomic::{AtomicU64, Ordering};

pub const IMAGE_ATLAS_SIZE: u32 = 1024;
pub const MAX_IMAGE_ATLAS_SIZE: u32 = 4096;
const MIN_IMAGE_ATLAS_SIZE: u32 = 16;

#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct AtlasImage {
    pub uv: [f32; 4],
    pub width: u32,
    pub height: u32,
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
    min_size: u32,
    pixels: Vec<u8>,
    cursor_x: u32,
    cursor_y: u32,
    row_height: u32,
    free: Vec<[u32; 4]>,
    entries: HashMap<RasterKey, Entry>,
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
            min_size: size.min(MIN_IMAGE_ATLAS_SIZE),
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

    pub fn memory_bytes(&self) -> usize {
        self.pixels.len()
    }

    fn key(
        &self,
        store: &ImageStore,
        name: &str,
        target: Option<Size>,
        frame: u32,
    ) -> Option<RasterKey> {
        let asset = store.asset(name)?;
        let size = asset.size?;
        if asset.vector {
            let target = target.unwrap_or(size);
            let mut width = target.width.max(1.0).round() as u32;
            let mut height = target.height.max(1.0).round() as u32;
            let limit = self.max_size;
            if width > limit || height > limit {
                let scale = (limit as f32 / width as f32).min(limit as f32 / height as f32);
                width = ((width as f32 * scale).floor() as u32).max(1);
                height = ((height as f32 * scale).floor() as u32).max(1);
            }
            Some(RasterKey {
                asset: asset.id,
                version: asset.version,
                width,
                height,
                frame: 0,
            })
        } else {
            Some(RasterKey {
                asset: asset.id,
                version: asset.version,
                width: 0,
                height: 0,
                frame: if asset.animation.is_some() { frame } else { 0 },
            })
        }
    }

    pub fn touch(&mut self, store: &mut ImageStore, name: &str, target: Option<Size>) -> bool {
        self.touch_at(store, name, target, 0)
    }

    pub fn touch_at(
        &mut self,
        store: &mut ImageStore,
        name: &str,
        target: Option<Size>,
        frame: u32,
    ) -> bool {
        let Some(key) = self.key(store, name, target, frame) else {
            return false;
        };
        let Some(entry) = self.entries.get_mut(&key) else {
            return false;
        };
        entry.last_used = self.frame;
        store.touch_key(&key);
        true
    }

    pub fn image(
        &mut self,
        store: &mut ImageStore,
        name: &str,
        target: Option<Size>,
    ) -> Option<AtlasImage> {
        self.image_at(store, name, target, 0)
    }

    pub fn image_at(
        &mut self,
        store: &mut ImageStore,
        name: &str,
        target: Option<Size>,
        frame: u32,
    ) -> Option<AtlasImage> {
        let key = self.key(store, name, target, frame)?;
        if let Some(entry) = self.entries.get_mut(&key) {
            entry.last_used = self.frame;
            let image = entry.image;
            store.touch_key(&key);
            return Some(image);
        }
        let data = store.raster_frame(
            name,
            (key.width > 0 && key.height > 0).then_some((key.width, key.height)),
            key.frame,
        )?;
        Some(self.insert(key, &data))
    }

    fn insert(&mut self, key: RasterKey, data: &ImageData) -> AtlasImage {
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

    fn evict_for_budget(&mut self) -> bool {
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
        true
    }

    pub fn prune(&mut self, store: &ImageStore) -> bool {
        let stale: Vec<RasterKey> = self
            .entries
            .keys()
            .copied()
            .filter(|key| store.asset_version(key.asset) != Some(key.version))
            .collect();
        if stale.is_empty() {
            return false;
        }
        for key in stale {
            let entry = self.entries.remove(&key).expect("the stale entry exists");
            if entry.alloc[2] > 0 && entry.alloc[3] > 0 {
                self.free.push(entry.alloc);
            }
        }
        self.revision += 1;
        self.placement += 1;
        true
    }

    pub fn reclaim(&mut self, limit_bytes: usize) -> bool {
        let mut changed = false;
        while self.pixels.len() > limit_bytes {
            if self.evict_for_budget() {
                changed = true;
                continue;
            }
            if self.entries.is_empty() && self.size > self.min_size {
                let mut next = self.size / 2;
                while next > self.min_size && next as usize * next as usize * 4 > limit_bytes {
                    next /= 2;
                }
                self.pixels = vec![0; next as usize * next as usize * 4];
                self.size = next;
                self.cursor_x = 0;
                self.cursor_y = 0;
                self.row_height = 0;
                self.free.clear();
                self.max_alloc_height = 0;
                self.revision += 1;
                self.placement += 1;
                changed = true;
                continue;
            }
            break;
        }
        changed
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
    use crate::source::{ImageData, ImageSource, ImageStore};
    use std::time::{Duration, Instant};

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
        let tile = atlas.image(&mut store, "tile", None).unwrap();
        assert_eq!((tile.width, tile.height), (2, 2));
        assert!(atlas.revision() > before);
        assert!(
            atlas
                .image(&mut store, "icon", Some(Size::new(8.0, 8.0)))
                .is_none()
        );
        let deadline = Instant::now() + Duration::from_secs(5);
        let icon = loop {
            store.poll();
            if let Some(icon) = atlas.image(&mut store, "icon", Some(Size::new(8.0, 8.0))) {
                break icon;
            }
            assert!(Instant::now() < deadline, "vector raster became ready");
            std::thread::sleep(Duration::from_millis(1));
        };
        assert_eq!((icon.width, icon.height), (8, 8));
        assert!(icon.uv[2] <= 16.0 && icon.uv[3] <= 16.0);
        let after = store.revision();
        assert_eq!(
            atlas.image(&mut store, "icon", Some(Size::new(8.0, 8.0))),
            Some(icon)
        );
        assert_eq!(store.revision(), after);
        assert!(atlas.touch(&mut store, "icon", Some(Size::new(8.0, 8.0))));
    }

    #[test]
    fn prunes_reloaded_assets_and_reclaims_budget() {
        let mut store = ImageStore::new();
        let data = ImageData::new(2, 2, vec![200; 16]);
        store.insert("tile", ImageSource::Raster(data));
        let mut atlas = ImageAtlas::new(64);
        atlas.begin_frame();
        let tile = atlas.image(&mut store, "tile", None).unwrap();
        assert_eq!((tile.width, tile.height), (2, 2));
        assert_eq!(atlas.memory_bytes(), 64 * 64 * 4);
        atlas.begin_frame();
        assert!(atlas.reclaim(16 * 16 * 4));
        assert_eq!(atlas.size(), 16);
        assert_eq!(atlas.memory_bytes(), 16 * 16 * 4);
        store.remove("tile");
        let data = ImageData::new(2, 2, vec![200; 16]);
        store.insert("next", ImageSource::Raster(data));
        atlas.begin_frame();
        assert!(atlas.image(&mut store, "next", None).is_some());
        store.remove("next");
        assert!(atlas.prune(&store));
        assert!(!atlas.touch(&mut store, "next", None));
    }
}
