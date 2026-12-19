use bytemuck::{Pod, Zeroable};
use spes_color::{Color, ColorScheme};
use spes_document::{
    BackgroundLayer, BlendMode, BorderColors, BorderStyle, BorderStyles, BoxShadow, Display,
    Document, FilterMatrix, Gradient, GradientDirection, GradientKind, ImageBackground, ImageFit,
    MaskMode, NodeId, NodeKind, Overflow, Position, ResolvedNode, ResolvedSpan, Style,
    TextOverflow, Visibility,
};
use spes_geometry::{Corners, Edges, FillRule, PathData, PathStroke, Point, Rect, Size, Transform};
use spes_image::{AtlasImage, ImageAtlas, ImageIntrinsic, ImageStore};
use spes_layout::{LayoutEngine, text_format, text_format_with_patch};
use spes_text::{
    GlyphAtlas, GlyphKey, RichTextEditor, ShapedGlyph, ShapedText, SpellingIssue, TextEditor,
    TextEngine, TextFormat, layout_rich_document_with_scheme,
};
use std::collections::{HashMap, HashSet};
use std::rc::Rc;

pub const KIND_RECT: u32 = 0;
pub const KIND_GLYPH: u32 = 1;
pub const KIND_IMAGE: u32 = 2;
pub const KIND_SHADOW: u32 = 3;
pub const KIND_INSET_SHADOW: u32 = 4;
pub const KIND_PATH: u32 = 5;
pub const FLAG_COLOR_GLYPH: u32 = 1;
pub const FLAG_EVEN_ODD: u32 = 2;

#[repr(C)]
#[derive(Clone, Copy, Debug, PartialEq, Pod, Zeroable)]
pub struct PathEdge {
    pub a: [f32; 2],
    pub b: [f32; 2],
}

#[repr(C)]
#[derive(Clone, Copy, Debug, Pod, Zeroable)]
pub struct Instance {
    pub rect: [f32; 4],
    pub shape: [f32; 4],
    pub clip: [f32; 4],
    pub radii: [f32; 4],
    pub color: [f32; 4],
    pub border_top: [f32; 4],
    pub border_right: [f32; 4],
    pub border_bottom: [f32; 4],
    pub border_left: [f32; 4],
    pub uv: [f32; 4],
    pub params: [f32; 4],
    pub border_widths: [f32; 4],
    pub kind: u32,
    pub gradient: u32,
    pub flags: u32,
    pub clip_index: u32,
    pub page: u32,
    pub border_styles: u32,
    pub path_first: u32,
    pub path_count: u32,
    pub border_gradient: u32,
    pub pad: [u32; 3],
    pub corner_shape: [f32; 4],
    pub bounds: [f32; 4],
    pub transform: [f32; 4],
    pub translate: [f32; 4],
    pub inverse: [f32; 4],
    pub inverse_translate: [f32; 4],
}

