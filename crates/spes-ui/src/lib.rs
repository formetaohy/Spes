mod animation;
mod input;
mod semantics;

pub use input::{ImeEvent, Key, KeyInput, KeyState, Modifiers, NamedKey, UiEvent};
pub use semantics::{SemanticAction, Semantics, SemanticsNode};

use animation::VisualAnimation;
use spes_data::{Path, Store, Value};
use spes_document::{
    Display, Document, DocumentChange, NodeId, Overflow, ResolvedNode, Role, StateFlags,
    Transition, VisualStyle,
};
use spes_geometry::{Point, Rect, Size};
use spes_layout::LayoutEngine;
use spes_paint::{Painter, Scene};
use spes_text::{GlyphAtlas, TextEngine};
use std::collections::{HashMap, HashSet};

struct ChangeOutcome {
    layout_changed: bool,
    scene_changed: bool,
}

enum AnimationDecision {
    Snap,
    Keep,
    Start {
        from: VisualStyle,
        to: VisualStyle,
        transition: Transition,
    },
}

pub struct Ui {
    document: Document,
    store: Store,
    resolved: HashMap<NodeId, ResolvedNode>,
    dependencies: HashMap<NodeId, Vec<Path>>,
    layout: LayoutEngine,
    text: TextEngine,
    atlas: GlyphAtlas,
    scene: Scene,
    viewport: Size,
    scale: f32,
    built_viewport: Size,
    built_scale: f32,
    generation: u64,
    hovered: Option<NodeId>,
    pressed: Option<NodeId>,
    key_pressed: Option<NodeId>,
    focused: Option<NodeId>,
    animations: HashMap<NodeId, VisualAnimation>,
    ime_preedit: Option<(String, Option<(usize, usize)>)>,
}

impl Ui {
    pub fn new(document: Document, data: Value, viewport: Size) -> Self {
        assert!(
            viewport.width > 0.0 && viewport.height > 0.0,
            "the viewport has a non-zero area"
        );
        let mut ui = Self {
            document,
            store: Store::new(data),
            resolved: HashMap::new(),
            dependencies: HashMap::new(),
            layout: LayoutEngine::new(),
            text: TextEngine::new(),
            atlas: GlyphAtlas::default(),
            scene: Scene::new(),
            viewport,
            scale: 1.0,
            built_viewport: Size::ZERO,
            built_scale: 0.0,
            generation: 0,
            hovered: None,
            pressed: None,
            key_pressed: None,
            focused: None,
            animations: HashMap::new(),
            ime_preedit: None,
        };
        ui.rebuild();
        ui
    }

    pub fn from_toml(source: &str, viewport: Size) -> Self {
        let file = spes_document::parse_document(source);
        Self::new(file.document, file.data, viewport)
    }

    fn rebuild(&mut self) {
        self.resolved.clear();
        self.dependencies.clear();
        for id in self.document.preorder() {
            let node = self.document.node(id);
            self.resolved.insert(id, node.resolve(&self.store));
            self.dependencies.insert(id, node.dependencies());
        }
        self.layout.rebuild(
            &self.document,
            &self.resolved,
            &mut self.text,
            self.viewport,
        );
        self.animations.clear();
        self.hovered = None;
        self.pressed = None;
        self.key_pressed = None;
        self.focused = None;
        self.ime_preedit = None;
        self.rebuild_scene();
        self.document.take_changes();
        self.store.take_dirty();
        self.built_viewport = self.viewport;
        self.built_scale = self.scale;
        self.generation = 1;
    }

