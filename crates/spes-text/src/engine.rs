use fontique::{Collection, CollectionOptions, FontInfoOverride, SourceCache};
use parley::setting::{FontFeature as ParleyFeature, FontVariation as ParleyVariation, Tag};
use parley::style::{
    FontFamily, FontFeatures, FontStyle as ParleyStyle, FontVariations, FontWeight, FontWidth,
    OverflowWrap as ParleyOverflowWrap, TextWrapMode, WordBreak as ParleyWordBreak,
};
use parley::{
    Alignment, AlignmentOptions, BaseDirection, FontContext, Layout, LayoutContext, LineHeight,
    PositionedLayoutItem, StyleProperty,
};
use spes_color::Color;
use spes_geometry::{Rect, Size};
use std::borrow::Cow;
use std::collections::{HashMap, HashSet};
use std::sync::Arc;
use std::sync::mpsc::{self, Sender};
use std::thread::{self, JoinHandle};
use swash::scale::image::Content as SwashContent;
use swash::scale::{Render, ScaleContext, Source, StrikeWith};
use swash::zeno::{Angle, Format, Transform, Vector};
use unicode_segmentation::UnicodeSegmentation;

const SHAPE_CACHE_LIMIT: usize = 4096;

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum TextWrap {
    None,
    Word,
    Glyph,
    WordOrGlyph,
    Balance,
    Pretty,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum TextAlign {
    Left,
    Center,
    Right,
    Justify,
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash)]
pub enum TextOverflow {
    #[default]
    Clip,
    Ellipsis,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum TextDirection {
    Auto,
    Ltr,
    Rtl,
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

    pub fn percent(self) -> f32 {
        match self {
            Self::UltraCondensed => 50.0,
            Self::ExtraCondensed => 62.5,
            Self::Condensed => 75.0,
            Self::SemiCondensed => 87.5,
            Self::Normal => 100.0,
            Self::SemiExpanded => 112.5,
            Self::Expanded => 125.0,
            Self::ExtraExpanded => 150.0,
            Self::UltraExpanded => 200.0,
        }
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
pub struct TextTransform {
    flags: u8,
}

impl TextTransform {
    pub const NONE: Self = Self { flags: 0 };
    pub const UPPERCASE: Self = Self { flags: 1 };
    pub const LOWERCASE: Self = Self { flags: 2 };
    pub const CAPITALIZE: Self = Self { flags: 4 };
    pub const FULL_WIDTH: Self = Self { flags: 8 };
    pub const FULL_SIZE_KANA: Self = Self { flags: 16 };

    pub fn from_tokens(tokens: &[&str]) -> Self {
        assert!(
            !tokens.is_empty(),
            "text_transform declares at least one keyword"
        );
        if tokens == ["none"] {
            return Self::NONE;
        }
        let mut transform = Self::NONE;
        for token in tokens {
            let flag = match *token {
                "uppercase" => Self::UPPERCASE.flags,
                "lowercase" => Self::LOWERCASE.flags,
                "capitalize" => Self::CAPITALIZE.flags,
                "full-width" | "full_width" => Self::FULL_WIDTH.flags,
                "full-size-kana" | "full_size_kana" => Self::FULL_SIZE_KANA.flags,
                other => panic!("unknown text_transform {other:?}"),
            };
            if matches!(flag, 1 | 2 | 4) {
                assert!(
                    transform.flags & 7 == 0,
                    "text_transform declares at most one case mapping"
                );
            }
            transform.flags |= flag;
        }
        transform
    }

    pub fn is_none(self) -> bool {
        self.flags == 0
    }

    pub fn uppercase(self) -> bool {
        self.flags & 1 != 0
    }

    pub fn lowercase(self) -> bool {
        self.flags & 2 != 0
    }

    pub fn capitalize(self) -> bool {
        self.flags & 4 != 0
    }

    pub fn full_width(self) -> bool {
        self.flags & 8 != 0
    }

    pub fn full_size_kana(self) -> bool {
        self.flags & 16 != 0
    }
}

impl std::ops::BitOr for TextTransform {
    type Output = Self;

    fn bitor(self, rhs: Self) -> Self::Output {
        Self {
            flags: self.flags | rhs.flags,
        }
    }
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash)]
pub enum TextOverflowWrap {
    #[default]
    Auto,
    Normal,
    Anywhere,
    BreakWord,
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash)]
pub enum TextWordBreak {
    #[default]
    Auto,
    Normal,
    BreakAll,
    KeepAll,
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash)]
pub enum TextLineBreak {
    #[default]
    Auto,
    Loose,
    Normal,
    Strict,
    Anywhere,
}

#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct TextIndent {
    pub amount: spes_geometry::LengthPercentage,
    pub each_line: bool,
    pub hanging: bool,
}

impl TextIndent {
    pub const ZERO: Self = Self {
        amount: spes_geometry::LengthPercentage::Px(0.0),
        each_line: false,
        hanging: false,
    };
}

fn full_width_char(character: char) -> char {
    match character {
        ' ' => '\u{3000}',
        '!'..='~' => char::from_u32(character as u32 + 0xFEE0)
            .expect("the ASCII range maps into fullwidth forms"),
        _ => match halfwidth_kana(character) {
            Some(mapped) => mapped,
            None => character,
        },
    }
}

fn full_size_kana_char(character: char) -> char {
    match character {
        'ぁ' => 'あ',
        'ぃ' => 'い',
        'ぅ' => 'う',
        'ぇ' => 'え',
        'ぉ' => 'お',
        'っ' => 'つ',
        'ゃ' => 'や',
        'ゅ' => 'ゆ',
        'ょ' => 'よ',
        'ゎ' => 'わ',
        'ゕ' => 'か',
        'ゖ' => 'け',
        'ァ' => 'ア',
        'ィ' => 'イ',
        'ゥ' => 'ウ',
        'ェ' => 'エ',
        'ォ' => 'オ',
        'ッ' => 'ツ',
        'ャ' => 'ヤ',
        'ュ' => 'ユ',
        'ョ' => 'ヨ',
        'ヮ' => 'ワ',
        'ヵ' => 'カ',
        'ヶ' => 'ケ',
        'ㇰ' => 'ク',
        'ㇱ' => 'シ',
        'ㇲ' => 'ス',
        'ㇳ' => 'ト',
        'ㇴ' => 'ヌ',
        'ㇵ' => 'ハ',
        'ㇶ' => 'ヒ',
        'ㇷ' => 'フ',
        'ㇸ' => 'ヘ',
        'ㇹ' => 'ホ',
        'ㇺ' => 'ム',
        'ㇻ' => 'ラ',
        'ㇼ' => 'リ',
        'ㇽ' => 'ル',
        'ㇾ' => 'レ',
        'ㇿ' => 'ロ',
        'ｧ' => 'ア',
        'ｨ' => 'イ',
        'ｩ' => 'ウ',
        'ｪ' => 'エ',
        'ｫ' => 'オ',
        'ｬ' => 'ヤ',
        'ｭ' => 'ユ',
        'ｮ' => 'ヨ',
        'ｯ' => 'ツ',
        'ｰ' => 'ー',
        other => other,
    }
}

fn halfwidth_kana(character: char) -> Option<char> {
    let mapped = match character {
        '｡' => '。',
        '｢' => '「',
        '｣' => '」',
        '､' => '、',
        '･' => '・',
        'ｦ' => 'ヲ',
        'ｧ' => 'ァ',
        'ｨ' => 'ィ',
        'ｩ' => 'ゥ',
        'ｪ' => 'ェ',
        'ｫ' => 'ォ',
        'ｬ' => 'ャ',
        'ｭ' => 'ュ',
        'ｮ' => 'ョ',
        'ｯ' => 'ッ',
        'ｰ' => 'ー',
        'ｱ' => 'ア',
        'ｲ' => 'イ',
        'ｳ' => 'ウ',
        'ｴ' => 'エ',
        'ｵ' => 'オ',
        'ｶ' => 'カ',
        'ｷ' => 'キ',
        'ｸ' => 'ク',
        'ｹ' => 'ケ',
        'ｺ' => 'コ',
        'ｻ' => 'サ',
        'ｼ' => 'シ',
        'ｽ' => 'ス',
        'ｾ' => 'セ',
        'ｿ' => 'ソ',
        'ﾀ' => 'タ',
        'ﾁ' => 'チ',
        'ﾂ' => 'ツ',
        'ﾃ' => 'テ',
        'ﾄ' => 'ト',
        'ﾅ' => 'ナ',
        'ﾆ' => 'ニ',
        'ﾇ' => 'ヌ',
        'ﾈ' => 'ネ',
        'ﾉ' => 'ノ',
        'ﾊ' => 'ハ',
        'ﾋ' => 'ヒ',
        'ﾌ' => 'フ',
        'ﾍ' => 'ヘ',
        'ﾎ' => 'ホ',
        'ﾏ' => 'マ',
        'ﾐ' => 'ミ',
        'ﾑ' => 'ム',
        'ﾒ' => 'メ',
        'ﾓ' => 'モ',
        'ﾔ' => 'ヤ',
        'ﾕ' => 'ユ',
        'ﾖ' => 'ヨ',
        'ﾗ' => 'ラ',
        'ﾘ' => 'リ',
        'ﾙ' => 'ル',
        'ﾚ' => 'レ',
        'ﾛ' => 'ロ',
        'ﾜ' => 'ワ',
        'ﾝ' => 'ン',
        'ﾞ' => '\u{3099}',
        'ﾟ' => '\u{309A}',
        _ => return None,
    };
    Some(mapped)
}

