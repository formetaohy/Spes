use super::Ui;
use super::animation::{ClockDelta, LayoutAnimation, MotionCurve};
use spes_document::{NodeId, Transition};
use spes_geometry::{Point, Rect};
use spes_paint::Scene;
use std::collections::HashMap;

pub(crate) struct PendingViewTransition {
    pub scene: Scene,
    pub names: HashMap<String, Rect>,
}

pub(crate) struct ViewTransition {
    pub old_scene: Scene,
    pub curve: MotionCurve,
    pub progress: f32,
    pub named: HashMap<NodeId, LayoutAnimation>,
}

impl Ui {
    fn collect_view_transition_names(&self) -> HashMap<String, (NodeId, Rect)> {
        let mut names = HashMap::new();
        for id in self.document.preorder() {
            let Some(resolved) = self.resolved.get(&id) else {
                continue;
            };
            let Some(name) = resolved.style.view_transition_name.clone() else {
                continue;
            };
            if !self.visible_in_tree(id) {
                continue;
            }
            let rect = *self
                .layout
                .rect(id)
                .unwrap_or_else(|| panic!("the view transition node {id:?} is laid out"));
            assert!(
                names.insert(name.clone(), (id, rect)).is_none(),
                "view_transition_name {name:?} is unique among rendered nodes"
            );
        }
        names
    }

    pub fn start_view_transition(&mut self) -> bool {
        self.with_resources(|ui, resources| {
            ui.update_with(resources);
            if ui.view_transition.is_some() || ui.pending_view_transition.is_some() {
                return false;
            }
            let names = ui
                .collect_view_transition_names()
                .into_iter()
                .map(|(name, (_, rect))| (name, rect))
                .collect();
            ui.pending_view_transition = Some(PendingViewTransition {
                scene: ui.scene.clone(),
                names,
            });
            true
        })
    }

    pub fn view_transition_active(&self) -> bool {
        self.view_transition.is_some()
    }

    pub fn view_transition_progress(&self) -> Option<f32> {
        self.view_transition.as_ref().map(|state| state.progress)
    }

    pub(crate) fn activate_pending_view_transition(&mut self) -> bool {
        let Some(pending) = self.pending_view_transition.take() else {
            return false;
        };
        if self.reduce_motion {
            return false;
        }
        let new_names = self.collect_view_transition_names();
        let spec = self.document.view_transition();
        let timing = Transition::Tween {
            delay_ms: 0.0,
            duration_ms: spec.duration_ms,
            easing: spec.easing,
        };
        let mut named = HashMap::new();
        for (name, old_rect) in pending.names {
            let Some((id, new_rect)) = new_names.get(&name).copied() else {
                continue;
            };
            if old_rect == new_rect {
                continue;
            }
            let Some(local) = self.layout.layout_box(id) else {
                continue;
            };
            let parent_offset = Point::new(
                local.origin.x - new_rect.origin.x,
                local.origin.y - new_rect.origin.y,
            );
            let from_local = Rect::new(
                old_rect.origin.x + parent_offset.x,
                old_rect.origin.y + parent_offset.y,
                old_rect.size.width,
                old_rect.size.height,
            );
            let animation = LayoutAnimation::new(from_local, local, timing);
            if animation.is_done() {
                continue;
            }
            self.layout.set_local_override(id, animation.current());
            self.invalidate_subtree(id);
            named.insert(id, animation);
        }
        if !named.is_empty() {
            self.layout.refresh_animated(&self.document);
            self.layout
                .refresh_transforms(&self.document, &self.resolved);
        }
        self.view_transition = Some(ViewTransition {
            old_scene: pending.scene,
            curve: MotionCurve::new(timing, false),
            progress: 0.0,
            named,
        });
        true
    }

    pub(crate) fn invalidate_subtree(&mut self, id: NodeId) {
        if !self.document.contains(id) {
            return;
        }
        for node in self.document.subtree(id) {
            self.scene_painter.invalidate(node);
        }
    }

    pub(crate) fn step_view_transition(&mut self, delta: ClockDelta) -> (bool, bool) {
        let Self {
            view_transition,
            layout,
            scene_painter,
            document,
            ..
        } = self;
        let Some(transition) = view_transition.as_mut() else {
            return (false, false);
        };
        transition.curve.step(delta);
        let progress = transition.curve.sample();
        let progress_changed = progress != transition.progress;
        transition.progress = progress;
        let ids: Vec<NodeId> = transition.named.keys().copied().collect();
        let mut named_changed = false;
        for id in ids {
            if !document.contains(id) {
                transition.named.remove(&id);
                layout.clear_local_override(id);
                continue;
            }
            let Some(animation) = transition.named.get_mut(&id) else {
                continue;
            };
            let before = animation.current();
            animation.step(delta);
            let done = animation.is_done();
            let after = if done {
                animation.target()
            } else {
                animation.current()
            };
            if done || before != after {
                if done {
                    transition.named.remove(&id);
                    layout.clear_local_override(id);
                } else {
                    layout.set_local_override(id, after);
                }
                for node in document.subtree(id) {
                    scene_painter.invalidate(node);
                }
                named_changed = true;
            }
        }
        if named_changed {
            layout.refresh_animated(document);
        }
        let finished = transition.curve.is_done();
        if finished {
            let remaining: Vec<NodeId> = transition.named.drain().map(|(id, _)| id).collect();
            for id in remaining {
                layout.clear_local_override(id);
                if document.contains(id) {
                    for node in document.subtree(id) {
                        scene_painter.invalidate(node);
                    }
                }
            }
            layout.refresh_animated(document);
        }
        (named_changed || progress_changed, finished)
    }

    pub(crate) fn discard_view_transition(&mut self) -> bool {
        self.pending_view_transition = None;
        let Some(transition) = self.view_transition.take() else {
            return false;
        };
        let ids: Vec<NodeId> = transition.named.keys().copied().collect();
        for id in ids {
            self.layout.clear_local_override(id);
            self.invalidate_subtree(id);
        }
        self.layout.refresh_animated(&self.document);
        if self
            .layout
            .refresh_transforms(&self.document, &self.resolved)
        {
            self.scene_painter.invalidate_all();
        }
        true
    }

    pub fn finish_view_transition(&mut self) -> bool {
        self.with_resources(|ui, resources| {
            ui.update_with(resources);
            if !ui.discard_view_transition() {
                return false;
            }
            ui.paint_scene(resources);
            ui.generation += 1;
            true
        })
    }
}