#[repr(C)]
#[derive(Clone, Copy, Debug, Pod, Zeroable)]
pub struct Batch {
    pub first: u32,
    pub count: u32,
    pub pad: [u32; 2],
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum LayerItem {
    Draw(u32),
    Layer(u32),
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Backdrop {
    pub blur: f32,
    pub filter: FilterMatrix,
    pub shape: Rect,
    pub radii: Corners,
    pub corner_shape: [f32; 4],
    pub transform: Transform,
    pub bounds: Rect,
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct MaskLayer {
    pub gradient: u32,
    pub mode: MaskMode,
    pub rect: Rect,
    pub transform: Transform,
}

#[derive(Clone, Debug)]
pub struct SceneLayer {
    pub clip_index: u32,
    pub clip_bounds: Rect,
    pub opacity: f32,
    pub blur: f32,
    pub filter: FilterMatrix,
    pub blend: BlendMode,
    pub backdrop: Option<Backdrop>,
    pub mask: Option<MaskLayer>,
    pub items: Vec<LayerItem>,
    pub content_bounds: Rect,
    pub bounds: Rect,
}

#[repr(C)]
#[derive(Clone, Copy, Debug, Pod, Zeroable)]
pub struct ClipData {
    pub rect: [f32; 4],
    pub radii: [f32; 4],
    pub inverse: [f32; 4],
    pub inverse_translate: [f32; 4],
    pub parent: u32,
    pub shape_kind: u32,
    pub path_first: u32,
    pub path_count: u32,
    pub corner_shape: [f32; 4],
}

#[repr(C)]
#[derive(Clone, Copy, Debug, Pod, Zeroable)]
pub struct GradientInfo {
    pub first_stop: u32,
    pub stop_count: u32,
    pub kind: u32,
    pub angle: f32,
    pub center: [f32; 2],
    pub radius: f32,
    pub repeating: u32,
}

#[repr(C)]
#[derive(Clone, Copy, Debug, Pod, Zeroable)]
pub struct GradientStopData {
    pub position: f32,
    pub pad: [f32; 3],
    pub color: [f32; 4],
}

#[derive(Clone, Debug, PartialEq)]
pub struct SceneMarker {
    pub label: String,
    pub rect: Rect,
    pub color: [f32; 4],
}

#[derive(Clone, Debug, Default)]
pub struct Scene {
    instances: Vec<Instance>,
    clips: Vec<ClipData>,
    gradients: Vec<GradientInfo>,
    gradient_stops: Vec<GradientStopData>,
    path_edges: Vec<PathEdge>,
    layers: Vec<SceneLayer>,
    batches: Vec<Batch>,
    markers: Vec<SceneMarker>,
    image_names: HashSet<String>,
}

impl Scene {
    pub fn new() -> Self {
        Self::default()
    }

    pub fn instances(&self) -> &[Instance] {
        &self.instances
    }

    pub fn clips(&self) -> &[ClipData] {
        &self.clips
    }

    pub fn gradients(&self) -> &[GradientInfo] {
        &self.gradients
    }

    pub fn gradient_stops(&self) -> &[GradientStopData] {
        &self.gradient_stops
    }

    pub fn path_edges(&self) -> &[PathEdge] {
        &self.path_edges
    }

    pub fn layers(&self) -> &[SceneLayer] {
        &self.layers
    }

    pub fn batches(&self) -> &[Batch] {
        &self.batches
    }

    pub fn markers(&self) -> &[SceneMarker] {
        &self.markers
    }

    pub fn image_names(&self) -> &HashSet<String> {
        &self.image_names
    }

    pub fn set_markers(&mut self, markers: Vec<SceneMarker>) {
        self.markers = markers;
    }

    pub fn crossfade(old: &Scene, new: &Scene, progress: f32) -> Scene {
        let progress = progress.clamp(0.0, 1.0);
        if progress <= 0.0 {
            return old.clone();
        }
        if progress >= 1.0 || old.layers.is_empty() {
            return new.clone();
        }
        if new.layers.is_empty() {
            return old.clone();
        }
        let mut scene = Scene::new();
        let viewport_clip = new.clips.first().copied().unwrap_or(ClipData {
            rect: new.layers[0].clip_bounds.as_array(),
            radii: [0.0; 4],
            inverse: [1.0, 0.0, 0.0, 1.0],
            inverse_translate: [0.0; 4],
            parent: u32::MAX,
            shape_kind: 0,
            path_first: 0,
            path_count: 0,
            corner_shape: [1.0; 4],
        });
        let viewport = Rect::new(
            viewport_clip.rect[0],
            viewport_clip.rect[1],
            viewport_clip.rect[2],
            viewport_clip.rect[3],
        );
        let root = new.layers[0].clone();
        scene.layers.push(SceneLayer {
            clip_index: 0,
            clip_bounds: viewport,
            opacity: 1.0,
            blur: 0.0,
            filter: FilterMatrix::IDENTITY,
            blend: BlendMode::Normal,
            backdrop: None,
            mask: None,
            items: Vec::new(),
            content_bounds: root.content_bounds,
            bounds: root.bounds,
        });
        scene.clips.push(viewport_clip);
        let old_layers = old.layers.len() as u32;
        let new_layer_offset = 1 + old_layers;
        let old_clips = old.clips.len() as u32;
        let old_path_len = old.path_edges.len() as u32;
        let old_instance_len = old.instances.len() as u32;
        let old_batch_len = old.batches.len() as u32;
        let old_gradient_len = old.gradients.len() as u32;
        scene.path_edges.extend_from_slice(&old.path_edges);
        scene.clips.extend_from_slice(&old.clips[1..]);
        scene.gradients.extend_from_slice(&old.gradients);
        scene.gradient_stops.extend_from_slice(&old.gradient_stops);
        scene.instances.extend_from_slice(&old.instances);
        scene.batches.extend_from_slice(&old.batches);
        for (index, layer) in old.layers.iter().enumerate() {
            let mut layer = layer.clone();
            if index == 0 {
                layer.opacity *= 1.0 - progress;
            }
            layer.items = layer
                .items
                .into_iter()
                .map(|item| match item {
                    LayerItem::Draw(batch) => LayerItem::Draw(batch),
                    LayerItem::Layer(child) => LayerItem::Layer(1 + child),
                })
                .collect();
            scene.layers.push(layer);
        }
        let new_clip_map =
            |index: u32| -> u32 { if index == 0 { 0 } else { old_clips + index - 1 } };
        scene.path_edges.extend_from_slice(&new.path_edges);
        for clip in new.clips.iter().skip(1) {
            let mut clip = *clip;
            if clip.parent != u32::MAX {
                clip.parent = new_clip_map(clip.parent);
            }
            if clip.path_count > 0 {
                clip.path_first += old_path_len;
            }
            scene.clips.push(clip);
        }
        let new_stop_offset = scene.gradient_stops.len() as u32;
        for gradient in &new.gradients {
            let mut gradient = *gradient;
            gradient.first_stop += new_stop_offset;
            scene.gradients.push(gradient);
        }
        scene.gradient_stops.extend_from_slice(&new.gradient_stops);
        let new_gradient_offset = old_gradient_len;
        let new_batch_offset = old_batch_len;
        let batch_base = old_instance_len;
        for instance in &new.instances {
            let mut instance = *instance;
            instance.clip_index = new_clip_map(instance.clip_index);
            if instance.gradient > 0 {
                instance.gradient += new_gradient_offset;
            }
            if instance.border_gradient > 0 {
                instance.border_gradient += new_gradient_offset;
            }
            if instance.path_count > 0 {
                instance.path_first += old_path_len;
            }
            scene.instances.push(instance);
        }
        for batch in &new.batches {
            let mut batch = *batch;
            batch.first += batch_base;
            scene.batches.push(batch);
        }
        for (index, layer) in new.layers.iter().enumerate() {
            let mut layer = layer.clone();
            layer.clip_index = new_clip_map(layer.clip_index);
            if index == 0 {
                layer.opacity *= progress;
            }
            layer.items = layer
                .items
                .into_iter()
                .map(|item| match item {
                    LayerItem::Draw(batch) => LayerItem::Draw(batch + new_batch_offset),
                    LayerItem::Layer(child) => LayerItem::Layer(new_layer_offset + child),
                })
                .collect();
            scene.layers.push(layer);
        }
        scene.markers = new.markers.clone();
        scene.image_names = old.image_names.union(&new.image_names).cloned().collect();
        scene.layers[0].items.push(LayerItem::Layer(1));
        scene.layers[0]
            .items
            .push(LayerItem::Layer(new_layer_offset));
        scene.finalize_bounds(viewport);
        scene
    }

    pub fn is_empty(&self) -> bool {
        self.instances.is_empty()
    }

    pub fn clear(&mut self) {
        self.instances.clear();
        self.clips.clear();
        self.gradients.clear();
        self.gradient_stops.clear();
        self.path_edges.clear();
        self.layers.clear();
        self.batches.clear();
        self.markers.clear();
        self.image_names.clear();
    }

    pub fn finalize_bounds(&mut self, viewport: Rect) {
        let count = self.layers.len();
        for index in (0..count).rev() {
            let layer = &self.layers[index];
            let clip = layer
                .clip_bounds
                .intersection(viewport)
                .unwrap_or(Rect::ZERO);
            let mut bounds = Rect::ZERO;
            for item in &layer.items {
                match *item {
                    LayerItem::Draw(batch) => {
                        let batch = self.batches[batch as usize];
                        let start = batch.first as usize;
                        let end = start + batch.count as usize;
                        for instance in &self.instances[start..end] {
                            let rect = Rect::new(
                                instance.bounds[0],
                                instance.bounds[1],
                                instance.bounds[2],
                                instance.bounds[3],
                            );
                            let clip_rect = Rect::new(
                                instance.clip[0],
                                instance.clip[1],
                                instance.clip[2],
                                instance.clip[3],
                            );
                            if let Some(visible) = rect.intersection(clip_rect) {
                                bounds = union_rect(bounds, visible);
                            }
                        }
                    }
                    LayerItem::Layer(child) => {
                        bounds = union_rect(bounds, self.layers[child as usize].bounds);
                    }
                }
            }
            let content = bounds.intersection(clip).unwrap_or(Rect::ZERO);
            let mut effect = content;
            if layer.blur > 0.0 && !content.is_empty() {
                let padding = (layer.blur * 3.0).ceil();
                let expanded = Rect::new(
                    content.origin.x - padding,
                    content.origin.y - padding,
                    content.size.width + padding * 2.0,
                    content.size.height + padding * 2.0,
                );
                effect = expanded.intersection(clip).unwrap_or(Rect::ZERO);
            }
            if let Some(backdrop) = layer.backdrop {
                let shape = backdrop.bounds.intersection(clip).unwrap_or(Rect::ZERO);
                if !shape.is_empty() {
                    effect = union_rect(effect, shape);
                }
            }
            let (content_bounds, bounds) = if index == 0 {
                (viewport, viewport)
            } else {
                (content, effect)
            };
            let layer = &mut self.layers[index];
            layer.content_bounds = content_bounds;
            layer.bounds = bounds;
        }
    }

    fn push(&mut self, layer: usize, instance: Instance) {
        let index = self.instances.len() as u32;
        self.instances.push(instance);
        let items = &mut self.layers[layer].items;
        if let Some(LayerItem::Draw(batch_index)) = items.last_mut() {
            let batch = &mut self.batches[*batch_index as usize];
            if batch.first + batch.count == index {
                batch.count += 1;
                return;
            }
        }
        let batch_index = self.batches.len() as u32;
        self.batches.push(Batch {
            first: index,
            count: 1,
            pad: [0; 2],
        });
        items.push(LayerItem::Draw(batch_index));
    }
}

fn push_gradient(scene: &mut Scene, gradient: &Gradient) -> u32 {
    assert!(
        !gradient.stops.is_empty(),
        "a gradient has at least one stop"
    );
    let first_stop = scene.gradient_stops.len() as u32;
    for stop in &gradient.stops {
        scene.gradient_stops.push(GradientStopData {
            position: stop.position,
            pad: [0.0; 3],
            color: stop.color.linear_array(),
        });
    }
    let (kind, angle, center, radius) = match gradient.kind {
        GradientKind::Linear(direction) => {
            let degrees = match direction {
                GradientDirection::Horizontal => 90.0,
                GradientDirection::Vertical => 180.0,
                GradientDirection::Angle(degrees) => degrees,
            };
            (0, degrees.to_radians(), [0.5, 0.5], 0.0)
        }
        GradientKind::Radial { center, radius } => (1, 0.0, center, radius),
        GradientKind::Conic {
            center,
            start_angle,
        } => (2, start_angle.to_radians(), center, 0.0),
    };
    let index = scene.gradients.len() as u32 + 1;
    scene.gradients.push(GradientInfo {
        first_stop,
        stop_count: gradient.stops.len() as u32,
        kind,
        angle,
        center,
        radius,
        repeating: u32::from(gradient.repeating),
    });
    index
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct SearchHighlight {
    pub matches: Vec<spes_text::TextSearchMatch>,
    pub current: Option<usize>,
}

pub struct PaintInput<'a> {
    pub document: &'a Document,
    pub resolved: &'a HashMap<NodeId, ResolvedNode>,
    pub layout: &'a LayoutEngine,
    pub editors: &'a mut HashMap<NodeId, TextEditor>,
    pub rich_editors: &'a mut HashMap<NodeId, RichTextEditor>,
    pub focused: Option<NodeId>,
    pub focus_visible: bool,
    pub spell: &'a HashMap<NodeId, Vec<SpellingIssue>>,
    pub search: &'a HashMap<NodeId, SearchHighlight>,
    pub text: &'a mut TextEngine,
    pub atlas: &'a mut GlyphAtlas,
    pub images: &'a mut ImageStore,
    pub image_atlas: &'a mut ImageAtlas,
    pub image_frames: &'a HashMap<String, u32>,
    pub color_scheme: ColorScheme,
    pub scale: f32,
    pub viewport: Size,
}

#[derive(Clone, Copy, Debug, PartialEq)]
struct ClipState {
    bounds: Rect,
    index: u32,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum ClipRef {
    Incoming,
    Local(u32),
}

#[derive(Clone, Copy, Debug, PartialEq)]
enum ClipParent {
    Root,
    Incoming,
    Local(u32),
}

#[derive(Clone, Debug, PartialEq)]
struct LocalClip {
    rect: Rect,
    radii: Corners,
    corner_shape: [f32; 4],
    parent: ClipParent,
    pass_through: bool,
    transformed: bool,
    path: Option<Rc<Vec<PathEdge>>>,
    path_kind: u32,
}

#[derive(Clone, Copy, Debug, PartialEq)]
struct LayerProps {
    opacity: f32,
    blur: f32,
    filter: FilterMatrix,
    blend: BlendMode,
    backdrop_blur: f32,
    backdrop_filter: FilterMatrix,
}

#[derive(Clone)]
struct DrawOp {
    instance: Instance,
    gradient: Option<Gradient>,
    border_gradient: Option<Gradient>,
    path: Option<Rc<Vec<PathEdge>>>,
}

struct PreparedNode {
    fragment: Rc<NodeFragment>,
    layer: usize,
    layer_parent: Option<usize>,
    body_clip: ClipState,
    content_clip: ClipState,
    transform: Transform,
    focus_ring: Option<DrawOp>,
    hidden: bool,
}

#[derive(Clone, Debug, PartialEq)]
struct ImageRef {
    name: String,
    target: Option<Size>,
    frame: u32,
}

struct NodeFragment {
    rect: Rect,
    radii: Corners,
    corner_shape: [f32; 4],
    scroll_offset: Point,
    scroll_range: Size,
    is_editor: bool,
    editor_revision: u64,
    layered: bool,
    layer: LayerProps,
    clips: Vec<LocalClip>,
    outer: Vec<DrawOp>,
    inner: Vec<DrawOp>,
    post: Vec<DrawOp>,
    body_clip: ClipRef,
    content_clip: ClipRef,
    glyph_keys: Vec<GlyphKey>,
    glyph_placement: u64,
    image_refs: Vec<ImageRef>,
    image_placement: u64,
}

#[derive(Default)]
pub struct ScenePainter {
    fragments: HashMap<NodeId, Rc<NodeFragment>>,
    dirty: HashSet<NodeId>,
    invalidate_all: bool,
}

impl ScenePainter {
    pub fn new() -> Self {
        Self::default()
    }

    pub fn invalidate(&mut self, id: NodeId) {
        self.dirty.insert(id);
    }

    pub fn invalidate_all(&mut self) {
        self.fragments.clear();
        self.dirty.clear();
        self.invalidate_all = true;
    }

    pub fn invalidate_images(&mut self) {
        let dirty: Vec<NodeId> = self
            .fragments
            .iter()
            .filter(|(_, fragment)| !fragment.image_refs.is_empty())
            .map(|(id, _)| *id)
            .collect();
        self.dirty.extend(dirty);
    }

    pub fn forget(&mut self, id: NodeId) {
        self.fragments.remove(&id);
        self.dirty.remove(&id);
    }

    pub fn paint(&mut self, input: PaintInput<'_>) -> Scene {
        let PaintInput {
            document,
            resolved,
            layout,
            editors,
            rich_editors,
            focused,
            focus_visible,
            spell,
            search,
            text,
            atlas,
            images,
            image_atlas,
            image_frames,
            color_scheme,
            scale,
            viewport,
        } = input;
        let mut dirty = std::mem::take(&mut self.dirty);
        if self.invalidate_all {
            self.invalidate_all = false;
            self.fragments.clear();
            dirty.clear();
        }
        dirty.retain(|id| document.contains(*id));
        self.fragments.retain(|id, _| document.contains(*id));
        let assembler = Assembler {
            document,
            resolved,
            layout,
            editors,
            rich_editors,
            focused,
            focus_visible,
            spell,
            search,
            text,
            atlas,
            images,
            image_atlas,
            image_frames,
            color_scheme,
            scale,
            viewport,
            scene: Scene::new(),
            fragments: &mut self.fragments,
            dirty: &mut dirty,
        };
        let scene = assembler.paint();
        self.dirty = dirty;
        self.dirty.retain(|id| document.contains(*id));
        self.fragments.retain(|id, _| document.contains(*id));
        scene
    }
}

pub struct Painter<'a> {
    input: PaintInput<'a>,
    cache: ScenePainter,
}

impl<'a> Painter<'a> {
    pub fn new(input: PaintInput<'a>) -> Self {
        Self {
            input,
            cache: ScenePainter::new(),
        }
    }

    pub fn paint(mut self) -> Scene {
        self.cache.paint(self.input)
    }
}

struct Assembler<'a> {
    document: &'a Document,
    resolved: &'a HashMap<NodeId, ResolvedNode>,
    layout: &'a LayoutEngine,
    editors: &'a mut HashMap<NodeId, TextEditor>,
    rich_editors: &'a mut HashMap<NodeId, RichTextEditor>,
    focused: Option<NodeId>,
    focus_visible: bool,
    spell: &'a HashMap<NodeId, Vec<SpellingIssue>>,
    search: &'a HashMap<NodeId, SearchHighlight>,
    text: &'a mut TextEngine,
    atlas: &'a mut GlyphAtlas,
    images: &'a mut ImageStore,
    image_atlas: &'a mut ImageAtlas,
    image_frames: &'a HashMap<String, u32>,
    color_scheme: ColorScheme,
    scale: f32,
    viewport: Size,
    scene: Scene,
    fragments: &'a mut HashMap<NodeId, Rc<NodeFragment>>,
    dirty: &'a mut HashSet<NodeId>,
}

fn mark_fixed_ancestors(
    document: &Document,
    resolved: &HashMap<NodeId, ResolvedNode>,
    id: NodeId,
    ancestors: &mut HashSet<NodeId>,
) -> bool {
    let Some(node) = resolved.get(&id) else {
        return false;
    };
    if !node.visible || node.style.display == Display::None {
        return false;
    }
    let mut has_fixed_descendant = false;
    for child in document.node(id).children() {
        has_fixed_descendant |= mark_fixed_ancestors(document, resolved, *child, ancestors);
    }
    if has_fixed_descendant {
        ancestors.insert(id);
    }
    node.style.position == Position::Fixed || has_fixed_descendant
}

impl Assembler<'_> {
    fn spelling_rects_for(&mut self, id: NodeId, resolved: &ResolvedNode, rect: Rect) -> Vec<Rect> {
        let Some(issues) = self.spell.get(&id) else {
            return Vec::new();
        };
        if issues.is_empty() {
            return Vec::new();
        }
        let content = content_rect(rect, &resolved.style);
        if content.is_empty() {
            return Vec::new();
        }
        let width = content.size.width;
        let format = text_format(&resolved.style.text);
        let mut rects = Vec::new();
        if let Some(document) = &resolved.document {
            let display = self
                .rich_editors
                .get(&id)
                .map_or(document, RichTextEditor::document);
            let layout = layout_rich_document_with_scheme(
                self.text,
                display,
                &format,
                width,
                self.color_scheme,
            );
            for issue in issues {
                rects.extend(spes_text::rich_spelling_range_rects(
                    self.text,
                    &layout,
                    issue.start(),
                    issue.end(),
                ));
            }
        } else if let Some(editor) = self.editors.get_mut(&id) {
            let expected = resolved.text.as_deref().unwrap_or("");
            for issue in issues {
                rects.extend(editor.spelling_rects(
                    self.text,
                    expected,
                    &format,
                    width,
                    issue.start(),
                    issue.end(),
                ));
            }
        }
        rects
    }

    fn search_rects_for(
        &mut self,
        id: NodeId,
        resolved: &ResolvedNode,
        rect: Rect,
    ) -> Vec<(Rect, bool)> {
        let Some(highlight) = self.search.get(&id) else {
            return Vec::new();
        };
        if highlight.matches.is_empty() {
            return Vec::new();
        }
        let content = content_rect(rect, &resolved.style);
        if content.is_empty() {
            return Vec::new();
        }
        let width = content.size.width;
        let format = text_format(&resolved.style.text);
        let mut rects = Vec::new();
        if let Some(document) = &resolved.document {
            let display = self
                .rich_editors
                .get(&id)
                .map_or(document, RichTextEditor::document);
            let layout = layout_rich_document_with_scheme(
                self.text,
                display,
                &format,
                width,
                self.color_scheme,
            );
            for (index, matched) in highlight.matches.iter().enumerate() {
                let current = highlight.current == Some(index);
                rects.extend(
                    spes_text::rich_range_rects(self.text, &layout, matched.start(), matched.end())
                        .into_iter()
                        .map(|rect| (rect, current)),
                );
            }
        } else if let Some(editor) = self.editors.get_mut(&id) {
            let expected = resolved.text.as_deref().unwrap_or("");
            for (index, matched) in highlight.matches.iter().enumerate() {
                let current = highlight.current == Some(index);
                rects.extend(
                    editor
                        .range_rects(
                            self.text,
                            expected,
                            &format,
                            width,
                            matched.start(),
                            matched.end(),
                        )
                        .into_iter()
                        .map(|rect| (rect, current)),
                );
            }
        }
        rects
    }

    fn paint(mut self) -> Scene {
        self.atlas.begin_frame();
        self.image_atlas.begin_frame();
        self.images.begin_frame();
        let viewport = Rect::new(0.0, 0.0, self.viewport.width, self.viewport.height);
        self.scene.layers.push(SceneLayer {
            clip_index: 0,
            clip_bounds: viewport,
            opacity: 1.0,
            blur: 0.0,
            filter: FilterMatrix::IDENTITY,
            blend: BlendMode::Normal,
            backdrop: None,
            mask: None,
            items: Vec::new(),
            content_bounds: viewport,
            bounds: viewport,
        });
        self.scene.clips.push(ClipData {
            rect: viewport.as_array(),
            radii: [0.0; 4],
            inverse: [1.0, 0.0, 0.0, 1.0],
            inverse_translate: [0.0; 4],
            parent: u32::MAX,
            shape_kind: 0,
            path_first: 0,
            path_count: 0,
            corner_shape: [1.0; 4],
        });
        let root_clip = ClipState {
            bounds: viewport,
            index: 0,
        };
        let mut contains_fixed = HashSet::new();
        mark_fixed_ancestors(
            self.document,
            self.resolved,
            self.document.root(),
            &mut contains_fixed,
        );
        let mut prepared = HashMap::new();
        self.prepare_node(
            self.document.root(),
            root_clip,
            0,
            root_clip,
            &contains_fixed,
            &mut prepared,
        );
        let steps = spes_document::paint_steps(self.document, self.resolved);
        for step in steps {
            match step {
                spes_document::PaintStep::Enter(id) => {
                    let Some(prepared) = prepared.get(&id) else {
                        continue;
                    };
                    if let Some(parent) = prepared.layer_parent {
                        self.scene.layers[parent]
                            .items
                            .push(LayerItem::Layer(prepared.layer as u32));
                    }
                    if prepared.hidden {
                        continue;
                    }
                    self.emit_ops(
                        &prepared.fragment.outer,
                        prepared.layer,
                        prepared.body_clip,
                        prepared.transform,
                    );
                    self.emit_ops(
                        &prepared.fragment.inner,
                        prepared.layer,
                        prepared.content_clip,
                        prepared.transform,
                    );
                }
                spes_document::PaintStep::Exit(id) => {
                    let Some(prepared) = prepared.get(&id) else {
                        continue;
                    };
                    if prepared.hidden {
                        continue;
                    }
                    self.emit_ops(
                        &prepared.fragment.post,
                        prepared.layer,
                        prepared.body_clip,
                        prepared.transform,
                    );
                    if let Some(ring) = &prepared.focus_ring {
                        self.emit_ops(
                            std::slice::from_ref(ring),
                            prepared.layer,
                            prepared.body_clip,
                            prepared.transform,
                        );
                    }
                }
            }
        }
        self.scene.finalize_bounds(viewport);
        self.scene
    }

    fn touch_fragment(&mut self, fragment: &NodeFragment) -> bool {
        if !fragment.glyph_keys.is_empty() && fragment.glyph_placement != self.atlas.placement() {
            return false;
        }
        if !fragment.image_refs.is_empty()
            && fragment.image_placement != self.image_atlas.placement()
        {
            return false;
        }
        for key in &fragment.glyph_keys {
            if !self.atlas.touch(key) {
                return false;
            }
        }
        for image in &fragment.image_refs {
            let frame = self.image_frames.get(&image.name).copied().unwrap_or(0);
            if image.frame != frame {
                return false;
            }
            if !self
                .image_atlas
                .touch_at(self.images, &image.name, image.target, frame)
            {
                return false;
            }
        }
        true
    }

    fn prepare_node(
        &mut self,
        id: NodeId,
        incoming_clip: ClipState,
        parent_layer: usize,
        root_clip: ClipState,
        contains_fixed: &HashSet<NodeId>,
        prepared: &mut HashMap<NodeId, PreparedNode>,
    ) {
        let resolved_node = self
            .resolved
            .get(&id)
            .unwrap_or_else(|| panic!("node {id:?} is resolved"));
        if !resolved_node.visible || resolved_node.style.display == Display::None {
            return;
        }
        let fixed = resolved_node.style.position == Position::Fixed;
        let clip = if fixed { root_clip } else { incoming_clip };
        let rect = *self
            .layout
            .rect(id)
            .expect("every visible node has a layout rect");
        let transform = self.layout.transform(id);
        let subtree_bounds = *self
            .layout
            .subtree_bounds(id)
            .expect("every node has subtree bounds");
        if subtree_bounds.intersection(clip.bounds).is_none() && !contains_fixed.contains(&id) {
            return;
        }
        let node = self.document.node(id);
        let is_rich_editor = resolved_node.document.is_some()
            && self.focused == Some(id)
            && self.rich_editors.contains_key(&id);
        let is_editor = (node.role().is_text_input()
            && resolved_node.document.is_none()
            && self.focused == Some(id)
            && self.editors.contains_key(&id))
            || is_rich_editor;
        let editor_revision = if is_rich_editor {
            self.rich_editors
                .get(&id)
                .expect("the focused rich editor exists")
                .revision()
        } else if is_editor {
            self.editors
                .get(&id)
                .expect("the focused editor exists")
                .revision()
        } else {
            0
        };
        let scroll_offset = self.layout.scroll_offset(id);
        let scroll_range = self.layout.scroll_range(id);
        let spell_rects = self.spelling_rects_for(id, resolved_node, rect);
        let search_rects = self.search_rects_for(id, resolved_node, rect);
        let dirty = self.dirty.remove(&id);
        let cached = if dirty {
            None
        } else {
            self.fragments.get(&id).cloned()
        };
        let reusable = cached.and_then(|fragment| {
            if fragment.rect != rect
                || fragment.scroll_offset != scroll_offset
                || fragment.scroll_range != scroll_range
                || fragment.is_editor != is_editor
                || fragment.editor_revision != editor_revision
            {
                return None;
            }
            self.touch_fragment(&fragment).then_some(fragment)
        });
        let fragment = match reusable {
            Some(fragment) => fragment,
            None => {
                let editor = if is_editor && !is_rich_editor {
                    self.editors.get_mut(&id)
                } else {
                    None
                };
                let rich_editor = if is_rich_editor {
                    self.rich_editors.get_mut(&id)
                } else {
                    None
                };
                let resolved = self
                    .resolved
                    .get(&id)
                    .unwrap_or_else(|| panic!("node {id:?} is resolved"));
                let fragment = Rc::new(build_fragment(FragmentBuildInput {
                    document: self.document,
                    node_id: id,
                    resolved,
                    rect,
                    scroll_offset,
                    scroll_range,
                    viewport: self.viewport,
                    scale: self.scale,
                    editor,
                    rich_editor,
                    spell_rects,
                    search_rects,
                    text: self.text,
                    atlas: self.atlas,
                    images: self.images,
                    image_atlas: self.image_atlas,
                    image_frames: self.image_frames,
                    color_scheme: self.color_scheme,
                }));
                self.fragments.insert(id, Rc::clone(&fragment));
                fragment
            }
        };
        for image in &fragment.image_refs {
            self.scene.image_names.insert(image.name.clone());
        }
        let hidden = !resolved_node.is_shown();
        let layer_base = if fixed { 0 } else { parent_layer };
        let mut active_layer = layer_base;
        let mut layer_parent = None;
        let mask_style = self
            .resolved
            .get(&id)
            .map(|resolved| (resolved.style.mask.clone(), resolved.style.mask_mode));
        let mask = mask_style.and_then(|(gradient, mode)| {
            if hidden {
                return None;
            }
            gradient.map(|gradient| MaskLayer {
                gradient: push_gradient(&mut self.scene, &gradient),
                mode,
                rect,
                transform,
            })
        });
        if fragment.layered {
            let layer_index = self.scene.layers.len() as u32;
            let props = fragment.layer;
            let backdrop = (!hidden
                && (props.backdrop_blur > 0.0 || !props.backdrop_filter.is_identity()))
            .then_some(Backdrop {
                blur: props.backdrop_blur,
                filter: props.backdrop_filter,
                shape: rect,
                radii: fragment.radii,
                corner_shape: fragment.corner_shape,
                transform,
                bounds: transform.bounds(rect),
            });
            self.scene.layers.push(SceneLayer {
                clip_index: clip.index,
                clip_bounds: clip.bounds,
                opacity: props.opacity,
                blur: props.blur,
                filter: props.filter,
                blend: props.blend,
                backdrop,
                mask,
                items: Vec::new(),
                content_bounds: Rect::ZERO,
                bounds: Rect::ZERO,
            });
            layer_parent = Some(layer_base);
            active_layer = layer_index as usize;
        }
        let mut local_clips: Vec<(u32, Rect)> = Vec::with_capacity(fragment.clips.len());
        for local in &fragment.clips {
            let parent = match local.parent {
                ClipParent::Root => u32::MAX,
                ClipParent::Incoming => clip.index,
                ClipParent::Local(index) => local_clips[index as usize].0,
            };
            let clip_transform = if local.transformed {
                transform
            } else {
                Transform::IDENTITY
            };
            let clip_inverse = clip_transform.inverse();
            let index = self.scene.clips.len() as u32;
            let (shape_kind, path_first, path_count) = match &local.path {
                Some(path) => {
                    let first = self.scene.path_edges.len() as u32;
                    self.scene.path_edges.extend_from_slice(path);
                    (local.path_kind, first, path.len() as u32)
                }
                None => (0, 0, 0),
            };
            self.scene.clips.push(ClipData {
                rect: local.rect.as_array(),
                radii: local.radii.as_array(),
                inverse: linear(clip_inverse),
                inverse_translate: offset(clip_inverse),
                parent,
                shape_kind,
                path_first,
                path_count,
                corner_shape: local.corner_shape,
            });
            let bounds = if local.pass_through {
                clip.bounds
            } else {
                clip.bounds
                    .intersection(clip_transform.bounds(local.rect))
                    .unwrap_or(Rect::ZERO)
            };
            local_clips.push((index, bounds));
        }
        let resolve = |reference: ClipRef| -> ClipState {
            match reference {
                ClipRef::Incoming => clip,
                ClipRef::Local(index) => {
                    let (index, bounds) = local_clips[index as usize];
                    ClipState { bounds, index }
                }
            }
        };
        let body_clip = resolve(fragment.body_clip);
        let content_clip = resolve(fragment.content_clip);
        let mut focus_ring = None;
        if self.focus_visible && self.focused == Some(id) && !hidden {
            let style = &self
                .resolved
                .get(&id)
                .unwrap_or_else(|| panic!("node {id:?} is resolved"))
                .style;
            let width = style.focus_ring_width;
            if width > 0.0 && !rect.is_empty() {
                let offset = style.focus_ring_offset;
                let ring = Rect::new(
                    rect.origin.x - offset,
                    rect.origin.y - offset,
                    rect.size.width + offset * 2.0,
                    rect.size.height + offset * 2.0,
                );
                if !ring.is_empty() {
                    let radii = Corners {
                        top_left: (style.radius.top_left + offset).max(0.0),
                        top_right: (style.radius.top_right + offset).max(0.0),
                        bottom_right: (style.radius.bottom_right + offset).max(0.0),
                        bottom_left: (style.radius.bottom_left + offset).max(0.0),
                    };
                    focus_ring = Some(DrawOp {
                        instance: Instance {
                            rect: ring.as_array(),
                            shape: ring.as_array(),
                            clip: [0.0; 4],
                            radii: radii.as_array(),
                            color: [0.0; 4],
                            border_top: style.focus_ring_color.linear_array(),
                            border_right: style.focus_ring_color.linear_array(),
                            border_bottom: style.focus_ring_color.linear_array(),
                            border_left: style.focus_ring_color.linear_array(),
                            uv: [0.0; 4],
                            params: [0.0; 4],
                            border_widths: [width; 4],
                            kind: KIND_RECT,
                            gradient: 0,
                            flags: 0,
                            clip_index: 0,
                            page: 0,
                            border_styles: 0,
                            path_first: 0,
                            path_count: 0,
                            border_gradient: 0,
                            pad: [0; 3],
                            corner_shape: style.corner_shape.as_values(),
                            bounds: [0.0; 4],
                            transform: [1.0, 0.0, 0.0, 1.0],
                            translate: [0.0; 4],
                            inverse: [1.0, 0.0, 0.0, 1.0],
                            inverse_translate: [0.0; 4],
                        },
                        gradient: None,
                        border_gradient: None,
                        path: None,
                    });
                }
            }
        }
        prepared.insert(
            id,
            PreparedNode {
                fragment,
                layer: active_layer,
                layer_parent,
                body_clip,
                content_clip,
                transform,
                focus_ring,
                hidden: resolved_node.style.visibility != Visibility::Visible,
            },
        );
        let children = self.document.node(id).children().to_vec();
        for child in children {
            self.prepare_node(
                child,
                content_clip,
                active_layer,
                root_clip,
                contains_fixed,
                prepared,
            );
        }
    }

    fn emit_ops(&mut self, ops: &[DrawOp], layer: usize, clip: ClipState, transform: Transform) {
        let inverse = transform.inverse();
        for op in ops {
            let local = Rect::new(
                op.instance.rect[0],
                op.instance.rect[1],
                op.instance.rect[2],
                op.instance.rect[3],
            );
            let bounds = transform.bounds(local);
            if bounds.intersection(clip.bounds).is_none() {
                continue;
            }
            let mut instance = op.instance;
            instance.bounds = bounds.as_array();
            instance.clip = clip.bounds.as_array();
            instance.clip_index = clip.index;
            if let Some(path) = &op.path {
                instance.path_first = self.scene.path_edges.len() as u32;
                instance.path_count = path.len() as u32;
                self.scene.path_edges.extend_from_slice(path);
            } else {
                instance.path_first = 0;
                instance.path_count = 0;
            }
            instance.transform = linear(transform);
            instance.translate = offset(transform);
            instance.inverse = linear(inverse);
            instance.inverse_translate = offset(inverse);
            if let Some(gradient) = &op.gradient {
                instance.gradient = push_gradient(&mut self.scene, gradient);
            }
            if let Some(gradient) = &op.border_gradient {
                instance.border_gradient = push_gradient(&mut self.scene, gradient);
            }
            self.scene.push(layer, instance);
        }
    }
}

fn linear(transform: Transform) -> [f32; 4] {
    [transform.m11, transform.m12, transform.m21, transform.m22]
}

fn path_edges(path: &PathData, origin: Point, tolerance: f32) -> Vec<PathEdge> {
    path.edges(tolerance)
        .into_iter()
        .map(|[x0, y0, x1, y1]| PathEdge {
            a: [origin.x + x0, origin.y + y0],
            b: [origin.x + x1, origin.y + y1],
        })
        .collect()
}

fn stroke_pattern(style: BorderStyle) -> PathStroke {
    match style {
        BorderStyle::Solid => PathStroke::Solid,
        BorderStyle::Dashed => PathStroke::Dashed,
        BorderStyle::Dotted => PathStroke::Dotted,
    }
}

fn text_overflow(overflow: TextOverflow) -> spes_text::TextOverflow {
    match overflow {
        TextOverflow::Clip => spes_text::TextOverflow::Clip,
        TextOverflow::Ellipsis => spes_text::TextOverflow::Ellipsis,
    }
}

fn offset(transform: Transform) -> [f32; 4] {
    [transform.tx, transform.ty, 0.0, 0.0]
}

struct FragmentBuildInput<'a> {
    document: &'a Document,
    node_id: NodeId,
    resolved: &'a ResolvedNode,
    rect: Rect,
    scroll_offset: Point,
    scroll_range: Size,
    viewport: Size,
    scale: f32,
    editor: Option<&'a mut TextEditor>,
    rich_editor: Option<&'a mut RichTextEditor>,
    spell_rects: Vec<Rect>,
    search_rects: Vec<(Rect, bool)>,
    text: &'a mut TextEngine,
    atlas: &'a mut GlyphAtlas,
    images: &'a mut ImageStore,
    image_atlas: &'a mut ImageAtlas,
    image_frames: &'a HashMap<String, u32>,
    color_scheme: ColorScheme,
}

