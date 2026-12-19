use super::{Ui, UiEvent, UiResources};
use spes_data::{Value, resolve_path};
use spes_document::{
    Binding, Display, NodeId, PopoverAlign, PopoverPlacement, PopoverSide, PopoverSpec,
};
use spes_geometry::{Point, Rect, Size};

fn fits(origin: Point, size: Size, viewport: Size, margin: f32) -> bool {
    origin.x >= margin
        && origin.y >= margin
        && origin.x + size.width <= viewport.width - margin
        && origin.y + size.height <= viewport.height - margin
}

fn opposite(side: PopoverSide) -> PopoverSide {
    match side {
        PopoverSide::Top => PopoverSide::Bottom,
        PopoverSide::Bottom => PopoverSide::Top,
        PopoverSide::Left => PopoverSide::Right,
        PopoverSide::Right => PopoverSide::Left,
    }
}

fn space(side: PopoverSide, anchor: Rect, viewport: Size, offset: f32, margin: f32) -> f32 {
    match side {
        PopoverSide::Top => anchor.origin.y - offset - margin,
        PopoverSide::Bottom => viewport.height - margin - (anchor.bottom() + offset),
        PopoverSide::Left => anchor.origin.x - offset - margin,
        PopoverSide::Right => viewport.width - margin - (anchor.right() + offset),
    }
    .max(0.0)
}

fn align_origin(placement: PopoverPlacement, anchor: Rect, size: Size, offset: f32) -> Point {
    let cross_x = match placement.align {
        PopoverAlign::Start => anchor.origin.x,
        PopoverAlign::Center => anchor.origin.x + (anchor.size.width - size.width) * 0.5,
        PopoverAlign::End => anchor.right() - size.width,
    };
    let cross_y = match placement.align {
        PopoverAlign::Start => anchor.origin.y,
        PopoverAlign::Center => anchor.origin.y + (anchor.size.height - size.height) * 0.5,
        PopoverAlign::End => anchor.bottom() - size.height,
    };
    match placement.side {
        PopoverSide::Top => Point::new(cross_x, anchor.origin.y - offset - size.height),
        PopoverSide::Bottom => Point::new(cross_x, anchor.bottom() + offset),
        PopoverSide::Left => Point::new(anchor.origin.x - offset - size.width, cross_y),
        PopoverSide::Right => Point::new(anchor.right() + offset, cross_y),
    }
}

fn clamp_axis(value: f32, extent: f32, viewport: f32, margin: f32) -> f32 {
    let max = (viewport - margin - extent).max(margin);
    value.clamp(margin, max)
}

pub(crate) fn place(spec: &PopoverSpec, anchor: Rect, size: Size, viewport: Size) -> Point {
    let offset = spec.offset();
    let margin = spec.margin();
    let requested = spec.placement();
    let mut side = requested.side;
    let mut placement = requested;
    if spec.flip() {
        let primary = align_origin(requested, anchor, size, offset);
        if !fits(primary, size, viewport, margin) {
            let flipped = opposite(side);
            let alternate = align_origin(
                PopoverPlacement::new(flipped, requested.align),
                anchor,
                size,
                offset,
            );
            if fits(alternate, size, viewport, margin)
                || space(flipped, anchor, viewport, offset, margin)
                    > space(side, anchor, viewport, offset, margin)
            {
                side = flipped;
                placement.side = flipped;
            }
        }
    }
    let mut origin = align_origin(placement, anchor, size, offset);
    origin.y = clamp_axis(origin.y, size.height, viewport.height, margin);
    if spec.shift() {
        match side {
            PopoverSide::Top | PopoverSide::Bottom => {
                origin.x = clamp_axis(origin.x, size.width, viewport.width, margin);
            }
            PopoverSide::Left | PopoverSide::Right => {
                origin.y = clamp_axis(origin.y, size.height, viewport.height, margin);
            }
        }
    }
    origin
}

impl Ui {
    pub fn popover_anchor(&self, id: NodeId) -> Option<NodeId> {
        let spec = self.document.node(id).popover()?;
        self.document.find(spec.anchor())
    }

    fn popover_open(&self, id: NodeId) -> bool {
        self.resolved.get(&id).is_some_and(|resolved| {
            resolved.visible && resolved.style.display != Display::None && self.visible_in_tree(id)
        })
    }