pub(crate) fn transform_text(text: &str, transform: TextTransform) -> String {
    if transform.is_none() {
        return text.to_string();
    }
    let mut output = String::with_capacity(text.len());
    let mut at_word_start = true;
    for (_, grapheme) in text.grapheme_indices(true) {
        transform_grapheme(grapheme, transform, &mut at_word_start, &mut output);
    }
    output
}

fn transform_grapheme(
    grapheme: &str,
    transform: TextTransform,
    at_word_start: &mut bool,
    output: &mut String,
) {
    let mut case_mapped = String::with_capacity(grapheme.len());
    if transform.capitalize() {
        let mut upper = *at_word_start;
        for character in grapheme.chars() {
            if upper && character.is_alphabetic() {
                case_mapped.extend(character.to_uppercase());
                upper = false;
            } else {
                if character.is_alphabetic() {
                    upper = false;
                }
                case_mapped.push(character);
            }
        }
        *at_word_start = !grapheme
            .chars()
            .any(|character| character.is_alphanumeric());
    } else if transform.uppercase() {
        for character in grapheme.chars() {
            case_mapped.extend(character.to_uppercase());
        }
    } else if transform.lowercase() {
        for character in grapheme.chars() {
            case_mapped.extend(character.to_lowercase());
        }
    } else {
        case_mapped.push_str(grapheme);
    }
    for character in case_mapped.chars() {
        let mut mapped = character;
        if transform.full_width() {
            mapped = full_width_char(mapped);
        }
        if transform.full_size_kana() {
            mapped = full_size_kana_char(mapped);
        }
        output.push(mapped);
    }
}

#[derive(Clone, Debug)]
pub(crate) struct TextDisplayMap {
    pub display: String,
    orig_starts: Vec<usize>,
    display_starts: Vec<usize>,
    orig_len: usize,
}

impl TextDisplayMap {
    pub fn new(content: &str, transform: TextTransform, masked: bool) -> Option<Self> {
        if !masked && transform.is_none() {
            return None;
        }
        let mut map = Self {
            display: String::new(),
            orig_starts: Vec::new(),
            display_starts: Vec::new(),
            orig_len: content.len(),
        };
        if masked {
            for (index, _) in content.grapheme_indices(true) {
                map.orig_starts.push(index);
                map.display_starts.push(map.display.len());
                map.display.push_str(crate::MASK_CHARACTER);
            }
        } else {
            let mut at_word_start = true;
            for (index, grapheme) in content.grapheme_indices(true) {
                map.orig_starts.push(index);
                map.display_starts.push(map.display.len());
                transform_grapheme(grapheme, transform, &mut at_word_start, &mut map.display);
            }
        }
        map.orig_starts.push(content.len());
        map.display_starts.push(map.display.len());
        Some(map)
    }

    pub fn to_display(&self, offset: usize) -> usize {
        if offset >= self.orig_len {
            return self.display.len();
        }
        let index = self
            .orig_starts
            .partition_point(|boundary| *boundary <= offset)
            .saturating_sub(1);
        self.display_starts[index]
    }

    pub fn to_real(&self, offset: usize) -> usize {
        if offset >= self.display.len() {
            return self.orig_len;
        }
        let index = self
            .display_starts
            .partition_point(|boundary| *boundary <= offset)
            .saturating_sub(1);
        self.orig_starts[index]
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
    pub color: Option<Color>,
    pub wrap: TextWrap,
    pub align: TextAlign,
    pub direction: TextDirection,
    pub letter_spacing: f32,
    pub word_spacing: f32,
    pub transform: TextTransform,
    pub indent: TextIndent,
    pub overflow_wrap: TextOverflowWrap,
    pub word_break: TextWordBreak,
    pub line_break: TextLineBreak,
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
            color: None,
            wrap: TextWrap::WordOrGlyph,
            align: TextAlign::Left,
            direction: TextDirection::Auto,
            letter_spacing: 0.0,
            word_spacing: 0.0,
            transform: TextTransform::NONE,
            indent: TextIndent::ZERO,
            overflow_wrap: TextOverflowWrap::Auto,
            word_break: TextWordBreak::Auto,
            line_break: TextLineBreak::Auto,
        }
    }
}

#[derive(Clone, Debug, Default, PartialEq)]
pub struct TextFormatPatch {
    pub family: Option<String>,
    pub size: Option<f32>,
    pub line_height: Option<f32>,
    pub weight: Option<u16>,
    pub style: Option<FontStyle>,
    pub stretch: Option<FontStretch>,
    pub features: Option<Vec<FontFeature>>,
    pub variations: Option<Vec<FontVariation>>,
    pub decoration: Option<TextDecoration>,
    pub decoration_color: Option<Color>,
    pub color: Option<Color>,
    pub letter_spacing: Option<f32>,
    pub word_spacing: Option<f32>,
}

impl TextFormatPatch {
    pub fn apply(&self, format: &mut TextFormat) {
        if let Some(value) = &self.family {
            format.family = Some(value.clone());
        }
        if let Some(value) = self.size {
            format.size = value;
        }
        if let Some(value) = self.line_height {
            format.line_height = Some(value);
        }
        if let Some(value) = self.weight {
            format.weight = value;
        }
        if let Some(value) = self.style {
            format.style = value;
        }
        if let Some(value) = self.stretch {
            format.stretch = value;
        }
        if let Some(value) = &self.features {
            format.features = value.clone();
        }
        if let Some(value) = &self.variations {
            format.variations = value.clone();
        }
        if let Some(value) = self.decoration {
            format.decoration = value;
        }
        if let Some(value) = self.decoration_color {
            format.decoration_color = Some(value);
        }
        if let Some(value) = self.color {
            format.color = Some(value);
        }
        if let Some(value) = self.letter_spacing {
            format.letter_spacing = value;
        }
        if let Some(value) = self.word_spacing {
            format.word_spacing = value;
        }
    }

    pub fn merge(&mut self, other: &Self) {
        if let Some(value) = &other.family {
            self.family = Some(value.clone());
        }
        if let Some(value) = other.size {
            self.size = Some(value);
        }
        if let Some(value) = other.line_height {
            self.line_height = Some(value);
        }
        if let Some(value) = other.weight {
            self.weight = Some(value);
        }
        if let Some(value) = other.style {
            self.style = Some(value);
        }
        if let Some(value) = other.stretch {
            self.stretch = Some(value);
        }
        if let Some(value) = &other.features {
            self.features = Some(value.clone());
        }
        if let Some(value) = &other.variations {
            self.variations = Some(value.clone());
        }
        if let Some(value) = other.decoration {
            self.decoration = Some(value);
        }
        if let Some(value) = other.decoration_color {
            self.decoration_color = Some(value);
        }
        if let Some(value) = other.color {
            self.color = Some(value);
        }
        if let Some(value) = other.letter_spacing {
            self.letter_spacing = Some(value);
        }
        if let Some(value) = other.word_spacing {
            self.word_spacing = Some(value);
        }
    }

    pub fn is_empty(&self) -> bool {
        self.family.is_none()
            && self.size.is_none()
            && self.line_height.is_none()
            && self.weight.is_none()
            && self.style.is_none()
            && self.stretch.is_none()
            && self.features.is_none()
            && self.variations.is_none()
            && self.decoration.is_none()
            && self.decoration_color.is_none()
            && self.color.is_none()
            && self.letter_spacing.is_none()
            && self.word_spacing.is_none()
    }

    pub fn diff(base: &TextFormat, format: &TextFormat) -> Self {
        let mut patch = Self::default();
        if base.family != format.family {
            patch.family = format.family.clone();
        }
        if base.size.to_bits() != format.size.to_bits() {
            patch.size = Some(format.size);
        }
        if base.line_height.map(f32::to_bits) != format.line_height.map(f32::to_bits) {
            patch.line_height = format.line_height;
        }
        if base.weight != format.weight {
            patch.weight = Some(format.weight);
        }
        if base.style != format.style {
            patch.style = Some(format.style);
        }
        if base.stretch != format.stretch {
            patch.stretch = Some(format.stretch);
        }
        if base.features != format.features {
            patch.features = Some(format.features.clone());
        }
        if base.variations != format.variations {
            patch.variations = Some(format.variations.clone());
        }
        if base.decoration != format.decoration {
            patch.decoration = Some(format.decoration);
        }
        if base.decoration_color != format.decoration_color {
            patch.decoration_color = format.decoration_color;
        }
        if base.color != format.color {
            patch.color = format.color;
        }
        if base.letter_spacing.to_bits() != format.letter_spacing.to_bits() {
            patch.letter_spacing = Some(format.letter_spacing);
        }
        if base.word_spacing.to_bits() != format.word_spacing.to_bits() {
            patch.word_spacing = Some(format.word_spacing);
        }
        patch
    }
}

