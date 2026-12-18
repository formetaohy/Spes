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

#[derive(Clone, Debug, Default, PartialEq)]
pub struct WindowSpec {
    title: Option<Template>,
    icon: Option<String>,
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

    pub fn title(&self) -> Option<&Template> {
        self.title.as_ref()
    }

    pub fn icon(&self) -> Option<&str> {
        self.icon.as_deref()
    }
}
