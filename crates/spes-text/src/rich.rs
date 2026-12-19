use crate::accessibility::{TextAccessibilityLayout, rich_leaf_accessibility};
use crate::editor::EditorMotion;
use crate::engine::{
    FontFeature, FontStretch, FontStyle, FontVariation, ShapeBrush, ShapedText, TextAlign,
    TextDecoration, TextDisplayMap, TextEngine, TextFormat, UnderlineStyle,
};
use parley::editing::{Cursor, Selection};
use parley::{Affinity, Layout};
use spes_color::{Color, ColorScheme};
use spes_data::{
    RichBlock, RichCell, RichDocument, RichList, RichParagraph, RichRow, RichRun, RichStyle,
    RichTable, TextAlign as RichAlign, Value, normalize_runs, push_run,
};
use spes_geometry::{Point, Rect, Size};
use std::cmp::Ordering;
use std::ops::Range;
use std::sync::Arc;
use unicode_segmentation::UnicodeSegmentation;

const UNDO_LIMIT: usize = 128;

impl RichLeafLayout {
    pub fn accessibility_layout(&self) -> TextAccessibilityLayout {
        rich_leaf_accessibility(self)
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct RichDocumentPos {
    pub leaf: usize,
    pub byte: usize,
}

#[derive(Clone, Debug, PartialEq)]
pub struct RichLayoutRect {
    pub rect: Rect,
    pub color: Color,
    pub radius: f32,
}

#[derive(Clone, Debug)]
pub struct RichLeafSpan {
    pub text: String,
    pub format: TextFormat,
    pub background: Option<Color>,
}

#[derive(Clone, Debug)]
pub struct RichLeafLayout {
    pub origin: Point,
    pub width: f32,
    pub size: Size,
    pub text: String,
    pub spans: Vec<RichLeafSpan>,
    pub format: TextFormat,
    pub shaped: Arc<ShapedText>,
    pub align: TextAlign,
}

#[derive(Clone, Debug)]
pub struct RichStaticText {
    pub origin: Point,
    pub spans: Vec<RichLeafSpan>,
    pub shaped: Arc<ShapedText>,
}

#[derive(Clone, Debug, PartialEq)]
pub enum RichOutlineKind {
    Paragraph,
    Heading(u8),
    CodeBlock,
    List {
        ordered: bool,
        start: u64,
    },
    ListItem,
    Table,
    TableRow,
    TableCell {
        header: bool,
    },
    Quote,
    Link {
        target: String,
        leaf: usize,
        range: Range<usize>,
    },
}

#[derive(Clone, Debug, PartialEq)]
pub struct RichOutlineNode {
    pub key: u64,
    pub parent: Option<usize>,
    pub kind: RichOutlineKind,
    pub rect: Rect,
    pub leaves: Range<usize>,
}

#[derive(Clone, Debug)]
pub struct RichDocumentLayout {
    pub size: Size,
    pub rects: Vec<RichLayoutRect>,
    pub leaves: Vec<RichLeafLayout>,
    pub static_texts: Vec<RichStaticText>,
    pub outline: Vec<RichOutlineNode>,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct RichTableContext {
    pub rows: usize,
    pub columns: usize,
    pub row: usize,
    pub column: usize,
    pub header_row: bool,
    pub alignments: Vec<Option<RichAlign>>,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum RichBlockKind {
    Paragraph,
    Heading(u8),
    Code,
    List { ordered: bool },
    Quote,
}

fn parse_style_color(value: &Value, scheme: ColorScheme) -> Option<Color> {
    let Value::Text(text) = value else {
        return None;
    };
    Color::try_parse_with_scheme(text, scheme)
}

fn style_number(value: &Value) -> Option<f32> {
    match value {
        Value::Float(number) => Some(*number as f32),
        Value::Int(number) => Some(*number as f32),
        Value::Text(text) => text.parse::<f32>().ok(),
        _ => None,
    }
}

fn style_font_stretch(name: &str) -> Option<FontStretch> {
    match name.trim().to_ascii_lowercase().as_str() {
        "ultra_condensed" => Some(FontStretch::UltraCondensed),
        "extra_condensed" => Some(FontStretch::ExtraCondensed),
        "condensed" => Some(FontStretch::Condensed),
        "semi_condensed" => Some(FontStretch::SemiCondensed),
        "normal" => Some(FontStretch::Normal),
        "semi_expanded" => Some(FontStretch::SemiExpanded),
        "expanded" => Some(FontStretch::Expanded),
        "extra_expanded" => Some(FontStretch::ExtraExpanded),
        "ultra_expanded" => Some(FontStretch::UltraExpanded),
        _ => None,
    }
}

fn style_decoration(value: &str) -> TextDecoration {
    let mut decoration = TextDecoration::default();
    for token in value
        .split(|character: char| character.is_whitespace() || character == '|')
        .filter(|token| !token.is_empty())
    {
        match token {
            "none" => {
                decoration = TextDecoration::default();
            }
            "underline" => decoration.underline = UnderlineStyle::Single,
            "double_underline" => decoration.underline = UnderlineStyle::Double,
            "strikethrough" | "line_through" | "line-through" => {
                decoration.strikethrough = true;
            }
            "overline" => decoration.overline = true,
            _ => {}
        }
    }
    decoration
}

fn tag_from_str(text: &str) -> Option<[u8; 4]> {
    let bytes = text.as_bytes();
    let tag = [
        *bytes.first()?,
        *bytes.get(1)?,
        *bytes.get(2)?,
        *bytes.get(3)?,
    ];
    (bytes.len() == 4).then_some(tag)
}

fn rich_format(
    style: &RichStyle,
    base: &TextFormat,
    scheme: ColorScheme,
) -> (TextFormat, Option<Color>) {
    let mut format = base.clone();
    let mut background = None;
    let mut explicit_color = false;
    let mut link = false;
    for (key, value) in style {
        match key.as_str() {
            "color" => {
                if let Some(color) = parse_style_color(value, scheme) {
                    format.color = Some(color);
                    explicit_color = true;
                }
            }
            "background_color" => {
                background = parse_style_color(value, scheme);
            }
            "font_family" => {
                if let Value::Text(family) = value
                    && !family.is_empty()
                {
                    format.family = Some(family.clone());
                }
            }
            "font_size" => {
                if let Some(size) = style_number(value)
                    && size > 0.0
                {
                    format.size = size;
                }
            }
            "line_height" => {
                if let Some(height) = style_number(value)
                    && height > 0.0
                {
                    format.line_height = Some(height);
                }
            }
            "letter_spacing" => {
                if let Some(spacing) = style_number(value) {
                    format.letter_spacing = spacing;
                }
            }
            "word_spacing" => {
                if let Some(spacing) = style_number(value) {
                    format.word_spacing = spacing;
                }
            }
            "font_weight" => {
                if let Some(weight) = style_number(value)
                    && weight > 0.0
                {
                    format.weight = weight.round().clamp(1.0, 1000.0) as u16;
                }
            }
            "font_style" => {
                if let Value::Text(name) = value {
                    format.style = match name.as_str() {
                        "normal" => FontStyle::Normal,
                        "italic" => FontStyle::Italic,
                        "oblique" => FontStyle::Oblique,
                        _ => format.style,
                    };
                }
            }
            "font_stretch" => {
                if let Value::Text(name) = value
                    && let Some(stretch) = style_font_stretch(name)
                {
                    format.stretch = stretch;
                }
            }
            "font_features" => {
                if let Value::Table(table) = value {
                    format.features = table
                        .iter()
                        .filter_map(|(name, value)| {
                            let tag = tag_from_str(name)?;
                            let number = match value {
                                Value::Int(number) => u32::try_from(*number).ok()?,
                                Value::Bool(flag) => u32::from(*flag),
                                _ => return None,
                            };
                            Some(FontFeature { tag, value: number })
                        })
                        .collect();
                }
            }
            "font_variations" => {
                if let Value::Table(table) = value {
                    format.variations = table
                        .iter()
                        .filter_map(|(name, value)| {
                            let tag = tag_from_str(name)?;
                            let number = style_number(value)?;
                            Some(FontVariation::new(tag, number))
                        })
                        .collect();
                }
            }
            "text_decoration" => {
                if let Value::Text(tokens) = value {
                    format.decoration = style_decoration(tokens);
                }
            }
            "text_decoration_color" => {
                if let Some(color) = parse_style_color(value, scheme) {
                    format.decoration_color = Some(color);
                }
            }
            "link" => {
                if let Value::Text(value) = value
                    && !value.is_empty()
                {
                    link = true;
                }
            }
            _ => {}
        }
    }
    if link {
        if !explicit_color {
            format.color = Some(Color::from_rgba8(48, 105, 215, 255));
        }
        if format.decoration.underline == UnderlineStyle::None {
            format.decoration.underline = UnderlineStyle::Single;
        }
    }
    (format, background)
}

fn line_height(format: &TextFormat) -> f32 {
    format.line_height.unwrap_or(format.size * 1.25)
}

fn map_align(align: RichAlign) -> TextAlign {
    match align {
        RichAlign::Left => TextAlign::Left,
        RichAlign::Justify => TextAlign::Justify,
        RichAlign::Center => TextAlign::Center,
        RichAlign::Right => TextAlign::Right,
    }
}

fn paragraph_spans(
    paragraph: &RichParagraph,
    base: &TextFormat,
    scheme: ColorScheme,
) -> (String, Vec<RichLeafSpan>) {
    let mut text = String::new();
    let mut spans: Vec<RichLeafSpan> = Vec::new();
    for run in &paragraph.runs {
        let (format, background) = rich_format(&run.style, base, scheme);
        text.push_str(&run.text);
        if let Some(last) = spans.last_mut()
            && last.format == format
            && last.background == background
        {
            last.text.push_str(&run.text);
            continue;
        }
        spans.push(RichLeafSpan {
            text: run.text.clone(),
            format,
            background,
        });
    }
    if spans.is_empty() {
        spans.push(RichLeafSpan {
            text: String::new(),
            format: base.clone(),
            background: None,
        });
    }
    (text, spans)
}

const OUTLINE_ROOT_KEY: u64 = 0xcbf29ce484222325;
const OUTLINE_TAG_BLOCK: u8 = 1;
const OUTLINE_TAG_ITEM: u8 = 2;
const OUTLINE_TAG_ROW: u8 = 3;
const OUTLINE_TAG_CELL: u8 = 4;
const OUTLINE_TAG_LINK: u8 = 5;

fn outline_key(parent: u64, tag: u8, index: usize) -> u64 {
    let mut hash = parent ^ 0x100000001b3;
    hash ^= u64::from(tag);
    hash = hash.wrapping_mul(0x100000001b3);
    hash ^= index as u64;
    hash.wrapping_mul(0x9e3779b97f4a7c15)
}

fn paragraph_links(paragraph: &RichParagraph) -> Vec<(Range<usize>, String)> {
    let mut links: Vec<(Range<usize>, String)> = Vec::new();
    let mut offset = 0usize;
    for run in &paragraph.runs {
        let start = offset;
        offset += run.text.len();
        let Some(Value::Text(target)) = run.style.get("link") else {
            continue;
        };
        if target.is_empty() || start >= offset {
            continue;
        }
        if let Some((range, previous)) = links.last_mut()
            && range.end == start
            && *previous == *target
        {
            range.end = offset;
        } else {
            links.push((start..offset, target.clone()));
        }
    }
    links
}

fn leaf_map(leaf: &RichLeafLayout) -> Option<TextDisplayMap> {
    TextDisplayMap::new(&leaf.text, leaf.format.transform, false)
}

fn leaf_display_byte(leaf: &RichLeafLayout, byte: usize) -> usize {
    leaf_map(leaf).map_or(byte, |map| map.to_display(byte))
}

fn leaf_real_byte(leaf: &RichLeafLayout, byte: usize) -> usize {
    leaf_map(leaf).map_or(byte, |map| map.to_real(byte))
}

fn leaf_range_rects(
    engine: &mut TextEngine,
    leaf: &RichLeafLayout,
    range: Range<usize>,
) -> Vec<Rect> {
    let start = clamp_byte(&leaf.text, range.start);
    let end = clamp_byte(&leaf.text, range.end);
    if start >= end {
        return Vec::new();
    }
    let start = leaf_display_byte(leaf, start);
    let end = leaf_display_byte(leaf, end);
    let layout = build_leaf_parley(engine, leaf);
    let selection = Selection::new(
        Cursor::from_byte_index(&layout, start, Affinity::Downstream),
        Cursor::from_byte_index(&layout, end, Affinity::Downstream),
    );
    let mut rects = Vec::new();
    selection.geometry_with(&layout, |bbox, _| {
        rects.push(rect_from_bbox(bbox));
    });
    rects
}

#[derive(Clone, Copy)]
struct LayoutArea<'a> {
    x: f32,
    y: f32,
    width: f32,
    base: &'a TextFormat,
    fallback_align: Option<RichAlign>,
    scheme: ColorScheme,
}

struct Layouter<'a> {
    engine: &'a mut TextEngine,
    rects: Vec<RichLayoutRect>,
    leaves: Vec<RichLeafLayout>,
    static_texts: Vec<RichStaticText>,
    outline: Vec<RichOutlineNode>,
}

impl Layouter<'_> {
    fn reserve_outline(&mut self, key: u64, parent: Option<usize>, kind: RichOutlineKind) -> usize {
        let index = self.outline.len();
        self.outline.push(RichOutlineNode {
            key,
            parent,
            kind,
            rect: Rect::ZERO,
            leaves: 0..0,
        });
        index
    }

    fn shape_spans(&mut self, spans: &[RichLeafSpan], width: f32) -> Arc<ShapedText> {
        let borrowed: Vec<(&str, &TextFormat)> = spans
            .iter()
            .map(|span| (span.text.as_str(), &span.format))
            .collect();
        self.engine.shape_spans(&borrowed, Some(width))
    }

    fn shape_single(&mut self, text: &str, format: &TextFormat) -> Arc<ShapedText> {
        self.engine.shape(text, format, None)
    }

    fn layout_blocks(
        &mut self,
        blocks: &[RichBlock],
        parent: Option<usize>,
        parent_key: u64,
        area: &LayoutArea<'_>,
    ) -> f32 {
        let gap = area.base.size * 0.45;
        let mut cursor = area.y;
        for (index, block) in blocks.iter().enumerate() {
            if index > 0 {
                cursor += gap;
            }
            let key = outline_key(parent_key, OUTLINE_TAG_BLOCK, index);
            let block_area = LayoutArea { y: cursor, ..*area };
            cursor += self.layout_block(block, parent, key, &block_area);
        }
        cursor - area.y
    }

    fn layout_block(
        &mut self,
        block: &RichBlock,
        parent: Option<usize>,
        key: u64,
        area: &LayoutArea<'_>,
    ) -> f32 {
        let LayoutArea {
            x, y, width, base, ..
        } = *area;
        let first_leaf = self.leaves.len();
        match block {
            RichBlock::Paragraph(paragraph) => {
                let outline = self.reserve_outline(key, parent, RichOutlineKind::Paragraph);
                let height = self.layout_paragraph(paragraph, outline, key, area);
                self.outline[outline].rect = Rect::new(x, y, width, height);
                self.outline[outline].leaves = first_leaf..self.leaves.len();
                height
            }
            RichBlock::Heading { level, paragraph } => {
                let scale = match level {
                    1 => 1.9,
                    2 => 1.6,
                    3 => 1.35,
                    4 => 1.2,
                    5 => 1.1,
                    _ => 1.0,
                };
                let mut heading = base.clone();
                heading.size = base.size * scale;
                heading.weight = base.weight.max(700);
                let outline = self.reserve_outline(key, parent, RichOutlineKind::Heading(*level));
                let heading_area = LayoutArea {
                    base: &heading,
                    ..*area
                };
                let height = self.layout_paragraph(paragraph, outline, key, &heading_area);
                self.outline[outline].rect = Rect::new(x, y, width, height);
                self.outline[outline].leaves = first_leaf..self.leaves.len();
                height
            }
            RichBlock::CodeBlock { text, .. } => {
                let outline = self.reserve_outline(key, parent, RichOutlineKind::CodeBlock);
                let padding = base.size * 0.45;
                let inner_width = (width - padding * 2.0).max(1.0);
                let mut format = base.clone();
                format.family = Some("monospace".to_string());
                format.size = base.size * 0.95;
                format.align = TextAlign::Left;
                let shaped = self.shape_single(text, &format);
                let height = shaped.size.height.max(line_height(&format));
                let total = height + padding * 2.0;
                let fallback = base.color.unwrap_or(Color::WHITE);
                self.rects.push(RichLayoutRect {
                    rect: Rect::new(x, y, width, total),
                    color: fallback.with_alpha(0.08),
                    radius: 4.0,
                });
                let leaf = RichLeafLayout {
                    origin: Point::new(x + padding, y + padding),
                    width: inner_width,
                    size: Size::new(shaped.size.width, height),
                    text: text.clone(),
                    spans: vec![RichLeafSpan {
                        text: text.clone(),
                        format: format.clone(),
                        background: None,
                    }],
                    format,
                    shaped,
                    align: TextAlign::Left,
                };
                self.leaves.push(leaf);
                self.outline[outline].rect = Rect::new(x, y, width, total);
                self.outline[outline].leaves = first_leaf..self.leaves.len();
                total
            }
            RichBlock::BlockQuote(blocks) => {
                let outline = self.reserve_outline(key, parent, RichOutlineKind::Quote);
                let indent = base.size;
                let quote_area = LayoutArea {
                    x: x + indent,
                    width: (width - indent).max(1.0),
                    ..*area
                };
                let height = self.layout_blocks(blocks, Some(outline), key, &quote_area);
                let fallback = base.color.unwrap_or(Color::WHITE);
                let total = height.max(line_height(base));
                self.rects.push(RichLayoutRect {
                    rect: Rect::new(x, y, 3.0, total),
                    color: fallback.with_alpha(0.35),
                    radius: 1.5,
                });
                self.outline[outline].rect = Rect::new(x, y, width, total);
                self.outline[outline].leaves = first_leaf..self.leaves.len();
                total
            }
            RichBlock::List(list) => {
                let outline = self.reserve_outline(
                    key,
                    parent,
                    RichOutlineKind::List {
                        ordered: list.ordered,
                        start: list.start,
                    },
                );
                let indent = base.size * 1.5;
                let item_width = (width - indent).max(1.0);
                let item_gap = base.size * 0.25;
                let mut cursor = y;
                for (index, item) in list.items.iter().enumerate() {
                    if index > 0 {
                        cursor += item_gap;
                    }
                    let item_y = cursor;
                    let marker_text = if list.ordered {
                        format!("{}. ", list.start + index as u64)
                    } else {
                        "• ".to_string()
                    };
                    let marker_spans = vec![RichLeafSpan {
                        text: marker_text.clone(),
                        format: base.clone(),
                        background: None,
                    }];
                    let marker_shaped = self.shape_single(&marker_text, base);
                    self.static_texts.push(RichStaticText {
                        origin: Point::new(x, item_y),
                        spans: marker_spans,
                        shaped: marker_shaped,
                    });
                    let item_key = outline_key(key, OUTLINE_TAG_ITEM, index);
                    let item_outline =
                        self.reserve_outline(item_key, Some(outline), RichOutlineKind::ListItem);
                    let item_first_leaf = self.leaves.len();
                    let item_area = LayoutArea {
                        x: x + indent,
                        y: item_y,
                        width: item_width,
                        ..*area
                    };
                    let item_height = self
                        .layout_blocks(item, Some(item_outline), item_key, &item_area)
                        .max(line_height(base));
                    self.outline[item_outline].rect = Rect::new(x, item_y, width, item_height);
                    self.outline[item_outline].leaves = item_first_leaf..self.leaves.len();
                    cursor = item_y + item_height;
                }
                let total = cursor - y;
                self.outline[outline].rect = Rect::new(x, y, width, total);
                self.outline[outline].leaves = first_leaf..self.leaves.len();
                total
            }
            RichBlock::Table(table) => {
                let outline = self.reserve_outline(key, parent, RichOutlineKind::Table);
                let height = self.layout_table(table, outline, key, area);
                self.outline[outline].rect = Rect::new(x, y, width, height);
                self.outline[outline].leaves = first_leaf..self.leaves.len();
                height
            }
        }
    }

    fn layout_paragraph(
        &mut self,
        paragraph: &RichParagraph,
        outline: usize,
        key: u64,
        area: &LayoutArea<'_>,
    ) -> f32 {
        let LayoutArea {
            x,
            y,
            width,
            base,
            fallback_align,
            scheme,
        } = *area;
        let mut format = base.clone();
        if let Some(align) = paragraph.align.or(fallback_align) {
            format.align = map_align(align);
        }
        let (text, spans) = paragraph_spans(paragraph, &format, scheme);
        let shaped = self.shape_spans(&spans, width);
        let height = shaped.size.height.max(line_height(&format));
        for (span_index, span) in spans.iter().enumerate() {
            let Some(background) = span.background else {
                continue;
            };
            let mut rows: Vec<(i32, f32, f32)> = Vec::new();
            for glyph in &shaped.glyphs {
                if glyph.metadata != span_index {
                    continue;
                }
                let row_key = glyph.y.round() as i32;
                let start = glyph.x;
                let end = glyph.x + glyph.advance;
                if let Some(row) = rows.iter_mut().find(|row| row.0 == row_key) {
                    row.1 = row.1.min(start);
                    row.2 = row.2.max(end);
                } else {
                    rows.push((row_key, start, end));
                }
            }
            for (row_key, start, end) in rows {
                self.rects.push(RichLayoutRect {
                    rect: Rect::new(
                        x + start,
                        y + row_key as f32 - span.format.size * 0.85,
                        (end - start).max(0.0),
                        span.format.size * 1.1,
                    ),
                    color: background,
                    radius: 0.0,
                });
            }
        }
        let align = format.align;
        let leaf = RichLeafLayout {
            origin: Point::new(x, y),
            width,
            size: Size::new(shaped.size.width, height),
            text,
            spans,
            format,
            shaped,
            align,
        };
        let leaf_index = self.leaves.len();
        let links = paragraph_links(paragraph);
        for (link_index, (range, target)) in links.into_iter().enumerate() {
            let rects = leaf_range_rects(self.engine, &leaf, range.clone());
            let mut rects = rects.into_iter();
            let Some(mut rect) = rects.next() else {
                continue;
            };
            for other in rects {
                rect = rect.union(other);
            }
            rect.origin.x += leaf.origin.x;
            rect.origin.y += leaf.origin.y;
            let link_key = outline_key(key, OUTLINE_TAG_LINK, link_index);
            let link_outline = self.reserve_outline(
                link_key,
                Some(outline),
                RichOutlineKind::Link {
                    target,
                    leaf: leaf_index,
                    range,
                },
            );
            self.outline[link_outline].rect = rect;
            self.outline[link_outline].leaves = leaf_index..leaf_index + 1;
        }
        self.leaves.push(leaf);
        height
    }

    fn layout_table(
        &mut self,
        table: &RichTable,
        outline: usize,
        key: u64,
        area: &LayoutArea<'_>,
    ) -> f32 {
        let LayoutArea {
            x,
            y,
            width,
            base,
            fallback_align,
            ..
        } = *area;
        let columns = table_dimensions(table).1;
        if columns == 0 {
            return 0.0;
        }
        let column_width = width / columns as f32;
        let padding = 5.0;
        let fallback = base.color.unwrap_or(Color::WHITE);
        let border = fallback.with_alpha(0.25);
        let mut cursor = y;
        for (row_index, row) in table.rows.iter().enumerate() {
            let row_y = cursor;
            let row_key = outline_key(key, OUTLINE_TAG_ROW, row_index);
            let row_outline =
                self.reserve_outline(row_key, Some(outline), RichOutlineKind::TableRow);
            let row_first_leaf = self.leaves.len();
            let mut row_height = line_height(base) + padding * 2.0;
            let mut heights = Vec::with_capacity(columns);
            let mut cell_outlines = Vec::with_capacity(columns);
            for column in 0..columns {
                let cell_x = x + column as f32 * column_width;
                if let Some(cell) = row.cells.get(column) {
                    let cell_key = outline_key(row_key, OUTLINE_TAG_CELL, column);
                    let cell_outline = self.reserve_outline(
                        cell_key,
                        Some(row_outline),
                        RichOutlineKind::TableCell {
                            header: cell.header,
                        },
                    );
                    let cell_first_leaf = self.leaves.len();
                    let mut cell_base = base.clone();
                    if cell.header {
                        cell_base.weight = base.weight.max(700);
                    }
                    let fallback_align = cell
                        .align
                        .or_else(|| table.alignments.get(column).copied().flatten())
                        .or(fallback_align);
                    let cell_area = LayoutArea {
                        x: cell_x + padding,
                        y: row_y + padding,
                        width: (column_width - padding * 2.0).max(1.0),
                        base: &cell_base,
                        fallback_align,
                        scheme: area.scheme,
                    };
                    let height =
                        self.layout_blocks(&cell.blocks, Some(cell_outline), cell_key, &cell_area);
                    let cell_leaf_end = self.leaves.len();
                    cell_outlines.push(Some((
                        cell_outline,
                        cell_x,
                        cell_first_leaf,
                        cell_leaf_end,
                    )));
                    heights.push(height + padding * 2.0);
                } else {
                    cell_outlines.push(None);
                    heights.push(line_height(base) + padding * 2.0);
                }
            }
            for height in heights {
                row_height = row_height.max(height);
            }
            for (column, info) in cell_outlines.into_iter().enumerate() {
                let cell_x = x + column as f32 * column_width;
                if let Some((cell_outline, _, leaf_start, leaf_end)) = info {
                    self.outline[cell_outline].rect =
                        Rect::new(cell_x, row_y, column_width, row_height);
                    self.outline[cell_outline].leaves = leaf_start..leaf_end;
                }
                if let Some(cell) = row.cells.get(column)
                    && cell.header
                {
                    self.rects.push(RichLayoutRect {
                        rect: Rect::new(cell_x, row_y, column_width, row_height),
                        color: fallback.with_alpha(0.10),
                        radius: 0.0,
                    });
                }
                self.rects.push(RichLayoutRect {
                    rect: Rect::new(cell_x, row_y, 1.0, row_height),
                    color: border,
                    radius: 0.0,
                });
            }
            self.rects.push(RichLayoutRect {
                rect: Rect::new(x + width - 1.0, row_y, 1.0, row_height),
                color: border,
                radius: 0.0,
            });
            self.rects.push(RichLayoutRect {
                rect: Rect::new(x, row_y, width, 1.0),
                color: border,
                radius: 0.0,
            });
            self.rects.push(RichLayoutRect {
                rect: Rect::new(x, row_y + row_height - 1.0, width, 1.0),
                color: border,
                radius: 0.0,
            });
            self.outline[row_outline].rect = Rect::new(x, row_y, width, row_height);
            self.outline[row_outline].leaves = row_first_leaf..self.leaves.len();
            cursor = row_y + row_height;
        }
        cursor - y
    }
}

pub fn rich_semantic_text(document: &RichDocument) -> String {
    let mut leaves = Vec::new();
    collect_leaves(&document.blocks, &ContainerPath::Root, &mut leaves);
    let mut out = String::new();
    for (index, address) in leaves.iter().enumerate() {
        if index > 0 {
            out.push('\n');
        }
        out.push_str(&leaf_text(document, address));
    }
    out
}

pub fn rich_spelling_text(document: &RichDocument) -> String {
    let mut leaves = Vec::new();
    collect_leaves(&document.blocks, &ContainerPath::Root, &mut leaves);
    let mut out = String::new();
    for (index, address) in leaves.iter().enumerate() {
        if index > 0 {
            out.push('\n');
        }
        let text = leaf_text(document, address);
        if address.kind == LeafKind::CodeBlock {
            out.push_str(&" ".repeat(text.len()));
        } else {
            out.push_str(&text);
        }
    }
    out
}

pub fn rich_spelling_range_rects(
    engine: &mut TextEngine,
    layout: &RichDocumentLayout,
    start: usize,
    end: usize,
) -> Vec<Rect> {
    rich_range_rects(engine, layout, start, end)
}

pub fn rich_range_rects(
    engine: &mut TextEngine,
    layout: &RichDocumentLayout,
    start: usize,
    end: usize,
) -> Vec<Rect> {
    let mut rects = Vec::new();
    let mut cursor = 0usize;
    for leaf in &layout.leaves {
        let leaf_start = cursor;
        let leaf_end = leaf_start + leaf.text.len();
        cursor = leaf_end + 1;
        let range_start = start.max(leaf_start);
        let range_end = end.min(leaf_end);
        if range_start >= range_end {
            continue;
        }
        let local_start = clamp_byte(&leaf.text, range_start - leaf_start);
        let local_end = clamp_byte(&leaf.text, range_end - leaf_start);
        if local_start >= local_end {
            continue;
        }
        let local_start = leaf_display_byte(leaf, local_start);
        let local_end = leaf_display_byte(leaf, local_end);
        let parley_layout = build_leaf_parley(engine, leaf);
        let selection = Selection::new(
            Cursor::from_byte_index(&parley_layout, local_start, Affinity::Downstream),
            Cursor::from_byte_index(&parley_layout, local_end, Affinity::Downstream),
        );
        selection.geometry_with(&parley_layout, |bbox, _| {
            let rect = rect_from_bbox(bbox);
            rects.push(Rect::new(
                leaf.origin.x + rect.origin.x,
                leaf.origin.y + rect.origin.y,
                rect.size.width,
                rect.size.height,
            ));
        });
    }
    rects
}

pub fn layout_rich_document(
    engine: &mut TextEngine,
    document: &RichDocument,
    base: &TextFormat,
    width: f32,
) -> RichDocumentLayout {
    layout_rich_document_with_scheme(engine, document, base, width, ColorScheme::Light)
}

pub fn layout_rich_document_with_scheme(
    engine: &mut TextEngine,
    document: &RichDocument,
    base: &TextFormat,
    width: f32,
    scheme: ColorScheme,
) -> RichDocumentLayout {
    assert!(
        width >= 0.0,
        "a rich document layout has a non-negative width"
    );
    let mut layouter = Layouter {
        engine,
        rects: Vec::new(),
        leaves: Vec::new(),
        static_texts: Vec::new(),
        outline: Vec::new(),
    };
    let height = if document.blocks.is_empty() {
        line_height(base)
    } else {
        let area = LayoutArea {
            x: 0.0,
            y: 0.0,
            width,
            base,
            fallback_align: None,
            scheme,
        };
        layouter.layout_blocks(&document.blocks, None, OUTLINE_ROOT_KEY, &area)
    };
    RichDocumentLayout {
        size: Size::new(width, height),
        rects: layouter.rects,
        leaves: layouter.leaves,
        static_texts: layouter.static_texts,
        outline: layouter.outline,
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
enum ContainerPath {
    Root,
    ListItem {
        list: Box<BlockPath>,
        item: usize,
    },
    Quote {
        quote: Box<BlockPath>,
    },
    Cell {
        table: Box<BlockPath>,
        row: usize,
        col: usize,
    },
}

#[derive(Clone, Debug, PartialEq, Eq)]
struct BlockPath {
    container: ContainerPath,
    index: usize,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum LeafKind {
    Paragraph,
    Heading(u8),
    CodeBlock,
}

#[derive(Clone, Debug, PartialEq, Eq)]
struct LeafAddress {
    block: BlockPath,
    kind: LeafKind,
}

fn container_blocks<'a>(document: &'a RichDocument, path: &ContainerPath) -> &'a [RichBlock] {
    match path {
        ContainerPath::Root => &document.blocks,
        ContainerPath::ListItem { list, item } => match block_ref(document, list) {
            RichBlock::List(list) => &list.items[*item],
            _ => panic!("a list item container belongs to a list"),
        },
        ContainerPath::Quote { quote } => match block_ref(document, quote) {
            RichBlock::BlockQuote(blocks) => blocks,
            _ => panic!("a quote container belongs to a quote block"),
        },
        ContainerPath::Cell { table, row, col } => match block_ref(document, table) {
            RichBlock::Table(table) => &table.rows[*row].cells[*col].blocks,
            _ => panic!("a cell container belongs to a table"),
        },
    }
}

fn container_blocks_mut<'a>(
    document: &'a mut RichDocument,
    path: &ContainerPath,
) -> &'a mut Vec<RichBlock> {
    match path {
        ContainerPath::Root => &mut document.blocks,
        ContainerPath::ListItem { list, item } => match block_mut(document, list) {
            RichBlock::List(list) => &mut list.items[*item],
            _ => panic!("a list item container belongs to a list"),
        },
        ContainerPath::Quote { quote } => match block_mut(document, quote) {
            RichBlock::BlockQuote(blocks) => blocks,
            _ => panic!("a quote container belongs to a quote block"),
        },
        ContainerPath::Cell { table, row, col } => match block_mut(document, table) {
            RichBlock::Table(table) => &mut table.rows[*row].cells[*col].blocks,
            _ => panic!("a cell container belongs to a table"),
        },
    }
}

