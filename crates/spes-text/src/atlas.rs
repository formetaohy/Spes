use crate::engine::GlyphKey;
use crate::engine::{GlyphContent, TextEngine};
use std::collections::HashMap;
use std::sync::atomic::{AtomicU64, Ordering};

pub const ATLAS_SIZE: u32 = 2048;
pub const MAX_ATLAS_SIZE: u32 = 4096;
pub const MAX_ATLAS_PAGES: u32 = 8;

impl Default for GlyphAtlas {
    fn default() -> Self {
        Self::new(ATLAS_SIZE)
    }
}

#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct AtlasGlyph {
    pub uv: [f32; 4],
    pub page: u32,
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

struct Page {
    pixels: Vec<u8>,
    cursor_x: u32,
    cursor_y: u32,
    row_height: u32,
    free: Vec<[u32; 4]>,
    revision: u64,
}

impl Page {
    fn new(size: u32) -> Self {
        Self {
            pixels: vec![0; (size as usize) * (size as usize) * 4],
            cursor_x: 0,
            cursor_y: 0,
            row_height: 0,
            free: Vec::new(),
            revision: 1,
        }
    }

    fn reset(&mut self) {
        self.pixels.fill(0);
        self.cursor_x = 0;
        self.cursor_y = 0;
        self.row_height = 0;
        self.free.clear();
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

    fn place_shelf(&mut self, width: u32, height: u32, size: u32) -> Option<(u32, u32)> {
        if self.cursor_x + width > size {
            self.cursor_x = 0;
            self.cursor_y += self.row_height;
            self.row_height = 0;
        }
        if self.cursor_y + height > size {
            return None;
        }
        let position = (self.cursor_x, self.cursor_y);
        self.cursor_x += width;
        self.row_height = self.row_height.max(height);
        Some(position)
    }

    fn place(&mut self, width: u32, height: u32, size: u32) -> Option<(u32, u32)> {
        self.place_free(width, height)
            .or_else(|| self.place_shelf(width, height, size))
    }
}

pub struct GlyphAtlas {
    id: u64,
    size: u32,
    max_pages: u32,
    pages: Vec<Page>,
    entries: HashMap<GlyphKey, Entry>,
    revision: u64,
    placement: u64,
    frame: u64,
}

impl GlyphAtlas {
    pub fn new(size: u32) -> Self {
        assert!(
            size.is_power_of_two(),
            "the atlas page size is a power of two"
        );
        assert!(
            size <= MAX_ATLAS_SIZE,
            "the atlas page size does not exceed the maximum"
        );
        static NEXT_ID: AtomicU64 = AtomicU64::new(1);
        Self {
            id: NEXT_ID.fetch_add(1, Ordering::Relaxed),
            size,
            max_pages: MAX_ATLAS_PAGES,
            pages: vec![Page::new(size)],
            entries: HashMap::new(),
            revision: 1,
            placement: 0,
            frame: 0,
        }
    }

    pub fn id(&self) -> u64 {
        self.id
    }

    pub fn begin_frame(&mut self) {
        self.frame += 1;
        for index in 0..self.pages.len() {
            if !self.pages[index].free.is_empty() {
                self.compact(index);
            }
        }
        while self.pages.len() > 1 {
            let last = (self.pages.len() - 1) as u32;
            let used = self
                .entries
                .values()
                .any(|entry| entry.glyph.width > 0 && entry.glyph.page == last);
            if used {
                break;
            }
            self.pages.pop();
        }
    }

    pub fn size(&self) -> u32 {
        self.size
    }

    pub fn page_count(&self) -> u32 {
        self.pages.len() as u32
    }

    pub fn page_pixels(&self, page: u32) -> &[u8] {
        &self.pages[page as usize].pixels
    }

    pub fn page_revision(&self, page: u32) -> u64 {
        self.pages[page as usize].revision
    }

    pub fn revision(&self) -> u64 {
        self.revision
    }