fn build_fragment(input: FragmentBuildInput<'_>) -> NodeFragment {
    let FragmentBuildInput {
        document,
        node_id,
        resolved,
        rect,
        scroll_offset,
        scroll_range,
        viewport,
        scale,
        editor,
        rich_editor,
        spell_rects,
        search_rects,
        text,
        atlas,
        images,
        image_atlas,
        image_frames,
        color_scheme,
    } = input;
    let node = document.node(node_id);
    let style = &resolved.style;
    let has_editor = editor.is_some() || rich_editor.is_some();
    let opacity = style.opacity.clamp(0.0, 1.0);
    let blur = style.blur;
    let backdrop_blur = style.backdrop_blur;
    let filter = style.filter;
    let backdrop_filter = style.backdrop_filter;
    let blend = style.blend_mode;
    let layered = opacity < 1.0
        || blur > 0.0
        || backdrop_blur > 0.0
        || !filter.is_identity()
        || !backdrop_filter.is_identity()
        || blend != BlendMode::Normal
        || style.mask.is_some();
    let clipped = matches!(style.overflow, Overflow::Hidden | Overflow::Scroll) || has_editor;
    let content = rect.inset(style.border_width);
    let viewport_rect = Rect::new(0.0, 0.0, viewport.width, viewport.height);
    let tolerance = (0.1 / scale).clamp(0.02, 0.25);
    let clip_path = style.resolved_clip_path(rect).map(|path| {
        let bounds = path.bounds();
        let world = Rect::new(
            rect.origin.x + bounds.origin.x,
            rect.origin.y + bounds.origin.y,
            bounds.size.width,
            bounds.size.height,
        );
        let path_kind = match path.fill_rule() {
            FillRule::NonZero => 1,
            FillRule::EvenOdd => 2,
        };
        (
            world,
            Rc::new(path_edges(&path, rect.origin, tolerance)),
            path_kind,
        )
    });
    let mut clips = Vec::new();
    let mut body_base = ClipRef::Incoming;
    if layered {
        clips.push(LocalClip {
            rect: viewport_rect,
            radii: Corners::ZERO,
            corner_shape: [1.0; 4],
            parent: ClipParent::Root,
            pass_through: true,
            transformed: false,
            path: None,
            path_kind: 0,
        });
        body_base = ClipRef::Local(0);
    }
    if let Some((bounds, edges, path_kind)) = clip_path {
        let parent = match body_base {
            ClipRef::Local(index) => ClipParent::Local(index),
            ClipRef::Incoming => ClipParent::Incoming,
        };
        let index = clips.len() as u32;
        clips.push(LocalClip {
            rect: bounds,
            radii: Corners::ZERO,
            corner_shape: [1.0; 4],
            parent,
            pass_through: false,
            transformed: true,
            path: Some(edges),
            path_kind,
        });
        body_base = ClipRef::Local(index);
    }
    let body_clip = body_base;
    let content_clip = if clipped {
        let parent = match body_clip {
            ClipRef::Local(index) => ClipParent::Local(index),
            ClipRef::Incoming => ClipParent::Incoming,
        };
        let index = clips.len() as u32;
        clips.push(LocalClip {
            rect: content,
            radii: style.clip_radius(),
            corner_shape: style.corner_shape.as_values(),
            parent,
            pass_through: false,
            transformed: true,
            path: None,
            path_kind: 0,
        });
        ClipRef::Local(index)
    } else {
        body_clip
    };
    let mut builder = FragmentBuilder {
        text,
        atlas,
        images,
        image_atlas,
        image_frames,
        color_scheme,
        scale,
        outer: Vec::new(),
        inner: Vec::new(),
        post: Vec::new(),
        glyph_keys: Vec::new(),
        image_refs: Vec::new(),
    };
    let has_border = style.border_width.top > 0.0
        || style.border_width.right > 0.0
        || style.border_width.bottom > 0.0
        || style.border_width.left > 0.0;
    if let Some(path) = &style.path {
        assert!(
            style.shadows.is_empty(),
            "an SVG path shape does not combine box_shadow"
        );
        let shape_bounds = style.shape_rect(rect);
        if !shape_bounds.is_empty() {
            let fill_edges = Rc::new(path_edges(path, rect.origin, tolerance));
            for layer in style.background.layers().iter().rev() {
                match layer {
                    BackgroundLayer::Solid(color) => {
                        builder.emit_path(
                            rect,
                            Rc::clone(&fill_edges),
                            path.fill_rule(),
                            *color,
                            None,
                            shape_bounds,
                        );
                    }
                    BackgroundLayer::Gradient(gradient) => {
                        builder.emit_path(
                            rect,
                            Rc::clone(&fill_edges),
                            path.fill_rule(),
                            gradient.stops[0].color,
                            Some(gradient.clone()),
                            shape_bounds,
                        );
                    }
                    BackgroundLayer::Image(_) => {
                        panic!("an SVG path fill is a solid or gradient background");
                    }
                }
            }
            if has_border {
                assert!(
                    style.border_width == Edges::all(style.border_width.top),
                    "an SVG path stroke uses a uniform border_width"
                );
                assert!(
                    style.border_color == BorderColors::all(style.border_color.top),
                    "an SVG path stroke uses a uniform border_color"
                );
                assert!(
                    style.border_style == BorderStyles::all(style.border_style.top),
                    "an SVG path stroke uses a uniform border_style"
                );
                let width = style.border_width.top;
                let color = style.border_color.top;
                if width > 0.0 && (color.a > 0.0 || style.border_gradient.is_some()) {
                    let first = style
                        .border_gradient
                        .as_ref()
                        .map_or(color, |gradient| gradient.stops[0].color);
                    let outline = path.stroke(width, stroke_pattern(style.border_style.top));
                    let bounds = outline.bounds();
                    let world = Rect::new(
                        rect.origin.x + bounds.origin.x,
                        rect.origin.y + bounds.origin.y,
                        bounds.size.width,
                        bounds.size.height,
                    );
                    let edges = Rc::new(path_edges(&outline, rect.origin, tolerance));
                    builder.emit_path(
                        rect,
                        edges,
                        FillRule::NonZero,
                        first,
                        style.border_gradient.clone(),
                        world,
                    );
                }
            }
        }
    } else if !rect.is_empty() {
        for shadow in &style.shadows {
            if !shadow.inset {
                builder.emit_shadow(rect, style, shadow);
            }
        }
        let layers = style.background.layers();
        if layers.len() <= 1 {
            match layers.first() {
                None => {
                    if has_border {
                        builder.emit_rect(
                            rect,
                            style,
                            None,
                            None,
                            style.border_gradient.clone(),
                            true,
                        );
                    }
                }
                Some(BackgroundLayer::Solid(color)) => {
                    builder.emit_rect(
                        rect,
                        style,
                        Some(*color),
                        None,
                        style.border_gradient.clone(),
                        true,
                    );
                }
                Some(BackgroundLayer::Gradient(gradient)) => {
                    let first = gradient.stops[0].color;
                    builder.emit_rect(
                        rect,
                        style,
                        Some(first),
                        Some(gradient.clone()),
                        style.border_gradient.clone(),
                        true,
                    );
                }
                Some(BackgroundLayer::Image(image)) => {
                    builder.paint_image(rect, style, image);
                    if has_border {
                        builder.emit_rect(
                            rect,
                            style,
                            None,
                            None,
                            style.border_gradient.clone(),
                            true,
                        );
                    }
                }
            }
        } else {
            for layer in layers.iter().rev() {
                match layer {
                    BackgroundLayer::Solid(color) => {
                        builder.emit_rect(rect, style, Some(*color), None, None, false);
                    }
                    BackgroundLayer::Gradient(gradient) => {
                        let first = gradient.stops[0].color;
                        builder.emit_rect(
                            rect,
                            style,
                            Some(first),
                            Some(gradient.clone()),
                            None,
                            false,
                        );
                    }
                    BackgroundLayer::Image(image) => builder.paint_image(rect, style, image),
                }
            }
            if has_border {
                builder.emit_rect(rect, style, None, None, style.border_gradient.clone(), true);
            }
        }
        for shadow in &style.shadows {
            if shadow.inset {
                builder.emit_inset_shadow(rect, style, shadow);
            }
        }
    }
    let mut editor_revision = 0;
    if node.kind() == NodeKind::Text {
        let content_rect = content_rect(rect, style);
        if content_rect.is_empty() {
            editor_revision = editor
                .as_deref()
                .map_or(0, TextEditor::revision)
                .max(rich_editor.as_deref().map_or(0, RichTextEditor::revision));
        } else if let Some(document) = &resolved.document {
            let base = text_format(&style.text);
            let display = rich_editor
                .as_deref()
                .map_or(document, RichTextEditor::document);
            let scroll = rich_editor.as_deref().map_or(0.0, RichTextEditor::scroll_y);
            let layout = layout_rich_document_with_scheme(
                builder.text,
                display,
                &base,
                content_rect.size.width,
                builder.color_scheme,
            );
            let placeholder = resolved.placeholder.as_deref().unwrap_or("");
            let show_placeholder = display.plain_text().is_empty()
                && !placeholder.is_empty()
                && rich_editor
                    .as_deref()
                    .is_none_or(|editor| !editor.has_preedit());
            let (selection_rects, preedit_rects, caret, revision) =
                if let Some(editor) = rich_editor {
                    let selection = editor.selection_rects(builder.text, &layout);
                    let preedit = editor.preedit_rects(builder.text, &layout);
                    let caret = editor.caret_rect(builder.text, &layout);
                    (selection, preedit, caret, editor.revision())
                } else {
                    (Vec::new(), Vec::new(), None, 0)
                };
            editor_revision = revision;
            let mut brush = Brush {
                ops: &mut builder.inner,
                text: builder.text,
                atlas: builder.atlas,
                glyph_keys: &mut builder.glyph_keys,
                scale: builder.scale,
            };
            if show_placeholder {
                brush.text(TextDraw {
                    color: resolved
                        .style
                        .text
                        .color
                        .with_alpha(resolved.style.text.color.a * 0.5),
                    content: placeholder,
                    spans: &[],
                    style,
                    content_rect,
                });
            }
            for entry in &layout.rects {
                let rect = Rect::new(
                    content_rect.origin.x + entry.rect.origin.x,
                    content_rect.origin.y + entry.rect.origin.y - scroll,
                    entry.rect.size.width,
                    entry.rect.size.height,
                );
                if !rect.is_empty() {
                    brush.solid_rect(rect, entry.color, Corners::all(entry.radius));
                }
            }
            let color = resolved.style.text.color;
            for (highlight, current) in &search_rects {
                let highlight_color = if *current {
                    style.search_highlight_current_color
                } else {
                    style.search_highlight_color
                };
                brush.solid_rect(
                    Rect::new(
                        content_rect.origin.x + highlight.origin.x,
                        content_rect.origin.y + highlight.origin.y - scroll,
                        highlight.size.width,
                        highlight.size.height,
                    ),
                    highlight_color,
                    Corners::ZERO,
                );
            }
            let selection_color = color.with_alpha(0.25);
            for highlight in selection_rects {
                brush.solid_rect(
                    Rect::new(
                        content_rect.origin.x + highlight.origin.x,
                        content_rect.origin.y + highlight.origin.y - scroll,
                        highlight.size.width,
                        highlight.size.height,
                    ),
                    selection_color,
                    Corners::ZERO,
                );
            }
            for leaf in &layout.leaves {
                brush.shaped(
                    &leaf.shaped,
                    color,
                    Point::new(
                        content_rect.origin.x + leaf.origin.x,
                        content_rect.origin.y + leaf.origin.y - scroll,
                    ),
                );
            }
            for text in &layout.static_texts {
                brush.shaped(
                    &text.shaped,
                    color,
                    Point::new(
                        content_rect.origin.x + text.origin.x,
                        content_rect.origin.y + text.origin.y - scroll,
                    ),
                );
            }
            for underline in preedit_rects {
                brush.solid_rect(
                    Rect::new(
                        content_rect.origin.x + underline.origin.x,
                        content_rect.origin.y + underline.bottom() - 1.0 - scroll,
                        underline.size.width,
                        1.5,
                    ),
                    color,
                    Corners::ZERO,
                );
            }
            if !spell_rects.is_empty() {
                brush.proofing_underlines(
                    &spell_rects,
                    Point::new(content_rect.origin.x, content_rect.origin.y - scroll),
                );
            }
            if let Some(caret) = caret {
                brush.solid_rect(
                    Rect::new(
                        content_rect.origin.x + caret.origin.x,
                        content_rect.origin.y + caret.origin.y - scroll,
                        caret.size.width.max(1.0),
                        caret.size.height,
                    ),
                    color,
                    Corners::ZERO,
                );
            }
        } else if let Some(editor) = editor {
            let mut brush = Brush {
                ops: &mut builder.inner,
                text: builder.text,
                atlas: builder.atlas,
                glyph_keys: &mut builder.glyph_keys,
                scale: builder.scale,
            };
            editor_revision = brush.editor(EditorDraw {
                color: resolved.style.text.color,
                editor,
                expected: resolved.text.as_deref().unwrap_or(""),
                style,
                content_rect,
                placeholder: resolved.placeholder.as_deref(),
                spell_rects: &spell_rects,
                search_rects: &search_rects,
            });
        } else if let Some(content) = resolved.text.as_deref() {
            let role = document.node(node_id).role();
            let select_placeholder = role.is_select()
                && resolved
                    .select
                    .as_ref()
                    .is_some_and(|select| select.display().is_empty());
            let placeholder = resolved.placeholder.as_deref().unwrap_or("");
            let show_placeholder = select_placeholder
                || (content.is_empty() && role.is_text_input() && !placeholder.is_empty());
            let content = if show_placeholder {
                placeholder
            } else {
                content
            };
            let color = if show_placeholder {
                resolved
                    .style
                    .text
                    .color
                    .with_alpha(resolved.style.text.color.a * 0.5)
            } else {
                resolved.style.text.color
            };
            let masked;
            let (content, spans) = if show_placeholder {
                (content, &[][..])
            } else if role.is_password() {
                masked = spes_text::mask_text(content);
                (masked.as_str(), &[][..])
            } else {
                (content, resolved.spans.as_slice())
            };
            let mut brush = Brush {
                ops: &mut builder.inner,
                text: builder.text,
                atlas: builder.atlas,
                glyph_keys: &mut builder.glyph_keys,
                scale: builder.scale,
            };
            for (highlight, current) in &search_rects {
                let highlight_color = if *current {
                    style.search_highlight_current_color
                } else {
                    style.search_highlight_color
                };
                brush.solid_rect(
                    Rect::new(
                        content_rect.origin.x + highlight.origin.x,
                        content_rect.origin.y + highlight.origin.y,
                        highlight.size.width,
                        highlight.size.height,
                    ),
                    highlight_color,
                    Corners::ZERO,
                );
            }
            brush.text(TextDraw {
                color,
                content,
                spans,
                style,
                content_rect,
            });
            if !spell_rects.is_empty() {
                brush.proofing_underlines(&spell_rects, content_rect.origin);
            }
        }
    }
    if style.overflow == Overflow::Scroll && !rect.is_empty() {
        let mut brush = Brush {
            ops: &mut builder.post,
            text: builder.text,
            atlas: builder.atlas,
            glyph_keys: &mut builder.glyph_keys,
            scale: builder.scale,
        };
        paint_scrollbar(&mut brush, rect, style, scroll_offset, scroll_range);
    }
    let glyph_placement = builder.atlas.placement();
    let image_placement = builder.image_atlas.placement();
    let outer = builder.outer;
    let inner = builder.inner;
    let post = builder.post;
    let glyph_keys = builder.glyph_keys;
    let image_refs = builder.image_refs;
    NodeFragment {
        rect,
        radii: style.radius,
        corner_shape: style.corner_shape.as_values(),
        scroll_offset,
        scroll_range,
        is_editor: has_editor,
        editor_revision,
        layered,
        layer: LayerProps {
            opacity,
            blur,
            filter,
            blend,
            backdrop_blur,
            backdrop_filter,
        },
        clips,
        outer,
        inner,
        post,
        body_clip,
        content_clip,
        glyph_keys,
        glyph_placement,
        image_refs,
        image_placement,
    }
}

