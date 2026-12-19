use super::{Ui, UiEvent, UiResources};
use spes_document::{NodeEvent, NodeId, Overflow};
use spes_geometry::Point;
use spes_input::{
    GestureKind, GesturePhase, PointerEvent, PointerId, PointerKind, PointerPhase, ScrollInput,
    ScrollPhase, ScrollSource,
};
use spes_paint::scrollbar_geometry;
use std::collections::hash_map::Entry;

pub(crate) const TOUCH_SLOP: f32 = 6.0;

fn difference(origin: Point, target: Point) -> Point {
    Point::new(target.x - origin.x, target.y - origin.y)
}

fn magnitude(point: Point) -> f32 {
    point.x.hypot(point.y)
}

#[derive(Clone, Copy)]
pub(crate) struct ScrollbarDrag {
    scroll: NodeId,
    horizontal: bool,
    grab: f32,
}

#[derive(Clone, Copy)]
pub(super) enum ScrollbarHit {
    Thumb(ScrollbarDrag),
    Track {
        scroll: NodeId,
        horizontal: bool,
        forward: bool,
    },
}

pub(crate) struct PointerState {
    pub kind: PointerKind,
    pub position: Point,
    pub active: bool,
    pub hovered: Option<NodeId>,
    pub down: Option<NodeId>,
    scrollbar: Option<ScrollbarDrag>,
    pub touch_scroll: Option<NodeId>,
    pub touch_start: Point,
    pub touch_last: Point,
    pub multi_touch: bool,
}

impl PointerState {
    fn new(kind: PointerKind, position: Point) -> Self {
        Self {
            kind,
            position,
            active: false,
            hovered: None,
            down: None,
            scrollbar: None,
            touch_scroll: None,
            touch_start: position,
            touch_last: position,
            multi_touch: false,
        }
    }
}

pub(crate) struct TouchGesture {
    target: Option<NodeId>,
    last_distance: f32,
    last_angle: f32,
    last_centroid: Point,
}

pub(crate) struct PointerOutcome {
    pub target: Option<NodeId>,
    pub events: Vec<UiEvent>,
}

impl Ui {
    pub(super) fn initialize_pointer(&mut self) {
        self.finish_all_pointer_history();
        self.pointers.clear();
        self.captures.clear();
        self.touch_gesture = None;
        self.selection_handles = None;
        self.touch_selection = None;
        self.touch_selection_hold = None;
        self.table_drag = None;
    }

    fn begin_pointer_history(&mut self, pointer: PointerId) {
        if self.history_pointers.insert(pointer) {
            self.store.begin_transaction("Adjust value");
        }
    }

    fn finish_pointer_history(&mut self, pointer: PointerId) {
        if self.history_pointers.remove(&pointer) {
            self.store.commit_transaction();
        }
    }

    fn finish_all_pointer_history(&mut self) {
        let pointers: Vec<PointerId> = self.history_pointers.drain().collect();
        for _ in pointers {
            self.store.commit_transaction();
        }
    }

    fn pointer_kind(pointer: PointerId) -> PointerKind {
        match pointer {
            PointerId::Mouse => PointerKind::Mouse,
            PointerId::Pen(_) => PointerKind::Pen,
            PointerId::Touch(_) => PointerKind::Touch,
        }
    }

    pub(super) fn pointer_invalidated(&mut self, id: NodeId) {
        for state in self.pointers.values_mut() {
            if state.hovered == Some(id) {
                state.hovered = None;
            }
            if state.down == Some(id) {
                state.down = None;
            }
            if state.scrollbar.is_some_and(|drag| drag.scroll == id) {
                state.scrollbar = None;
            }
            if state.touch_scroll == Some(id) {
                state.touch_scroll = None;
            }
        }
        let finished: Vec<PointerId> = self
            .captures
            .iter()
            .filter(|(_, target)| **target == id)
            .map(|(pointer, _)| *pointer)
            .collect();
        self.captures.retain(|_, target| *target != id);
        for pointer in finished {
            self.finish_pointer_history(pointer);
        }
        if let Some(gesture) = &mut self.touch_gesture
            && gesture.target == Some(id)
        {
            gesture.target = None;
        }
    }

    pub(super) fn clear_pointer_state(&mut self, nodes: &mut Vec<Option<NodeId>>) {
        let pointers: Vec<PointerId> = self.pointers.keys().copied().collect();
        for pointer in pointers {
            self.finish_selection_handle_pointer(pointer);
        }
        for state in self.pointers.values_mut() {
            nodes.push(state.hovered.take());
            nodes.push(state.down.take());
            state.scrollbar = None;
            state.active = false;
            state.multi_touch = false;
            if let Some(scroll) = state.touch_scroll.take() {
                if let Some(state) = self.scrolls.get_mut(&scroll) {
                    state.cancel_tracking();
                }
                nodes.push(Some(scroll));
            }
        }
        self.pointers.clear();
        self.captures.clear();
        self.finish_all_pointer_history();
        self.touch_gesture = None;
    }

    pub(super) fn pointer_leave_state(&mut self, pointer: PointerId) -> Option<NodeId> {
        let state = self.pointers.get_mut(&pointer)?;
        let old = state.hovered.take();
        if state.kind == PointerKind::Mouse {
            state.position = Point::ZERO;
        }
        old
    }

    pub(super) fn mouse_hovered(&self) -> Option<NodeId> {
        self.pointers
            .get(&PointerId::Mouse)
            .and_then(|state| state.hovered)
    }

    pub(super) fn mouse_pressed(&self) -> Option<NodeId> {
        self.pointers
            .get(&PointerId::Mouse)
            .and_then(|state| state.down)
    }

