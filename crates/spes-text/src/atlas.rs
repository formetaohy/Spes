use crate::engine::{GlyphContent, TextEngine};
use cosmic_text::CacheKey;
use std::collections::HashMap;

pub const ATLAS_SIZE: u32 = 2048;
pub const MAX_ATLAS_SIZE: u32 = 4096;

impl Default for GlyphAtlas {
    fn default() -> Self {
        Self::new(ATLAS_SIZE)
    }
}

#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct AtlasGlyph {
    pub uv: [f32; 4],
    pub left: i32,
    pub top: i32,
    pub width: u32,
    pub height: u32,
    pub color: bool,
}

struct Entry {
    glyph: AtlasGlyph,
    alloc: [u32; 4],
    last_used: u64,
}

pub struct GlyphAtlas {
    size: u32,
    pixels: Vec<u8>,
    cursor_x: u32,
    cursor_y: u32,
    row_height: u32,
    free: Vec<[u32; 4]>,
    entries: HashMap<CacheKey, Entry>,
    revision: u64,
    frame: u64,
    max_size: u32,
    max_alloc_height: u32,
}

impl GlyphAtlas {
    pub fn new(size: u32) -> Self {
        assert!(size.is_power_of_two(), "the atlas size is a power of two");
        assert!(
            size <= MAX_ATLAS_SIZE,
            "the atlas initial size does not exceed the maximum"
        );
        Self {
            size,
            pixels: vec![0; (size as usize) * (size as usize) * 4],
            cursor_x: 0,
            cursor_y: 0,
            row_height: 0,
            free: Vec::new(),
            entries: HashMap::new(),
            revision: 1,
            frame: 0,
            max_size: MAX_ATLAS_SIZE,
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

    pub fn size(&self) -> u32 {
        self.size
    }

    pub fn pixels(&self) -> &[u8] {
        &self.pixels
    }

    pub fn revision(&self) -> u64 {
        self.revision
    }

    pub fn glyph(&mut self, engine: &mut TextEngine, key: CacheKey) -> AtlasGlyph {
        if let Some(entry) = self.entries.get_mut(&key) {
            entry.last_used = self.frame;
            return entry.glyph;
        }
        let raster = engine.rasterize(key);
        if raster.width == 0 || raster.height == 0 {
            let empty = AtlasGlyph {
                uv: [0.0; 4],
                left: raster.left,
                top: raster.top,
                width: 0,
                height: 0,
                color: raster.content == GlyphContent::Color,
            };
            self.entries.insert(
                key,
                Entry {
                    glyph: empty,
                    alloc: [0; 4],
                    last_used: self.frame,
                },
            );
            return empty;
        }
        let alloc_width = raster.width + 1;
        let alloc_height = raster.height + 1;
        self.max_alloc_height = self.max_alloc_height.max(alloc_height);
        let (x, y) = self.place(alloc_width, alloc_height);
        self.write(x, y, &raster);
        let entry = AtlasGlyph {
            uv: [
                x as f32,
                y as f32,
                (x + raster.width) as f32,
                (y + raster.height) as f32,
            ],
            left: raster.left,
            top: raster.top,
            width: raster.width,
            height: raster.height,
            color: raster.content == GlyphContent::Color,
        };
        self.entries.insert(
            key,
            Entry {
                glyph: entry,
                alloc: [x, y, alloc_width, alloc_height],
                last_used: self.frame,
            },
        );
        self.revision += 1;
        entry
    }

    fn place(&mut self, width: u32, height: u32) -> (u32, u32) {
        loop {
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
                "the glyph atlas of size {} cannot hold a {}x{} glyph",
                self.size, width, height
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
        let old_pixels = std::mem::take(&mut self.pixels);
        let old_size = self.size as usize;
        let old_stride = old_size * 4;
        let new_stride = old_size * 4;
        self.pixels = vec![0; old_size * old_size * 4];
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
                let width = entry.glyph.width as usize;
                let height = entry.glyph.height as usize;
                for row in 0..height {
                    let source =
                        (entry.alloc[1] as usize + row) * old_stride + entry.alloc[0] as usize * 4;
                    let target = (y as usize + row) * new_stride + x as usize * 4;
                    let length = width * 4;
                    self.pixels[target..target + length]
                        .copy_from_slice(&old_pixels[source..source + length]);
                }
                entry.alloc = [x, y, alloc_width, alloc_height];
                entry.glyph.uv = [
                    x as f32,
                    y as f32,
                    (x + entry.glyph.width) as f32,
                    (y + entry.glyph.height) as f32,
                ];
            }
            placed.insert(key, entry);
        }
        self.entries = placed;
        self.revision += 1;
        true
    }

    fn clear(&mut self) {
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
        let mut pixels = vec![0; (new_size as usize) * (new_size as usize) * 4];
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
        true
    }

    fn write(&mut self, x: u32, y: u32, raster: &crate::engine::GlyphRaster) {
        let stride = self.size as usize * 4;
        match raster.content {
            GlyphContent::Mask => {
                for row in 0..raster.height {
                    for column in 0..raster.width {
                        let alpha = raster.pixels[(row * raster.width + column) as usize];
                        let offset = (y + row) as usize * stride + (x + column) as usize * 4;
                        self.pixels[offset] = alpha;
                        self.pixels[offset + 1] = alpha;
                        self.pixels[offset + 2] = alpha;
                        self.pixels[offset + 3] = alpha;
                    }
                }
            }
            GlyphContent::Color => {
                for row in 0..raster.height {
                    let source = (row * raster.width * 4) as usize;
                    let target = (y + row) as usize * stride + x as usize * 4;
                    let length = raster.width as usize * 4;
                    self.pixels[target..target + length]
                        .copy_from_slice(&raster.pixels[source..source + length]);
                }
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::engine::{TextAlign, TextEngine, TextFormat, TextWrap};

    fn format() -> TextFormat {
        TextFormat {
            family: None,
            size: 32.0,
            line_height: None,
            weight: 400,
            wrap: TextWrap::WordOrGlyph,
            align: TextAlign::Left,
        }
    }

    #[test]
    fn shapes_and_rasterizes_text() {
        let mut engine = TextEngine::new();
        let shaped = engine.shape("Hello", &format(), None);
        assert!(shaped.size.width > 0.0);
        assert!(shaped.size.height > 0.0);
        assert!(!shaped.glyphs.is_empty());
        let first = shaped.glyphs[0].glyph.clone();
        let physical = first.physical((0.0, shaped.glyphs[0].line_y), 1.0);
        let mut atlas = GlyphAtlas::new(512);
        let before = atlas.revision();
        let entry = atlas.glyph(&mut engine, physical.cache_key);
        assert!(entry.width > 0 && entry.height > 0);
        assert!(entry.uv[0] >= 0.0 && entry.uv[2] <= atlas.size() as f32);
        assert!(atlas.revision() > before);
        let after = atlas.revision();
        let again = atlas.glyph(&mut engine, physical.cache_key);
        assert_eq!(entry, again);
        assert_eq!(atlas.revision(), after);
    }

    #[test]
    fn wraps_to_max_width() {
        let mut engine = TextEngine::new();
        let wide = engine.shape("one two three four five", &format(), None);
        let narrow = engine.shape("one two three four five", &format(), Some(60.0));
        assert!(narrow.size.height > wide.size.height);
    }

    #[test]
    fn grows_and_evicts_when_full() {
        let mut engine = TextEngine::new();
        let small = TextFormat {
            family: None,
            size: 12.0,
            line_height: None,
            weight: 400,
            wrap: TextWrap::WordOrGlyph,
            align: TextAlign::Left,
        };
        let mut atlas = GlyphAtlas::new(16);
        atlas.max_size = 64;
        let mut seen = 0;
        atlas.begin_frame();
        let wide = engine.shape("abcdefghijklmnop", &small, None);
        for glyph in &wide.glyphs {
            let physical = glyph.glyph.physical((0.0, glyph.line_y), 1.0);
            let entry = atlas.glyph(&mut engine, physical.cache_key);
            if entry.width > 0 {
                seen += 1;
            }
        }
        assert!(atlas.size() > 16);
        let revision = atlas.revision();
        for frame in 0..8 {
            atlas.begin_frame();
            let first = char::from(b'a' + frame * 2);
            let second = char::from(b'b' + frame * 2);
            let text = format!("{first}{second}");
            let shaped = engine.shape(&text, &small, None);
            for glyph in &shaped.glyphs {
                let physical = glyph.glyph.physical((0.0, glyph.line_y), 1.0);
                let entry = atlas.glyph(&mut engine, physical.cache_key);
                if entry.width > 0 {
                    assert!(entry.uv[0] >= 0.0);
                    assert!(entry.uv[2] <= atlas.size() as f32);
                    assert!(entry.uv[3] <= atlas.size() as f32);
                    seen += 1;
                }
            }
        }
        assert!(seen > 0);
        assert!(atlas.revision() > revision);
        assert!(atlas.size() <= 64);
        assert!(atlas.size() > 16);
    }
}