struct FragmentBuilder<'a> {
    text: &'a mut TextEngine,
    atlas: &'a mut GlyphAtlas,
    images: &'a mut ImageStore,
    image_atlas: &'a mut ImageAtlas,
    image_frames: &'a HashMap<String, u32>,
    color_scheme: ColorScheme,
    scale: f32,
    outer: Vec<DrawOp>,
    inner: Vec<DrawOp>,
    post: Vec<DrawOp>,
    glyph_keys: Vec<GlyphKey>,
    image_refs: Vec<ImageRef>,
}

impl FragmentBuilder<'_> {
    fn emit_path(
        &mut self,
        rect: Rect,
        edges: Rc<Vec<PathEdge>>,
        fill_rule: FillRule,
        color: Color,
        gradient: Option<Gradient>,
        bounds: Rect,
    ) {
        let padding = 2.0 / self.scale.max(0.01) + 1.0;
        let quad = Rect::new(
            bounds.origin.x - padding,
            bounds.origin.y - padding,
            bounds.size.width + padding * 2.0,
            bounds.size.height + padding * 2.0,
        );
        self.outer.push(DrawOp {
            instance: Instance {
                rect: quad.as_array(),
                shape: rect.as_array(),
                clip: [0.0; 4],
                radii: [0.0; 4],
                color: color.linear_array(),
                border_top: [0.0; 4],
                border_right: [0.0; 4],
                border_bottom: [0.0; 4],
                border_left: [0.0; 4],
                uv: [0.0; 4],
                params: [0.0; 4],
                border_widths: [0.0; 4],
                kind: KIND_PATH,
                gradient: 0,
                flags: if fill_rule == FillRule::EvenOdd {
                    FLAG_EVEN_ODD
                } else {
                    0
                },
                clip_index: 0,
                page: 0,
                border_styles: 0,
                path_first: 0,
                path_count: 0,
                border_gradient: 0,
                pad: [0; 3],
                corner_shape: [1.0; 4],
                bounds: [0.0; 4],
                transform: [1.0, 0.0, 0.0, 1.0],
                translate: [0.0; 4],
                inverse: [1.0, 0.0, 0.0, 1.0],
                inverse_translate: [0.0; 4],
            },
            gradient,
            border_gradient: None,
            path: Some(edges),
        });
    }

    fn emit_rect(
        &mut self,
        rect: Rect,
        style: &Style,
        fill: Option<Color>,
        gradient: Option<Gradient>,
        border_gradient: Option<Gradient>,
        draw_border: bool,
    ) {
        let color = fill.unwrap_or(Color::TRANSPARENT).linear_array();
        let border_widths = if draw_border {
            border_widths(style)
        } else {
            [0.0; 4]
        };
        let border_colors = if draw_border {
            [
                style.border_color.top.linear_array(),
                style.border_color.right.linear_array(),
                style.border_color.bottom.linear_array(),
                style.border_color.left.linear_array(),
            ]
        } else {
            [[0.0; 4]; 4]
        };
        let border_styles = if draw_border { border_styles(style) } else { 0 };
        let border_gradient = if draw_border { border_gradient } else { None };
        self.outer.push(DrawOp {
            instance: Instance {
                rect: rect.as_array(),
                shape: rect.as_array(),
                clip: [0.0; 4],
                radii: style.radius.as_array(),
                color,
                border_top: border_colors[0],
                border_right: border_colors[1],
                border_bottom: border_colors[2],
                border_left: border_colors[3],
                uv: [0.0; 4],
                params: [0.0; 4],
                border_widths,
                kind: KIND_RECT,
                gradient: 0,
                flags: 0,
                clip_index: 0,
                page: 0,
                border_styles,
                path_first: 0,
                path_count: 0,
                border_gradient: 0,
                pad: [0; 3],
                corner_shape: style.corner_shape.as_values(),
                bounds: [0.0; 4],
                transform: [1.0, 0.0, 0.0, 1.0],
                translate: [0.0; 4],
                inverse: [1.0, 0.0, 0.0, 1.0],
                inverse_translate: [0.0; 4],
            },
            gradient,
            border_gradient,
            path: None,
        });
    }

    fn emit_shadow(&mut self, rect: Rect, style: &Style, shadow: &BoxShadow) {
        if shadow.color.a <= 0.0 {
            return;
        }
        let spread = shadow.spread;
        let shape = Rect::new(
            rect.origin.x + shadow.x - spread,
            rect.origin.y + shadow.y - spread,
            rect.size.width + spread * 2.0,
            rect.size.height + spread * 2.0,
        );
        if shape.is_empty() {
            return;
        }
        let radii = Corners {
            top_left: (style.radius.top_left + spread).max(0.0),
            top_right: (style.radius.top_right + spread).max(0.0),
            bottom_right: (style.radius.bottom_right + spread).max(0.0),
            bottom_left: (style.radius.bottom_left + spread).max(0.0),
        };
        let padding = shadow.blur * 1.5 + 1.0;
        let quad = Rect::new(
            shape.origin.x - padding,
            shape.origin.y - padding,
            shape.size.width + padding * 2.0,
            shape.size.height + padding * 2.0,
        );
        self.outer.push(DrawOp {
            instance: Instance {
                rect: quad.as_array(),
                shape: shape.as_array(),
                clip: [0.0; 4],
                radii: radii.as_array(),
                color: shadow.color.linear_array(),
                border_top: [0.0; 4],
                border_right: [0.0; 4],
                border_bottom: [0.0; 4],
                border_left: [0.0; 4],
                uv: [0.0; 4],
                params: [shadow.blur, 0.0, 0.0, 0.0],
                border_widths: [0.0; 4],
                kind: KIND_SHADOW,
                gradient: 0,
                flags: 0,
                clip_index: 0,
                page: 0,
                border_styles: 0,
                path_first: 0,
                path_count: 0,
                border_gradient: 0,
                pad: [0; 3],
                corner_shape: style.corner_shape.as_values(),
                bounds: [0.0; 4],
                transform: [1.0, 0.0, 0.0, 1.0],
                translate: [0.0; 4],
                inverse: [1.0, 0.0, 0.0, 1.0],
                inverse_translate: [0.0; 4],
            },
            gradient: None,
            border_gradient: None,
            path: None,
        });
    }

    fn emit_inset_shadow(&mut self, rect: Rect, style: &Style, shadow: &BoxShadow) {
        if shadow.color.a <= 0.0 {
            return;
        }
        let shape = rect.inset(style.border_width);
        if shape.is_empty() {
            return;
        }
        self.outer.push(DrawOp {
            instance: Instance {
                rect: shape.as_array(),
                shape: shape.as_array(),
                clip: [0.0; 4],
                radii: style.clip_radius().as_array(),
                color: shadow.color.linear_array(),
                border_top: [0.0; 4],
                border_right: [0.0; 4],
                border_bottom: [0.0; 4],
                border_left: [0.0; 4],
                uv: [0.0; 4],
                params: [shadow.x, shadow.y, shadow.blur, shadow.spread],
                border_widths: [0.0; 4],
                kind: KIND_INSET_SHADOW,
                gradient: 0,
                flags: 0,
                clip_index: 0,
                page: 0,
                border_styles: 0,
                path_first: 0,
                path_count: 0,
                border_gradient: 0,
                pad: [0; 3],
                corner_shape: style.corner_shape.as_values(),
                bounds: [0.0; 4],
                transform: [1.0, 0.0, 0.0, 1.0],
                translate: [0.0; 4],
                inverse: [1.0, 0.0, 0.0, 1.0],
                inverse_translate: [0.0; 4],
            },
            gradient: None,
            border_gradient: None,
            path: None,
        });
    }

    fn paint_image(&mut self, rect: Rect, style: &Style, image: &ImageBackground) {
        let Some(intrinsic) = self.images.intrinsic(&image.source) else {
            assert!(
                self.images.contains(&image.source),
                "the image {:?} is registered",
                image.source
            );
            self.image_refs.push(ImageRef {
                name: image.source.clone(),
                target: None,
                frame: 0,
            });
            return;
        };
        let frame = self.image_frames.get(&image.source).copied().unwrap_or(0);
        let slice = image.slice;
        if slice.top > 0.0 || slice.right > 0.0 || slice.bottom > 0.0 || slice.left > 0.0 {
            self.paint_nine_slice(rect, style, image, intrinsic);
            return;
        }
        let (draw_rect, fractions, fitted) = match image.fit {
            ImageFit::Fill => (rect, [0.0, 0.0, 1.0, 1.0], rect.size),
            ImageFit::Contain => {
                let scale = (rect.size.width / intrinsic.size.width)
                    .min(rect.size.height / intrinsic.size.height);
                let fitted = Size::new(intrinsic.size.width * scale, intrinsic.size.height * scale);
                let draw_rect = Rect::new(
                    rect.origin.x + (rect.size.width - fitted.width) * 0.5,
                    rect.origin.y + (rect.size.height - fitted.height) * 0.5,
                    fitted.width,
                    fitted.height,
                );
                (draw_rect, [0.0, 0.0, 1.0, 1.0], fitted)
            }
            ImageFit::Cover => {
                let scale = (rect.size.width / intrinsic.size.width)
                    .max(rect.size.height / intrinsic.size.height);
                let fitted = Size::new(intrinsic.size.width * scale, intrinsic.size.height * scale);
                let u0 = ((1.0 - rect.size.width / fitted.width) * 0.5).max(0.0);
                let v0 = ((1.0 - rect.size.height / fitted.height) * 0.5).max(0.0);
                (rect, [u0, v0, 1.0 - u0, 1.0 - v0], fitted)
            }
        };
        let target = intrinsic.vector.then(|| pixel_size(fitted, self.scale));
        self.image_refs.push(ImageRef {
            name: image.source.clone(),
            target,
            frame,
        });
        let Some(tile) = self
            .image_atlas
            .image_at(self.images, &image.source, target, frame)
        else {
            return;
        };
        let uv = crop_uv(tile, fractions);
        self.push_image(
            draw_rect,
            rect,
            style.radius,
            style.corner_shape.as_values(),
            uv,
        );
    }

    fn paint_nine_slice(
        &mut self,
        rect: Rect,
        style: &Style,
        image: &ImageBackground,
        intrinsic: ImageIntrinsic,
    ) {
        let slice = image.slice;
        let target = intrinsic.vector.then(|| pixel_size(rect.size, self.scale));
        let frame = self.image_frames.get(&image.source).copied().unwrap_or(0);
        self.image_refs.push(ImageRef {
            name: image.source.clone(),
            target,
            frame,
        });
        let Some(tile) = self
            .image_atlas
            .image_at(self.images, &image.source, target, frame)
        else {
            return;
        };
        let base = if intrinsic.vector {
            rect.size
        } else {
            intrinsic.size
        };
        let base_left = slice.left / base.width;
        let base_right = slice.right / base.width;
        let base_top = slice.top / base.height;
        let base_bottom = slice.bottom / base.height;
        let horizontal = slice.left + slice.right;
        let vertical = slice.top + slice.bottom;
        let factor_x = if horizontal > rect.size.width {
            rect.size.width / horizontal
        } else {
            1.0
        };
        let factor_y = if vertical > rect.size.height {
            rect.size.height / vertical
        } else {
            1.0
        };
        let left = slice.left * factor_x;
        let right = slice.right * factor_x;
        let top = slice.top * factor_y;
        let bottom = slice.bottom * factor_y;
        let src_left = base_left * factor_x;
        let src_right = base_right * factor_x;
        let src_top = base_top * factor_y;
        let src_bottom = base_bottom * factor_y;
        let xs = [
            rect.origin.x,
            rect.origin.x + left,
            rect.right() - right,
            rect.right(),
        ];
        let ys = [
            rect.origin.y,
            rect.origin.y + top,
            rect.bottom() - bottom,
            rect.bottom(),
        ];
        let us = [0.0, src_left, 1.0 - src_right, 1.0];
        let vs = [0.0, src_top, 1.0 - src_bottom, 1.0];
        for row in 0..3 {
            for column in 0..3 {
                let piece = Rect::new(
                    xs[column],
                    ys[row],
                    xs[column + 1] - xs[column],
                    ys[row + 1] - ys[row],
                );
                if piece.is_empty() {
                    continue;
                }
                let uv = [
                    mix(tile.uv[0], tile.uv[2], us[column]),
                    mix(tile.uv[1], tile.uv[3], vs[row]),
                    mix(tile.uv[0], tile.uv[2], us[column + 1]),
                    mix(tile.uv[1], tile.uv[3], vs[row + 1]),
                ];
                self.push_image(
                    piece,
                    rect,
                    style.radius,
                    style.corner_shape.as_values(),
                    uv,
                );
            }
        }
    }

    fn push_image(
        &mut self,
        quad: Rect,
        shape: Rect,
        radii: Corners,
        corner_shape: [f32; 4],
        uv: [f32; 4],
    ) {
        self.outer.push(DrawOp {
            instance: Instance {
                rect: quad.as_array(),
                shape: shape.as_array(),
                clip: [0.0; 4],
                radii: radii.as_array(),
                color: [1.0; 4],
                border_top: [0.0; 4],
                border_right: [0.0; 4],
                border_bottom: [0.0; 4],
                border_left: [0.0; 4],
                uv,
                params: [0.0; 4],
                border_widths: [0.0; 4],
                kind: KIND_IMAGE,
                gradient: 0,
                flags: 0,
                clip_index: 0,
                page: 0,
                border_styles: 0,
                path_first: 0,
                path_count: 0,
                border_gradient: 0,
                pad: [0; 3],
                corner_shape,
                bounds: [0.0; 4],
                transform: [1.0, 0.0, 0.0, 1.0],
                translate: [0.0; 4],
                inverse: [1.0, 0.0, 0.0, 1.0],
                inverse_translate: [0.0; 4],
            },
            gradient: None,
            border_gradient: None,
            path: None,
        });
    }
}