    pub fn update(&mut self) {
        let changes = self.document.take_changes();
        let dirty_paths = self.store.take_dirty();
        let viewport_changed = self.viewport != self.built_viewport;
        let scale_changed = self.scale != self.built_scale;
        let mut layout_changed = viewport_changed;
        let mut scene_changed = viewport_changed || scale_changed;
        for change in changes {
            match change {
                DocumentChange::Added { parent, id } => {
                    self.resolve_fresh(id);
                    self.layout
                        .insert_node(&self.document, &self.resolved, id, parent);
                    layout_changed = true;
                    scene_changed = true;
                }
                DocumentChange::Removed {
                    parent, subtree, ..
                } => {
                    for id in &subtree {
                        self.resolved.remove(id);
                        self.dependencies.remove(id);
                        self.animations.remove(id);
                        if self.hovered == Some(*id) {
                            self.hovered = None;
                        }
                        if self.pressed == Some(*id) {
                            self.pressed = None;
                        }
                        if self.key_pressed == Some(*id) {
                            self.key_pressed = None;
                        }
                        if self.focused == Some(*id) {
                            self.focused = None;
                        }
                    }
                    self.layout.remove_subtree(&self.document, parent, &subtree);
                    layout_changed = true;
                    scene_changed = true;
                }
                DocumentChange::NodeChanged(id) => {
                    let outcome = self.recompute_node(id);
                    layout_changed |= outcome.layout_changed;
                    scene_changed |= outcome.scene_changed;
                }
            }
        }
        if !dirty_paths.is_empty() {
            let affected: Vec<NodeId> = self
                .document
                .preorder()
                .into_iter()
                .filter(|id| {
                    self.dependencies.get(id).is_some_and(|dependencies| {
                        dependencies.iter().any(|dependency| {
                            dirty_paths.iter().any(|dirty| dependency.overlaps(dirty))
                        })
                    })
                })
                .collect();
            for id in affected {
                let outcome = self.recompute_node(id);
                layout_changed |= outcome.layout_changed;
                scene_changed |= outcome.scene_changed;
            }
        }
        if layout_changed {
            self.layout.compute(
                &self.document,
                &self.resolved,
                &mut self.text,
                self.viewport,
            );
            scene_changed = true;
        }
        if scene_changed {
            self.rebuild_scene();
            self.generation += 1;
        }
        self.built_viewport = self.viewport;
        self.built_scale = self.scale;
    }

    pub fn advance(&mut self, seconds: f32) -> bool {
        assert!(
            seconds.is_finite() && seconds >= 0.0,
            "the frame delta is a finite non-negative duration"
        );
        if self.animations.is_empty() {
            return false;
        }
        let ids: Vec<NodeId> = self.animations.keys().copied().collect();
        let mut scene_changed = false;
        for id in ids {
            let animation = self.animations.get_mut(&id).expect("the animation exists");
            let before = animation.current();
            animation.step(seconds);
            let done = animation.is_done();
            let after = if done {
                animation.to
            } else {
                animation.current()
            };
            if before != after
                && let Some(resolved) = self.resolved.get_mut(&id)
            {
                after.apply(&mut resolved.style);
                scene_changed = true;
            }
            if done {
                self.animations.remove(&id);
            }
        }
        if scene_changed {
            self.rebuild_scene();
            self.generation += 1;
        }
        !self.animations.is_empty()
    }

    pub fn is_animating(&self) -> bool {
        !self.animations.is_empty()
    }

    fn state_flags(&self, id: NodeId, disabled: bool) -> StateFlags {
        StateFlags {
            hovered: self.hovered == Some(id),
            active: self.pressed == Some(id) || self.key_pressed == Some(id),
            focused: self.focused == Some(id),
            disabled,
        }
    }

    fn resolve_fresh(&mut self, id: NodeId) {
        let node = self.document.node(id);
        let visible = node.visible().resolve(&self.store).as_bool();
        let disabled = node.disabled().resolve(&self.store).as_bool();
        let text = node.text().map(|template| template.resolve(&self.store));
        let label = node.label().map(|template| template.resolve(&self.store));
        let dependencies = node.dependencies();
        let style = node.resolve_style(self.state_flags(id, disabled));
        self.dependencies.insert(id, dependencies);
        self.resolved.insert(
            id,
            ResolvedNode {
                text,
                label,
                visible,
                disabled,
                style,
            },
        );
        self.animations.remove(&id);
    }

