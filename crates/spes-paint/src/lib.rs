use bytemuck::{Pod, Zeroable};
use spes_color::Color;
use spes_document::{
    Background, Document, GradientDirection, NodeId, NodeKind, Overflow, ResolvedNode, Role, Style,
};
use spes_geometry::{Corners, Edges, Point, Rect, Size};
use spes_layout::{LayoutEngine, text_format};
use spes_text::{GlyphAtlas, ShapedGlyph, TextEditor, TextEngine};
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

pub struct PaintInput<'a> {
    pub document: &'a Document,
    pub resolved: &'a HashMap<NodeId, ResolvedNode>,
    pub layout: &'a LayoutEngine,
    pub editors: &'a mut HashMap<NodeId, TextEditor>,
    pub focused: Option<NodeId>,
    pub text: &'a mut TextEngine,
    pub atlas: &'a mut GlyphAtlas,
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
    scale: f32,
    viewport: Size,
    scene: Scene,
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
            scale: input.scale,
            viewport: input.viewport,
            scene: Scene::new(),
        }
    }

    pub fn paint(mut self) -> Scene {
        self.atlas.begin_frame();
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
        let style = &resolved.style;
        let rect = *self
            .layout
            .rect(id)
            .expect("every visible node has a layout rect");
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
        let content_clip = if matches!(style.overflow, Overflow::Hidden | Overflow::Scroll) {
            clip.intersection(rect.inset(style.border_width))
                .unwrap_or(Rect::ZERO)
        } else {
            clip
        };
        if node.kind() == NodeKind::Text {
            let editor = if node.role() == Role::TextInput && self.focused == Some(id) {
                self.editors.get_mut(&id)
            } else {
                None
            };
            let mut brush = Brush {
                scene: &mut self.scene,
                text: self.text,
                atlas: self.atlas,
                scale: self.scale,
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
            } else if let Some(content) = resolved.text.as_deref() {
                brush.text(TextDraw {
                    color: resolved.style.text.color,
                    content,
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
            self.paint_scrollbar(id, rect, style, clip);
        }
    }

    fn paint_scrollbar(&mut self, id: NodeId, rect: Rect, style: &Style, clip: Rect) {
        let extent = self.layout.scroll_extent(id);
        if extent.width <= 0.0 && extent.height <= 0.0 {
            return;
        }
        let track = rect.inset(style.border_width);
        let clip = clip.intersection(track).unwrap_or(Rect::ZERO);
        if clip.is_empty() {
            return;
        }
        let offset = self.layout.scroll_offset(id);
        let thickness = 6.0_f32
            .min(track.size.width * 0.5)
            .min(track.size.height * 0.5);
        if thickness <= 0.0 {
            return;
        }
        let mut brush = Brush {
            scene: &mut self.scene,
            text: self.text,
            atlas: self.atlas,
            scale: self.scale,
        };
        if extent.height > 0.0 && track.size.height > 0.0 {
            let track_height = (track.size.height - 4.0).max(0.0);
            let ratio = track.size.height / (track.size.height + extent.height);
            let thumb_height = (track_height * ratio).max(24.0).min(track_height);
            let travel = track_height - thumb_height;
            let position = (offset.y / extent.height).clamp(0.0, 1.0);
            let thumb = Rect::new(
                track.right() - thickness - 2.0,
                track.origin.y + 2.0 + travel * position,
                thickness,
                thumb_height,
            );
            brush.solid_rect(thumb, clip, style.scrollbar_color, Corners::all(3.0));
        }
        if extent.width > 0.0 && track.size.width > 0.0 {
            let track_width = (track.size.width - 4.0).max(0.0);
            let ratio = track.size.width / (track.size.width + extent.width);
            let thumb_width = (track_width * ratio).max(24.0).min(track_width);
            let travel = track_width - thumb_width;
            let position = (offset.x / extent.width).clamp(0.0, 1.0);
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
}

struct TextDraw<'a> {
    color: Color,
    content: &'a str,
    rect: Rect,
    style: &'a Style,
    clip: Rect,
}

struct EditorDraw<'a> {
    color: Color,
    editor: &'a mut TextEditor,
    expected: &'a str,
    rect: Rect,
    style: &'a Style,
    clip: Rect,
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
        let format = text_format(&draw.style.text);
        let shaped = self
            .text
            .shape(draw.content, &format, Some(content_rect.size.width));
        for glyph in &shaped.glyphs {
            self.glyph(glyph, draw.color, content_rect.origin, draw.clip);
        }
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

    fn glyph(&mut self, glyph: &ShapedGlyph, color: Color, origin: Point, clip: Rect) {
        let physical = glyph.glyph.physical((0.0, glyph.line_y), self.scale);
        let entry = self.atlas.glyph(self.text, physical.cache_key);
        if entry.width == 0 || entry.height == 0 {
            return;
        }
        let x = origin.x + (physical.x + entry.left) as f32 / self.scale;
        let y = origin.y + (physical.y - entry.top) as f32 / self.scale;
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

    fn solid_rect(&mut self, rect: Rect, clip: Rect, color: Color, radius: Corners) {
        self.scene.instances.push(Instance {
            rect: rect.as_array(),
            clip: clip.as_array(),
            radii: radius.as_array(),
            color: color.linear_array(),
            color2: color.linear_array(),
            border_color: [0.0; 4],
            uv: [0.0; 4],
            border_width: 0.0,
            kind: KIND_RECT,
            gradient: GRADIENT_NONE,
            flags: 0,
        });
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
        let scene = Painter::new(PaintInput {
            document: &file.document,
            resolved: &resolved,
            layout: &layout,
            editors: &mut editors,
            focused: None,
            text: &mut text,
            atlas: &mut atlas,
            scale: 1.0,
            viewport: Size::new(200.0, 100.0),
        })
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
        let scene = Painter::new(PaintInput {
            document: &file.document,
            resolved: &resolved,
            layout: &layout,
            editors: &mut editors,
            focused: None,
            text: &mut text,
            atlas: &mut atlas,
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
}