    pub(super) fn is_hovered(&self, id: NodeId) -> bool {
        self.pointers
            .values()
            .any(|state| state.kind != PointerKind::Touch && state.hovered == Some(id))
    }

    pub(super) fn is_pressed(&self, id: NodeId) -> bool {
        self.pointers.values().any(|state| state.down == Some(id))
    }

    pub fn pointer_capture(&self, pointer: PointerId) -> Option<NodeId> {
        self.captures.get(&pointer).copied()
    }

    pub fn set_pointer_capture(&mut self, pointer: PointerId, target: NodeId) {
        assert!(
            self.document.contains(target),
            "a captured pointer targets a node in the document"
        );
        assert!(
            self.pointers
                .get(&pointer)
                .is_some_and(|state| state.active),
            "pointer capture requires an active pointer"
        );
        self.captures.insert(pointer, target);
    }

    pub fn release_pointer_capture(&mut self, pointer: PointerId) {
        self.captures.remove(&pointer);
        self.finish_pointer_history(pointer);
    }

    pub fn pointer_event(&mut self, event: PointerEvent) -> Vec<UiEvent> {
        self.with_resources(|ui, resources| ui.pointer_event_with(resources, event).events)
    }

    fn has_pointer_handler(&self, id: NodeId) -> bool {
        let mut current = Some(id);
        while let Some(candidate) = current {
            let node = self.document.node(candidate);
            if [
                NodeEvent::PointerDown,
                NodeEvent::PointerMove,
                NodeEvent::PointerUp,
                NodeEvent::PointerCancel,
            ]
            .into_iter()
            .any(|event| node.handler(event).is_some())
            {
                return true;
            }
            current = node.parent();
        }
        false
    }

    pub(super) fn pointer_event_with(
        &mut self,
        resources: &mut UiResources,
        event: PointerEvent,
    ) -> PointerOutcome {
        assert_eq!(
            event.kind,
            Self::pointer_kind(event.pointer),
            "a pointer event kind matches its pointer id"
        );
        self.update_with(resources);
        let previous = self
            .pointers
            .get(&event.pointer)
            .map(|state| state.position);
        if event.phase == PointerPhase::Started {
            self.dismiss_popovers_outside_with(resources, event.position);
        }
        let outcome = match event.phase {
            PointerPhase::Started => self.pointer_started(resources, event),
            PointerPhase::Moved => self.pointer_moved(resources, event),
            PointerPhase::Ended => self.pointer_ended(resources, event, false),
            PointerPhase::Cancelled => self.pointer_ended(resources, event, true),
        };
        let outcome = if self.menu_overlay.is_some() {
            self.handle_menu_pointer(resources, event, outcome)
        } else if self.select_overlay.is_some() {
            self.handle_select_pointer(resources, event, outcome)
        } else if self.date_overlay.is_some() {
            self.handle_date_pointer(resources, event, outcome)
        } else {
            self.handle_menu_trigger(resources, outcome)
        };
        let delta = if event.phase == PointerPhase::Started {
            Point::ZERO
        } else {
            previous.map_or(Point::ZERO, |previous| {
                Point::new(event.position.x - previous.x, event.position.y - previous.y)
            })
        };
        self.queue_pointer_event(&event, outcome.target, delta);
        for gesture in outcome.events.iter().filter_map(|event| match event {
            UiEvent::Gesture(gesture) => Some(gesture),
            _ => None,
        }) {
            self.queue_gesture_event(gesture);
        }
        outcome
    }

    fn pointer_started_scrollbar(
        &mut self,
        resources: &mut UiResources,
        event: PointerEvent,
        hit: ScrollbarHit,
    ) -> PointerOutcome {
        let (scroll, drag) = match hit {
            ScrollbarHit::Thumb(drag) => (drag.scroll, Some(drag)),
            ScrollbarHit::Track { scroll, .. } => (scroll, None),
        };
        let (old_hovered, old_pressed) = match self.pointers.entry(event.pointer) {
            Entry::Occupied(mut entry) => {
                let state = entry.get_mut();
                assert!(
                    !state.active,
                    "a started pointer event targets an inactive pointer"
                );
                let old_hovered = state.hovered;
                let old_pressed = state.down;
                state.active = true;
                state.position = event.position;
                state.down = None;
                state.scrollbar = drag;
                state.touch_scroll = None;
                state.touch_start = event.position;
                state.touch_last = event.position;
                state.multi_touch = false;
                state.hovered = Some(scroll);
                (old_hovered, old_pressed)
            }
            Entry::Vacant(entry) => {
                let mut state = PointerState::new(event.kind, event.position);
                state.active = true;
                state.scrollbar = drag;
                state.hovered = Some(scroll);
                entry.insert(state);
                (None, None)
            }
        };
        if drag.is_some()
            && let Some(state) = self.scrolls.get_mut(&scroll)
        {
            state.cancel_tracking();
        }
        if let ScrollbarHit::Track {
            horizontal,
            forward,
            ..
        } = hit
        {
            self.scrollbar_page(resources, scroll, horizontal, forward);
        }
        self.apply_state_change(resources, &[old_hovered, Some(scroll), old_pressed]);
        PointerOutcome {
            target: Some(scroll),
            events: vec![UiEvent::Pointer {
                event,
                target: Some(scroll),
            }],
        }
    }

