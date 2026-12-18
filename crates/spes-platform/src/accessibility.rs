use accesskit::{
    Action, ActionData, Node, NodeId as AccessNodeId, Rect as AccessRect, Role as AccessRole,
    TreeId, TreeInfo, TreeUpdate,
};
use spes_document::Role;
use spes_ui::{SemanticAction, Semantics};

fn role(role: Role) -> AccessRole {
    match role {
        Role::Generic => AccessRole::GenericContainer,
        Role::Button => AccessRole::Button,
        Role::Label => AccessRole::Label,
        Role::Paragraph => AccessRole::Paragraph,
        Role::Image => AccessRole::Image,
        Role::Link => AccessRole::Link,
        Role::TextInput => AccessRole::TextInput,
        Role::List => AccessRole::List,
        Role::ListItem => AccessRole::ListItem,
        Role::Checkbox => AccessRole::CheckBox,
    }
}

fn node_id(id: spes_document::NodeId) -> AccessNodeId {
    AccessNodeId(id.as_u64())
}

fn node(node: &spes_ui::SemanticsNode) -> Node {
    let mut accessibility = Node::new(role(node.role));
    accessibility.set_bounds(AccessRect {
        x0: f64::from(node.bounds.origin.x),
        y0: f64::from(node.bounds.origin.y),
        x1: f64::from(node.bounds.right()),
        y1: f64::from(node.bounds.bottom()),
    });
    if let Some(label) = &node.label {
        accessibility.set_label(label.clone());
    }
    if let Some(value) = &node.value {
        accessibility.set_value(value.clone());
    }
    if node.hidden {
        accessibility.set_hidden();
    }
    if node.disabled {
        accessibility.set_disabled();
    }
    if node.invalid {
        accessibility.set_invalid(accesskit::Invalid::True);
    }
    let children: Vec<AccessNodeId> = node.children.iter().copied().map(node_id).collect();
    accessibility.set_children(children);
    if node.clickable {
        accessibility.add_action(Action::Click);
    }
    if node.focusable && !node.disabled {
        accessibility.add_action(Action::Focus);
    }
    if node.editable && !node.disabled {
        accessibility.add_action(Action::SetValue);
    }
    if node.scrollable {
        accessibility.add_action(Action::ScrollUp);
        accessibility.add_action(Action::ScrollDown);
        accessibility.add_action(Action::ScrollLeft);
        accessibility.add_action(Action::ScrollRight);
        accessibility.add_action(Action::ScrollIntoView);
        accessibility.set_scroll_x(node.scroll.x as f64);
        accessibility.set_scroll_y(node.scroll.y as f64);
        accessibility.set_scroll_x_min(0.0);
        accessibility.set_scroll_y_min(0.0);
        accessibility.set_scroll_x_max(node.scroll_limit.width as f64);
        accessibility.set_scroll_y_max(node.scroll_limit.height as f64);
    }
    accessibility
}

pub fn tree_update(semantics: &Semantics) -> TreeUpdate {
    let root = node_id(semantics.root);
    let focus = semantics.focus.map(node_id).unwrap_or(root);
    let nodes = semantics
        .nodes
        .iter()
        .map(|item| (node_id(item.id), node(item)))
        .collect();
    TreeUpdate {
        nodes,
        tree: Some(TreeInfo {
            root,
            toolkit_name: Some("Spes".to_string()),
            toolkit_version: Some(env!("CARGO_PKG_VERSION").to_string()),
        }),
        tree_id: TreeId::ROOT,
        focus,
    }
}

pub fn action(action: Action, data: Option<&ActionData>) -> Option<SemanticAction> {
    match action {
        Action::Click => Some(SemanticAction::Click),
        Action::Focus => Some(SemanticAction::Focus),
        Action::Blur => Some(SemanticAction::Blur),
        Action::ScrollUp => Some(SemanticAction::ScrollUp),
        Action::ScrollDown => Some(SemanticAction::ScrollDown),
        Action::ScrollLeft => Some(SemanticAction::ScrollLeft),
        Action::ScrollRight => Some(SemanticAction::ScrollRight),
        Action::ScrollIntoView => Some(SemanticAction::ScrollIntoView),
        Action::SetValue => match data {
            Some(ActionData::Value(text)) => Some(SemanticAction::SetValue(text.to_string())),
            _ => None,
        },
        _ => None,
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use spes_geometry::Size;
    use spes_ui::Ui;

    #[test]
    fn builds_accessibility_tree() {
        let ui = Ui::from_toml(
            r##"
            [ui]
            name = "root"
            width = 200
            height = 100

            [[ui.children]]
            name = "button"
            role = "button"
            label = "Save"
            pointer = true
            focusable = true
            width = 80
            height = 30
            "##,
            Size::new(200.0, 100.0),
        );
        let semantics = ui.semantics();
        let update = tree_update(&semantics);
        let tree = update.tree.as_ref().unwrap();
        assert_eq!(tree.root, AccessNodeId(ui.document().root().as_u64()));
        let button = semantics
            .nodes
            .iter()
            .find(|node| node.label.as_deref() == Some("Save"))
            .unwrap();
        let accessibility = &update
            .nodes
            .iter()
            .find(|(id, _)| *id == node_id(button.id))
            .unwrap()
            .1;
        assert_eq!(accessibility.role(), AccessRole::Button);
        assert!(accessibility.supports_action(Action::Click));
        assert!(accessibility.supports_action(Action::Focus));
        assert_eq!(
            accessibility.bounds(),
            Some(AccessRect {
                x0: 0.0,
                y0: 0.0,
                x1: 80.0,
                y1: 30.0,
            })
        );
    }

    #[test]
    fn maps_actions_and_keys() {
        assert_eq!(action(Action::Click, None), Some(SemanticAction::Click));
        assert_eq!(
            action(Action::ScrollDown, None),
            Some(SemanticAction::ScrollDown)
        );
        assert_eq!(
            action(Action::SetValue, Some(&ActionData::Value("text".into()))),
            Some(SemanticAction::SetValue("text".to_string()))
        );
        let key = crate::input::key(&winit::keyboard::Key::Named(winit::keyboard::NamedKey::Tab));
        assert_eq!(key, spes_ui::Key::Named(spes_ui::NamedKey::Tab));
    }
}
