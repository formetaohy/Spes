use spes_document::NodeId;
use std::path::PathBuf;

pub use spes_input::{Key, KeyInput, KeyState, Modifiers, NamedKey};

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

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum UiEvent {
    Click(NodeId),
    FocusChanged(Option<NodeId>),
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