    fn scrollbar_page(
        &mut self,
        resources: &mut UiResources,
        scroll: NodeId,
        horizontal: bool,
        forward: bool,
    ) -> bool {
        let Some(rect) = self.layout.rect(scroll).copied() else {
            return false;
        };
        let Some(resolved) = self.resolved.get(&scroll) else {
            return false;
        };
        let border = resolved.style.border_width;
        let extent = if horizontal {
            rect.size.width - border.left - border.right
        } else {
            rect.size.height - border.top - border.bottom
        };
        let Some(state) = self.scrolls.get_mut(&scroll) else {
            return false;
        };
        let delta = extent.max(1.0) * 0.9;
        let offset = state.offset;
        let target = if horizontal {
            Point::new(offset.x + if forward { delta } else { -delta }, offset.y)
        } else {
            Point::new(offset.x, offset.y + if forward { delta } else { -delta })
        };
        if !state.scroll_to(target) {
            return false;
        }
        let offset = state.offset;
        self.layout.set_scroll_offset(scroll, offset);
        self.settle_scroll(resources);
        true
    }

    fn drag_scrollbar(
        &mut self,
        resources: &mut UiResources,
        drag: ScrollbarDrag,
        point: Point,
    ) -> Option<NodeId> {
        let rect = self.layout.rect(drag.scroll).copied()?;
        let (offset, geometry) = {
            let resolved = self.resolved.get(&drag.scroll)?;
            let state = self.scrolls.get(&drag.scroll)?;
            let geometry = scrollbar_geometry(rect, &resolved.style, state.offset, state.limit);
            (state.offset, geometry)
        };
        let axis = if drag.horizontal {
            geometry.horizontal
        } else {
            geometry.vertical
        }?;
        let local = self.layout.transform(drag.scroll).inverse().apply(point);
        let value = axis.offset_for_leading(axis.leading(local) - drag.grab);
        let target = if drag.horizontal {
            Point::new(value, offset.y)
        } else {
            Point::new(offset.x, value)
        };
        let state = self.scrolls.get_mut(&drag.scroll)?;
        if state.scroll_to(target) {
            let offset = state.offset;
            self.layout.set_scroll_offset(drag.scroll, offset);
            self.settle_scroll(resources);
        }
        Some(drag.scroll)
    }

    pub(super) fn scrollbar_hit(&self, point: Point) -> Option<ScrollbarHit> {
        for id in spes_document::paint_order(&self.document, &self.resolved)
            .into_iter()
            .rev()
        {
            if self.overlay_root().is_some() && !self.overlay_contains(id) {
                continue;
            }
            let Some(resolved) = self.resolved.get(&id) else {
                continue;
            };
            if !self.in_pointer_scope(id) {
                continue;
            }
            if resolved.style.overflow != Overflow::Scroll
                || !resolved.is_shown()
                || resolved.style.pointer_events == spes_document::PointerEvents::None
            {
                continue;
            }
            let Some(state) = self.scrolls.get(&id) else {
                continue;
            };
            if state.limit.width <= 0.0 && state.limit.height <= 0.0 {
                continue;
            }
            let Some(rect) = self.layout.rect(id).copied() else {
                continue;
            };
            let local = self.layout.transform(id).inverse().apply(point);
            if !rect.contains(local) || self.clipped_by_ancestor(id, point) {
                continue;
            }
            let geometry = scrollbar_geometry(rect, &resolved.style, state.offset, state.limit);
            for axis in [geometry.horizontal, geometry.vertical]
                .into_iter()
                .flatten()
            {
                if axis.thumb.contains(local) {
                    return Some(ScrollbarHit::Thumb(ScrollbarDrag {
                        scroll: id,
                        horizontal: axis.horizontal,
                        grab: axis.leading(local) - axis.leading(axis.thumb.origin),
                    }));
                }
            }
            for axis in [geometry.horizontal, geometry.vertical]
                .into_iter()
                .flatten()
            {
                if axis.track.contains(local) {
                    let extent = if axis.horizontal {
                        axis.thumb.size.width
                    } else {
                        axis.thumb.size.height
                    };
                    let forward =
                        axis.leading(local) > axis.leading(axis.thumb.origin) + extent * 0.5;
                    return Some(ScrollbarHit::Track {
                        scroll: id,
                        horizontal: axis.horizontal,
                        forward,
                    });
                }
            }
        }
        None
    }

