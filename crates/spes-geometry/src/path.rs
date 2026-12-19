use crate::{Point, Rect};
use kurbo::{BezPath, Cap, Join, PathEl, Shape, Stroke, StrokeOpts, flatten, stroke};

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum PathStroke {
    Solid,
    Dashed,
    Dotted,
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum FillRule {
    #[default]
    NonZero,
    EvenOdd,
}

impl FillRule {
    pub fn parse(text: &str) -> Self {
        match text.trim() {
            "nonzero" => Self::NonZero,
            "evenodd" => Self::EvenOdd,
            other => panic!("unknown fill rule {other:?}"),
        }
    }
}

#[derive(Clone, Debug, PartialEq)]
pub struct PathData {
    path: BezPath,
    fill_rule: FillRule,
}

impl PathData {
    pub fn parse(svg: &str) -> Self {
        Self::parse_with_fill_rule(svg, FillRule::NonZero)
    }

    pub fn parse_with_fill_rule(svg: &str, fill_rule: FillRule) -> Self {
        let path = BezPath::from_svg(svg)
            .unwrap_or_else(|error| panic!("the SVG path {svg:?} parses: {error}"));
        Self::from_path(path, fill_rule)
    }

    pub(crate) fn from_elements(
        elements: impl IntoIterator<Item = PathEl>,
        fill_rule: FillRule,
    ) -> Self {
        let mut path = BezPath::new();
        for element in elements {
            path.push(element);
        }
        Self::from_path(path, fill_rule)
    }

    pub(crate) fn from_path(path: BezPath, fill_rule: FillRule) -> Self {
        let path = normalize(path);
        assert!(
            !path.elements().is_empty(),
            "a vector path declares drawing commands"
        );
        assert!(
            path.elements().iter().all(PathEl::is_finite),
            "a vector path has finite coordinates"
        );
        Self { path, fill_rule }
    }

    pub fn fill_rule(&self) -> FillRule {
        self.fill_rule
    }

    pub fn with_fill_rule(mut self, fill_rule: FillRule) -> Self {
        self.fill_rule = fill_rule;
        self
    }

    pub fn bounds(&self) -> Rect {
        let bounds = self.path.bounding_box();
        Rect::new(
            bounds.x0 as f32,
            bounds.y0 as f32,
            (bounds.x1 - bounds.x0) as f32,
            (bounds.y1 - bounds.y0) as f32,
        )
    }

    pub fn contains(&self, point: Point) -> bool {
        let point = kurbo::Point::new(f64::from(point.x), f64::from(point.y));
        let winding = self.path.winding(point);
        match self.fill_rule {
            FillRule::NonZero => winding != 0,
            FillRule::EvenOdd => winding % 2 != 0,
        }
    }

    pub fn translated(&self, dx: f32, dy: f32) -> Self {
        assert!(
            dx.is_finite() && dy.is_finite(),
            "a path translation is finite"
        );
        let translate = |point: kurbo::Point| {
            kurbo::Point::new(point.x + f64::from(dx), point.y + f64::from(dy))
        };
        let elements = self.path.elements().iter().map(|element| match *element {
            PathEl::MoveTo(point) => PathEl::MoveTo(translate(point)),
            PathEl::LineTo(point) => PathEl::LineTo(translate(point)),
            PathEl::QuadTo(control, point) => PathEl::QuadTo(translate(control), translate(point)),
            PathEl::CurveTo(first, second, point) => {
                PathEl::CurveTo(translate(first), translate(second), translate(point))
            }
            PathEl::ClosePath => PathEl::ClosePath,
        });
        Self::from_elements(elements, self.fill_rule)
    }

    pub fn scaled(&self, factor: f32) -> Self {
        assert!(
            factor.is_finite() && factor > 0.0,
            "a path scale factor is positive and finite"
        );
        let factor = f64::from(factor);
        let scale = |point: kurbo::Point| kurbo::Point::new(point.x * factor, point.y * factor);
        let elements = self.path.elements().iter().map(|element| match *element {
            PathEl::MoveTo(point) => PathEl::MoveTo(scale(point)),
            PathEl::LineTo(point) => PathEl::LineTo(scale(point)),
            PathEl::QuadTo(control, point) => PathEl::QuadTo(scale(control), scale(point)),
            PathEl::CurveTo(first, second, point) => {
                PathEl::CurveTo(scale(first), scale(second), scale(point))
            }
            PathEl::ClosePath => PathEl::ClosePath,
        });
        Self::from_elements(elements, self.fill_rule)
    }

    pub fn edges(&self, tolerance: f32) -> Vec<[f32; 4]> {
        assert!(
            tolerance.is_finite() && tolerance > 0.0,
            "a flattening tolerance is positive and finite"
        );
        let mut edges = Vec::new();
        let mut start: Option<kurbo::Point> = None;
        let mut current: Option<kurbo::Point> = None;
        let push_edge = |from: kurbo::Point, to: kurbo::Point, edges: &mut Vec<[f32; 4]>| {
            if (from.x - to.x).abs() > 1e-9 || (from.y - to.y).abs() > 1e-9 {
                edges.push([from.x as f32, from.y as f32, to.x as f32, to.y as f32]);
            }
        };
        flatten(
            self.path.iter(),
            f64::from(tolerance),
            |element| match element {
                PathEl::MoveTo(point) => {
                    if let (Some(first), Some(last)) = (start, current) {
                        push_edge(last, first, &mut edges);
                    }
                    start = Some(point);
                    current = Some(point);
                }
                PathEl::LineTo(point) => {
                    if let Some(last) = current {
                        push_edge(last, point, &mut edges);
                    }
                    current = Some(point);
                }
                PathEl::ClosePath => {
                    if let (Some(first), Some(last)) = (start, current) {
                        push_edge(last, first, &mut edges);
                    }
                    current = start;
                }
                PathEl::QuadTo(..) | PathEl::CurveTo(..) => {
                    unreachable!("flattened paths contain only lines and closures");
                }
            },
        );
        if let (Some(first), Some(last)) = (start, current) {
            push_edge(last, first, &mut edges);
        }
        edges
    }

    pub fn stroke(&self, width: f32, pattern: PathStroke) -> Self {
        assert!(
            width.is_finite() && width > 0.0,
            "a path stroke width is positive and finite"
        );
        let width = f64::from(width);
        let mut pen = Stroke::new(width);
        pen.join = Join::Miter;
        pen.miter_limit = 4.0;
        match pattern {
            PathStroke::Solid => {
                pen.start_cap = Cap::Butt;
                pen.end_cap = Cap::Butt;
            }
            PathStroke::Dashed => {
                pen.start_cap = Cap::Butt;
                pen.end_cap = Cap::Butt;
                pen = pen.with_dashes(0.0, [width * 3.0, width]);
            }
            PathStroke::Dotted => {
                pen.start_cap = Cap::Round;
                pen.end_cap = Cap::Round;
                pen = pen.with_dashes(0.0, [width * 0.01, width * 1.99]);
            }
        }
        let outline = stroke(self.path.iter(), &pen, &StrokeOpts::default(), 0.05);
        Self::from_path(outline, FillRule::NonZero)
    }

    pub fn lerp(&self, other: &Self, t: f32) -> Self {
        let t = t.clamp(0.0, 1.0);
        let left = self.path.elements();
        let right = other.path.elements();
        let compatible =
            left.len() == right.len() && left.iter().zip(right).all(|(a, b)| same_kind(a, b));
        let fill_rule = if t < 0.5 {
            self.fill_rule
        } else {
            other.fill_rule
        };
        if !compatible {
            return if t < 0.5 { self.clone() } else { other.clone() };
        }
        let mut output = BezPath::new();
        let t = f64::from(t);
        for (a, b) in left.iter().zip(right) {
            match (*a, *b) {
                (PathEl::MoveTo(start), PathEl::MoveTo(end)) => {
                    output.move_to(lerp_point(start, end, t));
                }
                (PathEl::LineTo(start), PathEl::LineTo(end)) => {
                    output.line_to(lerp_point(start, end, t));
                }
                (PathEl::QuadTo(a1, a2), PathEl::QuadTo(b1, b2)) => {
                    output.quad_to(lerp_point(a1, b1, t), lerp_point(a2, b2, t));
                }
                (PathEl::CurveTo(a1, a2, a3), PathEl::CurveTo(b1, b2, b3)) => {
                    output.curve_to(
                        lerp_point(a1, b1, t),
                        lerp_point(a2, b2, t),
                        lerp_point(a3, b3, t),
                    );
                }
                (PathEl::ClosePath, PathEl::ClosePath) => output.close_path(),
                _ => unreachable!("compatible paths share every element kind"),
            }
        }
        Self {
            path: output,
            fill_rule,
        }
    }
}

fn normalize(path: BezPath) -> BezPath {
    let mut output = BezPath::new();
    let mut current: Option<kurbo::Point> = None;
    let mut start: Option<kurbo::Point> = None;
    for element in path.iter() {
        match element {
            PathEl::MoveTo(point) => {
                output.move_to(point);
                current = Some(point);
                start = Some(point);
            }
            PathEl::LineTo(point) => {
                let from = current.expect("a line segment follows a moveto");
                let c1 = lerp_point(from, point, 1.0 / 3.0);
                let c2 = lerp_point(from, point, 2.0 / 3.0);
                output.curve_to(c1, c2, point);
                current = Some(point);
            }
            PathEl::QuadTo(control, point) => {
                let from = current.expect("a quadratic curve follows a moveto");
                let c1 = lerp_point(from, control, 2.0 / 3.0);
                let c2 = lerp_point(point, control, 2.0 / 3.0);
                output.curve_to(c1, c2, point);
                current = Some(point);
            }
            PathEl::CurveTo(c1, c2, point) => {
                output.curve_to(c1, c2, point);
                current = Some(point);
            }
            PathEl::ClosePath => {
                output.close_path();
                current = start;
            }
        }
    }
    output
}

fn same_kind(left: &PathEl, right: &PathEl) -> bool {
    matches!(
        (left, right),
        (PathEl::MoveTo(_), PathEl::MoveTo(_))
            | (PathEl::LineTo(_), PathEl::LineTo(_))
            | (PathEl::QuadTo(..), PathEl::QuadTo(..))
            | (PathEl::CurveTo(..), PathEl::CurveTo(..))
            | (PathEl::ClosePath, PathEl::ClosePath)
    )
}

fn lerp_point(start: kurbo::Point, end: kurbo::Point, t: f64) -> kurbo::Point {
    kurbo::Point::new(
        start.x + (end.x - start.x) * t,
        start.y + (end.y - start.y) * t,
    )
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parses_bounds_contains_and_interpolates() {
        let diamond = PathData::parse("M 10 0 L 20 10 L 10 20 L 0 10 Z");
        assert_eq!(diamond.bounds(), Rect::new(0.0, 0.0, 20.0, 20.0));
        assert!(diamond.contains(Point::new(10.0, 10.0)));
        assert!(!diamond.contains(Point::new(1.0, 1.0)));
        let square = PathData::parse("M 0 0 L 20 0 L 20 20 L 0 20 Z");
        let mid = diamond.lerp(&square, 0.5);
        assert!(mid.contains(Point::new(10.0, 10.0)));
        assert_eq!(mid.bounds(), diamond.bounds());
        assert_eq!(diamond.lerp(&square, 0.0), diamond);
        assert_eq!(diamond.lerp(&square, 1.0), square);
    }

    #[test]
    fn flattens_closed_contours_and_expands_strokes() {
        let diamond = PathData::parse("M 10 0 L 20 10 L 10 20 L 0 10 Z");
        let edges = diamond.edges(0.1);
        assert_eq!(edges.len(), 4);
        let stroked = diamond.stroke(4.0, PathStroke::Solid);
        assert!(stroked.bounds().origin.x < 0.0);
        assert!(stroked.bounds().size.width > 20.0);
        assert!(stroked.contains(Point::new(10.0, 1.0)));
        assert!(stroked.contains(Point::new(1.0, 10.0)));
        assert!(!stroked.contains(Point::new(1.0, 1.0)));
    }

    #[test]
    fn even_odd_fill_rule_ignores_inner_contours() {
        let path = PathData::parse_with_fill_rule(
            "M 0 0 L 20 0 L 20 20 L 0 20 Z M 5 5 L 15 5 L 15 15 L 5 15 Z",
            FillRule::EvenOdd,
        );
        assert!(path.contains(Point::new(2.0, 2.0)));
        assert!(!path.contains(Point::new(10.0, 10.0)));
        let scaled = path.scaled(2.0);
        assert!(scaled.contains(Point::new(4.0, 4.0)));
        assert!(!scaled.contains(Point::new(20.0, 20.0)));
    }
}
