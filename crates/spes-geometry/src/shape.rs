use crate::path::FillRule;
use crate::{Edges, PathData, Point, Rect, Size};
use kurbo::{Arc, BezPath, PathEl, SvgArc};

const KAPPA: f32 = 0.552_284_8;

#[derive(Clone, Copy, Debug, PartialEq)]
pub enum LengthPercentage {
    Px(f32),
    Percent(f32),
    Calc { px: f32, percent: f32 },
}

impl Default for LengthPercentage {
    fn default() -> Self {
        Self::Px(0.0)
    }
}

impl LengthPercentage {
    pub fn parse(text: &str) -> Option<Self> {
        let trimmed = text.trim();
        if trimmed.is_empty() {
            return None;
        }
        if let Some(inner) = math_function(trimmed, "calc") {
            return Some(eval_calc(inner));
        }
        if let Some(number) = trimmed.strip_suffix('%') {
            let value: f32 = number
                .parse()
                .unwrap_or_else(|_| panic!("invalid percentage {trimmed:?}"));
            assert!(value.is_finite(), "a percentage is finite");
            return Some(Self::Percent(value));
        }
        let number = trimmed.strip_suffix("px").unwrap_or(trimmed);
        let value: f32 = number
            .parse()
            .unwrap_or_else(|_| panic!("invalid length {trimmed:?}"));
        assert!(value.is_finite(), "a length is finite");
        Some(Self::Px(value))
    }

    pub fn resolve(self, extent: f32) -> f32 {
        match self {
            Self::Px(value) => value,
            Self::Percent(value) => extent * value / 100.0,
            Self::Calc { px, percent } => px + extent * percent / 100.0,
        }
    }

    pub fn lerp(self, other: Self, t: f32) -> Self {
        let (px_a, percent_a) = self.components();
        let (px_b, percent_b) = other.components();
        Self::from_components(
            px_a + (px_b - px_a) * t,
            percent_a + (percent_b - percent_a) * t,
        )
    }

    pub fn scaled(self, factor: f32) -> Self {
        match self {
            Self::Px(value) => Self::Px(value * factor),
            Self::Percent(value) => Self::Percent(value),
            Self::Calc { px, percent } => Self::Calc {
                px: px * factor,
                percent,
            },
        }
    }

    pub fn components(self) -> (f32, f32) {
        match self {
            Self::Px(value) => (value, 0.0),
            Self::Percent(value) => (0.0, value),
            Self::Calc { px, percent } => (px, percent),
        }
    }

    fn from_components(px: f32, percent: f32) -> Self {
        assert!(
            px.is_finite() && percent.is_finite(),
            "a computed length is finite"
        );
        if percent == 0.0 {
            Self::Px(px)
        } else if px == 0.0 {
            Self::Percent(percent)
        } else {
            Self::Calc { px, percent }
        }
    }
}

fn math_function<'a>(text: &'a str, name: &str) -> Option<&'a str> {
    text.strip_prefix(name)
        .and_then(|rest| rest.strip_prefix('('))
        .and_then(|rest| rest.strip_suffix(')'))
}

fn eval_calc(inner: &str) -> LengthPercentage {
    let tokens = math_tokens(inner);
    let mut parser = MathParser {
        tokens: &tokens,
        index: 0,
    };
    let value = parser.parse_sum();
    assert!(
        parser.index == tokens.len(),
        "calc() consumes its expression: {inner:?}"
    );
    value
}

#[derive(Clone, Debug, PartialEq)]
enum MathToken {
    Value(LengthPercentage),
    Number(f32),
    Plus,
    Minus,
    Multiply,
    Divide,
    Open,
    Close,
}

fn math_tokens(source: &str) -> Vec<MathToken> {
    let mut tokens = Vec::new();
    let bytes = source.as_bytes();
    let mut index = 0;
    while index < bytes.len() {
        let character = bytes[index] as char;
        if character.is_whitespace() {
            index += 1;
            continue;
        }
        match character {
            '+' => {
                tokens.push(MathToken::Plus);
                index += 1;
            }
            '-' => {
                tokens.push(MathToken::Minus);
                index += 1;
            }
            '*' => {
                tokens.push(MathToken::Multiply);
                index += 1;
            }
            '/' => {
                tokens.push(MathToken::Divide);
                index += 1;
            }
            '(' => {
                tokens.push(MathToken::Open);
                index += 1;
            }
            ')' => {
                tokens.push(MathToken::Close);
                index += 1;
            }
            _ => {
                let start = index;
                while index < bytes.len() {
                    let current = bytes[index] as char;
                    if current.is_ascii_digit() || matches!(current, '.' | 'e' | 'E') {
                        index += 1;
                        if matches!(current, 'e' | 'E')
                            && index < bytes.len()
                            && matches!(bytes[index] as char, '+' | '-')
                        {
                            index += 1;
                        }
                    } else if current.is_ascii_alphabetic() || current == '%' {
                        index += 1;
                    } else {
                        break;
                    }
                }
                assert!(index > start, "calc() token is non-empty: {source:?}");
                let token = &source[start..index];
                if token.ends_with('%') {
                    tokens.push(MathToken::Value(
                        LengthPercentage::parse(token)
                            .expect("a calc percentage is a length-percentage"),
                    ));
                } else if let Some(number) = token.strip_suffix("px") {
                    let value: f32 = number.parse().expect("a calc pixel number");
                    assert!(value.is_finite(), "a calc pixel length is finite");
                    tokens.push(MathToken::Value(LengthPercentage::Px(value)));
                } else {
                    let value: f32 = token.parse().unwrap_or_else(|_| {
                        panic!("calc() token is not a number or length: {token:?}")
                    });
                    assert!(value.is_finite(), "a calc number is finite");
                    tokens.push(MathToken::Number(value));
                }
            }
        }
    }
    tokens
}

struct MathParser<'a> {
    tokens: &'a [MathToken],
    index: usize,
}

impl MathParser<'_> {
    fn parse_sum(&mut self) -> LengthPercentage {
        let mut value = self.parse_product();
        loop {
            match self.tokens.get(self.index) {
                Some(MathToken::Plus) => {
                    self.index += 1;
                    value = add_lengths(value, self.parse_product(), 1.0);
                }
                Some(MathToken::Minus) => {
                    self.index += 1;
                    value = add_lengths(value, self.parse_product(), -1.0);
                }
                _ => return value,
            }
        }
    }

    fn parse_product(&mut self) -> LengthPercentage {
        let mut value = self.parse_factor();
        loop {
            match self.tokens.get(self.index) {
                Some(MathToken::Multiply) => {
                    self.index += 1;
                    let right = self.parse_factor();
                    value = multiply_lengths(value, right);
                }
                Some(MathToken::Divide) => {
                    self.index += 1;
                    let divisor = self.parse_scalar();
                    assert!(divisor != 0.0, "calc() divides by a non-zero value");
                    value = scale_length(value, 1.0 / divisor);
                }
                _ => return value,
            }
        }
    }

    fn parse_factor(&mut self) -> LengthPercentage {
        match self.tokens.get(self.index) {
            Some(MathToken::Minus) => {
                self.index += 1;
                let value = self.parse_factor();
                scale_length(value, -1.0)
            }
            Some(MathToken::Plus) => {
                self.index += 1;
                self.parse_factor()
            }
            Some(MathToken::Open) => {
                self.index += 1;
                let value = self.parse_sum();
                assert!(
                    matches!(self.tokens.get(self.index), Some(MathToken::Close)),
                    "calc() closes its parentheses"
                );
                self.index += 1;
                value
            }
            Some(MathToken::Value(value)) => {
                self.index += 1;
                *value
            }
            Some(MathToken::Number(number)) => {
                self.index += 1;
                LengthPercentage::Px(*number)
            }
            _ => panic!("calc() expects a value"),
        }
    }

    fn parse_scalar(&mut self) -> f32 {
        match self.tokens.get(self.index) {
            Some(MathToken::Number(number)) => {
                self.index += 1;
                *number
            }
            Some(MathToken::Open) => {
                self.index += 1;
                let value = self.parse_sum();
                assert!(
                    matches!(self.tokens.get(self.index), Some(MathToken::Close)),
                    "calc() closes its parentheses"
                );
                self.index += 1;
                let (px, percent) = value.components();
                assert!(percent == 0.0, "calc() divides by a unitless scalar");
                px
            }
            _ => panic!("calc() division requires a unitless scalar"),
        }
    }
}