    fn pointer_started(
        &mut self,
        resources: &mut UiResources,
        event: PointerEvent,
    ) -> PointerOutcome {
        self.finish_edit_session();
        let hit = self.hit_test_current(event.position);
        let mut events = Vec::new();
        let is_touch = event.kind == PointerKind::Touch;
        if let Some(outcome) = self.selection_handle_started(&event, hit) {
            return outcome;
        }
        if self.touch_selection.is_some() || self.selection_handles.is_some() {
            self.clear_touch_selection(resources);
        }
        self.cancel_touch_selection_hold(event.pointer);
        if !is_touch && let Some(scrollbar) = self.scrollbar_hit(event.position) {
            return self.pointer_started_scrollbar(resources, event, scrollbar);
        }
        let declarative_pointer = hit.is_some_and(|id| self.has_pointer_handler(id));
        let (old_hovered, old_pressed) = match self.pointers.entry(event.pointer) {
            Entry::Occupied(mut entry) => {
                let state = entry.get_mut();
                assert!(
                    !state.active,
                    "a started pointer event targets an inactive pointer"
                );
                let old_hovered = state.hovered;
                let old_pressed = state.down;
                state.active = true;
                state.position = event.position;
                state.down = hit;
                state.touch_scroll = None;
                state.touch_start = event.position;
                state.touch_last = event.position;
                state.multi_touch = false;
                if !is_touch {
                    state.hovered = hit;
                }
                (old_hovered, old_pressed)
            }
            Entry::Vacant(entry) => {
                let mut state = PointerState::new(event.kind, event.position);
                state.active = true;
                state.down = hit;
                if !is_touch {
                    state.hovered = hit;
                }
                entry.insert(state);
                (None, None)
            }
        };
        if declarative_pointer && let Some(hit) = hit {
            self.set_pointer_capture(event.pointer, hit);
        }
        events.push(UiEvent::Pointer { event, target: hit });
        if is_touch {
            let active_touches = self
                .pointers
                .values()
                .filter(|state| state.kind == PointerKind::Touch && state.active)
                .count();
            if active_touches >= 2 {
                self.cancel_reorder_with(resources);
                self.start_touch_gesture(resources, &mut events);
                return PointerOutcome {
                    target: self
                        .touch_gesture
                        .as_ref()
                        .and_then(|gesture| gesture.target),
                    events,
                };
            }
        }
        let next_focus = if (self.select_overlay.is_some()
            && hit.is_none_or(|id| self.select_overlay_contains(id)))
            || (self.date_overlay.is_some() && hit.is_none_or(|id| self.date_overlay_contains(id)))
        {
            self.focused
        } else {
            hit.and_then(|id| self.focus_target(id))
        };
        let old_focused = self.focused;
        if self
            .table_edit
            .as_ref()
            .is_some_and(|edit| Some(edit.editor) != next_focus)
        {
            self.close_table_edit();
        }
        let cancelled = if old_focused != next_focus {
            self.cancel_preedit_for(old_focused)
        } else {
            false
        };
        if old_focused != next_focus || self.focus_visible {
            self.focus_ring_dirty = true;
        }
        self.focused = next_focus;
        if let Some(focus) = next_focus {
            self.remember_roving_focus(focus);
        }
        self.sync_temporal_focus(next_focus);
        if let Some(hit) = hit
            && next_focus == Some(hit)
        {
            self.begin_temporal_pointer_segment(hit, event.position);
        }
        self.focus_visible = false;
        self.apply_state_change(
            resources,
            &[old_hovered, hit, old_pressed, hit, old_focused, next_focus],
        );
        if old_focused != next_focus {
            events.push(UiEvent::FocusChanged(next_focus));
        }
        let mut editor_used = false;
        let click_count = if is_touch {
            1
        } else {
            self.next_click_count(hit, event.position)
        };
        if let Some(hit) = hit
            && self.is_editable(hit)
            && next_focus == Some(hit)
        {
            self.editor_click(resources, hit, event.position, click_count);
            editor_used = true;
            if is_touch {
                self.begin_touch_selection_hold(event.pointer, hit, event.position);
            }
        }
        if !is_touch
            && let Some(hit) = hit
            && self.is_slider_writable(hit)
        {
            self.set_pointer_capture(event.pointer, hit);
            self.begin_pointer_history(event.pointer);
            if let Some(value_event) = self.pointer_range_value_with(resources, hit, event.position)
            {
                events.push(value_event);
            }
        }
        if let Some(hit) = hit
            && !editor_used
            && !self.is_slider_writable(hit)
            && !declarative_pointer
        {
            self.begin_reorder_candidate(event.pointer, event.position, hit);
        }
        if !is_touch
            && click_count == 2
            && let Some(hit) = hit
            && let Some(meta) = self.tree_nodes.get(&hit).cloned()
            && meta.has_children
            && let Some(event) = self.expand_tree_node_with(resources, hit, !meta.expanded)
        {
            events.push(event);
        }
        if let Some(hit) = hit {
            self.begin_table_pointer_drag_with(&event, hit);
        }
        if (old_focused != next_focus || cancelled) && !editor_used {
            self.refresh_editor_scene(resources);
        }
        PointerOutcome {
            target: hit,
            events,
        }
    }