    fn open_popovers(&self) -> Vec<NodeId> {
        spes_document::paint_order(&self.document, &self.resolved)
            .into_iter()
            .rev()
            .filter(|id| self.document.node(*id).popover().is_some() && self.popover_open(*id))
            .collect()
    }

    pub(crate) fn sync_popover_layout(&mut self) -> bool {
        let popovers: Vec<(NodeId, PopoverSpec)> = self
            .document
            .preorder()
            .into_iter()
            .filter_map(|id| {
                self.document
                    .node(id)
                    .popover()
                    .map(|spec| (id, spec.clone()))
            })
            .collect();
        let mut moved = false;
        for (id, spec) in popovers {
            if !self.popover_open(id) {
                moved |= self.layout.clear_local_override(id);
                continue;
            }
            let anchor = self
                .document
                .find(spec.anchor())
                .unwrap_or_else(|| panic!("the popover anchor {:?} exists", spec.anchor()));
            let anchor_rect = self
                .layout
                .visual_bounds(anchor)
                .copied()
                .unwrap_or(Rect::ZERO);
            let size = self
                .layout
                .layout_box(id)
                .map_or(Size::ZERO, |rect| rect.size);
            let origin = place(&spec, anchor_rect, size, self.viewport);
            moved |= self
                .layout
                .set_local_override(id, Rect::new(origin.x, origin.y, size.width, size.height));
        }
        if moved {
            self.layout.refresh_animated(&self.document);
        }
        moved
    }

    fn popover_contains_point(&self, id: NodeId, point: Point) -> bool {
        self.layout
            .subtree_bounds(id)
            .is_some_and(|bounds| bounds.contains(point))
    }

    fn dismiss_popover_with(&mut self, resources: &mut UiResources, id: NodeId) -> bool {
        let node = self.document.node(id);
        let spec = node
            .popover()
            .unwrap_or_else(|| panic!("the dismissed node {id:?} is a popover"))
            .clone();
        let Binding::Path(path) = node.visible().clone() else {
            panic!("a dismissible popover binds visible to a data path");
        };
        let path = resolve_path(&path, node.scope());
        if !self.store.set_exact(&path, Value::Bool(false)) {
            return false;
        }
        self.events.push(UiEvent::PopoverDismissed { node: id });
        self.update_with(resources);
        if let Some(action) = spec.on_dismiss() {
            let action = action.to_string();
            self.invoke_action_with(resources, &action, Some(id));
        }
        true
    }

    pub(crate) fn dismiss_top_popover_with(&mut self, resources: &mut UiResources) -> bool {
        let Some(top) = self.open_popovers().into_iter().next() else {
            return false;
        };
        let spec = self
            .document
            .node(top)
            .popover()
            .expect("the open popover carries its specification");
        if !spec.dismissible() {
            return false;
        }
        self.dismiss_popover_with(resources, top)
    }

    pub(crate) fn dismiss_popovers_outside_with(
        &mut self,
        resources: &mut UiResources,
        point: Point,
    ) -> bool {
        if self.menu_overlay.is_some() {
            return false;
        }
        let Some(top) = self.open_popovers().into_iter().next() else {
            return false;
        };
        let spec = self
            .document
            .node(top)
            .popover()
            .expect("the open popover carries its specification")
            .clone();
        if !spec.dismissible() {
            return false;
        }
        if self.popover_contains_point(top, point) {
            return false;
        }
        if let Some(anchor) = self.document.find(spec.anchor())
            && self.popover_contains_point(anchor, point)
        {
            return false;
        }
        self.dismiss_popover_with(resources, top)
    }

    fn popover_focus_target(&self, id: NodeId) -> Option<NodeId> {
        let mut first = None;
        for candidate in self.document.preorder() {
            if !self.is_within(id, candidate) || !self.is_focusable_node(candidate) {
                continue;
            }
            if self.document.node(candidate).autofocus() {
                return Some(candidate);
            }
            if first.is_none() {
                first = Some(candidate);
            }
        }
        first
    }

