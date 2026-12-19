use super::{Ui, UiResources};
use spes_color::Color;
use spes_data::Template;
use spes_document::{
    Background, BoxShadow, ColorScheme, Dimension, Display, Insets, Node, NodeId, Position, Role,
    Style, TextAlign, TextOverflow, TextStyle, TextWrap,
};
use spes_geometry::{Corners, Edges};

const DELAY_MS: f64 = 500.0;
const MAX_WIDTH: f32 = 280.0;
const PADDING_X: f32 = 8.0;
const PADDING_Y: f32 = 5.0;
const GAP: f32 = 6.0;
const MARGIN: f32 = 4.0;

pub(crate) struct TooltipState {
    anchor: NodeId,
    text: String,
    since_ms: f64,
    node: Option<NodeId>,
    signature: Option<Style>,
}

impl Ui {
    pub fn tooltip_node(&self) -> Option<NodeId> {
        self.tooltip.as_ref().and_then(|state| state.node)
    }

    pub fn tooltip_anchor(&self) -> Option<NodeId> {
        self.tooltip.as_ref().map(|state| state.anchor)
    }

    pub fn tooltip_text(&self) -> Option<&str> {
        self.tooltip.as_ref().map(|state| state.text.as_str())
    }

    pub(crate) fn tooltip_pending(&self) -> bool {
        self.tooltip
            .as_ref()
            .is_some_and(|state| state.node.is_none())
    }

    fn tooltip_anchored_text(&self, start: NodeId) -> Option<(NodeId, String)> {
        let mut current = Some(start);
        while let Some(id) = current {
            if !self.document.contains(id) {
                return None;
            }
            let resolved = self.resolved.get(&id)?;
            if resolved.visible
                && resolved.style.display != Display::None
                && let Some(text) = resolved.tooltip.as_ref()
                && !text.is_empty()
            {
                return Some((id, text.clone()));
            }
            current = self.document.node(id).parent();
        }
        None
    }

    fn tooltip_target(&self) -> Option<(NodeId, String)> {
        if self.menu_overlay.is_some() || self.drag_target.is_some() {
            return None;
        }
        if self.pointers.values().any(|state| state.active) {
            return None;
        }
        if let Some(hovered) = self.mouse_hovered() {
            return self.tooltip_anchored_text(hovered);
        }
        self.focused.and_then(|id| self.tooltip_anchored_text(id))
    }

    fn remove_tooltip_node(&mut self, node: Option<NodeId>) -> bool {
        let Some(node) = node else {
            return false;
        };
        if self.document.contains(node) {
            self.document.remove_node(node);
            true
        } else {
            false
        }
    }

    fn tooltip_style(
        &mut self,
        anchor: NodeId,
        text: &str,
        resources: &mut UiResources,
    ) -> Option<Style> {
        let anchor_rect = *self.layout.visual_bounds(anchor)?;
        if anchor_rect.is_empty() || anchor_rect.size.width <= 0.0 || anchor_rect.size.height <= 0.0
        {
            return None;
        }
        let (background, foreground, shadow) = if self.high_contrast {
            (
                Color::from_rgba8(0, 0, 0, 255),
                Color::from_rgba8(255, 255, 255, 255),
                Color::from_rgba8(0, 0, 0, 0),
            )
        } else {
            match self.color_scheme {
                ColorScheme::Dark => (
                    Color::from_rgba8(38, 38, 42, 246),
                    Color::from_rgba8(246, 246, 248, 255),
                    Color::from_rgba8(0, 0, 0, 120),
                ),
                ColorScheme::Light => (
                    Color::from_rgba8(252, 252, 253, 255),
                    Color::from_rgba8(24, 24, 27, 255),
                    Color::from_rgba8(0, 0, 0, 50),
                ),
            }
        };
        let text_style = TextStyle {
            color: foreground,
            size: 12.0,
            line_height: Some(16.0),
            wrap: TextWrap::WordOrGlyph,
            align: TextAlign::Left,
            overflow: TextOverflow::Clip,
            ..TextStyle::default()
        };
        let format = spes_layout::text_format(&text_style);
        let shaped = resources.text.shape(text, &format, Some(MAX_WIDTH));
        let width = (shaped.size.width + PADDING_X * 2.0).min(MAX_WIDTH);
        let height = shaped.size.height + PADDING_Y * 2.0;
        let above = anchor_rect.origin.y - GAP - height;
        let below = anchor_rect.bottom() + GAP;
        let top = if above >= MARGIN {
            above
        } else if below + height <= self.viewport.height - MARGIN {
            below
        } else if anchor_rect.origin.y >= self.viewport.height - anchor_rect.bottom() {
            above
        } else {
            below
        };
        let max_top = (self.viewport.height - MARGIN - height).max(MARGIN);
        let top = top.clamp(MARGIN, max_top);
        let centered = anchor_rect.origin.x + anchor_rect.size.width * 0.5 - width * 0.5;
        let max_left = (self.viewport.width - MARGIN - width).max(MARGIN);
        let left = centered.clamp(MARGIN, max_left);
        Some(Style {
            position: Position::Fixed,
            z_index: Some(120_000),
            inset: Insets {
                top: Dimension::Length(top),
                left: Dimension::Length(left),
                right: Dimension::Auto,
                bottom: Dimension::Auto,
            },
            width: Dimension::Length(width),
            height: Dimension::Length(height),
            padding: Edges::new(PADDING_Y, PADDING_X, PADDING_Y, PADDING_X),
            background: Background::solid(background),
            radius: Corners::all(4.0),
            shadows: vec![BoxShadow {
                x: 0.0,
                y: 2.0,
                blur: 8.0,
                spread: 0.0,
                color: shadow,
                inset: false,
            }],
            text: text_style,
            pointer: false,
            ..Style::default()
        })
    }

