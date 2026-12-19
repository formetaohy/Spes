mod corner;
mod path;
mod shape;

pub use corner::{CornerShape, CornerShapes};
pub use path::{FillRule, PathData, PathStroke};
pub use shape::{
    BasicShape, ClipPath, LengthPercentage, LineAxisValue, ReferenceBox, ShapeCommand, ShapeCorner,
    ShapeCorners, ShapePosition, ShapeRadius, reference_box_rect,
};

#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct Point {
    pub x: f32,
    pub y: f32,
}

impl Point {
    pub const ZERO: Self = Self { x: 0.0, y: 0.0 };

    pub const fn new(x: f32, y: f32) -> Self {
        Self { x, y }
    }
}

#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct Size {
    pub width: f32,
    pub height: f32,
}

impl Size {
    pub const ZERO: Self = Self {
        width: 0.0,
        height: 0.0,
    };

    pub const fn new(width: f32, height: f32) -> Self {
        Self { width, height }
    }
}

#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct Rect {
    pub origin: Point,
    pub size: Size,
}

impl Rect {
    pub const ZERO: Self = Self {
        origin: Point::ZERO,
        size: Size::ZERO,
    };

    pub const fn new(x: f32, y: f32, width: f32, height: f32) -> Self {
        Self {
            origin: Point::new(x, y),
            size: Size::new(width, height),
        }
    }

    pub fn right(&self) -> f32 {
        self.origin.x + self.size.width
    }

    pub fn bottom(&self) -> f32 {
        self.origin.y + self.size.height
    }

    pub fn is_empty(&self) -> bool {
        self.size.width <= 0.0 || self.size.height <= 0.0
    }

    pub fn contains(&self, point: Point) -> bool {
        point.x >= self.origin.x
            && point.y >= self.origin.y
            && point.x < self.right()
            && point.y < self.bottom()
    }

    pub fn rounded_contains(&self, point: Point, radii: Corners) -> bool {
        self.rounded_contains_with(point, radii, CornerShapes::default())
    }

    pub fn rounded_contains_with(
        &self,
        point: Point,
        radii: Corners,
        shapes: CornerShapes,
    ) -> bool {
        if !self.contains(point) {
            return false;
        }
        let half = Size::new(self.size.width * 0.5, self.size.height * 0.5);
        let center = Point::new(self.origin.x + half.width, self.origin.y + half.height);
        let dx = point.x - center.x;
        let dy = point.y - center.y;
        let limit = half.width.min(half.height);
        let (radius, shape) = if dx > 0.0 && dy < 0.0 {
            (radii.top_right, shapes.top_right)
        } else if dx > 0.0 && dy >= 0.0 {
            (radii.bottom_right, shapes.bottom_right)
        } else if dx <= 0.0 && dy >= 0.0 {
            (radii.bottom_left, shapes.bottom_left)
        } else {
            (radii.top_left, shapes.top_left)
        };
        let radius = radius.clamp(0.0, limit);
        if radius <= 0.0 {
            return true;
        }
        let qx = dx.abs() - half.width + radius;
        let qy = dy.abs() - half.height + radius;
        if qx <= 0.0 || qy <= 0.0 {
            return true;
        }
        shape.contains(qx / radius, qy / radius)
    }

    pub fn intersection(&self, other: Self) -> Option<Self> {
        let x = self.origin.x.max(other.origin.x);
        let y = self.origin.y.max(other.origin.y);
        let right = self.right().min(other.right());
        let bottom = self.bottom().min(other.bottom());
        let rect = Self::new(x, y, right - x, bottom - y);
        (!rect.is_empty()).then_some(rect)
    }

    pub fn inset(&self, edges: Edges) -> Self {
        Self::new(
            self.origin.x + edges.left,
            self.origin.y + edges.top,
            self.size.width - edges.horizontal(),
            self.size.height - edges.vertical(),
        )
    }

    pub fn union(&self, other: Self) -> Self {
        if self.is_empty() {
            return other;
        }
        if other.is_empty() {
            return *self;
        }
        let left = self.origin.x.min(other.origin.x);
        let top = self.origin.y.min(other.origin.y);
        let right = self.right().max(other.right());
        let bottom = self.bottom().max(other.bottom());
        Self::new(left, top, right - left, bottom - top)
    }