    pub fn placement(&self) -> u64 {
        self.placement
    }

    pub fn touch(&mut self, key: &GlyphKey) -> bool {
        match self.entries.get_mut(key) {
            Some(entry) => {
                entry.last_used = self.frame;
                true
            }
            None => false,
        }
    }

    pub fn glyph(&mut self, engine: &mut TextEngine, key: GlyphKey) -> AtlasGlyph {
        if let Some(entry) = self.entries.get_mut(&key) {
            entry.last_used = self.frame;
            return entry.glyph;
        }
        let raster = engine.rasterize(&key);
        if raster.width == 0 || raster.height == 0 {
            let empty = AtlasGlyph {
                uv: [0.0; 4],
                page: 0,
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
        assert!(
            alloc_width <= self.size && alloc_height <= self.size,
            "the glyph atlas page of size {} cannot hold a {}x{} glyph",
            self.size,
            alloc_width,
            alloc_height
        );
        let (page, x, y) = self.allocate(alloc_width, alloc_height);
        self.write(page as usize, x, y, &raster);
        let entry = AtlasGlyph {
            uv: [
                x as f32,
                y as f32,
                (x + raster.width) as f32,
                (y + raster.height) as f32,
            ],
            page,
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
        self.pages[page as usize].revision += 1;
        entry
    }

    fn allocate(&mut self, width: u32, height: u32) -> (u32, u32, u32) {
        loop {
            for index in 0..self.pages.len() {
                if let Some((x, y)) = self.pages[index].place(width, height, self.size) {
                    return (index as u32, x, y);
                }
            }
            if self.pages.len() < self.max_pages as usize {
                let page = self.pages.len() as u32;
                self.pages.push(Page::new(self.size));
                let (x, y) = self.pages[page as usize]
                    .place_shelf(width, height, self.size)
                    .expect("a new page holds the glyph");
                return (page, x, y);
            }
            assert!(
                self.evict_lru(),
                "the glyph atlas of {} pages of size {} is exhausted by glyphs in use",
                self.pages.len(),
                self.size
            );
        }
    }

    fn evict_lru(&mut self) -> bool {
        let victim = self
            .entries
            .iter()
            .filter(|(_, entry)| entry.last_used < self.frame && entry.alloc[2] > 0)
            .min_by_key(|(_, entry)| entry.last_used)
            .map(|(key, _)| key.clone());
        let Some(key) = victim else {
            return false;
        };
        let entry = self.entries.remove(&key).expect("the evicted entry exists");
        self.pages[entry.glyph.page as usize].free.push(entry.alloc);
        self.placement += 1;
        true
    }

    fn compact(&mut self, index: usize) {
        self.placement += 1;
        let old_pixels = std::mem::take(&mut self.pages[index].pixels);
        let stride = self.size as usize * 4;
        let mut keys: Vec<(GlyphKey, u32, u32)> = self
            .entries
            .iter()
            .filter(|(_, entry)| entry.alloc[2] > 0 && entry.glyph.page == index as u32)
            .map(|(key, entry)| (key.clone(), entry.alloc[2], entry.alloc[3]))
            .collect();
        keys.sort_by(|left, right| right.2.cmp(&left.2).then_with(|| right.1.cmp(&left.1)));
        self.pages[index].reset();
        let mut overflow = Vec::new();
        for (key, alloc_width, alloc_height) in keys {
            let Some((x, y)) = self.pages[index].place_shelf(alloc_width, alloc_height, self.size)
            else {
                overflow.push(key);
                continue;
            };
            let entry = self
                .entries
                .get_mut(&key)
                .expect("the compacted entry exists");
            let width = entry.glyph.width as usize;
            let height = entry.glyph.height as usize;
            for row in 0..height {
                let source = (entry.alloc[1] as usize + row) * stride + entry.alloc[0] as usize * 4;
                let target = (y as usize + row) * stride + x as usize * 4;
                let length = width * 4;
                self.pages[index].pixels[target..target + length]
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
        for key in overflow {
            self.entries.remove(&key);
        }
        self.pages[index].revision += 1;
    }

    fn write(&mut self, page: usize, x: u32, y: u32, raster: &crate::engine::GlyphRaster) {
        let stride = self.size as usize * 4;
        match raster.content {
            GlyphContent::Mask => {
                for row in 0..raster.height {
                    for column in 0..raster.width {
                        let alpha = raster.pixels[(row * raster.width + column) as usize];
                        let offset = (y + row) as usize * stride + (x + column) as usize * 4;
                        let pixels = &mut self.pages[page].pixels;
                        pixels[offset] = alpha;
                        pixels[offset + 1] = alpha;
                        pixels[offset + 2] = alpha;
                        pixels[offset + 3] = alpha;
                    }
                }
            }
            GlyphContent::Color => {
                for row in 0..raster.height {
                    let source = (row * raster.width * 4) as usize;
                    let target = (y + row) as usize * stride + x as usize * 4;
                    let length = raster.width as usize * 4;
                    self.pages[page].pixels[target..target + length]
                        .copy_from_slice(&raster.pixels[source..source + length]);
                }
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{EditorMotion, TextEditor, TextFormat};

    fn format(size: f32) -> TextFormat {
        TextFormat {
            size,
            ..TextFormat::default()
        }
    }

    #[test]
    fn shapes_and_rasterizes_text() {
        let mut engine = TextEngine::new();
        let shaped = engine.shape("Hello", &format(32.0), None);
        assert!(shaped.size.width > 0.0);
        assert!(shaped.size.height > 0.0);
        assert!(!shaped.glyphs.is_empty());
        let physical = shaped.glyphs[0].physical(1.0);
        let mut atlas = GlyphAtlas::new(512);
        let before = atlas.revision();
        let entry = atlas.glyph(&mut engine, physical.key.clone());
        assert!(entry.width > 0 && entry.height > 0);
        assert!(entry.uv[0] >= 0.0 && entry.uv[2] <= atlas.size() as f32);
        assert!(atlas.revision() > before);
        let after = atlas.revision();
        let again = atlas.glyph(&mut engine, physical.key);
        assert_eq!(entry, again);
        assert_eq!(atlas.revision(), after);
    }

    #[test]
    fn wraps_to_max_width() {
        let mut engine = TextEngine::new();
        let wide = engine.shape("one two three four five", &format(32.0), None);
        let narrow = engine.shape("one two three four five", &format(32.0), Some(60.0));
        assert!(narrow.size.height > wide.size.height);
    }

    #[test]
    fn allocates_pages_compacts_and_evicts_lru() {
        let mut engine = TextEngine::new();
        let small = format(12.0);
        let mut atlas = GlyphAtlas::new(64);
        atlas.begin_frame();
        let mut seen = 0;
        let text: String = ('a'..='z').chain('A'..='Z').collect();
        let shaped = engine.shape(&text, &small, None);
        for glyph in &shaped.glyphs {
            let physical = glyph.physical(1.0);
            let entry = atlas.glyph(&mut engine, physical.key);
            if entry.width > 0 {
                assert!(entry.page < atlas.page_count());
                assert!(entry.uv[2] <= atlas.size() as f32);
                assert!(entry.uv[3] <= atlas.size() as f32);
                seen += 1;
            }
        }
        assert!(seen > 0);
        assert!(atlas.page_count() > 1);
        let revision = atlas.revision();
        for frame in 0..6 {
            atlas.begin_frame();
            let first = char::from(b'a' + frame * 2);
            let second = char::from(b'b' + frame * 2);
            let text = format!("{first}{second}");
            let shaped = engine.shape(&text, &small, None);
            for glyph in &shaped.glyphs {
                let physical = glyph.physical(1.0);
                let entry = atlas.glyph(&mut engine, physical.key);
                if entry.width > 0 {
                    assert!(entry.page < atlas.page_count());
                    assert!(entry.uv[2] <= atlas.size() as f32);
                    assert!(entry.uv[3] <= atlas.size() as f32);
                    seen += 1;
                }
            }
        }
        assert!(seen > 0);
        assert!(atlas.revision() > revision);
        assert!(atlas.page_count() <= atlas.max_pages);
    }

    #[test]
    fn rich_editor_applies_selection_patch_and_preserves_styles_while_editing() {
        let mut engine = TextEngine::new();
        let format = format(20.0);
        let mut editor = TextEditor::new(&mut engine, "Hello world", &format, Some(200.0));
        editor.select(0..5);
        let patch = crate::TextFormatPatch {
            color: Some(spes_color::Color::from_hex("#ff0000")),
            weight: Some(700),
            ..crate::TextFormatPatch::default()
        };
        assert!(editor.apply_patch(&patch));
        let spans = editor.formatted_spans();
        assert_eq!(spans.len(), 2);
        assert_eq!(spans[0].0, "Hello");
        assert_eq!(spans[0].1.weight, 700);
        assert_eq!(
            spans[0].1.color,
            Some(spes_color::Color::from_hex("#ff0000"))
        );
        assert_eq!(spans[1].0, " world");
        assert_eq!(spans[1].1.weight, 400);
        let layout = editor.layout(&mut engine, "Hello world", &format, Some(200.0));
        assert!(!layout.glyphs.is_empty());
        assert!(layout.glyphs.iter().any(|glyph| {
            glyph.metadata == 0 && glyph.color == Some(spes_color::Color::from_hex("#ff0000"))
        }));
        assert!(layout.caret.is_some());
        editor.select(5..5);
        assert!(editor.insert("!"));
        assert_eq!(editor.content(), "Hello! world");
        let spans = editor.formatted_spans();
        assert_eq!(spans.len(), 2);
        assert_eq!(spans[0].0, "Hello!");
        assert_eq!(spans[0].1.weight, 700);
        assert_eq!(spans[1].0, " world");
        assert_eq!(spans[1].1.weight, 400);
        editor.select(0..5);
        assert!(editor.apply_patch(&crate::TextFormatPatch {
            decoration: Some(crate::TextDecoration {
                underline: crate::UnderlineStyle::Single,
                ..crate::TextDecoration::default()
            }),
            ..crate::TextFormatPatch::default()
        }));
        editor.select(3..8);
        assert_eq!(editor.cut_selection().as_deref(), Some("lo! w"));
        assert_eq!(editor.content(), "Helorld");
        let layout = editor.layout(&mut engine, "Helorld", &format, Some(200.0));
        assert!(!layout.glyphs.is_empty());
        assert!(!layout.decorations.is_empty());
    }

    #[test]
    fn rich_editor_supports_cursor_motion_hit_testing_and_preedit() {
        let mut engine = TextEngine::new();
        let format = format(18.0);
        let mut editor = TextEditor::new(&mut engine, "alpha beta", &format, Some(120.0));
        editor.click(&mut engine, 200.0, 10.0, 120.0);
        assert_eq!(editor.selection_range(), None);
        editor.select_all();
        assert_eq!(editor.copy_selection().as_deref(), Some("alpha beta"));
        editor.move_cursor(&mut engine, EditorMotion::BufferStart, false);
        editor.move_cursor(&mut engine, EditorMotion::Right, true);
        editor.move_cursor(&mut engine, EditorMotion::Right, true);
        assert_eq!(editor.copy_selection().as_deref(), Some("al"));
        editor.set_preedit("ni");
        let layout = editor.layout(&mut engine, "alpha beta", &format, Some(120.0));
        assert!(editor.has_preedit());
        assert!(!layout.preedit.is_empty());
        assert_eq!(editor.content(), "nipha beta");
        assert!(editor.cancel_preedit());
        assert_eq!(editor.content(), "pha beta");
    }
}