fn block_ref<'a>(document: &'a RichDocument, path: &BlockPath) -> &'a RichBlock {
    &container_blocks(document, &path.container)[path.index]
}

fn block_mut<'a>(document: &'a mut RichDocument, path: &BlockPath) -> &'a mut RichBlock {
    &mut container_blocks_mut(document, &path.container)[path.index]
}

fn collect_leaves(blocks: &[RichBlock], container: &ContainerPath, out: &mut Vec<LeafAddress>) {
    for (index, block) in blocks.iter().enumerate() {
        let block_path = BlockPath {
            container: container.clone(),
            index,
        };
        match block {
            RichBlock::Paragraph(_) => out.push(LeafAddress {
                block: block_path,
                kind: LeafKind::Paragraph,
            }),
            RichBlock::Heading { level, .. } => out.push(LeafAddress {
                block: block_path,
                kind: LeafKind::Heading(*level),
            }),
            RichBlock::CodeBlock { .. } => out.push(LeafAddress {
                block: block_path,
                kind: LeafKind::CodeBlock,
            }),
            RichBlock::List(list) => {
                for (item, blocks) in list.items.iter().enumerate() {
                    collect_leaves(
                        blocks,
                        &ContainerPath::ListItem {
                            list: Box::new(block_path.clone()),
                            item,
                        },
                        out,
                    );
                }
            }
            RichBlock::Table(table) => {
                for (row, row_value) in table.rows.iter().enumerate() {
                    for (col, cell) in row_value.cells.iter().enumerate() {
                        collect_leaves(
                            &cell.blocks,
                            &ContainerPath::Cell {
                                table: Box::new(block_path.clone()),
                                row,
                                col,
                            },
                            out,
                        );
                    }
                }
            }
            RichBlock::BlockQuote(blocks) => collect_leaves(
                blocks,
                &ContainerPath::Quote {
                    quote: Box::new(block_path.clone()),
                },
                out,
            ),
        }
    }
}

fn block_leaf_count(block: &RichBlock) -> usize {
    match block {
        RichBlock::Paragraph(_) | RichBlock::Heading { .. } | RichBlock::CodeBlock { .. } => 1,
        RichBlock::List(list) => list.items.iter().map(|item| blocks_leaf_count(item)).sum(),
        RichBlock::Table(table) => table
            .rows
            .iter()
            .map(|row| {
                row.cells
                    .iter()
                    .map(|cell| blocks_leaf_count(&cell.blocks))
                    .sum::<usize>()
            })
            .sum(),
        RichBlock::BlockQuote(blocks) => blocks_leaf_count(blocks),
    }
}

fn blocks_leaf_count(blocks: &[RichBlock]) -> usize {
    blocks.iter().map(block_leaf_count).sum()
}

fn leaf_text(document: &RichDocument, address: &LeafAddress) -> String {
    match block_ref(document, &address.block) {
        RichBlock::Paragraph(paragraph) | RichBlock::Heading { paragraph, .. } => paragraph.text(),
        RichBlock::CodeBlock { text, .. } => text.clone(),
        _ => panic!("a leaf address names a text block"),
    }
}

fn leaf_text_len(document: &RichDocument, address: &LeafAddress) -> usize {
    match block_ref(document, &address.block) {
        RichBlock::Paragraph(paragraph) | RichBlock::Heading { paragraph, .. } => {
            paragraph.text_len()
        }
        RichBlock::CodeBlock { text, .. } => text.len(),
        _ => panic!("a leaf address names a text block"),
    }
}

fn clamp_byte(text: &str, byte: usize) -> usize {
    let mut byte = byte.min(text.len());
    while byte > 0 && !text.is_char_boundary(byte) {
        byte -= 1;
    }
    byte
}

fn clamp_position(
    document: &RichDocument,
    leaves: &[LeafAddress],
    position: RichDocumentPos,
) -> RichDocumentPos {
    if leaves.is_empty() {
        return RichDocumentPos { leaf: 0, byte: 0 };
    }
    let leaf = position.leaf.min(leaves.len() - 1);
    let text = leaf_text(document, &leaves[leaf]);
    RichDocumentPos {
        leaf,
        byte: clamp_byte(&text, position.byte),
    }
}

fn position_order(left: RichDocumentPos, right: RichDocumentPos) -> Ordering {
    left.leaf.cmp(&right.leaf).then(left.byte.cmp(&right.byte))
}

fn build_leaf_parley(engine: &mut TextEngine, leaf: &RichLeafLayout) -> Layout<ShapeBrush> {
    let borrowed: Vec<(&str, &TextFormat)> = leaf
        .spans
        .iter()
        .map(|span| (span.text.as_str(), &span.format))
        .collect();
    engine.build_layout(&borrowed, Some(leaf.width))
}

fn rect_from_bbox(bbox: parley::BoundingBox) -> Rect {
    Rect::new(
        bbox.x0 as f32,
        bbox.y0 as f32,
        (bbox.x1 - bbox.x0) as f32,
        (bbox.y1 - bbox.y0) as f32,
    )
}

fn hit_leaf_byte(engine: &mut TextEngine, leaf: &RichLeafLayout, x: f32, y: f32) -> usize {
    let layout = build_leaf_parley(engine, leaf);
    let cursor = Cursor::from_point(&layout, x, y);
    let byte = leaf_real_byte(leaf, cursor.index());
    clamp_byte(&leaf.text, byte)
}

fn hit_leaf_index(layout: &RichDocumentLayout, x: f32, y: f32) -> usize {
    layout
        .leaves
        .iter()
        .enumerate()
        .filter(|(_, leaf)| {
            y >= leaf.origin.y && y <= leaf.origin.y + leaf.size.height.max(leaf.format.size)
        })
        .min_by(|(_, left), (_, right)| {
            let left_distance = if x < left.origin.x {
                left.origin.x - x
            } else if x > left.origin.x + left.width {
                x - (left.origin.x + left.width)
            } else {
                0.0
            };
            let right_distance = if x < right.origin.x {
                right.origin.x - x
            } else if x > right.origin.x + right.width {
                x - (right.origin.x + right.width)
            } else {
                0.0
            };
            left_distance
                .partial_cmp(&right_distance)
                .unwrap_or(Ordering::Equal)
        })
        .map(|(index, _)| index)
        .or_else(|| {
            layout
                .leaves
                .iter()
                .enumerate()
                .min_by(|(_, left), (_, right)| {
                    let left_center = left.origin.y + left.size.height * 0.5;
                    let right_center = right.origin.y + right.size.height * 0.5;
                    (left_center - y)
                        .abs()
                        .partial_cmp(&(right_center - y).abs())
                        .unwrap_or(Ordering::Equal)
                })
                .map(|(index, _)| index)
        })
        .unwrap_or(0)
}

fn caret_in_leaf(engine: &mut TextEngine, leaf: &RichLeafLayout, byte: usize) -> Rect {
    let layout = build_leaf_parley(engine, leaf);
    let byte = clamp_byte(&leaf.text, byte);
    let byte = leaf_display_byte(leaf, byte);
    let cursor = Cursor::from_byte_index(&layout, byte, Affinity::Downstream);
    let rect = rect_from_bbox(cursor.geometry(&layout, 1.0));
    Rect::new(
        leaf.origin.x + rect.origin.x,
        leaf.origin.y + rect.origin.y,
        rect.size.width.max(1.0),
        rect.size.height.max(leaf.format.size),
    )
}

fn motion_in_leaf(
    engine: &mut TextEngine,
    leaf: &RichLeafLayout,
    byte: usize,
    motion: EditorMotion,
) -> usize {
    let layout = build_leaf_parley(engine, leaf);
    let byte = clamp_byte(&leaf.text, byte);
    let display_byte = leaf_display_byte(leaf, byte);
    let cursor = Cursor::from_byte_index(&layout, display_byte, Affinity::Downstream);
    let selection = Selection::new(cursor, cursor);
    let next = match motion {
        EditorMotion::Left => selection.previous_visual(&layout, false),
        EditorMotion::Right => selection.next_visual(&layout, false),
        EditorMotion::Up => selection.previous_line(&layout, false),
        EditorMotion::Down => selection.next_line(&layout, false),
        EditorMotion::Home => selection.line_start(&layout, false),
        EditorMotion::End => selection.line_end(&layout, false),
        EditorMotion::WordLeft => selection.previous_visual_word(&layout, false),
        EditorMotion::WordRight => selection.next_visual_word(&layout, false),
        EditorMotion::BufferStart => Selection::new(
            Cursor::from_byte_index(&layout, 0, Affinity::Downstream),
            Cursor::from_byte_index(&layout, 0, Affinity::Downstream),
        ),
        EditorMotion::BufferEnd => {
            let end = leaf_map(leaf).map_or(leaf.text.len(), |map| map.display.len());
            Selection::new(
                Cursor::from_byte_index(&layout, end, Affinity::Downstream),
                Cursor::from_byte_index(&layout, end, Affinity::Downstream),
            )
        }
    };
    let index = leaf_real_byte(leaf, next.focus().index());
    clamp_byte(&leaf.text, index)
}

fn prev_grapheme(text: &str, byte: usize) -> usize {
    if byte == 0 {
        return 0;
    }
    let prefix = &text[..byte];
    prefix
        .grapheme_indices(true)
        .next_back()
        .map_or(0, |(index, _)| index)
}

fn next_grapheme(text: &str, byte: usize) -> usize {
    if byte >= text.len() {
        return text.len();
    }
    let suffix = &text[byte..];
    suffix
        .grapheme_indices(true)
        .nth(1)
        .map_or(text.len(), |(index, _)| byte + index)
}

fn insert_paragraph_text(paragraph: &mut RichParagraph, byte: usize, text: &str) {
    if text.is_empty() {
        return;
    }
    let paragraph_text = paragraph.text();
    assert!(
        byte <= paragraph_text.len() && paragraph_text.is_char_boundary(byte),
        "an insertion lies on a character boundary"
    );
    let align = paragraph.align;
    let (mut left, right) = paragraph.split_at(byte);
    let style = if byte > 0 {
        left.style_at(byte.saturating_sub(1))
    } else {
        right.style_at(0)
    };
    push_run(&mut left.runs, text, &style);
    left.append(&right);
    left.align = align;
    *paragraph = left;
}

fn insert_runs_into_paragraph(
    paragraph: &mut RichParagraph,
    byte: usize,
    runs: &[RichRun],
) -> usize {
    let text = paragraph.text();
    assert!(
        byte <= text.len() && text.is_char_boundary(byte),
        "a rich insertion lies on a character boundary"
    );
    let inserted: usize = runs.iter().map(|run| run.text.len()).sum();
    let align = paragraph.align;
    let (mut left, right) = paragraph.split_at(byte);
    let mut combined = Vec::new();
    combined.append(&mut left.runs);
    combined.extend(runs.iter().cloned());
    combined.extend(right.runs);
    normalize_runs(&mut combined);
    left.runs = combined;
    left.align = align;
    *paragraph = left;
    inserted
}

fn delete_paragraph_range(paragraph: &mut RichParagraph, range: Range<usize>) -> bool {
    assert!(
        range.start <= range.end && range.end <= paragraph.text_len(),
        "a deletion lies within the paragraph"
    );
    if range.start == range.end {
        return false;
    }
    let align = paragraph.align;
    let (left, rest) = paragraph.split_at(range.start);
    let (_removed, right) = rest.split_at(range.end - range.start);
    let mut merged = left;
    merged.append(&right);
    merged.align = align;
    *paragraph = merged;
    true
}

