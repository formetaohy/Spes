use super::{Display, NodeAnimation, Ui};
use crate::animation::{ClockDelta, LayoutAnimation};
use spes_document::{NodeId, Transition};

fn animatable(transition: Transition) -> bool {
    match transition {
        Transition::Instant => false,
        Transition::Tween { duration_ms, .. } => duration_ms > 0.0,
        Transition::Spring { .. } => true,
    }
}

impl Ui {
    fn under_zoom_animation(&self, id: NodeId) -> bool {
        let mut current = Some(id);
        while let Some(node) = current {
            if self.zoom_layout_skip.contains(&node)
                || self
                    .animations
                    .get(&node)
                    .is_some_and(NodeAnimation::animates_zoom)
            {
                return true;
            }
            current = self.document.node(node).parent();
        }
        false
    }

    pub(crate) fn sync_layout_animations(&mut self) -> bool {
        let changes = self.layout.take_layout_box_changes();
        let mut changed = false;
        for (id, old, new) in changes {
            if !self.document.contains(id) || !self.resolved.contains_key(&id) {
                self.layout_animations.remove(&id);
                changed |= self.layout.clear_local_override(id);
                continue;
            }
            let previous = self
                .layout_animations
                .get(&id)
                .map(LayoutAnimation::current)
                .unwrap_or(old);
            let settled = self.reduce_motion
                || previous == new
                || self.under_zoom_animation(id)
                || self.document.node(id).popover().is_some()
                || !self.resolved.get(&id).is_some_and(|resolved| {
                    resolved.visible && resolved.style.display != Display::None
                });
            let transition = self.document.node(id).transition();
            if settled || !animatable(transition) {
                self.layout_animations.remove(&id);
                changed |= self.layout.clear_local_override(id);
                continue;
            }
            let animation = LayoutAnimation::new(previous, new, transition);
            if animation.is_done() {
                self.layout_animations.remove(&id);
                changed |= self.layout.clear_local_override(id);
            } else {
                changed |= self.layout.set_local_override(id, animation.current());
                self.layout_animations.insert(id, animation);
            }
        }
        let active: Vec<NodeId> = self.layout_animations.keys().copied().collect();
        for id in active {
            let visible = self.resolved.get(&id).is_some_and(|resolved| {
                resolved.visible && resolved.style.display != Display::None
            });
            if self.reduce_motion
                || !self.document.contains(id)
                || !visible
                || self.under_zoom_animation(id)
                || self.document.node(id).popover().is_some()
                || !animatable(self.document.node(id).transition())
            {
                self.layout_animations.remove(&id);
                self.scene_painter.invalidate(id);
                changed |= self.layout.clear_local_override(id);
            }
        }
        if changed {
            self.layout.refresh_animated(&self.document);
        }
        self.zoom_layout_skip.clear();
        changed
    }

    pub(crate) fn step_layout_animations(&mut self, delta: ClockDelta) -> bool {
        if self.layout_animations.is_empty() {
            return false;
        }
        let ids: Vec<NodeId> = self.layout_animations.keys().copied().collect();
        let mut changed = false;
        for id in ids {
            let animation = self
                .layout_animations
                .get_mut(&id)
                .expect("the layout animation exists");
            let before = animation.current();
            animation.step(delta);
            let done = animation.is_done();
            let after = if done {
                animation.target()
            } else {
                animation.current()
            };
            if done {
                self.layout_animations.remove(&id);
                self.scene_painter.invalidate(id);
                changed |= self.layout.clear_local_override(id);
            } else if before != after {
                changed |= self.layout.set_local_override(id, after);
                self.scene_painter.invalidate(id);
            }
        }
        if changed {
            self.layout.refresh_animated(&self.document);
        }
        changed
    }

    pub(crate) fn clear_layout_animations(&mut self) -> bool {
        if self.layout_animations.is_empty() {
            return false;
        }
        let ids: Vec<NodeId> = self.layout_animations.drain().map(|(id, _)| id).collect();
        for id in ids {
            self.scene_painter.invalidate(id);
            self.layout.clear_local_override(id);
        }
        self.layout.refresh_animated(&self.document);
        true
    }
}
