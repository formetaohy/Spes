use spes_data::Value;
use std::collections::BTreeMap;

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash)]
pub enum ColorScheme {
    #[default]
    Light,
    Dark,
}

impl ColorScheme {
    pub fn name(self) -> &'static str {
        match self {
            Self::Light => "light",
            Self::Dark => "dark",
        }
    }

    pub fn toggled(self) -> Self {
        match self {
            Self::Light => Self::Dark,
            Self::Dark => Self::Light,
        }
    }

    pub fn parse(name: &str) -> Self {
        match name {
            "light" => Self::Light,
            "dark" => Self::Dark,
            other => panic!("unknown color scheme {other:?}"),
        }
    }
}

#[derive(Clone, Debug, Default, PartialEq)]
pub struct ThemeSet {
    base: BTreeMap<String, Value>,
    light: Option<BTreeMap<String, Value>>,
    dark: Option<BTreeMap<String, Value>>,
}

impl ThemeSet {
    pub fn new(
        base: BTreeMap<String, Value>,
        light: Option<BTreeMap<String, Value>>,
        dark: Option<BTreeMap<String, Value>>,
    ) -> Self {
        Self { base, light, dark }
    }

    pub fn is_empty(&self) -> bool {
        self.base.is_empty() && self.light.is_none() && self.dark.is_none()
    }

    pub fn resolve(&self, scheme: ColorScheme) -> Value {
        let mut merged = self.base.clone();
        let overlay = match scheme {
            ColorScheme::Light => &self.light,
            ColorScheme::Dark => &self.dark,
        };
        if let Some(overlay) = overlay {
            merge_table(&mut merged, overlay);
        }
        Value::Table(merged)
    }
}

fn merge_table(target: &mut BTreeMap<String, Value>, overlay: &BTreeMap<String, Value>) {
    for (key, value) in overlay {
        if let (Some(Value::Table(existing)), Value::Table(incoming)) = (target.get_mut(key), value)
        {
            merge_table(existing, incoming);
        } else {
            target.insert(key.clone(), value.clone());
        }
    }
}
