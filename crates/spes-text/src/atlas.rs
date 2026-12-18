use crate::engine::{GlyphContent, TextEngine};
use cosmic_text::CacheKey;
use std::collections::HashMap;

pub const ATLAS_SIZE: u32 = 2048;

impl Default for GlyphAtlas {
    fn default() -> Self {
        Self::new(ATLAS_SIZE)
    }
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct AtlasGlyph {
    pub uv: [f32; 4],
    pub left: i32,
    pub top: i32,
    pub width: u32,
    pub height: u32,
    pub color: bool,
}

pub struct GlyphAtlas {
    size: u32,
    pixels: Vec<u8>,
    cursor_x: u32,
    cursor_y: u32,
    row_height: u32,
    entries: HashMap<CacheKey, AtlasGlyph>,
    revision: u64,
}

impl GlyphAtlas {
    pub fn new(size: u32) -> Self {
        assert!(size.is_power_of_two(), "the atlas size is a power of two");
        Self {
            size,
            pixels: vec![0; (size as usize) * (size as usize) * 4],
            cursor_x: 0,
            cursor_y: 0,
            row_height: 0,
            entries: HashMap::new(),
            revision: 1,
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
        if let Some(entry) = self.entries.get(&key) {
            return *entry;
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
            self.entries.insert(key, empty);
            return empty;
        }
        let alloc_width = raster.width + 1;
        let alloc_height = raster.height + 1;
        if self.cursor_x + alloc_width > self.size {
            self.cursor_x = 0;
            self.cursor_y += self.row_height;
            self.row_height = 0;
        }
        assert!(
            self.cursor_y + alloc_height <= self.size,
            "the glyph atlas of size {} is full",
            self.size
        );
        let x = self.cursor_x;
        let y = self.cursor_y;
        self.cursor_x += alloc_width;
        self.row_height = self.row_height.max(alloc_height);
        self.write(x, y, &raster);
        let entry = AtlasGlyph {
            uv: [
                x as f32 / self.size as f32,
                y as f32 / self.size as f32,
                (x + raster.width) as f32 / self.size as f32,
                (y + raster.height) as f32 / self.size as f32,
            ],
            left: raster.left,
            top: raster.top,
            width: raster.width,
            height: raster.height,
            color: raster.content == GlyphContent::Color,
        };
        self.entries.insert(key, entry);
        self.revision += 1;
        entry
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
        assert!(entry.uv[0] >= 0.0 && entry.uv[2] <= 1.0);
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
}
