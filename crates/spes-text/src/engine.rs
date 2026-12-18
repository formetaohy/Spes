use cosmic_text::{
    Align, Attrs, Buffer, CacheKey, Family, FeatureTag, FontFeatures, FontSystem, LayoutGlyph,
    Metrics, Shaping, Stretch, Style, SwashCache, SwashContent, Weight, Wrap,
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

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum FontStyle {
    Normal,
    Italic,
    Oblique,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum FontStretch {
    UltraCondensed,
    ExtraCondensed,
    Condensed,
    SemiCondensed,
    Normal,
    SemiExpanded,
    Expanded,
    ExtraExpanded,
    UltraExpanded,
}

impl FontStretch {
    pub fn from_percent(percent: f32) -> Self {
        assert!(
            percent.is_finite() && (50.0..=200.0).contains(&percent),
            "font stretch lies between 50 and 200 percent"
        );
        let candidates = [
            (50.0, Self::UltraCondensed),
            (62.5, Self::ExtraCondensed),
            (75.0, Self::Condensed),
            (87.5, Self::SemiCondensed),
            (100.0, Self::Normal),
            (112.5, Self::SemiExpanded),
            (125.0, Self::Expanded),
            (150.0, Self::ExtraExpanded),
            (200.0, Self::UltraExpanded),
        ];
        candidates
            .into_iter()
            .min_by(|left, right| {
                (left.0 - percent)
                    .abs()
                    .total_cmp(&(right.0 - percent).abs())
            })
            .expect("font stretch candidates exist")
            .1
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub struct FontFeature {
    pub tag: [u8; 4],
    pub value: u32,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub struct FontVariation {
    tag: [u8; 4],
    value_bits: u32,
}

impl FontVariation {
    pub fn new(tag: [u8; 4], value: f32) -> Self {
        assert!(
            value.is_finite(),
            "a font variation value is a finite number"
        );
        Self {
            tag,
            value_bits: value.to_bits(),
        }
    }

    pub fn tag(&self) -> [u8; 4] {
        self.tag
    }

    pub fn value(&self) -> f32 {
        f32::from_bits(self.value_bits)
    }
}

#[derive(Clone, Debug, PartialEq)]
pub struct TextFormat {
    pub family: Option<String>,
    pub size: f32,
    pub line_height: Option<f32>,
    pub weight: u16,
    pub style: FontStyle,
    pub stretch: FontStretch,
    pub features: Vec<FontFeature>,
    pub variations: Vec<FontVariation>,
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
            style: FontStyle::Normal,
            stretch: FontStretch::Normal,
            features: Vec::new(),
            variations: Vec::new(),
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
struct FormatKey {
    family: Option<String>,
    size_bits: u32,
    line_height_bits: Option<u32>,
    weight: u16,
    style: FontStyle,
    stretch: FontStretch,
    features: Vec<FontFeature>,
    variations: Vec<FontVariation>,
    wrap: TextWrap,
    align: TextAlign,
}

impl FormatKey {
    fn new(format: &TextFormat) -> Self {
        Self {
            family: format.family.clone(),
            size_bits: format.size.to_bits(),
            line_height_bits: format.line_height.map(f32::to_bits),
            weight: format.weight,
            style: format.style,
            stretch: format.stretch,
            features: format.features.clone(),
            variations: format.variations.clone(),
            wrap: format.wrap,
            align: format.align,
        }
    }
}

#[derive(Clone, Debug, PartialEq, Eq, Hash)]
struct ShapeKey {
    spans: Vec<(String, FormatKey)>,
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
        self.shape_spans(&[(text, format)], max_width)
    }

    pub fn shape_spans(
        &mut self,
        spans: &[(&str, &TextFormat)],
        max_width: Option<f32>,
    ) -> Arc<ShapedText> {
        assert!(!spans.is_empty(), "shaped text carries at least one span");
        let key = ShapeKey {
            spans: spans
                .iter()
                .map(|(text, format)| ((*text).to_string(), FormatKey::new(format)))
                .collect(),
            max_width_bits: max_width.map(f32::to_bits),
        };
        if let Some(shaped) = self.cache.get(&key) {
            return shaped.clone();
        }
        if self.cache.len() >= 4096 {
            self.cache.clear();
        }
        let shaped = Arc::new(self.shape_uncached(spans, max_width));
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
        let family = family_attr(family);
        let (weight, style, stretch) = effective_attributes(format);
        let mut attrs = Attrs::new()
            .weight(Weight(weight))
            .family(family)
            .style(cosmic_style(style))
            .stretch(cosmic_stretch(stretch))
            .metrics(Metrics::new(
                format.size,
                format.line_height.unwrap_or(format.size * 1.25),
            ));
        if !format.features.is_empty() {
            let mut features = FontFeatures::new();
            for feature in &format.features {
                features.set(FeatureTag::new(&feature.tag), feature.value);
            }
            attrs = attrs.font_features(features);
        }
        attrs
    }

    fn shape_uncached(
        &mut self,
        spans: &[(&str, &TextFormat)],
        max_width: Option<f32>,
    ) -> ShapedText {
        if spans.iter().all(|(text, _)| text.is_empty()) {
            return ShapedText {
                size: Size::ZERO,
                glyphs: Vec::new(),
            };
        }
        let base = spans[0].1;
        let line_height = base.line_height.unwrap_or(base.size * 1.25);
        let metrics = Metrics::new(base.size, line_height);
        let alignment = alignment(base.align);
        let wrap_mode = wrap(base.wrap);
        let families: Vec<FamilyChoice> = spans
            .iter()
            .map(|(_, format)| self.resolve_family(format.family.as_deref()))
            .collect();
        let attrs: Vec<Attrs<'_>> = spans
            .iter()
            .enumerate()
            .map(|(index, (_, format))| self.attrs(format, &families[index]).metadata(index))
            .collect();
        let default_attrs = Attrs::new()
            .weight(Weight(effective_attributes(base).0))
            .family(family_attr(&families[0]))
            .style(cosmic_style(effective_attributes(base).1))
            .stretch(cosmic_stretch(effective_attributes(base).2))
            .metrics(metrics);
        let mut buffer = Buffer::new(&mut self.font_system, metrics);
        let mut buffer = buffer.borrow_with(&mut self.font_system);
        buffer.set_size(max_width, None);
        buffer.set_wrap(wrap_mode);
        let styled = spans.iter().map(|(text, _)| *text).zip(attrs);
        buffer.set_rich_text(styled, &default_attrs, Shaping::Advanced, alignment);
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

fn family_attr(family: &FamilyChoice) -> Family<'_> {
    match family {
        FamilyChoice::SansSerif => Family::SansSerif,
        FamilyChoice::Serif => Family::Serif,
        FamilyChoice::Monospace => Family::Monospace,
        FamilyChoice::Cursive => Family::Cursive,
        FamilyChoice::Fantasy => Family::Fantasy,
        FamilyChoice::Name(name) => Family::Name(name.as_str()),
    }
}

fn effective_attributes(format: &TextFormat) -> (u16, FontStyle, FontStretch) {
    let mut weight = format.weight;
    let mut style = format.style;
    let mut stretch = format.stretch;
    for variation in &format.variations {
        let value = variation.value();
        match &variation.tag {
            b"wght" => weight = value.round().clamp(1.0, 1000.0) as u16,
            b"wdth" => stretch = FontStretch::from_percent(value),
            b"ital" => {
                if value >= 0.5 {
                    style = FontStyle::Italic;
                } else if style == FontStyle::Italic {
                    style = FontStyle::Normal;
                }
            }
            b"slnt" => {
                if value != 0.0 {
                    style = FontStyle::Oblique;
                } else if style == FontStyle::Oblique {
                    style = FontStyle::Normal;
                }
            }
            tag => panic!(
                "the variable font axis {:?} is not supported by the text engine",
                String::from_utf8_lossy(tag)
            ),
        }
    }
    (weight, style, stretch)
}

fn cosmic_style(style: FontStyle) -> Style {
    match style {
        FontStyle::Normal => Style::Normal,
        FontStyle::Italic => Style::Italic,
        FontStyle::Oblique => Style::Oblique,
    }
}

fn cosmic_stretch(stretch: FontStretch) -> Stretch {
    match stretch {
        FontStretch::UltraCondensed => Stretch::UltraCondensed,
        FontStretch::ExtraCondensed => Stretch::ExtraCondensed,
        FontStretch::Condensed => Stretch::Condensed,
        FontStretch::SemiCondensed => Stretch::SemiCondensed,
        FontStretch::Normal => Stretch::Normal,
        FontStretch::SemiExpanded => Stretch::SemiExpanded,
        FontStretch::Expanded => Stretch::Expanded,
        FontStretch::ExtraExpanded => Stretch::ExtraExpanded,
        FontStretch::UltraExpanded => Stretch::UltraExpanded,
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

#[cfg(test)]
mod tests {
    use super::*;

    fn format(size: f32) -> TextFormat {
        TextFormat {
            size,
            ..TextFormat::default()
        }
    }

    #[test]
    fn shapes_multiple_spans_with_distinct_formats() {
        let mut engine = TextEngine::new();
        let regular = format(20.0);
        let bold = TextFormat {
            weight: 700,
            style: FontStyle::Italic,
            stretch: FontStretch::Condensed,
            features: vec![FontFeature {
                tag: *b"liga",
                value: 0,
            }],
            ..format(20.0)
        };
        let shaped = engine.shape_spans(&[("Hello ", &regular), ("world", &bold)], None);
        assert!(shaped.size.width > 0.0);
        assert!(shaped.glyphs.iter().all(|glyph| glyph.glyph.metadata < 2));
    }

    #[test]
    fn variable_time_axes_apply_standard_coordinates() {
        let mut engine = TextEngine::new();
        let base = format(24.0);
        let bold = TextFormat {
            variations: vec![FontVariation::new(*b"wght", 700.0)],
            ..base.clone()
        };
        let regular = engine.shape("Variable", &base, None);
        let heavy = engine.shape("Variable", &bold, None);
        assert!(regular.size.width > 0.0);
        assert!(heavy.size.width > 0.0);
    }
}