    fn recompute_node(&mut self, id: NodeId) -> ChangeOutcome {
        let node = self.document.node(id);
        let old = self
            .resolved
            .get(&id)
            .unwrap_or_else(|| panic!("node {id:?} is resolved"))
            .clone();
        let visible = node.visible().resolve(&self.store).as_bool();
        let disabled = node.disabled().resolve(&self.store).as_bool();
        let text = node.text().map(|template| template.resolve(&self.store));
        let label = node.label().map(|template| template.resolve(&self.store));
        let dependencies = node.dependencies();
        let transition = node.transition();
        let flags = self.state_flags(id, disabled);
        let target_style = node.resolve_style(flags);
        let target_visual = VisualStyle::of(&target_style);
        let current_visual = VisualStyle::of(&old.style);
        let animatable = match transition {
            Transition::Instant => false,
            Transition::Tween { duration_ms, .. } => duration_ms > 0.0,
            Transition::Spring(_) => true,
        };
        let decision = if !animatable || current_visual == target_visual {
            AnimationDecision::Snap
        } else if self
            .animations
            .get(&id)
            .is_some_and(|animation| animation.to == target_visual)
        {
            AnimationDecision::Keep
        } else {
            AnimationDecision::Start {
                from: current_visual,
                to: target_visual,
                transition,
            }
        };
        let mut style = target_style;
        match decision {
            AnimationDecision::Snap => {
                self.animations.remove(&id);
            }
            AnimationDecision::Keep => {
                current_visual.apply(&mut style);
            }
            AnimationDecision::Start {
                from,
                to,
                transition,
            } => {
                current_visual.apply(&mut style);
                self.animations
                    .insert(id, VisualAnimation::new(from, to, transition));
            }
        }
        let resolved = ResolvedNode {
            text,
            label,
            visible,
            disabled,
            style,
        };
        let text_changed = old.text != resolved.text;
        let scene_changed = old != resolved;
        self.resolved.insert(id, resolved);
        self.dependencies.insert(id, dependencies);
        let layout_changed = self.layout.update_node(&self.resolved, id, text_changed);
        ChangeOutcome {
            layout_changed,
            scene_changed,
        }
    }

    fn apply_state_change(&mut self, candidates: &[Option<NodeId>]) {
        let mut seen = HashSet::new();
        let mut ids = Vec::new();
        for id in candidates.iter().flatten().copied() {
            if seen.insert(id) {
                ids.push(id);
            }
        }
        let mut layout_changed = false;
        let mut scene_changed = false;
        for id in ids {
            let outcome = self.recompute_node(id);
            layout_changed |= outcome.layout_changed;
            scene_changed |= outcome.scene_changed;
        }
        if layout_changed {
            self.layout.compute(
                &self.document,
                &self.resolved,
                &mut self.text,
                self.viewport,
            );
            scene_changed = true;
        }
        if scene_changed {
            self.rebuild_scene();
            self.generation += 1;
        }
    }

    fn rebuild_scene(&mut self) {
        let Self {
            document,
            resolved,
            layout,
            text,
            atlas,
            scene,
            scale,
            viewport,
            ..
        } = self;
        let rects = layout.rects();
        *scene = Painter::new(document, resolved, rects, text, atlas, *scale, *viewport).paint();
    }

    pub fn document(&self) -> &Document {
        &self.document
    }

    pub fn document_mut(&mut self) -> &mut Document {
        &mut self.document
    }

    pub fn store(&self) -> &Store {
        &self.store
    }

    pub fn store_mut(&mut self) -> &mut Store {
        &mut self.store
    }

    pub fn scene(&self) -> &Scene {
        &self.scene
    }

    pub fn atlas(&self) -> &GlyphAtlas {
        &self.atlas
    }

    pub fn viewport(&self) -> Size {
        self.viewport
    }

    pub fn set_viewport(&mut self, viewport: Size) {
        assert!(
            viewport.width > 0.0 && viewport.height > 0.0,
            "the viewport has a non-zero area"
        );
        self.viewport = viewport;
    }

    pub fn scale(&self) -> f32 {
        self.scale
    }

    pub fn set_scale(&mut self, scale: f32) {
        assert!(scale > 0.0, "the display scale is positive");
        self.scale = scale;
    }

    pub fn generation(&self) -> u64 {
        self.generation
    }

    pub fn resolved(&self, id: NodeId) -> Option<&ResolvedNode> {
        self.resolved.get(&id)
    }

    pub fn rect(&self, id: NodeId) -> Option<&Rect> {
        self.layout.rect(id)
    }

    pub fn hit_test(&mut self, point: Point) -> Option<NodeId> {
        self.update();
        self.hit_test_current(point)
    }

    fn hit_test_current(&self, point: Point) -> Option<NodeId> {
        for id in self.document.preorder().into_iter().rev() {
            let Some(resolved) = self.resolved.get(&id) else {
                continue;
            };
            if !resolved.style.pointer || !resolved.visible || resolved.disabled {
                continue;
            }
            if resolved.style.display == Display::None {
                continue;
            }
            let Some(rect) = self.layout.rect(id) else {
                continue;
            };
            if !rect.contains(point) {
                continue;
            }
            if self.clipped_by_ancestor(id, point) {
                continue;
            }
            return Some(id);
        }
        None
    }

