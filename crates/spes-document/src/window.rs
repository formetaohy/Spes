use spes_data::Template;

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash)]
pub enum WindowAction {
    #[default]
    None,
    NoDrag,
    Drag,
    Minimize,
    Maximize,
    ToggleMaximize,
    ToggleFullscreen,
    Close,
}

impl WindowAction {
    pub fn parse(value: &str) -> Self {
        match value {
            "none" => Self::None,
            "no_drag" => Self::NoDrag,
            "drag" => Self::Drag,
            "minimize" => Self::Minimize,
            "maximize" => Self::Maximize,
            "toggle_maximize" => Self::ToggleMaximize,
            "toggle_fullscreen" => Self::ToggleFullscreen,
            "close" => Self::Close,
            other => panic!("unknown window action {other:?}"),
        }
    }

    pub fn is_command(self) -> bool {
        !matches!(self, Self::None | Self::NoDrag)
    }
}

fn valid_size(width: f32, height: f32, kind: &str) -> (f32, f32) {
    assert!(
        width.is_finite() && width > 0.0 && height.is_finite() && height > 0.0,
        "a window {kind} size is a finite positive logical size"
    );
    (width, height)
}

#[derive(Clone, Debug, Default, PartialEq)]
pub struct WindowSpec {
    title: Option<Template>,
    icon: Option<String>,
    min_size: Option<(f32, f32)>,
    max_size: Option<(f32, f32)>,
    resizable: Option<bool>,
    always_on_top: Option<bool>,
    close_action: Option<String>,
}

impl WindowSpec {
    pub fn with_title(mut self, title: Template) -> Self {
        self.title = Some(title);
        self
    }

    pub fn with_icon(mut self, icon: impl Into<String>) -> Self {
        let icon = icon.into();
        assert!(
            !icon.is_empty(),
            "a window icon names a non-empty image resource"
        );
        self.icon = Some(icon);
        self
    }

    pub fn with_min_size(mut self, width: f32, height: f32) -> Self {
        let size = valid_size(width, height, "minimum");
        if let Some((max_width, max_height)) = self.max_size {
            assert!(
                size.0 <= max_width && size.1 <= max_height,
                "a window minimum size does not exceed its maximum size"
            );
        }
        self.min_size = Some(size);
        self
    }

    pub fn with_max_size(mut self, width: f32, height: f32) -> Self {
        let size = valid_size(width, height, "maximum");
        if let Some((min_width, min_height)) = self.min_size {
            assert!(
                size.0 >= min_width && size.1 >= min_height,
                "a window maximum size is not smaller than its minimum size"
            );
        }
        self.max_size = Some(size);
        self
    }

    pub fn with_resizable(mut self, resizable: bool) -> Self {
        self.resizable = Some(resizable);
        self
    }

    pub fn with_always_on_top(mut self, always_on_top: bool) -> Self {
        self.always_on_top = Some(always_on_top);
        self
    }

    pub fn with_close_action(mut self, action: impl Into<String>) -> Self {
        let action = action.into();
        assert!(
            !action.is_empty(),
            "a window close handler names a non-empty action"
        );
        self.close_action = Some(action);
        self
    }

    pub fn title(&self) -> Option<&Template> {
        self.title.as_ref()
    }

    pub fn icon(&self) -> Option<&str> {
        self.icon.as_deref()
    }

    pub fn min_size(&self) -> Option<(f32, f32)> {
        self.min_size
    }

    pub fn max_size(&self) -> Option<(f32, f32)> {
        self.max_size
    }

    pub fn resizable(&self) -> Option<bool> {
        self.resizable
    }

    pub fn always_on_top(&self) -> Option<bool> {
        self.always_on_top
    }

    pub fn close_action(&self) -> Option<&str> {
        self.close_action.as_deref()
    }
}
