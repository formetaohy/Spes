use spes_data::Value;

#[derive(Clone, Debug, PartialEq)]
pub struct SizeQuery {
    container: Option<String>,
    min_width: Option<f32>,
    max_width: Option<f32>,
    min_height: Option<f32>,
    max_height: Option<f32>,
}

impl SizeQuery {
    pub fn parse(table: &toml::map::Map<String, toml::Value>) -> Self {
        for key in table.keys() {
            assert!(
                matches!(
                    key.as_str(),
                    "container" | "min_width" | "max_width" | "min_height" | "max_height"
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
        assert!(
            min_width.is_some()
                || max_width.is_some()
                || min_height.is_some()
                || max_height.is_some(),
            "a size query declares at least one bound"
        );
        if let (Some(min), Some(max)) = (min_width, max_width) {
            assert!(
                min <= max,
                "a size query min_width does not exceed max_width"
            );
        }
        if let (Some(min), Some(max)) = (min_height, max_height) {
            assert!(
                min <= max,
                "a size query min_height does not exceed max_height"
            );
        }
        Self {
            container,
            min_width,
            max_width,
            min_height,
            max_height,
        }
    }

    pub fn container(&self) -> Option<&str> {
        self.container.as_deref()
    }

    pub fn min_width(&self) -> Option<f32> {
        self.min_width
    }

    pub fn max_width(&self) -> Option<f32> {
        self.max_width
    }

    pub fn min_height(&self) -> Option<f32> {
        self.min_height
    }

    pub fn max_height(&self) -> Option<f32> {
        self.max_height
    }

    pub fn matches(&self, width: f32, height: f32) -> bool {
        self.min_width.is_none_or(|bound| width >= bound)
            && self.max_width.is_none_or(|bound| width <= bound)
            && self.min_height.is_none_or(|bound| height >= bound)
            && self.max_height.is_none_or(|bound| height <= bound)
    }
}