    pub fn as_array(&self) -> [f32; 4] {
        [
            self.origin.x,
            self.origin.y,
            self.size.width,
            self.size.height,
        ]
    }
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Transform {
    pub m11: f32,
    pub m12: f32,
    pub m21: f32,
    pub m22: f32,
    pub tx: f32,
    pub ty: f32,
}

impl Default for Transform {
    fn default() -> Self {
        Self::IDENTITY
    }
}

impl Transform {
    pub const IDENTITY: Self = Self {
        m11: 1.0,
        m12: 0.0,
        m21: 0.0,
        m22: 1.0,
        tx: 0.0,
        ty: 0.0,
    };

    pub const fn translation(x: f32, y: f32) -> Self {
        Self {
            m11: 1.0,
            m12: 0.0,
            m21: 0.0,
            m22: 1.0,
            tx: x,
            ty: y,
        }
    }

    pub fn rotation(degrees: f32) -> Self {
        let radians = degrees.to_radians();
        let (sin, cos) = radians.sin_cos();
        Self {
            m11: cos,
            m12: -sin,
            m21: sin,
            m22: cos,
            tx: 0.0,
            ty: 0.0,
        }
    }

    pub const fn scale(x: f32, y: f32) -> Self {
        Self {
            m11: x,
            m12: 0.0,
            m21: 0.0,
            m22: y,
            tx: 0.0,
            ty: 0.0,
        }
    }

    pub fn skew(x_degrees: f32, y_degrees: f32) -> Self {
        let x = x_degrees.to_radians().tan();
        let y = y_degrees.to_radians().tan();
        assert!(
            x.is_finite() && y.is_finite(),
            "a skew transform avoids right angles"
        );
        Self {
            m11: 1.0,
            m12: x,
            m21: y,
            m22: 1.0,
            tx: 0.0,
            ty: 0.0,
        }
    }

    pub fn inverse(self) -> Self {
        let determinant = self.m11 * self.m22 - self.m12 * self.m21;
        assert!(
            determinant.is_finite() && determinant.abs() > f32::EPSILON,
            "a transform is invertible"
        );
        let m11 = self.m22 / determinant;
        let m12 = -self.m12 / determinant;
        let m21 = -self.m21 / determinant;
        let m22 = self.m11 / determinant;
        Self {
            m11,
            m12,
            m21,
            m22,
            tx: -(m11 * self.tx + m12 * self.ty),
            ty: -(m21 * self.tx + m22 * self.ty),
        }
    }

    pub fn apply(&self, point: Point) -> Point {
        Point::new(
            self.m11 * point.x + self.m12 * point.y + self.tx,
            self.m21 * point.x + self.m22 * point.y + self.ty,
        )
    }

    pub fn bounds(&self, rect: Rect) -> Rect {
        if rect.is_empty() {
            return Rect::ZERO;
        }
        let corners = [
            Point::new(rect.origin.x, rect.origin.y),
            Point::new(rect.right(), rect.origin.y),
            Point::new(rect.origin.x, rect.bottom()),
            Point::new(rect.right(), rect.bottom()),
        ];
        let mut left = f32::INFINITY;
        let mut top = f32::INFINITY;
        let mut right = f32::NEG_INFINITY;
        let mut bottom = f32::NEG_INFINITY;
        for corner in corners {
            let point = self.apply(corner);
            left = left.min(point.x);
            top = top.min(point.y);
            right = right.max(point.x);
            bottom = bottom.max(point.y);
        }
        Rect::new(left, top, right - left, bottom - top)
    }

    pub fn is_identity(&self) -> bool {
        *self == Self::IDENTITY
    }
}

impl std::ops::Mul for Transform {
    type Output = Self;

    fn mul(self, other: Self) -> Self {
        Self {
            m11: self.m11 * other.m11 + self.m12 * other.m21,
            m12: self.m11 * other.m12 + self.m12 * other.m22,
            m21: self.m21 * other.m11 + self.m22 * other.m21,
            m22: self.m21 * other.m12 + self.m22 * other.m22,
            tx: self.m11 * other.tx + self.m12 * other.ty + self.tx,
            ty: self.m21 * other.tx + self.m22 * other.ty + self.ty,
        }
    }
}

#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct Edges {
    pub top: f32,
    pub right: f32,
    pub bottom: f32,
    pub left: f32,
}

impl Edges {
    pub const ZERO: Self = Self {
        top: 0.0,
        right: 0.0,
        bottom: 0.0,
        left: 0.0,
    };

    pub const fn all(value: f32) -> Self {
        Self {
            top: value,
            right: value,
            bottom: value,
            left: value,
        }
    }

    pub const fn new(top: f32, right: f32, bottom: f32, left: f32) -> Self {
        Self {
            top,
            right,
            bottom,
            left,
        }
    }

