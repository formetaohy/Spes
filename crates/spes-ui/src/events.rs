use super::{Ui, UiEvent, UiResources};
use spes_data::Value;
use spes_document::{NodeEvent, NodeId, Role};
use spes_geometry::Point;
use std::collections::BTreeMap;

#[derive(Clone, Debug)]
pub(crate) struct PendingCallback {
    pub(crate) node: NodeId,
    pub(crate) event: NodeEvent,
    pub(crate) payload: Value,
}

impl Ui {
    pub(crate) fn dispatch_callbacks_with(&mut self, resources: &mut UiResources) {
        loop {
            self.collect_transition_callbacks();
            if self.pending_callbacks.is_empty() {
                break;
            }
            let callbacks = std::mem::take(&mut self.pending_callbacks);
            for callback in callbacks {
                self.dispatch_callback_with(resources, callback);
            }
        }
    }

    fn collect_transition_callbacks(&mut self) {
        let focused = self.focused.filter(|id| self.document.contains(*id));
        if focused != self.reported_focus {
            if let Some(old) = self.reported_focus.filter(|id| self.document.contains(*id)) {
                let payload = self.event_payload(NodeEvent::Blur, old);
                self.pending_callbacks.push(PendingCallback {
                    node: old,
                    event: NodeEvent::Blur,
                    payload,
                });
            }
            if let Some(new) = focused {
                let payload = self.event_payload(NodeEvent::Focus, new);
                self.pending_callbacks.push(PendingCallback {
                    node: new,
                    event: NodeEvent::Focus,
                    payload,
                });
            }
            self.reported_focus = focused;
        }
        let hovered = self
            .mouse_hovered()
            .filter(|id| self.document.contains(*id));
        if hovered != self.reported_hover {
            if let Some(old) = self.reported_hover.filter(|id| self.document.contains(*id)) {
                let payload = self.event_payload(NodeEvent::Leave, old);
                self.pending_callbacks.push(PendingCallback {
                    node: old,
                    event: NodeEvent::Leave,
                    payload,
                });
            }
            if let Some(new) = hovered {
                let payload = self.event_payload(NodeEvent::Hover, new);
                self.pending_callbacks.push(PendingCallback {
                    node: new,
                    event: NodeEvent::Hover,
                    payload,
                });
            }
            self.reported_hover = hovered;
        }
        let scroll_ids: Vec<NodeId> = self.scrolls.keys().copied().collect();
        for id in scroll_ids {
            let Some(state) = self.scrolls.get(&id) else {
                continue;
            };
            let offset = state.offset;
            let limit = state.limit;
            let previous = self
                .reported_scrolls
                .get(&id)
                .copied()
                .unwrap_or(Point::ZERO);
            if offset == previous {
                continue;
            }
            self.reported_scrolls.insert(id, offset);
            let payload = self.event_payload_with(NodeEvent::Scroll, id, |table| {
                table.insert("x".to_string(), Value::Float(f64::from(offset.x)));
                table.insert("y".to_string(), Value::Float(f64::from(offset.y)));
                table.insert("limit_x".to_string(), Value::Float(f64::from(limit.width)));
                table.insert("limit_y".to_string(), Value::Float(f64::from(limit.height)));
            });
            self.pending_callbacks.push(PendingCallback {
                node: id,
                event: NodeEvent::Scroll,
                payload,
            });
        }
        self.reported_scrolls
            .retain(|id, _| self.scrolls.contains_key(id));
    }

    fn dispatch_callback_with(&mut self, resources: &mut UiResources, callback: PendingCallback) {
        if !self.document.contains(callback.node) {
            return;
        }
        let Some(action) = self.resolve_handler(callback.node, callback.event) else {
            return;
        };
        self.invoke_action_payload_with(
            resources,
            &action,
            Some(callback.node),
            Some(callback.payload),
        );
    }

    fn resolve_handler(&self, id: NodeId, event: NodeEvent) -> Option<String> {
        let mut current = Some(id);
        while let Some(candidate) = current {
            if let Some(name) = self.document.node(candidate).handler(event) {
                return Some(name.to_string());
            }
            current = self.document.node(candidate).parent();
        }
        None
    }

    fn event_payload(&self, event: NodeEvent, node: NodeId) -> Value {
        self.event_payload_with(event, node, |_| {})
    }