fn block_from_kind(kind: LeafKind, paragraph: RichParagraph) -> RichBlock {
    match kind {
        LeafKind::Paragraph => RichBlock::Paragraph(paragraph),
        LeafKind::Heading(level) => RichBlock::Heading { level, paragraph },
        LeafKind::CodeBlock => RichBlock::CodeBlock {
            language: None,
            text: paragraph.text(),
        },
    }
}

fn paragraph_like(address: &LeafAddress) -> bool {
    !matches!(address.kind, LeafKind::CodeBlock)
}

fn find_root_block(address: &LeafAddress) -> BlockPath {
    let mut block = address.block.clone();
    loop {
        match block.container.clone() {
            ContainerPath::Root => return block,
            ContainerPath::ListItem { list, .. } => block = *list,
            ContainerPath::Quote { quote } => block = *quote,
            ContainerPath::Cell { table, .. } => block = *table,
        }
    }
}

fn find_table_ancestor(address: &LeafAddress) -> Option<(BlockPath, usize, usize)> {
    let mut block = address.block.clone();
    loop {
        match block.container.clone() {
            ContainerPath::Root => return None,
            ContainerPath::Cell { table, row, col } => return Some((*table, row, col)),
            ContainerPath::ListItem { list, .. } => block = *list,
            ContainerPath::Quote { quote } => block = *quote,
        }
    }
}

fn leaf_index_of(document: &RichDocument, target: &LeafAddress) -> Option<usize> {
    let mut leaves = Vec::new();
    collect_leaves(&document.blocks, &ContainerPath::Root, &mut leaves);
    leaves.iter().position(|address| address == target)
}

fn clip_paragraph_runs(paragraph: &RichParagraph, range: Range<usize>) -> RichParagraph {
    RichParagraph {
        align: paragraph.align,
        runs: paragraph.range_runs(range),
    }
}

fn clip_leaf_block(
    block: &RichBlock,
    leaf_index: usize,
    start: RichDocumentPos,
    end: RichDocumentPos,
) -> Option<RichBlock> {
    if leaf_index < start.leaf || leaf_index > end.leaf {
        return None;
    }
    let length = match block {
        RichBlock::Paragraph(paragraph) | RichBlock::Heading { paragraph, .. } => {
            paragraph.text_len()
        }
        RichBlock::CodeBlock { text, .. } => text.len(),
        _ => return None,
    };
    let range_start = if leaf_index == start.leaf {
        start.byte
    } else {
        0
    };
    let range_end = if leaf_index == end.leaf {
        end.byte
    } else {
        length
    };
    if range_start >= range_end {
        return None;
    }
    match block {
        RichBlock::Paragraph(paragraph) => Some(RichBlock::Paragraph(clip_paragraph_runs(
            paragraph,
            range_start..range_end,
        ))),
        RichBlock::Heading { level, paragraph } => Some(RichBlock::Heading {
            level: *level,
            paragraph: clip_paragraph_runs(paragraph, range_start..range_end),
        }),
        RichBlock::CodeBlock { language, text } => Some(RichBlock::CodeBlock {
            language: language.clone(),
            text: text[range_start..range_end].to_string(),
        }),
        _ => None,
    }
}

struct SuffixContent {
    runs: Vec<RichRun>,
    text: String,
}

fn suffix_content(
    document: &RichDocument,
    leaves: &[LeafAddress],
    end: RichDocumentPos,
) -> SuffixContent {
    let address = &leaves[end.leaf];
    match block_ref(document, &address.block) {
        RichBlock::Paragraph(paragraph) | RichBlock::Heading { paragraph, .. } => {
            let length = paragraph.text_len();
            let text = paragraph.text();
            SuffixContent {
                runs: paragraph.range_runs(end.byte..length),
                text: text[end.byte..].to_string(),
            }
        }
        RichBlock::CodeBlock { text, .. } => {
            let suffix = text[end.byte..].to_string();
            let runs = if suffix.is_empty() {
                Vec::new()
            } else {
                vec![RichRun::plain(suffix.clone())]
            };
            SuffixContent { runs, text: suffix }
        }
        _ => unreachable!("a leaf position names a text block"),
    }
}

fn merge_start_block(block: &mut RichBlock, start_byte: usize, suffix: &SuffixContent) {
    match block {
        RichBlock::Paragraph(paragraph) | RichBlock::Heading { paragraph, .. } => {
            let align = paragraph.align;
            let (mut left, _right) = paragraph.split_at(start_byte);
            left.runs.extend(suffix.runs.iter().cloned());
            normalize_runs(&mut left.runs);
            left.align = align;
            *paragraph = left;
        }
        RichBlock::CodeBlock { text, .. } => {
            let prefix = &text[..start_byte];
            let mut next = String::with_capacity(prefix.len() + suffix.text.len());
            next.push_str(prefix);
            next.push_str(&suffix.text);
            *text = next;
        }
        _ => unreachable!("a leaf position names a text block"),
    }
}

fn delete_merge_blocks(
    blocks: Vec<RichBlock>,
    counter: &mut usize,
    start: RichDocumentPos,
    end: RichDocumentPos,
    suffix: &SuffixContent,
) -> Vec<RichBlock> {
    let mut out = Vec::new();
    for block in blocks {
        let count = block_leaf_count(&block);
        if count == 0 {
            out.push(block);
            continue;
        }
        let first = *counter;
        let last = first + count;
        if last <= start.leaf || first > end.leaf {
            *counter = last;
            out.push(block);
            continue;
        }
        if first > start.leaf && last - 1 <= end.leaf {
            *counter = last;
            continue;
        }
        match block {
            RichBlock::Paragraph(_) | RichBlock::Heading { .. } | RichBlock::CodeBlock { .. } => {
                if first == start.leaf {
                    let mut leaf = block;
                    merge_start_block(&mut leaf, start.byte, suffix);
                    out.push(leaf);
                }
                *counter = last;
            }
            RichBlock::List(mut list) => {
                let mut items = Vec::new();
                for item in std::mem::take(&mut list.items) {
                    let transformed = delete_merge_blocks(item, counter, start, end, suffix);
                    if !transformed.is_empty() {
                        items.push(transformed);
                    }
                }
                if !items.is_empty() {
                    list.items = items;
                    out.push(RichBlock::List(list));
                }
            }
            RichBlock::BlockQuote(inner) => {
                let transformed = delete_merge_blocks(inner, counter, start, end, suffix);
                if !transformed.is_empty() {
                    out.push(RichBlock::BlockQuote(transformed));
                }
            }
            RichBlock::Table(table) => {
                out.extend(delete_without_merge_blocks(
                    vec![RichBlock::Table(table)],
                    counter,
                    start,
                    end,
                    suffix,
                ));
            }
        }
    }
    out
}

fn truncate_leaf_after(block: &mut RichBlock, byte: usize) {
    match block {
        RichBlock::Paragraph(paragraph) | RichBlock::Heading { paragraph, .. } => {
            let (left, _) = paragraph.split_at(byte);
            *paragraph = left;
        }
        RichBlock::CodeBlock { text, .. } => {
            text.truncate(byte);
        }
        _ => panic!("a leaf position names a text block"),
    }
}

fn truncate_leaf_before(block: &mut RichBlock, byte: usize) {
    match block {
        RichBlock::Paragraph(paragraph) | RichBlock::Heading { paragraph, .. } => {
            let (_, right) = paragraph.split_at(byte);
            *paragraph = right;
        }
        RichBlock::CodeBlock { text, .. } => {
            *text = text[byte..].to_string();
        }
        _ => panic!("a leaf position names a text block"),
    }
}

fn delete_without_merge_blocks(
    blocks: Vec<RichBlock>,
    counter: &mut usize,
    start: RichDocumentPos,
    end: RichDocumentPos,
    suffix: &SuffixContent,
) -> Vec<RichBlock> {
    let mut out = Vec::new();
    for block in blocks {
        let count = block_leaf_count(&block);
        if count == 0 {
            out.push(block);
            continue;
        }
        let first = *counter;
        let last = first + count;
        if last <= start.leaf || first > end.leaf {
            *counter = last;
            out.push(block);
            continue;
        }
        match block {
            RichBlock::Paragraph(_) | RichBlock::Heading { .. } | RichBlock::CodeBlock { .. } => {
                let index = *counter;
                *counter += 1;
                let mut leaf = block;
                if index == start.leaf {
                    truncate_leaf_after(&mut leaf, start.byte);
                    out.push(leaf);
                } else if index == end.leaf {
                    truncate_leaf_before(&mut leaf, end.byte);
                    out.push(leaf);
                }
            }
            RichBlock::List(mut list) => {
                let mut items = Vec::new();
                for item in std::mem::take(&mut list.items) {
                    let transformed =
                        delete_without_merge_blocks(item, counter, start, end, suffix);
                    if !transformed.is_empty() {
                        items.push(transformed);
                    }
                }
                if !items.is_empty() {
                    list.items = items;
                    out.push(RichBlock::List(list));
                }
            }
            RichBlock::BlockQuote(inner) => {
                let transformed = delete_without_merge_blocks(inner, counter, start, end, suffix);
                if !transformed.is_empty() {
                    out.push(RichBlock::BlockQuote(transformed));
                }
            }
            RichBlock::Table(mut table) => {
                let contains_start = start.leaf >= first && start.leaf < last;
                let contains_end = end.leaf >= first && end.leaf < last;
                if !contains_start && !contains_end {
                    *counter = last;
                    if !(first >= start.leaf && last - 1 <= end.leaf) {
                        out.push(RichBlock::Table(table));
                    }
                    continue;
                }
                for row in &mut table.rows {
                    for cell in &mut row.cells {
                        let cell_count = blocks_leaf_count(&cell.blocks);
                        if cell_count == 0 {
                            continue;
                        }
                        let cell_first = *counter;
                        let cell_last = cell_first + cell_count;
                        if cell_last <= start.leaf || cell_first > end.leaf {
                            *counter = cell_last;
                            continue;
                        }
                        let cell_has_start = start.leaf >= cell_first && start.leaf < cell_last;
                        let cell_has_end = end.leaf >= cell_first && end.leaf < cell_last;
                        if cell_has_start && cell_has_end {
                            let blocks = std::mem::take(&mut cell.blocks);
                            cell.blocks = delete_merge_blocks(blocks, counter, start, end, suffix);
                        } else {
                            let blocks = std::mem::take(&mut cell.blocks);
                            cell.blocks =
                                delete_without_merge_blocks(blocks, counter, start, end, suffix);
                        }
                        assert_eq!(
                            *counter, cell_last,
                            "table cell deletion advances the leaf counter"
                        );
                        if cell.blocks.is_empty() {
                            cell.blocks.push(default_empty_paragraph());
                        }
                    }
                }
                out.push(RichBlock::Table(table));
            }
        }
    }
    out
}

fn cell_of_address(address: &LeafAddress) -> Option<(BlockPath, usize, usize)> {
    let mut block = address.block.clone();
    loop {
        match block.container.clone() {
            ContainerPath::Cell { table, row, col } => return Some((*table, row, col)),
            ContainerPath::ListItem { list, .. } => block = *list,
            ContainerPath::Quote { quote } => block = *quote,
            ContainerPath::Root => return None,
        }
    }
}

fn append_paragraph_block(destination: &mut RichBlock, incoming: &RichParagraph) {
    match destination {
        RichBlock::Paragraph(paragraph) | RichBlock::Heading { paragraph, .. } => {
            paragraph.append(incoming);
        }
        _ => panic!("a paragraph-like merge target"),
    }
}

fn paragraph_of(block: &RichBlock) -> &RichParagraph {
    match block {
        RichBlock::Paragraph(paragraph) | RichBlock::Heading { paragraph, .. } => paragraph,
        _ => panic!("a paragraph-like merge source"),
    }
}

fn remove_leaf_at(blocks: &mut Vec<RichBlock>, target: usize, counter: &mut usize) -> bool {
    let mut index = 0usize;
    while index < blocks.len() {
        let count = block_leaf_count(&blocks[index]);
        if count == 0 {
            index += 1;
            continue;
        }
        let first = *counter;
        let last = first + count;
        if target < first || target >= last {
            *counter = last;
            index += 1;
            continue;
        }
        if matches!(
            blocks[index],
            RichBlock::Paragraph(_) | RichBlock::Heading { .. } | RichBlock::CodeBlock { .. }
        ) {
            blocks.remove(index);
            *counter = last;
            return true;
        }
        match &mut blocks[index] {
            RichBlock::List(list) => {
                let mut item_index = 0usize;
                let mut removed = false;
                while item_index < list.items.len() {
                    let item_count = blocks_leaf_count(&list.items[item_index]);
                    if item_count == 0 {
                        item_index += 1;
                        continue;
                    }
                    let item_first = *counter;
                    let item_last = item_first + item_count;
                    if target < item_first || target >= item_last {
                        *counter = item_last;
                        item_index += 1;
                        continue;
                    }
                    removed = remove_leaf_at(&mut list.items[item_index], target, counter);
                    if list.items[item_index].is_empty() {
                        list.items.remove(item_index);
                    }
                    break;
                }
                if list.items.is_empty() {
                    blocks.remove(index);
                }
                return removed;
            }
            RichBlock::BlockQuote(inner) => {
                let removed = remove_leaf_at(inner, target, counter);
                if inner.is_empty() {
                    blocks.remove(index);
                }
                return removed;
            }
            RichBlock::Table(table) => {
                for row in &mut table.rows {
                    for cell in &mut row.cells {
                        let cell_count = blocks_leaf_count(&cell.blocks);
                        if cell_count == 0 {
                            continue;
                        }
                        let cell_first = *counter;
                        let cell_last = cell_first + cell_count;
                        if target < cell_first || target >= cell_last {
                            *counter = cell_last;
                            continue;
                        }
                        let removed = remove_leaf_at(&mut cell.blocks, target, counter);
                        if cell.blocks.is_empty() {
                            cell.blocks.push(default_empty_paragraph());
                        }
                        return removed;
                    }
                }
                return false;
            }
            _ => unreachable!(),
        }
    }
    false
}

fn clip_blocks(
    blocks: &[RichBlock],
    counter: &mut usize,
    start: RichDocumentPos,
    end: RichDocumentPos,
) -> Vec<RichBlock> {
    let mut out = Vec::new();
    for block in blocks {
        let count = block_leaf_count(block);
        let first = *counter;
        let last = first + count;
        if count == 0 {
            if first >= start.leaf && first <= end.leaf {
                out.push(block.clone());
            }
            continue;
        }
        if last <= start.leaf || first > end.leaf {
            *counter = last;
            continue;
        }
        match block {
            RichBlock::Paragraph(_) | RichBlock::Heading { .. } | RichBlock::CodeBlock { .. } => {
                if let Some(clipped) = clip_leaf_block(block, first, start, end) {
                    out.push(clipped);
                }
                *counter = last;
            }
            RichBlock::BlockQuote(inner) => {
                let clipped = clip_blocks(inner, counter, start, end);
                if !clipped.is_empty() {
                    out.push(RichBlock::BlockQuote(clipped));
                }
            }
            RichBlock::List(list) => {
                let mut items = Vec::new();
                for item in &list.items {
                    let item_count = blocks_leaf_count(item);
                    let item_start = *counter;
                    let item_end = item_start + item_count;
                    if item_count > 0 && (item_end <= start.leaf || item_start > end.leaf) {
                        *counter = item_end;
                        continue;
                    }
                    let clipped = clip_blocks(item, counter, start, end);
                    if !clipped.is_empty() {
                        items.push(clipped);
                    }
                }
                if !items.is_empty() {
                    out.push(RichBlock::List(RichList {
                        ordered: list.ordered,
                        start: list.start,
                        items,
                    }));
                }
            }
            RichBlock::Table(table) => {
                let table_start = *counter;
                let mut cell_ranges = Vec::new();
                let mut cursor = table_start;
                for row in &table.rows {
                    let mut row_ranges = Vec::new();
                    for cell in &row.cells {
                        let count = blocks_leaf_count(&cell.blocks);
                        row_ranges.push((cursor, count));
                        cursor += count;
                    }
                    cell_ranges.push(row_ranges);
                }
                *counter = cursor;
                let mut columns: Vec<usize> = Vec::new();
                for row_ranges in &cell_ranges {
                    for (col_index, (cell_start, cell_count)) in row_ranges.iter().enumerate() {
                        if *cell_count == 0 {
                            continue;
                        }
                        let cell_end = *cell_start + *cell_count;
                        if cell_end <= start.leaf || *cell_start > end.leaf {
                            continue;
                        }
                        if !columns.contains(&col_index) {
                            columns.push(col_index);
                        }
                    }
                }
                if columns.is_empty() {
                    continue;
                }
                columns.sort_unstable();
                let alignments = columns
                    .iter()
                    .map(|column| table.alignments.get(*column).copied().flatten())
                    .collect();
                let mut rows = Vec::new();
                for (row_index, row) in table.rows.iter().enumerate() {
                    let mut has_selected = false;
                    let mut cells = Vec::new();
                    for column in &columns {
                        let Some(cell) = row.cells.get(*column) else {
                            continue;
                        };
                        let (cell_start, cell_count) = cell_ranges[row_index][*column];
                        let cell_end = cell_start + cell_count;
                        let selected =
                            cell_count > 0 && cell_end > start.leaf && cell_start <= end.leaf;
                        let blocks = if selected {
                            let mut cell_counter = cell_start;
                            let clipped = clip_blocks(&cell.blocks, &mut cell_counter, start, end);
                            if clipped.is_empty() {
                                vec![RichBlock::Paragraph(RichParagraph::default())]
                            } else {
                                has_selected = true;
                                clipped
                            }
                        } else {
                            vec![RichBlock::Paragraph(RichParagraph::default())]
                        };
                        cells.push(spes_data::RichCell {
                            blocks,
                            align: cell.align,
                            header: cell.header,
                        });
                    }
                    if has_selected {
                        rows.push(spes_data::RichRow { cells });
                    }
                }
                if !rows.is_empty() {
                    out.push(RichBlock::Table(RichTable { alignments, rows }));
                }
            }
        }
    }
    out
}

fn selection_document(
    document: &RichDocument,
    start: RichDocumentPos,
    end: RichDocumentPos,
) -> RichDocument {
    let mut counter = 0usize;
    let blocks = clip_blocks(&document.blocks, &mut counter, start, end);
    RichDocument::new(blocks)
}

fn split_paragraph_at(paragraph: &RichParagraph, byte: usize) -> (RichParagraph, RichParagraph) {
    let align = paragraph.align;
    let (mut left, mut right) = paragraph.split_at(byte);
    left.align = align;
    right.align = None;
    (left, right)
}

fn table_with_cells(rows: usize, columns: usize) -> RichTable {
    let mut table = RichTable::default();
    for row_index in 0..rows {
        let mut row = RichRow::default();
        for _ in 0..columns {
            row.cells.push(RichCell {
                blocks: vec![default_empty_paragraph()],
                align: None,
                header: row_index == 0,
            });
        }
        table.rows.push(row);
    }
    table.alignments = vec![None; columns];
    table
}

fn empty_table_cell() -> RichCell {
    RichCell {
        blocks: vec![default_empty_paragraph()],
        align: None,
        header: false,
    }
}

fn table_dimensions(table: &RichTable) -> (usize, usize) {
    let columns = table.alignments.len().max(
        table
            .rows
            .iter()
            .map(|row| row.cells.len())
            .max()
            .unwrap_or(0),
    );
    (table.rows.len(), columns)
}

fn normalize_table(table: &mut RichTable) -> bool {
    let (_, columns) = table_dimensions(table);
    let mut changed = false;
    if table.alignments.len() != columns {
        table.alignments.resize(columns, None);
        changed = true;
    }
    for row in &mut table.rows {
        if row.cells.len() < columns {
            row.cells.resize_with(columns, empty_table_cell);
            changed = true;
        } else if row.cells.len() > columns {
            row.cells.truncate(columns);
            changed = true;
        }
    }
    changed
}

fn table_header_row(table: &RichTable) -> bool {
    table
        .rows
        .first()
        .is_some_and(|row| !row.cells.is_empty() && row.cells.iter().all(|cell| cell.header))
}

fn cell_first_leaf(
    document: &RichDocument,
    table: &BlockPath,
    row: usize,
    col: usize,
) -> Option<usize> {
    let RichBlock::Table(value) = block_ref(document, table) else {
        panic!("a table path names a table");
    };
    let cell = value.rows.get(row)?.cells.get(col)?;
    let container = ContainerPath::Cell {
        table: Box::new(table.clone()),
        row,
        col,
    };
    let mut leaves = Vec::new();
    collect_leaves(&cell.blocks, &container, &mut leaves);
    let first = leaves.first()?;
    leaf_index_of(document, first)
}

fn default_empty_paragraph() -> RichBlock {
    RichBlock::Paragraph(RichParagraph::default())
}

fn convert_leaf_kind(block: &mut RichBlock, kind: RichBlockKind) -> bool {
    match kind {
        RichBlockKind::Paragraph => match block {
            RichBlock::Paragraph(_) => false,
            RichBlock::Heading { paragraph, .. } => {
                *block = RichBlock::Paragraph(paragraph.clone());
                true
            }
            RichBlock::CodeBlock { text, .. } => {
                *block =
                    RichBlock::Paragraph(RichParagraph::new(vec![RichRun::plain(text.clone())]));
                true
            }
            _ => false,
        },
        RichBlockKind::Heading(level) => {
            assert!(
                (1..=6).contains(&level),
                "a heading level lies between 1 and 6"
            );
            if matches!(block, RichBlock::Heading { level: current, .. } if *current == level) {
                return false;
            }
            let paragraph = match block {
                RichBlock::Paragraph(paragraph) | RichBlock::Heading { paragraph, .. } => {
                    paragraph.clone()
                }
                RichBlock::CodeBlock { text, .. } => {
                    RichParagraph::new(vec![RichRun::plain(text.clone())])
                }
                _ => return false,
            };
            *block = RichBlock::Heading { level, paragraph };
            true
        }
        RichBlockKind::Code => match block {
            RichBlock::CodeBlock { .. } => false,
            RichBlock::Paragraph(paragraph) | RichBlock::Heading { paragraph, .. } => {
                let text = paragraph.text();
                *block = RichBlock::CodeBlock {
                    language: None,
                    text,
                };
                true
            }
            _ => false,
        },
        RichBlockKind::List { .. } | RichBlockKind::Quote => {
            unreachable!("block conversion handles containers separately")
        }
    }
}

