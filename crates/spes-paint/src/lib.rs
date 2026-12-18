use bytemuck::{Pod, Zeroable};
use spes_color::Color;
use spes_document::{
    Background, BlendMode, BoxShadow, Document, Gradient, GradientDirection, ImageBackground,
    ImageFit, NodeId, NodeKind, Overflow, ResolvedNode, ResolvedSpan, Role, Style,
};
use spes_geometry::{Corners, Edges, Point, Rect, Size};
use spes_image::{AtlasImage, ImageAtlas, ImageIntrinsic, ImageStore};
use spes_layout::{LayoutEngine, text_format, text_format_with_patch};
use spes_text::{GlyphAtlas, ShapedGlyph, TextEditor, TextEngine, TextFormat};
use std::collections::HashMap;

pub const KIND_RECT: u32 = 0;
pub const KIND_GLYPH: u32 = 1;
pub const KIND_IMAGE: u32 = 2;
pub const KIND_SHADOW: u32 = 3;
pub const FLAG_COLOR_GLYPH: u32 = 1;

#[repr(C)]
#[derive(Clone, Copy, Debug, Pod, Zeroable)]
pub struct Instance {
    pub rect: [f32; 4],
    pub shape: [f32; 4],
    pub clip: [f32; 4],
    pub radii: [f32; 4],
    pub color: [f32; 4],
    pub border_color: [f32; 4],
    pub uv: [f32; 4],
    pub params: [f32; 4],
    pub border_width: f32,
    pub kind: u32,
    pub gradient: u32,
    pub flags: u32,
    pub clip_index: u32,
    pub page: u32,
    pub pad: [u32; 2],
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
    pub shape: Rect,
    pub radii: Corners,
}

#[derive(Clone, Debug)]
pub struct SceneLayer {
    pub clip_index: u32,
    pub clip_bounds: Rect,
    pub opacity: f32,
    pub blur: f32,
    pub blend: BlendMode,
    pub backdrop: Option<Backdrop>,
    pub items: Vec<LayerItem>,
    pub content_bounds: Rect,
    pub bounds: Rect,
}

#[repr(C)]
#[derive(Clone, Copy, Debug, Pod, Zeroable)]
pub struct ClipData {
    pub rect: [f32; 4],
    pub radii: [f32; 4],
    pub parent: u32,
    pub pad: [u32; 3],
}

#[repr(C)]
#[derive(Clone, Copy, Debug, Pod, Zeroable)]
pub struct GradientInfo {
    pub first_stop: u32,
    pub stop_count: u32,
    pub angle: f32,
    pub kind: u32,
}

#[repr(C)]
#[derive(Clone, Copy, Debug, Pod, Zeroable)]
pub struct GradientStopData {
    pub position: f32,
    pub pad: [f32; 3],
    pub color: [f32; 4],
}

#[derive(Clone, Debug, Default)]
pub struct Scene {
    instances: Vec<Instance>,
    clips: Vec<ClipData>,
    gradients: Vec<GradientInfo>,
    gradient_stops: Vec<GradientStopData>,
    layers: Vec<SceneLayer>,
    batches: Vec<Batch>,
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

    pub fn layers(&self) -> &[SceneLayer] {
        &self.layers
    }

    pub fn batches(&self) -> &[Batch] {
        &self.batches
    }

    pub fn is_empty(&self) -> bool {
        self.instances.is_empty()
    }

    pub fn clear(&mut self) {
        self.instances.clear();
        self.clips.clear();
        self.gradients.clear();
        self.gradient_stops.clear();
        self.layers.clear();
        self.batches.clear();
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
                                instance.rect[0],
                                instance.rect[1],
                                instance.rect[2],
                                instance.rect[3],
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
                let shape = backdrop.shape.intersection(clip).unwrap_or(Rect::ZERO);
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

pub struct PaintInput<'a> {
    pub document: &'a Document,
    pub resolved: &'a HashMap<NodeId, ResolvedNode>,
    pub layout: &'a LayoutEngine,
    pub editors: &'a mut HashMap<NodeId, TextEditor>,
    pub focused: Option<NodeId>,
    pub text: &'a mut TextEngine,
    pub atlas: &'a mut GlyphAtlas,
    pub images: &'a ImageStore,
    pub image_atlas: &'a mut ImageAtlas,
    pub scale: f32,
    pub viewport: Size,
}

pub struct Painter<'a> {
    document: &'a Document,
    resolved: &'a HashMap<NodeId, ResolvedNode>,
    layout: &'a LayoutEngine,
    editors: &'a mut HashMap<NodeId, TextEditor>,
    focused: Option<NodeId>,
    text: &'a mut TextEngine,
    atlas: &'a mut GlyphAtlas,
    images: &'a ImageStore,
    image_atlas: &'a mut ImageAtlas,
    scale: f32,
    viewport: Size,
    scene: Scene,
    current_layer: usize,
}