    fn pointer_moved(
        &mut self,
        resources: &mut UiResources,
        event: PointerEvent,
    ) -> PointerOutcome {
        if let Some(outcome) = self.selection_handle_moved(resources, &event) {
            return outcome;
        }
        self.move_touch_selection_hold(event.pointer, event.position);
        if let Entry::Vacant(entry) = self.pointers.entry(event.pointer) {
            if event.kind == PointerKind::Touch {
                return PointerOutcome {
                    target: None,
                    events: vec![UiEvent::Pointer {
                        event,
                        target: None,
                    }],
                };
            }
            entry.insert(PointerState::new(event.kind, event.position));
        }
        let Some(state) = self.pointers.get(&event.pointer) else {
            unreachable!("the pointer state was inserted");
        };
        let active = state.active;
        let old_hovered = state.hovered;
        let old_touch_scroll = state.touch_scroll;
        let old_down = state.down;
        let multi_touch = state.multi_touch || self.touch_gesture.is_some();
        let touch_start = state.touch_start;
        let touch_last = state.touch_last;
        if let Some(state) = self.pointers.get_mut(&event.pointer) {
            state.position = event.position;
        }
        let mut events = Vec::new();

        if let Some(outcome) = self.table_pointer_moved_with(resources, &event) {
            return outcome;
        }

        if let Some(drag) = self
            .pointers
            .get(&event.pointer)
            .and_then(|state| state.scrollbar)
        {
            let target = self.drag_scrollbar(resources, drag, event.position);
            events.push(UiEvent::Pointer { event, target });
            return PointerOutcome { target, events };
        }

        if event.kind == PointerKind::Touch
            && let Some(state) = self.reorder.as_ref()
            && state.pointer == event.pointer
        {
            if state.active {
                self.advance_reorder_with(resources, event.pointer, event.position);
                let target = self.reorder.as_ref().map(|state| state.target_list);
                events.push(UiEvent::Pointer { event, target });
                return PointerOutcome { target, events };
            }
            let start = state.start;
            if (event.position.x - start.x).hypot(event.position.y - start.y) <= TOUCH_SLOP {
                if let Some(state) = self.reorder.as_mut() {
                    state.position = event.position;
                }
                let target = old_down;
                events.push(UiEvent::Pointer { event, target });
                return PointerOutcome { target, events };
            }
            self.reorder = None;
        }

        if event.kind != PointerKind::Touch
            && let Some((active, list)) = self.reorder.as_ref().and_then(|state| {
                (state.pointer == event.pointer).then_some((state.active, state.list))
            })
        {
            let advanced = self.advance_reorder_with(resources, event.pointer, event.position);
            if active || advanced {
                events.push(UiEvent::Pointer {
                    event,
                    target: Some(list),
                });
                return PointerOutcome {
                    target: Some(list),
                    events,
                };
            }
        }

        if event.kind != PointerKind::Touch {
            let hit = self.hit_test_current(event.position);
            let captured = self.captures.get(&event.pointer).copied();
            let target = captured.or(hit);
            if let Some(state) = self.pointers.get_mut(&event.pointer) {
                state.hovered = hit;
            }
            events.push(UiEvent::Pointer { event, target });
            if let Some(pressed) = old_down.filter(|id| self.is_editable(*id)) {
                self.editor_drag(resources, pressed, event.position);
            }
            if let Some(slider) = captured.filter(|id| self.is_slider_writable(*id))
                && let Some(value_event) =
                    self.pointer_range_value_with(resources, slider, event.position)
            {
                events.push(value_event);
            }
            if old_hovered != hit {
                self.apply_state_change(resources, &[old_hovered, hit]);
            }
            return PointerOutcome { target, events };
        }

        if self.touch_gesture.is_some() {
            events.push(UiEvent::Pointer {
                event,
                target: self
                    .touch_gesture
                    .as_ref()
                    .and_then(|gesture| gesture.target),
            });
            self.move_touch_gesture(resources, &mut events);
            return PointerOutcome {
                target: self
                    .touch_gesture
                    .as_ref()
                    .and_then(|gesture| gesture.target),
                events,
            };
        }

        if let Some(scroll_id) = old_touch_scroll {
            let delta = difference(touch_last, event.position);
            if let Some(state) = self.pointers.get_mut(&event.pointer) {
                state.touch_last = event.position;
            }
            let target = Some(scroll_id);
            events.push(UiEvent::Pointer { event, target });
            self.apply_scroll(
                resources,
                scroll_id,
                ScrollInput {
                    delta: Point::new(-delta.x, -delta.y),
                    source: ScrollSource::Touch,
                    phase: ScrollPhase::Moved,
                },
            );
            return PointerOutcome { target, events };
        }

        let down_editable = old_down.is_some_and(|id| self.is_editable(id));
        let down_declarative = old_down.is_some_and(|id| self.has_pointer_handler(id));
        if active
            && !multi_touch
            && !down_editable
            && !down_declarative
            && magnitude(difference(touch_start, event.position)) > TOUCH_SLOP
            && let Some(scroll_id) = self.scroll_target(touch_start)
        {
            if let Some(state) = self.pointers.get_mut(&event.pointer) {
                state.touch_scroll = Some(scroll_id);
                state.touch_last = event.position;
                state.down = None;
            }
            if let Some(old_down) = old_down {
                self.apply_state_change(resources, &[Some(old_down)]);
            }
            let moved = difference(touch_start, event.position);
            let target = Some(scroll_id);
            events.push(UiEvent::Pointer { event, target });
            self.apply_scroll(
                resources,
                scroll_id,
                ScrollInput {
                    delta: Point::new(-moved.x, -moved.y),
                    source: ScrollSource::Touch,
                    phase: ScrollPhase::Started,
                },
            );
            return PointerOutcome { target, events };
        }

        let captured = self.captures.get(&event.pointer).copied();
        let target = captured.or(old_down);
        events.push(UiEvent::Pointer { event, target });
        if let Some(pressed) = old_down.filter(|id| self.is_editable(*id)) {
            self.editor_drag(resources, pressed, event.position);
            if event.kind == PointerKind::Touch {
                self.touch_selection = Some(pressed);
                self.sync_selection_handles(resources);
            }
        }
        PointerOutcome { target, events }
    }