    fn event_payload_with(
        &self,
        event: NodeEvent,
        node: NodeId,
        extra: impl FnOnce(&mut BTreeMap<String, Value>),
    ) -> Value {
        let mut table = BTreeMap::new();
        table.insert(
            "type".to_string(),
            Value::Text(event.event_type().to_string()),
        );
        let target = self
            .document
            .node(node)
            .name()
            .map(|name| Value::Text(name.to_string()))
            .unwrap_or(Value::Null);
        table.insert("target".to_string(), target);
        extra(&mut table);
        Value::Table(table)
    }

    pub(crate) fn submit_form_with(
        &mut self,
        resources: &mut UiResources,
        target: Option<NodeId>,
    ) -> bool {
        let Some(origin) = target
            .or(self.focused)
            .filter(|id| self.document.contains(*id))
        else {
            return false;
        };
        let mut form = None;
        let mut current = Some(origin);
        while let Some(id) = current {
            if self.document.node(id).role() == Role::Form {
                form = Some(id);
                break;
            }
            current = self.document.node(id).parent();
        }
        let Some(form) = form else {
            return false;
        };
        let valid = self.form_valid(form);
        self.events.push(UiEvent::Submit { form, valid });
        if !valid {
            let invalid = self.document.subtree(form).into_iter().find(|id| {
                self.resolved
                    .get(id)
                    .is_some_and(|resolved| resolved.validation_error.is_some())
            });
            if let Some(invalid) = invalid
                && self.is_focusable_node(invalid)
                && self.focused != Some(invalid)
            {
                self.set_focus_with(resources, Some(invalid));
                self.scroll_into_view(resources, invalid);
            }
            return true;
        }
        if let Some(action) = self
            .document
            .node(form)
            .handler(NodeEvent::Submit)
            .map(str::to_string)
        {
            let payload = self.event_payload_with(NodeEvent::Submit, form, |table| {
                table.insert("valid".to_string(), Value::Bool(true));
            });
            self.invoke_action_payload_with(resources, &action, Some(form), Some(payload));
        }
        true
    }
}

#[cfg(test)]
mod tests {
    use crate::{Key, KeyInput, KeyState, NamedKey, Ui, UiEvent};
    use spes_data::{Path, Value};
    use spes_geometry::{Point, Size};

    const DOCUMENT: &str = r##"
        [data]
        email = ""
        name = "Ada"
        focus_target = ""
        blur_target = ""
        hovered = 0
        left = 0
        scroll_count = 0
        scroll_y = 0.0
        submit_target = ""
        submit_valid = false
        submitted = 0

        [actions]
        record_focus = { set = { path = "focus_target", value = "{event.target}" } }
        record_blur = { set = { path = "blur_target", value = "{event.target}" } }
        hover_enter = { add = { path = "hovered", by = 1 } }
        hover_exit = { add = { path = "left", by = 1 } }
        scroll_seen = { ops = [
            { add = { path = "scroll_count", by = 1 } },
            { set = { path = "scroll_y", value = "{event.y}" } },
        ] }
        submit_ok = { ops = [
            { add = { path = "submitted", by = 1 } },
            { set = { path = "submit_target", value = "{event.target}" } },
            { set = { path = "submit_valid", value = "{event.valid}" } },
        ] }

        [ui]
        width = 400
        height = 300
        direction = "column"

        [[ui.children]]
        name = "contact"
        role = "form"
        on_submit = "submit_ok"
        on_focus = "record_focus"
        width = 300
        height = 150
        direction = "column"

        [[ui.children.children]]
        name = "email"
        role = "text_input"
        text = "{email}"
        label = "Email"
        validate = { required = true, message = "email required" }
        on_blur = "record_blur"
        focusable = true
        width = 240
        height = 30

        [[ui.children.children]]
        name = "name"
        role = "text_input"
        text = "{name}"
        label = "Name"
        on_blur = "record_blur"
        focusable = true
        width = 240
        height = 30

        [[ui.children.children]]
        name = "submit"
        role = "button"
        label = "Submit"
        on_click = "submit"
        focusable = true
        pointer = true
        width = 100
        height = 30

        [[ui.children]]
        name = "hover_box"
        width = 80
        height = 40
        background = "#224466"
        pointer = true
        on_hover = "hover_enter"
        on_leave = "hover_exit"