fn convert_leaf_kinds(
    blocks: &mut [RichBlock],
    counter: &mut usize,
    start: usize,
    end: usize,
    kind: RichBlockKind,
    changed: &mut bool,
) {
    for block in blocks {
        match block {
            RichBlock::Paragraph(_) | RichBlock::Heading { .. } | RichBlock::CodeBlock { .. } => {
                let index = *counter;
                *counter += 1;
                if index >= start && index <= end && convert_leaf_kind(block, kind) {
                    *changed = true;
                }
            }
            RichBlock::List(list) => {
                for item in &mut list.items {
                    convert_leaf_kinds(item, counter, start, end, kind, changed);
                }
            }
            RichBlock::Table(table) => {
                for row in &mut table.rows {
                    for cell in &mut row.cells {
                        convert_leaf_kinds(&mut cell.blocks, counter, start, end, kind, changed);
                    }
                }
            }
            RichBlock::BlockQuote(inner) => {
                convert_leaf_kinds(inner, counter, start, end, kind, changed);
            }
        }
    }
}

fn apply_list_kind_to_item(
    blocks: Vec<RichBlock>,
    counter: &mut usize,
    start: usize,
    end: usize,
    ordered: bool,
    changed: &mut bool,
) -> (Vec<RichBlock>, bool) {
    let mut direct = false;
    let mut out = Vec::new();
    for block in blocks {
        match block {
            leaf @ (RichBlock::Paragraph(_)
            | RichBlock::Heading { .. }
            | RichBlock::CodeBlock { .. }) => {
                let index = *counter;
                *counter += 1;
                if index >= start && index <= end {
                    direct = true;
                }
                out.push(leaf);
            }
            RichBlock::List(list) => {
                out.extend(apply_list_kind_to_list(
                    list, counter, start, end, ordered, changed,
                ));
            }
            RichBlock::BlockQuote(inner) => {
                let inner = apply_list_kind_to_blocks(inner, counter, start, end, ordered, changed);
                out.push(RichBlock::BlockQuote(inner));
            }
            RichBlock::Table(mut table) => {
                for row in &mut table.rows {
                    for cell in &mut row.cells {
                        let blocks = std::mem::take(&mut cell.blocks);
                        cell.blocks = apply_list_kind_to_blocks(
                            blocks, counter, start, end, ordered, changed,
                        );
                    }
                }
                out.push(RichBlock::Table(table));
            }
        }
    }
    (out, direct)
}

fn apply_list_kind_to_list(
    list: RichList,
    counter: &mut usize,
    start: usize,
    end: usize,
    ordered: bool,
    changed: &mut bool,
) -> Vec<RichBlock> {
    let original_ordered = list.ordered;
    let original_start = list.start;
    let mut results = Vec::with_capacity(list.items.len());
    for item in list.items {
        results.push(apply_list_kind_to_item(
            item, counter, start, end, ordered, changed,
        ));
    }
    let direct = results.iter().any(|(_, selected)| *selected);
    if direct && original_ordered == ordered {
        *changed = true;
        let mut out = Vec::new();
        let mut pending = Vec::new();
        let mut pending_start = original_start;
        for (index, (blocks, selected)) in results.into_iter().enumerate() {
            if selected {
                if !pending.is_empty() {
                    out.push(RichBlock::List(RichList {
                        ordered: original_ordered,
                        start: pending_start,
                        items: std::mem::take(&mut pending),
                    }));
                }
                out.extend(blocks);
            } else {
                if pending.is_empty() {
                    pending_start = original_start + index as u64;
                }
                pending.push(blocks);
            }
        }
        if !pending.is_empty() {
            out.push(RichBlock::List(RichList {
                ordered: original_ordered,
                start: pending_start,
                items: pending,
            }));
        }
        out
    } else {
        let new_ordered = if direct {
            *changed = true;
            ordered
        } else {
            original_ordered
        };
        vec![RichBlock::List(RichList {
            ordered: new_ordered,
            start: original_start,
            items: results.into_iter().map(|(blocks, _)| blocks).collect(),
        })]
    }
}

fn apply_list_kind_to_blocks(
    blocks: Vec<RichBlock>,
    counter: &mut usize,
    start: usize,
    end: usize,
    ordered: bool,
    changed: &mut bool,
) -> Vec<RichBlock> {
    let mut out = Vec::new();
    let mut open_list = false;
    for block in blocks {
        match block {
            leaf @ (RichBlock::Paragraph(_)
            | RichBlock::Heading { .. }
            | RichBlock::CodeBlock { .. }) => {
                let index = *counter;
                *counter += 1;
                if index >= start && index <= end {
                    if open_list {
                        let Some(RichBlock::List(list)) = out.last_mut() else {
                            panic!("an open converted list block");
                        };
                        list.items.push(vec![leaf]);
                    } else {
                        out.push(RichBlock::List(RichList {
                            ordered,
                            start: 1,
                            items: vec![vec![leaf]],
                        }));
                        open_list = true;
                    }
                    *changed = true;
                } else {
                    out.push(leaf);
                    open_list = false;
                }
            }
            RichBlock::List(list) => {
                open_list = false;
                out.extend(apply_list_kind_to_list(
                    list, counter, start, end, ordered, changed,
                ));
            }
            RichBlock::BlockQuote(inner) => {
                open_list = false;
                let inner = apply_list_kind_to_blocks(inner, counter, start, end, ordered, changed);
                out.push(RichBlock::BlockQuote(inner));
            }
            RichBlock::Table(mut table) => {
                open_list = false;
                for row in &mut table.rows {
                    for cell in &mut row.cells {
                        let blocks = std::mem::take(&mut cell.blocks);
                        cell.blocks = apply_list_kind_to_blocks(
                            blocks, counter, start, end, ordered, changed,
                        );
                    }
                }
                out.push(RichBlock::Table(table));
            }
        }
    }
    out
}

fn apply_quote_kind_to_blocks(
    blocks: Vec<RichBlock>,
    counter: &mut usize,
    start: usize,
    end: usize,
    changed: &mut bool,
) -> Vec<RichBlock> {
    let mut out = Vec::new();
    let mut open_quote = false;
    for block in blocks {
        match block {
            leaf @ (RichBlock::Paragraph(_)
            | RichBlock::Heading { .. }
            | RichBlock::CodeBlock { .. }) => {
                let index = *counter;
                *counter += 1;
                if index >= start && index <= end {
                    if open_quote {
                        let Some(RichBlock::BlockQuote(inner)) = out.last_mut() else {
                            panic!("an open converted quote block");
                        };
                        inner.push(leaf);
                    } else {
                        out.push(RichBlock::BlockQuote(vec![leaf]));
                        open_quote = true;
                    }
                    *changed = true;
                } else {
                    out.push(leaf);
                    open_quote = false;
                }
            }
            RichBlock::List(mut list) => {
                open_quote = false;
                for item in &mut list.items {
                    let blocks = std::mem::take(item);
                    *item = apply_quote_kind_to_blocks(blocks, counter, start, end, changed);
                }
                out.push(RichBlock::List(list));
            }
            RichBlock::Table(mut table) => {
                open_quote = false;
                for row in &mut table.rows {
                    for cell in &mut row.cells {
                        let blocks = std::mem::take(&mut cell.blocks);
                        cell.blocks =
                            apply_quote_kind_to_blocks(blocks, counter, start, end, changed);
                    }
                }
                out.push(RichBlock::Table(table));
            }
            RichBlock::BlockQuote(inner) => {
                open_quote = false;
                let count = blocks_leaf_count(&inner);
                let first = *counter;
                *counter += count;
                if count > 0 && first <= end && first + count > start {
                    out.extend(inner);
                    *changed = true;
                } else {
                    out.push(RichBlock::BlockQuote(inner));
                }
            }
        }
    }
    out
}

fn find_list_item(address: &LeafAddress) -> Option<(BlockPath, usize)> {
    let mut block = address.block.clone();
    loop {
        match block.container.clone() {
            ContainerPath::ListItem { list, item } => return Some((*list, item)),
            ContainerPath::Root => return None,
            ContainerPath::Quote { quote } => block = *quote,
            ContainerPath::Cell { table, .. } => block = *table,
        }
    }
}

fn address_in_list_item(address: &LeafAddress, list_path: &BlockPath, item: usize) -> bool {
    let mut block = address.block.clone();
    loop {
        match block.container.clone() {
            ContainerPath::ListItem {
                list,
                item: container_item,
            } => {
                if *list == *list_path && container_item == item {
                    return true;
                }
                block = *list;
            }
            ContainerPath::Root => return false,
            ContainerPath::Quote { quote } => block = *quote,
            ContainerPath::Cell { table, .. } => block = *table,
        }
    }
}

fn list_item_leaf_range(
    leaves: &[LeafAddress],
    list_path: &BlockPath,
    item: usize,
) -> Range<usize> {
    let first = leaves
        .iter()
        .position(|address| address_in_list_item(address, list_path, item));
    let Some(first) = first else {
        return 0..0;
    };
    let last = leaves
        .iter()
        .rposition(|address| address_in_list_item(address, list_path, item))
        .expect("the list item has leaves");
    first..last + 1
}

fn snapshot_document(document: &mut RichDocument) -> Vec<LeafAddress> {
    if document.blocks.is_empty() {
        document.blocks.push(default_empty_paragraph());
    }
    let mut leaves = Vec::new();
    collect_leaves(&document.blocks, &ContainerPath::Root, &mut leaves);
    leaves
}

#[derive(Clone, Debug)]
struct RichSnapshot {
    document: RichDocument,
    anchor: RichDocumentPos,
    focus: RichDocumentPos,
}

#[derive(Clone, Debug)]
struct RichPreedit {
    base: RichSnapshot,
    start: RichDocumentPos,
    text: String,
}

pub struct RichTextEditor {
    document: RichDocument,
    anchor: RichDocumentPos,
    focus: RichDocumentPos,
    scroll_y: f32,
    revision: u64,
    undo: Vec<RichSnapshot>,
    redo: Vec<RichSnapshot>,
    preedit: Option<RichPreedit>,
}

impl RichTextEditor {
    pub fn new(document: RichDocument) -> Self {
        Self {
            document,
            anchor: RichDocumentPos { leaf: 0, byte: 0 },
            focus: RichDocumentPos { leaf: 0, byte: 0 },
            scroll_y: 0.0,
            revision: 1,
            undo: Vec::new(),
            redo: Vec::new(),
            preedit: None,
        }
    }

    pub fn document(&self) -> &RichDocument {
        &self.document
    }

    pub fn revision(&self) -> u64 {
        self.revision
    }

    pub fn anchor(&self) -> RichDocumentPos {
        self.anchor
    }

    pub fn focus(&self) -> RichDocumentPos {
        self.focus
    }

    pub fn has_selection(&self) -> bool {
        self.anchor != self.focus
    }

    pub fn has_preedit(&self) -> bool {
        self.preedit.is_some()
    }

    pub fn scroll_y(&self) -> f32 {
        self.scroll_y
    }

    pub fn set_scroll_y(&mut self, scroll_y: f32) -> bool {
        assert!(
            scroll_y.is_finite() && scroll_y >= 0.0,
            "the editor scroll offset is finite and non-negative"
        );
        if self.scroll_y == scroll_y {
            return false;
        }
        self.scroll_y = scroll_y;
        true
    }

    pub fn set_preedit(&mut self, text: &str) -> bool {
        if let Some(active) = &self.preedit
            && active.text == text
        {
            return false;
        }
        if text.is_empty() {
            return self.cancel_preedit();
        }
        let base = match self.preedit.take() {
            Some(active) => active.base,
            None => self.snapshot(),
        };
        self.document = base.document.clone();
        self.anchor = base.anchor;
        self.focus = base.focus;
        let start = self
            .selection_range()
            .map_or(self.focus, |(start, _)| start);
        self.insert_text_internal(text);
        self.preedit = Some(RichPreedit {
            base,
            start,
            text: text.to_string(),
        });
        self.revision += 1;
        true
    }

    pub fn cancel_preedit(&mut self) -> bool {
        let Some(active) = self.preedit.take() else {
            return false;
        };
        self.document = active.base.document;
        self.anchor = active.base.anchor;
        self.focus = active.base.focus;
        self.revision += 1;
        true
    }

    fn leave_preedit(&mut self) {
        if self.preedit.is_some() {
            self.cancel_preedit();
        }
    }

    fn preedit_range(&self) -> Option<(RichDocumentPos, RichDocumentPos)> {
        let active = self.preedit.as_ref()?;
        Some((
            active.start,
            if position_order(active.start, self.focus) == Ordering::Less {
                self.focus
            } else {
                active.start
            },
        ))
    }

    pub fn selection_plain_offsets(&self) -> (usize, usize) {
        let leaves = self.leaves();
        if leaves.is_empty() {
            return (0, 0);
        }
        let offset = |position: RichDocumentPos| -> usize {
            let leaf = position.leaf.min(leaves.len() - 1);
            let mut cursor = 0usize;
            for (index, address) in leaves.iter().enumerate() {
                let length = leaf_text_len(&self.document, address);
                if index == leaf {
                    return cursor + position.byte.min(length);
                }
                cursor += length + 1;
            }
            cursor
        };
        (offset(self.anchor), offset(self.focus))
    }

    pub fn semantic_text(&self) -> String {
        rich_semantic_text(&self.document)
    }

    pub fn set_selection_offsets(&mut self, anchor: usize, focus: usize) -> bool {
        let leaves = self.leaves();
        if leaves.is_empty() {
            return self.set_selection(
                RichDocumentPos { leaf: 0, byte: 0 },
                RichDocumentPos { leaf: 0, byte: 0 },
            );
        }
        let position = |offset: usize| -> RichDocumentPos {
            let mut cursor = 0usize;
            for (leaf_index, address) in leaves.iter().enumerate() {
                let text = leaf_text(&self.document, address);
                let length = text.len();
                if offset <= cursor + length || leaf_index + 1 == leaves.len() {
                    let byte = offset.saturating_sub(cursor).min(length);
                    return RichDocumentPos {
                        leaf: leaf_index,
                        byte: clamp_byte(&text, byte),
                    };
                }
                cursor += length + 1;
            }
            RichDocumentPos { leaf: 0, byte: 0 }
        };
        let anchor = position(anchor);
        let focus = position(focus);
        self.set_selection(anchor, focus)
    }

    pub fn selection_range(&self) -> Option<(RichDocumentPos, RichDocumentPos)> {
        if self.anchor == self.focus {
            return None;
        }
        if position_order(self.anchor, self.focus) == Ordering::Less {
            Some((self.anchor, self.focus))
        } else {
            Some((self.focus, self.anchor))
        }
    }

    pub fn set_document(&mut self, document: RichDocument) -> bool {
        self.leave_preedit();
        if self.document == document {
            return false;
        }
        self.document = document;
        let leaves = self.leaves();
        self.anchor = clamp_position(&self.document, &leaves, self.anchor);
        self.focus = clamp_position(&self.document, &leaves, self.focus);
        self.undo.clear();
        self.redo.clear();
        self.revision += 1;
        true
    }

    fn leaves(&self) -> Vec<LeafAddress> {
        let mut leaves = Vec::new();
        collect_leaves(&self.document.blocks, &ContainerPath::Root, &mut leaves);
        leaves
    }

    fn snapshot(&self) -> RichSnapshot {
        RichSnapshot {
            document: self.document.clone(),
            anchor: self.anchor,
            focus: self.focus,
        }
    }

    fn restore(&mut self, snapshot: RichSnapshot) {
        self.document = snapshot.document;
        let leaves = self.leaves();
        self.anchor = clamp_position(&self.document, &leaves, snapshot.anchor);
        self.focus = clamp_position(&self.document, &leaves, snapshot.focus);
        self.revision += 1;
    }

    fn commit_change(&mut self, snapshot: RichSnapshot) -> bool {
        let document_changed = self.document != snapshot.document;
        let selection_changed = self.anchor != snapshot.anchor || self.focus != snapshot.focus;
        let leaves = self.leaves();
        self.anchor = clamp_position(&self.document, &leaves, self.anchor);
        self.focus = clamp_position(&self.document, &leaves, self.focus);
        let clamped_changed = self.anchor != snapshot.anchor || self.focus != snapshot.focus;
        if document_changed {
            self.undo.push(snapshot);
            if self.undo.len() > UNDO_LIMIT {
                self.undo.remove(0);
            }
            self.redo.clear();
        }
        if document_changed || selection_changed || clamped_changed {
            self.revision += 1;
        }
        document_changed
    }

    pub fn can_undo(&self) -> bool {
        !self.undo.is_empty()
    }

    pub fn can_redo(&self) -> bool {
        !self.redo.is_empty()
    }

    pub fn undo(&mut self) -> bool {
        self.leave_preedit();
        let Some(snapshot) = self.undo.pop() else {
            return false;
        };
        self.redo.push(self.snapshot());
        self.restore(snapshot);
        true
    }

    pub fn redo(&mut self) -> bool {
        self.leave_preedit();
        let Some(snapshot) = self.redo.pop() else {
            return false;
        };
        self.undo.push(self.snapshot());
        self.restore(snapshot);
        true
    }

    pub fn ensure_paragraph(&mut self) -> bool {
        if !self.document.blocks.is_empty() {
            return false;
        }
        self.document.blocks.push(default_empty_paragraph());
        self.anchor = RichDocumentPos { leaf: 0, byte: 0 };
        self.focus = RichDocumentPos { leaf: 0, byte: 0 };
        self.revision += 1;
        true
    }

    fn collapse(&mut self, position: RichDocumentPos) {
        self.anchor = position;
        self.focus = position;
    }

    fn delete_leaf_range(&mut self, address: &LeafAddress, range: Range<usize>) -> bool {
        if range.start >= range.end {
            return false;
        }
        match block_mut(&mut self.document, &address.block) {
            RichBlock::Paragraph(paragraph) | RichBlock::Heading { paragraph, .. } => {
                delete_paragraph_range(paragraph, range)
            }
            RichBlock::CodeBlock { text, .. } => {
                text.replace_range(range, "");
                true
            }
            _ => false,
        }
    }

    fn delete_selection_internal(&mut self) {
        let Some((start, end)) = self.selection_range() else {
            return;
        };
        let leaves = self.leaves();
        if leaves.is_empty() || start.leaf >= leaves.len() || end.leaf >= leaves.len() {
            self.collapse(RichDocumentPos { leaf: 0, byte: 0 });
            return;
        }
        let start = clamp_position(&self.document, &leaves, start);
        let end = clamp_position(&self.document, &leaves, end);
        if start.leaf == end.leaf {
            let address = leaves[start.leaf].clone();
            self.delete_leaf_range(&address, start.byte..end.byte);
            self.collapse(start);
            return;
        }
        let suffix = suffix_content(&self.document, &leaves, end);
        let start_in_table = cell_of_address(&leaves[start.leaf]).is_some();
        let end_in_table = cell_of_address(&leaves[end.leaf]).is_some();
        let mut counter = 0usize;
        let blocks = std::mem::take(&mut self.document.blocks);
        self.document.blocks = if start_in_table || end_in_table {
            delete_without_merge_blocks(blocks, &mut counter, start, end, &suffix)
        } else {
            delete_merge_blocks(blocks, &mut counter, start, end, &suffix)
        };
        if self.document.blocks.is_empty() {
            self.document.blocks.push(default_empty_paragraph());
        }
        let leaves = self.leaves();
        let position = clamp_position(&self.document, &leaves, start);
        self.collapse(position);
    }

    fn insert_paragraph_internal(&mut self) -> RichDocumentPos {
        let leaves = snapshot_document(&mut self.document);
        let focus = clamp_position(&self.document, &leaves, self.focus);
        let address = leaves[focus.leaf].clone();
        let byte = focus.byte;
        match address.kind {
            LeafKind::CodeBlock => {
                if let RichBlock::CodeBlock { text, .. } =
                    block_mut(&mut self.document, &address.block)
                {
                    text.insert(byte, '\n');
                }
                let position = RichDocumentPos {
                    leaf: focus.leaf,
                    byte: byte + 1,
                };
                self.collapse(position);
                return position;
            }
            LeafKind::Paragraph | LeafKind::Heading(_) => {}
        }
        let paragraph = match block_mut(&mut self.document, &address.block) {
            RichBlock::Paragraph(paragraph) | RichBlock::Heading { paragraph, .. } => {
                paragraph.clone()
            }
            _ => unreachable!(),
        };
        let (left, right) = split_paragraph_at(&paragraph, byte);
        let original_kind = address.kind;
        let list_parent = match &address.block.container {
            ContainerPath::ListItem { list, item } => Some((list.clone(), *item)),
            _ => None,
        };
        if let Some((list_path, item)) = list_parent
            && matches!(original_kind, LeafKind::Paragraph)
        {
            let left_block = RichBlock::Paragraph(left);
            let right_block = RichBlock::Paragraph(right);
            {
                let blocks = container_blocks_mut(&mut self.document, &address.block.container);
                blocks[address.block.index] = left_block;
            }
            match block_mut(&mut self.document, &list_path) {
                RichBlock::List(list) => {
                    list.items.insert(item + 1, vec![right_block]);
                }
                _ => panic!("a list item belongs to a list"),
            }
            let new_address = LeafAddress {
                block: BlockPath {
                    container: ContainerPath::ListItem {
                        list: list_path,
                        item: item + 1,
                    },
                    index: 0,
                },
                kind: LeafKind::Paragraph,
            };
            let leaf = leaf_index_of(&self.document, &new_address)
                .expect("the inserted list item paragraph exists");
            let position = RichDocumentPos { leaf, byte: 0 };
            self.collapse(position);
            return position;
        }
        let left_block = block_from_kind(original_kind, left);
        let right_kind = match original_kind {
            LeafKind::Heading(_) => LeafKind::Paragraph,
            other => other,
        };
        let right_block = block_from_kind(right_kind, right);
        {
            let blocks = container_blocks_mut(&mut self.document, &address.block.container);
            blocks[address.block.index] = left_block;
            blocks.insert(address.block.index + 1, right_block);
        }
        let position = RichDocumentPos {
            leaf: focus.leaf + 1,
            byte: 0,
        };
        self.collapse(position);
        position
    }

    pub fn insert_text(&mut self, text: &str) -> bool {
        if text.is_empty() {
            return false;
        }
        self.leave_preedit();
        let snapshot = self.snapshot();
        self.insert_text_internal(text);
        self.commit_change(snapshot)
    }