fn border_widths(style: &Style) -> [f32; 4] {
    [
        style.border_width.top,
        style.border_width.right,
        style.border_width.bottom,
        style.border_width.left,
    ]
}

fn border_style_code(style: BorderStyle) -> u32 {
    match style {
        BorderStyle::Solid => 0,
        BorderStyle::Dashed => 1,
        BorderStyle::Dotted => 2,
    }
}

fn border_styles(style: &Style) -> u32 {
    let styles: BorderStyles = style.border_style;
    border_style_code(styles.top)
        | (border_style_code(styles.right) << 2)
        | (border_style_code(styles.bottom) << 4)
        | (border_style_code(styles.left) << 6)
}

struct Brush<'a> {
    ops: &'a mut Vec<DrawOp>,
    text: &'a mut TextEngine,
    atlas: &'a mut GlyphAtlas,
    glyph_keys: &'a mut Vec<GlyphKey>,
    scale: f32,
}

struct TextDraw<'a> {
    color: Color,
    content: &'a str,
    spans: &'a [ResolvedSpan],
    style: &'a Style,
    content_rect: Rect,
}

struct EditorDraw<'a> {
    color: Color,
    editor: &'a mut TextEditor,
    expected: &'a str,
    style: &'a Style,
    content_rect: Rect,
    placeholder: Option<&'a str>,
    spell_rects: &'a [Rect],
    search_rects: &'a [(Rect, bool)],
}

