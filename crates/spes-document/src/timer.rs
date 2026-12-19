use crate::node::Binding;
use spes_data::Value;

#[derive(Clone, Debug, PartialEq)]
pub struct TimerSpec {
    delay_ms: f64,
    interval_ms: Option<f64>,
    action: String,
    enabled: Binding,
}

impl TimerSpec {
    pub fn new(
        delay_ms: f64,
        interval_ms: Option<f64>,
        action: impl Into<String>,
        enabled: Binding,
    ) -> Self {
        assert!(
            delay_ms.is_finite() && delay_ms >= 0.0,
            "a timer delay is a finite non-negative number of milliseconds"
        );
        if let Some(interval) = interval_ms {
            assert!(
                interval.is_finite() && interval > 0.0,
                "a timer interval is a finite positive number of milliseconds"
            );
        }
        let action = action.into();
        assert!(!action.is_empty(), "a timer action is not empty");
        Self {
            delay_ms,
            interval_ms,
            action,
            enabled,
        }
    }

    pub fn parse(name: &str, table: &toml::map::Map<String, toml::Value>) -> Self {
        for key in table.keys() {
            assert!(
                matches!(
                    key.as_str(),
                    "delay_ms" | "interval_ms" | "action" | "enabled"
                ),
                "unknown timer property {key:?} on {name:?}"
            );
        }
        let delay_ms = match table.get("delay_ms") {
            Some(value) => number(value, "delay_ms", name),
            None => 0.0,
        };
        let interval_ms = table
            .get("interval_ms")
            .map(|value| number(value, "interval_ms", name));
        let action = table
            .get("action")
            .unwrap_or_else(|| panic!("timer {name:?} defines an action"))
            .as_str()
            .unwrap_or_else(|| panic!("timer {name:?} action is a string"))
            .to_string();
        let enabled = match table.get("enabled") {
            Some(value) => Binding::parse_toml(value),
            None => Binding::Literal(Value::Bool(true)),
        };
        Self::new(delay_ms, interval_ms, action, enabled)
    }

    pub fn delay_ms(&self) -> f64 {
        self.delay_ms
    }

    pub fn interval_ms(&self) -> Option<f64> {
        self.interval_ms
    }

    pub fn action(&self) -> &str {
        &self.action
    }

    pub fn enabled(&self) -> &Binding {
        &self.enabled
    }
}

fn number(value: &toml::Value, key: &str, name: &str) -> f64 {
    match value {
        toml::Value::Integer(number) => *number as f64,
        toml::Value::Float(number) => *number,
        other => panic!("timer {name:?} {key} is a number, found {other:?}"),
    }
}
