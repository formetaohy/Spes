use bytemuck::{Pod, Zeroable};
use spes_color::Color;
use spes_document::{
    Background, Document, GradientDirection, NodeId, NodeKind, Overflow, ResolvedNode,
};
use spes_geometry::{Edges, Rect, Size};
use spes_layout::text_format;
use spes_text::{GlyphAtlas, TextEngine};
use std::collections::HashMap;

pub const KIND_RECT: u32 = 0;
pub const KIND_GLYPH: u32 = 1;
pub const GRADIENT_NONE: u32 = 0;
pub const GRADIENT_VERTICAL: u32 = 1;
pub const GRADIENT_HORIZONTAL: u32 = 2;
pub const FLAG_COLOR_GLYPH: u32 = 1;

#[repr(C)]
#[derive(Clone, Copy, Debug, Pod, Zeroable)]
pub struct Instance {
    pub rect: [f32; 4],
    pub clip: [f32; 4],
    pub radii: [f32; 4],
    pub color: [f32; 4],
    pub color2: [f32; 4],
    pub border_color: [f32; 4],
    pub uv: [f32; 4],
    pub border_width: f32,
    pub kind: u32,
    pub gradient: u32,
    pub flags: u32,
}

#[derive(Clone, Debug, Default)]
pub struct Scene {
    instances: Vec<Instance>,
}

impl Scene {
    pub fn new() -> Self {
        Self::default()
    }

    pub fn instances(&self) -> &[Instance] {
        &self.instances
    }

    pub fn is_empty(&self) -> bool {
        self.instances.is_empty()
    }

    pub fn clear(&mut self) {
        self.instances.clear();
    }
}

pub struct Painter<'a> {
    document: &'a Document,
    resolved: &'a HashMap<NodeId, ResolvedNode>,
    rects: &'a HashMap<NodeId, Rect>,
    text: &'a mut TextEngine,
    atlas: &'a mut GlyphAtlas,
    scale: f32,
    viewport: Size,
    scene: Scene,
}

impl<'a> Painter<'a> {
    pub fn new(
        document: &'a Document,
        resolved: &'a HashMap<NodeId, ResolvedNode>,
        rects: &'a HashMap<NodeId, Rect>,
        text: &'a mut TextEngine,
        atlas: &'a mut GlyphAtlas,
        scale: f32,
        viewport: Size,
    ) -> Self {
        Self {
            document,
            resolved,
            rects,
            text,
            atlas,
            scale,
            viewport,
            scene: Scene::new(),
        }
    }

    pub fn paint(mut self) -> Scene {
        let clip = Rect::new(0.0, 0.0, self.viewport.width, self.viewport.height);
        self.paint_node(self.document.root(), clip);
        self.scene
    }

    fn paint_node(&mut self, id: NodeId, clip: Rect) {
        let resolved = self.resolved.get(&id).expect("every node is resolved");
        if !resolved.visible {
            return;
        }
        let node = self.document.node(id);
        let style = node.style();
        let rect = self.rects[&id];
        let has_border = style.border_width.top > 0.0
            || style.border_width.right > 0.0
            || style.border_width.bottom > 0.0
            || style.border_width.left > 0.0;
        if (!matches!(style.background, Background::None) || has_border) && !rect.is_empty() {
            let (color, color2, gradient) = match style.background {
                Background::None => ([0.0; 4], [0.0; 4], GRADIENT_NONE),
                Background::Solid(color) => {
                    (color.linear_array(), color.linear_array(), GRADIENT_NONE)
                }
                Background::Gradient {
                    from,
                    to,
                    direction,
                } => (
                    from.linear_array(),
                    to.linear_array(),
                    match direction {
                        GradientDirection::Horizontal => GRADIENT_HORIZONTAL,
                        GradientDirection::Vertical => GRADIENT_VERTICAL,
                    },
                ),
            };
            let border_width = if has_border {
                let widths = [
                    style.border_width.top,
                    style.border_width.right,
                    style.border_width.bottom,
                    style.border_width.left,
                ];
                let minimum = widths.iter().copied().fold(f32::INFINITY, f32::min);
                let maximum = widths.iter().copied().fold(0.0_f32, f32::max);
                assert!(
                    (maximum - minimum).abs() < f32::EPSILON,
                    "per-edge border widths are not supported by the rounded rect shader"
                );
                maximum
            } else {
                0.0
            };
            self.scene.instances.push(Instance {
                rect: rect.as_array(),
                clip: clip.as_array(),
                radii: style.radius.as_array(),
                color,
                color2,
                border_color: style.border_color.linear_array(),
                uv: [0.0; 4],
                border_width,
                kind: KIND_RECT,
                gradient,
                flags: 0,
            });
        }
        let content_clip = if style.overflow == Overflow::Hidden {
            clip.intersection(rect.inset(style.border_width))
                .unwrap_or(Rect::ZERO)
        } else {
            clip
        };
        if node.kind() == NodeKind::Text
            && let Some(content) = resolved.text.as_deref()
        {
            self.paint_text(style.text.color, content, rect, style, content_clip);
        }
        for child in node.children() {
            self.paint_node(*child, content_clip);
        }
    }