    fn clipped_by_ancestor(&self, id: NodeId, point: Point) -> bool {
        let mut current = self.document.node(id).parent();
        while let Some(ancestor) = current {
            let node = self.document.node(ancestor);
            let resolved = self
                .resolved
                .get(&ancestor)
                .unwrap_or_else(|| panic!("ancestor {ancestor:?} is resolved"));
            if !resolved.visible || resolved.style.display == Display::None {
                return true;
            }
            if resolved.style.overflow == Overflow::Hidden {
                let rect = self
                    .layout
                    .rect(ancestor)
                    .expect("every document node has a layout rect");
                if !rect.inset(resolved.style.border_width).contains(point) {
                    return true;
                }
            }
            current = node.parent();
        }
        false
    }

    pub fn pointer_move(&mut self, point: Point) -> Option<NodeId> {
        self.update();
        let hovered = self.hit_test_current(point);
        if hovered != self.hovered {
            let old = self.hovered;
            self.hovered = hovered;
            self.apply_state_change(&[old, hovered]);
        }
        hovered
    }

    pub fn pointer_leave(&mut self) {
        self.update();
        if let Some(old) = self.hovered.take() {
            self.apply_state_change(&[Some(old)]);
        }
    }

    pub fn window_blur(&mut self) {
        self.update();
        let old_hovered = self.hovered.take();
        let old_pressed = self.pressed.take();
        let old_key = self.key_pressed.take();
        if old_hovered.is_some() || old_pressed.is_some() || old_key.is_some() {
            self.apply_state_change(&[old_hovered, old_pressed, old_key]);
        }
    }

    fn focus_target(&self, id: NodeId) -> Option<NodeId> {
        let mut current = Some(id);
        while let Some(candidate) = current {
            let node = self.document.node(candidate);
            let resolved = self
                .resolved
                .get(&candidate)
                .unwrap_or_else(|| panic!("node {candidate:?} is resolved"));
            if node.focusable() && resolved.visible && !resolved.disabled {
                return Some(candidate);
            }
            current = node.parent();
        }
        None
    }

    pub fn pointer_down(&mut self, point: Point) -> Option<NodeId> {
        self.update();
        let hit = self.hit_test_current(point);
        let next_focus = hit.and_then(|id| self.focus_target(id));
        let old_hovered = self.hovered;
        let old_pressed = self.pressed;
        let old_focused = self.focused;
        self.hovered = hit;
        self.pressed = hit;
        self.focused = next_focus;
        self.apply_state_change(&[old_hovered, hit, old_pressed, hit, old_focused, next_focus]);
        hit
    }

    pub fn pointer_up(&mut self, point: Point) -> Option<UiEvent> {
        self.update();
        let hit = self.hit_test_current(point);
        let old_hovered = self.hovered;
        let old_pressed = self.pressed;
        let pressed = self.pressed.take();
        self.hovered = hit;
        self.apply_state_change(&[old_hovered, hit, old_pressed, pressed]);
        match (pressed, hit) {
            (Some(pressed), Some(hit)) if pressed == hit => Some(UiEvent::Click(pressed)),
            _ => None,
        }
    }

    pub fn hovered(&self) -> Option<NodeId> {
        self.hovered
    }

    pub fn pressed(&self) -> Option<NodeId> {
        self.pressed
    }

    pub fn focused(&self) -> Option<NodeId> {
        self.focused
    }

    pub fn set_focus(&mut self, focus: Option<NodeId>) {
        self.update();
        if let Some(id) = focus {
            let node = self.document.node(id);
            let resolved = self
                .resolved
                .get(&id)
                .unwrap_or_else(|| panic!("node {id:?} is resolved"));
            assert!(
                node.focusable() && resolved.visible && !resolved.disabled,
                "only a visible enabled focusable node receives focus"
            );
        }
        if self.focused != focus {
            let old = self.focused;
            self.focused = focus;
            self.apply_state_change(&[old, focus]);
        }
    }

    fn focus_order(&self) -> Vec<NodeId> {
        self.document
            .preorder()
            .into_iter()
            .filter(|id| {
                let node = self.document.node(*id);
                let resolved = self
                    .resolved
                    .get(id)
                    .unwrap_or_else(|| panic!("node {id:?} is resolved"));
                node.focusable()
                    && resolved.visible
                    && !resolved.disabled
                    && resolved.style.display != Display::None
            })
            .collect()
    }