    pub(crate) fn sync_tooltip_with(&mut self, resources: &mut UiResources) -> bool {
        if let Some(dismissed) = self.tooltip_dismissed {
            match self.tooltip_target() {
                Some((anchor, _)) if anchor == dismissed => return false,
                Some(_) => self.tooltip_dismissed = None,
                None => self.tooltip_dismissed = None,
            }
        }
        let Some((anchor, text)) = self.tooltip_target() else {
            let Some(state) = self.tooltip.take() else {
                return false;
            };
            return self.remove_tooltip_node(state.node);
        };
        let now_ms = self.clock.elapsed_ms();
        if let Some(state) = self.tooltip.as_ref()
            && (state.anchor != anchor || state.text != text)
        {
            let old = self.tooltip.take().expect("the tooltip exists");
            let removed = self.remove_tooltip_node(old.node);
            self.tooltip = Some(TooltipState {
                anchor,
                text,
                since_ms: now_ms,
                node: None,
                signature: None,
            });
            return removed;
        }
        if self.tooltip.is_none() {
            self.tooltip = Some(TooltipState {
                anchor,
                text,
                since_ms: now_ms,
                node: None,
                signature: None,
            });
            return false;
        }
        let state = self.tooltip.as_ref().expect("the tooltip exists");
        if state.node.is_none() && now_ms < state.since_ms + DELAY_MS {
            return false;
        }
        let Some(style) = self.tooltip_style(anchor, &text, resources) else {
            let Some(state) = self.tooltip.take() else {
                return false;
            };
            return self.remove_tooltip_node(state.node);
        };
        let existing = self.tooltip.as_ref().expect("the tooltip exists");
        if let Some(node) = existing.node {
            if existing.signature.as_ref() == Some(&style) {
                return false;
            }
            if !self.document.contains(node) {
                let new_node = self.document.add_node(
                    self.document.root(),
                    Node::new_text(None, Template::literal(text.clone()))
                        .with_style(style.clone())
                        .with_role(Some(Role::Tooltip)),
                );
                let state = self.tooltip.as_mut().expect("the tooltip exists");
                state.node = Some(new_node);
                state.signature = Some(style);
                return true;
            }
            self.document.set_style(node, style.clone());
            self.document.set_text(node, Template::literal(text));
            let state = self.tooltip.as_mut().expect("the tooltip exists");
            state.signature = Some(style);
            return true;
        }
        let node = self.document.add_node(
            self.document.root(),
            Node::new_text(None, Template::literal(text))
                .with_style(style.clone())
                .with_role(Some(Role::Tooltip)),
        );
        let state = self.tooltip.as_mut().expect("the tooltip exists");
        state.node = Some(node);
        state.signature = Some(style);
        true
    }

    pub(crate) fn dismiss_tooltip_with(&mut self, resources: &mut UiResources) -> bool {
        let Some(state) = self.tooltip.take() else {
            return false;
        };
        self.tooltip_dismissed = Some(state.anchor);
        self.remove_tooltip_node(state.node);
        self.update_with(resources);
        true
    }
}