#[derive(Clone, Debug, Default, PartialEq)]
pub(crate) struct ShapeBrush {
    pub metadata: usize,
    pub color: Option<Color>,
    pub decoration: TextDecoration,
    pub decoration_color: Option<Color>,
}

#[derive(Clone, Debug)]
pub struct GlyphKey {
    font: parley::FontData,
    font_size_bits: u32,
    glyph_id: u32,
    coords: Arc<[i16]>,
    flags: u8,
    skew: i8,
    x_bin: u8,
    y_bin: u8,
}

impl PartialEq for GlyphKey {
    fn eq(&self, other: &Self) -> bool {
        self.font.data.id() == other.font.data.id()
            && self.font.index == other.font.index
            && self.font_size_bits == other.font_size_bits
            && self.glyph_id == other.glyph_id
            && self.coords == other.coords
            && self.flags == other.flags
            && self.skew == other.skew
            && self.x_bin == other.x_bin
            && self.y_bin == other.y_bin
    }
}

impl Eq for GlyphKey {}

impl std::hash::Hash for GlyphKey {
    fn hash<H: std::hash::Hasher>(&self, state: &mut H) {
        self.font.data.id().hash(state);
        self.font.index.hash(state);
        self.font_size_bits.hash(state);
        self.glyph_id.hash(state);
        self.coords.hash(state);
        self.flags.hash(state);
        self.skew.hash(state);
        self.x_bin.hash(state);
        self.y_bin.hash(state);
    }
}

impl GlyphKey {
    pub fn font_id(&self) -> u64 {
        self.font.data.id()
    }
}

#[derive(Clone, Debug)]
pub struct PhysicalGlyph {
    pub key: GlyphKey,
    pub x: f32,
    pub y: f32,
}

#[derive(Clone, Debug)]
pub struct ShapedGlyph {
    pub glyph_id: u32,
    pub x: f32,
    pub y: f32,
    pub advance: f32,
    pub metadata: usize,
    pub color: Option<Color>,
    font: parley::FontData,
    font_size: f32,
    coords: Arc<[i16]>,
    flags: u8,
    skew: i8,
}

impl ShapedGlyph {
    pub fn physical(&self, scale: f32) -> PhysicalGlyph {
        let px = self.x * scale;
        let mut base_x = px.floor();
        let frac = px - base_x;
        let mut bin_x = (frac * 4.0).round() as i32;
        if bin_x == 4 {
            base_x += 1.0;
            bin_x = 0;
        }
        let py = self.y * scale;
        let base_y = py.floor();
        let bin_y = ((py - base_y) * 4.0).round() as i32;
        let y_bin = if bin_y == 4 { 0 } else { bin_y as u8 };
        let base_y = if bin_y == 4 { base_y + 1.0 } else { base_y };
        PhysicalGlyph {
            key: GlyphKey {
                font: self.font.clone(),
                font_size_bits: (self.font_size * scale).to_bits(),
                glyph_id: self.glyph_id,
                coords: self.coords.clone(),
                flags: self.flags,
                skew: self.skew,
                x_bin: bin_x as u8,
                y_bin,
            },
            x: base_x,
            y: base_y,
        }
    }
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
    pub(crate) lines: Vec<crate::accessibility::ShapedLine>,
}

#[derive(Clone, Debug)]
pub struct ShapeRequest {
    pub spans: Vec<(String, TextFormat)>,
    pub max_width: Option<f32>,
    pub max_lines: Option<u32>,
    pub overflow: TextOverflow,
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
    color: Option<[u32; 4]>,
    wrap: TextWrap,
    align: TextAlign,
    direction: TextDirection,
    letter_spacing_bits: u32,
    word_spacing_bits: u32,
    transform: TextTransform,
    indent_px_bits: u32,
    indent_percent_bits: u32,
    indent_each_line: bool,
    indent_hanging: bool,
    overflow_wrap: TextOverflowWrap,
    word_break: TextWordBreak,
    line_break: TextLineBreak,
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
            decoration_color: format.decoration_color.map(color_bits),
            color: format.color.map(color_bits),
            wrap: format.wrap,
            align: format.align,
            direction: format.direction,
            letter_spacing_bits: format.letter_spacing.to_bits(),
            word_spacing_bits: format.word_spacing.to_bits(),
            transform: format.transform,
            indent_px_bits: format.indent.amount.components().0.to_bits(),
            indent_percent_bits: format.indent.amount.components().1.to_bits(),
            indent_each_line: format.indent.each_line,
            indent_hanging: format.indent.hanging,
            overflow_wrap: format.overflow_wrap,
            word_break: format.word_break,
            line_break: format.line_break,
        }
    }
}

fn color_bits(color: Color) -> [u32; 4] {
    [
        color.r.to_bits(),
        color.g.to_bits(),
        color.b.to_bits(),
        color.a.to_bits(),
    ]
}

#[derive(Clone, Debug, PartialEq, Eq, Hash)]
struct ShapeKey {
    spans: Vec<(String, FormatKey)>,
    max_width_bits: Option<u32>,
    max_lines: Option<u32>,
    overflow: TextOverflow,
}

pub struct TextEngine {
    font: FontContext,
    layout_context: LayoutContext<ShapeBrush>,
    scale_context: ScaleContext,
    cache: HashMap<ShapeKey, Arc<ShapedText>>,
    pool: Option<ShaperPool>,
    font_revision: u64,
}

impl Default for TextEngine {
    fn default() -> Self {
        Self::new()
    }
}

impl TextEngine {
    pub fn new() -> Self {
        let collection = Collection::new(CollectionOptions {
            shared: true,
            system_fonts: true,
        });
        let source_cache = SourceCache::new_shared();
        let font = FontContext {
            collection,
            source_cache,
        };
        Self {
            font,
            layout_context: LayoutContext::new(),
            scale_context: ScaleContext::new(),
            cache: HashMap::new(),
            pool: None,
            font_revision: 0,
        }
    }

    pub fn font_revision(&self) -> u64 {
        self.font_revision
    }

    pub fn register_font(&mut self, data: impl AsRef<[u8]>) -> Vec<String> {
        self.register_font_data(data.as_ref(), None)
    }

    pub fn register_font_as(&mut self, data: impl AsRef<[u8]>, family: &str) -> Vec<String> {
        assert!(!family.is_empty(), "a custom font family is non-empty");
        self.register_font_data(data.as_ref(), Some(family))
    }

    pub fn register_font_path(&mut self, path: impl AsRef<std::path::Path>) -> Vec<String> {
        let data = std::fs::read(path.as_ref()).expect("the font file is readable");
        self.register_font(data)
    }

    pub fn font_families(&mut self) -> Vec<String> {
        let mut families: Vec<String> = self
            .font
            .collection
            .family_names()
            .map(str::to_string)
            .collect();
        families.sort();
        families
    }