#[derive(Clone, Copy)]
struct ClipState {
    bounds: Rect,
    index: u32,
}

impl<'a> Painter<'a> {
    pub fn new(input: PaintInput<'a>) -> Self {
        Self {
            document: input.document,
            resolved: input.resolved,
            layout: input.layout,
            editors: input.editors,
            focused: input.focused,
            text: input.text,
            atlas: input.atlas,
            images: input.images,
            image_atlas: input.image_atlas,
            scale: input.scale,
            viewport: input.viewport,
            scene: Scene::new(),
            current_layer: 0,
        }
    }

    pub fn paint(mut self) -> Scene {
        self.atlas.begin_frame();
        self.image_atlas.begin_frame();
        let viewport = Rect::new(0.0, 0.0, self.viewport.width, self.viewport.height);
        self.scene.layers.push(SceneLayer {
            clip_index: 0,
            clip_bounds: viewport,
            opacity: 1.0,
            blur: 0.0,
            blend: BlendMode::Normal,
            backdrop: None,
            items: Vec::new(),
            content_bounds: viewport,
            bounds: viewport,
        });
        self.scene.clips.push(ClipData {
            rect: viewport.as_array(),
            radii: [0.0; 4],
            parent: u32::MAX,
            pad: [0; 3],
        });
        let clip = ClipState {
            bounds: viewport,
            index: 0,
        };
        self.paint_node(self.document.root(), clip);
        self.scene.finalize_bounds(viewport);
        self.scene
    }

    fn paint_node(&mut self, id: NodeId, clip: ClipState) {
        let resolved = self.resolved.get(&id).expect("every node is resolved");
        if !resolved.visible {
            return;
        }
        let style = &resolved.style;
        let opacity = style.opacity.clamp(0.0, 1.0);
        let blur = style.blur;
        let backdrop_blur = style.backdrop_blur;
        let blend = style.blend_mode;
        let radii = style.radius;
        let rect = *self
            .layout
            .rect(id)
            .expect("every visible node has a layout rect");
        let layered =
            opacity < 1.0 || blur > 0.0 || backdrop_blur > 0.0 || blend != BlendMode::Normal;
        if layered {
            let layer_index = self.scene.layers.len();
            let backdrop = (backdrop_blur > 0.0).then_some(Backdrop {
                blur: backdrop_blur,
                shape: rect,
                radii,
            });
            let parent = self.current_layer;
            self.scene.layers.push(SceneLayer {
                clip_index: clip.index,
                clip_bounds: clip.bounds,
                opacity,
                blur,
                blend,
                backdrop,
                items: Vec::new(),
                content_bounds: Rect::ZERO,
                bounds: Rect::ZERO,
            });
            self.scene.layers[parent]
                .items
                .push(LayerItem::Layer(layer_index as u32));
            let local_clip_index = self.scene.clips.len() as u32;
            self.scene.clips.push(ClipData {
                rect: [0.0, 0.0, self.viewport.width, self.viewport.height],
                radii: [0.0; 4],
                parent: u32::MAX,
                pad: [0; 3],
            });
            let local_clip = ClipState {
                bounds: clip.bounds,
                index: local_clip_index,
            };
            self.current_layer = layer_index;
            self.paint_node_body(id, local_clip);
            self.current_layer = parent;
        } else {
            self.paint_node_body(id, clip);
        }
    }

