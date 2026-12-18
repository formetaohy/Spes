use spes_document::NodeId;
use spes_geometry::Point;
use std::path::PathBuf;

pub use spes_input::{
    GestureInput, GestureKind, GesturePhase, Key, KeyInput, KeyState, Modifiers, NamedKey,
    PointerEvent, PointerId, PointerKind, PointerPhase, ScrollInput, ScrollPhase, ScrollSource,
};

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum ImeEvent {
    Enabled,
    Preedit {
        text: String,
        cursor: Option<(usize, usize)>,
    },
    Commit(String),
    Disabled,
}

#[derive(Clone, Debug, PartialEq)]
pub struct GestureEvent {
    pub target: Option<NodeId>,
    pub kind: GestureKind,
    pub phase: GesturePhase,
}

#[derive(Clone, Debug, PartialEq)]
pub enum UiEvent {
    Click(NodeId),
    FocusChanged(Option<NodeId>),
    Pointer {
        event: PointerEvent,
        target: Option<NodeId>,
    },
    Gesture(GestureEvent),
    TextChanged {
        node: NodeId,
        text: String,
    },
    ValidationChanged {
        node: NodeId,
        valid: bool,
        message: Option<String>,
    },
    Action {
        name: String,
        target: Option<NodeId>,
    },
    UnhandledKey(KeyInput),
    Copy,
    Cut,
    Paste(String),
    Ime(ImeEvent),
    DragHover(Option<PathBuf>),
    DropFile(PathBuf),
}

impl UiEvent {
    pub fn pointer_position(&self) -> Option<Point> {
        match self {
            Self::Pointer { event, .. } => Some(event.position),
            _ => None,
        }
    }
}