    fn set_popover_focus(&mut self, resources: &mut UiResources, target: Option<NodeId>) -> bool {
        if self.focused == target {
            return false;
        }
        let old = self.focused;
        self.cancel_preedit_for(old);
        self.focused = target;
        if let Some(target) = target {
            self.remember_roving_focus(target);
        }
        self.focus_visible = target.is_some();
        self.focus_ring_dirty = true;
        self.events.push(UiEvent::FocusChanged(target));
        self.apply_state_change(resources, &[old, target]);
        true
    }

    pub(crate) fn sync_popover_focus(&mut self, resources: &mut UiResources) -> bool {
        let open: Vec<NodeId> = self
            .document
            .preorder()
            .into_iter()
            .filter(|id| self.document.node(*id).popover().is_some() && self.popover_open(*id))
            .collect();
        let mut changed = false;
        let mut index = 0;
        while index < self.popover_focus.len() {
            let (node, saved) = self.popover_focus[index];
            let still_open = self.document.contains(node) && open.contains(&node);
            if still_open {
                index += 1;
                continue;
            }
            self.popover_focus.remove(index);
            let inside = self.focused == Some(node)
                || (self.document.contains(node)
                    && self
                        .focused
                        .is_some_and(|focused| self.is_within(node, focused)));
            if inside {
                let anchor = self
                    .document
                    .contains(node)
                    .then(|| self.popover_anchor(node))
                    .flatten();
                let target = saved
                    .filter(|id| self.is_focusable_node(*id) && self.in_focus_scope(*id))
                    .or_else(|| {
                        anchor.filter(|id| self.is_focusable_node(*id) && self.in_focus_scope(*id))
                    });
                changed |= self.set_popover_focus(resources, target);
            }
        }
        for node in open {
            if self.popover_focus.iter().any(|(open, _)| *open == node) {
                continue;
            }
            let saved = self.focused;
            self.popover_focus.push((node, saved));
            let spec = self
                .document
                .node(node)
                .popover()
                .expect("the open node is a popover");
            let modal = self
                .resolved
                .get(&node)
                .is_some_and(|resolved| resolved.modal);
            if spec.focus() && !modal {
                let target = self.popover_focus_target(node);
                changed |= self.set_popover_focus(resources, target);
            }
        }
        changed
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{Key, KeyInput, KeyState, NamedKey, UiEvent};
    use spes_data::Path;
    use spes_document::PopupKind;

    const ANCHORED: &str = r##"
        [data]
        open = true
        trigger_left = 100
        trigger_top = 100
        dismissed = 0

        [actions]
        dismiss = { add = { path = "dismissed", by = 1 } }
        toggle_open = { toggle = "open" }

        [ui]
        width = 400
        height = 300

        [[ui.children]]
        name = "frame"
        position = "absolute"
        left = 0
        top = 0
        width = 200
        height = 200
        opacity = 0.5
        z_index = 10

        [[ui.children.children]]
        name = "trigger"
        position = "absolute"
        left = "{trigger_left}"
        top = "{trigger_top}"
        width = 80
        height = 30
        pointer = true
        focusable = true
        cursor = "pointer"

        [[ui.children.children]]
        name = "pop"
        popover = { anchor = "trigger", placement = "bottom_start", focus = true, on_dismiss = "dismiss" }
        visible = "{open}"
        role = "dialog"
        focusable = true
        width = 120
        height = 80
        pointer = true
        background = "#ffffff"

        [[ui.children]]
        name = "peer"
        position = "absolute"
        left = 0
        top = 180
        width = 100
        height = 100
        z_index = 20
        pointer = true
    "##;

    #[test]
    fn placed_popovers_flip_shift_and_escape_stacking_contexts() {
        let mut ui = Ui::from_toml(ANCHORED, Size::new(400.0, 300.0));
        let trigger = ui.document().find("trigger").unwrap();
        let pop = ui.document().find("pop").unwrap();
        let peer = ui.document().find("peer").unwrap();
        assert_eq!(ui.popover_anchor(pop), Some(trigger));
        assert_eq!(ui.rect(pop), Some(&Rect::new(100.0, 134.0, 120.0, 80.0)));
        let order = spes_document::paint_order(ui.document(), &ui.resolved);
        assert!(order.iter().position(|id| *id == pop) > order.iter().position(|id| *id == peer));
        assert_eq!(ui.hit_test(Point::new(110.0, 140.0)), Some(pop));

        ui.store_mut()
            .set(&Path::parse("trigger_top"), Value::Int(250));
        ui.store_mut()
            .set(&Path::parse("trigger_left"), Value::Int(350));
        ui.update();
        assert_eq!(ui.rect(pop), Some(&Rect::new(276.0, 166.0, 120.0, 80.0)));
    }

    #[test]
    fn popover_dismisses_outside_and_restores_focus() {
        let mut ui = Ui::from_toml(ANCHORED, Size::new(400.0, 300.0));
        let trigger = ui.document().find("trigger").unwrap();
        let pop = ui.document().find("pop").unwrap();
        ui.set_focus(Some(trigger));
        ui.store_mut().set(&Path::parse("open"), Value::Bool(false));
        ui.update();
        ui.store_mut().set(&Path::parse("open"), Value::Bool(true));
        ui.update();
        ui.take_events();
        assert_eq!(ui.focused(), Some(pop));

        let escape = KeyInput::new(Key::Named(NamedKey::Escape), KeyState::Pressed);
        assert_eq!(ui.key(escape), None);
        assert!(!ui.store().expect(&Path::parse("open")).as_bool());
        assert_eq!(ui.focused(), Some(trigger));
        assert!(ui.take_events().iter().any(|event| matches!(
            event,
            UiEvent::PopoverDismissed { node } if *node == pop
        )));
        assert_eq!(ui.store().expect(&Path::parse("dismissed")).as_int(), 1);

        ui.store_mut().set(&Path::parse("open"), Value::Bool(true));
        ui.update();
        ui.take_events();
        ui.pointer_down(Point::new(20.0, 20.0));
        ui.pointer_up(Point::new(20.0, 20.0));
        assert!(!ui.store().expect(&Path::parse("open")).as_bool());
        assert_eq!(ui.store().expect(&Path::parse("dismissed")).as_int(), 2);

        ui.store_mut().set(&Path::parse("open"), Value::Bool(true));
        ui.update();
        let trigger_center = Point::new(110.0, 110.0);
        ui.pointer_down(trigger_center);
        ui.pointer_up(trigger_center);
        assert!(ui.store().expect(&Path::parse("open")).as_bool());
    }

    #[test]
    fn popover_semantics_expose_popup_kind_and_owner() {
        let ui = Ui::from_toml(ANCHORED, Size::new(400.0, 300.0));
        let trigger = ui.document().find("trigger").unwrap();
        let pop = ui.document().find("pop").unwrap();
        let semantics = ui.semantics();
        let trigger_node = semantics
            .nodes
            .iter()
            .find(|node| node.id == trigger)
            .unwrap();
        assert_eq!(trigger_node.has_popup, Some(PopupKind::Dialog));
        let pop_node = semantics.nodes.iter().find(|node| node.id == pop).unwrap();
        assert_eq!(pop_node.popup_for, Some(crate::SemanticId::Node(trigger)));
    }

    #[test]
    fn popover_tracks_anchor_scrolling_and_sizes_to_content() {
        let source = r##"
            [data]
            open = true

            [ui]
            width = 400
            height = 400
            overflow = "scroll"
            direction = "column"

            [[ui.children]]
            name = "spacer"
            width = 100
            height = 250
            flex_shrink = 0

            [[ui.children]]
            name = "trigger"
            width = 80
            height = 30
            flex_shrink = 0

            [[ui.children]]
            name = "tail"
            width = 100
            height = 400
            flex_shrink = 0

            [[ui.children]]
            name = "pop"
            popover = { anchor = "trigger", placement = "bottom_start", flip = false }
            visible = "{open}"
            text = "hello"
            background = "#ffffff"
        "##;
        let mut ui = Ui::from_toml(source, Size::new(400.0, 400.0));
        let root = ui.document().root();
        let pop = ui.document().find("pop").unwrap();
        let initial = *ui.rect(pop).unwrap();
        assert!(initial.size.width > 0.0 && initial.size.height > 0.0);
        assert_eq!(initial.origin, Point::new(4.0, 284.0));
        ui.scroll_to(root, Point::new(0.0, 50.0));
        let scrolled = *ui.rect(pop).unwrap();
        assert_eq!(scrolled.origin, Point::new(4.0, 234.0));
        assert_eq!(scrolled.size, initial.size);
    }
}