    fn move_focus(&mut self, reverse: bool) -> Option<NodeId> {
        let order = self.focus_order();
        if order.is_empty() {
            if self.focused.take().is_some() {
                self.apply_state_change(&[None]);
            }
            return None;
        }
        let next = match self
            .focused
            .and_then(|id| order.iter().position(|c| *c == id))
        {
            Some(index) if reverse => order[(index + order.len() - 1) % order.len()],
            Some(index) => order[(index + 1) % order.len()],
            None if reverse => order[order.len() - 1],
            None => order[0],
        };
        if self.focused != Some(next) {
            let old = self.focused;
            self.focused = Some(next);
            self.apply_state_change(&[old, Some(next)]);
        }
        Some(next)
    }

    pub fn key(&mut self, input: KeyInput) -> Option<UiEvent> {
        self.update();
        if input.repeat {
            return None;
        }
        match (&input.key, input.state) {
            (Key::Named(NamedKey::Tab), KeyState::Pressed) => {
                let old = self.focused;
                let next = self.move_focus(input.modifiers.shift);
                (next != old).then_some(UiEvent::FocusChanged(next))
            }
            (Key::Named(NamedKey::Escape), KeyState::Pressed) => {
                let old = self.focused.take()?;
                self.apply_state_change(&[Some(old)]);
                Some(UiEvent::FocusChanged(None))
            }
            (Key::Named(NamedKey::Enter | NamedKey::Space), KeyState::Pressed) => {
                let id = self.focused?;
                let resolved = self
                    .resolved
                    .get(&id)
                    .unwrap_or_else(|| panic!("node {id:?} is resolved"));
                if resolved.disabled {
                    return None;
                }
                let old = self.key_pressed;
                self.key_pressed = Some(id);
                if old != Some(id) {
                    self.apply_state_change(&[old, Some(id)]);
                }
                None
            }
            (Key::Named(NamedKey::Enter | NamedKey::Space), KeyState::Released) => {
                let active = self.key_pressed.take()?;
                self.apply_state_change(&[Some(active)]);
                if self.focused == Some(active) && !self.resolved[&active].disabled {
                    Some(UiEvent::Click(active))
                } else {
                    None
                }
            }
            _ => None,
        }
    }

    pub fn wants_ime(&self) -> bool {
        self.focused
            .map(|id| self.document.node(id).role() == Role::TextInput)
            .unwrap_or(false)
    }

    pub fn ime(&mut self, event: ImeEvent) -> UiEvent {
        match &event {
            ImeEvent::Preedit { text, cursor } => {
                if text.is_empty() {
                    self.ime_preedit = None;
                } else {
                    self.ime_preedit = Some((text.clone(), *cursor));
                }
            }
            ImeEvent::Commit(_) | ImeEvent::Disabled => {
                self.ime_preedit = None;
            }
            ImeEvent::Enabled => {}
        }
        UiEvent::Ime(event)
    }

    pub fn ime_preedit(&self) -> Option<(&str, Option<(usize, usize)>)> {
        self.ime_preedit
            .as_ref()
            .map(|(text, cursor)| (text.as_str(), *cursor))
    }

    pub fn semantics(&self) -> Semantics {
        semantics::build(
            &self.document,
            &self.resolved,
            self.layout.rects(),
            self.focused,
        )
    }