fn add_lengths(left: LengthPercentage, right: LengthPercentage, sign: f32) -> LengthPercentage {
    let (px_a, percent_a) = left.components();
    let (px_b, percent_b) = right.components();
    LengthPercentage::from_components(px_a + sign * px_b, percent_a + sign * percent_b)
}

fn scale_length(value: LengthPercentage, factor: f32) -> LengthPercentage {
    let (px, percent) = value.components();
    LengthPercentage::from_components(px * factor, percent * factor)
}

fn multiply_lengths(left: LengthPercentage, right: LengthPercentage) -> LengthPercentage {
    let (px_a, percent_a) = left.components();
    let (px_b, percent_b) = right.components();
    if percent_b == 0.0 && px_b != 0.0 {
        return scale_length(left, px_b);
    }
    if percent_a == 0.0 && px_a != 0.0 {
        return scale_length(right, px_a);
    }
    panic!("calc() multiplies at least one length by a unitless number");
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ReferenceBox {
    MarginBox,
    BorderBox,
    PaddingBox,
    ContentBox,
}

impl ReferenceBox {
    fn parse(text: &str) -> Option<Self> {
        match text {
            "margin-box" => Some(Self::MarginBox),
            "border-box" => Some(Self::BorderBox),
            "padding-box" => Some(Self::PaddingBox),
            "content-box" => Some(Self::ContentBox),
            _ => None,
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct ShapePosition {
    pub x: LengthPercentage,
    pub y: LengthPercentage,
}

impl ShapePosition {
    pub const CENTER: Self = Self {
        x: LengthPercentage::Percent(50.0),
        y: LengthPercentage::Percent(50.0),
    };

    fn lerp(self, other: Self, t: f32) -> Self {
        Self {
            x: self.x.lerp(other.x, t),
            y: self.y.lerp(other.y, t),
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct ShapeCorner {
    pub x: LengthPercentage,
    pub y: LengthPercentage,
}

impl ShapeCorner {
    const ZERO: Self = Self {
        x: LengthPercentage::Px(0.0),
        y: LengthPercentage::Px(0.0),
    };

    fn lerp(self, other: Self, t: f32) -> Self {
        Self {
            x: self.x.lerp(other.x, t),
            y: self.y.lerp(other.y, t),
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct ShapeCorners {
    pub top_left: ShapeCorner,
    pub top_right: ShapeCorner,
    pub bottom_right: ShapeCorner,
    pub bottom_left: ShapeCorner,
}

impl ShapeCorners {
    pub const ZERO: Self = Self {
        top_left: ShapeCorner::ZERO,
        top_right: ShapeCorner::ZERO,
        bottom_right: ShapeCorner::ZERO,
        bottom_left: ShapeCorner::ZERO,
    };

    fn lerp(self, other: Self, t: f32) -> Self {
        Self {
            top_left: self.top_left.lerp(other.top_left, t),
            top_right: self.top_right.lerp(other.top_right, t),
            bottom_right: self.bottom_right.lerp(other.bottom_right, t),
            bottom_left: self.bottom_left.lerp(other.bottom_left, t),
        }
    }

    fn resolve(self, size: Size) -> [(f32, f32); 4] {
        let mut radii = [
            (
                self.top_left.x.resolve(size.width),
                self.top_left.y.resolve(size.height),
            ),
            (
                self.top_right.x.resolve(size.width),
                self.top_right.y.resolve(size.height),
            ),
            (
                self.bottom_right.x.resolve(size.width),
                self.bottom_right.y.resolve(size.height),
            ),
            (
                self.bottom_left.x.resolve(size.width),
                self.bottom_left.y.resolve(size.height),
            ),
        ];
        let mut factor = 1.0_f32;
        let sides_x = [radii[0].0 + radii[1].0, radii[3].0 + radii[2].0];
        let sides_y = [radii[0].1 + radii[3].1, radii[1].1 + radii[2].1];
        for sum in sides_x {
            if sum > size.width && sum > 0.0 {
                factor = factor.min(size.width / sum);
            }
        }
        for sum in sides_y {
            if sum > size.height && sum > 0.0 {
                factor = factor.min(size.height / sum);
            }
        }
        for radius in &mut radii {
            radius.0 = (radius.0 * factor).max(0.0);
            radius.1 = (radius.1 * factor).max(0.0);
        }
        radii
    }

    fn scaled(self, factor: f32) -> Self {
        let corner = |corner: ShapeCorner| ShapeCorner {
            x: corner.x.scaled(factor),
            y: corner.y.scaled(factor),
        };
        Self {
            top_left: corner(self.top_left),
            top_right: corner(self.top_right),
            bottom_right: corner(self.bottom_right),
            bottom_left: corner(self.bottom_left),
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub enum ShapeRadius {
    ClosestSide,
    FarthestSide,
    Length(LengthPercentage),
}

impl ShapeRadius {
    fn lerp(self, other: Self, t: f32) -> Option<Self> {
        match (self, other) {
            (Self::Length(a), Self::Length(b)) => Some(Self::Length(a.lerp(b, t))),
            (a, b) if a == b => Some(a),
            _ => None,
        }
    }

    fn scaled(self, factor: f32) -> Self {
        match self {
            Self::Length(length) => Self::Length(length.scaled(factor)),
            keyword => keyword,
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub enum LineAxisValue {
    Length(LengthPercentage),
    Start,
    Center,
    End,
}

impl LineAxisValue {
    fn lerp(self, other: Self, t: f32) -> Self {
        match (self, other) {
            (Self::Length(a), Self::Length(b)) => Self::Length(a.lerp(b, t)),
            _ if t < 0.5 => self,
            _ => other,
        }
    }

    fn scaled(self, factor: f32) -> Self {
        match self {
            Self::Length(length) => Self::Length(length.scaled(factor)),
            keyword => keyword,
        }
    }

    fn resolve(self, extent: f32) -> f32 {
        match self {
            Self::Length(length) => length.resolve(extent),
            Self::Start => 0.0,
            Self::Center => extent * 0.5,
            Self::End => extent,
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ControlOrigin {
    Start,
    End,
    Origin,
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct RelativeControlPoint {
    pub point: ShapePosition,
    pub origin: ControlOrigin,
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub enum ShapeControlPoint {
    Absolute(ShapePosition),
    Relative(RelativeControlPoint),
}

impl ShapeControlPoint {
    fn lerp(self, other: Self, t: f32) -> Option<Self> {
        match (self, other) {
            (Self::Absolute(a), Self::Absolute(b)) => Some(Self::Absolute(a.lerp(b, t))),
            (
                Self::Relative(RelativeControlPoint {
                    point: a,
                    origin: origin_a,
                }),
                Self::Relative(RelativeControlPoint {
                    point: b,
                    origin: origin_b,
                }),
            ) if origin_a == origin_b => Some(Self::Relative(RelativeControlPoint {
                point: a.lerp(b, t),
                origin: origin_a,
            })),
            _ => None,
        }
    }

    fn scaled(self, factor: f32) -> Self {
        match self {
            Self::Absolute(point) => Self::Absolute(shape_position_scaled(point, factor)),
            Self::Relative(relative) => Self::Relative(RelativeControlPoint {
                point: shape_position_scaled(relative.point, factor),
                origin: relative.origin,
            }),
        }
    }
}

#[derive(Clone, Debug, PartialEq)]
pub enum ShapeCommand {
    Move {
        relative: bool,
        point: ShapePosition,
    },
    Line {
        relative: bool,
        point: ShapePosition,
    },
    HLine {
        relative: bool,
        value: LineAxisValue,
    },
    VLine {
        relative: bool,
        value: LineAxisValue,
    },
    Curve {
        relative: bool,
        end: ShapePosition,
        controls: Vec<ShapeControlPoint>,
    },
    Smooth {
        relative: bool,
        end: ShapePosition,
        control: Option<ShapeControlPoint>,
    },
    Arc {
        relative: bool,
        end: ShapePosition,
        radii: [LengthPercentage; 2],
        sweep: bool,
        large: bool,
        rotation: f32,
    },
    Close,
}

impl ShapeCommand {
    fn lerp(&self, other: &Self, t: f32) -> Option<Self> {
        match (self, other) {
            (
                Self::Move {
                    relative: a,
                    point: pa,
                },
                Self::Move {
                    relative: b,
                    point: pb,
                },
            ) if a == b => Some(Self::Move {
                relative: *a,
                point: pa.lerp(*pb, t),
            }),
            (
                Self::Line {
                    relative: a,
                    point: pa,
                },
                Self::Line {
                    relative: b,
                    point: pb,
                },
            ) if a == b => Some(Self::Line {
                relative: *a,
                point: pa.lerp(*pb, t),
            }),
            (
                Self::HLine {
                    relative: a,
                    value: va,
                },
                Self::HLine {
                    relative: b,
                    value: vb,
                },
            ) if a == b => Some(Self::HLine {
                relative: *a,
                value: va.lerp(*vb, t),
            }),
            (
                Self::VLine {
                    relative: a,
                    value: va,
                },
                Self::VLine {
                    relative: b,
                    value: vb,
                },
            ) if a == b => Some(Self::VLine {
                relative: *a,
                value: va.lerp(*vb, t),
            }),
            (
                Self::Curve {
                    relative: a,
                    end: ea,
                    controls: ca,
                },
                Self::Curve {
                    relative: b,
                    end: eb,
                    controls: cb,
                },
            ) if a == b && ca.len() == cb.len() => {
                let controls: Option<Vec<ShapeControlPoint>> = ca
                    .iter()
                    .zip(cb)
                    .map(|(left, right)| left.lerp(*right, t))
                    .collect();
                Some(Self::Curve {
                    relative: *a,
                    end: ea.lerp(*eb, t),
                    controls: controls?,
                })
            }
            (
                Self::Smooth {
                    relative: a,
                    end: ea,
                    control: ca,
                },
                Self::Smooth {
                    relative: b,
                    end: eb,
                    control: cb,
                },
            ) if a == b && ca.is_none() == cb.is_none() => Some(Self::Smooth {
                relative: *a,
                end: ea.lerp(*eb, t),
                control: match (ca, cb) {
                    (Some(left), Some(right)) => Some(left.lerp(*right, t)?),
                    _ => None,
                },
            }),
            (
                Self::Arc {
                    relative: a,
                    end: ea,
                    radii: ra,
                    sweep: sa,
                    large: la,
                    rotation: roa,
                },
                Self::Arc {
                    relative: b,
                    end: eb,
                    radii: rb,
                    sweep: sb,
                    large: lb,
                    rotation: rob,
                },
            ) if a == b && sa == sb && la == lb => Some(Self::Arc {
                relative: *a,
                end: ea.lerp(*eb, t),
                radii: [ra[0].lerp(rb[0], t), ra[1].lerp(rb[1], t)],
                sweep: *sa,
                large: *la,
                rotation: roa + (rob - roa) * t,
            }),
            (Self::Close, Self::Close) => Some(Self::Close),
            _ => None,
        }
    }

    fn scaled(&self, factor: f32) -> Self {
        match self {
            Self::Move { relative, point } => Self::Move {
                relative: *relative,
                point: shape_position_scaled(*point, factor),
            },
            Self::Line { relative, point } => Self::Line {
                relative: *relative,
                point: shape_position_scaled(*point, factor),
            },
            Self::HLine { relative, value } => Self::HLine {
                relative: *relative,
                value: value.scaled(factor),
            },
            Self::VLine { relative, value } => Self::VLine {
                relative: *relative,
                value: value.scaled(factor),
            },
            Self::Curve {
                relative,
                end,
                controls,
            } => Self::Curve {
                relative: *relative,
                end: shape_position_scaled(*end, factor),
                controls: controls.iter().map(|point| point.scaled(factor)).collect(),
            },
            Self::Smooth {
                relative,
                end,
                control,
            } => Self::Smooth {
                relative: *relative,
                end: shape_position_scaled(*end, factor),
                control: control.map(|point| point.scaled(factor)),
            },
            Self::Arc {
                relative,
                end,
                radii,
                sweep,
                large,
                rotation,
            } => Self::Arc {
                relative: *relative,
                end: shape_position_scaled(*end, factor),
                radii: [radii[0].scaled(factor), radii[1].scaled(factor)],
                sweep: *sweep,
                large: *large,
                rotation: *rotation,
            },
            Self::Close => Self::Close,
        }
    }
}

fn shape_position_scaled(position: ShapePosition, factor: f32) -> ShapePosition {
    ShapePosition {
        x: position.x.scaled(factor),
        y: position.y.scaled(factor),
    }
}

fn resolve_control_point(
    control: ShapeControlPoint,
    start: kurbo::Point,
    end: kurbo::Point,
    origin: Point,
    size: Size,
) -> kurbo::Point {
    match control {
        ShapeControlPoint::Absolute(position) => kurbo::Point::new(
            f64::from(origin.x + position.x.resolve(size.width)),
            f64::from(origin.y + position.y.resolve(size.height)),
        ),
        ShapeControlPoint::Relative(RelativeControlPoint {
            point,
            origin: base,
        }) => {
            let anchor = match base {
                ControlOrigin::Start => start,
                ControlOrigin::End => end,
                ControlOrigin::Origin => {
                    kurbo::Point::new(f64::from(origin.x), f64::from(origin.y))
                }
            };
            kurbo::Point::new(
                anchor.x + f64::from(point.x.resolve(size.width)),
                anchor.y + f64::from(point.y.resolve(size.height)),
            )
        }
    }
}

#[derive(Clone, Debug, PartialEq)]
pub enum BasicShape {
    Inset {
        edges: [LengthPercentage; 4],
        corners: ShapeCorners,
    },
    Circle {
        radius: ShapeRadius,
        center: ShapePosition,
    },
    Ellipse {
        radius_x: ShapeRadius,
        radius_y: ShapeRadius,
        center: ShapePosition,
    },
    Polygon {
        fill_rule: FillRule,
        points: Vec<ShapePosition>,
    },
    Rect {
        edges: [LengthPercentage; 4],
        corners: ShapeCorners,
    },
    Xywh {
        x: LengthPercentage,
        y: LengthPercentage,
        width: LengthPercentage,
        height: LengthPercentage,
        corners: ShapeCorners,
    },
    Path {
        fill_rule: FillRule,
        path: PathData,
    },
    Shape {
        fill_rule: FillRule,
        start: ShapePosition,
        commands: Vec<ShapeCommand>,
    },
}

impl BasicShape {
    pub fn scaled(&self, factor: f32) -> Self {
        match self {
            Self::Inset { edges, corners } => Self::Inset {
                edges: edges.map(|edge| edge.scaled(factor)),
                corners: corners.scaled(factor),
            },
            Self::Circle { radius, center } => Self::Circle {
                radius: radius.scaled(factor),
                center: shape_position_scaled(*center, factor),
            },
            Self::Ellipse {
                radius_x,
                radius_y,
                center,
            } => Self::Ellipse {
                radius_x: radius_x.scaled(factor),
                radius_y: radius_y.scaled(factor),
                center: shape_position_scaled(*center, factor),
            },
            Self::Polygon { fill_rule, points } => Self::Polygon {
                fill_rule: *fill_rule,
                points: points
                    .iter()
                    .map(|point| shape_position_scaled(*point, factor))
                    .collect(),
            },
            Self::Rect { edges, corners } => Self::Rect {
                edges: edges.map(|edge| edge.scaled(factor)),
                corners: corners.scaled(factor),
            },
            Self::Xywh {
                x,
                y,
                width,
                height,
                corners,
            } => Self::Xywh {
                x: x.scaled(factor),
                y: y.scaled(factor),
                width: width.scaled(factor),
                height: height.scaled(factor),
                corners: corners.scaled(factor),
            },
            Self::Path { fill_rule, path } => Self::Path {
                fill_rule: *fill_rule,
                path: path.scaled(factor),
            },
            Self::Shape {
                fill_rule,
                start,
                commands,
            } => Self::Shape {
                fill_rule: *fill_rule,
                start: shape_position_scaled(*start, factor),
                commands: commands
                    .iter()
                    .map(|command| command.scaled(factor))
                    .collect(),
            },
        }
    }

    fn lerp(&self, other: &Self, t: f32) -> Self {
        let discrete = || {
            if t < 0.5 { self.clone() } else { other.clone() }
        };
        match (self, other) {
            (
                Self::Inset {
                    edges: left,
                    corners: lc,
                },
                Self::Inset {
                    edges: right,
                    corners: rc,
                },
            ) => Self::Inset {
                edges: [
                    left[0].lerp(right[0], t),
                    left[1].lerp(right[1], t),
                    left[2].lerp(right[2], t),
                    left[3].lerp(right[3], t),
                ],
                corners: lc.lerp(*rc, t),
            },
            (
                Self::Circle {
                    radius: lr,
                    center: lc,
                },
                Self::Circle {
                    radius: rr,
                    center: rc,
                },
            ) => match lr.lerp(*rr, t) {
                Some(radius) => Self::Circle {
                    radius,
                    center: lc.lerp(*rc, t),
                },
                None => discrete(),
            },
            (
                Self::Ellipse {
                    radius_x: lrx,
                    radius_y: lry,
                    center: lc,
                },
                Self::Ellipse {
                    radius_x: rrx,
                    radius_y: rry,
                    center: rc,
                },
            ) => match (lrx.lerp(*rrx, t), lry.lerp(*rry, t)) {
                (Some(radius_x), Some(radius_y)) => Self::Ellipse {
                    radius_x,
                    radius_y,
                    center: lc.lerp(*rc, t),
                },
                _ => discrete(),
            },
            (
                Self::Polygon {
                    fill_rule: lf,
                    points: lp,
                },
                Self::Polygon {
                    fill_rule: rf,
                    points: rp,
                },
            ) if lf == rf && lp.len() == rp.len() => Self::Polygon {
                fill_rule: *lf,
                points: lp
                    .iter()
                    .zip(rp)
                    .map(|(left, right)| left.lerp(*right, t))
                    .collect(),
            },
            (
                Self::Rect {
                    edges: left,
                    corners: lc,
                },
                Self::Rect {
                    edges: right,
                    corners: rc,
                },
            ) => Self::Rect {
                edges: [
                    left[0].lerp(right[0], t),
                    left[1].lerp(right[1], t),
                    left[2].lerp(right[2], t),
                    left[3].lerp(right[3], t),
                ],
                corners: lc.lerp(*rc, t),
            },
            (
                Self::Xywh {
                    x: lx,
                    y: ly,
                    width: lw,
                    height: lh,
                    corners: lc,
                },
                Self::Xywh {
                    x: rx,
                    y: ry,
                    width: rw,
                    height: rh,
                    corners: rc,
                },
            ) => Self::Xywh {
                x: lx.lerp(*rx, t),
                y: ly.lerp(*ry, t),
                width: lw.lerp(*rw, t),
                height: lh.lerp(*rh, t),
                corners: lc.lerp(*rc, t),
            },
            (
                Self::Path {
                    fill_rule: lf,
                    path: lp,
                },
                Self::Path {
                    fill_rule: rf,
                    path: rp,
                },
            ) if lf == rf => Self::Path {
                fill_rule: *lf,
                path: lp.lerp(rp, t),
            },
            (
                Self::Shape {
                    fill_rule: lf,
                    start: ls,
                    commands: lc,
                },
                Self::Shape {
                    fill_rule: rf,
                    start: rs,
                    commands: rc,
                },
            ) if lf == rf && lc.len() == rc.len() => {
                let commands: Option<Vec<ShapeCommand>> = lc
                    .iter()
                    .zip(rc)
                    .map(|(left, right)| left.lerp(right, t))
                    .collect();
                match commands {
                    Some(commands) => Self::Shape {
                        fill_rule: *lf,
                        start: ls.lerp(*rs, t),
                        commands,
                    },
                    None => discrete(),
                }
            }
            _ => discrete(),
        }
    }

    pub fn resolve(&self, size: Size, origin: Point) -> PathData {
        match self {
            Self::Inset { edges, corners } => {
                let mut top = edges[0].resolve(size.height);
                let mut right = edges[1].resolve(size.width);
                let mut bottom = edges[2].resolve(size.height);
                let mut left = edges[3].resolve(size.width);
                let horizontal = left + right;
                if horizontal > size.width && horizontal > 0.0 {
                    let factor = size.width / horizontal;
                    left *= factor;
                    right *= factor;
                }
                let vertical = top + bottom;
                if vertical > size.height && vertical > 0.0 {
                    let factor = size.height / vertical;
                    top *= factor;
                    bottom *= factor;
                }
                let rect = Rect::new(
                    origin.x + left,
                    origin.y + top,
                    (size.width - left - right).max(0.0),
                    (size.height - top - bottom).max(0.0),
                );
                rounded_rect(rect, corners.resolve(size))
            }
            Self::Circle { radius, center } => {
                let cx = center.x.resolve(size.width);
                let cy = center.y.resolve(size.height);
                let r = match radius {
                    ShapeRadius::ClosestSide => cx
                        .min(size.width - cx)
                        .min(cy)
                        .min(size.height - cy)
                        .max(0.0),
                    ShapeRadius::FarthestSide => cx
                        .max(size.width - cx)
                        .max(cy)
                        .max(size.height - cy)
                        .max(0.0),
                    ShapeRadius::Length(length) => {
                        let (px, percent) = length.components();
                        px + (size.width.hypot(size.height) / 2.0_f32.sqrt()) * percent / 100.0
                    }
                };
                ellipse_path(
                    origin.x + cx,
                    origin.y + cy,
                    r,
                    r.max(0.0),
                    FillRule::NonZero,
                )
            }
            Self::Ellipse {
                radius_x,
                radius_y,
                center,
            } => {
                let cx = center.x.resolve(size.width);
                let cy = center.y.resolve(size.height);
                let resolve =
                    |radius: ShapeRadius, centered: f32, extent: f32, rx: bool| match radius {
                        ShapeRadius::ClosestSide => centered.min(extent - centered).max(0.0),
                        ShapeRadius::FarthestSide => centered.max(extent - centered).max(0.0),
                        ShapeRadius::Length(length) => {
                            let (px, percent) = length.components();
                            let dimension = if rx { size.width } else { size.height };
                            px + dimension * percent / 100.0
                        }
                    };
                let rx = resolve(*radius_x, cx, size.width, true);
                let ry = resolve(*radius_y, cy, size.height, false);
                ellipse_path(
                    origin.x + cx,
                    origin.y + cy,
                    rx.max(0.0),
                    ry.max(0.0),
                    FillRule::NonZero,
                )
            }
            Self::Polygon { fill_rule, points } => {
                let mut elements = Vec::new();
                for (index, point) in points.iter().enumerate() {
                    let x = origin.x + point.x.resolve(size.width);
                    let y = origin.y + point.y.resolve(size.height);
                    if index == 0 {
                        elements.push(PathEl::MoveTo(kurbo::Point::new(
                            f64::from(x),
                            f64::from(y),
                        )));
                    } else {
                        elements.push(PathEl::LineTo(kurbo::Point::new(
                            f64::from(x),
                            f64::from(y),
                        )));
                    }
                }
                if !points.is_empty() {
                    elements.push(PathEl::ClosePath);
                }
                PathData::from_elements(elements, *fill_rule)
            }
            Self::Rect { edges, corners } => {
                let top = edges[0].resolve(size.height);
                let right = edges[1].resolve(size.width);
                let bottom = edges[2].resolve(size.height);
                let left = edges[3].resolve(size.width);
                let rect = Rect::new(
                    origin.x + left,
                    origin.y + top,
                    (right - left).max(0.0),
                    (bottom - top).max(0.0),
                );
                rounded_rect(rect, corners.resolve(size))
            }
            Self::Xywh {
                x,
                y,
                width,
                height,
                corners,
            } => {
                let left = x.resolve(size.width);
                let top = y.resolve(size.height);
                let w = width.resolve(size.width).max(0.0);
                let h = height.resolve(size.height).max(0.0);
                let rect = Rect::new(origin.x + left, origin.y + top, w, h);
                let local_size = Size::new(w, h);
                rounded_rect(rect, corners.resolve(local_size))
            }
            Self::Path { path, .. } => path.translated(origin.x, origin.y),
            Self::Shape {
                fill_rule,
                start,
                commands,
            } => {
                let mut path = BezPath::new();
                let mut current = kurbo::Point::new(
                    f64::from(origin.x + start.x.resolve(size.width)),
                    f64::from(origin.y + start.y.resolve(size.height)),
                );
                let mut subpath_start = current;
                let mut last_control: Option<kurbo::Point> = None;
                path.move_to(current);
                let to_point = |position: ShapePosition| {
                    kurbo::Point::new(
                        f64::from(origin.x + position.x.resolve(size.width)),
                        f64::from(origin.y + position.y.resolve(size.height)),
                    )
                };
                for command in commands {
                    match command {
                        ShapeCommand::Move { relative, point } => {
                            let mut target = to_point(*point);
                            if *relative {
                                target.x += current.x;
                                target.y += current.y;
                            }
                            current = target;
                            subpath_start = target;
                            last_control = None;
                            path.move_to(current);
                        }
                        ShapeCommand::Line { relative, point } => {
                            let mut target = to_point(*point);
                            if *relative {
                                target.x += current.x;
                                target.y += current.y;
                            }
                            current = target;
                            last_control = None;
                            path.line_to(current);
                        }
                        ShapeCommand::HLine { relative, value } => {
                            let target = if *relative {
                                current.x + f64::from(value.resolve(size.width))
                            } else {
                                f64::from(origin.x + value.resolve(size.width))
                            };
                            current = kurbo::Point::new(target, current.y);
                            last_control = None;
                            path.line_to(current);
                        }
                        ShapeCommand::VLine { relative, value } => {
                            let target = if *relative {
                                current.y + f64::from(value.resolve(size.height))
                            } else {
                                f64::from(origin.y + value.resolve(size.height))
                            };
                            current = kurbo::Point::new(current.x, target);
                            last_control = None;
                            path.line_to(current);
                        }
                        ShapeCommand::Curve {
                            relative,
                            end,
                            controls,
                        } => {
                            let start = current;
                            let mut target = to_point(*end);
                            if *relative {
                                target.x += current.x;
                                target.y += current.y;
                            }
                            let control_points: Vec<kurbo::Point> = controls
                                .iter()
                                .map(|control| {
                                    resolve_control_point(*control, start, target, origin, size)
                                })
                                .collect();
                            match control_points.as_slice() {
                                [control] => path.quad_to(*control, target),
                                [first, second] => path.curve_to(*first, *second, target),
                                _ => panic!("a shape curve declares one or two control points"),
                            }
                            last_control = control_points.last().copied();
                            current = target;
                        }
                        ShapeCommand::Smooth {
                            relative,
                            end,
                            control,
                        } => {
                            let start = current;
                            let mut target = to_point(*end);
                            if *relative {
                                target.x += current.x;
                                target.y += current.y;
                            }
                            let reflected = last_control.map_or(current, |last| {
                                kurbo::Point::new(
                                    2.0 * current.x - last.x,
                                    2.0 * current.y - last.y,
                                )
                            });
                            match control {
                                Some(control) => {
                                    let control = resolve_control_point(
                                        *control, start, target, origin, size,
                                    );
                                    path.curve_to(reflected, control, target);
                                    last_control = Some(control);
                                }
                                None => {
                                    path.quad_to(reflected, target);
                                    last_control = Some(reflected);
                                }
                            }
                            current = target;
                        }
                        ShapeCommand::Arc {
                            relative,
                            end,
                            radii,
                            sweep,
                            large,
                            rotation,
                        } => {
                            let mut target = to_point(*end);
                            if *relative {
                                target.x += current.x;
                                target.y += current.y;
                            }
                            let rx = radii[0].resolve(size.width).abs().max(1e-4);
                            let ry = radii[1].resolve(size.height).abs().max(1e-4);
                            let arc = SvgArc {
                                from: current,
                                to: target,
                                radii: kurbo::Vec2::new(f64::from(rx), f64::from(ry)),
                                x_rotation: f64::from(*rotation).to_radians(),
                                large_arc: *large,
                                sweep: *sweep,
                            };
                            match Arc::from_svg_arc(&arc) {
                                Some(arc) => {
                                    for element in arc.append_iter(0.05) {
                                        path.push(element);
                                    }
                                }
                                None => path.line_to(target),
                            }
                            current = target;
                            last_control = None;
                        }
                        ShapeCommand::Close => {
                            path.close_path();
                            current = subpath_start;
                            last_control = None;
                        }
                    }
                }
                PathData::from_path(path, *fill_rule)
            }
        }
    }
}

#[derive(Clone, Debug, PartialEq)]
pub struct ClipPath {
    pub reference: ReferenceBox,
    pub shape: BasicShape,
}

impl ClipPath {
    pub fn parse(text: &str) -> Self {
        let trimmed = text.trim();
        assert!(!trimmed.is_empty(), "a clip path is not empty");
        if !trimmed.contains('(') {
            if let Some(reference) = ReferenceBox::parse(trimmed) {
                return Self {
                    reference,
                    shape: BasicShape::Inset {
                        edges: [LengthPercentage::Px(0.0); 4],
                        corners: ShapeCorners::ZERO,
                    },
                };
            }
            return Self {
                reference: ReferenceBox::BorderBox,
                shape: BasicShape::Path {
                    fill_rule: FillRule::NonZero,
                    path: PathData::parse(trimmed),
                },
            };
        }
        let parts = top_level_tokens(trimmed);
        let mut reference = ReferenceBox::BorderBox;
        let mut shape = None;
        for part in parts {
            if let Some(box_kind) = ReferenceBox::parse(part) {
                assert_eq!(
                    reference,
                    ReferenceBox::BorderBox,
                    "a clip path names one reference box"
                );
                reference = box_kind;
                continue;
            }
            let (name, inner) = split_function(part);
            shape = Some(parse_basic_shape(name, inner));
        }
        let shape = shape.expect("a clip path declares a basic shape");
        Self { reference, shape }
    }

    pub fn resolve(&self, border_box: Rect, reference_box: Rect) -> PathData {
        let origin = Point::new(
            reference_box.origin.x - border_box.origin.x,
            reference_box.origin.y - border_box.origin.y,
        );
        self.shape.resolve(reference_box.size, origin)
    }

    pub fn scaled(&self, factor: f32) -> Self {
        Self {
            reference: self.reference,
            shape: self.shape.scaled(factor),
        }
    }

    pub fn lerp(&self, other: &Self, t: f32) -> Self {
        if self.reference != other.reference {
            return if t < 0.5 { self.clone() } else { other.clone() };
        }
        Self {
            reference: self.reference,
            shape: self.shape.lerp(&other.shape, t),
        }
    }
}

fn split_function(token: &str) -> (&str, &str) {
    let open = token
        .find('(')
        .unwrap_or_else(|| panic!("a basic shape is a function: {token:?}"));
    let close = token
        .rfind(')')
        .unwrap_or_else(|| panic!("a basic shape closes its parenthesis: {token:?}"));
    assert_eq!(
        close,
        token.len() - 1,
        "a basic shape function has no trailing tokens: {token:?}"
    );
    (token[..open].trim(), &token[open + 1..close])
}

fn top_level_tokens(source: &str) -> Vec<&str> {
    let mut tokens = Vec::new();
    let mut depth = 0usize;
    let mut quote: Option<char> = None;
    let mut start = None;
    for (index, character) in source.char_indices() {
        if let Some(active) = quote {
            if character == active {
                quote = None;
            }
            continue;
        }
        match character {
            '"' | '\'' => {
                quote = Some(character);
                start.get_or_insert(index);
            }
            '(' => {
                depth += 1;
                start.get_or_insert(index);
            }
            ')' => {
                depth = depth
                    .checked_sub(1)
                    .expect("basic shape parentheses balance");
                start.get_or_insert(index);
            }
            c if c.is_whitespace() && depth == 0 => {
                if let Some(begin) = start.take() {
                    tokens.push(source[begin..index].trim());
                }
            }
            _ => {
                start.get_or_insert(index);
            }
        }
    }
    assert_eq!(depth, 0, "basic shape parentheses balance: {source:?}");
    assert!(quote.is_none(), "basic shape quotes terminate: {source:?}");
    if let Some(begin) = start {
        tokens.push(source[begin..].trim());
    }
    tokens
        .into_iter()
        .filter(|token| !token.is_empty())
        .collect()
}

fn split_commas(source: &str) -> Vec<&str> {
    let mut parts = Vec::new();
    let mut depth = 0usize;
    let mut quote: Option<char> = None;
    let mut start = 0usize;
    for (index, character) in source.char_indices() {
        if let Some(active) = quote {
            if character == active {
                quote = None;
            }
            continue;
        }
        match character {
            '"' | '\'' => quote = Some(character),
            '(' => depth += 1,
            ')' => {
                depth = depth
                    .checked_sub(1)
                    .expect("basic shape parentheses balance");
            }
            ',' if depth == 0 => {
                parts.push(source[start..index].trim());
                start = index + 1;
            }
            _ => {}
        }
    }
    assert_eq!(depth, 0, "basic shape parentheses balance: {source:?}");
    parts.push(source[start..].trim());
    parts
}

fn words(source: &str) -> Vec<&str> {
    let mut tokens = Vec::new();
    let mut start = None;
    let mut depth = 0usize;
    let mut quote: Option<char> = None;
    for (index, character) in source.char_indices() {
        if let Some(active) = quote {
            start.get_or_insert(index);
            if character == active {
                quote = None;
            }
            continue;
        }
        match character {
            '"' | '\'' => {
                quote = Some(character);
                start.get_or_insert(index);
            }
            '(' => {
                depth += 1;
                start.get_or_insert(index);
            }
            ')' => {
                depth = depth
                    .checked_sub(1)
                    .expect("basic shape parentheses balance");
                start.get_or_insert(index);
            }
            '/' if depth == 0 => {
                if let Some(begin) = start.take() {
                    tokens.push(source[begin..index].trim());
                }
                tokens.push("/");
            }
            character if character.is_whitespace() && depth == 0 => {
                if let Some(begin) = start.take() {
                    tokens.push(source[begin..index].trim());
                }
            }
            _ => {
                start.get_or_insert(index);
            }
        }
    }
    assert_eq!(depth, 0, "basic shape parentheses balance: {source:?}");
    assert!(quote.is_none(), "basic shape quotes terminate: {source:?}");
    if let Some(begin) = start {
        tokens.push(source[begin..].trim());
    }
    tokens
        .into_iter()
        .filter(|token| !token.is_empty())
        .collect()
}

fn parse_length_percentage(token: &str) -> LengthPercentage {
    LengthPercentage::parse(token)
        .unwrap_or_else(|| panic!("expected a length or percentage, found {token:?}"))
}

fn parse_position(tokens: &[&str]) -> ShapePosition {
    assert!(
        !tokens.is_empty() && tokens.len() <= 2,
        "a position declares one or two tokens: {tokens:?}"
    );
    if tokens.len() == 1 {
        return match tokens[0] {
            "center" => ShapePosition::CENTER,
            "left" => ShapePosition {
                x: LengthPercentage::Percent(0.0),
                y: LengthPercentage::Percent(50.0),
            },
            "right" => ShapePosition {
                x: LengthPercentage::Percent(100.0),
                y: LengthPercentage::Percent(50.0),
            },
            "top" => ShapePosition {
                x: LengthPercentage::Percent(50.0),
                y: LengthPercentage::Percent(0.0),
            },
            "bottom" => ShapePosition {
                x: LengthPercentage::Percent(50.0),
                y: LengthPercentage::Percent(100.0),
            },
            other => panic!("a single position token is a keyword, found {other:?}"),
        };
    }
    let first = tokens[0];
    let second = tokens[1];
    let first_y = matches!(first, "top" | "bottom");
    let second_x = matches!(second, "left" | "right");
    let second_y = matches!(second, "top" | "bottom");
    let first_x = matches!(first, "left" | "right");
    if (first_y && !second_y) || (second_x && !first_x) {
        return ShapePosition {
            x: parse_axis(second, true),
            y: parse_axis(first, false),
        };
    }
    ShapePosition {
        x: parse_axis(first, true),
        y: parse_axis(second, false),
    }
}

fn parse_axis(token: &str, horizontal: bool) -> LengthPercentage {
    match token {
        "left" | "top" => LengthPercentage::Percent(0.0),
        "right" | "bottom" => LengthPercentage::Percent(100.0),
        "center" => LengthPercentage::Percent(50.0),
        other => {
            let value = parse_length_percentage(other);
            let _ = horizontal;
            value
        }
    }
}

fn parse_corner_radii(tokens: &[&str]) -> ShapeCorners {
    assert!(
        (1..=4).contains(&tokens.len()),
        "a corner radius declares one to four values: {tokens:?}"
    );
    let values: Vec<LengthPercentage> = tokens
        .iter()
        .map(|token| parse_length_percentage(token))
        .collect();
    let corner = |value: LengthPercentage| ShapeCorner { x: value, y: value };
    let (top_left, top_right, bottom_right, bottom_left) = match values.as_slice() {
        [all] => (corner(*all), corner(*all), corner(*all), corner(*all)),
        [first, second] => (
            corner(*first),
            corner(*second),
            corner(*first),
            corner(*second),
        ),
        [first, second, third] => (
            corner(*first),
            corner(*second),
            corner(*third),
            corner(*second),
        ),
        [first, second, third, fourth] => (
            corner(*first),
            corner(*second),
            corner(*third),
            corner(*fourth),
        ),
        _ => unreachable!("corner radius counts are validated"),
    };
    ShapeCorners {
        top_left,
        top_right,
        bottom_right,
        bottom_left,
    }
}

fn parse_radius(token: &str) -> ShapeRadius {
    match token {
        "closest-side" => ShapeRadius::ClosestSide,
        "farthest-side" => ShapeRadius::FarthestSide,
        other => ShapeRadius::Length(parse_length_percentage(other)),
    }
}

fn parse_at_index(tokens: &[&str]) -> Option<usize> {
    tokens.iter().position(|token| *token == "at")
}

fn parse_round_split<'a>(tokens: &'a [&'a str]) -> (Vec<&'a str>, ShapeCorners) {
    match tokens.iter().position(|token| *token == "round") {
        Some(index) => (
            tokens[..index].to_vec(),
            parse_corner_radii(&tokens[index + 1..]),
        ),
        None => (tokens.to_vec(), ShapeCorners::ZERO),
    }
}

fn expand_edges(tokens: &[&str]) -> [LengthPercentage; 4] {
    assert!(
        (1..=4).contains(&tokens.len()),
        "an edge shorthand declares one to four values: {tokens:?}"
    );
    let values: Vec<LengthPercentage> = tokens
        .iter()
        .map(|token| parse_length_percentage(token))
        .collect();
    match values.as_slice() {
        [all] => [*all, *all, *all, *all],
        [vertical, horizontal] => [*vertical, *horizontal, *vertical, *horizontal],
        [top, horizontal, bottom] => [*top, *horizontal, *bottom, *horizontal],
        [top, right, bottom, left] => [*top, *right, *bottom, *left],
        _ => unreachable!("edge counts are validated"),
    }
}

fn parse_basic_shape(name: &str, inner: &str) -> BasicShape {
    match name {
        "inset" => {
            let tokens = words(inner);
            let (offsets, corners) = parse_round_split(&tokens);
            BasicShape::Inset {
                edges: expand_edges(&offsets),
                corners,
            }
        }
        "circle" => {
            let tokens = words(inner);
            let (radius, center) = match parse_at_index(&tokens) {
                Some(index) => {
                    let radius_tokens = &tokens[..index];
                    assert!(
                        radius_tokens.len() <= 1,
                        "circle declares at most one radius: {inner:?}"
                    );
                    let radius = radius_tokens
                        .first()
                        .map_or(ShapeRadius::ClosestSide, |token| parse_radius(token));
                    (radius, parse_position(&tokens[index + 1..]))
                }
                None => {
                    let radius = tokens
                        .first()
                        .map_or(ShapeRadius::ClosestSide, |token| parse_radius(token));
                    assert!(
                        tokens.len() <= 1,
                        "circle declares at most one radius: {inner:?}"
                    );
                    (radius, ShapePosition::CENTER)
                }
            };
            BasicShape::Circle { radius, center }
        }
        "ellipse" => {
            let tokens = words(inner);
            let (radius_tokens, center) = match parse_at_index(&tokens) {
                Some(index) => (&tokens[..index], parse_position(&tokens[index + 1..])),
                None => (&tokens[..], ShapePosition::CENTER),
            };
            assert!(
                radius_tokens.len() <= 2,
                "ellipse declares at most two radii: {inner:?}"
            );
            let radius_x = radius_tokens
                .first()
                .map_or(ShapeRadius::ClosestSide, |token| parse_radius(token));
            let radius_y = radius_tokens
                .get(1)
                .map_or(radius_x, |token| parse_radius(token));
            BasicShape::Ellipse {
                radius_x,
                radius_y,
                center,
            }
        }
        "polygon" => {
            let mut segments = split_commas(inner);
            let mut fill_rule = FillRule::NonZero;
            if let Some(first) = segments.first() {
                let first_tokens = words(first);
                if let Some(token) = first_tokens.first()
                    && matches!(*token, "nonzero" | "evenodd")
                {
                    fill_rule = FillRule::parse(token);
                    let remaining = &first_tokens[1..];
                    if remaining.is_empty() {
                        segments.remove(0);
                    } else {
                        segments[0] = "";
                        let mut points = vec![parse_position(remaining)];
                        points.extend(
                            segments[1..]
                                .iter()
                                .map(|segment| parse_position(&words(segment))),
                        );
                        return BasicShape::Polygon { fill_rule, points };
                    }
                }
            }
            let points: Vec<ShapePosition> = segments
                .iter()
                .filter(|segment| !segment.is_empty())
                .map(|segment| parse_position(&words(segment)))
                .collect();
            assert!(!points.is_empty(), "a polygon declares at least one point");
            BasicShape::Polygon { fill_rule, points }
        }
        "rect" => {
            let tokens = words(inner);
            let (edges, corners) = parse_round_split(&tokens);
            assert_eq!(edges.len(), 4, "rect declares top, right, bottom and left");
            let parse_edge = |token: &str, automatic: LengthPercentage| {
                if token == "auto" {
                    automatic
                } else {
                    parse_length_percentage(token)
                }
            };
            BasicShape::Rect {
                edges: [
                    parse_edge(edges[0], LengthPercentage::Percent(0.0)),
                    parse_edge(edges[1], LengthPercentage::Percent(100.0)),
                    parse_edge(edges[2], LengthPercentage::Percent(100.0)),
                    parse_edge(edges[3], LengthPercentage::Percent(0.0)),
                ],
                corners,
            }
        }
        "xywh" => {
            let tokens = words(inner);
            let (values, corners) = parse_round_split(&tokens);
            assert_eq!(values.len(), 4, "xywh declares x, y, width and height");
            BasicShape::Xywh {
                x: parse_length_percentage(values[0]),
                y: parse_length_percentage(values[1]),
                width: parse_length_percentage(values[2]),
                height: parse_length_percentage(values[3]),
                corners,
            }
        }
        "path" => {
            let quote = inner
                .find(['"', '\''])
                .unwrap_or_else(|| panic!("path declares a quoted path string: {inner:?}"));
            let marker = inner.as_bytes()[quote] as char;
            let rest = &inner[quote + 1..];
            let end = rest
                .find(marker)
                .unwrap_or_else(|| panic!("path quotes its path data: {inner:?}"));
            let prefix = inner[..quote].trim().trim_end_matches(',').trim();
            let fill_rule = if prefix.is_empty() {
                FillRule::NonZero
            } else {
                FillRule::parse(prefix)
            };
            let svg = &rest[..end];
            assert!(
                rest[end + 1..].trim().is_empty(),
                "path declares only its fill rule and path data"
            );
            BasicShape::Path {
                fill_rule,
                path: PathData::parse_with_fill_rule(svg, fill_rule),
            }
        }
        "shape" => parse_shape_function(inner),
        other => panic!("unknown basic shape {other:?}"),
    }
}

fn parse_direction(token: &str) -> bool {
    match token {
        "to" => false,
        "by" => true,
        other => panic!("a shape command declares to or by, found {other:?}"),
    }
}

fn parse_control_point(tokens: &[&str], relative_end: bool) -> ShapeControlPoint {
    let from = tokens.iter().position(|token| *token == "from");
    match from {
        Some(index) => {
            assert_eq!(
                index, 2,
                "a relative control point declares two coordinates before from: {tokens:?}"
            );
            assert_eq!(
                tokens.len(),
                4,
                "a relative control point declares one reference after from: {tokens:?}"
            );
            let point = zero_based_control_position(&tokens[..2]);
            let origin = match tokens[3] {
                "start" => ControlOrigin::Start,
                "end" => ControlOrigin::End,
                "origin" => ControlOrigin::Origin,
                other => {
                    panic!("a relative control point references start, end or origin: {other:?}")
                }
            };
            ShapeControlPoint::Relative(RelativeControlPoint { point, origin })
        }
        None if relative_end => ShapeControlPoint::Relative(RelativeControlPoint {
            point: zero_based_control_position(tokens),
            origin: ControlOrigin::Start,
        }),
        None => ShapeControlPoint::Absolute(parse_position(tokens)),
    }
}

fn zero_based_control_position(tokens: &[&str]) -> ShapePosition {
    assert_eq!(
        tokens.len(),
        2,
        "a coordinate pair declares two coordinates: {tokens:?}"
    );
    ShapePosition {
        x: parse_length_percentage(tokens[0]),
        y: parse_length_percentage(tokens[1]),
    }
}

fn parse_axis_value(token: &str, horizontal: bool) -> LineAxisValue {
    match (horizontal, token) {
        (true, "left" | "x-start") | (false, "top" | "y-start") => LineAxisValue::Start,
        (true, "right" | "x-end") | (false, "bottom" | "y-end") => LineAxisValue::End,
        (_, "center") => LineAxisValue::Center,
        (_, other) => LineAxisValue::Length(parse_length_percentage(other)),
    }
}

fn parse_shape_command(source: &str) -> ShapeCommand {
    let tokens = words(source);
    assert!(!tokens.is_empty(), "a shape command is not empty");
    match tokens[0] {
        "close" => {
            assert_eq!(tokens.len(), 1, "close takes no arguments");
            ShapeCommand::Close
        }
        "move" | "line" => {
            let name = tokens[0];
            assert!(tokens.len() >= 3, "{name} declares a direction and point");
            let relative = parse_direction(tokens[1]);
            let point = parse_position(&tokens[2..]);
            if name == "move" {
                ShapeCommand::Move { relative, point }
            } else {
                ShapeCommand::Line { relative, point }
            }
        }
        name @ ("hline" | "vline") => {
            assert_eq!(tokens.len(), 3, "{name} declares a direction and value");
            let relative = parse_direction(tokens[1]);
            let horizontal = name == "hline";
            let value = if relative {
                LineAxisValue::Length(parse_length_percentage(tokens[2]))
            } else {
                parse_axis_value(tokens[2], horizontal)
            };
            if horizontal {
                ShapeCommand::HLine { relative, value }
            } else {
                ShapeCommand::VLine { relative, value }
            }
        }
        "curve" => {
            assert!(
                tokens.len() >= 6,
                "curve declares a direction, end and controls"
            );
            let relative = parse_direction(tokens[1]);
            let with = tokens
                .iter()
                .position(|token| *token == "with")
                .expect("curve declares control points with with");
            let end = parse_position(&tokens[2..with]);
            let control_tokens = &tokens[with + 1..];
            let mut groups: Vec<&[&str]> = Vec::new();
            let mut start = 0usize;
            for (index, token) in control_tokens.iter().enumerate() {
                if *token == "/" {
                    groups.push(&control_tokens[start..index]);
                    start = index + 1;
                }
            }
            groups.push(&control_tokens[start..]);
            assert!(
                groups.len() <= 2,
                "curve declares one quadratic or two cubic control points"
            );
            let controls: Vec<ShapeControlPoint> = groups
                .iter()
                .map(|group| parse_control_point(group, relative))
                .collect();
            ShapeCommand::Curve {
                relative,
                end,
                controls,
            }
        }
        "smooth" => {
            assert!(tokens.len() >= 3, "smooth declares a direction and end");
            let relative = parse_direction(tokens[1]);
            let with = tokens.iter().position(|token| *token == "with");
            let (end, control) = match with {
                Some(index) => (
                    parse_position(&tokens[2..index]),
                    Some(parse_control_point(&tokens[index + 1..], relative)),
                ),
                None => (parse_position(&tokens[2..]), None),
            };
            ShapeCommand::Smooth {
                relative,
                end,
                control,
            }
        }
        "arc" => {
            assert!(tokens.len() >= 5, "arc declares an endpoint and radius");
            let relative = parse_direction(tokens[1]);
            let of = tokens
                .iter()
                .position(|token| *token == "of")
                .expect("arc declares radii with of");
            let end = parse_position(&tokens[2..of]);
            let mut radii: Vec<LengthPercentage> = Vec::new();
            let mut sweep = false;
            let mut large = false;
            let mut rotation = 0.0_f32;
            let mut index = of + 1;
            while index < tokens.len() {
                match tokens[index] {
                    "cw" => {
                        sweep = true;
                        index += 1;
                    }
                    "ccw" => {
                        sweep = false;
                        index += 1;
                    }
                    "large" => {
                        large = true;
                        index += 1;
                    }
                    "small" => {
                        large = false;
                        index += 1;
                    }
                    "rotate" => {
                        let angle = tokens.get(index + 1).expect("arc rotate declares an angle");
                        let number = angle.strip_suffix("deg").unwrap_or(angle);
                        rotation = number
                            .parse()
                            .unwrap_or_else(|_| panic!("invalid arc rotation {angle:?}"));
                        index += 2;
                    }
                    token => {
                        radii.push(parse_length_percentage(token));
                        index += 1;
                    }
                }
            }
            assert!(
                (1..=2).contains(&radii.len()),
                "arc declares one or two radii: {source:?}"
            );
            let second = radii.get(1).copied().unwrap_or(radii[0]);
            ShapeCommand::Arc {
                relative,
                end,
                radii: [radii[0], second],
                sweep,
                large,
                rotation,
            }
        }
        other => panic!("unknown shape command {other:?}"),
    }
}

fn parse_shape_function(inner: &str) -> BasicShape {
    let mut segments = split_commas(inner);
    assert!(!segments.is_empty(), "shape declares a starting point");
    let first = segments.remove(0);
    let mut tokens = words(first);
    let mut fill_rule = FillRule::NonZero;
    if let Some(token) = tokens.first()
        && matches!(*token, "nonzero" | "evenodd")
    {
        fill_rule = FillRule::parse(token);
        tokens.remove(0);
    }
    assert_eq!(
        tokens.first().copied(),
        Some("from"),
        "shape starts with a from position"
    );
    let start = parse_position(&tokens[1..]);
    let commands = segments
        .iter()
        .filter(|segment| !segment.is_empty())
        .map(|segment| parse_shape_command(segment))
        .collect();
    BasicShape::Shape {
        fill_rule,
        start,
        commands,
    }
}

fn rounded_rect(rect: Rect, radii: [(f32, f32); 4]) -> PathData {
    let x0 = rect.origin.x;
    let y0 = rect.origin.y;
    let x1 = rect.right();
    let y1 = rect.bottom();
    let [(tlx, tly), (trx, try_), (brx, bry), (blx, bly)] = radii;
    let push = |elements: &mut Vec<PathEl>, x: f32, y: f32| {
        elements.push(PathEl::MoveTo(kurbo::Point::new(
            f64::from(x),
            f64::from(y),
        )));
    };
    let line = |elements: &mut Vec<PathEl>, x: f32, y: f32| {
        elements.push(PathEl::LineTo(kurbo::Point::new(
            f64::from(x),
            f64::from(y),
        )));
    };
    let curve = |elements: &mut Vec<PathEl>, c1: (f32, f32), c2: (f32, f32), end: (f32, f32)| {
        elements.push(PathEl::CurveTo(
            kurbo::Point::new(f64::from(c1.0), f64::from(c1.1)),
            kurbo::Point::new(f64::from(c2.0), f64::from(c2.1)),
            kurbo::Point::new(f64::from(end.0), f64::from(end.1)),
        ));
    };
    let mut elements = Vec::new();
    push(&mut elements, x0 + tlx, y0);
    line(&mut elements, x1 - trx, y0);
    if trx > 0.0 && try_ > 0.0 {
        curve(
            &mut elements,
            (x1 - trx + KAPPA * trx, y0),
            (x1, y0 + try_ - KAPPA * try_),
            (x1, y0 + try_),
        );
    }
    line(&mut elements, x1, y1 - bry);
    if brx > 0.0 && bry > 0.0 {
        curve(
            &mut elements,
            (x1, y1 - bry + KAPPA * bry),
            (x1 - brx + KAPPA * brx, y1),
            (x1 - brx, y1),
        );
    }
    line(&mut elements, x0 + blx, y1);
    if blx > 0.0 && bly > 0.0 {
        curve(
            &mut elements,
            (x0 + blx - KAPPA * blx, y1),
            (x0, y1 - bly + KAPPA * bly),
            (x0, y1 - bly),
        );
    }
    line(&mut elements, x0, y0 + tly);
    if tlx > 0.0 && tly > 0.0 {
        curve(
            &mut elements,
            (x0, y0 + tly - KAPPA * tly),
            (x0 + tlx - KAPPA * tlx, y0),
            (x0 + tlx, y0),
        );
    }
    elements.push(PathEl::ClosePath);
    PathData::from_elements(elements, FillRule::NonZero)
}

fn ellipse_path(cx: f32, cy: f32, rx: f32, ry: f32, fill_rule: FillRule) -> PathData {
    let kx = KAPPA * rx;
    let ky = KAPPA * ry;
    let elements = vec![
        PathEl::MoveTo(kurbo::Point::new(f64::from(cx + rx), f64::from(cy))),
        PathEl::CurveTo(
            kurbo::Point::new(f64::from(cx + rx), f64::from(cy + ky)),
            kurbo::Point::new(f64::from(cx + kx), f64::from(cy + ry)),
            kurbo::Point::new(f64::from(cx), f64::from(cy + ry)),
        ),
        PathEl::CurveTo(
            kurbo::Point::new(f64::from(cx - kx), f64::from(cy + ry)),
            kurbo::Point::new(f64::from(cx - rx), f64::from(cy + ky)),
            kurbo::Point::new(f64::from(cx - rx), f64::from(cy)),
        ),
        PathEl::CurveTo(
            kurbo::Point::new(f64::from(cx - rx), f64::from(cy - ky)),
            kurbo::Point::new(f64::from(cx - kx), f64::from(cy - ry)),
            kurbo::Point::new(f64::from(cx), f64::from(cy - ry)),
        ),
        PathEl::CurveTo(
            kurbo::Point::new(f64::from(cx + kx), f64::from(cy - ry)),
            kurbo::Point::new(f64::from(cx + rx), f64::from(cy - ky)),
            kurbo::Point::new(f64::from(cx + rx), f64::from(cy)),
        ),
        PathEl::ClosePath,
    ];
    PathData::from_elements(elements, fill_rule)
}

pub fn reference_box_rect(
    rect: Rect,
    reference: ReferenceBox,
    border: Edges,
    padding: Edges,
    margin: Edges,
) -> Rect {
    match reference {
        ReferenceBox::BorderBox => rect,
        ReferenceBox::PaddingBox => rect.inset(border),
        ReferenceBox::ContentBox => rect.inset(Edges::new(
            border.top + padding.top,
            border.right + padding.right,
            border.bottom + padding.bottom,
            border.left + padding.left,
        )),
        ReferenceBox::MarginBox => Rect::new(
            rect.origin.x - margin.left,
            rect.origin.y - margin.top,
            rect.size.width + margin.left + margin.right,
            rect.size.height + margin.top + margin.bottom,
        ),
    }
}
