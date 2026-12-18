#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash)]
pub enum WindowAction {
    #[default]
    None,
    NoDrag,
    Drag,
    Minimize,
    Maximize,
    ToggleMaximize,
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
            "close" => Self::Close,
            other => panic!("unknown window action {other:?}"),
        }
    }

    pub fn is_command(self) -> bool {
        !matches!(self, Self::None | Self::NoDrag)
    }
}
