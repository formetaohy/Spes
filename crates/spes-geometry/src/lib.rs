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
        if !self.contains(point) {
            return false;
        }
        let half = Size::new(self.size.width * 0.5, self.size.height * 0.5);
        let center = Point::new(self.origin.x + half.width, self.origin.y + half.height);
        let dx = point.x - center.x;
        let dy = point.y - center.y;
        let limit = half.width.min(half.height);
        let radius = if dx > 0.0 && dy < 0.0 {
            radii.top_right
        } else if dx > 0.0 && dy >= 0.0 {
            radii.bottom_right
        } else if dx <= 0.0 && dy >= 0.0 {
            radii.bottom_left
        } else {
            radii.top_left
        }
        .clamp(0.0, limit);
        let qx = dx.abs() - half.width + radius;
        let qy = dy.abs() - half.height + radius;
        let outside = qx.max(0.0).hypot(qy.max(0.0));
        qx.max(qy).min(0.0) + outside - radius <= 0.0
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

    pub fn as_array(&self) -> [f32; 4] {
        [
            self.origin.x,
            self.origin.y,
            self.size.width,
            self.size.height,
        ]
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
}