    pub fn horizontal(&self) -> f32 {
        self.left + self.right
    }

    pub fn vertical(&self) -> f32 {
        self.top + self.bottom
    }
}

#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct Corners {
    pub top_left: f32,
    pub top_right: f32,
    pub bottom_right: f32,
    pub bottom_left: f32,
}

impl Corners {
    pub const ZERO: Self = Self {
        top_left: 0.0,
        top_right: 0.0,
        bottom_right: 0.0,
        bottom_left: 0.0,
    };

    pub const fn all(value: f32) -> Self {
        Self {
            top_left: value,
            top_right: value,
            bottom_right: value,
            bottom_left: value,
        }
    }

    pub fn as_array(&self) -> [f32; 4] {
        [
            self.top_left,
            self.top_right,
            self.bottom_right,
            self.bottom_left,
        ]
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn intersection_clips_to_overlap() {
        let a = Rect::new(0.0, 0.0, 100.0, 50.0);
        let b = Rect::new(40.0, 20.0, 100.0, 50.0);
        assert_eq!(a.intersection(b), Some(Rect::new(40.0, 20.0, 60.0, 30.0)));
        assert_eq!(a.intersection(Rect::new(200.0, 0.0, 10.0, 10.0)), None);
    }

    #[test]
    fn contains_uses_half_open_bounds() {
        let rect = Rect::new(10.0, 10.0, 20.0, 20.0);
        assert!(rect.contains(Point::new(10.0, 10.0)));
        assert!(rect.contains(Point::new(29.9, 29.9)));
        assert!(!rect.contains(Point::new(30.0, 20.0)));
    }

    #[test]
    fn rounded_contains_excludes_clipped_corners() {
        let rect = Rect::new(0.0, 0.0, 100.0, 100.0);
        let radii = Corners::all(30.0);
        assert!(rect.rounded_contains(Point::new(50.0, 50.0), radii));
        assert!(rect.rounded_contains(Point::new(10.0, 10.0), radii));
        assert!(!rect.rounded_contains(Point::new(1.0, 1.0), radii));
        assert!(!rect.rounded_contains(Point::new(95.0, 95.0), radii));
        assert!(rect.rounded_contains(Point::new(95.0, 50.0), radii));
    }

    #[test]
    fn inset_shrinks_all_edges() {
        let rect = Rect::new(0.0, 0.0, 100.0, 60.0);
        assert_eq!(
            rect.inset(Edges::new(1.0, 2.0, 3.0, 4.0)),
            Rect::new(4.0, 1.0, 94.0, 56.0)
        );
    }

    #[test]
    fn superellipse_corners_follow_corner_shape() {
        let rect = Rect::new(0.0, 0.0, 100.0, 100.0);
        let radii = Corners::all(30.0);
        let bevel = CornerShapes::all(CornerShape::BEVEL);
        assert!(!rect.rounded_contains_with(Point::new(2.0, 2.0), radii, bevel));
        assert!(rect.rounded_contains_with(Point::new(20.0, 20.0), radii, bevel));
        let square = CornerShapes::all(CornerShape::SQUARE);
        assert!(rect.rounded_contains_with(Point::new(1.0, 1.0), radii, square));
        let scoop = CornerShapes::all(CornerShape::SCOOP);
        assert!(!rect.rounded_contains_with(Point::new(20.0, 20.0), radii, scoop));
        assert!(rect.rounded_contains_with(Point::new(99.0, 50.0), radii, scoop));
    }

    #[test]
    fn shape_parses_calc_lengths_and_relative_control_points() {
        assert_eq!(
            LengthPercentage::parse("calc(100% - 20px)")
                .unwrap()
                .resolve(200.0),
            180.0
        );
        assert_eq!(
            LengthPercentage::parse("calc((10px + 20px) * 2 / 4)")
                .unwrap()
                .resolve(200.0),
            15.0
        );
        let clip = ClipPath::parse(
            "border-box shape(from calc(10px + 10%) 0, curve by calc(80% - 10px) 0 with 50% -50% from start / 50% 0 from origin, close)",
        );
        let border = Rect::new(0.0, 0.0, 200.0, 100.0);
        let path = clip.resolve(border, border);
        let bounds = path.bounds();
        assert!((bounds.origin.x - 30.0).abs() < 0.1, "{bounds:?}");
        assert!((bounds.right() - 180.0).abs() < 0.1, "{bounds:?}");
        assert!(bounds.origin.y < -1.0, "{bounds:?}");
    }
}
