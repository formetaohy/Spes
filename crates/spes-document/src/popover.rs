#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum PopoverSide {
    Top,
    Bottom,
    Left,
    Right,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum PopoverAlign {
    Start,
    Center,
    End,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct PopoverPlacement {
    pub side: PopoverSide,
    pub align: PopoverAlign,
}

impl PopoverPlacement {
    pub const fn new(side: PopoverSide, align: PopoverAlign) -> Self {
        Self { side, align }
    }

    pub fn parse(name: &str) -> Self {
        let mut parts = name.split('_');
        let side = match parts.next().expect("a placement names a side") {
            "top" => PopoverSide::Top,
            "bottom" => PopoverSide::Bottom,
            "left" => PopoverSide::Left,
            "right" => PopoverSide::Right,
            other => panic!("unknown popover placement side {other:?}"),
        };
        let align = match parts.next() {
            None | Some("center") => PopoverAlign::Center,
            Some("start") => PopoverAlign::Start,
            Some("end") => PopoverAlign::End,
            Some(other) => panic!("unknown popover placement alignment {other:?}"),
        };
        assert!(
            parts.next().is_none(),
            "popover placement carries a side and an alignment"
        );
        Self { side, align }
    }
}

impl Default for PopoverPlacement {
    fn default() -> Self {
        Self::new(PopoverSide::Bottom, PopoverAlign::Start)
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum PopupKind {
    Menu,
    Listbox,
    Tree,
    Grid,
    Dialog,
}

#[derive(Clone, Debug, PartialEq)]
pub struct PopoverSpec {
    anchor: String,
    placement: PopoverPlacement,
    offset: f32,
    margin: f32,
    flip: bool,
    shift: bool,
    dismissible: bool,
    focus: bool,
    on_dismiss: Option<String>,
}

impl PopoverSpec {
    pub fn new(anchor: impl Into<String>) -> Self {
        let anchor = anchor.into();
        assert!(!anchor.is_empty(), "a popover names its anchor node");
        Self {
            anchor,
            placement: PopoverPlacement::default(),
            offset: 4.0,
            margin: 4.0,
            flip: true,
            shift: true,
            dismissible: true,
            focus: false,
            on_dismiss: None,
        }
    }

    pub fn with_placement(mut self, placement: PopoverPlacement) -> Self {
        self.placement = placement;
        self
    }

    pub fn with_offset(mut self, offset: f32) -> Self {
        assert!(
            offset.is_finite() && offset >= 0.0,
            "a popover offset is finite and non-negative"
        );
        self.offset = offset;
        self
    }

    pub fn with_margin(mut self, margin: f32) -> Self {
        assert!(
            margin.is_finite() && margin >= 0.0,
            "a popover viewport margin is finite and non-negative"
        );
        self.margin = margin;
        self
    }

    pub fn with_flip(mut self, flip: bool) -> Self {
        self.flip = flip;
        self
    }

    pub fn with_shift(mut self, shift: bool) -> Self {
        self.shift = shift;
        self
    }

    pub fn with_dismissible(mut self, dismissible: bool) -> Self {
        self.dismissible = dismissible;
        self
    }

    pub fn with_focus(mut self, focus: bool) -> Self {
        self.focus = focus;
        self
    }

    pub fn with_on_dismiss(mut self, action: Option<String>) -> Self {
        if let Some(action) = &action {
            assert!(
                !action.is_empty(),
                "a popover dismissal handler names an action"
            );
        }
        self.on_dismiss = action;
        self
    }

    pub fn anchor(&self) -> &str {
        &self.anchor
    }

    pub fn placement(&self) -> PopoverPlacement {
        self.placement
    }

    pub fn offset(&self) -> f32 {
        self.offset
    }

    pub fn margin(&self) -> f32 {
        self.margin
    }

    pub fn flip(&self) -> bool {
        self.flip
    }

    pub fn shift(&self) -> bool {
        self.shift
    }

    pub fn dismissible(&self) -> bool {
        self.dismissible
    }

    pub fn focus(&self) -> bool {
        self.focus
    }

    pub fn on_dismiss(&self) -> Option<&str> {
        self.on_dismiss.as_deref()
    }
}

pub const POPOVER_Z_INDEX: i32 = 80_000;

pub fn popup_kind(role: crate::style::Role) -> PopupKind {
    use crate::style::Role;
    match role {
        Role::Menu => PopupKind::Menu,
        Role::List => PopupKind::Listbox,
        Role::Tree => PopupKind::Tree,
        Role::Table => PopupKind::Grid,
        _ => PopupKind::Dialog,
    }
}