    fn paint_node_body(&mut self, id: NodeId, layer_clip: ClipState) {
        let node = self.document.node(id);
        let resolved = self.resolved.get(&id).expect("every node is resolved");
        let style = &resolved.style;
        let rect = *self
            .layout
            .rect(id)
            .expect("every visible node has a layout rect");
        let has_border = style.border_width.top > 0.0
            || style.border_width.right > 0.0
            || style.border_width.bottom > 0.0
            || style.border_width.left > 0.0;
        if !rect.is_empty() {
            for shadow in &style.shadows {
                self.emit_shadow(rect, style, shadow, layer_clip);
            }
            match &style.background {
                Background::None => {
                    if has_border {
                        self.emit_rect(rect, style, None, 0, layer_clip);
                    }
                }
                Background::Solid(color) => {
                    self.emit_rect(rect, style, Some(*color), 0, layer_clip);
                }
                Background::Gradient(gradient) => {
                    let index = self.add_gradient(gradient);
                    let first = gradient.stops[0].color;
                    self.emit_rect(rect, style, Some(first), index, layer_clip);
                }
                Background::Image(image) => {
                    self.paint_image(rect, style, image, layer_clip);
                    if has_border {
                        self.emit_rect(rect, style, None, 0, layer_clip);
                    }
                }
            }
        }
        let content_clip = if matches!(style.overflow, Overflow::Hidden | Overflow::Scroll) {
            let content = rect.inset(style.border_width);
            let radii = style.clip_radius();
            let bounds = layer_clip
                .bounds
                .intersection(content)
                .unwrap_or(Rect::ZERO);
            let index = self.scene.clips.len() as u32;
            self.scene.clips.push(ClipData {
                rect: content.as_array(),
                radii: radii.as_array(),
                parent: layer_clip.index,
                pad: [0; 3],
            });
            ClipState { bounds, index }
        } else {
            layer_clip
        };
        if node.kind() == NodeKind::Text {
            let editor = if node.role() == Role::TextInput && self.focused == Some(id) {
                self.editors.get_mut(&id)
            } else {
                None
            };
            let layer = self.current_layer;
            let mut brush = Brush {
                scene: &mut self.scene,
                text: self.text,
                atlas: self.atlas,
                scale: self.scale,
                layer,
            };
            if let Some(editor) = editor {
                brush.editor(EditorDraw {
                    color: resolved.style.text.color,
                    editor,
                    expected: resolved.text.as_deref().unwrap_or(""),
                    rect,
                    style,
                    clip: content_clip,
                });
            } else if resolved.text.is_some() {
                brush.text(TextDraw {
                    color: resolved.style.text.color,
                    content: resolved.text.as_deref().unwrap_or(""),
                    spans: &resolved.spans,
                    rect,
                    style,
                    clip: content_clip,
                });
            }
        }
        for child in node.children() {
            self.paint_node(*child, content_clip);
        }
        if style.overflow == Overflow::Scroll && !rect.is_empty() {
            self.paint_scrollbar(id, rect, style, layer_clip);
        }
    }

    fn add_gradient(&mut self, gradient: &Gradient) -> u32 {
        assert!(
            !gradient.stops.is_empty(),
            "a gradient has at least one stop"
        );
        let first_stop = self.scene.gradient_stops.len() as u32;
        for stop in &gradient.stops {
            self.scene.gradient_stops.push(GradientStopData {
                position: stop.position,
                pad: [0.0; 3],
                color: stop.color.linear_array(),
            });
        }
        let degrees = match gradient.direction {
            GradientDirection::Horizontal => 90.0,
            GradientDirection::Vertical => 180.0,
            GradientDirection::Angle(degrees) => degrees,
        };
        let index = self.scene.gradients.len() as u32 + 1;
        self.scene.gradients.push(GradientInfo {
            first_stop,
            stop_count: gradient.stops.len() as u32,
            angle: degrees.to_radians(),
            kind: 0,
        });
        index
    }

    fn border_width(style: &Style) -> f32 {
        let widths = [
            style.border_width.top,
            style.border_width.right,
            style.border_width.bottom,
            style.border_width.left,
        ];
        let minimum = widths.iter().copied().fold(f32::INFINITY, f32::min);
        let maximum = widths.iter().copied().fold(0.0_f32, f32::max);
        if maximum == 0.0 {
            return 0.0;
        }
        assert!(
            (maximum - minimum).abs() < f32::EPSILON,
            "per-edge border widths are not supported by the rounded rect shader"
        );
        maximum
    }

