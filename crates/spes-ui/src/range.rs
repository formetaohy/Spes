use super::{Ui, UiEvent, UiResources};
use crate::input::{Key, KeyInput, KeyState, NamedKey};
use spes_data::{Value, resolve_path};
use spes_document::{Binding, Direction, NodeId, NumericValue, Role};
use spes_geometry::Point;

impl Ui {
    pub fn numeric_value(&self, id: NodeId) -> Option<NumericValue> {
        self.resolved.get(&id).and_then(|resolved| resolved.numeric)
    }

    pub(crate) fn is_range_writable(&self, id: NodeId) -> bool {
        if !self.document.contains(id) {
            return false;
        }
        let Some(resolved) = self.resolved.get(&id) else {
            return false;
        };
        let node = self.document.node(id);
        resolved.visible
            && !resolved.disabled
            && !resolved.read_only
            && resolved.style.display != spes_document::Display::None
            && node.role().is_range_interactive()
            && resolved.numeric.is_some()
            && matches!(node.value_binding(), Some(Binding::Path(_)))
    }

    pub(crate) fn is_slider_writable(&self, id: NodeId) -> bool {
        self.document.contains(id)
            && self.document.node(id).role() == Role::Slider
            && self.is_range_writable(id)
    }

    pub fn set_numeric_value(&mut self, id: NodeId, value: f64) -> Option<UiEvent> {
        self.with_resources(|ui, resources| ui.set_numeric_value_with(resources, id, value))
    }

    pub(crate) fn set_numeric_value_with(
        &mut self,
        resources: &mut UiResources,
        id: NodeId,
        value: f64,
    ) -> Option<UiEvent> {
        self.update_with(resources);
        if !self.is_range_writable(id) {
            return None;
        }
        let numeric = self
            .resolved
            .get(&id)
            .and_then(|resolved| resolved.numeric)
            .expect("a writable range control resolves a numeric value");
        let next = numeric.clamp_value(value);
        if next == numeric.value {
            return None;
        }
        let binding = self
            .document
            .node(id)
            .value_binding()
            .cloned()
            .expect("a writable range control binds its value");
        let Binding::Path(path) = binding else {
            unreachable!("a writable range control binds a data path");
        };
        let path = resolve_path(&path, self.document.node(id).scope());
        let stored = match self.store.expect(&path) {
            Value::Int(_) if next.fract() == 0.0 => Value::Int(next as i64),
            _ => Value::Float(next),
        };
        if !self.store.set_exact(&path, stored) {
            return None;
        }
        self.update_with(resources);
        self.invoke_change_action_with(resources, id);
        Some(UiEvent::ValueChanged {
            node: id,
            value: next,
        })
    }

    fn invoke_change_action_with(&mut self, resources: &mut UiResources, id: NodeId) {
        let mut current = Some(id);
        let mut action = None;
        while let Some(candidate) = current {
            if let Some(name) = self.document.node(candidate).on_change() {
                action = Some(name.to_string());
                break;
            }
            current = self.document.node(candidate).parent();
        }
        if let Some(name) = action {
            self.invoke_action_with(resources, &name, Some(id));
        }
    }

    pub(crate) fn range_key_with(
        &mut self,
        resources: &mut UiResources,
        input: &KeyInput,
    ) -> Option<Option<UiEvent>> {
        if input.state != KeyState::Pressed {
            return None;
        }
        if input.modifiers.control || input.modifiers.alt || input.modifiers.super_key {
            return None;
        }
        let id = self.focused?;
        if !self.is_range_writable(id) {
            return None;
        }
        let numeric = self
            .resolved
            .get(&id)
            .and_then(|resolved| resolved.numeric)
            .expect("a writable range control resolves a numeric value");
        let event = match input.key {
            Key::Named(NamedKey::ArrowRight | NamedKey::ArrowUp) => {
                self.set_numeric_value_with(resources, id, numeric.stepped(1.0))
            }
            Key::Named(NamedKey::ArrowLeft | NamedKey::ArrowDown) => {
                self.set_numeric_value_with(resources, id, numeric.stepped(-1.0))
            }
            Key::Named(NamedKey::PageUp) => {
                self.set_numeric_value_with(resources, id, numeric.jumped(1.0))
            }
            Key::Named(NamedKey::PageDown) => {
                self.set_numeric_value_with(resources, id, numeric.jumped(-1.0))
            }
            Key::Named(NamedKey::Home) => self.set_numeric_value_with(resources, id, numeric.min),
            Key::Named(NamedKey::End) => self.set_numeric_value_with(resources, id, numeric.max),
            _ => return None,
        };
        Some(event)
    }

    pub(crate) fn pointer_range_value_with(
        &mut self,
        resources: &mut UiResources,
        id: NodeId,
        point: Point,
    ) -> Option<UiEvent> {
        if !self.is_slider_writable(id) {
            return None;
        }
        let numeric = self
            .resolved
            .get(&id)
            .and_then(|resolved| resolved.numeric)
            .expect("a writable slider resolves a numeric value");
        let rect = *self.layout.rect(id)?;
        let style = &self.resolved.get(&id)?.style;
        let content = rect.inset(style.border_width).inset(style.padding);
        let local = self.layout.transform(id).inverse().apply(point);
        let fraction = match style.direction {
            Direction::Row => {
                ((local.x - content.origin.x) / content.size.width.max(1.0)).clamp(0.0, 1.0)
            }
            Direction::Column => {
                1.0 - ((local.y - content.origin.y) / content.size.height.max(1.0)).clamp(0.0, 1.0)
            }
        };
        let raw = numeric.min + (numeric.max - numeric.min) * f64::from(fraction);
        self.set_numeric_value_with(resources, id, numeric.snap(raw))
    }
}