impl Brush<'_> {
    fn shaped(&mut self, shaped: &ShapedText, fallback: Color, origin: Point) {
        for glyph in &shaped.glyphs {
            self.glyph(glyph, fallback, origin);
        }
        for decoration in &shaped.decorations {
            let color = decoration.color.unwrap_or(fallback);
            self.decoration(decoration, color, origin);
        }
    }

    fn text(&mut self, draw: TextDraw<'_>) {
        if draw.content.is_empty() {
            return;
        }
        if draw.content_rect.is_empty() {
            return;
        }
        if draw.spans.is_empty() {
            let format = text_format(&draw.style.text);
            let shaped = self.text.shape_limited(
                draw.content,
                &format,
                Some(draw.content_rect.size.width),
                draw.style.text.max_lines,
                text_overflow(draw.style.text.overflow),
            );
            for glyph in &shaped.glyphs {
                self.glyph(glyph, draw.color, draw.content_rect.origin);
            }
            for decoration in &shaped.decorations {
                let color = decoration.color.unwrap_or(draw.color);
                self.decoration(decoration, color, draw.content_rect.origin);
            }
            return;
        }
        let formats: Vec<TextFormat> = draw
            .spans
            .iter()
            .map(|span| text_format_with_patch(&draw.style.text, &span.style))
            .collect();
        let runs: Vec<(&str, &TextFormat)> = draw
            .spans
            .iter()
            .zip(formats.iter())
            .map(|(span, format)| (span.text.as_str(), format))
            .collect();
        let shaped = self.text.shape_spans_limited(
            &runs,
            Some(draw.content_rect.size.width),
            draw.style.text.max_lines,
            text_overflow(draw.style.text.overflow),
        );
        for glyph in &shaped.glyphs {
            self.glyph(glyph, draw.color, draw.content_rect.origin);
        }
        for decoration in &shaped.decorations {
            let color = decoration.color.unwrap_or(draw.color);
            self.decoration(decoration, color, draw.content_rect.origin);
        }
    }

    fn proofing_underlines(&mut self, rects: &[Rect], origin: Point) {
        let color = Color::from_rgba8(224, 64, 64, 255);
        for rect in rects {
            let start = origin.x + rect.origin.x;
            let end = start + rect.size.width;
            let bottom = origin.y + rect.bottom() - 2.0;
            let mut x = start;
            let mut phase = false;
            while x < end {
                let width = (end - x).min(2.0);
                let y = if phase { bottom - 1.0 } else { bottom };
                self.solid_rect(Rect::new(x, y, width, 1.0), color, Corners::ZERO);
                x += 3.0;
                phase = !phase;
            }
        }
    }

    fn decoration(
        &mut self,
        decoration: &spes_text::ShapedDecoration,
        color: Color,
        origin: Point,
    ) {
        let rect = Rect::new(
            origin.x + decoration.rect.origin.x,
            origin.y + decoration.rect.origin.y,
            decoration.rect.size.width,
            decoration.rect.size.height,
        );
        self.solid_rect(rect, color, Corners::ZERO);
    }

    fn editor(&mut self, draw: EditorDraw<'_>) -> u64 {
        if draw.content_rect.is_empty() {
            return draw.editor.revision();
        }
        let format = text_format(&draw.style.text);
        let scroll = draw.editor.scroll_y();
        let scroll_x = draw.editor.scroll_x();
        let layout = draw.editor.layout(
            self.text,
            draw.expected,
            &format,
            Some(draw.content_rect.size.width),
        );
        let revision = draw.editor.revision();
        let selection_color = draw.color.with_alpha(draw.color.a * 0.25);
        let origin = Point::new(
            draw.content_rect.origin.x - scroll_x,
            draw.content_rect.origin.y - scroll,
        );
        if draw.editor.content().is_empty()
            && !draw.editor.has_preedit()
            && let Some(placeholder) = draw.placeholder
            && !placeholder.is_empty()
        {
            let shaped = self.text.shape_limited(
                placeholder,
                &format,
                Some(draw.content_rect.size.width),
                draw.style.text.max_lines,
                text_overflow(draw.style.text.overflow),
            );
            let color = draw.color.with_alpha(draw.color.a * 0.5);
            for glyph in &shaped.glyphs {
                self.glyph(glyph, color, draw.content_rect.origin);
            }
            for decoration in &shaped.decorations {
                self.decoration(decoration, color, draw.content_rect.origin);
            }
        }
        for (highlight, current) in draw.search_rects {
            let color = if *current {
                draw.style.search_highlight_current_color
            } else {
                draw.style.search_highlight_color
            };
            self.solid_rect(
                Rect::new(
                    draw.content_rect.origin.x + highlight.origin.x - scroll_x,
                    draw.content_rect.origin.y + highlight.origin.y - scroll,
                    highlight.size.width,
                    highlight.size.height,
                ),
                color,
                Corners::ZERO,
            );
        }
        for highlight in &layout.selection {
            self.solid_rect(
                Rect::new(
                    draw.content_rect.origin.x + highlight.origin.x - scroll_x,
                    draw.content_rect.origin.y + highlight.origin.y - scroll,
                    highlight.size.width,
                    highlight.size.height,
                ),
                selection_color,
                Corners::ZERO,
            );
        }
        for glyph in &layout.glyphs {
            self.glyph(glyph, draw.color, origin);
        }
        for decoration in &layout.decorations {
            let color = decoration.color.unwrap_or(draw.color);
            self.decoration(decoration, color, origin);
        }
        for underline in &layout.preedit {
            self.solid_rect(
                Rect::new(
                    draw.content_rect.origin.x + underline.origin.x - scroll_x,
                    draw.content_rect.origin.y + underline.bottom() - 1.0 - scroll,
                    underline.size.width,
                    1.5,
                ),
                draw.color,
                Corners::ZERO,
            );
        }
        if !draw.spell_rects.is_empty() {
            self.proofing_underlines(draw.spell_rects, origin);
        }
        if let Some(caret) = layout.caret {
            self.solid_rect(
                Rect::new(
                    draw.content_rect.origin.x + caret.origin.x - scroll_x,
                    draw.content_rect.origin.y + caret.origin.y - scroll,
                    1.0,
                    caret.size.height,
                ),
                draw.color,
                Corners::ZERO,
            );
        }
        revision
    }

    fn glyph(&mut self, glyph: &ShapedGlyph, fallback: Color, origin: Point) {
        let physical = glyph.physical(self.scale);
        self.glyph_keys.push(physical.key.clone());
        let entry = self.atlas.glyph(self.text, physical.key);
        if entry.width == 0 || entry.height == 0 {
            return;
        }
        let color = glyph.color.unwrap_or(fallback);
        let x = origin.x + (physical.x + entry.left as f32) / self.scale;
        let y = origin.y + (physical.y - entry.top as f32) / self.scale;
        let width = entry.width as f32 / self.scale;
        let height = entry.height as f32 / self.scale;
        let rect = [x, y, width, height];
        self.ops.push(DrawOp {
            instance: Instance {
                rect,
                shape: rect,
                clip: [0.0; 4],
                radii: [0.0; 4],
                color: color.linear_array(),
                border_top: [0.0; 4],
                border_right: [0.0; 4],
                border_bottom: [0.0; 4],
                border_left: [0.0; 4],
                uv: entry.uv,
                params: [0.0; 4],
                border_widths: [0.0; 4],
                kind: KIND_GLYPH,
                gradient: 0,
                flags: if entry.color { FLAG_COLOR_GLYPH } else { 0 },
                clip_index: 0,
                page: entry.page,
                border_styles: 0,
                path_first: 0,
                path_count: 0,
                border_gradient: 0,
                pad: [0; 3],
                corner_shape: [1.0; 4],
                bounds: [0.0; 4],
                transform: [1.0, 0.0, 0.0, 1.0],
                translate: [0.0; 4],
                inverse: [1.0, 0.0, 0.0, 1.0],
                inverse_translate: [0.0; 4],
            },
            gradient: None,
            border_gradient: None,
            path: None,
        });
    }

    fn solid_rect(&mut self, rect: Rect, color: Color, radius: Corners) {
        self.ops.push(DrawOp {
            instance: Instance {
                rect: rect.as_array(),
                shape: rect.as_array(),
                clip: [0.0; 4],
                radii: radius.as_array(),
                color: color.linear_array(),
                border_top: [0.0; 4],
                border_right: [0.0; 4],
                border_bottom: [0.0; 4],
                border_left: [0.0; 4],
                uv: [0.0; 4],
                params: [0.0; 4],
                border_widths: [0.0; 4],
                kind: KIND_RECT,
                gradient: 0,
                flags: 0,
                clip_index: 0,
                page: 0,
                border_styles: 0,
                path_first: 0,
                path_count: 0,
                border_gradient: 0,
                pad: [0; 3],
                corner_shape: [1.0; 4],
                bounds: [0.0; 4],
                transform: [1.0, 0.0, 0.0, 1.0],
                translate: [0.0; 4],
                inverse: [1.0, 0.0, 0.0, 1.0],
                inverse_translate: [0.0; 4],
            },
            gradient: None,
            border_gradient: None,
            path: None,
        });
    }
}

pub const SCROLLBAR_THICKNESS: f32 = 6.0;
pub const SCROLLBAR_INSET: f32 = 2.0;
pub const SCROLLBAR_MIN_THUMB: f32 = 24.0;

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct ScrollbarAxis {
    pub thumb: Rect,
    pub track: Rect,
    pub start: f32,
    pub travel: f32,
    pub range: f32,
    pub horizontal: bool,
}

impl ScrollbarAxis {
    pub fn leading(&self, point: Point) -> f32 {
        if self.horizontal { point.x } else { point.y }
    }

    pub fn offset_for_leading(&self, leading: f32) -> f32 {
        if self.travel <= 0.0 {
            0.0
        } else {
            ((leading - self.start) / self.travel).clamp(0.0, 1.0) * self.range
        }
    }
}

#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct ScrollbarGeometry {
    pub vertical: Option<ScrollbarAxis>,
    pub horizontal: Option<ScrollbarAxis>,
}

pub fn scrollbar_geometry(
    rect: Rect,
    style: &Style,
    scroll_offset: Point,
    scroll_range: Size,
) -> ScrollbarGeometry {
    let mut geometry = ScrollbarGeometry::default();
    if rect.is_empty() || (scroll_range.width <= 0.0 && scroll_range.height <= 0.0) {
        return geometry;
    }
    let track = rect.inset(style.border_width);
    let thickness = SCROLLBAR_THICKNESS
        .min(track.size.width * 0.5)
        .min(track.size.height * 0.5);
    if thickness <= 0.0 {
        return geometry;
    }
    if scroll_range.height > 0.0 && track.size.height > 0.0 {
        let track_extent = (track.size.height - SCROLLBAR_INSET * 2.0).max(0.0);
        let ratio = track.size.height / (track.size.height + scroll_range.height);
        let thumb_extent = (track_extent * ratio)
            .max(SCROLLBAR_MIN_THUMB)
            .min(track_extent);
        let travel = track_extent - thumb_extent;
        let position = (scroll_offset.y / scroll_range.height).clamp(0.0, 1.0);
        let start = track.origin.y + SCROLLBAR_INSET;
        let thumb = Rect::new(
            track.right() - thickness - SCROLLBAR_INSET,
            start + travel * position,
            thickness,
            thumb_extent,
        );
        geometry.vertical = Some(ScrollbarAxis {
            thumb,
            track: Rect::new(
                track.right() - thickness - SCROLLBAR_INSET * 2.0,
                start,
                thickness + SCROLLBAR_INSET * 2.0,
                track_extent,
            ),
            start,
            travel,
            range: scroll_range.height,
            horizontal: false,
        });
    }
    if scroll_range.width > 0.0 && track.size.width > 0.0 {
        let track_extent = (track.size.width - SCROLLBAR_INSET * 2.0).max(0.0);
        let ratio = track.size.width / (track.size.width + scroll_range.width);
        let thumb_extent = (track_extent * ratio)
            .max(SCROLLBAR_MIN_THUMB)
            .min(track_extent);
        let travel = track_extent - thumb_extent;
        let position = (scroll_offset.x / scroll_range.width).clamp(0.0, 1.0);
        let start = track.origin.x + SCROLLBAR_INSET;
        let thumb = Rect::new(
            start + travel * position,
            track.bottom() - thickness - SCROLLBAR_INSET,
            thumb_extent,
            thickness,
        );
        geometry.horizontal = Some(ScrollbarAxis {
            thumb,
            track: Rect::new(
                start,
                track.bottom() - thickness - SCROLLBAR_INSET * 2.0,
                track_extent,
                thickness + SCROLLBAR_INSET * 2.0,
            ),
            start,
            travel,
            range: scroll_range.width,
            horizontal: true,
        });
    }
    geometry
}