        [[ui.children]]
        name = "scroller"
        width = 100
        height = 40
        overflow = "scroll"
        on_scroll = "scroll_seen"

        [[ui.children.children]]
        name = "content"
        width = 100
        height = 200
    "##;

    fn press_enter() -> KeyInput {
        KeyInput::new(Key::Named(NamedKey::Enter), KeyState::Pressed)
    }

    fn value(ui: &Ui, path: &str) -> Value {
        ui.store().expect(&Path::parse(path)).clone()
    }

    fn center(ui: &Ui, id: spes_document::NodeId) -> Point {
        let rect = ui.bounds(id).copied().expect("the node has bounds");
        Point::new(
            rect.origin.x + rect.size.width * 0.5,
            rect.origin.y + rect.size.height * 0.5,
        )
    }

    #[test]
    fn transition_callbacks_forms_and_payloads_dispatch() {
        let mut ui = Ui::from_toml(DOCUMENT, Size::new(400.0, 300.0));
        let form = ui.document().find("contact").unwrap();
        let email = ui.document().find("email").unwrap();
        let name = ui.document().find("name").unwrap();
        let submit = ui.document().find("submit").unwrap();
        let hover_box = ui.document().find("hover_box").unwrap();
        let scroller = ui.document().find("scroller").unwrap();

        ui.set_focus(Some(name));
        assert_eq!(value(&ui, "focus_target").as_text(), "name");
        ui.set_focus(Some(email));
        assert_eq!(value(&ui, "blur_target").as_text(), "name");
        assert_eq!(value(&ui, "focus_target").as_text(), "email");
        ui.set_focus(Some(email));
        assert_eq!(value(&ui, "blur_target").as_text(), "name");

        ui.key(press_enter());
        assert_eq!(value(&ui, "submitted"), Value::Int(0));
        assert!(ui.take_events().iter().any(|event| matches!(
            event,
            UiEvent::Submit { form: node, valid: false } if *node == form
        )));

        ui.set_focus(Some(name));
        ui.take_events();
        ui.key(press_enter());
        assert_eq!(ui.focused(), Some(email));
        assert_eq!(value(&ui, "submitted"), Value::Int(0));
        assert!(ui.take_events().iter().any(|event| matches!(
            event,
            UiEvent::Submit { form: node, valid: false } if *node == form
        )));

        ui.store_mut()
            .set(&Path::parse("email"), Value::Text("ada@example.com".into()));
        ui.update();
        ui.set_focus(Some(name));
        ui.key(press_enter());
        assert_eq!(value(&ui, "submitted"), Value::Int(1));
        assert_eq!(value(&ui, "submit_target").as_text(), "contact");
        assert!(value(&ui, "submit_valid").as_bool());
        let events = ui.take_events();
        assert!(events.iter().any(|event| matches!(
            event,
            UiEvent::Submit { form: node, valid: true } if *node == form
        )));
        assert!(events.iter().any(|event| matches!(
            event,
            UiEvent::Action { name, .. } if name == "submit_ok"
        )));

        let button_center = center(&ui, submit);
        ui.pointer_down(button_center);
        ui.pointer_up(button_center);
        assert_eq!(value(&ui, "submitted"), Value::Int(2));
        ui.take_events();

        let hover_center = center(&ui, hover_box);
        ui.pointer_move(hover_center);
        assert_eq!(ui.hovered(), Some(hover_box));
        assert_eq!(value(&ui, "hovered"), Value::Int(1));
        ui.pointer_move(hover_center);
        assert_eq!(value(&ui, "hovered"), Value::Int(1));
        ui.pointer_move(Point::new(390.0, 290.0));
        assert_eq!(value(&ui, "left"), Value::Int(1));
        ui.pointer_move(hover_center);
        ui.pointer_move(Point::new(390.0, 290.0));
        assert_eq!(value(&ui, "hovered"), Value::Int(2));
        assert_eq!(value(&ui, "left"), Value::Int(2));

        let scroll_center = center(&ui, scroller);
        assert!(ui.scroll_at(scroll_center, Point::new(0.0, 60.0)));
        let offset = ui.scroll_offset(scroller).unwrap();
        assert!(offset.y > 0.0);
        assert_eq!(value(&ui, "scroll_count"), Value::Int(1));
        assert!((value(&ui, "scroll_y").as_float() - f64::from(offset.y)).abs() < 0.001);
    }
}