    fn emit_rect(
        &mut self,
        rect: Rect,
        style: &Style,
        fill: Option<Color>,
        gradient: u32,
        clip: ClipState,
    ) {
        let color = fill.unwrap_or(Color::TRANSPARENT).linear_array();
        self.scene.push(
            self.current_layer,
            Instance {
                rect: rect.as_array(),
                shape: rect.as_array(),
                clip: clip.bounds.as_array(),
                radii: style.radius.as_array(),
                color,
                border_color: style.border_color.linear_array(),
                uv: [0.0; 4],
                params: [0.0; 4],
                border_width: Self::border_width(style),
                kind: KIND_RECT,
                gradient,
                flags: 0,
                clip_index: clip.index,
                page: 0,
                pad: [0; 2],
            },
        );
    }

    fn emit_shadow(&mut self, rect: Rect, style: &Style, shadow: &BoxShadow, clip: ClipState) {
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
        self.scene.push(
            self.current_layer,
            Instance {
                rect: quad.as_array(),
                shape: shape.as_array(),
                clip: clip.bounds.as_array(),
                radii: radii.as_array(),
                color: shadow.color.linear_array(),
                border_color: [0.0; 4],
                uv: [0.0; 4],
                params: [shadow.blur, 0.0, 0.0, 0.0],
                border_width: 0.0,
                kind: KIND_SHADOW,
                gradient: 0,
                flags: 0,
                clip_index: clip.index,
                page: 0,
                pad: [0; 2],
            },
        );
    }

    fn paint_image(&mut self, rect: Rect, style: &Style, image: &ImageBackground, clip: ClipState) {
        let intrinsic = self
            .images
            .intrinsic(&image.source)
            .unwrap_or_else(|| panic!("the image {:?} is registered", image.source));
        let slice = image.slice;
        if slice.top > 0.0 || slice.right > 0.0 || slice.bottom > 0.0 || slice.left > 0.0 {
            self.paint_nine_slice(rect, style, image, intrinsic, clip);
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
        let tile = self.image_atlas.image(self.images, &image.source, target);
        let uv = crop_uv(tile, fractions);
        self.emit_image_quad(draw_rect, rect, style.radius, uv, clip);
    }

    fn paint_nine_slice(
        &mut self,
        rect: Rect,
        style: &Style,
        image: &ImageBackground,
        intrinsic: ImageIntrinsic,
        clip: ClipState,
    ) {
        let slice = image.slice;
        let target = intrinsic.vector.then(|| pixel_size(rect.size, self.scale));
        let tile = self.image_atlas.image(self.images, &image.source, target);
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
                self.emit_image_quad(piece, rect, style.radius, uv, clip);
            }
        }
    }

    fn emit_image_quad(
        &mut self,
        quad: Rect,
        shape: Rect,
        radii: Corners,
        uv: [f32; 4],
        clip: ClipState,
    ) {
        self.scene.push(
            self.current_layer,
            Instance {
                rect: quad.as_array(),
                shape: shape.as_array(),
                clip: clip.bounds.as_array(),
                radii: radii.as_array(),
                color: [1.0; 4],
                border_color: [0.0; 4],
                uv,
                params: [0.0; 4],
                border_width: 0.0,
                kind: KIND_IMAGE,
                gradient: 0,
                flags: 0,
                clip_index: clip.index,
                page: 0,
                pad: [0; 2],
            },
        );
    }

    fn paint_scrollbar(&mut self, id: NodeId, rect: Rect, style: &Style, clip: ClipState) {
        let range = self.layout.scroll_range(id);
        if range.width <= 0.0 && range.height <= 0.0 {
            return;
        }
        let track = rect.inset(style.border_width);
        if clip.bounds.intersection(track).is_none() {
            return;
        }
        let offset = self.layout.scroll_offset(id);
        let thickness = 6.0_f32
            .min(track.size.width * 0.5)
            .min(track.size.height * 0.5);
        if thickness <= 0.0 {
            return;
        }
        let layer = self.current_layer;
        let mut brush = Brush {
            scene: &mut self.scene,
            text: self.text,
            atlas: self.atlas,
            scale: self.scale,
            layer,
        };
        if range.height > 0.0 && track.size.height > 0.0 {
            let track_height = (track.size.height - 4.0).max(0.0);
            let ratio = track.size.height / (track.size.height + range.height);
            let thumb_height = (track_height * ratio).max(24.0).min(track_height);
            let travel = track_height - thumb_height;
            let position = (offset.y / range.height).clamp(0.0, 1.0);
            let thumb = Rect::new(
                track.right() - thickness - 2.0,
                track.origin.y + 2.0 + travel * position,
                thickness,
                thumb_height,
            );
            brush.solid_rect(thumb, clip, style.scrollbar_color, Corners::all(3.0));
        }
        if range.width > 0.0 && track.size.width > 0.0 {
            let track_width = (track.size.width - 4.0).max(0.0);
            let ratio = track.size.width / (track.size.width + range.width);
            let thumb_width = (track_width * ratio).max(24.0).min(track_width);
            let travel = track_width - thumb_width;
            let position = (offset.x / range.width).clamp(0.0, 1.0);
            let thumb = Rect::new(
                track.origin.x + 2.0 + travel * position,
                track.bottom() - thickness - 2.0,
                thumb_width,
                thickness,
            );
            brush.solid_rect(thumb, clip, style.scrollbar_color, Corners::all(3.0));
        }
    }
}

