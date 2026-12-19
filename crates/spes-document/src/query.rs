use spes_data::Value;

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
        let has_size = min_width.is_some()
            || max_width.is_some()
            || min_height.is_some()
            || max_height.is_some();
        let has_state = stuck.is_some() || snapped.is_some() || scrollable.is_some();
        assert!(
            has_size || has_state,
            "a container query declares a size bound or a scroll state"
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
        Self {
            container,
            min_width,
            max_width,
            min_height,
            max_height,
            stuck,
            snapped,
            scrollable,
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
        self.min_width.is_none_or(|bound| width >= bound)
            && self.max_width.is_none_or(|bound| width <= bound)
            && self.min_height.is_none_or(|bound| height >= bound)
            && self.max_height.is_none_or(|bound| height <= bound)
    }
}
