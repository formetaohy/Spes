use spes_data::{Path, Store, Value};
use spes_document::{Document, NodeId, Overflow, ResolvedNode, parse_document};
use spes_geometry::{Point, Rect, Size};
use spes_layout::LayoutEngine;
use spes_paint::{Painter, Scene};
use spes_text::{GlyphAtlas, TextEngine};
use std::collections::HashMap;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum UiEvent {
    Click(NodeId),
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
    built_document_revision: u64,
    built_viewport: Size,
    built_scale: f32,
    generation: u64,
    hovered: Option<NodeId>,
    pressed: Option<NodeId>,
}

impl Ui {
    pub fn new(document: Document, data: Value, viewport: Size) -> Self {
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
            built_document_revision: u64::MAX,
            built_viewport: Size::ZERO,
            built_scale: 0.0,
            generation: 0,
            hovered: None,
            pressed: None,
        };
        ui.update();
        ui
    }

    pub fn from_toml(source: &str, viewport: Size) -> Self {
        let file = parse_document(source);
        Self::new(file.document, file.data, viewport)
    }

    pub fn update(&mut self) {
        let dirty_paths = self.store.take_dirty();
        let document_changed = self.document.revision() != self.built_document_revision;
        let geometry_changed =
            self.viewport != self.built_viewport || self.scale != self.built_scale;
        let mut changed = document_changed;
        if document_changed {
            self.rebuild_resolved();
        } else if !dirty_paths.is_empty() {
            for id in self.document.preorder() {
                let affected = self.dependencies.get(&id).is_some_and(|dependencies| {
                    dependencies.iter().any(|dependency| {
                        dirty_paths.iter().any(|dirty| dependency.overlaps(dirty))
                    })
                });
                if affected {
                    self.resolve_node(id);
                    changed = true;
                }
            }
        }
        if !changed && !geometry_changed {
            return;
        }
        self.rebuild_scene();
        self.built_document_revision = self.document.revision();
        self.built_viewport = self.viewport;
        self.built_scale = self.scale;
        self.generation += 1;
    }

    fn resolve_node(&mut self, id: NodeId) {
        let node = self.document.node(id);
        let visible = node.visible().resolve(&self.store).as_bool();
        let text = node.text().map(|template| template.resolve(&self.store));
        let mut dependencies = node.visible().dependencies();
        if let Some(template) = node.text() {
            dependencies.extend(template.dependencies());
        }
        self.resolved.insert(id, ResolvedNode { text, visible });
        self.dependencies.insert(id, dependencies);
    }

    fn rebuild_resolved(&mut self) {
        self.resolved.clear();
        self.dependencies.clear();
        for id in self.document.preorder() {
            self.resolve_node(id);
        }
    }

    fn rebuild_scene(&mut self) {
        let rects = self.layout.compute(
            &self.document,
            &self.resolved,
            &mut self.text,
            self.viewport,
        );
        let scene = Painter::new(
            &self.document,
            &self.resolved,
            rects,
            &mut self.text,
            &mut self.atlas,
            self.scale,
            self.viewport,
        )
        .paint();
        self.scene = scene;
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
            let node = self.document.node(id);
            if !node.style().pointer {
                continue;
            }
            let Some(resolved) = self.resolved.get(&id) else {
                continue;
            };
            if !resolved.visible {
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
            if node.style().overflow == Overflow::Hidden {
                let rect = self
                    .layout
                    .rect(ancestor)
                    .expect("every document node has a layout rect");
                if !rect.inset(node.style().border_width).contains(point) {
                    return true;
                }
            }
            current = node.parent();
        }
        false
    }

    pub fn pointer_move(&mut self, point: Point) -> Option<NodeId> {
        let hovered = self.hit_test(point);
        self.hovered = hovered;
        hovered
    }

    pub fn pointer_down(&mut self, point: Point) -> Option<NodeId> {
        let pressed = self.hit_test(point);
        self.pressed = pressed;
        pressed
    }

    pub fn pointer_up(&mut self, point: Point) -> Option<UiEvent> {
        let hit = self.hit_test(point);
        let pressed = self.pressed.take();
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
}

#[cfg(test)]
mod tests {
    use super::*;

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
        width = 80
        height = 40
        background = "#ff0000"
        position = "absolute"
        left = 10
        top = 10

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
        assert_eq!(ui.hit_test(Point::new(5.0, 90.0)), None);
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
        assert_eq!(ui.pointer_up(Point::new(5.0, 90.0)), None);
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
}