fn paint_scrollbar(
    brush: &mut Brush<'_>,
    rect: Rect,
    style: &Style,
    scroll_offset: Point,
    scroll_range: Size,
) {
    let geometry = scrollbar_geometry(rect, style, scroll_offset, scroll_range);
    for axis in [geometry.vertical, geometry.horizontal]
        .into_iter()
        .flatten()
    {
        brush.solid_rect(axis.thumb, style.scrollbar_color, Corners::all(3.0));
    }
}

fn content_rect(rect: Rect, style: &Style) -> Rect {
    rect.inset(Edges {
        top: style.border_width.top + style.padding.top,
        right: style.border_width.right + style.padding.right,
        bottom: style.border_width.bottom + style.padding.bottom,
        left: style.border_width.left + style.padding.left,
    })
}

fn pixel_size(size: Size, scale: f32) -> Size {
    Size::new(
        (size.width * scale).round().max(1.0),
        (size.height * scale).round().max(1.0),
    )
}

fn mix(start: f32, end: f32, t: f32) -> f32 {
    start + (end - start) * t
}

fn union_rect(a: Rect, b: Rect) -> Rect {
    if a.is_empty() {
        return b;
    }
    if b.is_empty() {
        return a;
    }
    let left = a.origin.x.min(b.origin.x);
    let top = a.origin.y.min(b.origin.y);
    let right = a.right().max(b.right());
    let bottom = a.bottom().max(b.bottom());
    Rect::new(left, top, right - left, bottom - top)
}

fn crop_uv(tile: AtlasImage, fractions: [f32; 4]) -> [f32; 4] {
    [
        mix(tile.uv[0], tile.uv[2], fractions[0]),
        mix(tile.uv[1], tile.uv[3], fractions[1]),
        mix(tile.uv[0], tile.uv[2], fractions[2]),
        mix(tile.uv[1], tile.uv[3], fractions[3]),
    ]
}

trait LinearArray {
    fn linear_array(&self) -> [f32; 4];
}

impl LinearArray for Color {
    fn linear_array(&self) -> [f32; 4] {
        [self.r, self.g, self.b, self.a]
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use spes_data::Store;
    use spes_document::parse_document;
    use spes_image::{ImageData, ImageSource};
    use spes_layout::LayoutEngine;

    fn paint_document(
        text: &str,
        width: f32,
        height: f32,
        configure: impl FnOnce(&mut ImageStore),
    ) -> (Scene, HashMap<NodeId, Rect>) {
        let file = parse_document(text);
        let store = Store::new(file.data);
        let resolved = file.document.resolve(&store);
        let mut text_engine = TextEngine::new();
        let mut atlas = GlyphAtlas::new(256);
        let mut images = ImageStore::new();
        configure(&mut images);
        images.begin_frame();
        let mut image_atlas = ImageAtlas::new(256);
        let mut layout = LayoutEngine::new();
        layout.rebuild(
            &file.document,
            &resolved,
            &mut text_engine,
            Size::new(width, height),
        );
        let rects = layout.rects().clone();
        let mut editors = HashMap::new();
        let scene = Painter::new(PaintInput {
            document: &file.document,
            resolved: &resolved,
            layout: &layout,
            editors: &mut editors,
            rich_editors: &mut HashMap::new(),
            focused: None,
            focus_visible: false,
            spell: &HashMap::new(),
            search: &HashMap::new(),
            text: &mut text_engine,
            atlas: &mut atlas,
            images: &mut images,
            image_atlas: &mut image_atlas,
            image_frames: &HashMap::new(),
            color_scheme: ColorScheme::Light,
            scale: 1.0,
            viewport: Size::new(width, height),
        })
        .paint();
        (scene, rects)
    }

    #[test]
    fn paints_backgrounds_in_tree_order_with_rounded_clipping() {
        let file = parse_document(
            r##"
            [ui]
            width = 200
            height = 100
            background = "#ff0000"

            [[ui.children]]
            name = "clipped"
            width = 100
            height = 100
            overflow = "hidden"
            radius = 12
            background = "#00ff00"

            [[ui.children.children]]
            name = "inside"
            width = 150
            height = 20
            background = "#0000ff"
            "##,
        );
        let store = Store::new(file.data);
        let resolved = file.document.resolve(&store);
        let mut text = TextEngine::new();
        let mut atlas = GlyphAtlas::new(256);
        let mut layout = LayoutEngine::new();
        layout.rebuild(
            &file.document,
            &resolved,
            &mut text,
            Size::new(200.0, 100.0),
        );
        let mut editors = HashMap::new();
        let mut images = ImageStore::new();
        images.begin_frame();
        let mut image_atlas = ImageAtlas::new(256);
        let scene = Painter::new(PaintInput {
            document: &file.document,
            resolved: &resolved,
            layout: &layout,
            editors: &mut editors,
            rich_editors: &mut HashMap::new(),
            focused: None,
            focus_visible: false,
            spell: &HashMap::new(),
            search: &HashMap::new(),
            text: &mut text,
            atlas: &mut atlas,
            images: &mut images,
            image_atlas: &mut image_atlas,
            image_frames: &HashMap::new(),
            color_scheme: ColorScheme::Light,
            scale: 1.0,
            viewport: Size::new(200.0, 100.0),
        })
        .paint();
        assert_eq!(scene.instances().len(), 3);
        assert_eq!(scene.clips().len(), 2);
        assert_eq!(scene.instances()[0].clip_index, 0);
        assert_eq!(scene.instances()[1].clip_index, 0);
        assert_eq!(scene.instances()[2].clip_index, 1);
        assert_eq!(scene.instances()[2].clip, [0.0, 0.0, 100.0, 100.0]);
        assert_eq!(scene.clips()[1].radii, [12.0, 12.0, 12.0, 12.0]);
        assert_eq!(scene.clips()[1].parent, 0);
    }

    #[test]
    fn isolates_layers_and_rebases_clip_chains() {
        let (scene, _) = paint_document(
            r##"
            [ui]
            width = 120
            height = 80

            [[ui.children]]
            width = 40
            height = 20
            background = "#ff0000"

            [[ui.children]]
            name = "group"
            position = "absolute"
            left = 0
            top = 20
            width = 80
            height = 40
            radius = 8
            opacity = 0.5
            blur = 4
            backdrop_blur = 2
            blend_mode = "multiply"

            [[ui.children.children]]
            width = 120
            height = 40
            overflow = "hidden"
            background = "#00ff00"

            [[ui.children.children.children]]
            width = 200
            height = 20
            background = "#0000ff"
            "##,
            120.0,
            80.0,
            |_| {},
        );
        assert_eq!(scene.instances().len(), 3);
        assert_eq!(scene.layers().len(), 2);
        let root = &scene.layers()[0];
        assert_eq!(root.clip_index, 0);
        assert_eq!(root.items, vec![LayerItem::Draw(0), LayerItem::Layer(1)]);
        let group = &scene.layers()[1];
        assert_eq!(group.clip_index, 0);
        assert_eq!(group.opacity, 0.5);
        assert_eq!(group.blur, 4.0);
        assert_eq!(group.blend, BlendMode::Multiply);
        assert_eq!(group.backdrop.unwrap().blur, 2.0);
        assert_eq!(group.items, vec![LayerItem::Draw(1)]);
        assert_eq!(scene.batches()[1].first, 1);
        assert_eq!(scene.batches()[1].count, 2);
        assert_eq!(scene.instances()[1].clip_index, 1);
        assert_eq!(scene.instances()[2].clip_index, 2);
        assert_eq!(scene.clips()[1].parent, u32::MAX);
        assert_eq!(scene.clips()[2].parent, 1);
    }

    #[test]
    fn paints_shadows_multi_stop_gradients_and_images() {
        let source = r##"
            [ui]
            width = 200
            height = 100
            direction = "column"

            [[ui.children]]
            name = "gradient"
            width = 100
            height = 40
            box_shadow = { x = 2, y = 4, blur = 8, spread = 1, color = "#00000080" }
            background = { stops = [
                { position = 0, color = "#ff0000" },
                { position = 0.5, color = "#00ff00" },
                { position = 1, color = "#0000ff" },
            ], angle = 45 }

            [[ui.children]]
            name = "image"
            width = 40
            height = 40
            background = { image = "tile", fit = "fill" }

            [[ui.children]]
            name = "nine"
            width = 60
            height = 60
            background = { image = "tile", slice = 8 }
            "##;
        let (scene, _) = paint_document(source, 200.0, 100.0, |images| {
            images.insert(
                "tile",
                ImageSource::Raster(ImageData::new(16, 16, vec![128; 16 * 16 * 4])),
            );
        });
        let shadows: Vec<&Instance> = scene
            .instances()
            .iter()
            .filter(|instance| instance.kind == KIND_SHADOW)
            .collect();
        assert_eq!(shadows.len(), 1);
        assert!(shadows[0].color[3] > 0.4);
        assert_eq!(scene.gradients().len(), 1);
        assert_eq!(scene.gradients()[0].stop_count, 3);
        assert_eq!(scene.gradient_stops().len(), 3);
        let gradient = scene
            .instances()
            .iter()
            .find(|instance| instance.gradient == 1)
            .unwrap();
        assert_eq!(gradient.gradient, 1);
        assert_eq!(
            scene
                .instances()
                .iter()
                .filter(|instance| instance.kind == KIND_IMAGE)
                .count(),
            10
        );
    }

    #[test]
    fn paints_gradient_kinds_and_scrollbar_geometry() {
        let source = r##"
            [ui]
            width = 120
            height = 90
            direction = "column"

            [[ui.children]]
            name = "radial"
            width = 120
            height = 30
            background = { kind = "radial", center = [0.5, 0.5], radius = 0.5, from = "#ffffff", to = "#000000" }

            [[ui.children]]
            name = "conic"
            width = 120
            height = 30
            background = { kind = "conic", center = [0.5, 0.5], start_angle = 90, from = "#ff0000", to = "#00ff00" }
            "##;
        let (scene, _) = paint_document(source, 120.0, 90.0, |_| {});
        assert_eq!(scene.gradients().len(), 2);
        let radial = scene.gradients()[0];
        assert_eq!(radial.kind, 1);
        assert_eq!(radial.center, [0.5, 0.5]);
        assert_eq!(radial.radius, 0.5);
        let conic = scene.gradients()[1];
        assert_eq!(conic.kind, 2);
        assert!((conic.angle - std::f32::consts::FRAC_PI_2).abs() < 1.0e-4);

        let file = parse_document(
            r##"
            [ui]
            width = 100
            height = 60
            overflow = "scroll"

            [[ui.children]]
            height = 300
            "##,
        );
        let store = Store::new(file.data);
        let resolved = file.document.resolve(&store);
        let root = file.document.root();
        let geometry = scrollbar_geometry(
            Rect::new(0.0, 0.0, 100.0, 60.0),
            &resolved[&root].style,
            Point::new(0.0, 120.0),
            Size::new(0.0, 240.0),
        );
        let vertical = geometry.vertical.expect("the vertical scrollbar exists");
        assert!(vertical.thumb.size.height >= 24.0);
        assert!((vertical.offset_for_leading(vertical.start) - 0.0).abs() < 1.0e-4);
        assert!(
            (vertical.offset_for_leading(vertical.start + vertical.travel) - 240.0).abs() < 1.0e-3
        );
    }

    #[test]
    fn paints_text_glyphs() {
        let file = parse_document(
            r##"
            [ui]
            width = 200
            height = 100
            background = "#000000"

            [[ui.children]]
            text = "Hello"
            color = "#ffffff"
            font_size = 24
            "##,
        );
        let store = Store::new(file.data);
        let resolved = file.document.resolve(&store);
        let mut text = TextEngine::new();
        let mut atlas = GlyphAtlas::new(512);
        let mut layout = LayoutEngine::new();
        layout.rebuild(
            &file.document,
            &resolved,
            &mut text,
            Size::new(200.0, 100.0),
        );
        let mut editors = HashMap::new();
        let mut images = ImageStore::new();
        images.begin_frame();
        let mut image_atlas = ImageAtlas::new(256);
        let scene = Painter::new(PaintInput {
            document: &file.document,
            resolved: &resolved,
            layout: &layout,
            editors: &mut editors,
            rich_editors: &mut HashMap::new(),
            focused: None,
            focus_visible: false,
            spell: &HashMap::new(),
            search: &HashMap::new(),
            text: &mut text,
            atlas: &mut atlas,
            images: &mut images,
            image_atlas: &mut image_atlas,
            image_frames: &HashMap::new(),
            color_scheme: ColorScheme::Light,
            scale: 1.0,
            viewport: Size::new(200.0, 100.0),
        })
        .paint();
        assert!(
            scene
                .instances()
                .iter()
                .any(|instance| instance.kind == KIND_GLYPH)
        );
        assert!(atlas.revision() > 1);
    }

    #[test]
    fn bounds_layers_to_content_and_draws_text_decorations() {
        let source = r##"
            [ui]
            width = 200
            height = 160
            background = "#000000"

            [[ui.children]]
            name = "group"
            position = "absolute"
            left = 120
            top = 100
            width = 30
            height = 20
            opacity = 0.5

            [[ui.children.children]]
            width = 30
            height = 20
            background = "#ffffff"

            [[ui.children]]
            name = "label"
            position = "absolute"
            left = 8
            top = 8
            width = 120
            height = 32
            text = "Hi"
            color = "#ffffff"
            font_size = 24
            text_decoration = "underline"
            text_decoration_color = "#ff0000"
            "##;
        let (scene, _) = paint_document(source, 200.0, 160.0, |_| {});
        assert_eq!(scene.layers().len(), 2);
        let group = &scene.layers()[1];
        assert!(
            group.bounds.size.width <= 31.0 && group.bounds.size.height <= 21.0,
            "group bounds stay tight: {:?}",
            group.bounds
        );
        assert!(group.bounds.origin.x >= 119.0 && group.bounds.origin.y >= 99.0);
        let underline = scene
            .instances()
            .iter()
            .find(|instance| {
                instance.kind == KIND_RECT
                    && instance.color[0] > 0.9
                    && instance.color[1] < 0.01
                    && instance.color[2] < 0.01
            })
            .expect("underline decoration draws a red rect");
        assert!(underline.rect[2] > 2.0);
    }

    fn assert_scene_matches(left: &Scene, right: &Scene) {
        assert_eq!(
            bytemuck::cast_slice::<Instance, u8>(left.instances()),
            bytemuck::cast_slice::<Instance, u8>(right.instances())
        );
        assert_eq!(
            bytemuck::cast_slice::<ClipData, u8>(left.clips()),
            bytemuck::cast_slice::<ClipData, u8>(right.clips())
        );
        assert_eq!(
            bytemuck::cast_slice::<PathEdge, u8>(left.path_edges()),
            bytemuck::cast_slice::<PathEdge, u8>(right.path_edges())
        );
        assert_eq!(
            bytemuck::cast_slice::<GradientInfo, u8>(left.gradients()),
            bytemuck::cast_slice::<GradientInfo, u8>(right.gradients())
        );
        assert_eq!(
            bytemuck::cast_slice::<GradientStopData, u8>(left.gradient_stops()),
            bytemuck::cast_slice::<GradientStopData, u8>(right.gradient_stops())
        );
        assert_eq!(
            bytemuck::cast_slice::<Batch, u8>(left.batches()),
            bytemuck::cast_slice::<Batch, u8>(right.batches())
        );
        assert_eq!(left.layers().len(), right.layers().len());
        for (left, right) in left.layers().iter().zip(right.layers()) {
            assert_eq!(left.clip_index, right.clip_index);
            assert_eq!(left.clip_bounds, right.clip_bounds);
            assert_eq!(left.opacity, right.opacity);
            assert_eq!(left.blur, right.blur);
            assert_eq!(left.blend, right.blend);
            assert_eq!(left.backdrop, right.backdrop);
            assert_eq!(left.items, right.items);
            assert_eq!(left.content_bounds, right.content_bounds);
            assert_eq!(left.bounds, right.bounds);
        }
    }

    struct CachedFixture<'a> {
        cache: ScenePainter,
        document: &'a Document,
        editors: HashMap<NodeId, TextEditor>,
        text: TextEngine,
        atlas: GlyphAtlas,
        images: ImageStore,
        image_atlas: ImageAtlas,
    }