    fn register_font_data(&mut self, data: &[u8], family: Option<&str>) -> Vec<String> {
        assert!(!data.is_empty(), "font data contains bytes");
        let info = family.map(|name| FontInfoOverride {
            family_name: Some(name),
            width: None,
            style: None,
            weight: None,
            axes: None,
            unicode_range: None,
        });
        let registered = self
            .font
            .collection
            .register_fonts(fontique::Blob::from(data.to_vec()), info);
        assert!(!registered.is_empty(), "font data describes a valid font");
        let ids: Vec<_> = registered.into_iter().map(|(id, _)| id).collect();
        let mut families = Vec::new();
        for id in ids {
            let name = self
                .font
                .collection
                .family_name(id)
                .expect("a registered font family carries a name")
                .to_string();
            if !families.contains(&name) {
                families.push(name);
            }
        }
        families.sort();
        self.cache.clear();
        self.pool = None;
        self.font_revision += 1;
        families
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
                max_lines: request.max_lines,
                overflow: request.overflow,
            };
            if self.cache.contains_key(&key) || !seen.insert(key.clone()) {
                continue;
            }
            keys.push(key);
            payloads.push(ShapePayload {
                spans: request.spans.clone(),
                max_width: request.max_width,
                max_lines: request.max_lines,
                overflow: request.overflow,
            });
        }
        if payloads.is_empty() {
            return;
        }
        if self.cache.len() + keys.len() >= SHAPE_CACHE_LIMIT {
            self.cache.clear();
        }
        let parallelism = thread::available_parallelism()
            .map(|value| value.get())
            .unwrap_or(1)
            .min(8);
        let worker_count = parallelism.min(payloads.len());
        let shaped = if worker_count > 1 {
            let pool = self.pool.get_or_insert_with(ShaperPool::default);
            pool.grow(&self.font, worker_count);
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
                    shape_with(
                        &mut self.font,
                        &mut self.layout_context,
                        &borrowed,
                        payload.max_width,
                        payload.max_lines,
                        payload.overflow,
                    )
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
        self.shape_spans_limited(spans, max_width, None, TextOverflow::Clip)
    }

    pub fn shape_limited(
        &mut self,
        text: &str,
        format: &TextFormat,
        max_width: Option<f32>,
        max_lines: Option<u32>,
        overflow: TextOverflow,
    ) -> Arc<ShapedText> {
        self.shape_spans_limited(&[(text, format)], max_width, max_lines, overflow)
    }

    pub fn shape_spans_limited(
        &mut self,
        spans: &[(&str, &TextFormat)],
        max_width: Option<f32>,
        max_lines: Option<u32>,
        overflow: TextOverflow,
    ) -> Arc<ShapedText> {
        assert!(!spans.is_empty(), "shaped text carries at least one span");
        if let Some(lines) = max_lines {
            assert!(lines > 0, "shaped text carries at least one line");
        }
        let key = ShapeKey {
            spans: spans
                .iter()
                .map(|(text, format)| ((*text).to_string(), FormatKey::new(format)))
                .collect(),
            max_width_bits: max_width.map(f32::to_bits),
            max_lines,
            overflow,
        };
        if let Some(shaped) = self.cache.get(&key) {
            return shaped.clone();
        }
        if self.cache.len() >= SHAPE_CACHE_LIMIT {
            self.cache.clear();
        }
        let shaped = Arc::new(shape_with(
            &mut self.font,
            &mut self.layout_context,
            spans,
            max_width,
            max_lines,
            overflow,
        ));
        self.cache.insert(key, shaped.clone());
        shaped
    }

    pub(crate) fn build_layout(
        &mut self,
        spans: &[(&str, &TextFormat)],
        max_width: Option<f32>,
    ) -> Layout<ShapeBrush> {
        build_layout(&mut self.font, &mut self.layout_context, spans, max_width)
    }

    pub(crate) fn build_parley_layout(
        &mut self,
        spans: &[(&str, &TextFormat)],
        max_width: Option<f32>,
    ) -> Layout<ShapeBrush> {
        build_layout(&mut self.font, &mut self.layout_context, spans, max_width)
    }

    pub fn rasterize(&mut self, key: &GlyphKey) -> GlyphRaster {
        let data = key.font.data.data();
        let font_ref = swash::FontRef::from_index(data, key.font.index as usize)
            .expect("the glyph font data is valid");
        let coords: Vec<i16> = key.coords.iter().copied().collect();
        let mut builder = self
            .scale_context
            .builder(font_ref)
            .size(f32::from_bits(key.font_size_bits))
            .hint(true);
        if !coords.is_empty() {
            builder = builder.normalized_coords(coords);
        }
        let mut scaler = builder.build();
        let mut render = Render::new(&[
            Source::ColorOutline(0),
            Source::ColorBitmap(StrikeWith::BestFit),
            Source::Outline,
        ]);
        render.format(Format::Alpha).offset(Vector::new(
            f32::from(key.x_bin) * 0.25,
            f32::from(key.y_bin) * 0.25,
        ));
        if key.flags & FLAG_SKEW != 0 {
            render.transform(Some(Transform::skew(
                Angle::from_degrees(f32::from(key.skew)),
                Angle::from_degrees(0.0),
            )));
        }
        if key.flags & FLAG_EMBOLDEN != 0 {
            render.embolden(0.75);
        }
        let glyph_id = u16::try_from(key.glyph_id).expect("glyph identifiers fit in 16 bits");
        let image = render
            .render(&mut scaler, glyph_id)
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
            pixels: image.data,
        }
    }
}

const FLAG_SKEW: u8 = 1;
const FLAG_EMBOLDEN: u8 = 2;

struct ShapePayload {
    spans: Vec<(String, TextFormat)>,
    max_width: Option<f32>,
    max_lines: Option<u32>,
    overflow: TextOverflow,
}