    fn paint_text(
        &mut self,
        color: Color,
        content: &str,
        rect: Rect,
        style: &spes_document::Style,
        clip: Rect,
    ) {
        if content.is_empty() {
            return;
        }
        let content_rect = rect.inset(Edges {
            top: style.border_width.top + style.padding.top,
            right: style.border_width.right + style.padding.right,
            bottom: style.border_width.bottom + style.padding.bottom,
            left: style.border_width.left + style.padding.left,
        });
        if content_rect.is_empty() {
            return;
        }
        let format = text_format(&style.text);
        let shaped = self
            .text
            .shape(content, &format, Some(content_rect.size.width));
        for glyph in &shaped.glyphs {
            let physical = glyph.glyph.physical((0.0, glyph.line_y), self.scale);
            let entry = self.atlas.glyph(self.text, physical.cache_key);
            if entry.width == 0 || entry.height == 0 {
                continue;
            }
            let x = content_rect.origin.x + (physical.x + entry.left) as f32 / self.scale;
            let y = content_rect.origin.y + (physical.y - entry.top) as f32 / self.scale;
            let width = entry.width as f32 / self.scale;
            let height = entry.height as f32 / self.scale;
            self.scene.instances.push(Instance {
                rect: [x, y, width, height],
                clip: clip.as_array(),
                radii: [0.0; 4],
                color: color.linear_array(),
                color2: [0.0; 4],
                border_color: [0.0; 4],
                uv: entry.uv,
                border_width: 0.0,
                kind: KIND_GLYPH,
                gradient: GRADIENT_NONE,
                flags: if entry.color { FLAG_COLOR_GLYPH } else { 0 },
            });
        }
    }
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
    use spes_layout::LayoutEngine;

    #[test]
    fn paints_backgrounds_in_tree_order_with_clipping() {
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
            background = "#00ff00"

            [[ui.children.children]]
            name = "inside"
            width = 150
            height = 20
            background = "#0000ff"
            "##,
        );
        let store = Store::new(file.data);
        let resolved: HashMap<NodeId, ResolvedNode> = file
            .document
            .preorder()
            .into_iter()
            .map(|id| {
                let node = file.document.node(id);
                (
                    id,
                    ResolvedNode {
                        text: node.text().map(|template| template.resolve(&store)),
                        visible: node.visible().resolve(&store).as_bool(),
                    },
                )
            })
            .collect();
        let mut text = TextEngine::new();
        let mut atlas = GlyphAtlas::new(256);
        let mut layout = LayoutEngine::new();
        let rects = layout.compute(
            &file.document,
            &resolved,
            &mut text,
            Size::new(200.0, 100.0),
        );
        let scene = Painter::new(
            &file.document,
            &resolved,
            rects,
            &mut text,
            &mut atlas,
            1.0,
            Size::new(200.0, 100.0),
        )
        .paint();
        assert_eq!(scene.instances().len(), 3);
        assert_eq!(scene.instances()[0].clip, [0.0, 0.0, 200.0, 100.0]);
        assert_eq!(scene.instances()[1].clip, [0.0, 0.0, 200.0, 100.0]);
        assert_eq!(scene.instances()[2].clip, [0.0, 0.0, 100.0, 100.0]);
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
        let resolved: HashMap<NodeId, ResolvedNode> = file
            .document
            .preorder()
            .into_iter()
            .map(|id| {
                let node = file.document.node(id);
                (
                    id,
                    ResolvedNode {
                        text: node.text().map(|template| template.resolve(&store)),
                        visible: node.visible().resolve(&store).as_bool(),
                    },
                )
            })
            .collect();
        let mut text = TextEngine::new();
        let mut atlas = GlyphAtlas::new(512);
        let mut layout = LayoutEngine::new();
        let rects = layout.compute(
            &file.document,
            &resolved,
            &mut text,
            Size::new(200.0, 100.0),
        );
        let scene = Painter::new(
            &file.document,
            &resolved,
            rects,
            &mut text,
            &mut atlas,
            1.0,
            Size::new(200.0, 100.0),
        )
        .paint();
        assert!(
            scene
                .instances()
                .iter()
                .any(|instance| instance.kind == KIND_GLYPH)
        );
        assert!(atlas.revision() > 1);
    }
}
