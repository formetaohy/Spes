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
    high_contrast: Option<BTreeMap<String, Value>>,
    light_high_contrast: Option<BTreeMap<String, Value>>,
    dark_high_contrast: Option<BTreeMap<String, Value>>,
}

impl ThemeSet {
    pub fn new(
        base: BTreeMap<String, Value>,
        light: Option<BTreeMap<String, Value>>,
        dark: Option<BTreeMap<String, Value>>,
    ) -> Self {
        Self {
            base,
            light,
            dark,
            high_contrast: None,
            light_high_contrast: None,
            dark_high_contrast: None,
        }
    }

    pub fn with_high_contrast(
        mut self,
        high_contrast: Option<BTreeMap<String, Value>>,
        light_high_contrast: Option<BTreeMap<String, Value>>,
        dark_high_contrast: Option<BTreeMap<String, Value>>,
    ) -> Self {
        self.high_contrast = high_contrast;
        self.light_high_contrast = light_high_contrast;
        self.dark_high_contrast = dark_high_contrast;
        self
    }

    pub fn is_empty(&self) -> bool {
        self.base.is_empty()
            && self.light.is_none()
            && self.dark.is_none()
            && self.high_contrast.is_none()
            && self.light_high_contrast.is_none()
            && self.dark_high_contrast.is_none()
    }

    pub fn resolve(&self, scheme: ColorScheme) -> Value {
        self.resolve_with(scheme, false)
    }

    pub fn resolve_with(&self, scheme: ColorScheme, high_contrast: bool) -> Value {
        let mut merged = self.base.clone();
        let scheme_overlay = match scheme {
            ColorScheme::Light => &self.light,
            ColorScheme::Dark => &self.dark,
        };
        if let Some(overlay) = scheme_overlay {
            merge_table(&mut merged, overlay);
        }
        if high_contrast {
            if let Some(overlay) = &self.high_contrast {
                merge_table(&mut merged, overlay);
            }
            let contrast_overlay = match scheme {
                ColorScheme::Light => &self.light_high_contrast,
                ColorScheme::Dark => &self.dark_high_contrast,
            };
            if let Some(overlay) = contrast_overlay {
                merge_table(&mut merged, overlay);
            }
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
