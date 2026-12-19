use spes_color::{Color, ColorScheme};
use spes_data::{Expression, Path, Scope, Store, Value, path_dependencies, resolve_value};
use spes_geometry::{
    ClipPath, CornerShapes, Corners, Edges, LengthPercentage, PathData, Point, Rect,
    reference_box_rect,
};
use std::collections::BTreeMap;
use std::num::NonZeroU32;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Display {
    Flex,
    Grid,
    Block,
    None,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Direction {
    Row,
    Column,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Justify {
    Start,
    Center,
    End,
    Stretch,
    SpaceBetween,
    SpaceAround,
    SpaceEvenly,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Align {
    Start,
    Center,
    End,
    Stretch,
    Baseline,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum AlignSelf {
    Auto,
    Start,
    Center,
    End,
    Stretch,
    Baseline,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum AlignContent {
    Start,
    Center,
    End,
    Stretch,
    SpaceBetween,
    SpaceAround,
    SpaceEvenly,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum FlexWrap {
    NoWrap,
    Wrap,
    WrapReverse,
    Balance,
    BalanceReverse,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum GridAutoFlow {
    Row,
    Column,
    RowDense,
    ColumnDense,
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub enum GridTrackBreadth {
    Auto,
    MinContent,
    MaxContent,
    Length(f32),
    Percent(f32),
    Fraction(f32),
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum GridRepeat {
    Count(u16),
    AutoFill,
    AutoFit,
}

#[derive(Clone, Debug, PartialEq)]
pub enum GridTrack {
    Breadth(GridTrackBreadth),
    MinMax(GridTrackBreadth, GridTrackBreadth),
    Repeat {
        count: GridRepeat,
        tracks: Vec<GridTrack>,
    },
}

impl GridTrack {
    pub fn is_auto_repeat(&self) -> bool {
        matches!(
            self,
            Self::Repeat {
                count: GridRepeat::AutoFill | GridRepeat::AutoFit,
                ..
            }
        )
    }

    pub fn is_fixed_size(&self) -> bool {
        match self {
            Self::Breadth(GridTrackBreadth::Length(_) | GridTrackBreadth::Percent(_)) => true,
            Self::MinMax(minimum, maximum) => {
                matches!(
                    minimum,
                    GridTrackBreadth::Length(_) | GridTrackBreadth::Percent(_)
                ) || matches!(
                    maximum,
                    GridTrackBreadth::Length(_) | GridTrackBreadth::Percent(_)
                )
            }
            Self::Breadth(
                GridTrackBreadth::Auto
                | GridTrackBreadth::MinContent
                | GridTrackBreadth::MaxContent
                | GridTrackBreadth::Fraction(_),
            )
            | Self::Repeat { .. } => false,
        }
    }
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum GridPlacement {
    #[default]
    Auto,
    Line(i16),
    Span(u16),
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct GridAxisPlacement {
    pub start: GridPlacement,
    pub end: GridPlacement,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct GridTemplateArea {
    pub name: String,
    pub row_start: u16,
    pub row_end: u16,
    pub column_start: u16,
    pub column_end: u16,
}

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct GridTemplateAreas {
    pub areas: Vec<GridTemplateArea>,
    pub row_count: u16,
    pub column_count: u16,
}

impl GridTemplateAreas {
    pub fn is_empty(&self) -> bool {
        self.row_count == 0
    }
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub enum AnchorSide {
    Top,
    Right,
    Bottom,
    Left,
    Center,
    Start,
    End,
    Percent(f32),
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum AnchorSize {
    Width,
    Height,
    Inline,
    Block,
    SelfInline,
    SelfBlock,
}

impl AnchorSize {
    pub fn horizontal(self) -> bool {
        matches!(self, Self::Width | Self::Inline | Self::SelfInline)
    }
}

#[derive(Clone, Debug, PartialEq)]
pub struct AnchorFunction {
    pub anchor: Option<String>,
    pub side: AnchorSide,
    pub fallback: Option<LengthPercentage>,
}

#[derive(Clone, Debug, PartialEq)]
pub struct AnchorSizeFunction {
    pub anchor: Option<String>,
    pub size: Option<AnchorSize>,
    pub fallback: Option<LengthPercentage>,
}

#[derive(Clone, Debug, PartialEq)]
pub enum AnchorLength {
    Anchor(AnchorFunction),
    Size(AnchorSizeFunction),
}

impl AnchorLength {
    pub fn scaled(self, factor: f32) -> Self {
        let scale_fallback =
            |fallback: Option<LengthPercentage>| fallback.map(|value| value.scaled(factor));
        match self {
            Self::Anchor(function) => Self::Anchor(AnchorFunction {
                fallback: scale_fallback(function.fallback),
                ..function
            }),
            Self::Size(function) => Self::Size(AnchorSizeFunction {
                fallback: scale_fallback(function.fallback),
                ..function
            }),
        }
    }
}

#[derive(Clone, Debug, Default, PartialEq)]
pub struct LayoutAnchors {
    pub top: Option<AnchorLength>,
    pub right: Option<AnchorLength>,
    pub bottom: Option<AnchorLength>,
    pub left: Option<AnchorLength>,
    pub margin_top: Option<AnchorLength>,
    pub margin_right: Option<AnchorLength>,
    pub margin_bottom: Option<AnchorLength>,
    pub margin_left: Option<AnchorLength>,
    pub width: Option<AnchorSizeFunction>,
    pub height: Option<AnchorSizeFunction>,
    pub min_width: Option<AnchorSizeFunction>,
    pub max_width: Option<AnchorSizeFunction>,
    pub min_height: Option<AnchorSizeFunction>,
    pub max_height: Option<AnchorSizeFunction>,
}

impl LayoutAnchors {
    pub fn is_empty(&self) -> bool {
        self.top.is_none()
            && self.right.is_none()
            && self.bottom.is_none()
            && self.left.is_none()
            && self.margin_top.is_none()
            && self.margin_right.is_none()
            && self.margin_bottom.is_none()
            && self.margin_left.is_none()
            && self.width.is_none()
            && self.height.is_none()
            && self.min_width.is_none()
            && self.max_width.is_none()
            && self.min_height.is_none()
            && self.max_height.is_none()
    }

    pub fn scaled(&mut self, factor: f32) {
        for inset in [
            &mut self.top,
            &mut self.right,
            &mut self.bottom,
            &mut self.left,
            &mut self.margin_top,
            &mut self.margin_right,
            &mut self.margin_bottom,
            &mut self.margin_left,
        ] {
            if let Some(value) = inset.take() {
                *inset = Some(value.scaled(factor));
            }
        }
        for function in [
            &mut self.width,
            &mut self.height,
            &mut self.min_width,
            &mut self.max_width,
            &mut self.min_height,
            &mut self.max_height,
        ]
        .into_iter()
        .flatten()
        {
            function.fallback = function.fallback.map(|value| value.scaled(factor));
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Dimension {
    Auto,
    Length(f32),
    Percent(f32),
    MinContent,
    MaxContent,
    FitContent,
    FitContentPx(f32),
    FitContentPercent(f32),
    Stretch,
    Content,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct TextStyleMask {
    pub color: bool,
    pub size: bool,
    pub line_height: bool,
    pub family: bool,
    pub weight: bool,
    pub style: bool,
    pub stretch: bool,
    pub features: bool,
    pub variations: bool,
    pub decoration: bool,
    pub decoration_color: bool,
    pub align: bool,
    pub wrap: bool,
    pub direction: bool,
    pub letter_spacing: bool,
    pub word_spacing: bool,
    pub transform: bool,
    pub indent: bool,
    pub overflow_wrap: bool,
    pub word_break: bool,
    pub line_break: bool,
}

impl TextStyleMask {
    pub fn from_patch(patch: &StylePatch) -> Self {
        Self {
            color: patch.text_color.is_some(),
            size: patch.font_size.is_some(),
            line_height: patch.line_height.is_some(),
            family: patch.font_family.is_some(),
            weight: patch.font_weight.is_some(),
            style: patch.font_style.is_some(),
            stretch: patch.font_stretch.is_some(),
            features: patch.font_features.is_some(),
            variations: patch.font_variations.is_some(),
            decoration: patch.text_decoration.is_some(),
            decoration_color: patch.text_decoration_color.is_some(),
            align: patch.text_align.is_some(),
            wrap: patch.wrap.is_some(),
            direction: patch.text_direction.is_some(),
            letter_spacing: patch.letter_spacing.is_some(),
            word_spacing: patch.word_spacing.is_some(),
            transform: patch.text_transform.is_some(),
            indent: patch.text_indent.is_some(),
            overflow_wrap: patch.overflow_wrap.is_some(),
            word_break: patch.word_break.is_some(),
            line_break: patch.line_break.is_some(),
        }
    }

    pub fn explicit() -> Self {
        Self {
            color: true,
            size: true,
            line_height: true,
            family: true,
            weight: true,
            style: true,
            stretch: true,
            features: true,
            variations: true,
            decoration: true,
            decoration_color: true,
            align: true,
            wrap: true,
            direction: true,
            letter_spacing: true,
            word_spacing: true,
            transform: true,
            indent: true,
            overflow_wrap: true,
            word_break: true,
            line_break: true,
        }
    }

    pub fn apply(&self, target: &mut TextStyle, source: &TextStyle) {
        if self.color {
            target.color = source.color;
        }
        if self.size {
            target.size = source.size;
        }
        if self.line_height {
            target.line_height = source.line_height;
        }
        if self.family {
            target.family = source.family.clone();
        }
        if self.weight {
            target.weight = source.weight;
        }
        if self.style {
            target.style = source.style;
        }
        if self.stretch {
            target.stretch = source.stretch;
        }
        if self.features {
            target.features = source.features.clone();
        }
        if self.variations {
            target.variations = source.variations.clone();
        }
        if self.decoration {
            target.decoration = source.decoration;
        }
        if self.decoration_color {
            target.decoration_color = source.decoration_color;
        }
        if self.align {
            target.align = source.align;
        }
        if self.wrap {
            target.wrap = source.wrap;
        }
        if self.direction {
            target.direction = source.direction;
        }
        if self.letter_spacing {
            target.letter_spacing = source.letter_spacing;
        }
        if self.word_spacing {
            target.word_spacing = source.word_spacing;
        }
        if self.transform {
            target.transform = source.transform;
        }
        if self.indent {
            target.indent = source.indent;
        }
        if self.overflow_wrap {
            target.overflow_wrap = source.overflow_wrap;
        }
        if self.word_break {
            target.word_break = source.word_break;
        }
        if self.line_break {
            target.line_break = source.line_break;
        }
    }
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum Visibility {
    #[default]
    Visible,
    Hidden,
    Collapse,
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum PointerEvents {
    #[default]
    Auto,
    None,
}

#[derive(Clone, Debug, PartialEq)]
pub struct InheritedView {
    pub text: TextStyle,
    pub variables: BTreeMap<String, Value>,
    pub visibility: Visibility,
    pub pointer_events: PointerEvents,
}

#[derive(Clone, Debug, PartialEq)]
pub struct VariableBinding {
    pub name: String,
    pub binding: crate::node::Binding,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Position {
    Relative,
    Absolute,
    Fixed,
    Sticky,
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum BoxSizing {
    #[default]
    BorderBox,
    ContentBox,
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum FieldSizing {
    #[default]
    Fixed,
    Content,
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum Float {
    #[default]
    None,
    Left,
    Right,
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum Clear {
    #[default]
    None,
    Left,
    Right,
    Both,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Overflow {
    Visible,
    Hidden,
    Scroll,
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum OverscrollBehavior {
    #[default]
    Auto,
    Contain,
    None,
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum ScrollSnapAxis {
    #[default]
    None,
    X,
    Y,
    Both,
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum ScrollSnapStrictness {
    #[default]
    Proximity,
    Mandatory,
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct ScrollSnapType {
    pub axis: ScrollSnapAxis,
    pub strictness: ScrollSnapStrictness,
}

impl ScrollSnapType {
    pub fn snaps_x(self) -> bool {
        matches!(self.axis, ScrollSnapAxis::X | ScrollSnapAxis::Both)
    }

    pub fn snaps_y(self) -> bool {
        matches!(self.axis, ScrollSnapAxis::Y | ScrollSnapAxis::Both)
    }
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum SnapAlign {
    #[default]
    None,
    Start,
    Center,
    End,
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct ScrollSnapAlign {
    pub x: SnapAlign,
    pub y: SnapAlign,
}

impl ScrollSnapAlign {
    pub fn is_none(self) -> bool {
        self.x == SnapAlign::None && self.y == SnapAlign::None
    }
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub enum GradientDirection {
    Horizontal,
    Vertical,
    Angle(f32),
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub enum GradientKind {
    Linear(GradientDirection),
    Radial { center: [f32; 2], radius: f32 },
    Conic { center: [f32; 2], start_angle: f32 },
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct GradientStop {
    pub position: f32,
    pub color: Color,
}

#[derive(Clone, Debug, PartialEq)]
pub struct Gradient {
    pub stops: Vec<GradientStop>,
    pub kind: GradientKind,
    pub repeating: bool,
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum MaskMode {
    #[default]
    Alpha,
    Luminance,
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct BoxShadow {
    pub x: f32,
    pub y: f32,
    pub blur: f32,
    pub spread: f32,
    pub color: Color,
    pub inset: bool,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ImageFit {
    Fill,
    Contain,
    Cover,
}

#[derive(Clone, Debug, PartialEq)]
pub struct ImageBackground {
    pub source: String,
    pub fit: ImageFit,
    pub slice: Edges,
}

#[derive(Clone, Debug, PartialEq)]
pub enum BackgroundLayer {
    Solid(Color),
    Gradient(Gradient),
    Image(ImageBackground),
}

#[derive(Clone, Debug, Default, PartialEq)]
pub struct Background {
    layers: Vec<BackgroundLayer>,
}

impl Background {
    pub fn none() -> Self {
        Self { layers: Vec::new() }
    }

    pub fn solid(color: Color) -> Self {
        Self {
            layers: vec![BackgroundLayer::Solid(color)],
        }
    }

    pub fn gradient(gradient: Gradient) -> Self {
        Self {
            layers: vec![BackgroundLayer::Gradient(gradient)],
        }
    }

    pub fn image(image: ImageBackground) -> Self {
        Self {
            layers: vec![BackgroundLayer::Image(image)],
        }
    }

    pub fn from_layers(layers: Vec<BackgroundLayer>) -> Self {
        Self { layers }
    }

    pub fn layers(&self) -> &[BackgroundLayer] {
        &self.layers
    }

    pub fn layers_mut(&mut self) -> &mut [BackgroundLayer] {
        &mut self.layers
    }

    pub fn is_empty(&self) -> bool {
        self.layers.is_empty()
    }

    pub fn solid_color(&self) -> Option<Color> {
        match self.layers.as_slice() {
            [BackgroundLayer::Solid(color)] => Some(*color),
            _ => None,
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum TextAlign {
    Left,
    Center,
    Right,
    Justify,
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
pub enum OverflowWrap {
    #[default]
    Auto,
    Normal,
    Anywhere,
    BreakWord,
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash)]
pub enum WordBreak {
    #[default]
    Auto,
    Normal,
    BreakAll,
    KeepAll,
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash)]
pub enum LineBreak {
    #[default]
    Auto,
    Loose,
    Normal,
    Strict,
    Anywhere,
}

#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct TextIndent {
    pub amount: LengthPercentage,
    pub each_line: bool,
    pub hanging: bool,
}

impl TextIndent {
    pub const ZERO: Self = Self {
        amount: LengthPercentage::Px(0.0),
        each_line: false,
        hanging: false,
    };

    pub fn scaled(self, factor: f32) -> Self {
        Self {
            amount: self.amount.scaled(factor),
            ..self
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct PositionAreaAxis {
    pub start: u8,
    pub end: u8,
}

impl PositionAreaAxis {
    pub fn new(start: u8, end: u8) -> Self {
        assert!(
            start < end && end <= 3,
            "a position area track range lies within the three-track grid"
        );
        Self { start, end }
    }

    pub fn mirrored(self) -> Self {
        Self {
            start: 3 - self.end,
            end: 3 - self.start,
        }
    }

    pub fn center(self) -> bool {
        self.start == 1 && self.end == 2
    }

    pub fn span_all(self) -> bool {
        self.start == 0 && self.end == 3
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct PositionArea {
    pub columns: PositionAreaAxis,
    pub rows: PositionAreaAxis,
}

impl PositionArea {
    pub fn new(columns: PositionAreaAxis, rows: PositionAreaAxis) -> Self {
        Self { columns, rows }
    }

    pub fn transpose(self) -> Self {
        Self {
            columns: self.rows,
            rows: self.columns,
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum TryTactic {
    FlipBlock,
    FlipInline,
    FlipStart,
    FlipX,
    FlipY,
}

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct PositionTryTactic {
    pub operations: Vec<TryTactic>,
}

impl PositionTryTactic {
    pub fn is_empty(&self) -> bool {
        self.operations.is_empty()
    }

    pub fn apply(&self, mut area: PositionArea) -> PositionArea {
        for operation in &self.operations {
            match operation {
                TryTactic::FlipBlock | TryTactic::FlipY => {
                    area.rows = area.rows.mirrored();
                }
                TryTactic::FlipInline | TryTactic::FlipX => {
                    area.columns = area.columns.mirrored();
                }
                TryTactic::FlipStart => {
                    area = area.transpose();
                }
            }
        }
        area
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum PositionTryFallback {
    Area(PositionArea),
    Tactic(PositionTryTactic),
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum PositionTryOrder {
    #[default]
    Normal,
    MostWidth,
    MostHeight,
    MostInlineSize,
    MostBlockSize,
}

impl PositionTryOrder {
    pub fn horizontal(self) -> bool {
        matches!(self, Self::MostWidth | Self::MostInlineSize)
    }

    pub fn active(self) -> bool {
        self != Self::Normal
    }
}

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct AnchorScope {
    pub all: bool,
    pub names: Vec<String>,
}

impl AnchorScope {
    pub fn is_none(&self) -> bool {
        !self.all && self.names.is_empty()
    }

    pub fn matches(&self, name: &str) -> bool {
        self.all || self.names.iter().any(|scoped| scoped == name)
    }
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum TextOverflow {
    #[default]
    Clip,
    Ellipsis,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum TextDirection {
    Auto,
    Ltr,
    Rtl,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum TextWrap {
    None,
    Word,
    Glyph,
    WordOrGlyph,
    Balance,
    Pretty,
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum CursorStyle {
    #[default]
    Auto,
    Default,
    Pointer,
    Text,
    VerticalText,
    Crosshair,
    Cell,
    Wait,
    Progress,
    Help,
    Move,
    Grab,
    Grabbing,
    NotAllowed,
    NoDrop,
    Copy,
    Alias,
    ContextMenu,
    AllScroll,
    ZoomIn,
    ZoomOut,
    NResize,
    SResize,
    EResize,
    WResize,
    NeResize,
    NwResize,
    SeResize,
    SwResize,
    EwResize,
    NsResize,
    NeswResize,
    NwseResize,
    ColResize,
    RowResize,
}

impl CursorStyle {
    pub fn parse(name: &str) -> Self {
        match name {
            "auto" => Self::Auto,
            "default" => Self::Default,
            "pointer" => Self::Pointer,
            "text" => Self::Text,
            "vertical_text" => Self::VerticalText,
            "crosshair" => Self::Crosshair,
            "cell" => Self::Cell,
            "wait" => Self::Wait,
            "progress" => Self::Progress,
            "help" => Self::Help,
            "move" => Self::Move,
            "grab" => Self::Grab,
            "grabbing" => Self::Grabbing,
            "not_allowed" => Self::NotAllowed,
            "no_drop" => Self::NoDrop,
            "copy" => Self::Copy,
            "alias" => Self::Alias,
            "context_menu" => Self::ContextMenu,
            "all_scroll" => Self::AllScroll,
            "zoom_in" => Self::ZoomIn,
            "zoom_out" => Self::ZoomOut,
            "n_resize" => Self::NResize,
            "s_resize" => Self::SResize,
            "e_resize" => Self::EResize,
            "w_resize" => Self::WResize,
            "ne_resize" => Self::NeResize,
            "nw_resize" => Self::NwResize,
            "se_resize" => Self::SeResize,
            "sw_resize" => Self::SwResize,
            "ew_resize" => Self::EwResize,
            "ns_resize" => Self::NsResize,
            "nesw_resize" => Self::NeswResize,
            "nwse_resize" => Self::NwseResize,
            "col_resize" => Self::ColResize,
            "row_resize" => Self::RowResize,
            other => panic!("unknown cursor style {other:?}"),
        }
    }
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct CursorHotspot {
    pub x: u16,
    pub y: u16,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Role {
    Generic,
    Group,
    Application,
    Window,
    Dialog,
    AlertDialog,
    Alert,
    Status,
    Tooltip,
    Button,
    Label,
    Paragraph,
    Heading,
    Image,
    Link,
    TextInput,
    MultilineTextInput,
    SearchInput,
    PasswordInput,
    List,
    ListItem,
    Checkbox,
    Radio,
    RadioGroup,
    Switch,
    Slider,
    SpinButton,
    Progress,
    Meter,
    Menu,
    MenuItem,
    MenuBar,
    Tab,
    TabList,
    TabPanel,
    Toolbar,
    Navigation,
    Form,
    ScrollView,
    Table,
    Row,
    Cell,
    ColumnHeader,
    RowHeader,
    Tree,
    TreeItem,
    ComboBox,
    Select,
    DateInput,
    TimeInput,
    DateTimeInput,
    ListBox,
    Option,
    Log,
    Timer,
}

impl Role {
    pub fn is_select(self) -> bool {
        self == Self::Select
    }

    pub fn is_link(self) -> bool {
        self == Self::Link
    }

    pub fn is_date_input(self) -> bool {
        self == Self::DateInput
    }

    pub fn is_time_input(self) -> bool {
        self == Self::TimeInput
    }

    pub fn is_datetime_input(self) -> bool {
        self == Self::DateTimeInput
    }

    pub fn is_temporal_input(self) -> bool {
        matches!(
            self,
            Self::DateInput | Self::TimeInput | Self::DateTimeInput
        )
    }

    pub fn is_text_input(self) -> bool {
        matches!(
            self,
            Self::TextInput | Self::MultilineTextInput | Self::SearchInput | Self::PasswordInput
        )
    }

    pub fn is_password(self) -> bool {
        self == Self::PasswordInput
    }

    pub fn is_toggle(self) -> bool {
        matches!(self, Self::Checkbox | Self::Radio | Self::Switch)
    }

    pub fn is_selectable(self) -> bool {
        matches!(
            self,
            Self::ListItem | Self::TreeItem | Self::Tab | Self::Row | Self::Cell
        )
    }

    pub fn is_header(self) -> bool {
        matches!(self, Self::ColumnHeader | Self::RowHeader)
    }

    pub fn is_range(self) -> bool {
        matches!(
            self,
            Self::Slider | Self::SpinButton | Self::Progress | Self::Meter | Self::ComboBox
        )
    }

    pub fn is_range_interactive(self) -> bool {
        matches!(self, Self::Slider | Self::SpinButton | Self::ComboBox)
    }

    pub fn is_field_control(self) -> bool {
        matches!(
            self,
            Self::TextInput
                | Self::MultilineTextInput
                | Self::SearchInput
                | Self::PasswordInput
                | Self::Select
                | Self::DateInput
                | Self::TimeInput
                | Self::DateTimeInput
                | Self::ComboBox
                | Self::SpinButton
        )
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum SortDirection {
    Ascending,
    Descending,
    Other,
}

impl SortDirection {
    pub fn parse(name: &str) -> Option<Self> {
        match name.trim().to_ascii_lowercase().as_str() {
            "ascending" | "asc" => Some(Self::Ascending),
            "descending" | "desc" => Some(Self::Descending),
            "other" => Some(Self::Other),
            "none" | "" => None,
            other => panic!("unknown sort direction {other:?}"),
        }
    }

    pub fn toggled(self) -> Self {
        match self {
            Self::Ascending => Self::Descending,
            Self::Descending | Self::Other => Self::Ascending,
        }
    }
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum LiveRegion {
    #[default]
    Off,
    Polite,
    Assertive,
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum BlendMode {
    #[default]
    Normal,
    Multiply,
    Screen,
    Overlay,
    Darken,
    Lighten,
    ColorDodge,
    ColorBurn,
    HardLight,
    SoftLight,
    Difference,
    Exclusion,
    Hue,
    Saturation,
    Color,
    Luminosity,
}

impl BlendMode {
    pub fn index(self) -> u32 {
        match self {
            Self::Normal => 0,
            Self::Multiply => 1,
            Self::Screen => 2,
            Self::Overlay => 3,
            Self::Darken => 4,
            Self::Lighten => 5,
            Self::ColorDodge => 6,
            Self::ColorBurn => 7,
            Self::HardLight => 8,
            Self::SoftLight => 9,
            Self::Difference => 10,
            Self::Exclusion => 11,
            Self::Hue => 12,
            Self::Saturation => 13,
            Self::Color => 14,
            Self::Luminosity => 15,
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct FilterMatrix {
    rows: [[f32; 4]; 3],
}

impl FilterMatrix {
    pub const IDENTITY: Self = Self {
        rows: [
            [1.0, 0.0, 0.0, 0.0],
            [0.0, 1.0, 0.0, 0.0],
            [0.0, 0.0, 1.0, 0.0],
        ],
    };

    pub const fn from_rows(rows: [[f32; 4]; 3]) -> Self {
        Self { rows }
    }

    pub fn rows(self) -> [[f32; 4]; 3] {
        self.rows
    }

    pub fn is_identity(self) -> bool {
        self == Self::IDENTITY
    }

    pub fn lerp(self, other: Self, t: f32) -> Self {
        let t = t.clamp(0.0, 1.0);
        let mut rows = [[0.0; 4]; 3];
        for (row, index) in rows.iter_mut().zip(0..3) {
            for (column, value) in row.iter_mut().enumerate() {
                *value = self.rows[index][column]
                    + (other.rows[index][column] - self.rows[index][column]) * t;
            }
        }
        Self { rows }
    }

    pub fn then(self, next: Self) -> Self {
        let mut rows = [[0.0; 4]; 3];
        for (index, row) in rows.iter_mut().enumerate() {
            for (coefficient, value) in row.iter_mut().take(3).enumerate() {
                *value = next.rows[index][0] * self.rows[0][coefficient]
                    + next.rows[index][1] * self.rows[1][coefficient]
                    + next.rows[index][2] * self.rows[2][coefficient];
            }
            row[3] = next.rows[index][0] * self.rows[0][3]
                + next.rows[index][1] * self.rows[1][3]
                + next.rows[index][2] * self.rows[2][3]
                + next.rows[index][3];
        }
        Self { rows }
    }
}

impl Default for FilterMatrix {
    fn default() -> Self {
        Self::IDENTITY
    }
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub enum StepPosition {
    JumpStart,
    JumpEnd,
    JumpNone,
    JumpBoth,
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Easing {
    Linear,
    EaseIn,
    EaseOut,
    EaseInOut,
    CubicBezier {
        x1: f32,
        y1: f32,
        x2: f32,
        y2: f32,
    },
    Steps {
        count: NonZeroU32,
        position: StepPosition,
    },
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Spring {
    pub stiffness: f32,
    pub damping: f32,
    pub mass: f32,
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct ViewTransitionSpec {
    pub duration_ms: f32,
    pub easing: Easing,
}

impl Default for ViewTransitionSpec {
    fn default() -> Self {
        Self {
            duration_ms: 250.0,
            easing: Easing::EaseInOut,
        }
    }
}

impl ViewTransitionSpec {
    pub fn new(duration_ms: f32, easing: Easing) -> Self {
        assert!(
            duration_ms.is_finite() && duration_ms > 0.0,
            "a view transition duration is positive and finite"
        );
        Self {
            duration_ms,
            easing,
        }
    }
}

#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub enum Transition {
    #[default]
    Instant,
    Tween {
        delay_ms: f32,
        duration_ms: f32,
        easing: Easing,
    },
    Spring {
        delay_ms: f32,
        spring: Spring,
    },
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum FontStyle {
    Normal,
    Italic,
    Oblique,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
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

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct FontFeature {
    pub tag: [u8; 4],
    pub value: u32,
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct FontVariation {
    pub tag: [u8; 4],
    pub value: f32,
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum UnderlineStyle {
    #[default]
    None,
    Single,
    Double,
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct TextDecoration {
    pub underline: UnderlineStyle,
    pub strikethrough: bool,
    pub overline: bool,
}

#[derive(Clone, Debug, PartialEq)]
pub struct TextStyle {
    pub color: Color,
    pub size: f32,
    pub line_height: Option<f32>,
    pub family: Option<String>,
    pub weight: u16,
    pub style: FontStyle,
    pub stretch: FontStretch,
    pub features: Vec<FontFeature>,
    pub variations: Vec<FontVariation>,
    pub decoration: TextDecoration,
    pub decoration_color: Option<Color>,
    pub align: TextAlign,
    pub wrap: TextWrap,
    pub direction: TextDirection,
    pub letter_spacing: f32,
    pub word_spacing: f32,
    pub max_lines: Option<u32>,
    pub overflow: TextOverflow,
    pub transform: TextTransform,
    pub indent: TextIndent,
    pub overflow_wrap: OverflowWrap,
    pub word_break: WordBreak,
    pub line_break: LineBreak,
}

impl Default for TextStyle {
    fn default() -> Self {
        Self {
            color: Color::BLACK,
            size: 16.0,
            line_height: None,
            family: None,
            weight: 400,
            style: FontStyle::Normal,
            stretch: FontStretch::Normal,
            features: Vec::new(),
            variations: Vec::new(),
            decoration: TextDecoration::default(),
            decoration_color: None,
            align: TextAlign::Left,
            wrap: TextWrap::WordOrGlyph,
            direction: TextDirection::Auto,
            letter_spacing: 0.0,
            word_spacing: 0.0,
            max_lines: None,
            overflow: TextOverflow::Clip,
            transform: TextTransform::NONE,
            indent: TextIndent::ZERO,
            overflow_wrap: OverflowWrap::Auto,
            word_break: WordBreak::Auto,
            line_break: LineBreak::Auto,
        }
    }
}

#[derive(Clone, Debug, Default, PartialEq)]
pub struct TextStylePatch {
    pub color: Option<Color>,
    pub size: Option<f32>,
    pub line_height: Option<f32>,
    pub family: Option<String>,
    pub weight: Option<u16>,
    pub style: Option<FontStyle>,
    pub stretch: Option<FontStretch>,
    pub features: Option<Vec<FontFeature>>,
    pub variations: Option<Vec<FontVariation>>,
    pub decoration: Option<TextDecoration>,
    pub decoration_color: Option<Color>,
    pub letter_spacing: Option<f32>,
    pub word_spacing: Option<f32>,
}

impl TextStylePatch {
    pub fn resolve_color_scheme(&mut self, scheme: ColorScheme) {
        self.color = self.color.map(|color| color.resolve(scheme));
        self.decoration_color = self.decoration_color.map(|color| color.resolve(scheme));
    }

    pub fn apply(&self, text: &mut TextStyle) {
        if let Some(value) = self.color {
            text.color = value;
        }
        if let Some(value) = self.size {
            text.size = value;
        }
        if let Some(value) = self.line_height {
            text.line_height = Some(value);
        }
        if let Some(value) = &self.family {
            text.family = Some(value.clone());
        }
        if let Some(value) = self.weight {
            text.weight = value;
        }
        if let Some(value) = self.style {
            text.style = value;
        }
        if let Some(value) = self.stretch {
            text.stretch = value;
        }
        if let Some(value) = &self.features {
            text.features = value.clone();
        }
        if let Some(value) = &self.variations {
            text.variations = value.clone();
        }
        if let Some(value) = self.decoration {
            text.decoration = value;
        }
        if let Some(value) = self.decoration_color {
            text.decoration_color = Some(value);
        }
        if let Some(value) = self.letter_spacing {
            text.letter_spacing = value;
        }
        if let Some(value) = self.word_spacing {
            text.word_spacing = value;
        }
    }

    pub fn apply_to_style(&self, style: &mut Style) {
        self.apply(&mut style.text);
    }

    pub fn is_empty(&self) -> bool {
        self.color.is_none()
            && self.size.is_none()
            && self.line_height.is_none()
            && self.family.is_none()
            && self.weight.is_none()
            && self.style.is_none()
            && self.stretch.is_none()
            && self.features.is_none()
            && self.variations.is_none()
            && self.decoration.is_none()
            && self.decoration_color.is_none()
            && self.letter_spacing.is_none()
            && self.word_spacing.is_none()
    }

    pub fn scale_zoom(&mut self, factor: f32) {
        self.size = self.size.map(|value| value * factor);
        self.line_height = self.line_height.map(|value| value * factor);
        self.letter_spacing = self.letter_spacing.map(|value| value * factor);
        self.word_spacing = self.word_spacing.map(|value| value * factor);
    }

    pub fn merge(&mut self, other: Self) {
        if let Some(value) = other.color {
            self.color = Some(value);
        }
        if let Some(value) = other.size {
            self.size = Some(value);
        }
        if let Some(value) = other.line_height {
            self.line_height = Some(value);
        }
        if let Some(value) = other.family {
            self.family = Some(value);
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
        if let Some(value) = other.features {
            self.features = Some(value);
        }
        if let Some(value) = other.variations {
            self.variations = Some(value);
        }
        if let Some(value) = other.decoration {
            self.decoration = Some(value);
        }
        if let Some(value) = other.decoration_color {
            self.decoration_color = Some(value);
        }
        if let Some(value) = other.letter_spacing {
            self.letter_spacing = Some(value);
        }
        if let Some(value) = other.word_spacing {
            self.word_spacing = Some(value);
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Insets {
    pub top: Dimension,
    pub right: Dimension,
    pub bottom: Dimension,
    pub left: Dimension,
}

impl Default for Insets {
    fn default() -> Self {
        Self {
            top: Dimension::Auto,
            right: Dimension::Auto,
            bottom: Dimension::Auto,
            left: Dimension::Auto,
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct BorderColors {
    pub top: Color,
    pub right: Color,
    pub bottom: Color,
    pub left: Color,
}

impl BorderColors {
    pub const fn all(color: Color) -> Self {
        Self {
            top: color,
            right: color,
            bottom: color,
            left: color,
        }
    }

    pub fn lerp(self, other: Self, t: f32) -> Self {
        let t = t.clamp(0.0, 1.0);
        Self {
            top: self.top.lerp(other.top, t),
            right: self.right.lerp(other.right, t),
            bottom: self.bottom.lerp(other.bottom, t),
            left: self.left.lerp(other.left, t),
        }
    }
}

impl From<Color> for BorderColors {
    fn from(color: Color) -> Self {
        Self::all(color)
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum BorderStyle {
    Solid,
    Dashed,
    Dotted,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct BorderStyles {
    pub top: BorderStyle,
    pub right: BorderStyle,
    pub bottom: BorderStyle,
    pub left: BorderStyle,
}

impl BorderStyles {
    pub const fn all(style: BorderStyle) -> Self {
        Self {
            top: style,
            right: style,
            bottom: style,
            left: style,
        }
    }

    pub fn lerp(self, other: Self, t: f32) -> Self {
        if t < 0.5 { self } else { other }
    }
}

impl Default for BorderStyles {
    fn default() -> Self {
        Self::all(BorderStyle::Solid)
    }
}

impl From<BorderStyle> for BorderStyles {
    fn from(style: BorderStyle) -> Self {
        Self::all(style)
    }
}

#[derive(Clone, Debug, PartialEq)]
pub struct Style {
    pub display: Display,
    pub direction: Direction,
    pub justify: Justify,
    pub align: Align,
    pub align_content: Option<AlignContent>,
    pub align_self: Option<AlignSelf>,
    pub justify_items: Option<Align>,
    pub justify_self: Option<AlignSelf>,
    pub flex_wrap: FlexWrap,
    pub flex_basis: Dimension,
    pub flex_line_count: u16,
    pub box_sizing: BoxSizing,
    pub field_sizing: FieldSizing,
    pub float: Float,
    pub clear: Clear,
    pub aspect_ratio: Option<f32>,
    pub gap: f32,
    pub row_gap: Option<f32>,
    pub column_gap: Option<f32>,
    pub grid_template_columns: Vec<GridTrack>,
    pub grid_template_rows: Vec<GridTrack>,
    pub grid_subgrid_columns: bool,
    pub grid_subgrid_rows: bool,
    pub grid_auto_columns: Vec<GridTrack>,
    pub grid_auto_rows: Vec<GridTrack>,
    pub grid_auto_flow: GridAutoFlow,
    pub grid_template_areas: GridTemplateAreas,
    pub grid_column: GridAxisPlacement,
    pub grid_row: GridAxisPlacement,
    pub grid_area: Option<String>,
    pub width: Dimension,
    pub height: Dimension,
    pub min_width: Dimension,
    pub max_width: Dimension,
    pub min_height: Dimension,
    pub max_height: Dimension,
    pub padding: Edges,
    pub margin: Edges,
    pub border_width: Edges,
    pub flex_grow: f32,
    pub flex_shrink: f32,
    pub order: i32,
    pub position: Position,
    pub visibility: Visibility,
    pub pointer_events: PointerEvents,
    pub variables: BTreeMap<String, Value>,
    pub inset: Insets,
    pub anchors: LayoutAnchors,
    pub anchor_names: Vec<String>,
    pub position_anchor: Option<String>,
    pub position_area: Option<PositionArea>,
    pub anchor_scope: AnchorScope,
    pub position_try_fallbacks: Vec<PositionTryFallback>,
    pub position_try_order: PositionTryOrder,
    pub z_index: Option<i32>,
    pub translate_x: f32,
    pub translate_y: f32,
    pub rotate: f32,
    pub scale_x: f32,
    pub scale_y: f32,
    pub skew_x: f32,
    pub skew_y: f32,
    pub transform_origin_x: Dimension,
    pub transform_origin_y: Dimension,
    pub overflow: Overflow,
    pub scroll_snap_type: ScrollSnapType,
    pub scroll_snap_align: ScrollSnapAlign,
    pub scroll_padding: Edges,
    pub scroll_margin: Edges,
    pub overscroll_behavior: OverscrollBehavior,
    pub background: Background,
    pub border_gradient: Option<Gradient>,
    pub path: Option<PathData>,
    pub clip_path: Option<ClipPath>,
    pub mask: Option<Gradient>,
    pub mask_mode: MaskMode,
    pub shadows: Vec<BoxShadow>,
    pub radius: Corners,
    pub corner_shape: CornerShapes,
    pub zoom: f32,
    pub border_color: BorderColors,
    pub border_style: BorderStyles,
    pub scrollbar_color: Color,
    pub text: TextStyle,
    pub opacity: f32,
    pub blur: f32,
    pub backdrop_blur: f32,
    pub filter: FilterMatrix,
    pub backdrop_filter: FilterMatrix,
    pub focus_ring_color: Color,
    pub focus_ring_width: f32,
    pub focus_ring_offset: f32,
    pub blend_mode: BlendMode,
    pub search_highlight_color: Color,
    pub search_highlight_current_color: Color,
    pub pointer: bool,
    pub cursor: CursorStyle,
    pub cursor_image: Option<String>,
    pub cursor_hotspot: CursorHotspot,
    pub view_transition_name: Option<String>,
}

impl Style {
    pub fn clip_radius(&self) -> Corners {
        let border = &self.border_width;
        Corners {
            top_left: (self.radius.top_left - border.top.max(border.left)).max(0.0),
            top_right: (self.radius.top_right - border.top.max(border.right)).max(0.0),
            bottom_right: (self.radius.bottom_right - border.bottom.max(border.right)).max(0.0),
            bottom_left: (self.radius.bottom_left - border.bottom.max(border.left)).max(0.0),
        }
    }

    pub fn shape_rect(&self, rect: Rect) -> Rect {
        match &self.path {
            Some(path) => {
                let bounds = path.bounds();
                Rect::new(
                    rect.origin.x + bounds.origin.x,
                    rect.origin.y + bounds.origin.y,
                    bounds.size.width,
                    bounds.size.height,
                )
            }
            None => rect,
        }
    }

    pub fn resolved_clip_path(&self, rect: Rect) -> Option<PathData> {
        self.clip_path.as_ref().map(|clip| {
            let reference = reference_box_rect(
                rect,
                clip.reference,
                self.border_width,
                self.padding,
                self.margin,
            );
            clip.resolve(rect, reference)
        })
    }

    pub fn visual_rect(&self, rect: Rect) -> Rect {
        let shape = self.shape_rect(rect);
        match self.resolved_clip_path(rect) {
            Some(path) => {
                let bounds = path.bounds();
                let clip = Rect::new(
                    rect.origin.x + bounds.origin.x,
                    rect.origin.y + bounds.origin.y,
                    bounds.size.width,
                    bounds.size.height,
                );
                shape.intersection(clip).unwrap_or(Rect::ZERO)
            }
            None => shape,
        }
    }

    pub fn contains_shape(&self, rect: Rect, point: Point) -> bool {
        match &self.path {
            Some(path) => {
                path.contains(Point::new(point.x - rect.origin.x, point.y - rect.origin.y))
            }
            None => rect.rounded_contains_with(point, self.radius, self.corner_shape),
        }
    }

    pub fn contains_clip_path(&self, rect: Rect, point: Point) -> bool {
        match self.resolved_clip_path(rect) {
            Some(path) => {
                path.contains(Point::new(point.x - rect.origin.x, point.y - rect.origin.y))
            }
            None => true,
        }
    }

    pub fn scale_zoom(&mut self, factor: f32) {
        if (factor - 1.0).abs() <= f32::EPSILON {
            return;
        }
        let scale_dimension = |dimension: Dimension| match dimension {
            Dimension::Length(length) => Dimension::Length(length * factor),
            Dimension::FitContentPx(limit) => Dimension::FitContentPx(limit * factor),
            other => other,
        };
        let scale_edges = |edges: Edges| {
            Edges::new(
                edges.top * factor,
                edges.right * factor,
                edges.bottom * factor,
                edges.left * factor,
            )
        };
        let scale_insets = |insets: Insets| Insets {
            top: scale_dimension(insets.top),
            right: scale_dimension(insets.right),
            bottom: scale_dimension(insets.bottom),
            left: scale_dimension(insets.left),
        };
        self.width = scale_dimension(self.width);
        self.height = scale_dimension(self.height);
        self.min_width = scale_dimension(self.min_width);
        self.max_width = scale_dimension(self.max_width);
        self.min_height = scale_dimension(self.min_height);
        self.max_height = scale_dimension(self.max_height);
        self.flex_basis = scale_dimension(self.flex_basis);
        self.gap *= factor;
        self.row_gap = self.row_gap.map(|value| value * factor);
        self.column_gap = self.column_gap.map(|value| value * factor);
        scale_tracks(&mut self.grid_template_columns, factor);
        scale_tracks(&mut self.grid_template_rows, factor);
        scale_tracks(&mut self.grid_auto_columns, factor);
        scale_tracks(&mut self.grid_auto_rows, factor);
        self.padding = scale_edges(self.padding);
        self.margin = scale_edges(self.margin);
        self.border_width = scale_edges(self.border_width);
        self.inset = scale_insets(self.inset);
        self.translate_x *= factor;
        self.translate_y *= factor;
        self.transform_origin_x = scale_dimension(self.transform_origin_x);
        self.transform_origin_y = scale_dimension(self.transform_origin_y);
        self.anchors.scaled(factor);
        self.text.indent = self.text.indent.scaled(factor);
        self.scroll_padding = scale_edges(self.scroll_padding);
        self.scroll_margin = scale_edges(self.scroll_margin);
        self.radius = Corners {
            top_left: self.radius.top_left * factor,
            top_right: self.radius.top_right * factor,
            bottom_right: self.radius.bottom_right * factor,
            bottom_left: self.radius.bottom_left * factor,
        };
        self.blur *= factor;
        self.backdrop_blur *= factor;
        self.focus_ring_width *= factor;
        self.focus_ring_offset *= factor;
        for shadow in &mut self.shadows {
            shadow.x *= factor;
            shadow.y *= factor;
            shadow.blur *= factor;
            shadow.spread *= factor;
        }
        for layer in self.background.layers_mut() {
            if let BackgroundLayer::Image(image) = layer {
                image.slice = scale_edges(image.slice);
            }
        }
        if let Some(path) = &mut self.path {
            *path = path.scaled(factor);
        }
        if let Some(clip_path) = &mut self.clip_path {
            *clip_path = clip_path.scaled(factor);
        }
        self.text.size *= factor;
        self.text.line_height = self.text.line_height.map(|value| value * factor);
        self.text.letter_spacing *= factor;
        self.text.word_spacing *= factor;
    }

    pub fn inherited_view(&self, effective_zoom: f32) -> InheritedView {
        assert!(
            effective_zoom.is_finite() && effective_zoom > 0.0,
            "an effective zoom factor is positive and finite"
        );
        let inverse = 1.0 / effective_zoom;
        let mut text = self.text.clone();
        text.size *= inverse;
        text.line_height = text.line_height.map(|value| value * inverse);
        text.letter_spacing *= inverse;
        text.word_spacing *= inverse;
        text.indent = text.indent.scaled(inverse);
        text.max_lines = None;
        text.overflow = TextOverflow::Clip;
        InheritedView {
            text,
            variables: self.variables.clone(),
            visibility: self.visibility,
            pointer_events: self.pointer_events,
        }
    }

    pub fn apply_inherited(&mut self, inherited: &InheritedView) {
        self.text = inherited.text.clone();
        self.variables = inherited.variables.clone();
        self.visibility = inherited.visibility;
        self.pointer_events = inherited.pointer_events;
    }

    pub fn resolve_color_scheme(&mut self, scheme: ColorScheme) {
        self.background.resolve_color_scheme(scheme);
        if let Some(gradient) = &mut self.border_gradient {
            gradient.resolve_color_scheme(scheme);
        }
        if let Some(gradient) = &mut self.mask {
            gradient.resolve_color_scheme(scheme);
        }
        for shadow in &mut self.shadows {
            shadow.color = shadow.color.resolve(scheme);
        }
        self.border_color = BorderColors {
            top: self.border_color.top.resolve(scheme),
            right: self.border_color.right.resolve(scheme),
            bottom: self.border_color.bottom.resolve(scheme),
            left: self.border_color.left.resolve(scheme),
        };
        self.scrollbar_color = self.scrollbar_color.resolve(scheme);
        self.text.color = self.text.color.resolve(scheme);
        self.text.decoration_color = self
            .text
            .decoration_color
            .map(|color| color.resolve(scheme));
        self.focus_ring_color = self.focus_ring_color.resolve(scheme);
        self.search_highlight_color = self.search_highlight_color.resolve(scheme);
        self.search_highlight_current_color = self.search_highlight_current_color.resolve(scheme);
    }
}

impl Background {
    pub fn resolve_color_scheme(&mut self, scheme: ColorScheme) {
        for layer in &mut self.layers {
            match layer {
                BackgroundLayer::Solid(color) => *color = color.resolve(scheme),
                BackgroundLayer::Gradient(gradient) => gradient.resolve_color_scheme(scheme),
                BackgroundLayer::Image(_) => {}
            }
        }
    }
}

impl Gradient {
    pub fn resolve_color_scheme(&mut self, scheme: ColorScheme) {
        for stop in &mut self.stops {
            stop.color = stop.color.resolve(scheme);
        }
    }
}

impl Default for Style {
    fn default() -> Self {
        Self {
            display: Display::Flex,
            direction: Direction::Row,
            justify: Justify::Start,
            align: Align::Stretch,
            align_content: None,
            align_self: None,
            justify_items: None,
            justify_self: None,
            flex_wrap: FlexWrap::NoWrap,
            flex_basis: Dimension::Auto,
            flex_line_count: 1,
            box_sizing: BoxSizing::BorderBox,
            field_sizing: FieldSizing::Fixed,
            float: Float::None,
            clear: Clear::None,
            aspect_ratio: None,
            gap: 0.0,
            row_gap: None,
            column_gap: None,
            grid_template_columns: Vec::new(),
            grid_template_rows: Vec::new(),
            grid_subgrid_columns: false,
            grid_subgrid_rows: false,
            grid_auto_columns: Vec::new(),
            grid_auto_rows: Vec::new(),
            grid_auto_flow: GridAutoFlow::Row,
            grid_template_areas: GridTemplateAreas::default(),
            grid_column: GridAxisPlacement::default(),
            grid_row: GridAxisPlacement::default(),
            grid_area: None,
            width: Dimension::Auto,
            height: Dimension::Auto,
            min_width: Dimension::Auto,
            max_width: Dimension::Auto,
            min_height: Dimension::Auto,
            max_height: Dimension::Auto,
            padding: Edges::ZERO,
            margin: Edges::ZERO,
            border_width: Edges::ZERO,
            flex_grow: 0.0,
            flex_shrink: 1.0,
            order: 0,
            position: Position::Relative,
            visibility: Visibility::Visible,
            pointer_events: PointerEvents::Auto,
            variables: BTreeMap::new(),
            inset: Insets::default(),
            anchors: LayoutAnchors::default(),
            anchor_names: Vec::new(),
            position_anchor: None,
            position_area: None,
            anchor_scope: AnchorScope::default(),
            position_try_fallbacks: Vec::new(),
            position_try_order: PositionTryOrder::Normal,
            z_index: None,
            translate_x: 0.0,
            translate_y: 0.0,
            rotate: 0.0,
            scale_x: 1.0,
            scale_y: 1.0,
            skew_x: 0.0,
            skew_y: 0.0,
            transform_origin_x: Dimension::Percent(50.0),
            transform_origin_y: Dimension::Percent(50.0),
            overflow: Overflow::Visible,
            scroll_snap_type: ScrollSnapType::default(),
            scroll_snap_align: ScrollSnapAlign::default(),
            scroll_padding: Edges::ZERO,
            scroll_margin: Edges::ZERO,
            overscroll_behavior: OverscrollBehavior::Auto,
            background: Background::none(),
            border_gradient: None,
            path: None,
            clip_path: None,
            mask: None,
            mask_mode: MaskMode::Alpha,
            shadows: Vec::new(),
            radius: Corners::ZERO,
            corner_shape: CornerShapes::default(),
            zoom: 1.0,
            border_color: BorderColors::all(Color::BLACK),
            border_style: BorderStyles::default(),
            scrollbar_color: Color::from_rgba8(128, 128, 128, 140),
            text: TextStyle::default(),
            opacity: 1.0,
            blur: 0.0,
            backdrop_blur: 0.0,
            filter: FilterMatrix::IDENTITY,
            backdrop_filter: FilterMatrix::IDENTITY,
            focus_ring_color: Color::from_rgba8(59, 130, 246, 255),
            focus_ring_width: 2.0,
            focus_ring_offset: 2.0,
            blend_mode: BlendMode::Normal,
            search_highlight_color: Color::from_rgba8(255, 214, 0, 90),
            search_highlight_current_color: Color::from_rgba8(255, 153, 0, 170),
            pointer: false,
            cursor: CursorStyle::Auto,
            cursor_image: None,
            cursor_hotspot: CursorHotspot::default(),
            view_transition_name: None,
        }
    }
}

#[derive(Clone, Debug, Default, PartialEq)]
pub struct StylePatch {
    pub display: Option<Display>,
    pub direction: Option<Direction>,
    pub justify: Option<Justify>,
    pub align: Option<Align>,
    pub align_content: Option<AlignContent>,
    pub align_self: Option<AlignSelf>,
    pub justify_items: Option<Align>,
    pub justify_self: Option<AlignSelf>,
    pub flex_wrap: Option<FlexWrap>,
    pub flex_basis: Option<Dimension>,
    pub flex_line_count: Option<u16>,
    pub box_sizing: Option<BoxSizing>,
    pub field_sizing: Option<FieldSizing>,
    pub float: Option<Float>,
    pub clear: Option<Clear>,
    pub aspect_ratio: Option<f32>,
    pub gap: Option<f32>,
    pub row_gap: Option<f32>,
    pub column_gap: Option<f32>,
    pub grid_template_columns: Option<Vec<GridTrack>>,
    pub grid_template_rows: Option<Vec<GridTrack>>,
    pub grid_subgrid_columns: Option<bool>,
    pub grid_subgrid_rows: Option<bool>,
    pub grid_auto_columns: Option<Vec<GridTrack>>,
    pub grid_auto_rows: Option<Vec<GridTrack>>,
    pub grid_auto_flow: Option<GridAutoFlow>,
    pub grid_template_areas: Option<GridTemplateAreas>,
    pub grid_column: Option<GridAxisPlacement>,
    pub grid_row: Option<GridAxisPlacement>,
    pub grid_area: Option<Option<String>>,
    pub width: Option<Dimension>,
    pub height: Option<Dimension>,
    pub min_width: Option<Dimension>,
    pub max_width: Option<Dimension>,
    pub min_height: Option<Dimension>,
    pub max_height: Option<Dimension>,
    pub padding: Option<Edges>,
    pub margin: Option<Edges>,
    pub border_width: Option<Edges>,
    pub border_color: Option<BorderColors>,
    pub border_style: Option<BorderStyles>,
    pub scrollbar_color: Option<Color>,
    pub flex_grow: Option<f32>,
    pub flex_shrink: Option<f32>,
    pub order: Option<i32>,
    pub position: Option<Position>,
    pub visibility: Option<Visibility>,
    pub pointer_events: Option<PointerEvents>,
    pub variables: Option<BTreeMap<String, Value>>,
    pub z_index: Option<i32>,
    pub inset_top: Option<Dimension>,
    pub inset_right: Option<Dimension>,
    pub inset_bottom: Option<Dimension>,
    pub inset_left: Option<Dimension>,
    pub anchor_top: Option<AnchorLength>,
    pub anchor_right: Option<AnchorLength>,
    pub anchor_bottom: Option<AnchorLength>,
    pub anchor_left: Option<AnchorLength>,
    pub anchor_margin_top: Option<Option<AnchorLength>>,
    pub anchor_margin_right: Option<Option<AnchorLength>>,
    pub anchor_margin_bottom: Option<Option<AnchorLength>>,
    pub anchor_margin_left: Option<Option<AnchorLength>>,
    pub anchor_width: Option<AnchorSizeFunction>,
    pub anchor_height: Option<AnchorSizeFunction>,
    pub anchor_min_width: Option<AnchorSizeFunction>,
    pub anchor_max_width: Option<AnchorSizeFunction>,
    pub anchor_min_height: Option<AnchorSizeFunction>,
    pub anchor_max_height: Option<AnchorSizeFunction>,
    pub anchor_names: Option<Vec<String>>,
    pub position_anchor: Option<Option<String>>,
    pub position_area: Option<Option<PositionArea>>,
    pub anchor_scope: Option<AnchorScope>,
    pub position_try_fallbacks: Option<Vec<PositionTryFallback>>,
    pub position_try_order: Option<PositionTryOrder>,
    pub text_indent: Option<TextIndent>,
    pub overflow_wrap: Option<OverflowWrap>,
    pub word_break: Option<WordBreak>,
    pub line_break: Option<LineBreak>,
    pub translate_x: Option<f32>,
    pub translate_y: Option<f32>,
    pub rotate: Option<f32>,
    pub scale_x: Option<f32>,
    pub scale_y: Option<f32>,
    pub skew_x: Option<f32>,
    pub skew_y: Option<f32>,
    pub transform_origin_x: Option<Dimension>,
    pub transform_origin_y: Option<Dimension>,
    pub overflow: Option<Overflow>,
    pub scroll_snap_type: Option<ScrollSnapType>,
    pub scroll_snap_align: Option<ScrollSnapAlign>,
    pub scroll_padding: Option<Edges>,
    pub scroll_margin: Option<Edges>,
    pub overscroll_behavior: Option<OverscrollBehavior>,
    pub background: Option<Background>,
    pub border_gradient: Option<Option<Gradient>>,
    pub path: Option<Option<PathData>>,
    pub clip_path: Option<Option<ClipPath>>,
    pub mask: Option<Option<Gradient>>,
    pub mask_mode: Option<MaskMode>,
    pub shadows: Option<Vec<BoxShadow>>,
    pub radius: Option<Corners>,
    pub corner_shape: Option<CornerShapes>,
    pub zoom: Option<f32>,
    pub opacity: Option<f32>,
    pub blur: Option<f32>,
    pub backdrop_blur: Option<f32>,
    pub filter: Option<FilterMatrix>,
    pub backdrop_filter: Option<FilterMatrix>,
    pub focus_ring_color: Option<Color>,
    pub focus_ring_width: Option<f32>,
    pub focus_ring_offset: Option<f32>,
    pub blend_mode: Option<BlendMode>,
    pub search_highlight_color: Option<Color>,
    pub search_highlight_current_color: Option<Color>,
    pub pointer: Option<bool>,
    pub cursor: Option<CursorStyle>,
    pub cursor_image: Option<Option<String>>,
    pub cursor_hotspot_x: Option<u16>,
    pub cursor_hotspot_y: Option<u16>,
    pub view_transition_name: Option<Option<String>>,
    pub text_color: Option<Color>,
    pub font_size: Option<f32>,
    pub line_height: Option<f32>,
    pub font_family: Option<String>,
    pub font_weight: Option<u16>,
    pub text_align: Option<TextAlign>,
    pub wrap: Option<TextWrap>,
    pub font_style: Option<FontStyle>,
    pub font_stretch: Option<FontStretch>,
    pub font_features: Option<Vec<FontFeature>>,
    pub font_variations: Option<Vec<FontVariation>>,
    pub text_decoration: Option<TextDecoration>,
    pub text_decoration_color: Option<Color>,
    pub text_direction: Option<TextDirection>,
    pub letter_spacing: Option<f32>,
    pub word_spacing: Option<f32>,
    pub max_lines: Option<Option<u32>>,
    pub text_overflow: Option<TextOverflow>,
    pub text_transform: Option<TextTransform>,
}

impl StylePatch {
    pub fn apply(&self, style: &mut Style) {
        if let Some(value) = self.display {
            style.display = value;
        }
        if let Some(value) = self.direction {
            style.direction = value;
        }
        if let Some(value) = self.justify {
            style.justify = value;
        }
        if let Some(value) = self.align {
            style.align = value;
        }
        if let Some(value) = self.align_content {
            style.align_content = Some(value);
        }
        if let Some(value) = self.align_self {
            style.align_self = Some(value);
        }
        if let Some(value) = self.justify_items {
            style.justify_items = Some(value);
        }
        if let Some(value) = self.justify_self {
            style.justify_self = Some(value);
        }
        if let Some(value) = self.flex_wrap {
            style.flex_wrap = value;
        }
        if let Some(value) = self.flex_basis {
            style.flex_basis = value;
        }
        if let Some(value) = self.flex_line_count {
            style.flex_line_count = value;
        }
        if let Some(value) = self.box_sizing {
            style.box_sizing = value;
        }
        if let Some(value) = self.field_sizing {
            style.field_sizing = value;
        }
        if let Some(value) = self.float {
            style.float = value;
        }
        if let Some(value) = self.clear {
            style.clear = value;
        }
        if let Some(value) = self.aspect_ratio {
            style.aspect_ratio = Some(value);
        }
        if let Some(value) = self.gap {
            style.gap = value;
        }
        if let Some(value) = self.row_gap {
            style.row_gap = Some(value);
        }
        if let Some(value) = self.column_gap {
            style.column_gap = Some(value);
        }
        if let Some(value) = &self.grid_template_columns {
            style.grid_template_columns = value.clone();
        }
        if let Some(value) = &self.grid_template_rows {
            style.grid_template_rows = value.clone();
        }
        if let Some(value) = self.grid_subgrid_columns {
            style.grid_subgrid_columns = value;
        }
        if let Some(value) = self.grid_subgrid_rows {
            style.grid_subgrid_rows = value;
        }
        if let Some(value) = &self.grid_auto_columns {
            style.grid_auto_columns = value.clone();
        }
        if let Some(value) = &self.grid_auto_rows {
            style.grid_auto_rows = value.clone();
        }
        if let Some(value) = self.grid_auto_flow {
            style.grid_auto_flow = value;
        }
        if let Some(value) = &self.grid_template_areas {
            style.grid_template_areas = value.clone();
        }
        if let Some(value) = self.grid_column {
            style.grid_column = value;
        }
        if let Some(value) = self.grid_row {
            style.grid_row = value;
        }
        if let Some(value) = &self.grid_area {
            style.grid_area = value.clone();
        }
        if let Some(value) = self.width {
            style.width = value;
            style.anchors.width = None;
        }
        if let Some(value) = self.height {
            style.height = value;
            style.anchors.height = None;
        }
        if let Some(value) = self.min_width {
            style.min_width = value;
            style.anchors.min_width = None;
        }
        if let Some(value) = self.max_width {
            style.max_width = value;
            style.anchors.max_width = None;
        }
        if let Some(value) = self.min_height {
            style.min_height = value;
            style.anchors.min_height = None;
        }
        if let Some(value) = self.max_height {
            style.max_height = value;
            style.anchors.max_height = None;
        }
        if let Some(value) = self.padding {
            style.padding = value;
        }
        if let Some(value) = self.margin {
            style.margin = value;
        }
        if let Some(value) = self.border_width {
            style.border_width = value;
        }
        if let Some(value) = self.border_color {
            style.border_color = value;
        }
        if let Some(value) = self.border_style {
            style.border_style = value;
        }
        if let Some(value) = self.scrollbar_color {
            style.scrollbar_color = value;
        }
        if let Some(value) = self.flex_grow {
            style.flex_grow = value;
        }
        if let Some(value) = self.flex_shrink {
            style.flex_shrink = value;
        }
        if let Some(value) = self.order {
            style.order = value;
        }
        if let Some(value) = self.position {
            style.position = value;
        }
        if let Some(value) = self.visibility {
            style.visibility = value;
        }
        if let Some(value) = self.pointer_events {
            style.pointer_events = value;
        }
        if let Some(value) = self.z_index {
            style.z_index = Some(value);
        }
        if let Some(value) = self.inset_top {
            style.inset.top = value;
            style.anchors.top = None;
        }
        if let Some(value) = self.inset_right {
            style.inset.right = value;
            style.anchors.right = None;
        }
        if let Some(value) = self.inset_bottom {
            style.inset.bottom = value;
            style.anchors.bottom = None;
        }
        if let Some(value) = self.inset_left {
            style.inset.left = value;
            style.anchors.left = None;
        }
        if let Some(value) = &self.anchor_top {
            style.anchors.top = Some(value.clone());
        }
        if let Some(value) = &self.anchor_right {
            style.anchors.right = Some(value.clone());
        }
        if let Some(value) = &self.anchor_bottom {
            style.anchors.bottom = Some(value.clone());
        }
        if let Some(value) = &self.anchor_left {
            style.anchors.left = Some(value.clone());
        }
        if let Some(value) = &self.anchor_width {
            style.anchors.width = Some(value.clone());
        }
        if let Some(value) = &self.anchor_height {
            style.anchors.height = Some(value.clone());
        }
        if let Some(value) = &self.anchor_min_width {
            style.anchors.min_width = Some(value.clone());
        }
        if let Some(value) = &self.anchor_max_width {
            style.anchors.max_width = Some(value.clone());
        }
        if let Some(value) = &self.anchor_min_height {
            style.anchors.min_height = Some(value.clone());
        }
        if let Some(value) = &self.anchor_max_height {
            style.anchors.max_height = Some(value.clone());
        }
        if let Some(value) = &self.anchor_names {
            style.anchor_names = value.clone();
        }
        if let Some(value) = &self.position_anchor {
            style.position_anchor = value.clone();
        }
        if let Some(value) = &self.position_area {
            style.position_area = *value;
        }
        if let Some(value) = &self.anchor_scope {
            style.anchor_scope = value.clone();
        }
        if let Some(value) = &self.position_try_fallbacks {
            style.position_try_fallbacks = value.clone();
        }
        if let Some(value) = self.position_try_order {
            style.position_try_order = value;
        }
        if let Some(value) = &self.anchor_margin_top {
            style.anchors.margin_top = value.clone();
        }
        if let Some(value) = &self.anchor_margin_right {
            style.anchors.margin_right = value.clone();
        }
        if let Some(value) = &self.anchor_margin_bottom {
            style.anchors.margin_bottom = value.clone();
        }
        if let Some(value) = &self.anchor_margin_left {
            style.anchors.margin_left = value.clone();
        }
        if let Some(value) = self.translate_x {
            style.translate_x = value;
        }
        if let Some(value) = self.translate_y {
            style.translate_y = value;
        }
        if let Some(value) = self.rotate {
            style.rotate = value;
        }
        if let Some(value) = self.scale_x {
            style.scale_x = value;
        }
        if let Some(value) = self.scale_y {
            style.scale_y = value;
        }
        if let Some(value) = self.skew_x {
            style.skew_x = value;
        }
        if let Some(value) = self.skew_y {
            style.skew_y = value;
        }
        if let Some(value) = self.transform_origin_x {
            style.transform_origin_x = value;
        }
        if let Some(value) = self.transform_origin_y {
            style.transform_origin_y = value;
        }
        if let Some(value) = self.overflow {
            style.overflow = value;
        }
        if let Some(value) = self.scroll_snap_type {
            style.scroll_snap_type = value;
        }
        if let Some(value) = self.scroll_snap_align {
            style.scroll_snap_align = value;
        }
        if let Some(value) = self.scroll_padding {
            style.scroll_padding = value;
        }
        if let Some(value) = self.scroll_margin {
            style.scroll_margin = value;
        }
        if let Some(value) = self.overscroll_behavior {
            style.overscroll_behavior = value;
        }
        if let Some(value) = &self.background {
            style.background = value.clone();
        }
        if let Some(value) = &self.border_gradient {
            style.border_gradient = value.clone();
        }
        if let Some(value) = &self.path {
            style.path = value.clone();
        }
        if let Some(value) = &self.clip_path {
            style.clip_path = value.clone();
        }
        if let Some(value) = &self.mask {
            style.mask = value.clone();
        }
        if let Some(value) = self.mask_mode {
            style.mask_mode = value;
        }
        if let Some(value) = &self.shadows {
            style.shadows = value.clone();
        }
        if let Some(value) = self.radius {
            style.radius = value;
        }
        if let Some(value) = self.corner_shape {
            style.corner_shape = value;
        }
        if let Some(value) = self.zoom {
            style.zoom = value;
        }
        if let Some(value) = self.opacity {
            style.opacity = value;
        }
        if let Some(value) = self.blur {
            style.blur = value;
        }
        if let Some(value) = self.backdrop_blur {
            style.backdrop_blur = value;
        }
        if let Some(value) = self.filter {
            style.filter = value;
        }
        if let Some(value) = self.backdrop_filter {
            style.backdrop_filter = value;
        }
        if let Some(value) = self.focus_ring_color {
            style.focus_ring_color = value;
        }
        if let Some(value) = self.focus_ring_width {
            style.focus_ring_width = value;
        }
        if let Some(value) = self.focus_ring_offset {
            style.focus_ring_offset = value;
        }
        if let Some(value) = self.blend_mode {
            style.blend_mode = value;
        }
        if let Some(value) = self.search_highlight_color {
            style.search_highlight_color = value;
        }
        if let Some(value) = self.search_highlight_current_color {
            style.search_highlight_current_color = value;
        }
        if let Some(value) = self.pointer {
            style.pointer = value;
        }
        if let Some(value) = self.cursor {
            style.cursor = value;
        }
        if let Some(value) = &self.cursor_image {
            style.cursor_image = value.clone();
        }
        if let Some(value) = self.cursor_hotspot_x {
            style.cursor_hotspot.x = value;
        }
        if let Some(value) = self.cursor_hotspot_y {
            style.cursor_hotspot.y = value;
        }
        if let Some(value) = &self.view_transition_name {
            style.view_transition_name = value.clone();
        }
        if let Some(value) = self.text_color {
            style.text.color = value;
        }
        if let Some(value) = self.font_size {
            style.text.size = value;
        }
        if let Some(value) = self.line_height {
            style.text.line_height = Some(value);
        }
        if let Some(value) = &self.font_family {
            style.text.family = Some(value.clone());
        }
        if let Some(value) = self.font_weight {
            style.text.weight = value;
        }
        if let Some(value) = self.text_align {
            style.text.align = value;
        }
        if let Some(value) = self.wrap {
            style.text.wrap = value;
        }
        if let Some(value) = self.font_style {
            style.text.style = value;
        }
        if let Some(value) = self.font_stretch {
            style.text.stretch = value;
        }
        if let Some(value) = &self.font_features {
            style.text.features = value.clone();
        }
        if let Some(value) = &self.font_variations {
            style.text.variations = value.clone();
        }
        if let Some(value) = self.text_decoration {
            style.text.decoration = value;
        }
        if let Some(value) = self.text_decoration_color {
            style.text.decoration_color = Some(value);
        }
        if let Some(value) = self.text_direction {
            style.text.direction = value;
        }
        if let Some(value) = self.letter_spacing {
            style.text.letter_spacing = value;
        }
        if let Some(value) = self.word_spacing {
            style.text.word_spacing = value;
        }
        if let Some(value) = self.max_lines {
            style.text.max_lines = value;
        }
        if let Some(value) = self.text_overflow {
            style.text.overflow = value;
        }
        if let Some(value) = self.text_transform {
            style.text.transform = value;
        }
        if let Some(value) = self.text_indent {
            style.text.indent = value;
        }
        if let Some(value) = self.overflow_wrap {
            style.text.overflow_wrap = value;
        }
        if let Some(value) = self.word_break {
            style.text.word_break = value;
        }
        if let Some(value) = self.line_break {
            style.text.line_break = value;
        }
    }

    pub fn text_patch(&self) -> TextStylePatch {
        TextStylePatch {
            color: self.text_color,
            size: self.font_size,
            line_height: self.line_height,
            family: self.font_family.clone(),
            weight: self.font_weight,
            style: self.font_style,
            stretch: self.font_stretch,
            features: self.font_features.clone(),
            variations: self.font_variations.clone(),
            decoration: self.text_decoration,
            decoration_color: self.text_decoration_color,
            letter_spacing: self.letter_spacing,
            word_spacing: self.word_spacing,
        }
    }
}

#[derive(Clone, Debug, PartialEq)]
pub enum StyleBinding {
    Path {
        property: &'static str,
        path: Path,
        scoped: bool,
    },
    Expression {
        property: &'static str,
        expression: Expression,
    },
    Value {
        property: &'static str,
        value: Value,
    },
}

impl StyleBinding {
    pub fn property(&self) -> &'static str {
        match self {
            Self::Path { property, .. }
            | Self::Expression { property, .. }
            | Self::Value { property, .. } => property,
        }
    }

    pub fn resolve(
        &self,
        store: &Store,
        scope: Option<&Scope>,
        variables: &BTreeMap<String, Value>,
    ) -> Value {
        match self {
            Self::Path { path, scoped, .. } => {
                if *scoped {
                    resolve_value(store, path, scope).into_owned()
                } else {
                    store.expect(path).clone()
                }
            }
            Self::Expression { expression, .. } => expression.evaluate(store, scope),
            Self::Value { value, .. } => {
                crate::parse::resolve_variable_value(store, variables, value.clone())
            }
        }
    }

    pub fn dependencies(&self, scope: Option<&Scope>) -> Vec<Path> {
        match self {
            Self::Path { path, scoped, .. } => {
                if *scoped {
                    path_dependencies(path, scope)
                } else {
                    vec![path.clone()]
                }
            }
            Self::Expression { expression, .. } => expression.dependencies_scoped(scope),
            Self::Value { value, .. } => value_theme_dependencies(value),
        }
    }
}

pub fn value_theme_dependencies(value: &Value) -> Vec<Path> {
    match value {
        Value::Text(text) => theme_token_dependencies(text),
        Value::List(items) => items.iter().flat_map(value_theme_dependencies).collect(),
        Value::Table(table) => table.values().flat_map(value_theme_dependencies).collect(),
        _ => Vec::new(),
    }
}

pub fn value_uses_variables(value: &Value) -> bool {
    match value {
        Value::Text(text) => text.contains("var(") || !theme_token_dependencies(text).is_empty(),
        Value::List(items) => items.iter().any(value_uses_variables),
        Value::Table(table) => table.values().any(value_uses_variables),
        _ => false,
    }
}

pub fn theme_token_dependencies(text: &str) -> Vec<Path> {
    let trimmed = text.trim();
    let Some(token) = trimmed.strip_prefix('$') else {
        return Vec::new();
    };
    if token.is_empty()
        || !token.chars().all(|character| {
            character.is_ascii_alphanumeric() || matches!(character, '_' | '-' | '.')
        })
    {
        return Vec::new();
    }
    vec![Path::parse(&format!("theme.{token}"))]
}

pub fn variable_theme_dependencies(variables: &BTreeMap<String, Value>) -> Vec<Path> {
    fn var_names(text: &str) -> Vec<String> {
        let mut names = Vec::new();
        let mut cursor = 0usize;
        while let Some(relative) = text[cursor..].find("var(") {
            let start = cursor + relative + 4;
            let rest = &text[start..];
            let end = rest.find([',', ')']).unwrap_or(rest.len());
            let name = rest[..end].trim();
            let name = name.strip_prefix("--").unwrap_or(name);
            if !name.is_empty() {
                names.push(name.to_string());
            }
            cursor = start + end;
        }
        names
    }
    fn visit(
        name: &str,
        variables: &BTreeMap<String, Value>,
        visited: &mut Vec<String>,
        output: &mut Vec<Path>,
    ) {
        if visited.iter().any(|candidate| candidate == name) {
            return;
        }
        visited.push(name.to_string());
        let Some(Value::Text(text)) = variables.get(name) else {
            return;
        };
        output.extend(theme_token_dependencies(text));
        for referenced in var_names(text) {
            visit(&referenced, variables, visited, output);
        }
    }
    let mut output = Vec::new();
    let mut visited = Vec::new();
    for name in variables.keys() {
        visit(name, variables, &mut visited, &mut output);
    }
    output
}

#[derive(Clone, Debug, Default, PartialEq)]
pub struct StyleLayer {
    pub patch: StylePatch,
    pub bindings: Vec<StyleBinding>,
    pub variable_bindings: Vec<VariableBinding>,
}

impl StyleLayer {
    pub fn dependencies(&self, scope: Option<&Scope>) -> Vec<Path> {
        self.bindings
            .iter()
            .flat_map(|binding| binding.dependencies(scope))
            .chain(
                self.variable_bindings
                    .iter()
                    .flat_map(|binding| binding.binding.dependencies_scoped(scope)),
            )
            .chain(
                self.patch
                    .variables
                    .iter()
                    .flat_map(variable_theme_dependencies),
            )
            .collect()
    }
}

pub const STYLE_PROPERTIES: &[&str] = &[
    "display",
    "direction",
    "justify",
    "align",
    "align_content",
    "align_self",
    "justify_items",
    "justify_self",
    "flex_wrap",
    "flex_basis",
    "flex_line_count",
    "box_sizing",
    "field_sizing",
    "float",
    "clear",
    "aspect_ratio",
    "gap",
    "row_gap",
    "column_gap",
    "grid_template_columns",
    "grid_template_rows",
    "grid_auto_columns",
    "grid_auto_rows",
    "grid_auto_flow",
    "grid_template_areas",
    "grid_column",
    "grid_row",
    "grid_area",
    "width",
    "height",
    "min_width",
    "max_width",
    "min_height",
    "max_height",
    "padding",
    "margin",
    "border_width",
    "border_color",
    "border_style",
    "scrollbar_color",
    "flex_grow",
    "flex_shrink",
    "order",
    "position",
    "visibility",
    "pointer_events",
    "z_index",
    "anchor_name",
    "position_anchor",
    "position_area",
    "anchor_scope",
    "position_try_fallbacks",
    "position_try",
    "position_try_order",
    "top",
    "right",
    "bottom",
    "left",
    "translate_x",
    "translate_y",
    "rotate",
    "scale_x",
    "scale_y",
    "skew_x",
    "skew_y",
    "transform_origin_x",
    "transform_origin_y",
    "overflow",
    "scroll_snap_type",
    "scroll_snap_align",
    "scroll_padding",
    "scroll_margin",
    "overscroll_behavior",
    "background",
    "border_gradient",
    "path",
    "clip_path",
    "mask",
    "mask_mode",
    "box_shadow",
    "radius",
    "corner_shape",
    "zoom",
    "opacity",
    "blur",
    "backdrop_blur",
    "filter",
    "backdrop_filter",
    "focus_ring_color",
    "focus_ring_width",
    "focus_ring_offset",
    "blend_mode",
    "search_highlight_color",
    "search_highlight_current_color",
    "pointer",
    "cursor",
    "cursor_image",
    "cursor_hotspot_x",
    "cursor_hotspot_y",
    "view_transition_name",
    "color",
    "font_size",
    "line_height",
    "font_family",
    "font_weight",
    "font_style",
    "font_stretch",
    "font_features",
    "font_variations",
    "text_decoration",
    "text_decoration_color",
    "text_align",
    "text_direction",
    "wrap",
    "letter_spacing",
    "word_spacing",
    "max_lines",
    "text_overflow",
    "text_transform",
    "text_indent",
    "overflow_wrap",
    "word_break",
    "line_break",
];

pub const TEXT_STYLE_PROPERTIES: &[&str] = &[
    "color",
    "font_size",
    "line_height",
    "font_family",
    "font_weight",
    "font_style",
    "font_stretch",
    "font_features",
    "font_variations",
    "text_decoration",
    "text_decoration_color",
    "letter_spacing",
    "word_spacing",
];

pub fn is_style_property(key: &str) -> bool {
    STYLE_PROPERTIES.contains(&key)
}

pub fn is_text_style_property(key: &str) -> bool {
    TEXT_STYLE_PROPERTIES.contains(&key)
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct StateFlags {
    pub hovered: bool,
    pub active: bool,
    pub focused: bool,
    pub disabled: bool,
    pub invalid: bool,
    pub dragover: bool,
}

#[derive(Clone, Debug, Default, PartialEq)]
pub struct StateStyles {
    pub hover: Option<Box<StyleLayer>>,
    pub active: Option<Box<StyleLayer>>,
    pub focus: Option<Box<StyleLayer>>,
    pub disabled: Option<Box<StyleLayer>>,
    pub invalid: Option<Box<StyleLayer>>,
    pub dragover: Option<Box<StyleLayer>>,
}

#[derive(Clone, Debug, Default, PartialEq)]
pub struct VisualStylePatch {
    pub background: Option<Background>,
    pub border_gradient: Option<Option<Gradient>>,
    pub path: Option<Option<PathData>>,
    pub clip_path: Option<Option<ClipPath>>,
    pub mask: Option<Option<Gradient>>,
    pub mask_mode: Option<MaskMode>,
    pub border_color: Option<BorderColors>,
    pub border_style: Option<BorderStyles>,
    pub radius: Option<Corners>,
    pub corner_shape: Option<CornerShapes>,
    pub zoom: Option<f32>,
    pub text_color: Option<Color>,
    pub opacity: Option<f32>,
    pub blur: Option<f32>,
    pub translate_x: Option<f32>,
    pub translate_y: Option<f32>,
    pub rotate: Option<f32>,
    pub scale_x: Option<f32>,
    pub scale_y: Option<f32>,
    pub skew_x: Option<f32>,
    pub skew_y: Option<f32>,
    pub shadows: Option<Vec<BoxShadow>>,
    pub filter: Option<FilterMatrix>,
    pub backdrop_blur: Option<f32>,
    pub backdrop_filter: Option<FilterMatrix>,
}

impl VisualStylePatch {
    pub fn from_style_patch(patch: &StylePatch) -> Self {
        Self {
            background: patch.background.clone(),
            border_gradient: patch.border_gradient.clone(),
            path: patch.path.clone(),
            clip_path: patch.clip_path.clone(),
            mask: patch.mask.clone(),
            mask_mode: patch.mask_mode,
            border_color: patch.border_color,
            border_style: patch.border_style,
            radius: patch.radius,
            corner_shape: patch.corner_shape,
            zoom: patch.zoom,
            text_color: patch.text_color,
            opacity: patch.opacity,
            blur: patch.blur,
            translate_x: patch.translate_x,
            translate_y: patch.translate_y,
            rotate: patch.rotate,
            scale_x: patch.scale_x,
            scale_y: patch.scale_y,
            skew_x: patch.skew_x,
            skew_y: patch.skew_y,
            shadows: patch.shadows.clone(),
            filter: patch.filter,
            backdrop_blur: patch.backdrop_blur,
            backdrop_filter: patch.backdrop_filter,
        }
    }

    pub fn is_empty(&self) -> bool {
        self.background.is_none()
            && self.border_gradient.is_none()
            && self.path.is_none()
            && self.clip_path.is_none()
            && self.mask.is_none()
            && self.mask_mode.is_none()
            && self.border_color.is_none()
            && self.border_style.is_none()
            && self.radius.is_none()
            && self.corner_shape.is_none()
            && self.zoom.is_none()
            && self.text_color.is_none()
            && self.opacity.is_none()
            && self.blur.is_none()
            && self.translate_x.is_none()
            && self.translate_y.is_none()
            && self.rotate.is_none()
            && self.scale_x.is_none()
            && self.scale_y.is_none()
            && self.skew_x.is_none()
            && self.skew_y.is_none()
            && self.shadows.is_none()
            && self.filter.is_none()
            && self.backdrop_blur.is_none()
            && self.backdrop_filter.is_none()
    }

    pub fn apply(&self, style: &mut VisualStyle) {
        if let Some(value) = &self.background {
            style.background = value.clone();
        }
        if let Some(value) = &self.border_gradient {
            style.border_gradient = value.clone();
        }
        if let Some(value) = &self.path {
            style.path = value.clone();
        }
        if let Some(value) = &self.clip_path {
            style.clip_path = value.clone();
        }
        if let Some(value) = &self.mask {
            style.mask = value.clone();
        }
        if let Some(value) = self.mask_mode {
            style.mask_mode = value;
        }
        if let Some(value) = self.border_color {
            style.border_color = value;
        }
        if let Some(value) = self.border_style {
            style.border_style = value;
        }
        if let Some(value) = self.radius {
            style.radius = value;
        }
        if let Some(value) = self.corner_shape {
            style.corner_shape = value;
        }
        if let Some(value) = self.zoom {
            style.zoom = value;
        }
        if let Some(value) = self.text_color {
            style.text_color = value;
        }
        if let Some(value) = self.opacity {
            style.opacity = value;
        }
        if let Some(value) = self.blur {
            style.blur = value;
        }
        if let Some(value) = self.translate_x {
            style.translate_x = value;
        }
        if let Some(value) = self.translate_y {
            style.translate_y = value;
        }
        if let Some(value) = self.rotate {
            style.rotate = value;
        }
        if let Some(value) = self.scale_x {
            style.scale_x = value;
        }
        if let Some(value) = self.scale_y {
            style.scale_y = value;
        }
        if let Some(value) = self.skew_x {
            style.skew_x = value;
        }
        if let Some(value) = self.skew_y {
            style.skew_y = value;
        }
        if let Some(value) = &self.shadows {
            style.shadows = value.clone();
        }
        if let Some(value) = self.filter {
            style.filter = value;
        }
        if let Some(value) = self.backdrop_blur {
            style.backdrop_blur = value;
        }
        if let Some(value) = self.backdrop_filter {
            style.backdrop_filter = value;
        }
    }

    pub fn overlay(&mut self, other: &Self) {
        if let Some(value) = &other.background {
            self.background = Some(value.clone());
        }
        if let Some(value) = &other.border_gradient {
            self.border_gradient = Some(value.clone());
        }
        if let Some(value) = &other.path {
            self.path = Some(value.clone());
        }
        if let Some(value) = &other.clip_path {
            self.clip_path = Some(value.clone());
        }
        if let Some(value) = &other.mask {
            self.mask = Some(value.clone());
        }
        if let Some(value) = other.mask_mode {
            self.mask_mode = Some(value);
        }
        if let Some(value) = other.border_color {
            self.border_color = Some(value);
        }
        if let Some(value) = other.border_style {
            self.border_style = Some(value);
        }
        if let Some(value) = other.radius {
            self.radius = Some(value);
        }
        if let Some(value) = other.corner_shape {
            self.corner_shape = Some(value);
        }
        if let Some(value) = other.zoom {
            self.zoom = Some(value);
        }
        if let Some(value) = other.text_color {
            self.text_color = Some(value);
        }
        if let Some(value) = other.opacity {
            self.opacity = Some(value);
        }
        if let Some(value) = other.blur {
            self.blur = Some(value);
        }
        if let Some(value) = other.translate_x {
            self.translate_x = Some(value);
        }
        if let Some(value) = other.translate_y {
            self.translate_y = Some(value);
        }
        if let Some(value) = other.rotate {
            self.rotate = Some(value);
        }
        if let Some(value) = other.scale_x {
            self.scale_x = Some(value);
        }
        if let Some(value) = other.scale_y {
            self.scale_y = Some(value);
        }
        if let Some(value) = other.skew_x {
            self.skew_x = Some(value);
        }
        if let Some(value) = other.skew_y {
            self.skew_y = Some(value);
        }
        if let Some(value) = &other.shadows {
            self.shadows = Some(value.clone());
        }
        if let Some(value) = other.filter {
            self.filter = Some(value);
        }
        if let Some(value) = other.backdrop_blur {
            self.backdrop_blur = Some(value);
        }
        if let Some(value) = other.backdrop_filter {
            self.backdrop_filter = Some(value);
        }
    }

    pub fn capture(&self, style: &VisualStyle) -> Self {
        Self {
            background: self.background.as_ref().map(|_| style.background.clone()),
            border_gradient: self
                .border_gradient
                .as_ref()
                .map(|_| style.border_gradient.clone()),
            path: self.path.as_ref().map(|_| style.path.clone()),
            clip_path: self.clip_path.as_ref().map(|_| style.clip_path.clone()),
            mask: self.mask.as_ref().map(|_| style.mask.clone()),
            mask_mode: self.mask_mode.map(|_| style.mask_mode),
            border_color: self.border_color.map(|_| style.border_color),
            border_style: self.border_style.map(|_| style.border_style),
            radius: self.radius.map(|_| style.radius),
            corner_shape: self.corner_shape.map(|_| style.corner_shape),
            zoom: self.zoom.map(|_| style.zoom),
            text_color: self.text_color.map(|_| style.text_color),
            opacity: self.opacity.map(|_| style.opacity),
            blur: self.blur.map(|_| style.blur),
            translate_x: self.translate_x.map(|_| style.translate_x),
            translate_y: self.translate_y.map(|_| style.translate_y),
            rotate: self.rotate.map(|_| style.rotate),
            scale_x: self.scale_x.map(|_| style.scale_x),
            scale_y: self.scale_y.map(|_| style.scale_y),
            skew_x: self.skew_x.map(|_| style.skew_x),
            skew_y: self.skew_y.map(|_| style.skew_y),
            shadows: self.shadows.as_ref().map(|_| style.shadows.clone()),
            filter: self.filter.map(|_| style.filter),
            backdrop_blur: self.backdrop_blur.map(|_| style.backdrop_blur),
            backdrop_filter: self.backdrop_filter.map(|_| style.backdrop_filter),
        }
    }
}

#[derive(Clone, Debug, PartialEq)]
pub struct VisualStyle {
    pub background: Background,
    pub border_gradient: Option<Gradient>,
    pub path: Option<PathData>,
    pub clip_path: Option<ClipPath>,
    pub mask: Option<Gradient>,
    pub mask_mode: MaskMode,
    pub border_color: BorderColors,
    pub border_style: BorderStyles,
    pub radius: Corners,
    pub corner_shape: CornerShapes,
    pub zoom: f32,
    pub text_color: Color,
    pub opacity: f32,
    pub blur: f32,
    pub translate_x: f32,
    pub translate_y: f32,
    pub rotate: f32,
    pub scale_x: f32,
    pub scale_y: f32,
    pub skew_x: f32,
    pub skew_y: f32,
    pub shadows: Vec<BoxShadow>,
    pub filter: FilterMatrix,
    pub backdrop_blur: f32,
    pub backdrop_filter: FilterMatrix,
}

impl VisualStyle {
    pub fn of(style: &Style) -> Self {
        Self {
            background: style.background.clone(),
            border_gradient: style.border_gradient.clone(),
            path: style.path.clone(),
            clip_path: style.clip_path.clone(),
            mask: style.mask.clone(),
            mask_mode: style.mask_mode,
            border_color: style.border_color,
            border_style: style.border_style,
            radius: style.radius,
            corner_shape: style.corner_shape,
            zoom: style.zoom,
            text_color: style.text.color,
            opacity: style.opacity,
            blur: style.blur,
            translate_x: style.translate_x,
            translate_y: style.translate_y,
            rotate: style.rotate,
            scale_x: style.scale_x,
            scale_y: style.scale_y,
            skew_x: style.skew_x,
            skew_y: style.skew_y,
            shadows: style.shadows.clone(),
            filter: style.filter,
            backdrop_blur: style.backdrop_blur,
            backdrop_filter: style.backdrop_filter,
        }
    }

    pub fn apply(&self, style: &mut Style) {
        style.background = self.background.clone();
        style.border_gradient = self.border_gradient.clone();
        style.path = self.path.clone();
        style.clip_path = self.clip_path.clone();
        style.mask = self.mask.clone();
        style.mask_mode = self.mask_mode;
        style.border_color = self.border_color;
        style.border_style = self.border_style;
        style.radius = self.radius;
        style.corner_shape = self.corner_shape;
        style.zoom = self.zoom;
        style.text.color = self.text_color;
        style.opacity = self.opacity;
        style.blur = self.blur;
        style.translate_x = self.translate_x;
        style.translate_y = self.translate_y;
        style.rotate = self.rotate;
        style.scale_x = self.scale_x;
        style.scale_y = self.scale_y;
        style.skew_x = self.skew_x;
        style.skew_y = self.skew_y;
        style.shadows = self.shadows.clone();
        style.filter = self.filter;
        style.backdrop_blur = self.backdrop_blur;
        style.backdrop_filter = self.backdrop_filter;
    }

    pub fn lerp(&self, other: &Self, t: f32) -> Self {
        Self {
            background: lerp_background(&self.background, &other.background, t),
            border_gradient: lerp_gradient_option(&self.border_gradient, &other.border_gradient, t),
            path: lerp_path(&self.path, &other.path, t),
            clip_path: lerp_clip_path(&self.clip_path, &other.clip_path, t),
            mask: lerp_mask(&self.mask, &other.mask, t),
            mask_mode: if t.clamp(0.0, 1.0) < 0.5 {
                self.mask_mode
            } else {
                other.mask_mode
            },
            border_color: self
                .border_color
                .lerp(other.border_color, t.clamp(0.0, 1.0)),
            border_style: self.border_style.lerp(other.border_style, t),
            radius: lerp_corners(self.radius, other.radius, t),
            corner_shape: self.corner_shape.lerp(other.corner_shape, t),
            zoom: (self.zoom + (other.zoom - self.zoom) * t).max(f32::MIN_POSITIVE),
            text_color: self.text_color.lerp(other.text_color, t.clamp(0.0, 1.0)),
            opacity: self.opacity + (other.opacity - self.opacity) * t,
            blur: (self.blur + (other.blur - self.blur) * t).max(0.0),
            translate_x: self.translate_x + (other.translate_x - self.translate_x) * t,
            translate_y: self.translate_y + (other.translate_y - self.translate_y) * t,
            rotate: self.rotate + (other.rotate - self.rotate) * t,
            scale_x: self.scale_x + (other.scale_x - self.scale_x) * t,
            scale_y: self.scale_y + (other.scale_y - self.scale_y) * t,
            skew_x: self.skew_x + (other.skew_x - self.skew_x) * t,
            skew_y: self.skew_y + (other.skew_y - self.skew_y) * t,
            shadows: lerp_shadows(&self.shadows, &other.shadows, t),
            filter: self.filter.lerp(other.filter, t),
            backdrop_blur: (self.backdrop_blur + (other.backdrop_blur - self.backdrop_blur) * t)
                .max(0.0),
            backdrop_filter: self.backdrop_filter.lerp(other.backdrop_filter, t),
        }
    }
}

fn lerp_shadows(from: &[BoxShadow], to: &[BoxShadow], t: f32) -> Vec<BoxShadow> {
    let color_t = t.clamp(0.0, 1.0);
    (0..from.len().max(to.len()))
        .map(|index| match (from.get(index), to.get(index)) {
            (Some(start), Some(end)) => {
                if start.inset != end.inset {
                    return if color_t < 0.5 {
                        BoxShadow {
                            color: start
                                .color
                                .with_alpha(start.color.a * (1.0 - color_t * 2.0)),
                            ..*start
                        }
                    } else {
                        BoxShadow {
                            color: end.color.with_alpha(end.color.a * (color_t * 2.0 - 1.0)),
                            ..*end
                        }
                    };
                }
                BoxShadow {
                    x: start.x + (end.x - start.x) * t,
                    y: start.y + (end.y - start.y) * t,
                    blur: (start.blur + (end.blur - start.blur) * t).max(0.0),
                    spread: start.spread + (end.spread - start.spread) * t,
                    color: start.color.lerp(end.color, color_t),
                    inset: start.inset,
                }
            }
            (Some(start), None) => BoxShadow {
                color: start.color.with_alpha(start.color.a * (1.0 - color_t)),
                ..*start
            },
            (None, Some(end)) => BoxShadow {
                color: end.color.with_alpha(end.color.a * color_t),
                ..*end
            },
            (None, None) => unreachable!("the shadow index lies within the longer list"),
        })
        .collect()
}

fn lerp_path(from: &Option<PathData>, to: &Option<PathData>, t: f32) -> Option<PathData> {
    match (from, to) {
        (Some(start), Some(end)) => Some(start.lerp(end, t)),
        (None, None) => None,
        _ => {
            if t.clamp(0.0, 1.0) < 0.5 {
                from.clone()
            } else {
                to.clone()
            }
        }
    }
}

fn lerp_clip_path(from: &Option<ClipPath>, to: &Option<ClipPath>, t: f32) -> Option<ClipPath> {
    match (from, to) {
        (Some(start), Some(end)) => Some(start.lerp(end, t)),
        (None, None) => None,
        _ => {
            if t.clamp(0.0, 1.0) < 0.5 {
                from.clone()
            } else {
                to.clone()
            }
        }
    }
}

fn scale_breadth(breadth: &mut GridTrackBreadth, factor: f32) {
    if let GridTrackBreadth::Length(length) = breadth {
        *length *= factor;
    }
}

fn scale_tracks(tracks: &mut Vec<GridTrack>, factor: f32) {
    for track in tracks {
        match track {
            GridTrack::Breadth(breadth) => scale_breadth(breadth, factor),
            GridTrack::MinMax(minimum, maximum) => {
                scale_breadth(minimum, factor);
                scale_breadth(maximum, factor);
            }
            GridTrack::Repeat { tracks, .. } => scale_tracks(tracks, factor),
        }
    }
}

fn lerp_corners(a: Corners, b: Corners, t: f32) -> Corners {
    let lerp = |start: f32, end: f32| (start + (end - start) * t).max(0.0);
    Corners {
        top_left: lerp(a.top_left, b.top_left),
        top_right: lerp(a.top_right, b.top_right),
        bottom_right: lerp(a.bottom_right, b.bottom_right),
        bottom_left: lerp(a.bottom_left, b.bottom_left),
    }
}

fn lerp_background(a: &Background, b: &Background, t: f32) -> Background {
    let color_t = t.clamp(0.0, 1.0);
    let from = a.layers();
    let to = b.layers();
    let layers = (0..from.len().max(to.len()))
        .filter_map(|index| lerp_background_layer(from.get(index), to.get(index), color_t))
        .collect();
    Background::from_layers(layers)
}

fn lerp_background_layer(
    from: Option<&BackgroundLayer>,
    to: Option<&BackgroundLayer>,
    color_t: f32,
) -> Option<BackgroundLayer> {
    match (from, to) {
        (None, None) => None,
        (Some(BackgroundLayer::Solid(from)), Some(BackgroundLayer::Solid(to))) => {
            Some(BackgroundLayer::Solid(from.lerp(*to, color_t)))
        }
        (None, Some(BackgroundLayer::Solid(to))) => {
            Some(BackgroundLayer::Solid(to.with_alpha(to.a * color_t)))
        }
        (Some(BackgroundLayer::Solid(from)), None) => Some(BackgroundLayer::Solid(
            from.with_alpha(from.a * (1.0 - color_t)),
        )),
        (None, Some(BackgroundLayer::Gradient(gradient))) => {
            Some(BackgroundLayer::Gradient(fade_gradient(gradient, color_t)))
        }
        (Some(BackgroundLayer::Gradient(gradient)), None) => Some(BackgroundLayer::Gradient(
            fade_gradient(gradient, 1.0 - color_t),
        )),
        (
            Some(BackgroundLayer::Solid(_) | BackgroundLayer::Gradient(_)),
            Some(BackgroundLayer::Solid(_) | BackgroundLayer::Gradient(_)),
        ) => {
            let a = as_gradient(from.expect("the source layer exists"));
            let b = as_gradient(to.expect("the target layer exists"));
            Some(BackgroundLayer::Gradient(lerp_gradient(&a, &b, color_t)))
        }
        (Some(BackgroundLayer::Image(from)), Some(BackgroundLayer::Image(to))) => {
            if from == to || color_t < 0.5 {
                Some(BackgroundLayer::Image(from.clone()))
            } else {
                Some(BackgroundLayer::Image(to.clone()))
            }
        }
        _ => {
            if color_t < 0.5 {
                from.cloned()
            } else {
                to.cloned()
            }
        }
    }
}

fn lerp_gradient_option(
    from: &Option<Gradient>,
    to: &Option<Gradient>,
    t: f32,
) -> Option<Gradient> {
    let color_t = t.clamp(0.0, 1.0);
    match (from, to) {
        (None, None) => None,
        (None, Some(gradient)) => Some(fade_gradient(gradient, color_t)),
        (Some(gradient), None) => Some(fade_gradient(gradient, 1.0 - color_t)),
        (Some(from), Some(to)) => Some(lerp_gradient(
            &GradientView {
                stops: from.stops.clone(),
                kind: from.kind,
                repeating: from.repeating,
            },
            &GradientView {
                stops: to.stops.clone(),
                kind: to.kind,
                repeating: to.repeating,
            },
            color_t,
        )),
    }
}

fn lerp_mask(from: &Option<Gradient>, to: &Option<Gradient>, t: f32) -> Option<Gradient> {
    let color_t = t.clamp(0.0, 1.0);
    match (from, to) {
        (None, None) => None,
        (None, Some(gradient)) => Some(fade_gradient(gradient, color_t)),
        (Some(gradient), None) => Some(fade_gradient(gradient, 1.0 - color_t)),
        (Some(from), Some(to)) => Some(lerp_gradient(
            &GradientView {
                stops: from.stops.clone(),
                kind: from.kind,
                repeating: from.repeating,
            },
            &GradientView {
                stops: to.stops.clone(),
                kind: to.kind,
                repeating: to.repeating,
            },
            color_t,
        )),
    }
}

fn lerp_gradient(a: &GradientView, b: &GradientView, color_t: f32) -> Gradient {
    let mut positions: Vec<f32> = a
        .stops
        .iter()
        .chain(b.stops.iter())
        .map(|stop| stop.position)
        .collect();
    positions.sort_by(f32::total_cmp);
    positions.dedup_by(|left, right| *left == *right);
    let stops = positions
        .into_iter()
        .map(|position| GradientStop {
            position,
            color: sample_stops(a.stops.as_slice(), position)
                .lerp(sample_stops(b.stops.as_slice(), position), color_t),
        })
        .collect();
    Gradient {
        stops,
        kind: if a.kind == b.kind || color_t < 0.5 {
            a.kind
        } else {
            b.kind
        },
        repeating: if a.repeating == b.repeating || color_t < 0.5 {
            a.repeating
        } else {
            b.repeating
        },
    }
}

struct GradientView {
    stops: Vec<GradientStop>,
    kind: GradientKind,
    repeating: bool,
}

fn as_gradient(background: &BackgroundLayer) -> GradientView {
    match background {
        BackgroundLayer::Solid(color) => GradientView {
            stops: vec![
                GradientStop {
                    position: 0.0,
                    color: *color,
                },
                GradientStop {
                    position: 1.0,
                    color: *color,
                },
            ],
            kind: GradientKind::Linear(GradientDirection::Vertical),
            repeating: false,
        },
        BackgroundLayer::Gradient(gradient) => GradientView {
            stops: gradient.stops.clone(),
            kind: gradient.kind,
            repeating: gradient.repeating,
        },
        BackgroundLayer::Image(_) => panic!("expected a solid or gradient background layer"),
    }
}

fn fade_gradient(gradient: &Gradient, alpha: f32) -> Gradient {
    Gradient {
        stops: gradient
            .stops
            .iter()
            .map(|stop| GradientStop {
                position: stop.position,
                color: stop.color.with_alpha(stop.color.a * alpha),
            })
            .collect(),
        kind: gradient.kind,
        repeating: gradient.repeating,
    }
}

fn sample_stops(stops: &[GradientStop], position: f32) -> Color {
    let first = stops.first().expect("a gradient has stops");
    if position <= first.position {
        return first.color;
    }
    for pair in stops.windows(2) {
        let start = pair[0];
        let end = pair[1];
        if position <= end.position {
            let span = end.position - start.position;
            if span <= f32::EPSILON {
                return end.color;
            }
            let local = (position - start.position) / span;
            return start.color.lerp(end.color, local);
        }
    }
    stops.last().expect("a gradient has stops").color
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn layered_backgrounds_and_border_gradient_interpolate() {
        let bottom = BackgroundLayer::Solid(Color::from_hex("#0000ff"));
        let from = Background::from_layers(vec![
            BackgroundLayer::Solid(Color::from_hex("#ff0000")),
            bottom.clone(),
        ]);
        let to = Background::from_layers(vec![
            BackgroundLayer::Solid(Color::from_hex("#00ff00")),
            bottom,
        ]);
        let mid = lerp_background(&from, &to, 0.5);
        assert_eq!(mid.layers().len(), 2);
        let BackgroundLayer::Solid(top) = mid.layers()[0] else {
            panic!("the top layer stays solid");
        };
        assert_eq!(
            top,
            Color::from_hex("#ff0000").lerp(Color::from_hex("#00ff00"), 0.5)
        );
        let single = Background::solid(Color::from_hex("#ff0000"));
        let grown = lerp_background(&single, &from, 0.5);
        assert_eq!(grown.layers().len(), 2);
        let BackgroundLayer::Solid(faded) = grown.layers()[1] else {
            panic!("the second layer fades in");
        };
        assert!((faded.a - 0.5).abs() < 1e-6);

        let gradient = Gradient {
            stops: vec![
                GradientStop {
                    position: 0.0,
                    color: Color::from_hex("#ff0000"),
                },
                GradientStop {
                    position: 1.0,
                    color: Color::from_hex("#0000ff"),
                },
            ],
            kind: GradientKind::Linear(GradientDirection::Horizontal),
            repeating: false,
        };
        let faded = lerp_gradient_option(&Some(gradient), &None, 0.25)
            .expect("fading a border gradient keeps it present");
        assert!(
            faded
                .stops
                .iter()
                .all(|stop| (stop.color.a - 0.75).abs() < 1e-6)
        );
        assert!(lerp_gradient_option(&None, &None, 0.5).is_none());
    }
}