    fn pointer_ended(
        &mut self,
        resources: &mut UiResources,
        event: PointerEvent,
        cancelled: bool,
    ) -> PointerOutcome {
        if let Some(outcome) = self.selection_handle_ended(&event) {
            return outcome;
        }
        self.cancel_touch_selection_hold(event.pointer);
        let table_drag_consumed = self.table_drag_finished_with(resources, &event, cancelled);
        let is_touch = event.kind == PointerKind::Touch;
        if self
            .reorder
            .as_ref()
            .is_some_and(|state| state.pointer == event.pointer && state.active)
        {
            let list = self
                .reorder
                .as_ref()
                .expect("a reorder drag is active")
                .list;
            let old_hovered = self
                .pointers
                .get(&event.pointer)
                .and_then(|state| state.hovered);
            let old_down = self
                .pointers
                .get(&event.pointer)
                .and_then(|state| state.down);
            let hit = if is_touch {
                None
            } else {
                self.hit_test_current(event.position)
            };
            if let Some(state) = self.pointers.get_mut(&event.pointer) {
                state.active = false;
                state.position = event.position;
                state.down = None;
                state.scrollbar = None;
                state.touch_scroll = None;
                state.hovered = hit;
            }
            if is_touch {
                self.pointers.remove(&event.pointer);
                self.apply_state_change(resources, &[old_down]);
            } else {
                self.apply_state_change(resources, &[old_hovered, hit, old_down]);
            }
            self.finish_reorder_with(resources, event.pointer, event.position, cancelled);
            return PointerOutcome {
                target: Some(list),
                events: vec![UiEvent::Pointer {
                    event,
                    target: Some(list),
                }],
            };
        }
        if self
            .reorder
            .as_ref()
            .is_some_and(|state| state.pointer == event.pointer)
        {
            self.reorder = None;
        }
        let Some(state) = self.pointers.get(&event.pointer) else {
            return PointerOutcome {
                target: None,
                events: vec![UiEvent::Pointer {
                    event,
                    target: None,
                }],
            };
        };
        let old_hovered = state.hovered;
        let old_down = state.down;
        let scrollbar = state.scrollbar;
        let touch_scroll = state.touch_scroll;
        let multi_touch = state.multi_touch || self.touch_gesture.is_some();
        let touch_last = state.touch_last;
        let touch_start = state.touch_start;
        let hit = if is_touch {
            None
        } else {
            self.hit_test_current(event.position)
        };
        let captured = self.captures.remove(&event.pointer);
        if captured.is_some() {
            self.finish_pointer_history(event.pointer);
        }
        let has_capture = captured.is_some();
        let effective = if let Some(captured) = captured {
            Some(captured)
        } else if is_touch {
            old_down
        } else {
            hit
        };
        let target = scrollbar.map(|drag| drag.scroll).or(effective).or(old_down);
        let mut events = vec![UiEvent::Pointer { event, target }];

        if let Some(state) = self.pointers.get_mut(&event.pointer) {
            state.active = false;
            state.position = event.position;
            state.down = None;
            state.scrollbar = None;
            state.touch_scroll = None;
        }
        if !is_touch {
            if let Some(state) = self.pointers.get_mut(&event.pointer) {
                state.hovered = hit;
            }
            self.apply_state_change(resources, &[old_hovered, hit, old_down, effective]);
        } else if let Some(scroll_id) = touch_scroll {
            let delta = difference(touch_last, event.position);
            self.pointers.remove(&event.pointer);
            if !cancelled && (delta.x != 0.0 || delta.y != 0.0) {
                self.apply_scroll(
                    resources,
                    scroll_id,
                    ScrollInput {
                        delta: Point::new(-delta.x, -delta.y),
                        source: ScrollSource::Touch,
                        phase: ScrollPhase::Moved,
                    },
                );
            }
            self.apply_scroll(
                resources,
                scroll_id,
                ScrollInput {
                    delta: Point::ZERO,
                    source: ScrollSource::Touch,
                    phase: if cancelled {
                        ScrollPhase::Cancelled
                    } else {
                        ScrollPhase::Ended
                    },
                },
            );
            return PointerOutcome {
                target: Some(scroll_id),
                events,
            };
        } else if multi_touch {
            self.pointers.remove(&event.pointer);
            self.finish_touch_gesture(resources, cancelled, &mut events);
            return PointerOutcome { target, events };
        } else {
            self.pointers.remove(&event.pointer);
        }

        if cancelled {
            self.apply_state_change(resources, &[old_hovered, old_down]);
            return PointerOutcome { target, events };
        }
        if is_touch && let Some(editor) = old_down.filter(|id| self.is_editable(*id)) {
            self.activate_touch_selection_on_end(resources, editor);
        }
        let moved = magnitude(difference(touch_start, event.position));
        if (!is_touch || has_capture || moved <= TOUCH_SLOP)
            && !table_drag_consumed
            && let (Some(pressed), Some(touched)) = (old_down, effective)
            && pressed == touched
            && !self.is_slider_writable(pressed)
            && self.touch_selection != Some(pressed)
        {
            events.push(self.trigger_click_with(resources, pressed, event.modifiers));
        }
        PointerOutcome { target, events }
    }

    fn active_touch_positions(&self) -> Vec<(PointerId, Point)> {
        let mut touches: Vec<(PointerId, Point)> = self
            .pointers
            .iter()
            .filter(|(_, state)| state.kind == PointerKind::Touch && state.active)
            .map(|(id, state)| (*id, state.position))
            .collect();
        touches.sort_by_key(|(id, _)| match id {
            PointerId::Touch(raw) | PointerId::Pen(raw) => *raw,
            PointerId::Mouse => 0,
        });
        touches
    }

    fn gesture_metrics(points: &[(PointerId, Point)]) -> Option<(Point, f32, f32)> {
        if points.len() < 2 {
            return None;
        }
        let first = points[0].1;
        let second = points[1].1;
        let centroid = Point::new((first.x + second.x) * 0.5, (first.y + second.y) * 0.5);
        let dx = second.x - first.x;
        let dy = second.y - first.y;
        let distance = (dx * dx + dy * dy).sqrt().max(0.001);
        let angle = dy.atan2(dx);
        Some((centroid, distance, angle))
    }

