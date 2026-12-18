use cosmic_text::{
    Align, Attrs, Buffer, CacheKey, Family, FontSystem, LayoutGlyph, Metrics, Shaping, SwashCache,
    SwashContent, Weight, Wrap,
};
use spes_geometry::Size;
use std::collections::HashMap;
use std::sync::Arc;

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum TextWrap {
    None,
    Word,
    Glyph,
    WordOrGlyph,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum TextAlign {
    Left,
    Center,
    Right,
}

#[derive(Clone, Debug, PartialEq)]
pub struct TextFormat {
    pub family: Option<String>,
    pub size: f32,
    pub line_height: Option<f32>,
    pub weight: u16,
    pub wrap: TextWrap,
    pub align: TextAlign,
}

impl Default for TextFormat {
    fn default() -> Self {
        Self {
            family: None,
            size: 16.0,
            line_height: None,
            weight: 400,
            wrap: TextWrap::WordOrGlyph,
            align: TextAlign::Left,
        }
    }
}

#[derive(Clone, Debug)]
pub struct ShapedGlyph {
    pub glyph: LayoutGlyph,
    pub line_y: f32,
}

#[derive(Clone, Debug)]
pub struct ShapedText {
    pub size: Size,
    pub glyphs: Vec<ShapedGlyph>,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum GlyphContent {
    Mask,
    Color,
}

#[derive(Clone, Debug)]
pub struct GlyphRaster {
    pub width: u32,
    pub height: u32,
    pub left: i32,
    pub top: i32,
    pub content: GlyphContent,
    pub pixels: Vec<u8>,
}

#[derive(Clone, Debug, PartialEq, Eq, Hash)]
struct ShapeKey {
    text: String,
    family: Option<String>,
    size_bits: u32,
    line_height_bits: Option<u32>,
    weight: u16,
    wrap: TextWrap,
    align: TextAlign,
    max_width_bits: Option<u32>,
}

pub(crate) enum FamilyChoice {
    SansSerif,
    Serif,
    Monospace,
    Cursive,
    Fantasy,
    Name(String),
}

pub struct TextEngine {
    pub(crate) font_system: FontSystem,
    swash: SwashCache,
    cache: HashMap<ShapeKey, Arc<ShapedText>>,
}

impl Default for TextEngine {
    fn default() -> Self {
        Self::new()
    }
}

impl TextEngine {
    pub fn new() -> Self {
        Self {
            font_system: FontSystem::new(),
            swash: SwashCache::new(),
            cache: HashMap::new(),
        }
    }

    pub fn shape(
        &mut self,
        text: &str,
        format: &TextFormat,
        max_width: Option<f32>,
    ) -> Arc<ShapedText> {
        let key = ShapeKey {
            text: text.to_string(),
            family: format.family.clone(),
            size_bits: format.size.to_bits(),
            line_height_bits: format.line_height.map(f32::to_bits),
            weight: format.weight,
            wrap: format.wrap,
            align: format.align,
            max_width_bits: max_width.map(f32::to_bits),
        };
        if let Some(shaped) = self.cache.get(&key) {
            return shaped.clone();
        }
        if self.cache.len() >= 4096 {
            self.cache.clear();
        }
        let shaped = Arc::new(self.shape_uncached(text, format, max_width));
        self.cache.insert(key, shaped.clone());
        shaped
    }

    pub(crate) fn resolve_family(&self, spec: Option<&str>) -> FamilyChoice {
        let Some(spec) = spec else {
            return FamilyChoice::SansSerif;
        };
        for candidate in spec
            .split(',')
            .map(str::trim)
            .filter(|name| !name.is_empty())
        {
            match candidate.to_ascii_lowercase().as_str() {
                "sans-serif" | "system-ui" | "ui-sans-serif" => return FamilyChoice::SansSerif,
                "serif" | "ui-serif" => return FamilyChoice::Serif,
                "monospace" | "ui-monospace" => return FamilyChoice::Monospace,
                "cursive" => return FamilyChoice::Cursive,
                "fantasy" => return FamilyChoice::Fantasy,
                _ => {}
            }
            let available = self.font_system.db().faces().any(|face| {
                face.families
                    .iter()
                    .any(|(name, _)| name.eq_ignore_ascii_case(candidate))
            });
            if available {
                return FamilyChoice::Name(candidate.to_string());
            }
        }
        FamilyChoice::SansSerif
    }

    pub(crate) fn attrs<'a>(&self, format: &TextFormat, family: &'a FamilyChoice) -> Attrs<'a> {
        let family = match family {
            FamilyChoice::SansSerif => Family::SansSerif,
            FamilyChoice::Serif => Family::Serif,
            FamilyChoice::Monospace => Family::Monospace,
            FamilyChoice::Cursive => Family::Cursive,
            FamilyChoice::Fantasy => Family::Fantasy,
            FamilyChoice::Name(name) => Family::Name(name.as_str()),
        };
        Attrs::new().weight(Weight(format.weight)).family(family)
    }

    fn shape_uncached(
        &mut self,
        text: &str,
        format: &TextFormat,
        max_width: Option<f32>,
    ) -> ShapedText {
        if text.is_empty() {
            return ShapedText {
                size: Size::ZERO,
                glyphs: Vec::new(),
            };
        }
        let line_height = format.line_height.unwrap_or(format.size * 1.25);
        let metrics = Metrics::new(format.size, line_height);
        let family = self.resolve_family(format.family.as_deref());
        let attrs = self.attrs(format, &family);
        let alignment = alignment(format.align);
        let mut buffer = Buffer::new(&mut self.font_system, metrics);
        let mut buffer = buffer.borrow_with(&mut self.font_system);
        buffer.set_size(max_width, None);
        buffer.set_wrap(wrap(format.wrap));
        buffer.set_text(text, &attrs, Shaping::Advanced, alignment);
        let mut glyphs = Vec::new();
        let mut width = 0.0_f32;
        let mut height = 0.0_f32;
        for run in buffer.layout_runs() {
            width = width.max(run.line_w);
            height = height.max(run.line_top + run.line_height);
            for glyph in run.glyphs {
                glyphs.push(ShapedGlyph {
                    glyph: glyph.clone(),
                    line_y: run.line_y,
                });
            }
        }
        ShapedText {
            size: Size::new(width, height),
            glyphs,
        }
    }

    pub fn rasterize(&mut self, key: CacheKey) -> GlyphRaster {
        let image = self
            .swash
            .get_image(&mut self.font_system, key)
            .as_ref()
            .expect("the glyph rasterizes from an available font");
        let content = match image.content {
            SwashContent::Mask => GlyphContent::Mask,
            SwashContent::Color => GlyphContent::Color,
            SwashContent::SubpixelMask => panic!("subpixel glyph masks are not supported"),
        };
        GlyphRaster {
            width: image.placement.width,
            height: image.placement.height,
            left: image.placement.left,
            top: image.placement.top,
            content,
            pixels: image.data.clone(),
        }
    }
}

pub(crate) fn wrap(value: TextWrap) -> Wrap {
    match value {
        TextWrap::None => Wrap::None,
        TextWrap::Word => Wrap::Word,
        TextWrap::Glyph => Wrap::Glyph,
        TextWrap::WordOrGlyph => Wrap::WordOrGlyph,
    }
}

pub(crate) fn alignment(value: TextAlign) -> Option<Align> {
    match value {
        TextAlign::Left => None,
        TextAlign::Center => Some(Align::Center),
        TextAlign::Right => Some(Align::Right),
    }
}
