use super::{Ui, UiEvent, UiResources};
use crate::input::{
    GestureEvent, GestureKind, GesturePhase, Key, KeyInput, PointerEvent, PointerId, PointerKind,
};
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

    pub(crate) fn resolve_handler(&self, id: NodeId, event: NodeEvent) -> Option<String> {
        let mut current = Some(id);
        while let Some(candidate) = current {
            if let Some(name) = self.document.node(candidate).handler(event) {
                return Some(name.to_string());
            }
            current = self.document.node(candidate).parent();
        }
        None
    }

    pub(crate) fn queue_callback(&mut self, node: NodeId, event: NodeEvent, payload: Value) {
        self.pending_callbacks.push(PendingCallback {
            node,
            event,
            payload,
        });
    }

    pub(crate) fn queue_pointer_event(
        &mut self,
        pointer: &PointerEvent,
        target: Option<NodeId>,
        delta: Point,
    ) {
        let Some(target) = target else {
            return;
        };
        if !self.document.contains(target) {
            return;
        }
        let event = match pointer.phase {
            crate::input::PointerPhase::Started => NodeEvent::PointerDown,
            crate::input::PointerPhase::Moved => NodeEvent::PointerMove,
            crate::input::PointerPhase::Ended => NodeEvent::PointerUp,
            crate::input::PointerPhase::Cancelled => NodeEvent::PointerCancel,
        };
        if self.resolve_handler(target, event).is_none() {
            return;
        }
        let payload = self.pointer_event_payload(event, target, pointer, delta);
        self.queue_callback(target, event, payload);
    }

    fn pointer_event_payload(
        &self,
        event: NodeEvent,
        node: NodeId,
        pointer: &PointerEvent,
        delta: Point,
    ) -> Value {
        let local = self
            .layout
            .transform(node)
            .inverse()
            .apply(pointer.position);
        let pointer_name = match pointer.kind {
            PointerKind::Mouse => "mouse",
            PointerKind::Pen => "pen",
            PointerKind::Touch => "touch",
        };
        let pointer_id = match pointer.pointer {
            PointerId::Mouse => 0,
            PointerId::Pen(id) | PointerId::Touch(id) => {
                i64::try_from(id).expect("pointer identifiers fit in an integer")
            }
        };
        self.event_payload_with(event, node, |table| {
            table.insert("pointer".to_string(), Value::Text(pointer_name.to_string()));
            table.insert("pointer_id".to_string(), Value::Int(pointer_id));
            table.insert("x".to_string(), Value::Float(f64::from(pointer.position.x)));
            table.insert("y".to_string(), Value::Float(f64::from(pointer.position.y)));
            table.insert("delta_x".to_string(), Value::Float(f64::from(delta.x)));
            table.insert("delta_y".to_string(), Value::Float(f64::from(delta.y)));
            table.insert("local_x".to_string(), Value::Float(f64::from(local.x)));
            table.insert("local_y".to_string(), Value::Float(f64::from(local.y)));
            table.insert("primary".to_string(), Value::Bool(pointer.primary));
            table.insert(
                "pressure".to_string(),
                pointer
                    .pressure
                    .map_or(Value::Null, |pressure| Value::Float(f64::from(pressure))),
            );
            table.insert("shift".to_string(), Value::Bool(pointer.modifiers.shift));
            table.insert(
                "control".to_string(),
                Value::Bool(pointer.modifiers.control),
            );
            table.insert("alt".to_string(), Value::Bool(pointer.modifiers.alt));
            table.insert(
                "super".to_string(),
                Value::Bool(pointer.modifiers.super_key),
            );
        })
    }

    pub(crate) fn queue_gesture_event(&mut self, gesture: &GestureEvent) {
        let Some(target) = gesture.target else {
            return;
        };
        if !self.document.contains(target) {
            return;
        }
        let event = match gesture.kind {
            GestureKind::Pinch { .. } => NodeEvent::Pinch,
            GestureKind::Rotate { .. } => NodeEvent::Rotate,
            GestureKind::Pan { .. } => NodeEvent::Pan,
            GestureKind::DoubleTap => NodeEvent::DoubleTap,
        };
        if self.resolve_handler(target, event).is_none() {
            return;
        }
        let payload = self.gesture_event_payload(event, target, gesture);
        self.queue_callback(target, event, payload);
    }

    fn gesture_event_payload(
        &self,
        event: NodeEvent,
        node: NodeId,
        gesture: &GestureEvent,
    ) -> Value {
        let phase = match gesture.phase {
            GesturePhase::Started => "started",
            GesturePhase::Moved => "moved",
            GesturePhase::Ended => "ended",
            GesturePhase::Cancelled => "cancelled",
        };
        let local = self
            .layout
            .transform(node)
            .inverse()
            .apply(gesture.position);
        self.event_payload_with(event, node, |table| {
            table.insert("phase".to_string(), Value::Text(phase.to_string()));
            table.insert("x".to_string(), Value::Float(f64::from(gesture.position.x)));
            table.insert("y".to_string(), Value::Float(f64::from(gesture.position.y)));
            table.insert("local_x".to_string(), Value::Float(f64::from(local.x)));
            table.insert("local_y".to_string(), Value::Float(f64::from(local.y)));
            match gesture.kind {
                GestureKind::Pinch { scale } => {
                    table.insert("scale".to_string(), Value::Float(f64::from(scale)));
                }
                GestureKind::Rotate { radians } => {
                    table.insert("radians".to_string(), Value::Float(f64::from(radians)));
                }
                GestureKind::Pan { delta } => {
                    table.insert("delta_x".to_string(), Value::Float(f64::from(delta.x)));
                    table.insert("delta_y".to_string(), Value::Float(f64::from(delta.y)));
                }
                GestureKind::DoubleTap => {}
            }
        })
    }

    pub(crate) fn queue_animation_end(&mut self, node: NodeId, name: &str) {
        let payload = self.event_payload_with(NodeEvent::AnimationEnd, node, |table| {
            table.insert("name".to_string(), Value::Text(name.to_string()));
        });
        self.queue_callback(node, NodeEvent::AnimationEnd, payload);
    }

    pub(crate) fn key_event_payload(
        &self,
        event: NodeEvent,
        node: NodeId,
        input: &KeyInput,
    ) -> Value {
        let key = match &input.key {
            Key::Named(named) => named.name().to_string(),
            Key::Character(text) => text.clone(),
            Key::Unidentified => "unidentified".to_string(),
        };
        self.event_payload_with(event, node, |table| {
            table.insert("key".to_string(), Value::Text(key));
            table.insert("shift".to_string(), Value::Bool(input.modifiers.shift));
            table.insert("control".to_string(), Value::Bool(input.modifiers.control));
            table.insert("alt".to_string(), Value::Bool(input.modifiers.alt));
            table.insert("super".to_string(), Value::Bool(input.modifiers.super_key));
            table.insert("repeat".to_string(), Value::Bool(input.repeat));
        })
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
    use crate::{
        GestureInput, GestureKind, GesturePhase, Key, KeyInput, KeyState, Modifiers, NamedKey, Ui,
        UiEvent,
    };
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

    const INPUT_DOCUMENT: &str = r##"
        [data]
        down = 0
        moves = 0
        up = 0
        cancel = 0
        target = ""
        pointer = ""
        local_x = 0.0
        delta_x = 0.0
        pinch_scale = 0.0
        pinch_phase = ""
        double_taps = 0
        key = ""
        key_repeat = false
        key_shift = false
        key_down = 0
        key_up = 0

        [actions]
        pointer_down = { ops = [
            { add = { path = "down", by = 1 } },
            { set = { path = "target", value = "{event.target}" } },
            { set = { path = "pointer", value = "{event.pointer}" } },
            { set = { path = "local_x", value = "{event.local_x}" } },
        ] }
        pointer_move = { ops = [
            { add = { path = "moves", by = 1 } },
            { set = { path = "delta_x", value = "{event.delta_x}" } },
        ] }
        pointer_up = { add = { path = "up", by = 1 } }
        pointer_cancel = { add = { path = "cancel", by = 1 } }
        pinch = { ops = [
            { set = { path = "pinch_scale", value = "{event.scale}" } },
            { set = { path = "pinch_phase", value = "{event.phase}" } },
        ] }
        double_tap = { add = { path = "double_taps", by = 1 } }
        key_down = { ops = [
            { add = { path = "key_down", by = 1 } },
            { set = { path = "key", value = "{event.key}" } },
            { set = { path = "key_repeat", value = "{event.repeat}" } },
            { set = { path = "key_shift", value = "{event.shift}" } },
        ] }
        key_up = { add = { path = "key_up", by = 1 } }

        [ui]
        width = 200
        height = 100

        [[ui.children]]
        name = "pad"
        pointer = true
        focusable = true
        width = 60
        height = 60
        on_pointer_down = "pointer_down"
        on_pointer_move = "pointer_move"
        on_pointer_up = "pointer_up"
        on_pointer_cancel = "pointer_cancel"
        on_pinch = "pinch"
        on_double_tap = "double_tap"
        on_key_down = "key_down"
        on_key_up = "key_up"

        [[ui.children]]
        name = "other"
        position = "absolute"
        left = 120
        top = 0
        width = 60
        height = 60
        pointer = true
    "##;

    #[test]
    fn pointer_gesture_and_key_callbacks_receive_payloads_and_implicit_capture() {
        let mut ui = Ui::from_toml(INPUT_DOCUMENT, Size::new(200.0, 100.0));
        let pad = ui.document().find("pad").unwrap();
        let other = ui.document().find("other").unwrap();

        assert_eq!(ui.pointer_down(Point::new(10.0, 12.0)), Some(pad));
        assert_eq!(value(&ui, "down"), Value::Int(1));
        assert_eq!(value(&ui, "target").as_text(), "pad");
        assert_eq!(value(&ui, "pointer").as_text(), "mouse");
        assert!((value(&ui, "local_x").as_float() - 10.0).abs() < 0.001);

        ui.pointer_move(Point::new(30.0, 12.0));
        assert_eq!(value(&ui, "moves"), Value::Int(1));
        assert!((value(&ui, "delta_x").as_float() - 20.0).abs() < 0.001);
        ui.pointer_move(Point::new(150.0, 12.0));
        assert_eq!(value(&ui, "moves"), Value::Int(2));
        assert!((value(&ui, "delta_x").as_float() - 120.0).abs() < 0.001);
        assert_eq!(
            ui.pointer_up(Point::new(150.0, 12.0)),
            Some(UiEvent::Click(pad))
        );
        assert_eq!(value(&ui, "up"), Value::Int(1));
        assert_eq!(ui.hit_test(Point::new(150.0, 12.0)), Some(other));
        assert_eq!(value(&ui, "cancel"), Value::Int(0));

        ui.store_mut().set(&Path::parse("up"), Value::Int(0));
        ui.pointer_event(crate::PointerEvent::mouse(
            crate::PointerPhase::Cancelled,
            Point::new(150.0, 12.0),
        ));
        assert_eq!(value(&ui, "cancel"), Value::Int(0));
        ui.pointer_event(crate::PointerEvent::mouse(
            crate::PointerPhase::Started,
            Point::new(10.0, 12.0),
        ));
        ui.pointer_event(crate::PointerEvent::mouse(
            crate::PointerPhase::Cancelled,
            Point::new(30.0, 12.0),
        ));
        assert_eq!(value(&ui, "cancel"), Value::Int(1));
        assert_eq!(ui.pointer_capture(crate::PointerId::Mouse), None);

        ui.gesture(GestureInput {
            kind: GestureKind::Pinch { scale: 1.5 },
            phase: GesturePhase::Moved,
            position: Some(Point::new(20.0, 20.0)),
        });
        assert!((value(&ui, "pinch_scale").as_float() - 1.5).abs() < 0.001);
        assert_eq!(value(&ui, "pinch_phase").as_text(), "moved");
        ui.gesture(GestureInput {
            kind: GestureKind::DoubleTap,
            phase: GesturePhase::Ended,
            position: Some(Point::new(20.0, 20.0)),
        });
        assert_eq!(value(&ui, "double_taps"), Value::Int(1));

        ui.pointer_event(crate::PointerEvent::touch(
            4,
            crate::PointerPhase::Started,
            Point::new(10.0, 10.0),
            None,
            true,
        ));
        ui.pointer_event(crate::PointerEvent::touch(
            5,
            crate::PointerPhase::Started,
            Point::new(30.0, 10.0),
            None,
            false,
        ));
        assert!((value(&ui, "pinch_scale").as_float() - 1.0).abs() < 0.001);
        assert_eq!(value(&ui, "pinch_phase").as_text(), "started");
        ui.pointer_event(crate::PointerEvent::touch(
            5,
            crate::PointerPhase::Moved,
            Point::new(50.0, 10.0),
            None,
            false,
        ));
        assert!((value(&ui, "pinch_scale").as_float() - 2.0).abs() < 0.001);
        assert_eq!(value(&ui, "pinch_phase").as_text(), "moved");
        ui.pointer_event(crate::PointerEvent::touch(
            5,
            crate::PointerPhase::Ended,
            Point::new(50.0, 10.0),
            None,
            false,
        ));
        assert_eq!(value(&ui, "pinch_phase").as_text(), "ended");
        ui.pointer_event(crate::PointerEvent::touch(
            4,
            crate::PointerPhase::Ended,
            Point::new(10.0, 10.0),
            None,
            true,
        ));

        ui.set_focus(Some(pad));
        ui.take_events();
        let released = ui.key(
            KeyInput::new(Key::Named(NamedKey::ArrowLeft), KeyState::Released).with_modifiers(
                Modifiers {
                    shift: true,
                    ..Modifiers::default()
                },
            ),
        );
        assert_eq!(released, None);
        assert_eq!(value(&ui, "key_up"), Value::Int(1));

        let pressed = ui.key(
            KeyInput::new(Key::Character("x".into()), KeyState::Pressed)
                .with_modifiers(Modifiers {
                    shift: true,
                    ..Modifiers::default()
                })
                .repeat(true),
        );
        assert_eq!(pressed, None);
        assert_eq!(ui.focused(), Some(pad));
        assert_eq!(value(&ui, "key_down"), Value::Int(1));
        assert_eq!(value(&ui, "key").as_text(), "x");
        assert!(value(&ui, "key_repeat").as_bool());
        assert!(value(&ui, "key_shift").as_bool());

        let arrow = KeyInput::new(Key::Named(NamedKey::ArrowRight), KeyState::Pressed);
        assert_eq!(ui.key(arrow), None);
        assert_eq!(value(&ui, "key_down"), Value::Int(2));
        assert_eq!(value(&ui, "key").as_text(), "arrow_right");
        assert_eq!(ui.focused(), Some(pad));
    }

    #[test]
    fn touch_pointer_handlers_capture_and_suppress_scroll() {
        let source = r##"
            [data]
            moves = 0

            [actions]
            drag = { add = { path = "moves", by = 1 } }

            [ui]
            width = 120
            height = 80
            overflow = "scroll"

            [[ui.children]]
            width = 120
            height = 400

            [[ui.children]]
            name = "handle"
            position = "absolute"
            left = 10
            top = 10
            width = 30
            height = 30
            pointer = true
            on_pointer_move = "drag"

            [[ui.children]]
            width = 120
            height = 400
        "##;
        let mut ui = Ui::from_toml(source, Size::new(120.0, 80.0));
        ui.pointer_event(crate::PointerEvent::touch(
            1,
            crate::PointerPhase::Started,
            Point::new(20.0, 20.0),
            None,
            true,
        ));
        ui.pointer_event(crate::PointerEvent::touch(
            1,
            crate::PointerPhase::Moved,
            Point::new(30.0, 60.0),
            None,
            true,
        ));
        assert_eq!(value(&ui, "moves"), Value::Int(1));
        assert_eq!(
            ui.scroll_offset(ui.document().root())
                .unwrap_or(Point::ZERO),
            Point::ZERO
        );
    }
}
