use spes_data::Date;
use spes_document::{NodeId, SortDirection};
use spes_geometry::Point;
use spes_transfer::{DropEffect, TransferData};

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
    pub position: Point,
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
    ValueChanged {
        node: NodeId,
        value: f64,
    },
    LinkActivated {
        node: NodeId,
        target: String,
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
    Submit {
        form: NodeId,
        valid: bool,
    },
    UnhandledKey(KeyInput),
    Copy,
    Cut,
    CopyRequested(TransferData),
    CutRequested(TransferData),
    PasteRequested,
    Paste(String),
    PasteRejected(spes_transfer::TransferError),
    Ime(ImeEvent),
    DragOver {
        target: Option<NodeId>,
        effect: DropEffect,
    },
    DragLeave,
    Drop {
        target: Option<NodeId>,
        data: TransferData,
        effect: DropEffect,
    },
    DragEnded {
        target: NodeId,
        effect: DropEffect,
    },
    SelectionChanged {
        node: NodeId,
        selected: bool,
    },
    SortRequested {
        node: NodeId,
        direction: SortDirection,
    },
    SelectChanged {
        node: NodeId,
        value: spes_data::Value,
    },
    DateChanged {
        node: NodeId,
        value: Date,
    },
    TimeChanged {
        node: NodeId,
        value: spes_data::Time,
    },
    DateTimeChanged {
        node: NodeId,
        value: spes_data::DateTime,
    },
    ExpandChanged {
        node: NodeId,
        expanded: bool,
    },
    CheckedChanged {
        node: NodeId,
        checked: bool,
    },
    PopoverDismissed {
        node: NodeId,
    },
    Reorder {
        node: NodeId,
        from: usize,
        to: usize,
    },
    MoveItem {
        from_list: NodeId,
        from: usize,
        to_list: NodeId,
        to: usize,
    },
    Undo {
        label: String,
    },
    Redo {
        label: String,
    },
}

impl UiEvent {
    pub fn pointer_position(&self) -> Option<Point> {
        match self {
            Self::Pointer { event, .. } => Some(event.position),
            _ => None,
        }
    }
}