    impl CachedFixture<'_> {
        fn paint(
            &mut self,
            resolved: &HashMap<NodeId, ResolvedNode>,
            layout: &LayoutEngine,
        ) -> Scene {
            self.cache.paint(PaintInput {
                document: self.document,
                resolved,
                layout,
                editors: &mut self.editors,
                rich_editors: &mut HashMap::new(),
                focused: None,
                focus_visible: false,
                spell: &HashMap::new(),
                search: &HashMap::new(),
                text: &mut self.text,
                atlas: &mut self.atlas,
                images: &mut self.images,
                image_atlas: &mut self.image_atlas,
                image_frames: &HashMap::new(),
                color_scheme: ColorScheme::Light,
                scale: 1.0,
                viewport: Size::new(220.0, 140.0),
            })
        }
    }

    fn paint_fresh(
        document: &Document,
        resolved: &HashMap<NodeId, ResolvedNode>,
        layout: &LayoutEngine,
    ) -> Scene {
        let mut images = ImageStore::new();
        images.begin_frame();
        Painter::new(PaintInput {
            document,
            resolved,
            layout,
            editors: &mut HashMap::new(),
            rich_editors: &mut HashMap::new(),
            focused: None,
            focus_visible: false,
            spell: &HashMap::new(),
            search: &HashMap::new(),
            text: &mut TextEngine::new(),
            atlas: &mut GlyphAtlas::new(256),
            images: &mut images,
            image_atlas: &mut ImageAtlas::new(256),
            image_frames: &HashMap::new(),
            color_scheme: ColorScheme::Light,
            scale: 1.0,
            viewport: Size::new(220.0, 140.0),
        })
        .paint()
    }

    #[test]
    fn cached_fragments_match_full_paint_after_updates() {
        let file = parse_document(
            r##"
            [data]
            show = true

            [ui]
            width = 220
            height = 140
            background = "#101010"
            padding = 8
            gap = 6

            [[ui.children]]
            name = "card"
            width = 100
            height = 50
            radius = 10
            overflow = "hidden"
            background = { stops = [
                { position = 0, color = "#ff0000" },
                { position = 1, color = "#0000ff" },
            ], direction = "horizontal" }

            [[ui.children.children]]
            name = "inner"
            width = 150
            height = 20
            background = "#00ff00"

            [[ui.children]]
            name = "group"
            visible = "{show}"
            width = 80
            height = 40
            opacity = 0.5
            blur = 2
            radius = 6
            background = "#ffffff"
            box_shadow = { x = 1, y = 2, blur = 4, color = "#00000080" }

            [[ui.children.children]]
            name = "badge"
            width = 20
            height = 20
            background = "#ff00ff"
            "##,
        );
        let store = Store::new(file.data);
        let mut resolved = file.document.resolve(&store);
        let card = file.document.find("card").unwrap();
        let inner = file.document.find("inner").unwrap();
        let group = file.document.find("group").unwrap();
        let badge = file.document.find("badge").unwrap();
        let mut images = ImageStore::new();
        images.begin_frame();
        let mut fixture = CachedFixture {
            cache: ScenePainter::new(),
            document: &file.document,
            editors: HashMap::new(),
            text: TextEngine::new(),
            atlas: GlyphAtlas::new(256),
            images,
            image_atlas: ImageAtlas::new(256),
        };
        let mut layout = LayoutEngine::new();
        layout.rebuild(
            &file.document,
            &resolved,
            &mut fixture.text,
            Size::new(220.0, 140.0),
        );
        let painted = fixture.paint(&resolved, &layout);
        let full = paint_fresh(&file.document, &resolved, &layout);
        assert_scene_matches(&painted, &full);
        resolved.get_mut(&inner).unwrap().style.background =
            spes_document::Background::solid(spes_color::Color::from_hex("#00ffff"));
        fixture.cache.invalidate(inner);
        let painted = fixture.paint(&resolved, &layout);
        let full = paint_fresh(&file.document, &resolved, &layout);
        assert_scene_matches(&painted, &full);
        resolved.get_mut(&group).unwrap().style.opacity = 0.25;
        fixture.cache.invalidate(group);
        let painted = fixture.paint(&resolved, &layout);
        let full = paint_fresh(&file.document, &resolved, &layout);
        assert_scene_matches(&painted, &full);
        resolved.get_mut(&card).unwrap().visible = false;
        assert!(layout.update_node(&resolved, card, false));
        layout.compute(
            &file.document,
            &resolved,
            &mut fixture.text,
            Size::new(220.0, 140.0),
        );
        fixture.cache.invalidate(card);
        let painted = fixture.paint(&resolved, &layout);
        let full = paint_fresh(&file.document, &resolved, &layout);
        assert_scene_matches(&painted, &full);
        assert!(resolved[&badge].visible);
        assert!(
            painted
                .instances()
                .iter()
                .all(|instance| instance.color != [0.0, 1.0, 0.0, 1.0])
        );
    }

    #[test]
    fn paints_rich_text_spans_with_span_colors() {
        let source = r##"
            [ui]
            width = 160
            height = 60
            background = "#000000"

            [[ui.children]]
            width = 160
            height = 60
            spans = [
                { text = "RED", color = "#ff0000", font_size = 28 },
                { text = "GREEN", color = "#00ff00", font_size = 28 },
            ]
            "##;
        let (scene, _) = paint_document(source, 160.0, 60.0, |_| {});
        let glyphs: Vec<&Instance> = scene
            .instances()
            .iter()
            .filter(|instance| instance.kind == KIND_GLYPH)
            .collect();
        assert!(glyphs.len() > 4);
        assert!(
            glyphs
                .iter()
                .any(|glyph| glyph.color == [1.0, 0.0, 0.0, 1.0])
        );
        assert!(
            glyphs
                .iter()
                .any(|glyph| glyph.color == [0.0, 1.0, 0.0, 1.0])
        );
        let pages: Vec<u32> = scene
            .instances()
            .iter()
            .filter(|instance| instance.kind == KIND_GLYPH)
            .map(|instance| instance.page)
            .collect();
        assert!(!pages.is_empty());
    }

    #[test]
    fn stacks_z_index_within_contexts_and_hit_order() {
        let source = r##"
            [ui]
            width = 120
            height = 120

            [[ui.children]]
            name = "parent"
            position = "absolute"
            left = 0
            top = 0
            width = 60
            height = 60
            opacity = 0.5

            [[ui.children.children]]
            name = "inside"
            position = "absolute"
            left = 0
            top = 0
            width = 40
            height = 40
            background = "#ff0000"
            z_index = 100

            [[ui.children]]
            name = "sibling"
            position = "absolute"
            left = 0
            top = 0
            width = 40
            height = 40
            background = "#00ff00"
            z_index = 1

            [[ui.children]]
            name = "behind"
            position = "absolute"
            left = 0
            top = 0
            width = 30
            height = 30
            background = "#0000ff"
            z_index = -1
            "##;
        let (scene, _) = paint_document(source, 120.0, 120.0, |_| {});
        assert_eq!(scene.instances().len(), 3);
        assert_eq!(scene.instances()[0].color, [0.0, 0.0, 1.0, 1.0]);
        assert_eq!(scene.instances()[1].color, [1.0, 0.0, 0.0, 1.0]);
        assert_eq!(scene.instances()[2].color, [0.0, 1.0, 0.0, 1.0]);
        assert_eq!(scene.layers().len(), 2);
        assert_eq!(scene.layers()[1].opacity, 0.5);
        assert!(matches!(
            scene.layers()[0].items.as_slice(),
            [LayerItem::Draw(_), LayerItem::Layer(1), LayerItem::Draw(_)]
        ));
        assert!(matches!(
            scene.layers()[1].items.as_slice(),
            [LayerItem::Draw(_)]
        ));
    }

    #[test]
    fn fixed_layers_escape_ancestor_scroll_clipping() {
        let source = r##"
            [ui]
            name = "root"
            width = 100
            height = 100
            overflow = "scroll"
            direction = "column"

            [[ui.children]]
            name = "content"
            width = "100%"
            height = 300
            direction = "column"

            [[ui.children.children]]
            name = "marker"
            width = 20
            height = 20
            background = "#ff0000"

            [[ui.children.children]]
            name = "fixed"
            position = "fixed"
            right = 10
            bottom = 10
            width = 30
            height = 20
            background = "#00ff00"
            "##;
        let file = parse_document(source);
        let store = Store::new(file.data);
        let resolved = file.document.resolve(&store);
        let mut text = TextEngine::new();
        let mut atlas = GlyphAtlas::new(256);
        let mut images = ImageStore::new();
        images.begin_frame();
        let mut image_atlas = ImageAtlas::new(256);
        let mut layout = LayoutEngine::new();
        layout.rebuild(
            &file.document,
            &resolved,
            &mut text,
            Size::new(100.0, 100.0),
        );
        layout.set_scroll_offset(file.document.root(), Point::new(0.0, 10.0));
        layout.refresh_scrolled(&file.document);
        let mut editors = HashMap::new();
        let scene = Painter::new(PaintInput {
            document: &file.document,
            resolved: &resolved,
            layout: &layout,
            editors: &mut editors,
            rich_editors: &mut HashMap::new(),
            focused: None,
            focus_visible: false,
            spell: &HashMap::new(),
            search: &HashMap::new(),
            text: &mut text,
            atlas: &mut atlas,
            images: &mut images,
            image_atlas: &mut image_atlas,
            image_frames: &HashMap::new(),
            color_scheme: ColorScheme::Light,
            scale: 1.0,
            viewport: Size::new(100.0, 100.0),
        })
        .paint();
        let fixed = scene
            .instances()
            .iter()
            .find(|instance| instance.color == [0.0, 1.0, 0.0, 1.0])
            .expect("fixed background is painted");
        assert_eq!(fixed.bounds, [60.0, 70.0, 30.0, 20.0]);
        assert_eq!(fixed.clip, [0.0, 0.0, 100.0, 100.0]);
        assert_eq!(fixed.clip_index, 0);
        let marker = scene
            .instances()
            .iter()
            .find(|instance| instance.color == [1.0, 0.0, 0.0, 1.0])
            .expect("marker background is painted");
        assert_eq!(marker.bounds, [0.0, -10.0, 20.0, 20.0]);
        assert_ne!(marker.clip_index, 0);
    }

    #[test]
    fn crossfade_merges_snapshots_with_remapped_resources() {
        let paint = |color: &str, radius: &str| {
            let source = format!(
                r##"
                [ui]
                width = 120
                height = 80
                background = "#000000"

                [[ui.children]]
                name = "clipped"
                width = 80
                height = 60
                overflow = "hidden"
                radius = {radius}
                background = {{ from = "#ff0000", to = "#0000ff", direction = "horizontal" }}
                box_shadow = {{ x = 4, y = 4, blur = 8, color = "#11223380" }}

                [[ui.children.children]]
                name = "inner"
                width = 40
                height = 30
                opacity = 0.5
                background = "{color}"
                mask = {{ from = "#ffffffff", to = "#00000000", direction = "vertical" }}
                "##
            );
            let (scene, _) = paint_document(&source, 120.0, 80.0, |_| {});
            scene
        };
        let old = paint("#ff0000", "12");
        let new = paint("#00ff00", "0");
        let merged = Scene::crossfade(&old, &new, 0.5);
        assert!(merged.layers().len() > old.layers().len());
        assert_eq!(
            merged.instances().len(),
            old.instances().len() + new.instances().len()
        );
        for instance in merged.instances() {
            assert!((instance.clip_index as usize) < merged.clips().len());
            assert!(
                instance.gradient == 0 || (instance.gradient as usize) <= merged.gradients().len()
            );
            assert!(
                instance.border_gradient == 0
                    || (instance.border_gradient as usize) <= merged.gradients().len()
            );
        }
        for clip in merged.clips() {
            assert!(clip.parent == u32::MAX || (clip.parent as usize) < merged.clips().len());
            if clip.path_count > 0 {
                assert!((clip.path_first + clip.path_count) as usize <= merged.path_edges().len());
            }
        }
        for layer in merged.layers() {
            assert!((layer.clip_index as usize) < merged.clips().len());
            for item in &layer.items {
                match item {
                    LayerItem::Draw(batch) => assert!((*batch as usize) < merged.batches().len()),
                    LayerItem::Layer(child) => assert!((*child as usize) < merged.layers().len()),
                }
            }
        }
        for batch in merged.batches() {
            assert!((batch.first + batch.count) as usize <= merged.instances().len());
        }
        assert!(!merged.layers()[1].items.is_empty());
        assert_eq!(
            Scene::crossfade(&old, &new, 0.0).instances().len(),
            old.instances().len()
        );
        assert_eq!(
            Scene::crossfade(&old, &new, 1.0).instances().len(),
            new.instances().len()
        );
    }
}