enum ShaperJob {
    Shape {
        index: usize,
        spans: Vec<(String, TextFormat)>,
        max_width: Option<f32>,
        max_lines: Option<u32>,
        overflow: TextOverflow,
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
    fn grow(&mut self, font: &FontContext, count: usize) {
        while self.workers.len() < count {
            let mut worker_font = font.clone();
            let (sender, receiver) = mpsc::channel::<ShaperJob>();
            let handle = thread::Builder::new()
                .name("spes-text-shaper".to_string())
                .spawn(move || {
                    let mut layout_context = LayoutContext::new();
                    while let Ok(job) = receiver.recv() {
                        match job {
                            ShaperJob::Shape {
                                index,
                                spans,
                                max_width,
                                max_lines,
                                overflow,
                                reply,
                            } => {
                                let borrowed: Vec<(&str, &TextFormat)> = spans
                                    .iter()
                                    .map(|(text, format)| (text.as_str(), format))
                                    .collect();
                                let shaped = shape_with(
                                    &mut worker_font,
                                    &mut layout_context,
                                    &borrowed,
                                    max_width,
                                    max_lines,
                                    overflow,
                                );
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
                    max_lines: payload.max_lines,
                    overflow: payload.overflow,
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

fn build_raw_layout(
    font: &mut FontContext,
    layout_context: &mut LayoutContext<ShapeBrush>,
    spans: &[(&str, &TextFormat)],
) -> Layout<ShapeBrush> {
    assert!(!spans.is_empty(), "text layout carries at least one span");
    let base = spans[0].1;
    let original: String = spans.iter().map(|(span_text, _)| *span_text).collect();
    let display = TextDisplayMap::new(&original, base.transform, false);
    let text = display
        .as_ref()
        .map_or(original.as_str(), |map| map.display.as_str());
    let mut builder = layout_context.ranged_builder(font, text, 1.0, true);
    builder.set_base_direction(match base.direction {
        TextDirection::Auto => BaseDirection::Auto,
        TextDirection::Ltr => BaseDirection::Ltr,
        TextDirection::Rtl => BaseDirection::Rtl,
    });
    push_defaults(&mut builder, base);
    let mut offset = 0;
    for (index, (span_text, format)) in spans.iter().enumerate() {
        let original_end = offset + span_text.len();
        let (start, end) = match &display {
            Some(map) => (map.to_display(offset), map.to_display(original_end)),
            None => (offset, original_end),
        };
        if end > start {
            push_span(&mut builder, format, index, start..end);
        }
        offset = original_end;
    }
    let mut layout = builder.build(text);
    layout.set_alignment(alignment(base.align), AlignmentOptions::default());
    layout
}

struct WrappedLayout {
    layout: Layout<ShapeBrush>,
    fit_width: Option<f32>,
}

fn build_wrapped_layout(
    font: &mut FontContext,
    layout_context: &mut LayoutContext<ShapeBrush>,
    spans: &[(&str, &TextFormat)],
    max_width: Option<f32>,
) -> WrappedLayout {
    let Some(limit) = max_width else {
        return WrappedLayout {
            layout: build_layout(font, layout_context, spans, None),
            fit_width: None,
        };
    };
    let format = spans[0].1;
    let balance = format.wrap == TextWrap::Balance;
    let pretty = format.wrap == TextWrap::Pretty;
    if (!balance && !pretty)
        || format.align == TextAlign::Justify
        || spans.iter().any(|(text, _)| text.contains('\n'))
    {
        return WrappedLayout {
            layout: build_layout(font, layout_context, spans, max_width),
            fit_width: None,
        };
    }
    let full = build_layout(font, layout_context, spans, max_width);
    let lines = full.len();
    if lines <= 1 {
        return WrappedLayout {
            layout: full,
            fit_width: None,
        };
    }
    if balance {
        if lines > 6 {
            return WrappedLayout {
                layout: full,
                fit_width: None,
            };
        }
        let mut low = 1.0_f32;
        let mut high = limit;
        let mut best: Option<Layout<ShapeBrush>> = None;
        for _ in 0..12 {
            if high - low < 0.5 {
                break;
            }
            let middle = (low + high) * 0.5;
            let candidate = build_layout(font, layout_context, spans, Some(middle));
            if candidate.len() <= lines {
                high = middle;
                best = Some(candidate);
            } else {
                low = middle;
            }
        }
        let Some(layout) = best else {
            return WrappedLayout {
                layout: full,
                fit_width: None,
            };
        };
        let effective = high;
        return WrappedLayout {
            layout,
            fit_width: Some(effective),
        };
    }
    let flat: String = spans.iter().map(|(text, _)| *text).collect();
    let orphan = full.lines().next_back().is_some_and(|line| {
        let words = flat
            .get(line.text_range())
            .unwrap_or("")
            .split_whitespace()
            .count();
        words <= 1 || line.metrics().advance < limit * 0.33
    });
    if !orphan {
        return WrappedLayout {
            layout: full,
            fit_width: None,
        };
    }
    let original_start = full
        .lines()
        .next_back()
        .map(|line| line.text_range().start)
        .unwrap_or(0);
    let mut low = limit * 0.34;
    let mut high = limit;
    let mut best: Option<Layout<ShapeBrush>> = None;
    for _ in 0..12 {
        if high - low < 0.5 {
            break;
        }
        let middle = (low + high) * 0.5;
        let candidate = build_layout(font, layout_context, spans, Some(middle));
        let improved = candidate.len() == lines
            && candidate
                .lines()
                .next_back()
                .is_some_and(|line| line.text_range().start < original_start);
        if improved {
            low = middle;
            best = Some(candidate);
        } else {
            high = middle;
        }
    }
    let Some(layout) = best else {
        return WrappedLayout {
            layout: full,
            fit_width: None,
        };
    };
    WrappedLayout {
        layout,
        fit_width: Some(low),
    }
}

fn align_balanced_text(
    shaped: &mut ShapedText,
    layout: &Layout<ShapeBrush>,
    format: &TextFormat,
    limit: f32,
    effective: f32,
) {
    let delta = (limit - effective).max(0.0);
    let rtl = layout.is_rtl();
    let shift = match format.align {
        TextAlign::Center => delta * 0.5,
        TextAlign::Left => {
            if rtl {
                delta
            } else {
                0.0
            }
        }
        TextAlign::Right => {
            if rtl {
                0.0
            } else {
                delta
            }
        }
        TextAlign::Justify => 0.0,
    };
    if shift == 0.0 {
        return;
    }
    for glyph in &mut shaped.glyphs {
        glyph.x += shift;
    }
    for decoration in &mut shaped.decorations {
        decoration.rect.origin.x += shift;
    }
    for line in &mut shaped.lines {
        line.x += shift;
        for cluster in &mut line.clusters {
            cluster.x += shift;
        }
    }
    shaped.size.width = limit;
}

fn apply_paragraph_style(
    layout: &mut Layout<ShapeBrush>,
    format: &TextFormat,
    max_width: Option<f32>,
) {
    let indent = format.indent;
    let amount = indent.amount.resolve(max_width.unwrap_or(0.0));
    if amount != 0.0 || indent.each_line || indent.hanging {
        layout.set_text_indent(
            amount,
            parley::IndentOptions {
                each_line: indent.each_line,
                hanging: indent.hanging,
            },
        );
    }
}

fn build_layout(
    font: &mut FontContext,
    layout_context: &mut LayoutContext<ShapeBrush>,
    spans: &[(&str, &TextFormat)],
    max_width: Option<f32>,
) -> Layout<ShapeBrush> {
    let mut layout = build_raw_layout(font, layout_context, spans);
    apply_paragraph_style(&mut layout, spans[0].1, max_width);
    layout.break_all_lines(max_width);
    layout
}

fn build_limited_layout(
    font: &mut FontContext,
    layout_context: &mut LayoutContext<ShapeBrush>,
    spans: &[(&str, &TextFormat)],
    max_width: Option<f32>,
    max_lines: u32,
) -> Layout<ShapeBrush> {
    let mut layout = build_raw_layout(font, layout_context, spans);
    apply_paragraph_style(&mut layout, spans[0].1, max_width);
    {
        let mut breaker = layout.break_lines();
        let advance = max_width.unwrap_or(f32::MAX);
        breaker.state_mut().set_layout_max_advance(advance);
        breaker.state_mut().set_line_max_advance(advance);
        let mut lines = 0;
        while lines < max_lines {
            match breaker.break_next() {
                Some(parley::YieldData::LineBreak(_)) => lines += 1,
                Some(_) => {}
                None => break,
            }
        }
    }
    layout
}

fn push_defaults(builder: &mut parley::RangedBuilder<'_, ShapeBrush>, format: &TextFormat) {
    builder.push_default(StyleProperty::FontFamily(family_source(format)));
    builder.push_default(StyleProperty::FontSize(format.size));
    builder.push_default(StyleProperty::FontWeight(FontWeight::new(f32::from(
        format.weight,
    ))));
    builder.push_default(StyleProperty::FontWidth(FontWidth::from_percentage(
        format.stretch.percent(),
    )));
    builder.push_default(StyleProperty::FontStyle(parley_style(format.style)));
    builder.push_default(StyleProperty::LineHeight(line_height(format)));
    builder.push_default(StyleProperty::LetterSpacing(format.letter_spacing));
    builder.push_default(StyleProperty::WordSpacing(format.word_spacing));
    push_wrap_defaults(builder, format);
    builder.push_default(StyleProperty::LineBreak(match format.line_break {
        TextLineBreak::Auto | TextLineBreak::Strict => parley::style::LineBreak::Strict,
        TextLineBreak::Loose => parley::style::LineBreak::Loose,
        TextLineBreak::Normal => parley::style::LineBreak::Normal,
        TextLineBreak::Anywhere => parley::style::LineBreak::Anywhere,
    }));
    builder.push_default(StyleProperty::FontVariations(font_variations(format)));
    builder.push_default(StyleProperty::FontFeatures(font_features(format)));
    builder.push_default(StyleProperty::Brush(shape_brush(format, 0)));
}

fn push_wrap_defaults(builder: &mut parley::RangedBuilder<'_, ShapeBrush>, format: &TextFormat) {
    let (mode, default_word_break, default_overflow) = match format.wrap {
        TextWrap::None => (
            TextWrapMode::NoWrap,
            ParleyWordBreak::Normal,
            ParleyOverflowWrap::Normal,
        ),
        TextWrap::Word => (
            TextWrapMode::Wrap,
            ParleyWordBreak::Normal,
            ParleyOverflowWrap::Normal,
        ),
        TextWrap::Glyph => (
            TextWrapMode::Wrap,
            ParleyWordBreak::BreakAll,
            ParleyOverflowWrap::Normal,
        ),
        TextWrap::WordOrGlyph | TextWrap::Balance | TextWrap::Pretty => (
            TextWrapMode::Wrap,
            ParleyWordBreak::Normal,
            ParleyOverflowWrap::BreakWord,
        ),
    };
    let word_break = match format.word_break {
        TextWordBreak::Auto => default_word_break,
        TextWordBreak::Normal => ParleyWordBreak::Normal,
        TextWordBreak::BreakAll => ParleyWordBreak::BreakAll,
        TextWordBreak::KeepAll => ParleyWordBreak::KeepAll,
    };
    let overflow = match format.overflow_wrap {
        TextOverflowWrap::Auto => default_overflow,
        TextOverflowWrap::Normal => ParleyOverflowWrap::Normal,
        TextOverflowWrap::Anywhere => ParleyOverflowWrap::Anywhere,
        TextOverflowWrap::BreakWord => ParleyOverflowWrap::BreakWord,
    };
    builder.push_default(StyleProperty::TextWrapMode(mode));
    builder.push_default(StyleProperty::WordBreak(word_break));
    builder.push_default(StyleProperty::OverflowWrap(overflow));
}

fn push_span(
    builder: &mut parley::RangedBuilder<'_, ShapeBrush>,
    format: &TextFormat,
    metadata: usize,
    range: std::ops::Range<usize>,
) {
    builder.push(
        StyleProperty::FontFamily(family_source(format)),
        range.clone(),
    );
    builder.push(StyleProperty::FontSize(format.size), range.clone());
    builder.push(
        StyleProperty::FontWeight(FontWeight::new(f32::from(format.weight))),
        range.clone(),
    );
    builder.push(
        StyleProperty::FontWidth(FontWidth::from_percentage(format.stretch.percent())),
        range.clone(),
    );
    builder.push(
        StyleProperty::FontStyle(parley_style(format.style)),
        range.clone(),
    );
    builder.push(
        StyleProperty::LineHeight(line_height(format)),
        range.clone(),
    );
    builder.push(
        StyleProperty::LetterSpacing(format.letter_spacing),
        range.clone(),
    );
    builder.push(
        StyleProperty::WordSpacing(format.word_spacing),
        range.clone(),
    );
    builder.push(
        StyleProperty::FontVariations(font_variations(format)),
        range.clone(),
    );
    builder.push(
        StyleProperty::FontFeatures(font_features(format)),
        range.clone(),
    );
    builder.push(StyleProperty::Brush(shape_brush(format, metadata)), range);
}

fn family_source(format: &TextFormat) -> FontFamily<'static> {
    let source = format
        .family
        .clone()
        .unwrap_or_else(|| "sans-serif".to_string());
    FontFamily::Source(Cow::Owned(source))
}

fn parley_style(style: FontStyle) -> ParleyStyle {
    match style {
        FontStyle::Normal => ParleyStyle::Normal,
        FontStyle::Italic => ParleyStyle::Italic,
        FontStyle::Oblique => ParleyStyle::Oblique(None),
    }
}

fn line_height(format: &TextFormat) -> LineHeight {
    match format.line_height {
        Some(value) => LineHeight::Absolute(value),
        None => LineHeight::FontSizeRelative(1.25),
    }
}

fn font_variations(format: &TextFormat) -> FontVariations<'static> {
    let list: Vec<ParleyVariation> = format
        .variations
        .iter()
        .map(|variation| ParleyVariation {
            tag: Tag::from_bytes(variation.tag()),
            value: variation.value(),
        })
        .collect();
    FontVariations::List(Cow::Owned(list))
}

fn font_features(format: &TextFormat) -> FontFeatures<'static> {
    let list: Vec<ParleyFeature> = format
        .features
        .iter()
        .map(|feature| ParleyFeature {
            tag: Tag::from_bytes(feature.tag),
            value: u16::try_from(feature.value).expect("OpenType feature values fit in 16 bits"),
        })
        .collect();
    FontFeatures::List(Cow::Owned(list))
}

fn shape_brush(format: &TextFormat, metadata: usize) -> ShapeBrush {
    ShapeBrush {
        metadata,
        color: format.color,
        decoration: format.decoration,
        decoration_color: format.decoration_color,
    }
}

fn alignment(value: TextAlign) -> Alignment {
    match value {
        TextAlign::Left => Alignment::Start,
        TextAlign::Center => Alignment::Center,
        TextAlign::Right => Alignment::End,
        TextAlign::Justify => Alignment::Justify,
    }
}

fn shape_with(
    font: &mut FontContext,
    layout_context: &mut LayoutContext<ShapeBrush>,
    spans: &[(&str, &TextFormat)],
    max_width: Option<f32>,
    max_lines: Option<u32>,
    overflow: TextOverflow,
) -> ShapedText {
    let transform = spans
        .first()
        .map_or(TextTransform::NONE, |(_, format)| format.transform);
    if transform.is_none() {
        return shape_with_display(font, layout_context, spans, max_width, max_lines, overflow);
    }
    let owned: Vec<(String, TextFormat)> = spans
        .iter()
        .map(|(text, format)| {
            let mut format = (*format).clone();
            format.transform = TextTransform::NONE;
            (transform_text(text, transform), format)
        })
        .collect();
    let borrowed: Vec<(&str, &TextFormat)> = owned
        .iter()
        .map(|(text, format)| (text.as_str(), format))
        .collect();
    shape_with_display(
        font,
        layout_context,
        &borrowed,
        max_width,
        max_lines,
        overflow,
    )
}

fn shape_with_display(
    font: &mut FontContext,
    layout_context: &mut LayoutContext<ShapeBrush>,
    spans: &[(&str, &TextFormat)],
    max_width: Option<f32>,
    max_lines: Option<u32>,
    overflow: TextOverflow,
) -> ShapedText {
    if spans.iter().all(|(text, _)| text.is_empty()) {
        return ShapedText {
            size: Size::ZERO,
            glyphs: Vec::new(),
            decorations: Vec::new(),
            lines: Vec::new(),
        };
    }
    let effective_lines = max_lines.or_else(|| {
        (overflow == TextOverflow::Ellipsis && spans[0].1.wrap == TextWrap::None).then_some(1)
    });
    let Some(max_lines) = effective_lines else {
        let wrapped = build_wrapped_layout(font, layout_context, spans, max_width);
        let layout = wrapped.layout;
        let mut shaped = convert_layout(&layout);
        if let Some(effective) = wrapped.fit_width {
            align_balanced_text(
                &mut shaped,
                &layout,
                spans[0].1,
                max_width.expect("balanced text has a maximum width"),
                effective,
            );
        }
        return shaped;
    };
    let full = build_layout(font, layout_context, spans, max_width);
    let overflows = full.len() > max_lines as usize
        || full
            .lines()
            .next_back()
            .is_some_and(|line| line.metrics().advance > max_width.unwrap_or(f32::INFINITY) + 0.01);
    if !overflows {
        return convert_layout(&full);
    }
    if overflow == TextOverflow::Clip {
        let layout = build_limited_layout(font, layout_context, spans, max_width, max_lines);
        return convert_layout(&layout);
    }
    let flat: String = spans.iter().map(|(text, _)| *text).collect();
    let upper = if full.len() > max_lines as usize {
        full.get(max_lines as usize)
            .map(|line| line.text_range().start)
            .unwrap_or(flat.len())
            .min(flat.len())
    } else {
        flat.len()
    };
    let boundaries: Vec<usize> = flat
        .as_str()
        .grapheme_indices(true)
        .map(|(index, _)| index)
        .chain(std::iter::once(flat.len()))
        .filter(|index| *index <= upper)
        .collect();
    let mut low = 0usize;
    let mut high = boundaries.len();
    let mut best: Option<Layout<ShapeBrush>> = None;
    while low < high {
        let middle = (low + high) / 2;
        let cutoff = boundaries[middle];
        let candidate = truncated_spans(spans, cutoff);
        let borrowed: Vec<(&str, &TextFormat)> = candidate
            .iter()
            .map(|(text, format)| (text.as_str(), format))
            .collect();
        let layout = build_layout(font, layout_context, &borrowed, max_width);
        let fits = layout.len() <= max_lines as usize
            && layout.lines().next_back().is_none_or(|line| {
                line.metrics().advance <= max_width.unwrap_or(f32::INFINITY) + 0.01
            });
        if fits {
            best = Some(layout);
            low = middle + 1;
        } else {
            high = middle;
        }
    }
    let layout = match best {
        Some(layout) => layout,
        None => {
            let candidate = truncated_spans(spans, 0);
            let borrowed: Vec<(&str, &TextFormat)> = candidate
                .iter()
                .map(|(text, format)| (text.as_str(), format))
                .collect();
            build_layout(font, layout_context, &borrowed, max_width)
        }
    };
    convert_layout(&layout)
}

fn truncated_spans(spans: &[(&str, &TextFormat)], cutoff: usize) -> Vec<(String, TextFormat)> {
    let mut cursor = 0usize;
    let mut ellipsis_format = spans.last().expect("truncated text has a span").1.clone();
    for (text, format) in spans {
        let start = cursor;
        let end = start + text.len();
        if cutoff <= end {
            ellipsis_format = (*format).clone();
            break;
        }
        cursor = end;
    }
    let mut result: Vec<(String, TextFormat)> = Vec::new();
    let mut cursor = 0usize;
    for (text, format) in spans {
        let start = cursor;
        let end = start + text.len();
        cursor = end;
        if cutoff <= start {
            break;
        }
        let cut = cutoff.min(end) - start;
        if cut == 0 {
            continue;
        }
        let piece = &text[..cut];
        if let Some((last_text, last_format)) = result.last_mut()
            && *last_format == **format
        {
            last_text.push_str(piece);
        } else {
            result.push((piece.to_string(), (*format).clone()));
        }
    }
    if let Some((last_text, last_format)) = result.last_mut()
        && *last_format == ellipsis_format
    {
        last_text.push('…');
    } else {
        result.push(("…".to_string(), ellipsis_format));
    }
    result
}

pub(crate) fn convert_layout(layout: &Layout<ShapeBrush>) -> ShapedText {
    let lines = crate::accessibility::collect_lines(layout);
    let mut glyphs = Vec::new();
    let mut decorations = Vec::new();
    for line in layout.lines() {
        for item in line.items() {
            let PositionedLayoutItem::GlyphRun(run) = item else {
                continue;
            };
            let brush = run.style().brush.clone();
            let font = run.run().font().clone();
            let coords: Arc<[i16]> = run
                .run()
                .normalized_coords()
                .iter()
                .map(|coord| coord.to_bits())
                .collect::<Vec<_>>()
                .into();
            let font_size = run.run().font_size();
            let synthesis = run.run().synthesis();
            let mut flags = 0;
            let mut skew = 0_i8;
            if let Some(degrees) = synthesis.skew() {
                flags |= FLAG_SKEW;
                skew = degrees.round() as i8;
            }
            if synthesis.embolden() {
                flags |= FLAG_EMBOLDEN;
            }
            let mut min_x = f32::INFINITY;
            let mut max_x = f32::NEG_INFINITY;
            let mut baseline = run.baseline();
            let mut first = true;
            for positioned in run.positioned_glyphs() {
                if first {
                    baseline = positioned.y;
                    first = false;
                }
                min_x = min_x.min(positioned.x);
                max_x = max_x.max(positioned.x + positioned.advance);
                glyphs.push(ShapedGlyph {
                    glyph_id: positioned.id,
                    x: positioned.x,
                    y: positioned.y,
                    advance: positioned.advance,
                    metadata: brush.metadata,
                    color: brush.color,
                    font: font.clone(),
                    font_size,
                    coords: coords.clone(),
                    flags,
                    skew,
                });
            }
            let width = max_x - min_x;
            if width > 0.0 && brush.decoration != TextDecoration::default() {
                let color = brush.decoration_color.or(brush.color);
                let ascent = run.span_metrics().ascent.max(font_size * 0.75);
                let thickness = (font_size * 0.06).max(1.0).ceil();
                let mut push = |rect: Rect| {
                    decorations.push(ShapedDecoration {
                        rect,
                        color,
                        metadata: brush.metadata,
                    });
                };
                let underline_y = baseline + (font_size * 0.08).max(1.0);
                match brush.decoration.underline {
                    UnderlineStyle::None => {}
                    UnderlineStyle::Single => {
                        push(Rect::new(min_x, underline_y, width, thickness));
                    }
                    UnderlineStyle::Double => {
                        push(Rect::new(min_x, underline_y, width, thickness));
                        push(Rect::new(
                            min_x,
                            underline_y + thickness * 2.0,
                            width,
                            thickness,
                        ));
                    }
                }
                if brush.decoration.strikethrough {
                    push(Rect::new(min_x, baseline - ascent * 0.35, width, thickness));
                }
                if brush.decoration.overline {
                    push(Rect::new(min_x, baseline - ascent, width, thickness));
                }
            }
        }
    }
    ShapedText {
        size: Size::new(layout.width(), layout.height()),
        glyphs,
        decorations,
        lines,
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
        assert!(shaped.glyphs.iter().all(|glyph| glyph.metadata < 2));
    }

    #[test]
    fn prewarms_parallel_batches_into_cache() {
        let mut engine = TextEngine::new();
        let base = format(18.0);
        let requests: Vec<ShapeRequest> = (0..6)
            .map(|index| ShapeRequest {
                spans: vec![(format!("parallel warm {index}"), base.clone())],
                max_width: Some(120.0 + index as f32),
                max_lines: None,
                overflow: TextOverflow::Clip,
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
    fn explicit_direction_controls_alignment_and_mixed_scripts_shape() {
        let mut engine = TextEngine::new();
        let base = TextFormat {
            size: 20.0,
            align: TextAlign::Left,
            ..TextFormat::default()
        };
        let ltr = TextFormat {
            direction: TextDirection::Ltr,
            ..base.clone()
        };
        let rtl = TextFormat {
            direction: TextDirection::Rtl,
            ..base.clone()
        };
        let left = engine.shape("abc", &ltr, Some(200.0));
        let right = engine.shape("abc", &rtl, Some(200.0));
        let min_x = |shaped: &ShapedText| {
            shaped
                .glyphs
                .iter()
                .map(|glyph| glyph.x)
                .fold(f32::INFINITY, f32::min)
        };
        assert!(min_x(&left) < 1.0);
        assert!(min_x(&right) > 100.0);
        for text in ["abc مرحبا def", "שלום עולם 123", "नमस्ते दुनिया", "😀👍🏽"]
        {
            let shaped = engine.shape(text, &base, Some(120.0));
            assert!(!shaped.glyphs.is_empty(), "glyphs for {text:?}");
            assert!(shaped.size.width > 0.0, "width for {text:?}");
        }
        let fallback = TextFormat {
            family: Some("__spes_missing_font_family__".to_string()),
            ..base.clone()
        };
        let shaped = engine.shape("Hello مرحبا 你好 नमस्ते", &fallback, Some(180.0));
        assert!(!shaped.glyphs.is_empty());
        assert!(shaped.glyphs.iter().any(|glyph| glyph.glyph_id != 0));
        let listed = TextFormat {
            family: Some("\"__spes_missing_font_family__\", sans-serif".to_string()),
            ..base.clone()
        };
        let listed_shaped = engine.shape("Fallback text 你好", &listed, None);
        assert!(listed_shaped.glyphs.iter().any(|glyph| glyph.glyph_id != 0));
    }

    #[test]
    fn wraps_complex_scripts_at_dictionary_word_boundaries() {
        let mut engine = TextEngine::new();
        let format = TextFormat {
            size: 24.0,
            wrap: TextWrap::Word,
            ..TextFormat::default()
        };
        let word = "สวัสดี";
        let single = engine.shape(word, &format, None);
        let text = format!("{word}{word}{word}{word}");
        let max_width = single.size.width * 1.75;
        let layout = engine.build_layout(&[(&text, &format)], Some(max_width));
        assert!(
            layout.lines().count() >= 4,
            "Thai dictionary breaks keep words intact: {} lines",
            layout.lines().count()
        );
        let shaped = engine.shape(&text, &format, Some(max_width));
        let mut lines: HashMap<i32, (f32, f32)> = HashMap::new();
        for glyph in &shaped.glyphs {
            let entry = lines
                .entry((glyph.y * 4.0).round() as i32)
                .or_insert((f32::INFINITY, f32::NEG_INFINITY));
            entry.0 = entry.0.min(glyph.x);
            entry.1 = entry.1.max(glyph.x + glyph.advance);
        }
        assert!(lines.len() >= 4);
        for (min, max) in lines.values() {
            assert!(
                *max - *min <= max_width + 2.0,
                "line width {} exceeds {max_width}",
                max - min
            );
        }
        let cjk = "中文字符排版测试内容";
        let unwrapped = engine.shape(cjk, &format, None);
        let wrapped = engine.shape(cjk, &format, Some(72.0));
        assert!(unwrapped.size.width > 72.0);
        assert!(wrapped.size.width <= 74.0);
        assert!(wrapped.size.height > unwrapped.size.height);
        let devanagari = "क्षत्रिय संस्कृत";
        let unwrapped = engine.shape(devanagari, &format, None);
        let wrapped = engine.shape(devanagari, &format, Some(100.0));
        assert!(unwrapped.size.width > 100.0);
        assert!(wrapped.size.height > unwrapped.size.height);
        let khmer = engine.shape("ភាសាខ្មែរ", &format, Some(72.0));
        assert!(khmer.glyphs.len() > 1);
        assert!(khmer.size.width > 0.0);
    }

    #[test]
    fn variable_axes_accept_custom_tags_and_standard_coordinates() {
        let mut engine = TextEngine::new();
        let base = format(24.0);
        let bold = TextFormat {
            variations: vec![
                FontVariation::new(*b"wght", 700.0),
                FontVariation::new(*b"opsz", 48.0),
                FontVariation::new(*b"GRAD", 50.0),
            ],
            ..base.clone()
        };
        let regular = engine.shape("Variable", &base, None);
        let heavy = engine.shape("Variable", &bold, None);
        assert!(regular.size.width > 0.0);
        assert!(heavy.size.width > 0.0);
    }

    #[test]
    fn limits_lines_and_appends_ellipsis_while_preserving_fit() {
        let mut engine = TextEngine::new();
        let format = TextFormat {
            size: 20.0,
            wrap: TextWrap::Word,
            ..TextFormat::default()
        };
        let text = "one two three four five six seven eight";
        let full = engine.shape(text, &format, Some(96.0));
        assert!(full.lines.len() > 2);
        let clipped = engine.shape_limited(text, &format, Some(96.0), Some(2), TextOverflow::Clip);
        assert_eq!(clipped.lines.len(), 2);
        assert!(clipped.size.height < full.size.height);
        assert!(clipped.glyphs.len() < full.glyphs.len());
        let ellipsis =
            engine.shape_limited(text, &format, Some(96.0), Some(2), TextOverflow::Ellipsis);
        assert_eq!(ellipsis.lines.len(), 2);
        assert!(ellipsis.size.width <= 96.5, "{}", ellipsis.size.width);
        assert!(ellipsis.glyphs.len() < full.glyphs.len());
        assert!(ellipsis.glyphs.len() > clipped.glyphs.len().saturating_sub(4));
        let nowrap = TextFormat {
            wrap: TextWrap::None,
            ..format.clone()
        };
        let single = engine.shape_limited(text, &nowrap, Some(96.0), None, TextOverflow::Ellipsis);
        assert_eq!(single.lines.len(), 1);
        assert!(single.size.width <= 96.5, "{}", single.size.width);
        let justify = TextFormat {
            align: TextAlign::Justify,
            ..format.clone()
        };
        let justified = engine.shape(text, &justify, Some(96.0));
        assert_eq!(justified.lines.len(), full.lines.len());
    }

    #[test]
    fn text_wrap_balance_and_pretty_improve_line_breaking() {
        fn width_list(shaped: &ShapedText) -> Vec<f32> {
            shaped
                .lines
                .iter()
                .map(|line| {
                    let first = line.clusters.first().expect("a line has clusters");
                    let last = line.clusters.last().expect("a line has clusters");
                    last.x + last.width - first.x
                })
                .collect()
        }
        let mut engine = TextEngine::new();
        let word = TextFormat {
            size: 20.0,
            wrap: TextWrap::Word,
            ..TextFormat::default()
        };
        let text = "one two three four five six";
        let measure = TextFormat {
            wrap: TextWrap::None,
            ..word.clone()
        };
        let limit = engine
            .shape("one two three four", &measure, None)
            .size
            .width
            + 0.5;
        let greedy = engine.shape(text, &word, Some(limit));
        let balance = TextFormat {
            wrap: TextWrap::Balance,
            ..word.clone()
        };
        let balanced = engine.shape(text, &balance, Some(limit));
        assert_eq!(balanced.lines.len(), greedy.lines.len());
        assert_eq!(balanced.lines.len(), 2);
        let widest = |shaped: &ShapedText| {
            shaped
                .lines
                .iter()
                .map(|line| {
                    let first = line.clusters.first().expect("a line has clusters");
                    let last = line.clusters.last().expect("a line has clusters");
                    last.x + last.width - first.x
                })
                .fold(0.0_f32, f32::max)
        };
        assert!(
            widest(&balanced) < widest(&greedy) - 1.0,
            "balanced {:?} greedy {:?}",
            width_list(&balanced),
            width_list(&greedy)
        );
        let long_text = "one two three four five six ".repeat(4);
        let six_lines = engine.shape(&long_text, &balance, Some(70.0));
        assert!(six_lines.lines.len() > 6);
        assert_eq!(
            six_lines.lines.len(),
            engine.shape(&long_text, &word, Some(70.0)).lines.len()
        );

        let orphan_text = "one two three four five six seven";
        let full = engine.shape(orphan_text, &measure, None);
        let orphan_limit = full.size.width - 1.0;
        let greedy = engine.shape(orphan_text, &word, Some(orphan_limit));
        assert_eq!(greedy.lines.len(), 2);
        let last_line_words = |shaped: &ShapedText| {
            let line = shaped.lines.last().expect("a layout has a line");
            orphan_text[line.range.clone()].split_whitespace().count()
        };
        assert_eq!(last_line_words(&greedy), 1);
        let pretty = TextFormat {
            wrap: TextWrap::Pretty,
            ..word.clone()
        };
        let prettied = engine.shape(orphan_text, &pretty, Some(orphan_limit));
        assert_eq!(prettied.lines.len(), 2);
        assert!(last_line_words(&prettied) >= 2);
    }

    #[test]
    fn applies_letter_and_word_spacing() {
        let mut engine = TextEngine::new();
        let plain = format(20.0);
        let spaced = TextFormat {
            letter_spacing: 3.0,
            ..plain.clone()
        };
        let base = engine.shape("Hello world", &plain, None);
        let letters = engine.shape("Hello world", &spaced, None);
        assert!(letters.size.width > base.size.width + 20.0);
        let words = TextFormat {
            word_spacing: 12.0,
            ..plain.clone()
        };
        let worded = engine.shape("Hello world", &words, None);
        assert!(worded.size.width > base.size.width + 8.0);
    }

    #[test]
    fn transforms_text_and_maps_editor_offsets() {
        use crate::TextEditor;

        let mut engine = TextEngine::new();
        let plain = format(20.0);
        let upper = TextFormat {
            transform: TextTransform::UPPERCASE,
            ..plain.clone()
        };
        let capitalize = TextFormat {
            transform: TextTransform::CAPITALIZE,
            ..plain.clone()
        };
        let base = engine.shape("hello", &plain, None);
        let shaped_upper = engine.shape("hello", &upper, None);
        assert_ne!(base.glyphs[0].glyph_id, shaped_upper.glyphs[0].glyph_id);
        let shaped_capital = engine.shape("hello world", &capitalize, None);
        let plain_words = engine.shape("hello world", &plain, None);
        assert_ne!(
            shaped_capital.glyphs[0].glyph_id,
            plain_words.glyphs[0].glyph_id
        );
        let plain_short = engine.shape("aß", &plain, None);
        let mut editor = TextEditor::new(&mut engine, "aß", &upper, Some(200.0));
        let layout = editor.layout(&mut engine, "aß", &upper, Some(200.0));
        assert!(layout.size.width > plain_short.size.width);
        assert_ne!(layout.glyphs[0].glyph_id, plain_short.glyphs[0].glyph_id);
        editor.set_selection_offsets(0, "aß".len());
        let layout = editor.layout(&mut engine, "aß", &upper, Some(200.0));
        assert!(!layout.selection.is_empty());
        editor.click(&mut engine, 199.0, layout.size.height * 0.5, 200.0);
        assert!(editor.selection_offsets().0 <= "aß".len());
        assert_eq!(editor.content(), "aß");
    }

    #[test]
    fn text_transform_full_width_and_small_kana_compose() {
        assert_eq!(transform_text("abc", TextTransform::UPPERCASE), "ABC");
        let width = TextTransform::from_tokens(&["uppercase", "full-width"]);
        assert_eq!(transform_text("abc 123", width), "ＡＢＣ　１２３");
        let kana = TextTransform::from_tokens(&["full-size-kana"]);
        assert_eq!(transform_text("ぁゃっァャッ", kana), "あやつアヤツ");
        let half = TextTransform::from_tokens(&["full-width", "full-size-kana"]);
        assert_eq!(transform_text("ｧｶｯ", half), "アカツ");
        let capitalize = TextTransform::from_tokens(&["capitalize", "full-width"]);
        assert_eq!(transform_text("hi there", capitalize), "Ｈｉ　Ｔｈｅｒｅ");
    }

    #[test]
    fn text_indent_and_wrapping_properties_affect_line_layout() {
        let mut engine = TextEngine::new();
        let base = TextFormat {
            size: 20.0,
            wrap: TextWrap::Word,
            ..TextFormat::default()
        };
        let indent = TextFormat {
            indent: TextIndent {
                amount: spes_geometry::LengthPercentage::Px(30.0),
                each_line: false,
                hanging: false,
            },
            ..base.clone()
        };
        let shaped = engine.shape("one two three four", &indent, Some(110.0));
        assert!(shaped.lines.len() >= 2);
        assert!(
            shaped.lines[0].clusters[0].x > 25.0,
            "first line indent {:?}",
            shaped.lines[0].x
        );
        let continuation = shaped.lines[1].clusters[0].x;
        assert!(
            continuation < 5.0,
            "continuation line starts at {continuation}"
        );
        let hanging = TextFormat {
            indent: TextIndent {
                amount: spes_geometry::LengthPercentage::Px(30.0),
                each_line: true,
                hanging: true,
            },
            ..base.clone()
        };
        let shaped = engine.shape(
            "one two three four five six\nseven eight",
            &hanging,
            Some(110.0),
        );
        assert!(shaped.lines.len() >= 3);
        let first_after_break = shaped.lines[1].clusters[0].x;
        assert!(
            first_after_break > 25.0,
            "hanging continuation line starts at {first_after_break}"
        );
        let last_line = shaped.lines.last().unwrap();
        assert!(
            last_line.clusters[0].x < 5.0,
            "hard break scope line starts at {}",
            last_line.clusters[0].x
        );
        let each_line = TextFormat {
            indent: TextIndent {
                amount: spes_geometry::LengthPercentage::Px(30.0),
                each_line: true,
                hanging: false,
            },
            ..base.clone()
        };
        let shaped = engine.shape(
            "one two three four five six\nseven",
            &each_line,
            Some(110.0),
        );
        assert!(
            shaped
                .lines
                .last()
                .is_some_and(|line| line.clusters[0].x > 25.0),
            "each-line indents hard break starts: {:?}",
            shaped
                .lines
                .iter()
                .map(|line| line.clusters[0].x)
                .collect::<Vec<_>>()
        );

        let nowrap_word = TextFormat {
            wrap: TextWrap::Word,
            overflow_wrap: TextOverflowWrap::Normal,
            ..base.clone()
        };
        let unbroken = engine.shape("supercalifragilistic", &nowrap_word, Some(80.0));
        assert_eq!(unbroken.lines.len(), 1);
        let wrapped_word = TextFormat {
            overflow_wrap: TextOverflowWrap::Anywhere,
            ..nowrap_word.clone()
        };
        let wrapped = engine.shape("supercalifragilistic", &wrapped_word, Some(80.0));
        assert!(wrapped.lines.len() > 1);
        let break_all = TextFormat {
            word_break: TextWordBreak::BreakAll,
            ..nowrap_word
        };
        let broken = engine.shape("supercalifragilistic", &break_all, Some(80.0));
        assert!(broken.lines.len() > 1);
    }
}