    pub fn semantic_action(&mut self, id: NodeId, action: SemanticAction) -> Option<UiEvent> {
        self.update();
        let resolved = self
            .resolved
            .get(&id)
            .unwrap_or_else(|| panic!("node {id:?} is resolved"));
        let visible = resolved.visible && resolved.style.display != Display::None;
        let disabled = resolved.disabled;
        let pointer = resolved.style.pointer;
        let focusable = self.document.node(id).focusable();
        if !visible || disabled {
            return None;
        }
        match action {
            SemanticAction::Click => {
                if !pointer {
                    return None;
                }
                if focusable {
                    self.set_focus(Some(id));
                }
                Some(UiEvent::Click(id))
            }
            SemanticAction::Focus => {
                if !focusable {
                    return None;
                }
                self.set_focus(Some(id));
                Some(UiEvent::FocusChanged(Some(id)))
            }
            SemanticAction::Blur => {
                if self.focused != Some(id) {
                    return None;
                }
                self.set_focus(None);
                Some(UiEvent::FocusChanged(None))
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use spes_data::{Path, Value};

    const DOCUMENT: &str = r##"
        [data]
        title = "Hello"
        unrelated = 1
        show = true

        [ui]
        name = "root"
        width = "100%"
        height = "100%"
        background = "#101010"

        [[ui.children]]
        name = "title"
        text = "{title}"
        color = "#ffffff"
        font_size = 24

        [[ui.children]]
        name = "button"
        pointer = true
        focusable = true
        role = "button"
        width = 80
        height = 40
        background = "#ff0000"
        position = "absolute"
        left = 10
        top = 10

        [ui.children.states.hover]
        background = "#00ff00"

        [ui.children.states.active]
        background = "#0000ff"

        [ui.children.states.focus]
        border_width = 2
        border_color = "#ffffff"

        [[ui.children]]
        name = "top"
        pointer = true
        visible = "{show}"
        width = 80
        height = 40
        background = "#00ff00"
        position = "absolute"
        left = 50
        top = 20

        [[ui.children]]
        name = "second"
        pointer = true
        focusable = true
        width = 30
        height = 20
        position = "absolute"
        left = 0
        top = 80
        background = "#333333"
        "##;

    #[test]
    fn resolves_data_and_lays_out() {
        let ui = Ui::from_toml(DOCUMENT, Size::new(200.0, 100.0));
        let title = ui.document().find("title").unwrap();
        assert_eq!(ui.resolved(title).unwrap().text.as_deref(), Some("Hello"));
        assert!(!ui.scene().is_empty());
        let root = ui.document().root();
        assert_eq!(
            ui.rect(root).copied(),
            Some(Rect::new(0.0, 0.0, 200.0, 100.0))
        );
        assert_eq!(ui.generation(), 1);
    }

    #[test]
    fn only_rebuilds_for_affected_data_paths() {
        let mut ui = Ui::from_toml(DOCUMENT, Size::new(200.0, 100.0));
        let title = ui.document().find("title").unwrap();
        ui.store_mut().set(&Path::parse("unrelated"), Value::Int(2));
        ui.update();
        assert_eq!(ui.generation(), 1);
        ui.store_mut()
            .set(&Path::parse("title"), Value::Text("Changed".into()));
        ui.update();
        assert_eq!(ui.generation(), 2);
        assert_eq!(ui.resolved(title).unwrap().text.as_deref(), Some("Changed"));
        ui.store_mut().set(&Path::parse("show"), Value::Bool(false));
        ui.update();
        assert_eq!(ui.generation(), 3);
        let top = ui.document().find("top").unwrap();
        assert!(!ui.resolved(top).unwrap().visible);
        assert_eq!(
            ui.rect(top).copied().map(|rect| rect.size),
            Some(Size::ZERO)
        );
    }

    #[test]
    fn hit_test_respects_order_visibility_and_pointer() {
        let mut ui = Ui::from_toml(DOCUMENT, Size::new(200.0, 100.0));
        let button = ui.document().find("button").unwrap();
        let top = ui.document().find("top").unwrap();
        let title = ui.document().find("title").unwrap();
        assert_eq!(ui.hit_test(Point::new(60.0, 30.0)), Some(top));
        assert_eq!(ui.hit_test(Point::new(20.0, 20.0)), Some(button));
        assert_eq!(ui.hit_test(Point::new(5.0, 70.0)), None);
        assert!(!ui.document().node(title).style().pointer);
        ui.store_mut().set(&Path::parse("show"), Value::Bool(false));
        ui.update();
        assert_eq!(ui.hit_test(Point::new(60.0, 30.0)), Some(button));
        assert_eq!(ui.pointer_down(Point::new(20.0, 20.0)), Some(button));
        assert_eq!(
            ui.pointer_up(Point::new(20.0, 20.0)),
            Some(UiEvent::Click(button))
        );
        assert_eq!(ui.pointer_down(Point::new(20.0, 20.0)), Some(button));
        assert_eq!(ui.pointer_up(Point::new(5.0, 70.0)), None);
    }

    #[test]
    fn hit_test_respects_overflow_clipping() {
        let source = r##"
            [ui]
            width = 100
            height = 100
            background = "#000000"

            [[ui.children]]
            name = "clipper"
            pointer = true
            width = 50
            height = 50
            overflow = "hidden"

            [[ui.children.children]]
            name = "child"
            pointer = true
            width = 20
            height = 20
            position = "absolute"
            left = 60
            top = 0
            background = "#ffffff"
            "##;
        let mut ui = Ui::from_toml(source, Size::new(100.0, 100.0));
        let clipper = ui.document().find("clipper").unwrap();
        let child = ui.document().find("child").unwrap();
        assert_eq!(ui.hit_test(Point::new(65.0, 10.0)), None);
        assert_eq!(ui.hit_test(Point::new(10.0, 10.0)), Some(clipper));
        assert_ne!(ui.rect(child).unwrap().size, Size::ZERO);
    }

    #[test]
    fn viewport_resize_relayouts_percentages() {
        let mut ui = Ui::from_toml(DOCUMENT, Size::new(200.0, 100.0));
        let root = ui.document().root();
        ui.set_viewport(Size::new(300.0, 150.0));
        ui.update();
        assert_eq!(
            ui.rect(root).copied(),
            Some(Rect::new(0.0, 0.0, 300.0, 150.0))
        );
        assert_eq!(ui.generation(), 2);
    }

    #[test]
    fn state_styles_apply_and_animate() {
        let source = r##"
            [ui]
            width = 100
            height = 100

            [[ui.children]]
            name = "button"
            pointer = true
            focusable = true
            width = 40
            height = 20
            background = "#000000"
            transition = { duration_ms = 100, easing = "linear" }

            [ui.children.states.hover]
            background = "#ffffff"

            [ui.children.states.focus]
            background = "#ff0000"
            width = 60

            [ui.children.states.disabled]
            background = "#00ff00"
            "##;
        let mut ui = Ui::from_toml(source, Size::new(100.0, 100.0));
        let button = ui.document().find("button").unwrap();
        let background = |ui: &Ui| {
            let resolved = ui.resolved(button).unwrap();
            match resolved.style.background {
                spes_document::Background::Solid(color) => color,
                _ => panic!("expected a solid background"),
            }
        };
        assert_eq!(background(&ui).to_rgba8()[0], 0);
        ui.pointer_move(Point::new(10.0, 10.0));
        assert!(ui.is_animating());
        ui.advance(0.05);
        let mid = background(&ui).to_rgba8()[0];
        assert!(mid > 20 && mid < 235, "mid frame color {mid}");
        assert!(!ui.advance(0.05));
        assert_eq!(background(&ui).to_rgba8()[0], 255);
        ui.key(KeyInput::new(Key::Named(NamedKey::Tab), KeyState::Pressed));
        assert_eq!(ui.focused(), Some(button));
        assert_eq!(ui.rect(button).unwrap().size.width, 60.0);
        ui.advance(0.1);
        let focused = background(&ui).to_rgba8();
        assert_eq!(focused[0], 255);
        assert_eq!(focused[1], 0);
    }

    #[test]
    fn spring_transition_settles_on_target() {
        let source = r##"
            [ui]
            width = 100
            height = 100

            [[ui.children]]
            name = "button"
            pointer = true
            width = 40
            height = 20
            background = "#000000"
            transition = { stiffness = 320, damping = 32, mass = 1 }

            [ui.children.states.hover]
            background = "#ffffff"
            "##;
        let mut ui = Ui::from_toml(source, Size::new(100.0, 100.0));
        let button = ui.document().find("button").unwrap();
        let red = |ui: &Ui| match ui.resolved(button).unwrap().style.background {
            spes_document::Background::Solid(color) => color.to_rgba8()[0],
            _ => panic!("expected a solid background"),
        };
        ui.pointer_move(Point::new(10.0, 10.0));
        assert!(ui.is_animating());
        let mut saw_intermediate = false;
        for _ in 0..240 {
            let still = ui.advance(1.0 / 60.0);
            let value = red(&ui);
            if value > 20 && value < 235 {
                saw_intermediate = true;
            }
            if !still {
                break;
            }
        }
        assert!(saw_intermediate);
        assert!(!ui.is_animating());
        assert_eq!(red(&ui), 255);
    }

    #[test]
    fn disabled_binding_suppresses_interaction_and_applies_state_style() {
        let source = r##"
            [data]
            locked = false

            [ui]
            width = 100
            height = 100

            [[ui.children]]
            name = "button"
            pointer = true
            disabled = "{locked}"
            width = 50
            height = 20
            background = "#000000"

            [ui.children.states.disabled]
            background = "#808080"
            "##;
        let mut ui = Ui::from_toml(source, Size::new(100.0, 100.0));
        let button = ui.document().find("button").unwrap();
        assert_eq!(ui.hit_test(Point::new(10.0, 10.0)), Some(button));
        assert!(!ui.resolved(button).unwrap().disabled);
        ui.store_mut()
            .set(&Path::parse("locked"), Value::Bool(true));
        ui.update();
        assert!(ui.resolved(button).unwrap().disabled);
        assert_eq!(ui.hit_test(Point::new(10.0, 10.0)), None);
        let button_node = ui
            .semantics()
            .nodes
            .into_iter()
            .find(|node| node.id == button)
            .unwrap();
        assert!(button_node.disabled);
        match ui.resolved(button).unwrap().style.background {
            spes_document::Background::Solid(color) => {
                assert_eq!(color.to_rgba8()[0], 0x80);
            }
            _ => panic!("expected a solid background"),
        }
        ui.store_mut()
            .set(&Path::parse("locked"), Value::Bool(false));
        ui.update();
        assert_eq!(ui.hit_test(Point::new(10.0, 10.0)), Some(button));
    }

    #[test]
    fn keyboard_focus_and_activation_flow() {
        let mut ui = Ui::from_toml(DOCUMENT, Size::new(200.0, 100.0));
        let button = ui.document().find("button").unwrap();
        let second = ui.document().find("second").unwrap();
        let tab = KeyInput::new(Key::Named(NamedKey::Tab), KeyState::Pressed);
        assert_eq!(ui.key(tab), Some(UiEvent::FocusChanged(Some(button))));
        let tab = KeyInput::new(Key::Named(NamedKey::Tab), KeyState::Pressed);
        assert_eq!(ui.key(tab), Some(UiEvent::FocusChanged(Some(second))));
        let backwards =
            KeyInput::new(Key::Named(NamedKey::Tab), KeyState::Pressed).with_modifiers(Modifiers {
                shift: true,
                ..Modifiers::default()
            });
        assert_eq!(ui.key(backwards), Some(UiEvent::FocusChanged(Some(button))));
        let enter_press = KeyInput::new(Key::Named(NamedKey::Enter), KeyState::Pressed);
        assert_eq!(ui.key(enter_press), None);
        let enter_release = KeyInput::new(Key::Named(NamedKey::Enter), KeyState::Released);
        assert_eq!(ui.key(enter_release), Some(UiEvent::Click(button)));
        let escape = KeyInput::new(Key::Named(NamedKey::Escape), KeyState::Pressed);
        assert_eq!(ui.key(escape), Some(UiEvent::FocusChanged(None)));
        assert_eq!(ui.focused(), None);
    }

    #[test]
    fn semantics_expose_roles_labels_and_focus() {
        let mut ui = Ui::from_toml(DOCUMENT, Size::new(200.0, 100.0));
        let button = ui.document().find("button").unwrap();
        ui.set_focus(Some(button));
        let semantics = ui.semantics();
        let node = semantics
            .nodes
            .iter()
            .find(|node| node.id == button)
            .unwrap();
        assert_eq!(node.role, Role::Button);
        assert!(node.focusable);
        assert!(node.focused);
        assert!(node.clickable);
        assert_eq!(semantics.focus, Some(button));
        let click = ui.semantic_action(button, SemanticAction::Click);
        assert_eq!(click, Some(UiEvent::Click(button)));
        let title = ui.document().find("title").unwrap();
        let title_node = semantics
            .nodes
            .iter()
            .find(|node| node.id == title)
            .unwrap();
        assert_eq!(title_node.label.as_deref(), Some("Hello"));
    }

    #[test]
    fn document_mutations_update_incrementally() {
        let mut ui = Ui::from_toml(DOCUMENT, Size::new(200.0, 100.0));
        let root = ui.document().root();
        let added = ui.document_mut().add_node(
            root,
            spes_document::Node::new_container(Some("extra".into())).with_style({
                spes_document::Style {
                    position: spes_document::Position::Absolute,
                    inset: spes_document::Insets {
                        left: spes_document::Dimension::Length(120.0),
                        top: spes_document::Dimension::Length(10.0),
                        ..spes_document::Insets::default()
                    },
                    width: spes_document::Dimension::Length(50.0),
                    height: spes_document::Dimension::Length(30.0),
                    pointer: true,
                    ..spes_document::Style::default()
                }
            }),
        );
        ui.update();
        assert_eq!(
            ui.rect(added).copied(),
            Some(Rect::new(120.0, 10.0, 50.0, 30.0))
        );
        assert_eq!(ui.hit_test(Point::new(130.0, 20.0)), Some(added));
        ui.document_mut().remove_node(added);
        ui.update();
        assert_eq!(ui.hit_test(Point::new(130.0, 20.0)), None);
        assert!(ui.rect(added).is_none());
    }
}