    fn insert_text_internal(&mut self, text: &str) {
        snapshot_document(&mut self.document);
        if self.has_selection() {
            self.delete_selection_internal();
        }
        let mut lines = text.split('\n').peekable();
        while let Some(line) = lines.next() {
            if !line.is_empty() {
                let leaves = self.leaves();
                let focus = clamp_position(&self.document, &leaves, self.focus);
                if let Some(address) = leaves.get(focus.leaf).cloned() {
                    match address.kind {
                        LeafKind::CodeBlock => {
                            if let RichBlock::CodeBlock { text: code, .. } =
                                block_mut(&mut self.document, &address.block)
                            {
                                code.insert_str(focus.byte, line);
                            }
                        }
                        LeafKind::Paragraph | LeafKind::Heading(_) => {
                            if let RichBlock::Paragraph(paragraph)
                            | RichBlock::Heading { paragraph, .. } =
                                block_mut(&mut self.document, &address.block)
                            {
                                insert_paragraph_text(paragraph, focus.byte, line);
                            }
                        }
                    }
                    let position = RichDocumentPos {
                        leaf: focus.leaf,
                        byte: focus.byte + line.len(),
                    };
                    self.collapse(position);
                }
            }
            if lines.peek().is_some() {
                self.insert_paragraph_internal();
            }
        }
        let leaves = self.leaves();
        self.anchor = clamp_position(&self.document, &leaves, self.anchor);
        self.focus = clamp_position(&self.document, &leaves, self.focus);
    }

    pub fn enter(&mut self) -> bool {
        self.leave_preedit();
        let snapshot = self.snapshot();
        snapshot_document(&mut self.document);
        if self.has_selection() {
            self.delete_selection_internal();
        }
        self.insert_paragraph_internal();
        self.commit_change(snapshot)
    }

    pub fn backspace(&mut self) -> bool {
        self.leave_preedit();
        let snapshot = self.snapshot();
        let leaves = self.leaves();
        if leaves.is_empty() {
            return false;
        }
        if self.has_selection() {
            self.delete_selection_internal();
            return self.commit_change(snapshot);
        }
        let focus = clamp_position(&self.document, &leaves, self.focus);
        self.collapse(focus);
        let address = leaves[focus.leaf].clone();
        if focus.byte > 0 {
            let text = leaf_text(&self.document, &address);
            let previous = prev_grapheme(&text, focus.byte);
            self.delete_leaf_range(&address, previous..focus.byte);
            self.collapse(RichDocumentPos {
                leaf: focus.leaf,
                byte: previous,
            });
            return self.commit_change(snapshot);
        }
        if focus.leaf == 0 || !paragraph_like(&address) {
            return false;
        }
        let previous_address = leaves[focus.leaf - 1].clone();
        if !paragraph_like(&previous_address) {
            return false;
        }
        let current_cell = cell_of_address(&address);
        let previous_cell = cell_of_address(&previous_address);
        if current_cell != previous_cell && (current_cell.is_some() || previous_cell.is_some()) {
            return false;
        }
        let incoming = paragraph_of(block_ref(&self.document, &address.block)).clone();
        let previous_len = leaf_text_len(&self.document, &previous_address);
        append_paragraph_block(
            block_mut(&mut self.document, &previous_address.block),
            &incoming,
        );
        let mut counter = 0usize;
        let removed = remove_leaf_at(&mut self.document.blocks, focus.leaf, &mut counter);
        assert!(removed, "the current leaf exists during backspace");
        self.collapse(RichDocumentPos {
            leaf: focus.leaf - 1,
            byte: previous_len,
        });
        self.commit_change(snapshot)
    }

    pub fn delete(&mut self) -> bool {
        self.leave_preedit();
        let snapshot = self.snapshot();
        let leaves = self.leaves();
        if leaves.is_empty() {
            return false;
        }
        if self.has_selection() {
            self.delete_selection_internal();
            return self.commit_change(snapshot);
        }
        let focus = clamp_position(&self.document, &leaves, self.focus);
        self.collapse(focus);
        let address = leaves[focus.leaf].clone();
        let text = leaf_text(&self.document, &address);
        if focus.byte < text.len() {
            let next = next_grapheme(&text, focus.byte);
            self.delete_leaf_range(&address, focus.byte..next);
            return self.commit_change(snapshot);
        }
        if focus.leaf + 1 >= leaves.len()
            || !paragraph_like(&address)
            || !paragraph_like(&leaves[focus.leaf + 1])
        {
            return false;
        }
        let next_address = leaves[focus.leaf + 1].clone();
        let current_cell = cell_of_address(&address);
        let next_cell = cell_of_address(&next_address);
        if current_cell != next_cell && (current_cell.is_some() || next_cell.is_some()) {
            return false;
        }
        let incoming = paragraph_of(block_ref(&self.document, &next_address.block)).clone();
        let current_len = text.len();
        append_paragraph_block(block_mut(&mut self.document, &address.block), &incoming);
        let mut counter = 0usize;
        let removed = remove_leaf_at(&mut self.document.blocks, focus.leaf + 1, &mut counter);
        assert!(removed, "the next leaf exists during delete");
        self.collapse(RichDocumentPos {
            leaf: focus.leaf,
            byte: current_len,
        });
        self.commit_change(snapshot)
    }

    pub fn paste_text(&mut self, text: &str) -> bool {
        self.insert_text(text)
    }

    pub fn paste_document(&mut self, source: &RichDocument) -> bool {
        if source.blocks.is_empty() {
            return false;
        }
        self.leave_preedit();
        let mut source_leaves = Vec::new();
        collect_leaves(&source.blocks, &ContainerPath::Root, &mut source_leaves);
        if source_leaves.is_empty() {
            return false;
        }
        let snapshot = self.snapshot();
        snapshot_document(&mut self.document);
        if self.has_selection() {
            self.delete_selection_internal();
        }
        let leaves_now = self.leaves();
        let focus = clamp_position(&self.document, &leaves_now, self.focus);
        self.collapse(focus);
        let address = leaves_now[focus.leaf].clone();
        if source.blocks.len() == 1
            && let RichBlock::Paragraph(paragraph) = &source.blocks[0]
            && paragraph.align.is_none()
            && paragraph_like(&address)
        {
            let total = paragraph.text_len();
            let runs = paragraph.runs.clone();
            if let RichBlock::Paragraph(target)
            | RichBlock::Heading {
                paragraph: target, ..
            } = block_mut(&mut self.document, &address.block)
            {
                insert_runs_into_paragraph(target, focus.byte, &runs);
            }
            self.collapse(RichDocumentPos {
                leaf: focus.leaf,
                byte: focus.byte + total,
            });
            return self.commit_change(snapshot);
        }
        if !paragraph_like(&address) {
            let plain = source.plain_text();
            if let RichBlock::CodeBlock { text, .. } = block_mut(&mut self.document, &address.block)
            {
                text.insert_str(focus.byte, &plain);
            }
            self.collapse(RichDocumentPos {
                leaf: focus.leaf,
                byte: focus.byte + plain.len(),
            });
            return self.commit_change(snapshot);
        }
        let paragraph = match block_mut(&mut self.document, &address.block) {
            RichBlock::Paragraph(paragraph) | RichBlock::Heading { paragraph, .. } => {
                paragraph.clone()
            }
            _ => unreachable!(),
        };
        let length = paragraph.text_len();
        let pasted_count = source_leaves.len();
        let last_source_address = source_leaves.last().expect("source has leaves").clone();
        let last_source_len = leaf_text_len(source, &last_source_address);
        let byte = focus.byte;
        if byte == 0 && length == 0 {
            let blocks = container_blocks_mut(&mut self.document, &address.block.container);
            blocks.remove(address.block.index);
            for (offset, block) in source.blocks.iter().enumerate() {
                blocks.insert(address.block.index + offset, block.clone());
            }
            let leaf = focus.leaf + pasted_count - 1;
            self.collapse(RichDocumentPos {
                leaf,
                byte: last_source_len,
            });
            return self.commit_change(snapshot);
        }
        let (left, right) = split_paragraph_at(&paragraph, byte);
        let left_text_len = left.text_len();
        let right_text_len = right.text_len();
        if byte == 0 {
            let blocks = container_blocks_mut(&mut self.document, &address.block.container);
            for (offset, block) in source.blocks.iter().enumerate() {
                blocks.insert(address.block.index + offset, block.clone());
            }
            let leaf = focus.leaf + pasted_count - 1;
            self.collapse(RichDocumentPos {
                leaf,
                byte: last_source_len,
            });
        } else if byte >= length || right_text_len == 0 {
            let left_block = block_from_kind(address.kind, left);
            let blocks = container_blocks_mut(&mut self.document, &address.block.container);
            blocks[address.block.index] = left_block;
            for (offset, block) in source.blocks.iter().enumerate() {
                blocks.insert(address.block.index + 1 + offset, block.clone());
            }
            let leaf = focus.leaf + pasted_count;
            self.collapse(RichDocumentPos {
                leaf,
                byte: last_source_len,
            });
        } else {
            let left_block = block_from_kind(address.kind, left);
            let right_block = RichBlock::Paragraph(right);
            let blocks = container_blocks_mut(&mut self.document, &address.block.container);
            blocks[address.block.index] = left_block;
            for (offset, block) in source.blocks.iter().enumerate() {
                blocks.insert(address.block.index + 1 + offset, block.clone());
            }
            blocks.insert(address.block.index + 1 + source.blocks.len(), right_block);
            let leaf = focus.leaf + pasted_count;
            self.collapse(RichDocumentPos {
                leaf,
                byte: last_source_len,
            });
        }
        let _ = left_text_len;
        self.commit_change(snapshot)
    }

    pub fn selected_text(&self) -> Option<String> {
        let (start, end) = self.selection_range()?;
        let leaves = self.leaves();
        if leaves.is_empty() {
            return None;
        }
        let mut out = String::new();
        let last = end.leaf.min(leaves.len() - 1);
        for (leaf_index, address) in leaves.iter().enumerate().take(last + 1).skip(start.leaf) {
            let text = leaf_text(&self.document, address);
            let range_start = if leaf_index == start.leaf {
                start.byte
            } else {
                0
            };
            let range_end = if leaf_index == end.leaf {
                end.byte.min(text.len())
            } else {
                text.len()
            };
            if leaf_index > start.leaf {
                out.push('\n');
            }
            if range_start < range_end {
                out.push_str(&text[range_start..range_end]);
            }
        }
        (!out.is_empty()).then_some(out)
    }

    pub fn cut_selection(&mut self) -> Option<String> {
        let selected = self.selected_text()?;
        self.leave_preedit();
        let snapshot = self.snapshot();
        self.delete_selection_internal();
        self.commit_change(snapshot);
        Some(selected)
    }

    pub fn selected_document(&self) -> Option<RichDocument> {
        let (start, end) = self.selection_range()?;
        let leaves = self.leaves();
        if leaves.is_empty() {
            return None;
        }
        let start = clamp_position(&self.document, &leaves, start);
        let end = clamp_position(&self.document, &leaves, end);
        if position_order(start, end) != Ordering::Less {
            return None;
        }
        let last = leaves.len() - 1;
        let last_len = leaf_text_len(&self.document, &leaves[last]);
        if start.leaf == 0 && start.byte == 0 && end.leaf == last && end.byte == last_len {
            return Some(self.document.clone());
        }
        let document = selection_document(&self.document, start, end);
        if blocks_leaf_count(&document.blocks) == 0 {
            None
        } else {
            Some(document)
        }
    }

    pub fn select_all(&mut self) -> bool {
        self.leave_preedit();
        let leaves = self.leaves();
        let (anchor, focus) = if leaves.is_empty() {
            (
                RichDocumentPos { leaf: 0, byte: 0 },
                RichDocumentPos { leaf: 0, byte: 0 },
            )
        } else {
            let last = leaves.len() - 1;
            let length = leaf_text_len(&self.document, &leaves[last]);
            (
                RichDocumentPos { leaf: 0, byte: 0 },
                RichDocumentPos {
                    leaf: last,
                    byte: length,
                },
            )
        };
        let changed = self.anchor != anchor || self.focus != focus;
        self.anchor = anchor;
        self.focus = focus;
        if changed {
            self.revision += 1;
        }
        changed
    }

    pub fn clear_selection(&mut self) -> bool {
        self.leave_preedit();
        if self.anchor == self.focus {
            return false;
        }
        self.focus = self.anchor;
        self.revision += 1;
        true
    }

    pub fn set_selection(&mut self, anchor: RichDocumentPos, focus: RichDocumentPos) -> bool {
        self.leave_preedit();
        let leaves = self.leaves();
        let anchor = clamp_position(&self.document, &leaves, anchor);
        let focus = clamp_position(&self.document, &leaves, focus);
        if self.anchor == anchor && self.focus == focus {
            return false;
        }
        self.anchor = anchor;
        self.focus = focus;
        self.revision += 1;
        true
    }

    pub fn click(
        &mut self,
        engine: &mut TextEngine,
        layout: &RichDocumentLayout,
        x: f32,
        y: f32,
    ) -> bool {
        self.leave_preedit();
        if layout.leaves.is_empty() || self.leaves().is_empty() {
            self.ensure_paragraph();
            self.collapse(RichDocumentPos { leaf: 0, byte: 0 });
            self.revision += 1;
            return true;
        }
        let leaf_index = hit_leaf_index(layout, x, y).min(self.leaves().len().saturating_sub(1));
        let leaf = &layout.leaves[leaf_index];
        let local_x = x - leaf.origin.x;
        let local_y = y - leaf.origin.y;
        let byte = hit_leaf_byte(engine, leaf, local_x, local_y);
        self.set_selection(
            RichDocumentPos {
                leaf: leaf_index,
                byte,
            },
            RichDocumentPos {
                leaf: leaf_index,
                byte,
            },
        )
    }

    pub fn select_word_at(
        &mut self,
        engine: &mut TextEngine,
        layout: &RichDocumentLayout,
        x: f32,
        y: f32,
    ) -> bool {
        self.leave_preedit();
        let leaves = self.leaves();
        if layout.leaves.is_empty() || leaves.is_empty() {
            return self.select_range_at(engine, layout, x, y, true);
        }
        let leaf_index = hit_leaf_index(layout, x, y).min(leaves.len() - 1);
        let leaf = &layout.leaves[leaf_index];
        let parley_layout = build_leaf_parley(engine, leaf);
        let selection =
            Selection::word_from_point(&parley_layout, x - leaf.origin.x, y - leaf.origin.y);
        let anchor = RichDocumentPos {
            leaf: leaf_index,
            byte: clamp_byte(&leaf.text, leaf_real_byte(leaf, selection.anchor().index())),
        };
        let focus = RichDocumentPos {
            leaf: leaf_index,
            byte: clamp_byte(&leaf.text, leaf_real_byte(leaf, selection.focus().index())),
        };
        self.set_selection(anchor, focus)
    }

    pub fn select_line_at(
        &mut self,
        engine: &mut TextEngine,
        layout: &RichDocumentLayout,
        x: f32,
        y: f32,
    ) -> bool {
        self.leave_preedit();
        let leaves = self.leaves();
        if layout.leaves.is_empty() || leaves.is_empty() {
            return self.select_range_at(engine, layout, x, y, false);
        }
        let leaf_index = hit_leaf_index(layout, x, y).min(leaves.len() - 1);
        let leaf = &layout.leaves[leaf_index];
        let parley_layout = build_leaf_parley(engine, leaf);
        let selection =
            Selection::hard_line_from_point(&parley_layout, x - leaf.origin.x, y - leaf.origin.y);
        let anchor = RichDocumentPos {
            leaf: leaf_index,
            byte: clamp_byte(&leaf.text, leaf_real_byte(leaf, selection.anchor().index())),
        };
        let focus = RichDocumentPos {
            leaf: leaf_index,
            byte: clamp_byte(&leaf.text, leaf_real_byte(leaf, selection.focus().index())),
        };
        self.set_selection(anchor, focus)
    }

    fn select_range_at(
        &mut self,
        engine: &mut TextEngine,
        layout: &RichDocumentLayout,
        x: f32,
        y: f32,
        word: bool,
    ) -> bool {
        self.ensure_paragraph();
        let leaf = layout.leaves.first();
        let Some(leaf) = leaf else {
            return self.set_selection(
                RichDocumentPos { leaf: 0, byte: 0 },
                RichDocumentPos { leaf: 0, byte: 0 },
            );
        };
        let parley_layout = build_leaf_parley(engine, leaf);
        let selection = if word {
            Selection::word_from_point(&parley_layout, x, y)
        } else {
            Selection::hard_line_from_point(&parley_layout, x, y)
        };
        self.set_selection(
            RichDocumentPos {
                leaf: 0,
                byte: clamp_byte(&leaf.text, leaf_real_byte(leaf, selection.anchor().index())),
            },
            RichDocumentPos {
                leaf: 0,
                byte: clamp_byte(&leaf.text, leaf_real_byte(leaf, selection.focus().index())),
            },
        )
    }

    pub fn hit_position(
        &mut self,
        engine: &mut TextEngine,
        layout: &RichDocumentLayout,
        x: f32,
        y: f32,
    ) -> RichDocumentPos {
        let leaves = self.leaves();
        if leaves.is_empty() || layout.leaves.is_empty() {
            return RichDocumentPos { leaf: 0, byte: 0 };
        }
        let leaf_index = hit_leaf_index(layout, x, y).min(leaves.len() - 1);
        let leaf = &layout.leaves[leaf_index];
        let byte = hit_leaf_byte(engine, leaf, x - leaf.origin.x, y - leaf.origin.y);
        RichDocumentPos {
            leaf: leaf_index,
            byte,
        }
    }

    pub fn selection_bounds(
        &mut self,
        engine: &mut TextEngine,
        layout: &RichDocumentLayout,
    ) -> Option<(Rect, Rect)> {
        let (start, end) = self.selection_range()?;
        let rects = self.range_rects(engine, layout, start, end);
        let first = *rects.first()?;
        let last = *rects.last()?;
        Some((first, last))
    }

    pub fn drag(
        &mut self,
        engine: &mut TextEngine,
        layout: &RichDocumentLayout,
        x: f32,
        y: f32,
    ) -> bool {
        self.leave_preedit();
        let leaves = self.leaves();
        if leaves.is_empty() || layout.leaves.is_empty() {
            return false;
        }
        let leaf_index = layout
            .leaves
            .iter()
            .enumerate()
            .min_by(|(_, left), (_, right)| {
                let left_distance = if y < left.origin.y {
                    left.origin.y - y
                } else if y > left.origin.y + left.size.height.max(left.format.size) {
                    y - (left.origin.y + left.size.height.max(left.format.size))
                } else {
                    0.0
                };
                let right_distance = if y < right.origin.y {
                    right.origin.y - y
                } else if y > right.origin.y + right.size.height.max(right.format.size) {
                    y - (right.origin.y + right.size.height.max(right.format.size))
                } else {
                    0.0
                };
                left_distance
                    .partial_cmp(&right_distance)
                    .unwrap_or(Ordering::Equal)
            })
            .map(|(index, _)| index)
            .unwrap_or(0)
            .min(leaves.len() - 1);
        let leaf = &layout.leaves[leaf_index];
        let byte = hit_leaf_byte(engine, leaf, x - leaf.origin.x, y - leaf.origin.y);
        let target = RichDocumentPos {
            leaf: leaf_index,
            byte,
        };
        if self.focus == target {
            return false;
        }
        self.focus = target;
        self.revision += 1;
        true
    }

    pub fn move_cursor(
        &mut self,
        engine: &mut TextEngine,
        layout: &RichDocumentLayout,
        motion: EditorMotion,
        extend: bool,
    ) -> bool {
        self.leave_preedit();
        let leaves = self.leaves();
        if leaves.is_empty() || layout.leaves.len() != leaves.len() {
            let target = match motion {
                EditorMotion::BufferStart => RichDocumentPos { leaf: 0, byte: 0 },
                EditorMotion::BufferEnd => {
                    let length = leaves
                        .last()
                        .map_or(0, |address| leaf_text_len(&self.document, address));
                    RichDocumentPos {
                        leaf: leaves.len().saturating_sub(1),
                        byte: length,
                    }
                }
                _ => self.focus,
            };
            let changed = self.apply_cursor_target(target, extend);
            return changed;
        }
        let focus = clamp_position(&self.document, &leaves, self.focus);
        let target = match motion {
            EditorMotion::BufferStart => RichDocumentPos { leaf: 0, byte: 0 },
            EditorMotion::BufferEnd => {
                let last = leaves.len() - 1;
                RichDocumentPos {
                    leaf: last,
                    byte: leaf_text_len(&self.document, &leaves[last]),
                }
            }
            _ => {
                let leaf = &layout.leaves[focus.leaf];
                let moved = motion_in_leaf(engine, leaf, focus.byte, motion);
                let vertical_motion = matches!(motion, EditorMotion::Up | EditorMotion::Down);
                let moved_vertically = if vertical_motion && moved != focus.byte {
                    let from = caret_in_leaf(engine, leaf, focus.byte);
                    let to = caret_in_leaf(engine, leaf, moved);
                    (from.origin.y - to.origin.y).abs() > 0.5
                } else {
                    false
                };
                let target = RichDocumentPos {
                    leaf: focus.leaf,
                    byte: moved,
                };
                if moved != focus.byte && (!vertical_motion || moved_vertically) {
                    target
                } else {
                    match motion {
                        EditorMotion::Left | EditorMotion::WordLeft => {
                            if focus.leaf > 0 {
                                let previous = focus.leaf - 1;
                                RichDocumentPos {
                                    leaf: previous,
                                    byte: leaf_text_len(&self.document, &leaves[previous]),
                                }
                            } else {
                                focus
                            }
                        }
                        EditorMotion::Right | EditorMotion::WordRight => {
                            if focus.leaf + 1 < leaves.len() {
                                RichDocumentPos {
                                    leaf: focus.leaf + 1,
                                    byte: 0,
                                }
                            } else {
                                focus
                            }
                        }
                        EditorMotion::Up | EditorMotion::Down => {
                            let next_leaf = if motion == EditorMotion::Up {
                                focus.leaf.checked_sub(1)
                            } else {
                                (focus.leaf + 1 < leaves.len()).then_some(focus.leaf + 1)
                            };
                            if let Some(next_index) = next_leaf {
                                let current = &layout.leaves[focus.leaf];
                                let caret = caret_in_leaf(engine, current, focus.byte);
                                let caret_x = caret.origin.x + caret.size.width * 0.5;
                                let target_leaf = &layout.leaves[next_index];
                                let local_x = caret_x - target_leaf.origin.x;
                                let local_y = if motion == EditorMotion::Up {
                                    (target_leaf.size.height.max(target_leaf.format.size) - 1.0)
                                        .max(0.0)
                                } else {
                                    0.0
                                };
                                let byte = hit_leaf_byte(engine, target_leaf, local_x, local_y);
                                RichDocumentPos {
                                    leaf: next_index,
                                    byte,
                                }
                            } else {
                                focus
                            }
                        }
                        _ => focus,
                    }
                }
            }
        };
        self.apply_cursor_target(target, extend)
    }