    fn start_touch_gesture(&mut self, resources: &mut UiResources, events: &mut Vec<UiEvent>) {
        let touches = self.active_touch_positions();
        let Some((centroid, distance, angle)) = Self::gesture_metrics(&touches) else {
            return;
        };
        let target = touches
            .iter()
            .find_map(|(id, _)| self.pointers.get(id).and_then(|state| state.down))
            .or_else(|| {
                touches
                    .first()
                    .and_then(|(id, _)| self.pointers.get(id))
                    .and_then(|state| self.hit_test_current(state.touch_start))
            });
        let mut old_nodes = Vec::new();
        for (id, state) in &mut self.pointers {
            if state.kind == PointerKind::Touch && state.active {
                old_nodes.push(state.down.take());
                state.multi_touch = true;
                if let Some(scroll) = state.touch_scroll.take() {
                    if let Some(state) = self.scrolls.get_mut(&scroll) {
                        state.cancel_tracking();
                    }
                    old_nodes.push(Some(scroll));
                }
                self.captures.remove(id);
            }
        }
        self.apply_state_change(resources, &old_nodes);
        self.touch_gesture = Some(TouchGesture {
            target,
            last_distance: distance,
            last_angle: angle,
            last_centroid: centroid,
        });
        for kind in [
            GestureKind::Pinch { scale: 1.0 },
            GestureKind::Rotate { radians: 0.0 },
            GestureKind::Pan { delta: Point::ZERO },
        ] {
            events.push(UiEvent::Gesture(super::GestureEvent {
                target,
                kind,
                phase: GesturePhase::Started,
                position: centroid,
            }));
        }
    }

    fn move_touch_gesture(&mut self, _resources: &mut UiResources, events: &mut Vec<UiEvent>) {
        let touches = self.active_touch_positions();
        let Some((centroid, distance, angle)) = Self::gesture_metrics(&touches) else {
            return;
        };
        let Some(gesture) = self.touch_gesture.as_mut() else {
            return;
        };
        let target = gesture.target;
        let scale = distance / gesture.last_distance.max(0.001);
        let mut rotation = angle - gesture.last_angle;
        while rotation > std::f32::consts::PI {
            rotation -= std::f32::consts::TAU;
        }
        while rotation < -std::f32::consts::PI {
            rotation += std::f32::consts::TAU;
        }
        let pan = Point::new(
            centroid.x - gesture.last_centroid.x,
            centroid.y - gesture.last_centroid.y,
        );
        gesture.last_distance = distance;
        gesture.last_angle = angle;
        gesture.last_centroid = centroid;
        if (scale - 1.0).abs() > 0.0001 {
            events.push(UiEvent::Gesture(super::GestureEvent {
                target,
                kind: GestureKind::Pinch { scale },
                phase: GesturePhase::Moved,
                position: centroid,
            }));
        }
        if rotation.abs() > 0.0001 {
            events.push(UiEvent::Gesture(super::GestureEvent {
                target,
                kind: GestureKind::Rotate { radians: rotation },
                phase: GesturePhase::Moved,
                position: centroid,
            }));
        }
        if pan.x != 0.0 || pan.y != 0.0 {
            events.push(UiEvent::Gesture(super::GestureEvent {
                target,
                kind: GestureKind::Pan { delta: pan },
                phase: GesturePhase::Moved,
                position: centroid,
            }));
        }
    }

    fn finish_touch_gesture(
        &mut self,
        _resources: &mut UiResources,
        cancelled: bool,
        events: &mut Vec<UiEvent>,
    ) {
        let Some(gesture) = self.touch_gesture.take() else {
            return;
        };
        let remaining = self.active_touch_positions();
        if remaining.len() >= 2
            && let Some((centroid, distance, angle)) = Self::gesture_metrics(&remaining)
        {
            self.touch_gesture = Some(TouchGesture {
                target: gesture.target,
                last_distance: distance,
                last_angle: angle,
                last_centroid: centroid,
            });
            return;
        }
        for state in self.pointers.values_mut() {
            if state.kind == PointerKind::Touch {
                state.multi_touch = false;
                state.touch_start = state.position;
                state.touch_last = state.position;
            }
        }
        let phase = if cancelled {
            GesturePhase::Cancelled
        } else {
            GesturePhase::Ended
        };
        for kind in [
            GestureKind::Pinch { scale: 1.0 },
            GestureKind::Rotate { radians: 0.0 },
            GestureKind::Pan { delta: Point::ZERO },
        ] {
            events.push(UiEvent::Gesture(super::GestureEvent {
                target: gesture.target,
                kind,
                phase,
                position: gesture.last_centroid,
            }));
        }
    }

    pub fn gesture(&mut self, input: spes_input::GestureInput) -> Option<UiEvent> {
        self.with_resources(|ui, resources| {
            ui.update_with(resources);
            let point = input
                .position
                .or_else(|| {
                    ui.pointers
                        .get(&PointerId::Mouse)
                        .map(|state| state.position)
                })
                .unwrap_or(Point::ZERO);
            let target = if input.position.is_some() {
                ui.hit_test_current(point).or(ui.focused)
            } else {
                ui.focused.or_else(|| ui.hit_test_current(point))
            };
            let gesture = super::GestureEvent {
                target,
                kind: input.kind,
                phase: input.phase,
                position: point,
            };
            ui.queue_gesture_event(&gesture);
            Some(UiEvent::Gesture(gesture))
        })
    }

    pub fn scroll(&mut self, point: Point, input: ScrollInput) -> bool {
        self.with_resources(|ui, resources| {
            ui.update_with(resources);
            let Some(id) = ui.scroll_target(point) else {
                return false;
            };
            if input.source == ScrollSource::Wheel {
                let chain = ui.scroll_chain(id);
                return ui.scroll_wheel_chain(resources, &chain, input.delta);
            }
            ui.apply_scroll(resources, id, input)
        })
    }

