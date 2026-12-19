use crate::theme::ColorScheme;
use spes_data::Value;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum QueryOrientation {
    Portrait,
    Landscape,
}

impl QueryOrientation {
    pub fn parse(name: &str) -> Self {
        match name {
            "portrait" => Self::Portrait,
            "landscape" => Self::Landscape,
            other => panic!("unknown query orientation {other:?}"),
        }
    }
}

fn parse_ratio(value: &toml::Value) -> f32 {
    let ratio = match value {
        toml::Value::Integer(number) => *number as f32,
        toml::Value::Float(number) => *number as f32,
        toml::Value::String(text) => {
            let (numerator, denominator) = text
                .split_once('/')
                .unwrap_or_else(|| panic!("an aspect ratio is a number or ratio string: {text:?}"));
            let numerator: f32 = numerator
                .trim()
                .parse()
                .expect("an aspect ratio numerator is a number");
            let denominator: f32 = denominator
                .trim()
                .parse()
                .expect("an aspect ratio denominator is a number");
            assert!(denominator > 0.0, "an aspect ratio denominator is positive");
            numerator / denominator
        }
        other => panic!("expected an aspect ratio, found {other:?}"),
    };
    assert!(
        ratio.is_finite() && ratio > 0.0,
        "an aspect ratio is positive and finite"
    );
    ratio
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ScrollEdge {
    Top,
    Right,
    Bottom,
    Left,
}

impl ScrollEdge {
    pub fn parse(name: &str) -> Self {
        match name {
            "top" => Self::Top,
            "right" => Self::Right,
            "bottom" => Self::Bottom,
            "left" => Self::Left,
            other => panic!("unknown query edge {other:?}"),
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum QuerySnapAxis {
    X,
    Y,
    Both,
}

impl QuerySnapAxis {
    pub fn parse(name: &str) -> Self {
        match name {
            "x" => Self::X,
            "y" => Self::Y,
            "both" => Self::Both,
            other => panic!("unknown snap query axis {other:?}"),
        }
    }
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct StuckState {
    pub top: bool,
    pub right: bool,
    pub bottom: bool,
    pub left: bool,
}

impl StuckState {
    pub fn matches(self, edge: ScrollEdge) -> bool {
        match edge {
            ScrollEdge::Top => self.top,
            ScrollEdge::Right => self.right,
            ScrollEdge::Bottom => self.bottom,
            ScrollEdge::Left => self.left,
        }
    }
}

#[derive(Clone, Debug, PartialEq)]
pub struct ContainerQuery {
    container: Option<String>,
    min_width: Option<f32>,
    max_width: Option<f32>,
    min_height: Option<f32>,
    max_height: Option<f32>,
    stuck: Option<ScrollEdge>,
    snapped: Option<QuerySnapAxis>,
    scrollable: Option<ScrollEdge>,
    orientation: Option<QueryOrientation>,
    min_aspect_ratio: Option<f32>,
    max_aspect_ratio: Option<f32>,
    color_scheme: Option<ColorScheme>,
    reduced_motion: Option<bool>,
    high_contrast: Option<bool>,
}

impl ContainerQuery {
    pub fn parse(table: &toml::map::Map<String, toml::Value>) -> Self {
        for key in table.keys() {
            assert!(
                matches!(
                    key.as_str(),
                    "container"
                        | "min_width"
                        | "max_width"
                        | "min_height"
                        | "max_height"
                        | "stuck"
                        | "snapped"
                        | "scrollable"
                        | "orientation"
                        | "min_aspect_ratio"
                        | "max_aspect_ratio"
                        | "color_scheme"
                        | "reduced_motion"
                        | "high_contrast"
                ),
                "unknown query property {key:?}"
            );
        }
        let number = |key: &str| {
            table.get(key).map(|value| {
                let value = Value::from_toml(value.clone());
                let number = match value {
                    Value::Int(number) => number as f32,
                    Value::Float(number) => number as f32,
                    other => panic!("query property {key:?} expects a number, found {other:?}"),
                };
                assert!(
                    number.is_finite() && number >= 0.0,
                    "query property {key:?} is non-negative and finite"
                );
                number
            })
        };
        let container = table.get("container").map(|value| {
            let name = value
                .as_str()
                .expect("a query container names a node")
                .to_string();
            assert!(!name.is_empty(), "a query container name is non-empty");
            name
        });
        let min_width = number("min_width");
        let max_width = number("max_width");
        let min_height = number("min_height");
        let max_height = number("max_height");
        let state_name = |key: &str| {
            table.get(key).map(|value| {
                value
                    .as_str()
                    .unwrap_or_else(|| panic!("query property {key:?} is a string"))
            })
        };
        let stuck = state_name("stuck").map(ScrollEdge::parse);
        let snapped = state_name("snapped").map(QuerySnapAxis::parse);
        let scrollable = state_name("scrollable").map(ScrollEdge::parse);
        let orientation = table
            .get("orientation")
            .map(|value| QueryOrientation::parse(value.as_str().expect("orientation is a string")));
        let min_aspect_ratio = table.get("min_aspect_ratio").map(parse_ratio);
        let max_aspect_ratio = table.get("max_aspect_ratio").map(parse_ratio);
        let color_scheme = table.get("color_scheme").map(|value| match value.as_str() {
            Some("light") => ColorScheme::Light,
            Some("dark") => ColorScheme::Dark,
            other => panic!("query color_scheme is light or dark, found {other:?}"),
        });
        let bool_condition = |key: &str| {
            table.get(key).map(|value| {
                value
                    .as_bool()
                    .unwrap_or_else(|| panic!("query {key} is a bool"))
            })
        };
        let reduced_motion = bool_condition("reduced_motion");
        let high_contrast = bool_condition("high_contrast");
        let has_size = min_width.is_some()
            || max_width.is_some()
            || min_height.is_some()
            || max_height.is_some()
            || orientation.is_some()
            || min_aspect_ratio.is_some()
            || max_aspect_ratio.is_some();
        let has_state = stuck.is_some() || snapped.is_some() || scrollable.is_some();
        let has_preferences =
            color_scheme.is_some() || reduced_motion.is_some() || high_contrast.is_some();
        assert!(
            has_size || has_state || has_preferences,
            "a container query declares a size, scroll-state or preference condition"
        );
        assert!(
            !has_state || container.is_some(),
            "a scroll-state query names a container node"
        );
        if let (Some(min), Some(max)) = (min_width, max_width) {
            assert!(min <= max, "a query min_width does not exceed max_width");
        }
        if let (Some(min), Some(max)) = (min_height, max_height) {
            assert!(min <= max, "a query min_height does not exceed max_height");
        }
        if let (Some(min), Some(max)) = (min_aspect_ratio, max_aspect_ratio) {
            assert!(
                min <= max,
                "a query min_aspect_ratio does not exceed max_aspect_ratio"
            );
        }
        Self {
            container,
            min_width,
            max_width,
            min_height,
            max_height,
            stuck,
            snapped,
            scrollable,
            orientation,
            min_aspect_ratio,
            max_aspect_ratio,
            color_scheme,
            reduced_motion,
            high_contrast,
        }
    }

    pub fn container(&self) -> Option<&str> {
        self.container.as_deref()
    }

    pub fn has_size(&self) -> bool {
        self.min_width.is_some()
            || self.max_width.is_some()
            || self.min_height.is_some()
            || self.max_height.is_some()
            || self.orientation.is_some()
            || self.min_aspect_ratio.is_some()
            || self.max_aspect_ratio.is_some()
    }

    pub fn has_preferences(&self) -> bool {
        self.color_scheme.is_some() || self.reduced_motion.is_some() || self.high_contrast.is_some()
    }

    pub fn stuck(&self) -> Option<ScrollEdge> {
        self.stuck
    }

    pub fn snapped(&self) -> Option<QuerySnapAxis> {
        self.snapped
    }

    pub fn scrollable(&self) -> Option<ScrollEdge> {
        self.scrollable
    }

    pub fn matches(&self, width: f32, height: f32) -> bool {
        let ratio = if height > 0.0 {
            width / height
        } else if width > 0.0 {
            f32::INFINITY
        } else {
            0.0
        };
        self.min_width.is_none_or(|bound| width >= bound)
            && self.max_width.is_none_or(|bound| width <= bound)
            && self.min_height.is_none_or(|bound| height >= bound)
            && self.max_height.is_none_or(|bound| height <= bound)
            && self
                .orientation
                .is_none_or(|orientation| match orientation {
                    QueryOrientation::Portrait => height >= width,
                    QueryOrientation::Landscape => width > height,
                })
            && self.min_aspect_ratio.is_none_or(|bound| ratio >= bound)
            && self.max_aspect_ratio.is_none_or(|bound| ratio <= bound)
    }

    pub fn matches_preferences(
        &self,
        scheme: ColorScheme,
        reduced_motion: bool,
        high_contrast: bool,
    ) -> bool {
        self.color_scheme.is_none_or(|value| value == scheme)
            && self
                .reduced_motion
                .is_none_or(|value| value == reduced_motion)
            && self
                .high_contrast
                .is_none_or(|value| value == high_contrast)
    }
}