    fn apply_cursor_target(&mut self, target: RichDocumentPos, extend: bool) -> bool {
        if extend {
            if self.focus == target {
                return false;
            }
            self.focus = target;
            self.revision += 1;
            true
        } else {
            let changed = self.anchor != target || self.focus != target;
            self.anchor = target;
            self.focus = target;
            if changed {
                self.revision += 1;
            }
            changed
        }
    }

    pub fn caret_rect(
        &mut self,
        engine: &mut TextEngine,
        layout: &RichDocumentLayout,
    ) -> Option<Rect> {
        let leaf = layout.leaves.get(self.focus.leaf)?;
        Some(caret_in_leaf(engine, leaf, self.focus.byte))
    }

    pub fn selection_rects(
        &mut self,
        engine: &mut TextEngine,
        layout: &RichDocumentLayout,
    ) -> Vec<Rect> {
        let Some((start, end)) = self.selection_range() else {
            return Vec::new();
        };
        self.range_rects(engine, layout, start, end)
    }

    pub fn preedit_rects(
        &mut self,
        engine: &mut TextEngine,
        layout: &RichDocumentLayout,
    ) -> Vec<Rect> {
        let Some((start, end)) = self.preedit_range() else {
            return Vec::new();
        };
        self.range_rects(engine, layout, start, end)
    }

    fn range_rects(
        &mut self,
        engine: &mut TextEngine,
        layout: &RichDocumentLayout,
        start: RichDocumentPos,
        end: RichDocumentPos,
    ) -> Vec<Rect> {
        let mut rects = Vec::new();
        for leaf_index in start.leaf..=end.leaf {
            let Some(leaf) = layout.leaves.get(leaf_index) else {
                break;
            };
            let length = leaf.text.len();
            let range_start = if leaf_index == start.leaf {
                clamp_byte(&leaf.text, start.byte)
            } else {
                0
            };
            let range_end = if leaf_index == end.leaf {
                clamp_byte(&leaf.text, end.byte)
            } else {
                length
            };
            if range_start >= range_end {
                continue;
            }
            let range_start = leaf_display_byte(leaf, range_start);
            let range_end = leaf_display_byte(leaf, range_end);
            let parley_layout = build_leaf_parley(engine, leaf);
            let selection = Selection::new(
                Cursor::from_byte_index(&parley_layout, range_start, Affinity::Downstream),
                Cursor::from_byte_index(&parley_layout, range_end, Affinity::Downstream),
            );
            selection.geometry_with(&parley_layout, |bbox, _| {
                let rect = rect_from_bbox(bbox);
                rects.push(Rect::new(
                    leaf.origin.x + rect.origin.x,
                    leaf.origin.y + rect.origin.y,
                    rect.size.width,
                    rect.size.height,
                ));
            });
        }
        rects
    }

    pub fn apply_style(&mut self, properties: &RichStyle) -> bool {
        if !self.has_selection() || properties.is_empty() {
            return false;
        }
        self.leave_preedit();
        let snapshot = self.snapshot();
        let leaves = self.leaves();
        let Some((start, end)) = self.selection_range() else {
            return false;
        };
        let last = end.leaf.min(leaves.len().saturating_sub(1));
        for (leaf_index, address) in leaves.iter().enumerate().take(last + 1).skip(start.leaf) {
            if !paragraph_like(address) {
                continue;
            }
            let length = leaf_text_len(&self.document, address);
            let range_start = if leaf_index == start.leaf {
                start.byte
            } else {
                0
            };
            let range_end = if leaf_index == end.leaf {
                end.byte
            } else {
                length
            };
            if range_start >= range_end {
                continue;
            }
            if let RichBlock::Paragraph(paragraph) | RichBlock::Heading { paragraph, .. } =
                block_mut(&mut self.document, &address.block)
            {
                paragraph.apply_style(range_start..range_end, properties);
            }
        }
        self.commit_change(snapshot)
    }

    pub fn remove_style_key(&mut self, key: &str) -> bool {
        if !self.has_selection() {
            return false;
        }
        self.leave_preedit();
        let snapshot = self.snapshot();
        let leaves = self.leaves();
        let Some((start, end)) = self.selection_range() else {
            return false;
        };
        let last = end.leaf.min(leaves.len().saturating_sub(1));
        for (leaf_index, address) in leaves.iter().enumerate().take(last + 1).skip(start.leaf) {
            if !paragraph_like(address) {
                continue;
            }
            let length = leaf_text_len(&self.document, address);
            let range_start = if leaf_index == start.leaf {
                start.byte
            } else {
                0
            };
            let range_end = if leaf_index == end.leaf {
                end.byte
            } else {
                length
            };
            if range_start >= range_end {
                continue;
            }
            if let RichBlock::Paragraph(paragraph) | RichBlock::Heading { paragraph, .. } =
                block_mut(&mut self.document, &address.block)
            {
                paragraph.remove_style_key(range_start..range_end, key);
            }
        }
        self.commit_change(snapshot)
    }

    pub fn inline_style_at_cursor(&self) -> Option<RichStyle> {
        let leaves = self.leaves();
        let focus = clamp_position(&self.document, &leaves, self.focus);
        let address = leaves.get(focus.leaf)?;
        match block_ref(&self.document, &address.block) {
            RichBlock::Paragraph(paragraph) | RichBlock::Heading { paragraph, .. } => {
                let length = paragraph.text_len();
                let byte = if focus.byte >= length && length > 0 {
                    length - 1
                } else {
                    focus.byte
                };
                Some(paragraph.style_at(byte))
            }
            _ => None,
        }
    }

    pub fn set_link(&mut self, link: Option<&str>) -> bool {
        match link {
            Some(link) => {
                let mut style = RichStyle::new();
                style.insert("link".to_string(), Value::Text(link.to_string()));
                self.apply_style(&style)
            }
            None => self.remove_style_key("link"),
        }
    }

    pub fn set_alignment(&mut self, align: Option<RichAlign>) -> bool {
        self.leave_preedit();
        let snapshot = self.snapshot();
        let leaves = self.leaves();
        if leaves.is_empty() {
            return false;
        }
        let (start, end) = self.selection_range().unwrap_or((self.focus, self.focus));
        let start = clamp_position(&self.document, &leaves, start);
        let end = clamp_position(&self.document, &leaves, end);
        let last = end.leaf.min(leaves.len() - 1);
        for address in leaves.iter().take(last + 1).skip(start.leaf) {
            if !paragraph_like(address) {
                continue;
            }
            if let RichBlock::Paragraph(paragraph) | RichBlock::Heading { paragraph, .. } =
                block_mut(&mut self.document, &address.block)
            {
                paragraph.align = align;
            }
        }
        self.commit_change(snapshot)
    }

    pub fn set_block_kind(&mut self, kind: RichBlockKind) -> bool {
        self.leave_preedit();
        let snapshot = self.snapshot();
        let leaves = snapshot_document(&mut self.document);
        let (start, end) = self.selection_range().unwrap_or((self.focus, self.focus));
        let start = clamp_position(&self.document, &leaves, start);
        let end = clamp_position(&self.document, &leaves, end);
        let mut changed = false;
        let mut counter = 0usize;
        match kind {
            RichBlockKind::Paragraph | RichBlockKind::Heading(_) | RichBlockKind::Code => {
                convert_leaf_kinds(
                    &mut self.document.blocks,
                    &mut counter,
                    start.leaf,
                    end.leaf,
                    kind,
                    &mut changed,
                );
            }
            RichBlockKind::List { ordered } => {
                let blocks = std::mem::take(&mut self.document.blocks);
                self.document.blocks = apply_list_kind_to_blocks(
                    blocks,
                    &mut counter,
                    start.leaf,
                    end.leaf,
                    ordered,
                    &mut changed,
                );
            }
            RichBlockKind::Quote => {
                let blocks = std::mem::take(&mut self.document.blocks);
                self.document.blocks = apply_quote_kind_to_blocks(
                    blocks,
                    &mut counter,
                    start.leaf,
                    end.leaf,
                    &mut changed,
                );
            }
        }
        if !changed {
            return self.commit_change(snapshot);
        }
        let after = self.leaves();
        assert_eq!(
            after.len(),
            leaves.len(),
            "block kind conversion preserves leaf count"
        );
        self.commit_change(snapshot)
    }

    pub fn indent_list_item(&mut self) -> bool {
        self.leave_preedit();
        let snapshot = self.snapshot();
        let leaves = snapshot_document(&mut self.document);
        if leaves.is_empty() {
            return false;
        }
        let focus = clamp_position(&self.document, &leaves, self.focus);
        let Some((list_path, item)) = find_list_item(&leaves[focus.leaf]) else {
            return false;
        };
        if item == 0 {
            return false;
        }
        let ordered = match block_ref(&self.document, &list_path) {
            RichBlock::List(list) => list.ordered,
            _ => panic!("a list item ancestor is a list"),
        };
        match block_mut(&mut self.document, &list_path) {
            RichBlock::List(list) => {
                let moved = list.items.remove(item);
                let previous = &mut list.items[item - 1];
                let extend = matches!(
                    previous.last(),
                    Some(RichBlock::List(nested)) if nested.ordered == ordered
                );
                if extend {
                    let Some(RichBlock::List(nested)) = previous.last_mut() else {
                        panic!("the previous item ends with a nested list");
                    };
                    nested.items.push(moved);
                } else {
                    previous.push(RichBlock::List(RichList {
                        ordered,
                        start: 1,
                        items: vec![moved],
                    }));
                }
            }
            _ => panic!("a list item ancestor is a list"),
        }
        self.commit_change(snapshot)
    }

    pub fn outdent_list_item(&mut self) -> bool {
        self.leave_preedit();
        let snapshot = self.snapshot();
        let leaves = snapshot_document(&mut self.document);
        if leaves.is_empty() {
            return false;
        }
        let focus = clamp_position(&self.document, &leaves, self.focus);
        let address = leaves[focus.leaf].clone();
        let Some((list_path, item)) = find_list_item(&address) else {
            return false;
        };
        let item_range = list_item_leaf_range(&leaves, &list_path, item);
        let focus_local = focus
            .leaf
            .checked_sub(item_range.start)
            .filter(|offset| *offset < item_range.len())
            .expect("the focused leaf belongs to its list item");
        let focus_byte = self.focus.byte;
        let anchor = self.anchor;
        let anchor_local = anchor
            .leaf
            .checked_sub(item_range.start)
            .filter(|offset| *offset < item_range.len())
            .map(|offset| (offset, anchor.byte));
        let nested_parent = match &list_path.container {
            ContainerPath::ListItem {
                list: parent_list_path,
                item,
            } => Some((parent_list_path.clone(), *item)),
            _ => None,
        };
        if let Some((parent_list_path, parent_item)) = nested_parent {
            let (moved, inner_empty) = match block_mut(&mut self.document, &list_path) {
                RichBlock::List(list) => {
                    let moved = list.items.remove(item);
                    (moved, list.items.is_empty())
                }
                _ => panic!("a list item ancestor is a list"),
            };
            match block_mut(&mut self.document, &parent_list_path) {
                RichBlock::List(parent) => {
                    if inner_empty {
                        parent.items[parent_item].remove(list_path.index);
                    }
                    parent.items.insert(parent_item + 1, moved);
                }
                _ => panic!("the parent list item belongs to a list"),
            }
            let updated = self.leaves();
            let updated_range = list_item_leaf_range(&updated, &parent_list_path, parent_item + 1);
            let new_focus_leaf = updated_range.start + focus_local;
            let (anchor_leaf, anchor_byte) = anchor_local
                .map_or((new_focus_leaf, focus_byte), |(offset, byte)| {
                    (updated_range.start + offset, byte)
                });
            self.anchor = RichDocumentPos {
                leaf: anchor_leaf,
                byte: anchor_byte,
            };
            self.focus = RichDocumentPos {
                leaf: new_focus_leaf,
                byte: focus_byte,
            };
        } else {
            let container = list_path.container.clone();
            let blocks = container_blocks_mut(&mut self.document, &container);
            let block = blocks.remove(list_path.index);
            let RichBlock::List(mut list) = block else {
                panic!("a list item ancestor is a list");
            };
            let ordered = list.ordered;
            let start = list.start;
            let moved = list.items.remove(item);
            let mut remaining = std::mem::take(&mut list.items);
            let after = remaining.split_off(item);
            let mut replacement = Vec::new();
            if !remaining.is_empty() {
                replacement.push(RichBlock::List(RichList {
                    ordered,
                    start,
                    items: remaining,
                }));
            }
            replacement.extend(moved);
            if !after.is_empty() {
                replacement.push(RichBlock::List(RichList {
                    ordered,
                    start: start + item as u64 + 1,
                    items: after,
                }));
            }
            blocks.splice(list_path.index..list_path.index, replacement);
        }
        self.commit_change(snapshot)
    }

    pub fn in_list(&self) -> bool {
        let leaves = self.leaves();
        if leaves.is_empty() {
            return false;
        }
        let focus = clamp_position(&self.document, &leaves, self.focus);
        find_list_item(&leaves[focus.leaf]).is_some()
    }

    pub fn insert_table(&mut self, rows: usize, columns: usize) -> bool {
        self.leave_preedit();
        assert!(
            rows > 0 && columns > 0,
            "a table has at least one row and column"
        );
        let snapshot = self.snapshot();
        let leaves = snapshot_document(&mut self.document);
        let focus = clamp_position(&self.document, &leaves, self.focus);
        self.collapse(focus);
        let table = RichBlock::Table(table_with_cells(rows, columns));
        if self.document.blocks.len() == 1
            && matches!(&self.document.blocks[0], RichBlock::Paragraph(paragraph) if paragraph.is_empty())
        {
            self.document.blocks[0] = table;
            let leaves = self.leaves();
            self.collapse(clamp_position(
                &self.document,
                &leaves,
                RichDocumentPos { leaf: 0, byte: 0 },
            ));
            return self.commit_change(snapshot);
        }
        let root = find_root_block(&leaves[focus.leaf]);
        let leaf_before = blocks_leaf_count(&self.document.blocks[..=root.index]);
        self.document.blocks.insert(root.index + 1, table);
        let leaves = self.leaves();
        let position = clamp_position(
            &self.document,
            &leaves,
            RichDocumentPos {
                leaf: leaf_before,
                byte: 0,
            },
        );
        self.collapse(position);
        self.commit_change(snapshot)
    }

    pub fn insert_table_row_above(&mut self) -> bool {
        self.insert_table_row_at(false)
    }

    pub fn insert_table_row_below(&mut self) -> bool {
        self.insert_table_row_at(true)
    }

    fn insert_table_row_at(&mut self, below: bool) -> bool {
        self.leave_preedit();
        let snapshot = self.snapshot();
        let leaves = self.leaves();
        if leaves.is_empty() {
            return false;
        }
        let focus = clamp_position(&self.document, &leaves, self.focus);
        let Some((table_path, row, _col)) = find_table_ancestor(&leaves[focus.leaf]) else {
            return false;
        };
        let insert_at = match block_mut(&mut self.document, &table_path) {
            RichBlock::Table(table) => {
                normalize_table(table);
                let (_, columns) = table_dimensions(table);
                if columns == 0 {
                    return false;
                }
                let insert_at = if below {
                    (row + 1).min(table.rows.len())
                } else {
                    row.min(table.rows.len())
                };
                let cells = (0..columns).map(|_| empty_table_cell()).collect();
                table.rows.insert(insert_at, RichRow { cells });
                insert_at
            }
            _ => panic!("a table ancestor is a table"),
        };
        if let Some(leaf) = cell_first_leaf(&self.document, &table_path, insert_at, 0) {
            self.collapse(RichDocumentPos { leaf, byte: 0 });
        }
        let leaves = self.leaves();
        self.anchor = clamp_position(&self.document, &leaves, self.anchor);
        self.focus = clamp_position(&self.document, &leaves, self.focus);
        self.commit_change(snapshot)
    }

    pub fn remove_table_row(&mut self) -> bool {
        self.leave_preedit();
        let snapshot = self.snapshot();
        let leaves = self.leaves();
        if leaves.is_empty() {
            return false;
        }
        let focus = clamp_position(&self.document, &leaves, self.focus);
        let Some((table_path, row, col)) = find_table_ancestor(&leaves[focus.leaf]) else {
            return false;
        };
        let target = match block_mut(&mut self.document, &table_path) {
            RichBlock::Table(table) => {
                if table.rows.len() <= 1 {
                    return false;
                }
                normalize_table(table);
                table.rows.remove(row);
                let target_row = row.min(table.rows.len() - 1);
                let target_col = col.min(table.rows[target_row].cells.len().saturating_sub(1));
                Some((target_row, target_col))
            }
            _ => None,
        };
        let (target_row, target_col) = target.expect("a table ancestor is a table");
        if let Some(leaf) = cell_first_leaf(&self.document, &table_path, target_row, target_col) {
            self.collapse(RichDocumentPos { leaf, byte: 0 });
        }
        let leaves = self.leaves();
        self.anchor = clamp_position(&self.document, &leaves, self.anchor);
        self.focus = clamp_position(&self.document, &leaves, self.focus);
        self.commit_change(snapshot)
    }

    pub fn insert_table_column_before(&mut self) -> bool {
        self.insert_table_column_at(false)
    }

    pub fn insert_table_column_after(&mut self) -> bool {
        self.insert_table_column_at(true)
    }

    fn insert_table_column_at(&mut self, after: bool) -> bool {
        self.leave_preedit();
        let snapshot = self.snapshot();
        let leaves = self.leaves();
        if leaves.is_empty() {
            return false;
        }
        let focus = clamp_position(&self.document, &leaves, self.focus);
        let Some((table_path, row, col)) = find_table_ancestor(&leaves[focus.leaf]) else {
            return false;
        };
        let insert_col = match block_mut(&mut self.document, &table_path) {
            RichBlock::Table(table) => {
                normalize_table(table);
                let (_, columns) = table_dimensions(table);
                if columns == 0 {
                    return false;
                }
                let insert_col = if after { (col + 1).min(columns) } else { col };
                for row in &mut table.rows {
                    row.cells.insert(insert_col, empty_table_cell());
                }
                table.alignments.insert(insert_col, None);
                insert_col
            }
            _ => panic!("a table ancestor is a table"),
        };
        if let Some(leaf) = cell_first_leaf(&self.document, &table_path, row, insert_col) {
            self.collapse(RichDocumentPos { leaf, byte: 0 });
        }
        let leaves = self.leaves();
        self.anchor = clamp_position(&self.document, &leaves, self.anchor);
        self.focus = clamp_position(&self.document, &leaves, self.focus);
        self.commit_change(snapshot)
    }

    pub fn remove_table_column(&mut self) -> bool {
        self.leave_preedit();
        let snapshot = self.snapshot();
        let leaves = self.leaves();
        if leaves.is_empty() {
            return false;
        }
        let focus = clamp_position(&self.document, &leaves, self.focus);
        let Some((table_path, row, col)) = find_table_ancestor(&leaves[focus.leaf]) else {
            return false;
        };
        let (target_row, target_col) = match block_mut(&mut self.document, &table_path) {
            RichBlock::Table(table) => {
                let (rows, columns) = table_dimensions(table);
                if columns <= 1 {
                    return false;
                }
                normalize_table(table);
                for row in &mut table.rows {
                    row.cells.remove(col);
                }
                table.alignments.remove(col);
                let target_row = row.min(rows - 1);
                let target_col = col.min(columns - 2);
                (target_row, target_col)
            }
            _ => panic!("a table ancestor is a table"),
        };
        if let Some(leaf) = cell_first_leaf(&self.document, &table_path, target_row, target_col) {
            self.collapse(RichDocumentPos { leaf, byte: 0 });
        }
        let leaves = self.leaves();
        self.anchor = clamp_position(&self.document, &leaves, self.anchor);
        self.focus = clamp_position(&self.document, &leaves, self.focus);
        self.commit_change(snapshot)
    }

    pub fn toggle_table_header_row(&mut self) -> bool {
        self.leave_preedit();
        let snapshot = self.snapshot();
        let leaves = self.leaves();
        if leaves.is_empty() {
            return false;
        }
        let focus = clamp_position(&self.document, &leaves, self.focus);
        let Some((table_path, _, _)) = find_table_ancestor(&leaves[focus.leaf]) else {
            return false;
        };
        match block_mut(&mut self.document, &table_path) {
            RichBlock::Table(table) => {
                if table.rows.is_empty() || table_dimensions(table).1 == 0 {
                    return false;
                }
                normalize_table(table);
                let header = !table_header_row(table);
                for cell in &mut table.rows[0].cells {
                    cell.header = header;
                }
            }
            _ => panic!("a table ancestor is a table"),
        }
        self.commit_change(snapshot)
    }

    pub fn set_table_column_alignment(&mut self, align: Option<RichAlign>) -> bool {
        self.leave_preedit();
        let snapshot = self.snapshot();
        let leaves = self.leaves();
        if leaves.is_empty() {
            return false;
        }
        let focus = clamp_position(&self.document, &leaves, self.focus);
        let Some((table_path, _, col)) = find_table_ancestor(&leaves[focus.leaf]) else {
            return false;
        };
        match block_mut(&mut self.document, &table_path) {
            RichBlock::Table(table) => {
                if table_dimensions(table).1 == 0 {
                    return false;
                }
                normalize_table(table);
                let col = col.min(table.alignments.len() - 1);
                table.alignments[col] = align;
            }
            _ => panic!("a table ancestor is a table"),
        }
        self.commit_change(snapshot)
    }