    fn scroll_chain(&self, id: NodeId) -> Vec<NodeId> {
        let mut chain = Vec::new();
        let mut current = Some(id);
        while let Some(node) = current {
            if !self.in_pointer_scope(node) {
                break;
            }
            if self.scrolls.contains_key(&node)
                && self
                    .resolved
                    .get(&node)
                    .is_some_and(|resolved| resolved.style.overflow == Overflow::Scroll)
            {
                chain.push(node);
            }
            current = self.document.node(node).parent();
        }
        chain
    }

    fn scroll_wheel_chain(
        &mut self,
        resources: &mut UiResources,
        chain: &[NodeId],
        delta: Point,
    ) -> bool {
        let mut remaining = delta;
        let mut changed = false;
        let mut offsets: Vec<(NodeId, Point)> = Vec::new();
        for (index, id) in chain.iter().copied().enumerate() {
            if remaining == Point::ZERO {
                break;
            }
            let behavior = self
                .resolved
                .get(&id)
                .map_or(spes_document::OverscrollBehavior::Auto, |resolved| {
                    resolved.style.overscroll_behavior
                });
            let Some(state) = self.scrolls.get_mut(&id) else {
                continue;
            };
            let before = state.offset;
            if behavior == spes_document::OverscrollBehavior::None {
                state.scroll_clamped(remaining);
                if self.reduce_motion {
                    state.finish();
                }
                if state.offset != before {
                    offsets.push((id, state.offset));
                    changed = true;
                }
                break;
            }
            let applied = state.scroll_clamped(remaining);
            let leftover = Point::new(remaining.x - applied.x, remaining.y - applied.y);
            let absorbs =
                behavior == spes_document::OverscrollBehavior::Contain || index + 1 == chain.len();
            if leftover != Point::ZERO && absorbs {
                state.scroll_by(leftover);
            }
            if self.reduce_motion {
                state.finish();
            }
            if state.offset != before {
                offsets.push((id, state.offset));
                changed = true;
            }
            remaining = if absorbs { Point::ZERO } else { leftover };
            if remaining == Point::ZERO {
                break;
            }
        }
        for (id, offset) in offsets {
            self.layout.set_scroll_offset(id, offset);
        }
        if changed {
            self.settle_scroll(resources);
        }
        changed
    }

    pub(super) fn apply_scroll(
        &mut self,
        resources: &mut UiResources,
        id: NodeId,
        input: ScrollInput,
    ) -> bool {
        if input.source == ScrollSource::Wheel {
            return self.scroll_node(resources, id, input.delta);
        }
        let Some(state) = self.scrolls.get_mut(&id) else {
            return false;
        };
        let before = state.offset;
        let changed = state.scroll_phase(input.delta, input.phase) || state.offset != before;
        if self.reduce_motion {
            state.finish();
        }
        let offset = state.offset;
        let active = state.is_active();
        if self.layout.set_scroll_offset(id, offset)
            || (changed && input.phase == ScrollPhase::Ended)
        {
            self.settle_scroll(resources);
        }
        changed || active
    }
}

#[cfg(test)]
mod tests {
    use crate::Ui;
    use spes_geometry::{Point, Size};

    fn nested_scroll(behavior: &str) -> Ui {
        let source = format!(
            r##"
            [ui]
            width = 200
            height = 200
            direction = "column"

            [[ui.children]]
            name = "outer"
            width = 200
            height = 200
            overflow = "scroll"
            pointer = true
            direction = "column"

            [[ui.children.children]]
            name = "inner"
            width = 200
            height = 60
            overflow = "scroll"
            overscroll_behavior = "{behavior}"
            flex_shrink = 0
            pointer = true
            direction = "column"

            [[ui.children.children.children]]
            name = "inner_content"
            width = 200
            height = 240
            flex_shrink = 0
            pointer = true

            [[ui.children.children]]
            name = "tail"
            width = 200
            height = 300
            flex_shrink = 0
            pointer = true
            "##
        );
        Ui::from_toml(&source, Size::new(200.0, 200.0))
    }

    #[test]
    fn nested_wheel_scroll_chains_to_ancestor_unless_contained_or_disabled() {
        let mut auto = nested_scroll("auto");
        let outer = auto.document().find("outer").unwrap();
        let inner = auto.document().find("inner").unwrap();
        assert!(auto.scroll_at(Point::new(50.0, 20.0), Point::new(0.0, 100.0)));
        assert_eq!(auto.scroll_offset(inner).unwrap().y, 100.0);
        assert_eq!(auto.scroll_offset(outer).unwrap().y, 0.0);
        assert!(auto.scroll_at(Point::new(50.0, 20.0), Point::new(0.0, 150.0)));
        assert_eq!(auto.scroll_offset(inner).unwrap().y, 180.0);
        assert_eq!(auto.scroll_offset(outer).unwrap().y, 70.0);

        let mut contain = nested_scroll("contain");
        let outer = contain.document().find("outer").unwrap();
        let inner = contain.document().find("inner").unwrap();
        assert!(contain.scroll_at(Point::new(50.0, 20.0), Point::new(0.0, 250.0)));
        assert_eq!(contain.scroll_offset(outer).unwrap().y, 0.0);
        assert!(contain.scroll_offset(inner).unwrap().y > 180.0);

        let mut none = nested_scroll("none");
        let outer = none.document().find("outer").unwrap();
        let inner = none.document().find("inner").unwrap();
        assert!(none.scroll_at(Point::new(50.0, 20.0), Point::new(0.0, 250.0)));
        assert_eq!(none.scroll_offset(outer).unwrap().y, 0.0);
        assert_eq!(none.scroll_offset(inner).unwrap().y, 180.0);
    }
}
