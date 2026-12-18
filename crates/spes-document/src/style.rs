use spes_color::Color;
use spes_geometry::{Corners, Edges};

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
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Dimension {
    Auto,
    Length(f32),
    Percent(f32),
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Position {
    Relative,
    Absolute,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Overflow {
    Visible,
    Hidden,
    Scroll,
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub enum GradientDirection {
    Horizontal,
    Vertical,
    Angle(f32),
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct GradientStop {
    pub position: f32,
    pub color: Color,
}

#[derive(Clone, Debug, PartialEq)]
pub struct Gradient {
    pub stops: Vec<GradientStop>,
    pub direction: GradientDirection,
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct BoxShadow {
    pub x: f32,
    pub y: f32,
    pub blur: f32,
    pub spread: f32,
    pub color: Color,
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
pub enum Background {
    None,
    Solid(Color),
    Gradient(Gradient),
    Image(ImageBackground),
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum TextAlign {
    Left,
    Center,
    Right,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum TextWrap {
    None,
    Word,
    Glyph,
    WordOrGlyph,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Role {
    Generic,
    Button,
    Label,
    Paragraph,
    Image,
    Link,
    TextInput,
    List,
    ListItem,
    Checkbox,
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

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Easing {
    Linear,
    EaseIn,
    EaseOut,
    EaseInOut,
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Spring {
    pub stiffness: f32,
    pub damping: f32,
    pub mass: f32,
}

#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub enum Transition {
    #[default]
    Instant,
    Tween {
        duration_ms: f32,
        easing: Easing,
    },
    Spring(Spring),
}

#[derive(Clone, Debug, PartialEq)]
pub struct TextStyle {
    pub color: Color,
    pub size: f32,
    pub line_height: Option<f32>,
    pub family: Option<String>,
    pub weight: u16,
    pub align: TextAlign,
    pub wrap: TextWrap,
}

impl Default for TextStyle {
    fn default() -> Self {
        Self {
            color: Color::BLACK,
            size: 16.0,
            line_height: None,
            family: None,
            weight: 400,
            align: TextAlign::Left,
            wrap: TextWrap::WordOrGlyph,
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

#[derive(Clone, Debug, PartialEq)]
pub struct Style {
    pub display: Display,
    pub direction: Direction,
    pub justify: Justify,
    pub align: Align,
    pub gap: f32,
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
    pub position: Position,
    pub inset: Insets,
    pub overflow: Overflow,
    pub background: Background,
    pub shadows: Vec<BoxShadow>,
    pub radius: Corners,
    pub border_color: Color,
    pub scrollbar_color: Color,
    pub text: TextStyle,
    pub opacity: f32,
    pub blur: f32,
    pub backdrop_blur: f32,
    pub blend_mode: BlendMode,
    pub pointer: bool,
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
}

impl Default for Style {
    fn default() -> Self {
        Self {
            display: Display::Flex,
            direction: Direction::Row,
            justify: Justify::Start,
            align: Align::Stretch,
            gap: 0.0,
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
            position: Position::Relative,
            inset: Insets::default(),
            overflow: Overflow::Visible,
            background: Background::None,
            shadows: Vec::new(),
            radius: Corners::ZERO,
            border_color: Color::BLACK,
            scrollbar_color: Color::from_rgba8(128, 128, 128, 140),
            text: TextStyle::default(),
            opacity: 1.0,
            blur: 0.0,
            backdrop_blur: 0.0,
            blend_mode: BlendMode::Normal,
            pointer: false,
        }
    }
}

#[derive(Clone, Debug, Default, PartialEq)]
pub struct StylePatch {
    pub display: Option<Display>,
    pub direction: Option<Direction>,
    pub justify: Option<Justify>,
    pub align: Option<Align>,
    pub gap: Option<f32>,
    pub width: Option<Dimension>,
    pub height: Option<Dimension>,
    pub min_width: Option<Dimension>,
    pub max_width: Option<Dimension>,
    pub min_height: Option<Dimension>,
    pub max_height: Option<Dimension>,
    pub padding: Option<Edges>,
    pub margin: Option<Edges>,
    pub border_width: Option<Edges>,
    pub border_color: Option<Color>,
    pub scrollbar_color: Option<Color>,
    pub flex_grow: Option<f32>,
    pub flex_shrink: Option<f32>,
    pub position: Option<Position>,
    pub inset_top: Option<Dimension>,
    pub inset_right: Option<Dimension>,
    pub inset_bottom: Option<Dimension>,
    pub inset_left: Option<Dimension>,
    pub overflow: Option<Overflow>,
    pub background: Option<Background>,
    pub shadows: Option<Vec<BoxShadow>>,
    pub radius: Option<Corners>,
    pub opacity: Option<f32>,
    pub blur: Option<f32>,
    pub backdrop_blur: Option<f32>,
    pub blend_mode: Option<BlendMode>,
    pub pointer: Option<bool>,
    pub text_color: Option<Color>,
    pub font_size: Option<f32>,
    pub line_height: Option<f32>,
    pub font_family: Option<String>,
    pub font_weight: Option<u16>,
    pub text_align: Option<TextAlign>,
    pub wrap: Option<TextWrap>,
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
        if let Some(value) = self.gap {
            style.gap = value;
        }
        if let Some(value) = self.width {
            style.width = value;
        }
        if let Some(value) = self.height {
            style.height = value;
        }
        if let Some(value) = self.min_width {
            style.min_width = value;
        }
        if let Some(value) = self.max_width {
            style.max_width = value;
        }
        if let Some(value) = self.min_height {
            style.min_height = value;
        }
        if let Some(value) = self.max_height {
            style.max_height = value;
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
        if let Some(value) = self.scrollbar_color {
            style.scrollbar_color = value;
        }
        if let Some(value) = self.flex_grow {
            style.flex_grow = value;
        }
        if let Some(value) = self.flex_shrink {
            style.flex_shrink = value;
        }
        if let Some(value) = self.position {
            style.position = value;
        }
        if let Some(value) = self.inset_top {
            style.inset.top = value;
        }
        if let Some(value) = self.inset_right {
            style.inset.right = value;
        }
        if let Some(value) = self.inset_bottom {
            style.inset.bottom = value;
        }
        if let Some(value) = self.inset_left {
            style.inset.left = value;
        }
        if let Some(value) = self.overflow {
            style.overflow = value;
        }
        if let Some(value) = &self.background {
            style.background = value.clone();
        }
        if let Some(value) = &self.shadows {
            style.shadows = value.clone();
        }
        if let Some(value) = self.radius {
            style.radius = value;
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
        if let Some(value) = self.blend_mode {
            style.blend_mode = value;
        }
        if let Some(value) = self.pointer {
            style.pointer = value;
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
    }
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct StateFlags {
    pub hovered: bool,
    pub active: bool,
    pub focused: bool,
    pub disabled: bool,
}

#[derive(Clone, Debug, Default, PartialEq)]
pub struct StateStyles {
    pub hover: Option<StylePatch>,
    pub active: Option<StylePatch>,
    pub focus: Option<StylePatch>,
    pub disabled: Option<StylePatch>,
}

impl StateStyles {
    pub fn apply(&self, base: &Style, flags: StateFlags) -> Style {
        let mut style = base.clone();
        if flags.disabled {
            if let Some(patch) = &self.disabled {
                patch.apply(&mut style);
            }
            return style;
        }
        if flags.hovered
            && let Some(patch) = &self.hover
        {
            patch.apply(&mut style);
        }
        if flags.active
            && let Some(patch) = &self.active
        {
            patch.apply(&mut style);
        }
        if flags.focused
            && let Some(patch) = &self.focus
        {
            patch.apply(&mut style);
        }
        style
    }
}

#[derive(Clone, Debug, PartialEq)]
pub struct VisualStyle {
    pub background: Background,
    pub border_color: Color,
    pub radius: Corners,
    pub text_color: Color,
    pub opacity: f32,
    pub blur: f32,
}

impl VisualStyle {
    pub fn of(style: &Style) -> Self {
        Self {
            background: style.background.clone(),
            border_color: style.border_color,
            radius: style.radius,
            text_color: style.text.color,
            opacity: style.opacity,
            blur: style.blur,
        }
    }

    pub fn apply(&self, style: &mut Style) {
        style.background = self.background.clone();
        style.border_color = self.border_color;
        style.radius = self.radius;
        style.text.color = self.text_color;
        style.opacity = self.opacity;
        style.blur = self.blur;
    }

    pub fn lerp(&self, other: &Self, t: f32) -> Self {
        Self {
            background: lerp_background(&self.background, &other.background, t),
            border_color: self
                .border_color
                .lerp(other.border_color, t.clamp(0.0, 1.0)),
            radius: lerp_corners(self.radius, other.radius, t),
            text_color: self.text_color.lerp(other.text_color, t.clamp(0.0, 1.0)),
            opacity: self.opacity + (other.opacity - self.opacity) * t,
            blur: (self.blur + (other.blur - self.blur) * t).max(0.0),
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
    match (a, b) {
        (Background::None, Background::None) => Background::None,
        (Background::Solid(from), Background::Solid(to)) => {
            Background::Solid(from.lerp(*to, color_t))
        }
        (Background::None, Background::Solid(to)) => {
            Background::Solid(to.with_alpha(to.a * color_t))
        }
        (Background::Solid(from), Background::None) => {
            Background::Solid(from.with_alpha(from.a * (1.0 - color_t)))
        }
        (Background::None, Background::Gradient(gradient)) => {
            Background::Gradient(fade_gradient(gradient, color_t))
        }
        (Background::Gradient(gradient), Background::None) => {
            Background::Gradient(fade_gradient(gradient, 1.0 - color_t))
        }
        (
            Background::Solid(_) | Background::Gradient(_),
            Background::Solid(_) | Background::Gradient(_),
        ) => {
            let a = as_gradient(a);
            let b = as_gradient(b);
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
            Background::Gradient(Gradient {
                stops,
                direction: if a.direction == b.direction || color_t < 0.5 {
                    a.direction
                } else {
                    b.direction
                },
            })
        }
        _ => {
            if color_t < 0.5 {
                a.clone()
            } else {
                b.clone()
            }
        }
    }
}

struct GradientView {
    stops: Vec<GradientStop>,
    direction: GradientDirection,
}

fn as_gradient(background: &Background) -> GradientView {
    match background {
        Background::Solid(color) => GradientView {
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
            direction: GradientDirection::Vertical,
        },
        Background::Gradient(gradient) => GradientView {
            stops: gradient.stops.clone(),
            direction: gradient.direction,
        },
        _ => panic!("expected a solid or gradient background"),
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
        direction: gradient.direction,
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