    pub fn table_context(&self) -> Option<RichTableContext> {
        let leaves = self.leaves();
        if leaves.is_empty() {
            return None;
        }
        let focus = clamp_position(&self.document, &leaves, self.focus);
        let (table_path, row, column) = find_table_ancestor(&leaves[focus.leaf])?;
        let RichBlock::Table(table) = block_ref(&self.document, &table_path) else {
            panic!("a table ancestor is a table");
        };
        let (rows, columns) = table_dimensions(table);
        let mut alignments = table.alignments.clone();
        alignments.resize(columns, None);
        Some(RichTableContext {
            rows,
            columns,
            row,
            column,
            header_row: table_header_row(table),
            alignments,
        })
    }

    pub fn in_table(&self) -> bool {
        self.table_context().is_some()
    }

    pub fn move_table_cell(&mut self, forward: bool) -> bool {
        self.leave_preedit();
        let snapshot = self.snapshot();
        let leaves = self.leaves();
        if leaves.is_empty() {
            return false;
        }
        let focus = clamp_position(&self.document, &leaves, self.focus);
        let Some((table_path, row, col)) = find_table_ancestor(&leaves[focus.leaf]) else {
            return false;
        };
        let (rows, columns) = match block_ref(&self.document, &table_path) {
            RichBlock::Table(table) => table_dimensions(table),
            _ => panic!("a table ancestor is a table"),
        };
        if rows == 0 || columns == 0 || row >= rows || col >= columns {
            return false;
        }
        let current = row * columns + col;
        if forward {
            for index in current + 1..rows * columns {
                let target_row = index / columns;
                let target_col = index % columns;
                if let Some(leaf) =
                    cell_first_leaf(&self.document, &table_path, target_row, target_col)
                {
                    self.collapse(RichDocumentPos { leaf, byte: 0 });
                    self.commit_change(snapshot);
                    return true;
                }
            }
            let new_row = match block_mut(&mut self.document, &table_path) {
                RichBlock::Table(table) => {
                    normalize_table(table);
                    let (_, columns) = table_dimensions(table);
                    if columns == 0 {
                        return false;
                    }
                    let cells = (0..columns).map(|_| empty_table_cell()).collect();
                    let new_row = table.rows.len();
                    table.rows.push(RichRow { cells });
                    new_row
                }
                _ => panic!("a table ancestor is a table"),
            };
            if let Some(leaf) = cell_first_leaf(&self.document, &table_path, new_row, 0) {
                self.collapse(RichDocumentPos { leaf, byte: 0 });
            }
            let leaves = self.leaves();
            self.anchor = clamp_position(&self.document, &leaves, self.anchor);
            self.focus = clamp_position(&self.document, &leaves, self.focus);
            return self.commit_change(snapshot);
        }
        for index in (0..current).rev() {
            let target_row = index / columns;
            let target_col = index % columns;
            if let Some(leaf) = cell_first_leaf(&self.document, &table_path, target_row, target_col)
            {
                self.collapse(RichDocumentPos { leaf, byte: 0 });
                return self.commit_change(snapshot);
            }
        }
        false
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use spes_data::{RichCell, RichRow};

    fn base_format() -> TextFormat {
        TextFormat {
            size: 16.0,
            color: Some(Color::WHITE),
            ..TextFormat::default()
        }
    }

    fn sample_document() -> RichDocument {
        RichDocument::new(vec![
            RichBlock::heading(1, "Title"),
            RichBlock::Paragraph(RichParagraph {
                align: Some(RichAlign::Center),
                runs: vec![
                    RichRun::new(
                        "Hello ",
                        RichStyle::from([(
                            "color".to_string(),
                            Value::Text("#ff0000".to_string()),
                        )]),
                    ),
                    RichRun::new(
                        "world",
                        RichStyle::from([("font_weight".to_string(), Value::Int(700))]),
                    ),
                ],
            }),
            RichBlock::List(RichList {
                ordered: true,
                start: 1,
                items: vec![
                    vec![RichBlock::paragraph("one")],
                    vec![RichBlock::paragraph("two")],
                ],
            }),
            RichBlock::Table(RichTable {
                alignments: vec![Some(RichAlign::Left), Some(RichAlign::Right)],
                rows: vec![
                    RichRow {
                        cells: vec![
                            RichCell {
                                blocks: vec![RichBlock::paragraph("Name")],
                                align: None,
                                header: true,
                            },
                            RichCell {
                                blocks: vec![RichBlock::paragraph("Score")],
                                align: None,
                                header: true,
                            },
                        ],
                    },
                    RichRow {
                        cells: vec![
                            RichCell {
                                blocks: vec![RichBlock::paragraph("Ada")],
                                align: None,
                                header: false,
                            },
                            RichCell {
                                blocks: vec![RichBlock::paragraph("10")],
                                align: None,
                                header: false,
                            },
                        ],
                    },
                ],
            }),
            RichBlock::CodeBlock {
                language: Some("rust".to_string()),
                text: "let x = 1;".to_string(),
            },
            RichBlock::BlockQuote(vec![RichBlock::paragraph("quoted")]),
        ])
    }

    fn editor(document: RichDocument) -> RichTextEditor {
        RichTextEditor::new(document)
    }

    fn style(pairs: &[(&str, Value)]) -> RichStyle {
        pairs
            .iter()
            .map(|(key, value)| ((*key).to_string(), value.clone()))
            .collect()
    }

    #[test]
    fn layout_positions_headings_paragraphs_lists_tables_code_and_quotes() {
        let document = sample_document();
        let mut engine = TextEngine::new();
        let base = base_format();
        let layout = layout_rich_document(&mut engine, &document, &base, 320.0);
        assert!(layout.size.height > 100.0, "height {}", layout.size.height);
        assert_eq!(layout.size.width, 320.0);
        assert_eq!(layout.leaves.len(), 10);
        assert_eq!(layout.static_texts.len(), 2);
        assert!(layout.leaves[0].format.size > base.size);
        assert_eq!(layout.leaves[0].format.weight, 700);
        assert_eq!(layout.leaves[0].text, "Title");
        let paragraph = &layout.leaves[1];
        assert_eq!(paragraph.text, "Hello world");
        assert_eq!(paragraph.format.align, TextAlign::Center);
        assert!(paragraph.spans.len() == 2);
        assert_eq!(
            paragraph.spans[0].format.color,
            Some(Color::from_rgba8(255, 0, 0, 255))
        );
        assert_eq!(paragraph.spans[1].format.weight, 700);
        let code = &layout.leaves[8];
        assert_eq!(code.text, "let x = 1;");
        assert_eq!(code.format.family.as_deref(), Some("monospace"));
        let quote = &layout.leaves[9];
        assert_eq!(quote.text, "quoted");
        for pair in layout.leaves.windows(2) {
            assert!(pair[1].origin.y >= pair[0].origin.y, "leaves flow downward");
        }
        assert!(layout.leaves.last().unwrap().origin.y > layout.leaves[0].origin.y);
        assert!(
            layout
                .rects
                .iter()
                .any(|rect| rect.color == Color::from_rgba8(255, 255, 255, 255).with_alpha(0.10)),
            "table header background emits a rect"
        );
        assert!(layout.rects.len() > 10);
    }

    #[test]
    fn editor_splits_merges_and_edits_across_paragraphs() {
        let document = RichDocument::new(vec![
            RichBlock::paragraph("Hello"),
            RichBlock::paragraph("World"),
        ]);
        let mut editor = editor(document);
        editor.set_selection(
            RichDocumentPos { leaf: 0, byte: 5 },
            RichDocumentPos { leaf: 0, byte: 5 },
        );
        assert!(editor.insert_text(" there"));
        assert_eq!(editor.document().plain_text(), "Hello there\nWorld");
        assert!(editor.enter());
        assert_eq!(editor.document().blocks.len(), 3);
        assert_eq!(editor.document().plain_text(), "Hello there\nWorld");
        assert!(editor.insert_text("Page"));
        assert_eq!(editor.document().plain_text(), "Hello there\nPage\nWorld");
        let focus = editor.focus();
        assert_eq!(focus, RichDocumentPos { leaf: 1, byte: 4 });
        assert!(editor.backspace());
        assert!(editor.backspace());
        assert_eq!(editor.document().plain_text(), "Hello there\nPa\nWorld");
        assert!(editor.backspace());
        assert!(editor.backspace());
        assert_eq!(editor.document().plain_text(), "Hello there\nWorld");
        assert_eq!(editor.document().blocks.len(), 3);
        assert!(editor.backspace());
        assert_eq!(editor.document().blocks.len(), 2);
        assert_eq!(editor.document().plain_text(), "Hello there\nWorld");
        assert!(editor.delete());
        assert_eq!(editor.document().blocks.len(), 1);
        assert_eq!(editor.document().plain_text(), "Hello thereWorld");
        assert_eq!(editor.focus(), RichDocumentPos { leaf: 0, byte: 11 });
        assert!(editor.select_all());
        assert_eq!(editor.selected_text().as_deref(), Some("Hello thereWorld"));
        assert!(editor.insert_text("All"));
        assert_eq!(editor.document().plain_text(), "All");
        assert_eq!(editor.document().blocks.len(), 1);
        assert!(editor.undo());
        assert_eq!(editor.document().plain_text(), "Hello thereWorld");
        assert!(editor.redo());
        assert_eq!(editor.document().plain_text(), "All");
    }

    #[test]
    fn editor_applies_inline_styles_links_and_clipboard_documents() {
        let document = RichDocument::new(vec![
            RichBlock::heading(2, "Hello brave world"),
            RichBlock::paragraph("Second line"),
            RichBlock::List(RichList {
                ordered: false,
                start: 1,
                items: vec![vec![RichBlock::paragraph("item")]],
            }),
        ]);
        let mut editor = editor(document);
        editor.set_selection(
            RichDocumentPos { leaf: 0, byte: 0 },
            RichDocumentPos { leaf: 0, byte: 5 },
        );
        assert!(editor.apply_style(&style(&[
            ("font_weight", Value::Int(700)),
            ("color", Value::Text("#112233".to_string())),
        ])));
        assert!(editor.set_link(Some("https://example.com")));
        let blocks = &editor.document().blocks;
        let RichBlock::Heading { paragraph, .. } = &blocks[0] else {
            panic!("heading remains");
        };
        assert_eq!(paragraph.runs[0].text, "Hello");
        assert_eq!(
            paragraph.runs[0].style.get("font_weight"),
            Some(&Value::Int(700))
        );
        assert_eq!(
            paragraph.runs[0].style.get("link"),
            Some(&Value::Text("https://example.com".to_string()))
        );
        assert!(editor.set_link(None));
        assert!(editor.select_all());
        let selected = editor.selected_document().expect("selection document");
        assert_eq!(selected.blocks.len(), 3);
        assert!(matches!(
            selected.blocks[0],
            RichBlock::Heading { level: 2, .. }
        ));
        assert!(matches!(selected.blocks[2], RichBlock::List(_)));
        let plain = editor.selected_text().unwrap();
        assert_eq!(plain, "Hello brave world\nSecond line\nitem");
        assert!(editor.insert_text("Replaced"));
        assert_eq!(editor.document().plain_text(), "Replaced");
        assert_eq!(editor.document().blocks.len(), 1);
        assert!(editor.paste_document(&selected));
        assert_eq!(editor.document().blocks.len(), 4);
        assert!(editor.document().plain_text().contains("Second line"));
        assert!(editor.document().plain_text().ends_with("item"));
        let (start, _) = (editor.anchor(), editor.focus());
        assert!(start.leaf >= 1);
    }

    #[test]
    fn editor_converts_blocks_and_edits_tables() {
        let document = RichDocument::new(vec![
            RichBlock::paragraph("Heading text"),
            RichBlock::paragraph("List item"),
            RichBlock::paragraph("Quoted"),
            RichBlock::paragraph("Code"),
            RichBlock::paragraph("Table here"),
        ]);
        let mut editor = editor(document);
        editor.set_selection(
            RichDocumentPos { leaf: 0, byte: 3 },
            RichDocumentPos { leaf: 0, byte: 3 },
        );
        assert!(editor.set_block_kind(RichBlockKind::Heading(1)));
        assert!(matches!(
            editor.document().blocks[0],
            RichBlock::Heading { level: 1, .. }
        ));
        assert!(editor.set_alignment(Some(RichAlign::Center)));
        assert!(matches!(
            &editor.document().blocks[0],
            RichBlock::Heading { paragraph, .. } if paragraph.align == Some(RichAlign::Center)
        ));
        editor.set_selection(
            RichDocumentPos { leaf: 1, byte: 0 },
            RichDocumentPos { leaf: 1, byte: 0 },
        );
        assert!(editor.set_block_kind(RichBlockKind::List { ordered: true }));
        assert!(matches!(&editor.document().blocks[1], RichBlock::List(list) if list.ordered));
        assert!(editor.set_block_kind(RichBlockKind::List { ordered: true }));
        assert!(matches!(
            editor.document().blocks[1],
            RichBlock::Paragraph(_)
        ));
        assert!(editor.set_block_kind(RichBlockKind::List { ordered: false }));
        editor.set_selection(
            RichDocumentPos { leaf: 2, byte: 0 },
            RichDocumentPos { leaf: 2, byte: 0 },
        );
        assert!(editor.set_block_kind(RichBlockKind::Quote));
        assert!(matches!(
            editor.document().blocks[2],
            RichBlock::BlockQuote(_)
        ));
        assert!(editor.set_block_kind(RichBlockKind::Quote));
        assert!(matches!(
            editor.document().blocks[2],
            RichBlock::Paragraph(_)
        ));
        editor.set_selection(
            RichDocumentPos { leaf: 3, byte: 4 },
            RichDocumentPos { leaf: 3, byte: 4 },
        );
        assert!(editor.set_block_kind(RichBlockKind::Code));
        assert!(matches!(
            editor.document().blocks[3],
            RichBlock::CodeBlock { .. }
        ));
        assert!(editor.insert_text("\nlet y = 2;"));
        assert!(matches!(
            &editor.document().blocks[3],
            RichBlock::CodeBlock { text, .. } if text == "Code\nlet y = 2;"
        ));
        assert!(editor.set_block_kind(RichBlockKind::Paragraph));
        assert!(matches!(
            editor.document().blocks[3],
            RichBlock::Paragraph(_)
        ));
        let leaf = editor.leaves().len() - 1;
        editor.set_selection(
            RichDocumentPos { leaf, byte: 0 },
            RichDocumentPos { leaf, byte: 0 },
        );
        assert!(editor.insert_table(2, 2));
        let table_index = editor
            .document()
            .blocks
            .iter()
            .position(|block| matches!(block, RichBlock::Table(_)))
            .expect("table inserted");
        assert!(matches!(
            editor.document().blocks[table_index],
            RichBlock::Table(_)
        ));
        assert!(editor.insert_text("Cell"));
        assert!(editor.insert_table_row_below());
        assert!(editor.insert_table_column_after());
        assert!(editor.remove_table_row());
        assert!(editor.remove_table_column());
        assert!(matches!(
            &editor.document().blocks[table_index],
            RichBlock::Table(table) if table.rows.len() == 2 && table.rows[0].cells.len() == 2
        ));
        assert!(editor.document().plain_text().contains("Cell"));
    }

    #[test]
    fn editor_clips_partial_selections_and_preserves_table_structure() {
        let document = RichDocument::new(vec![RichBlock::Table(RichTable {
            alignments: vec![Some(RichAlign::Left), Some(RichAlign::Right)],
            rows: vec![
                RichRow {
                    cells: vec![
                        RichCell {
                            blocks: vec![RichBlock::paragraph("Alpha")],
                            align: None,
                            header: true,
                        },
                        RichCell {
                            blocks: vec![RichBlock::paragraph("Beta")],
                            align: None,
                            header: true,
                        },
                    ],
                },
                RichRow {
                    cells: vec![
                        RichCell {
                            blocks: vec![RichBlock::paragraph("Gamma")],
                            align: None,
                            header: false,
                        },
                        RichCell {
                            blocks: vec![RichBlock::paragraph("Delta")],
                            align: None,
                            header: false,
                        },
                    ],
                },
            ],
        })]);
        let mut editor = editor(document);
        editor.set_selection(
            RichDocumentPos { leaf: 0, byte: 1 },
            RichDocumentPos { leaf: 2, byte: 3 },
        );
        let selected = editor.selected_document().expect("selected table");
        assert_eq!(selected.blocks.len(), 1);
        let RichBlock::Table(table) = &selected.blocks[0] else {
            panic!("selected content stays a table");
        };
        assert_eq!(table.rows.len(), 2);
        assert_eq!(table.rows[0].cells.len(), 2);
        assert_eq!(
            table.rows[0].cells[0].blocks,
            vec![RichBlock::paragraph("lpha")]
        );
        assert_eq!(
            table.rows[0].cells[1].blocks,
            vec![RichBlock::paragraph("Beta")]
        );
        assert_eq!(table.rows[1].cells.len(), 2);
        assert_eq!(
            table.rows[1].cells[0].blocks,
            vec![RichBlock::paragraph("Gam")]
        );
        assert_eq!(
            table.rows[1].cells[1].blocks,
            vec![RichBlock::Paragraph(RichParagraph::default())]
        );
    }

    #[test]
    fn layout_and_editor_cursor_geometry_interact() {
        let document = RichDocument::new(vec![
            RichBlock::heading(1, "Title"),
            RichBlock::paragraph("Body text"),
        ]);
        let mut engine = TextEngine::new();
        let base = base_format();
        let layout = layout_rich_document(&mut engine, &document, &base, 240.0);
        let mut editor = editor(document);
        let target = &layout.leaves[1];
        editor.click(
            &mut engine,
            &layout,
            target.origin.x + 10.0,
            target.origin.y + target.size.height * 0.5,
        );
        assert_eq!(editor.focus().leaf, 1);
        assert!(editor.caret_rect(&mut engine, &layout).is_some());
        editor.set_selection(
            RichDocumentPos { leaf: 0, byte: 0 },
            RichDocumentPos { leaf: 1, byte: 4 },
        );
        assert!(!editor.selection_rects(&mut engine, &layout).is_empty());
        assert!(editor.move_cursor(&mut engine, &layout, EditorMotion::BufferStart, false));
        assert_eq!(editor.focus(), RichDocumentPos { leaf: 0, byte: 0 });
        assert!(editor.move_cursor(&mut engine, &layout, EditorMotion::Down, false));
        assert_eq!(editor.focus().leaf, 1);
        assert!(editor.move_cursor(&mut engine, &layout, EditorMotion::BufferEnd, false));
        assert_eq!(editor.focus(), RichDocumentPos { leaf: 1, byte: 9 });
    }

    #[test]
    fn editor_formats_multi_block_selection_and_indents_lists() {
        let document = RichDocument::new(vec![
            RichBlock::paragraph("One"),
            RichBlock::paragraph("Two"),
            RichBlock::paragraph("Three"),
        ]);
        let mut editor = editor(document);
        editor.set_selection(
            RichDocumentPos { leaf: 0, byte: 0 },
            RichDocumentPos { leaf: 2, byte: 5 },
        );
        assert!(editor.set_block_kind(RichBlockKind::Heading(2)));
        assert!(
            editor
                .document()
                .blocks
                .iter()
                .all(|block| matches!(block, RichBlock::Heading { level: 2, .. }))
        );
        assert_eq!(
            editor.selection_range(),
            Some((
                RichDocumentPos { leaf: 0, byte: 0 },
                RichDocumentPos { leaf: 2, byte: 5 }
            ))
        );
        assert!(editor.set_block_kind(RichBlockKind::Paragraph));
        assert!(editor.set_block_kind(RichBlockKind::List { ordered: false }));
        let RichBlock::List(list) = &editor.document().blocks[0] else {
            panic!("selected paragraphs become a list");
        };
        assert_eq!(list.items.len(), 3);
        assert!(!list.ordered);
        assert_eq!(editor.document().plain_text(), "- One\n- Two\n- Three");
        editor.set_selection(
            RichDocumentPos { leaf: 1, byte: 0 },
            RichDocumentPos { leaf: 1, byte: 0 },
        );
        assert!(editor.indent_list_item());
        let RichBlock::List(outer) = &editor.document().blocks[0] else {
            panic!("outer list exists");
        };
        assert_eq!(outer.items.len(), 2);
        assert!(matches!(outer.items[0].last(), Some(RichBlock::List(_))));
        assert_eq!(editor.document().plain_text(), "- One\n- Two\n- Three");
        assert!(editor.outdent_list_item());
        let RichBlock::List(restored) = &editor.document().blocks[0] else {
            panic!("outer list exists");
        };
        assert_eq!(restored.items.len(), 3);
        assert_eq!(editor.document().plain_text(), "- One\n- Two\n- Three");
        assert_eq!(editor.focus().leaf, 1);
        editor.set_selection(
            RichDocumentPos { leaf: 1, byte: 0 },
            RichDocumentPos { leaf: 2, byte: 3 },
        );
        assert!(editor.set_block_kind(RichBlockKind::List { ordered: true }));
        let RichBlock::List(ordered) = &editor.document().blocks[0] else {
            panic!("list still exists");
        };
        assert!(ordered.ordered);
        assert_eq!(ordered.items.len(), 3);
        assert!(editor.set_block_kind(RichBlockKind::List { ordered: true }));
        assert!(matches!(
            &editor.document().blocks[0],
            RichBlock::List(list) if list.items.len() == 1
        ));
        assert!(matches!(
            editor.document().blocks[1],
            RichBlock::Paragraph(_)
        ));
        assert!(matches!(
            editor.document().blocks[2],
            RichBlock::Paragraph(_)
        ));
        assert!(editor.select_all());
        assert!(editor.set_block_kind(RichBlockKind::Quote));
        assert!(matches!(
            editor.document().blocks[1],
            RichBlock::BlockQuote(_)
        ));
        assert!(editor.set_block_kind(RichBlockKind::Quote));
        assert_eq!(editor.document().blocks.len(), 3);
        assert_eq!(editor.document().plain_text(), "1. One\nTwo\nThree");
    }

    #[test]
    fn editor_preserves_container_boundaries_on_delete_and_merge() {
        let document = RichDocument::new(vec![
            RichBlock::paragraph("head"),
            RichBlock::List(RichList {
                ordered: false,
                start: 1,
                items: vec![
                    vec![RichBlock::paragraph("one")],
                    vec![RichBlock::paragraph("two")],
                ],
            }),
            RichBlock::paragraph("tail"),
            RichBlock::BlockQuote(vec![RichBlock::paragraph("quoted")]),
            RichBlock::Table(RichTable {
                alignments: vec![None],
                rows: vec![RichRow {
                    cells: vec![RichCell {
                        blocks: vec![RichBlock::paragraph("cell")],
                        align: None,
                        header: false,
                    }],
                }],
            }),
        ]);
        let mut editor = editor(document);
        editor.set_selection(
            RichDocumentPos { leaf: 3, byte: 0 },
            RichDocumentPos { leaf: 3, byte: 0 },
        );
        assert!(editor.backspace());
        assert_eq!(
            editor.document().plain_text(),
            "head\n- one\n- twotail\nquoted\ncell"
        );
        assert!(matches!(editor.document().blocks[1], RichBlock::List(_)));
        editor.set_selection(
            RichDocumentPos { leaf: 0, byte: 4 },
            RichDocumentPos { leaf: 0, byte: 4 },
        );
        assert!(editor.delete());
        assert_eq!(
            editor.document().plain_text(),
            "headone\n- twotail\nquoted\ncell"
        );
        editor.set_selection(
            RichDocumentPos { leaf: 2, byte: 0 },
            RichDocumentPos { leaf: 2, byte: 0 },
        );
        assert!(editor.backspace());
        assert_eq!(
            editor.document().plain_text(),
            "headone\n- twotailquoted\ncell"
        );
        assert!(
            !editor
                .document()
                .blocks
                .iter()
                .any(|block| matches!(block, RichBlock::BlockQuote(_)))
        );
        let before = editor.document().clone();
        let leaves = editor.leaves();
        editor.set_selection(
            RichDocumentPos {
                leaf: leaves.len() - 1,
                byte: 0,
            },
            RichDocumentPos {
                leaf: leaves.len() - 1,
                byte: 0,
            },
        );
        assert!(!editor.backspace());
        assert_eq!(editor.document(), &before);
        editor.set_selection(
            RichDocumentPos {
                leaf: leaves.len() - 2,
                byte: 14,
            },
            RichDocumentPos {
                leaf: leaves.len() - 2,
                byte: 14,
            },
        );
        assert!(!editor.delete());
        assert_eq!(editor.document(), &before);
    }

    #[test]
    fn editor_keeps_table_shape_and_records_table_undo() {
        let document = RichDocument::new(vec![
            RichBlock::paragraph("before"),
            RichBlock::Table(RichTable {
                alignments: vec![None, None],
                rows: vec![
                    RichRow {
                        cells: vec![
                            RichCell {
                                blocks: vec![RichBlock::paragraph("Alpha")],
                                align: None,
                                header: false,
                            },
                            RichCell {
                                blocks: vec![RichBlock::paragraph("Beta")],
                                align: None,
                                header: false,
                            },
                        ],
                    },
                    RichRow {
                        cells: vec![
                            RichCell {
                                blocks: vec![RichBlock::paragraph("Gamma")],
                                align: None,
                                header: false,
                            },
                            RichCell {
                                blocks: vec![RichBlock::paragraph("Delta")],
                                align: None,
                                header: false,
                            },
                        ],
                    },
                ],
            }),
            RichBlock::paragraph("after"),
        ]);
        let table_texts = |editor: &RichTextEditor| -> Vec<Vec<String>> {
            let Some(RichBlock::Table(table)) = editor
                .document()
                .blocks
                .iter()
                .find(|block| matches!(block, RichBlock::Table(_)))
            else {
                panic!("table exists");
            };
            table
                .rows
                .iter()
                .map(|row| {
                    row.cells
                        .iter()
                        .map(|cell| {
                            assert!(!cell.blocks.is_empty(), "cells stay non-empty");
                            cell.blocks[0].paragraph_text().unwrap_or_default()
                        })
                        .collect()
                })
                .collect()
        };
        let mut editor = editor(document);
        editor.set_selection(
            RichDocumentPos { leaf: 1, byte: 2 },
            RichDocumentPos { leaf: 2, byte: 2 },
        );
        assert!(editor.backspace());
        assert_eq!(
            table_texts(&editor),
            vec![
                vec!["Al".to_string(), "ta".to_string()],
                vec!["Gamma".to_string(), "Delta".to_string()]
            ]
        );
        editor.set_selection(
            RichDocumentPos { leaf: 1, byte: 0 },
            RichDocumentPos { leaf: 3, byte: 2 },
        );
        assert!(editor.backspace());
        assert_eq!(
            table_texts(&editor),
            vec![
                vec!["".to_string(), "".to_string()],
                vec!["mma".to_string(), "Delta".to_string()]
            ]
        );
        editor.set_selection(
            RichDocumentPos { leaf: 0, byte: 0 },
            RichDocumentPos { leaf: 5, byte: 5 },
        );
        assert!(editor.backspace());
        assert!(
            !editor
                .document()
                .blocks
                .iter()
                .any(|block| matches!(block, RichBlock::Table(_)))
        );

        let mut table_editor =
            RichTextEditor::new(RichDocument::new(vec![RichBlock::paragraph("x")]));
        table_editor.set_selection(
            RichDocumentPos { leaf: 0, byte: 1 },
            RichDocumentPos { leaf: 0, byte: 1 },
        );
        assert!(table_editor.insert_table(2, 2));
        let table = |editor: &RichTextEditor| -> (usize, usize) {
            let Some(RichBlock::Table(table)) = editor
                .document()
                .blocks
                .iter()
                .find(|block| matches!(block, RichBlock::Table(_)))
            else {
                panic!("table exists");
            };
            (table.rows.len(), table.rows[0].cells.len())
        };
        assert_eq!(table(&table_editor), (2, 2));
        assert!(table_editor.insert_table_row_below());
        assert_eq!(table(&table_editor), (3, 2));
        assert!(table_editor.undo());
        assert_eq!(table(&table_editor), (2, 2));
        assert!(table_editor.redo());
        assert_eq!(table(&table_editor), (3, 2));
        assert!(table_editor.remove_table_row());
        assert_eq!(table(&table_editor), (2, 2));
        assert!(table_editor.undo());
        assert_eq!(table(&table_editor), (3, 2));
        assert!(table_editor.insert_table_column_after());
        assert_eq!(table(&table_editor), (3, 3));
        assert!(table_editor.undo());
        assert_eq!(table(&table_editor), (3, 2));
        assert!(table_editor.redo());
        assert_eq!(table(&table_editor), (3, 3));
        assert!(table_editor.remove_table_column());
        assert_eq!(table(&table_editor), (3, 2));
        assert!(table_editor.undo());
        assert_eq!(table(&table_editor), (3, 3));
    }

    fn table_cell(paragraph: &str, header: bool) -> RichCell {
        RichCell {
            blocks: vec![RichBlock::paragraph(paragraph)],
            align: None,
            header,
        }
    }

    fn table_document() -> RichDocument {
        RichDocument::new(vec![
            RichBlock::Table(RichTable {
                alignments: vec![None, None],
                rows: vec![
                    RichRow {
                        cells: vec![table_cell("A", true), table_cell("B", true)],
                    },
                    RichRow {
                        cells: vec![table_cell("C", false), table_cell("D", false)],
                    },
                ],
            }),
            RichBlock::paragraph("tail"),
        ])
    }

    fn table_texts(editor: &RichTextEditor) -> Vec<Vec<String>> {
        let Some(RichBlock::Table(table)) = editor
            .document()
            .blocks
            .iter()
            .find(|block| matches!(block, RichBlock::Table(_)))
        else {
            panic!("table exists");
        };
        table
            .rows
            .iter()
            .map(|row| {
                row.cells
                    .iter()
                    .map(|cell| cell.blocks[0].paragraph_text().unwrap_or_default())
                    .collect()
            })
            .collect()
    }

    #[test]
    fn layout_outline_tracks_structure_links_and_tables() {
        let document = RichDocument::new(vec![
            RichBlock::heading(2, "Title"),
            RichBlock::Paragraph(RichParagraph::new(vec![
                RichRun::plain("see "),
                RichRun::new(
                    "docs",
                    style(&[("link", Value::Text("https://spes.dev".to_string()))]),
                ),
                RichRun::plain(" now"),
            ])),
            RichBlock::List(RichList {
                ordered: true,
                start: 3,
                items: vec![
                    vec![RichBlock::paragraph("one")],
                    vec![RichBlock::paragraph("two")],
                ],
            }),
            RichBlock::Table(RichTable {
                alignments: vec![Some(RichAlign::Right), None],
                rows: vec![
                    RichRow {
                        cells: vec![table_cell("H1", true), table_cell("H2", true)],
                    },
                    RichRow {
                        cells: vec![table_cell("A", false), table_cell("B", false)],
                    },
                ],
            }),
        ]);
        let mut engine = TextEngine::new();
        let base = base_format();
        let layout = layout_rich_document(&mut engine, &document, &base, 320.0);
        let keys: std::collections::HashSet<u64> =
            layout.outline.iter().map(|node| node.key).collect();
        assert_eq!(keys.len(), layout.outline.len());
        let heading_index = layout
            .outline
            .iter()
            .position(|node| node.kind == RichOutlineKind::Heading(2))
            .expect("heading outline exists");
        let heading = &layout.outline[heading_index];
        assert_eq!(heading.parent, None);
        assert_eq!(heading.leaves, 0..1);
        assert!(heading.rect.size.height > base.size);
        let link_index = layout
            .outline
            .iter()
            .position(|node| matches!(node.kind, RichOutlineKind::Link { .. }))
            .expect("link outline exists");
        let link = &layout.outline[link_index];
        assert_eq!(link.parent, Some(1));
        let RichOutlineKind::Link {
            ref target,
            leaf,
            ref range,
        } = link.kind
        else {
            panic!("link kind");
        };
        assert_eq!(target, "https://spes.dev");
        assert_eq!(leaf, 1);
        assert_eq!(&layout.leaves[leaf].text[range.clone()], "docs");
        assert!(link.rect.size.width > 0.0);
        assert_eq!(layout.outline[1].kind, RichOutlineKind::Paragraph);
        let list_index = layout
            .outline
            .iter()
            .position(|node| {
                matches!(
                    node.kind,
                    RichOutlineKind::List {
                        ordered: true,
                        start: 3
                    }
                )
            })
            .expect("list outline exists");
        let items: Vec<&RichOutlineNode> = layout
            .outline
            .iter()
            .filter(|node| {
                node.kind == RichOutlineKind::ListItem && node.parent == Some(list_index)
            })
            .collect();
        assert_eq!(items.len(), 2);
        assert_eq!(items[0].leaves, 2..3);
        assert_eq!(items[1].leaves, 3..4);
        let table_index = layout
            .outline
            .iter()
            .position(|node| node.kind == RichOutlineKind::Table)
            .expect("table outline exists");
        let rows: Vec<usize> = layout
            .outline
            .iter()
            .enumerate()
            .filter(|(_, node)| node.kind == RichOutlineKind::TableRow)
            .map(|(index, _)| index)
            .collect();
        assert_eq!(rows.len(), 2);
        assert!(
            rows.iter()
                .all(|row| layout.outline[*row].parent == Some(table_index))
        );
        let first_cells: Vec<&RichOutlineNode> = layout
            .outline
            .iter()
            .filter(|node| {
                node.parent == Some(rows[0])
                    && node.kind == RichOutlineKind::TableCell { header: true }
            })
            .collect();
        let second_cells: Vec<&RichOutlineNode> = layout
            .outline
            .iter()
            .filter(|node| {
                node.parent == Some(rows[1])
                    && node.kind == RichOutlineKind::TableCell { header: false }
            })
            .collect();
        assert_eq!(first_cells.len(), 2);
        assert_eq!(second_cells.len(), 2);
        assert!(second_cells.iter().all(|cell| cell.rect.size.height > 0.0));
    }

    #[test]
    fn editor_contextual_table_commands_preserve_shape_and_undo() {
        let mut editor = editor(table_document());
        let context = editor.table_context().expect("cursor starts in a table");
        assert_eq!((context.rows, context.columns), (2, 2));
        assert_eq!((context.row, context.column), (0, 0));
        assert!(context.header_row);
        assert_eq!(context.alignments, vec![None, None]);
        assert!(editor.in_table());
        assert!(!editor.move_table_cell(false));
        assert!(editor.move_table_cell(true));
        assert_eq!(editor.focus(), RichDocumentPos { leaf: 1, byte: 0 });
        assert_eq!(editor.table_context().unwrap().column, 1);
        assert!(editor.toggle_table_header_row());
        assert!(!editor.table_context().unwrap().header_row);
        assert!(editor.undo());
        assert!(editor.table_context().unwrap().header_row);
        assert!(editor.redo());
        assert!(!editor.table_context().unwrap().header_row);
        assert!(editor.undo());
        assert!(editor.set_table_column_alignment(Some(RichAlign::Right)));
        let context = editor.table_context().unwrap();
        assert_eq!(context.alignments, vec![None, Some(RichAlign::Right)]);
        let mut engine = TextEngine::new();
        let layout = layout_rich_document(&mut engine, editor.document(), &base_format(), 240.0);
        assert!(
            layout
                .leaves
                .iter()
                .any(|leaf| leaf.format.align == TextAlign::Right)
        );
        assert!(editor.undo());
        assert_eq!(editor.table_context().unwrap().alignments, vec![None, None]);
        assert!(editor.set_selection(
            RichDocumentPos { leaf: 2, byte: 0 },
            RichDocumentPos { leaf: 2, byte: 0 }
        ));
        assert!(editor.insert_table_row_above());
        assert_eq!(
            table_texts(&editor),
            vec![
                vec!["A".to_string(), "B".to_string()],
                vec!["".to_string(), "".to_string()],
                vec!["C".to_string(), "D".to_string()],
            ]
        );
        assert_eq!(editor.table_context().unwrap().row, 1);
        assert!(editor.undo());
        assert_eq!(
            table_texts(&editor),
            vec![
                vec!["A".to_string(), "B".to_string()],
                vec!["C".to_string(), "D".to_string()],
            ]
        );
        assert_eq!(editor.table_context().unwrap().row, 1);
        assert!(editor.insert_table_column_before());
        assert_eq!(
            table_texts(&editor),
            vec![
                vec!["".to_string(), "A".to_string(), "B".to_string()],
                vec!["".to_string(), "C".to_string(), "D".to_string()],
            ]
        );
        assert_eq!(editor.table_context().unwrap().alignments.len(), 3);
        assert!(editor.undo());
        assert_eq!(editor.table_context().unwrap().alignments.len(), 2);
    }

    #[test]
    fn editor_tab_navigation_extend_creates_rows_and_handles_empty_tables() {
        let mut editor = editor(table_document());
        assert!(editor.set_selection(
            RichDocumentPos { leaf: 3, byte: 1 },
            RichDocumentPos { leaf: 3, byte: 1 }
        ));
        assert!(editor.move_table_cell(true));
        assert_eq!(table_texts(&editor).len(), 3);
        assert!(table_texts(&editor).iter().all(|row| row.len() == 2));
        assert_eq!(editor.table_context().unwrap().row, 2);
        assert_eq!(editor.focus(), RichDocumentPos { leaf: 4, byte: 0 });
        assert!(editor.undo());
        assert_eq!(table_texts(&editor).len(), 2);
        assert_eq!(editor.focus(), RichDocumentPos { leaf: 3, byte: 1 });
        assert!(editor.set_selection(
            RichDocumentPos { leaf: 1, byte: 1 },
            RichDocumentPos { leaf: 2, byte: 1 }
        ));
        assert!(editor.remove_table_column());
        assert_eq!(
            table_texts(&editor),
            vec![vec!["B".to_string()], vec!["D".to_string()]]
        );
        assert!(!editor.remove_table_column());
        assert!(editor.undo());
        assert_eq!(
            table_texts(&editor),
            vec![
                vec!["A".to_string(), "B".to_string()],
                vec!["C".to_string(), "D".to_string()],
            ]
        );
        let mut single = RichTextEditor::new(RichDocument::new(vec![
            RichBlock::Table(table_with_cells(1, 1)),
            RichBlock::paragraph("tail"),
        ]));
        assert!(!single.remove_table_row());
        assert!(!single.remove_table_column());
        assert!(single.toggle_table_header_row());
        assert!(single.undo());
        let mut empty = RichTextEditor::new(RichDocument::new(vec![
            RichBlock::Table(RichTable::default()),
            RichBlock::paragraph("outside"),
        ]));
        assert!(!empty.in_table());
        assert!(empty.table_context().is_none());
        assert!(!empty.insert_table_row_above());
        assert!(!empty.insert_table_column_after());
        assert!(!empty.remove_table_row());
        assert!(!empty.remove_table_column());
        assert!(!empty.toggle_table_header_row());
        assert!(!empty.set_table_column_alignment(Some(RichAlign::Center)));
        assert!(!empty.move_table_cell(true));
        let mut ragged =
            RichTextEditor::new(RichDocument::new(vec![RichBlock::Table(RichTable {
                alignments: vec![None],
                rows: vec![
                    RichRow {
                        cells: vec![table_cell("only", false)],
                    },
                    RichRow {
                        cells: vec![table_cell("one", false), table_cell("two", false)],
                    },
                ],
            })]));
        assert!(ragged.insert_table_column_after());
        let RichBlock::Table(table) = &ragged.document().blocks[0] else {
            panic!("table exists");
        };
        assert_eq!(table.alignments.len(), 3);
        assert!(table.rows.iter().all(|row| row.cells.len() == 3));
    }

    #[test]
    fn editor_maps_semantic_offsets_and_selection_across_blocks() {
        let mut editor = editor(table_document());
        let text = editor.semantic_text();
        assert_eq!(text, "A\nB\nC\nD\ntail");
        let start = text.find("C").unwrap();
        let end = start + 5;
        assert!(editor.set_selection_offsets(start, end));
        assert_eq!(editor.selection_plain_offsets(), (start, end));
        assert_eq!(editor.selected_text().as_deref(), Some("C\nD\nt"));
        assert!(editor.set_selection_offsets(0, text.len()));
        assert_eq!(editor.selected_text().as_deref(), Some(text.as_str()));
    }

    #[test]
    fn editor_preedit_previews_cancels_and_commits() {
        let document = RichDocument::new(vec![RichBlock::paragraph("abcd")]);
        let mut engine = TextEngine::new();
        let base = base_format();
        let mut editor = editor(document);
        editor.set_selection(
            RichDocumentPos { leaf: 0, byte: 1 },
            RichDocumentPos { leaf: 0, byte: 3 },
        );
        assert!(editor.set_preedit("ni"));
        assert!(editor.has_preedit());
        assert_eq!(editor.document().plain_text(), "anid");
        let layout = layout_rich_document(&mut engine, editor.document(), &base, 200.0);
        assert!(!editor.preedit_rects(&mut engine, &layout).is_empty());
        assert!(editor.caret_rect(&mut engine, &layout).is_some());
        assert!(!editor.set_preedit("ni"));
        assert!(editor.set_preedit("你好"));
        assert_eq!(editor.document().plain_text(), "a你好d");
        let layout = layout_rich_document(&mut engine, editor.document(), &base, 200.0);
        assert!(!editor.preedit_rects(&mut engine, &layout).is_empty());
        assert!(editor.cancel_preedit());
        assert!(!editor.has_preedit());
        assert_eq!(editor.document().plain_text(), "abcd");
        assert_eq!(
            editor.selection_range(),
            Some((
                RichDocumentPos { leaf: 0, byte: 1 },
                RichDocumentPos { leaf: 0, byte: 3 }
            ))
        );
        assert!(!editor.undo());
        assert!(editor.set_preedit("ni"));
        assert!(editor.cancel_preedit());
        assert!(editor.insert_text("你"));
        assert_eq!(editor.document().plain_text(), "a你d");
        assert!(editor.undo());
        assert_eq!(editor.document().plain_text(), "abcd");
        assert!(editor.redo());
        assert_eq!(editor.document().plain_text(), "a你d");
        assert!(editor.set_preedit("ni"));
        assert!(editor.insert_text("X"));
        assert!(!editor.has_preedit());
        assert_eq!(editor.document().plain_text(), "a你Xd");
    }

    #[test]
    fn rich_style_colors_parse_css_color_four_syntax() {
        let accent = parse_style_color(
            &Value::Text("oklch(62.8% 0.2577 29.23deg)".to_string()),
            ColorScheme::Light,
        )
        .expect("the oklch color parses");
        assert!(accent.r > 0.9 && accent.g < 0.1 && accent.b < 0.1);
        let mixed = parse_style_color(
            &Value::Text("color-mix(in srgb, red, blue)".to_string()),
            ColorScheme::Light,
        )
        .expect("the mixed color parses");
        assert!((mixed.r - 0.21404114).abs() < 1e-3);
        assert!((mixed.b - 0.21404114).abs() < 1e-3);
        assert!(
            parse_style_color(&Value::Text("transparent".to_string()), ColorScheme::Light)
                .is_some()
        );
        assert!(
            parse_style_color(&Value::Text("not a color".to_string()), ColorScheme::Light)
                .is_none()
        );
    }

    #[test]
    fn rich_style_colors_resolve_light_dark_by_scheme() {
        let document = RichDocument::new(vec![RichBlock::Paragraph(RichParagraph {
            align: None,
            runs: vec![RichRun::new(
                "Scheme",
                style(&[
                    (
                        "color",
                        Value::Text("light-dark(#ff0000, #0000ff)".to_string()),
                    ),
                    (
                        "background_color",
                        Value::Text("light-dark(#112233, #aabbcc)".to_string()),
                    ),
                ]),
            )],
        })]);
        let mut engine = TextEngine::new();
        let base = base_format();
        let light = layout_rich_document_with_scheme(
            &mut engine,
            &document,
            &base,
            120.0,
            ColorScheme::Light,
        );
        let dark = layout_rich_document_with_scheme(
            &mut engine,
            &document,
            &base,
            120.0,
            ColorScheme::Dark,
        );
        let light_span = &light.leaves[0].spans[0];
        let dark_span = &dark.leaves[0].spans[0];
        assert_eq!(light_span.format.color, Some(Color::parse("#ff0000")));
        assert_eq!(dark_span.format.color, Some(Color::parse("#0000ff")));
        assert_eq!(light_span.background, Some(Color::parse("#112233")));
        assert_eq!(dark_span.background, Some(Color::parse("#aabbcc")));
    }
}
