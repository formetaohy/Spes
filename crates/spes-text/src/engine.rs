use cosmic_text::{
    Align, Attrs, Buffer, CacheKey, Family, FeatureTag, FontFeatures, FontSystem, LayoutGlyph,
    LayoutRun, Metrics, Shaping, Stretch, Style, SwashCache, SwashContent, Weight, Wrap,
};
use spes_color::Color;
use spes_geometry::{Rect, Size};
use std::collections::{HashMap, HashSet};
use std::sync::Arc;
use std::sync::mpsc::{self, Sender};
use std::thread::{self, JoinHandle};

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

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash)]
pub enum UnderlineStyle {
    #[default]
    None,
    Single,
    Double,
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash)]
pub struct TextDecoration {
    pub underline: UnderlineStyle,
    pub strikethrough: bool,
    pub overline: bool,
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
    pub decoration: TextDecoration,
    pub decoration_color: Option<Color>,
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
            decoration: TextDecoration::default(),
            decoration_color: None,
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
pub struct ShapedDecoration {
    pub rect: Rect,
    pub color: Option<Color>,
    pub metadata: usize,
}

#[derive(Clone, Debug)]
pub struct ShapedText {
    pub size: Size,
    pub glyphs: Vec<ShapedGlyph>,
    pub decorations: Vec<ShapedDecoration>,
}

#[derive(Clone, Debug)]
pub struct ShapeRequest {
    pub spans: Vec<(String, TextFormat)>,
    pub max_width: Option<f32>,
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
    decoration: TextDecoration,
    decoration_color: Option<[u32; 4]>,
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
            decoration: format.decoration,
            decoration_color: format.decoration_color.map(|color| {
                [
                    color.r.to_bits(),
                    color.g.to_bits(),
                    color.b.to_bits(),
                    color.a.to_bits(),
                ]
            }),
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
    pool: Option<ShaperPool>,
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
            pool: None,
        }
    }

    pub fn prewarm(&mut self, requests: &[ShapeRequest]) {
        let mut seen = HashSet::new();
        let mut keys = Vec::new();
        let mut payloads = Vec::new();
        for request in requests {
            let key = ShapeKey {
                spans: request
                    .spans
                    .iter()
                    .map(|(text, format)| (text.clone(), FormatKey::new(format)))
                    .collect(),
                max_width_bits: request.max_width.map(f32::to_bits),
            };
            if self.cache.contains_key(&key) || !seen.insert(key.clone()) {
                continue;
            }
            keys.push(key);
            payloads.push(ShapePayload {
                spans: request.spans.clone(),
                max_width: request.max_width,
            });
        }
        if payloads.is_empty() {
            return;
        }
        if self.cache.len() + keys.len() >= 4096 {
            self.cache.clear();
        }
        let parallelism = thread::available_parallelism()
            .map(|value| value.get())
            .unwrap_or(1)
            .min(8);
        let worker_count = parallelism.min(payloads.len());
        let shaped = if worker_count > 1 {
            let pool = self.pool.get_or_insert_with(ShaperPool::default);
            pool.grow(&self.font_system, worker_count);
            pool.shape(payloads)
        } else {
            payloads
                .into_iter()
                .map(|payload| {
                    let borrowed: Vec<(&str, &TextFormat)> = payload
                        .spans
                        .iter()
                        .map(|(text, format)| (text.as_str(), format))
                        .collect();
                    shape_with_font_system(&mut self.font_system, &borrowed, payload.max_width)
                })
                .collect()
        };
        for (key, shaped) in keys.into_iter().zip(shaped) {
            self.cache.insert(key, Arc::new(shaped));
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
        resolve_family_in(&self.font_system, spec)
    }

    pub(crate) fn attrs<'a>(&self, format: &TextFormat, family: &'a FamilyChoice) -> Attrs<'a> {
        attrs_for(format, family)
    }

    fn shape_uncached(
        &mut self,
        spans: &[(&str, &TextFormat)],
        max_width: Option<f32>,
    ) -> ShapedText {
        shape_with_font_system(&mut self.font_system, spans, max_width)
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

fn resolve_family_in(font_system: &FontSystem, spec: Option<&str>) -> FamilyChoice {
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
        let available = font_system.db().faces().any(|face| {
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

fn attrs_for<'a>(format: &TextFormat, family: &'a FamilyChoice) -> Attrs<'a> {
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
    attrs = attrs.underline(match format.decoration.underline {
        UnderlineStyle::None => cosmic_text::UnderlineStyle::None,
        UnderlineStyle::Single => cosmic_text::UnderlineStyle::Single,
        UnderlineStyle::Double => cosmic_text::UnderlineStyle::Double,
    });
    if format.decoration.strikethrough {
        attrs = attrs.strikethrough();
    }
    if format.decoration.overline {
        attrs = attrs.overline();
    }
    if let Some(color) = format.decoration_color {
        let [red, green, blue, alpha] = color.to_rgba8();
        let color = cosmic_text::Color::rgba(red, green, blue, alpha);
        attrs = attrs
            .underline_color(color)
            .strikethrough_color(color)
            .overline_color(color);
    }
    attrs
}

fn shape_with_font_system(
    font_system: &mut FontSystem,
    spans: &[(&str, &TextFormat)],
    max_width: Option<f32>,
) -> ShapedText {
    if spans.iter().all(|(text, _)| text.is_empty()) {
        return ShapedText {
            size: Size::ZERO,
            glyphs: Vec::new(),
            decorations: Vec::new(),
        };
    }
    let base = spans[0].1;
    let line_height = base.line_height.unwrap_or(base.size * 1.25);
    let metrics = Metrics::new(base.size, line_height);
    let alignment = alignment(base.align);
    let wrap_mode = wrap(base.wrap);
    let families: Vec<FamilyChoice> = spans
        .iter()
        .map(|(_, format)| resolve_family_in(font_system, format.family.as_deref()))
        .collect();
    let attrs: Vec<Attrs<'_>> = spans
        .iter()
        .enumerate()
        .map(|(index, (_, format))| attrs_for(format, &families[index]).metadata(index))
        .collect();
    let default_attrs = Attrs::new()
        .weight(Weight(effective_attributes(base).0))
        .family(family_attr(&families[0]))
        .style(cosmic_style(effective_attributes(base).1))
        .stretch(cosmic_stretch(effective_attributes(base).2))
        .metrics(metrics);
    let mut buffer = Buffer::new(font_system, metrics);
    let mut buffer = buffer.borrow_with(font_system);
    buffer.set_size(max_width, None);
    buffer.set_wrap(wrap_mode);
    let styled = spans.iter().map(|(text, _)| *text).zip(attrs);
    buffer.set_rich_text(styled, &default_attrs, Shaping::Advanced, alignment);
    let mut glyphs = Vec::new();
    let mut decorations = Vec::new();
    let mut width = 0.0_f32;
    let mut height = 0.0_f32;
    let formats: Vec<&TextFormat> = spans.iter().map(|(_, format)| *format).collect();
    for run in buffer.layout_runs() {
        width = width.max(run.line_w);
        height = height.max(run.line_top + run.line_height);
        for glyph in run.glyphs {
            glyphs.push(ShapedGlyph {
                glyph: glyph.clone(),
                line_y: run.line_y,
            });
        }
        decorations.extend(collect_decorations(&run, &formats));
    }
    ShapedText {
        size: Size::new(width, height),
        glyphs,
        decorations,
    }
}

struct ShapePayload {
    spans: Vec<(String, TextFormat)>,
    max_width: Option<f32>,
}

enum ShaperJob {
    Shape {
        index: usize,
        spans: Vec<(String, TextFormat)>,
        max_width: Option<f32>,
        reply: Sender<(usize, ShapedText)>,
    },
    Stop,
}

struct ShaperWorker {
    sender: Sender<ShaperJob>,
    handle: Option<JoinHandle<()>>,
}

#[derive(Default)]
struct ShaperPool {
    workers: Vec<ShaperWorker>,
}

impl ShaperPool {
    fn grow(&mut self, font_system: &FontSystem, count: usize) {
        while self.workers.len() < count {
            let locale = font_system.locale().to_string();
            let db = font_system.db().clone();
            let (sender, receiver) = mpsc::channel::<ShaperJob>();
            let handle = thread::Builder::new()
                .name("spes-text-shaper".to_string())
                .spawn(move || {
                    let mut system = FontSystem::new_with_locale_and_db(locale, db);
                    while let Ok(job) = receiver.recv() {
                        match job {
                            ShaperJob::Shape {
                                index,
                                spans,
                                max_width,
                                reply,
                            } => {
                                let borrowed: Vec<(&str, &TextFormat)> = spans
                                    .iter()
                                    .map(|(text, format)| (text.as_str(), format))
                                    .collect();
                                let shaped =
                                    shape_with_font_system(&mut system, &borrowed, max_width);
                                let _ = reply.send((index, shaped));
                            }
                            ShaperJob::Stop => break,
                        }
                    }
                })
                .expect("the text shaper worker thread spawns");
            self.workers.push(ShaperWorker {
                sender,
                handle: Some(handle),
            });
        }
    }

    fn shape(&self, payloads: Vec<ShapePayload>) -> Vec<ShapedText> {
        let count = payloads.len();
        let (reply, receiver) = mpsc::channel();
        for (index, payload) in payloads.into_iter().enumerate() {
            let worker = &self.workers[index % self.workers.len()];
            worker
                .sender
                .send(ShaperJob::Shape {
                    index,
                    spans: payload.spans,
                    max_width: payload.max_width,
                    reply: reply.clone(),
                })
                .expect("the text shaper worker accepts jobs");
        }
        let mut results: Vec<Option<ShapedText>> = (0..count).map(|_| None).collect();
        for _ in 0..count {
            let (index, shaped) = receiver
                .recv()
                .expect("the text shaper worker returns shaped text");
            results[index] = Some(shaped);
        }
        results
            .into_iter()
            .map(|shaped| shaped.expect("every text shaping job completes"))
            .collect()
    }
}

impl Drop for ShaperPool {
    fn drop(&mut self) {
        for worker in &self.workers {
            let _ = worker.sender.send(ShaperJob::Stop);
        }
        for worker in &mut self.workers {
            if let Some(handle) = worker.handle.take() {
                let _ = handle.join();
            }
        }
    }
}

pub(crate) fn collect_decorations(
    run: &LayoutRun<'_>,
    formats: &[&TextFormat],
) -> Vec<ShapedDecoration> {
    let mut output = Vec::new();
    for span in run.decorations {
        let Some(first) = run.glyphs.get(span.glyph_range.start) else {
            continue;
        };
        let Some(format) = formats.get(first.metadata) else {
            continue;
        };
        let decoration = format.decoration;
        if decoration == TextDecoration::default() {
            continue;
        }
        let glyphs = &run.glyphs[span.glyph_range.clone()];
        let mut x_min = f32::INFINITY;
        let mut x_max = f32::NEG_INFINITY;
        for glyph in glyphs {
            x_min = x_min.min(glyph.x);
            x_max = x_max.max(glyph.x + glyph.w);
        }
        let width = x_max - x_min;
        if width <= 0.0 {
            continue;
        }
        let font_size = span.font_size;
        let data = &span.data;
        let mut push = |rect: Rect| {
            output.push(ShapedDecoration {
                rect,
                color: format.decoration_color,
                metadata: first.metadata,
            });
        };
        let underline_thickness = (data.underline_metrics.thickness * font_size)
            .max(1.0)
            .ceil();
        match decoration.underline {
            UnderlineStyle::None => {}
            UnderlineStyle::Single => {
                let y = run.line_y - data.underline_metrics.offset * font_size;
                push(Rect::new(x_min, y, width, underline_thickness));
            }
            UnderlineStyle::Double => {
                let y = run.line_y - data.underline_metrics.offset * font_size;
                push(Rect::new(x_min, y, width, underline_thickness));
                push(Rect::new(
                    x_min,
                    y + underline_thickness * 2.0,
                    width,
                    underline_thickness,
                ));
            }
        }
        if decoration.strikethrough {
            let thickness = (data.strikethrough_metrics.thickness * font_size)
                .max(1.0)
                .ceil();
            let y = run.line_y - data.strikethrough_metrics.offset * font_size;
            push(Rect::new(x_min, y, width, thickness));
        }
        if decoration.overline {
            let y = (run.line_y - data.ascent * font_size).max(run.line_top);
            push(Rect::new(x_min, y, width, underline_thickness));
        }
    }
    output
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
    fn prewarms_parallel_batches_into_cache() {
        let mut engine = TextEngine::new();
        let base = format(18.0);
        let requests: Vec<ShapeRequest> = (0..6)
            .map(|index| ShapeRequest {
                spans: vec![(format!("parallel warm {index}"), base.clone())],
                max_width: Some(120.0 + index as f32),
            })
            .collect();
        let before = engine.cache.len();
        engine.prewarm(&requests);
        assert!(engine.pool.is_some());
        assert!(engine.cache.len() >= before + requests.len());
        for request in &requests {
            let borrowed: Vec<(&str, &TextFormat)> = request
                .spans
                .iter()
                .map(|(text, format)| (text.as_str(), format))
                .collect();
            let shaped = engine.shape_spans(&borrowed, request.max_width);
            assert!(shaped.size.width > 0.0);
        }
        assert_eq!(engine.cache.len(), before + requests.len());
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