struct Brush<'a> {
    scene: &'a mut Scene,
    text: &'a mut TextEngine,
    atlas: &'a mut GlyphAtlas,
    scale: f32,
    layer: usize,
}

struct TextDraw<'a> {
    color: Color,
    content: &'a str,
    spans: &'a [ResolvedSpan],
    rect: Rect,
    style: &'a Style,
    clip: ClipState,
}

struct EditorDraw<'a> {
    color: Color,
    editor: &'a mut TextEditor,
    expected: &'a str,
    rect: Rect,
    style: &'a Style,
    clip: ClipState,
}

impl Brush<'_> {
    fn text(&mut self, draw: TextDraw<'_>) {
        if draw.content.is_empty() {
            return;
        }
        let content_rect = content_rect(draw.rect, draw.style);
        if content_rect.is_empty() {
            return;
        }
        if draw.spans.is_empty() {
            let format = text_format(&draw.style.text);
            let shaped = self
                .text
                .shape(draw.content, &format, Some(content_rect.size.width));
            for glyph in &shaped.glyphs {
                self.glyph(glyph, draw.color, content_rect.origin, draw.clip);
            }
            for decoration in &shaped.decorations {
                let color = decoration.color.unwrap_or(draw.color);
                self.decoration(decoration, color, content_rect.origin, draw.clip);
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
        let shaped = self.text.shape_spans(&runs, Some(content_rect.size.width));
        let colors: Vec<Color> = draw
            .spans
            .iter()
            .map(|span| span.style.color.unwrap_or(draw.color))
            .collect();
        for glyph in &shaped.glyphs {
            let color = colors
                .get(glyph.glyph.metadata)
                .copied()
                .unwrap_or(draw.color);
            self.glyph(glyph, color, content_rect.origin, draw.clip);
        }
        for decoration in &shaped.decorations {
            let color = decoration
                .color
                .or_else(|| colors.get(decoration.metadata).copied())
                .unwrap_or(draw.color);
            self.decoration(decoration, color, content_rect.origin, draw.clip);
        }
    }

    fn decoration(
        &mut self,
        decoration: &spes_text::ShapedDecoration,
        color: Color,
        origin: Point,
        clip: ClipState,
    ) {
        let rect = Rect::new(
            origin.x + decoration.rect.origin.x,
            origin.y + decoration.rect.origin.y,
            decoration.rect.size.width,
            decoration.rect.size.height,
        );
        self.solid_rect(rect, clip, color, Corners::ZERO);
    }

    fn editor(&mut self, draw: EditorDraw<'_>) {
        let content_rect = content_rect(draw.rect, draw.style);
        if content_rect.is_empty() {
            return;
        }
        let format = text_format(&draw.style.text);
        let layout = draw.editor.layout(
            self.text,
            draw.expected,
            &format,
            Some(content_rect.size.width),
        );
        let selection_color = draw.color.with_alpha(draw.color.a * 0.25);
        for highlight in &layout.selection {
            self.solid_rect(
                Rect::new(
                    content_rect.origin.x + highlight.origin.x,
                    content_rect.origin.y + highlight.origin.y,
                    highlight.size.width,
                    highlight.size.height,
                ),
                draw.clip,
                selection_color,
                Corners::ZERO,
            );
        }
        for glyph in &layout.glyphs {
            self.glyph(glyph, draw.color, content_rect.origin, draw.clip);
        }
        for decoration in &layout.decorations {
            let color = decoration.color.unwrap_or(draw.color);
            self.decoration(decoration, color, content_rect.origin, draw.clip);
        }
        for underline in &layout.preedit {
            self.solid_rect(
                Rect::new(
                    content_rect.origin.x + underline.origin.x,
                    content_rect.origin.y + underline.bottom() - 1.0,
                    underline.size.width,
                    1.5,
                ),
                draw.clip,
                draw.color,
                Corners::ZERO,
            );
        }
        if let Some(caret) = layout.caret {
            self.solid_rect(
                Rect::new(
                    content_rect.origin.x + caret.origin.x,
                    content_rect.origin.y + caret.origin.y,
                    1.0,
                    caret.size.height,
                ),
                draw.clip,
                draw.color,
                Corners::ZERO,
            );
        }
    }

    fn glyph(&mut self, glyph: &ShapedGlyph, color: Color, origin: Point, clip: ClipState) {
        let physical = glyph.glyph.physical((0.0, glyph.line_y), self.scale);
        let entry = self.atlas.glyph(self.text, physical.cache_key);
        if entry.width == 0 || entry.height == 0 {
            return;
        }
        let x = origin.x + (physical.x + entry.left) as f32 / self.scale;
        let y = origin.y + (physical.y - entry.top) as f32 / self.scale;
        let width = entry.width as f32 / self.scale;
        let height = entry.height as f32 / self.scale;
        let rect = [x, y, width, height];
        self.scene.push(
            self.layer,
            Instance {
                rect,
                shape: rect,
                clip: clip.bounds.as_array(),
                radii: [0.0; 4],
                color: color.linear_array(),
                border_color: [0.0; 4],
                uv: entry.uv,
                params: [0.0; 4],
                border_width: 0.0,
                kind: KIND_GLYPH,
                gradient: 0,
                flags: if entry.color { FLAG_COLOR_GLYPH } else { 0 },
                clip_index: clip.index,
                page: entry.page,
                pad: [0; 2],
            },
        );
    }

    fn solid_rect(&mut self, rect: Rect, clip: ClipState, color: Color, radius: Corners) {
        self.scene.push(
            self.layer,
            Instance {
                rect: rect.as_array(),
                shape: rect.as_array(),
                clip: clip.bounds.as_array(),
                radii: radius.as_array(),
                color: color.linear_array(),
                border_color: [0.0; 4],
                uv: [0.0; 4],
                params: [0.0; 4],
                border_width: 0.0,
                kind: KIND_RECT,
                gradient: 0,
                flags: 0,
                clip_index: clip.index,
                page: 0,
                pad: [0; 2],
            },
        );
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
            focused: None,
            text: &mut text_engine,
            atlas: &mut atlas,
            images: &images,
            image_atlas: &mut image_atlas,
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
        let images = ImageStore::new();
        let mut image_atlas = ImageAtlas::new(256);
        let scene = Painter::new(PaintInput {
            document: &file.document,
            resolved: &resolved,
            layout: &layout,
            editors: &mut editors,
            focused: None,
            text: &mut text,
            atlas: &mut atlas,
            images: &images,
            image_atlas: &mut image_atlas,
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
        let images = ImageStore::new();
        let mut image_atlas = ImageAtlas::new(256);
        let scene = Painter::new(PaintInput {
            document: &file.document,
            resolved: &resolved,
            layout: &layout,
            editors: &mut editors,
            focused: None,
            text: &mut text,
            atlas: &mut atlas,
            images: &images,
            image_atlas: &mut image_atlas,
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
}
