#[derive(Clone, Copy, Debug, PartialEq)]
pub struct CornerShape(f32);

impl CornerShape {
    pub const SQUARE: Self = Self(f32::INFINITY);
    pub const ROUND: Self = Self(1.0);
    pub const SQUIRCLE: Self = Self(2.0);
    pub const BEVEL: Self = Self(0.0);
    pub const SCOOP: Self = Self(-1.0);
    pub const NOTCH: Self = Self(f32::NEG_INFINITY);

    pub fn superellipse(k: f32) -> Self {
        assert!(!k.is_nan(), "a superellipse parameter is a number");
        Self(k)
    }

    pub fn parse(text: &str) -> Self {
        let trimmed = text.trim();
        match trimmed {
            "round" => Self::ROUND,
            "squircle" => Self::SQUIRCLE,
            "bevel" => Self::BEVEL,
            "scoop" => Self::SCOOP,
            "notch" => Self::NOTCH,
            "square" => Self::SQUARE,
            other => {
                let inner = other
                    .strip_prefix("superellipse(")
                    .and_then(|rest| rest.strip_suffix(')'))
                    .unwrap_or_else(|| panic!("unknown corner shape {other:?}"))
                    .trim();
                let value = match inner {
                    "infinity" => f32::INFINITY,
                    "-infinity" => f32::NEG_INFINITY,
                    number => number
                        .parse::<f32>()
                        .unwrap_or_else(|_| panic!("invalid superellipse parameter {number:?}")),
                };
                Self::superellipse(value)
            }
        }
    }

    pub fn value(self) -> f32 {
        self.0
    }

    pub fn is_round(self) -> bool {
        (self.0 - 1.0).abs() <= 1e-6
    }

    pub fn is_square(self) -> bool {
        self.0 == f32::INFINITY
    }

    pub fn is_notch(self) -> bool {
        self.0 == f32::NEG_INFINITY
    }

    pub fn lerp(self, other: Self, t: f32) -> Self {
        if t <= 0.0 {
            return self;
        }
        if t >= 1.0 {
            return other;
        }
        let map = |value: f32| {
            if value.is_infinite() {
                if value.is_sign_positive() {
                    16.0
                } else {
                    -16.0
                }
            } else {
                value
            }
        };
        let start = map(self.0);
        let end = map(other.0);
        Self(start + (end - start) * t)
    }

    pub fn contains(self, u: f32, v: f32) -> bool {
        if self.is_round() {
            return u * u + v * v <= 1.0 + 1e-5;
        }
        if self.is_square() {
            return true;
        }
        if self.is_notch() {
            return false;
        }
        if self.0 >= 0.0 {
            let exponent = 2.0_f32.powf(self.0.min(16.0));
            u.powf(exponent) + v.powf(exponent) <= 1.0 + 1e-5
        } else {
            let exponent = 2.0_f32.powf((-self.0).min(16.0));
            (1.0 - u).powf(exponent) + (1.0 - v).powf(exponent) >= 1.0 - 1e-5
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct CornerShapes {
    pub top_left: CornerShape,
    pub top_right: CornerShape,
    pub bottom_right: CornerShape,
    pub bottom_left: CornerShape,
}

impl Default for CornerShapes {
    fn default() -> Self {
        Self::all(CornerShape::ROUND)
    }
}

impl CornerShapes {
    pub const fn all(shape: CornerShape) -> Self {
        Self {
            top_left: shape,
            top_right: shape,
            bottom_right: shape,
            bottom_left: shape,
        }
    }

    pub fn lerp(self, other: Self, t: f32) -> Self {
        Self {
            top_left: self.top_left.lerp(other.top_left, t),
            top_right: self.top_right.lerp(other.top_right, t),
            bottom_right: self.bottom_right.lerp(other.bottom_right, t),
            bottom_left: self.bottom_left.lerp(other.bottom_left, t),
        }
    }

    pub fn as_values(self) -> [f32; 4] {
        let encode = |shape: CornerShape| {
            if shape.0.is_infinite() {
                if shape.0.is_sign_positive() {
                    1e9
                } else {
                    -1e9
                }
            } else {
                shape.0
            }
        };
        [
            encode(self.top_left),
            encode(self.top_right),
            encode(self.bottom_right),
            encode(self.bottom_left),
        ]
    }

    pub fn is_round(self) -> bool {
        self.top_left.is_round()
            && self.top_right.is_round()
            && self.bottom_right.is_round()
            && self.bottom_left.is_round()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn shapes_parse_and_contain_expected_corners() {
        assert_eq!(CornerShape::parse("round"), CornerShape::ROUND);
        assert_eq!(CornerShape::parse("squircle"), CornerShape::SQUIRCLE);
        assert_eq!(CornerShape::parse("bevel"), CornerShape::BEVEL);
        assert_eq!(CornerShape::parse("scoop"), CornerShape::SCOOP);
        assert_eq!(CornerShape::parse("notch"), CornerShape::NOTCH);
        assert_eq!(CornerShape::parse("square"), CornerShape::SQUARE);
        let k = CornerShape::parse("superellipse(1.5)");
        assert!((k.value() - 1.5).abs() < 1e-6);
        assert!(CornerShape::ROUND.contains(0.5, 0.5));
        assert!(!CornerShape::BEVEL.contains(0.7, 0.7));
        assert!(CornerShape::BEVEL.contains(0.3, 0.3));
        assert!(CornerShape::SQUARE.contains(0.99, 0.99));
        assert!(!CornerShape::SCOOP.contains(0.7, 0.7));
        assert!(CornerShape::SCOOP.contains(0.1, 0.1));
        assert!(!CornerShape::NOTCH.contains(0.01, 0.01));
        let mid = CornerShape::ROUND.lerp(CornerShape::SQUIRCLE, 0.5);
        assert!((mid.value() - 1.5).abs() < 1e-6);
    }
}
