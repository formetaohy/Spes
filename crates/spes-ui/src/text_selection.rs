use super::pointer::PointerOutcome;
use super::{Ui, UiEvent, UiResources};
use crate::input::{PointerEvent, PointerId, PointerKind};
use spes_color::Color;
use spes_document::{
    Background, BorderColors, CursorStyle, Dimension, Display, Node, NodeId, Position,
    SemanticMode, Style,
};
use spes_geometry::{Corners, Edges, Point, Rect};
use spes_layout::text_format;

const SELECTION_AUTO_SCROLL_EDGE: f32 = 24.0;
const SELECTION_AUTO_SCROLL_SPEED: f32 = 720.0;
const TOUCH_SELECTION_HOLD_MS: f32 = 450.0;
const SELECTION_HANDLE_SIZE: f32 = 16.0;
const SELECTION_HANDLE_Z_INDEX: i32 = 80_000;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum SelectionHandle {
    Start,
    End,
}

pub(crate) struct SelectionHandles {
    pub editor: NodeId,
    pub start: NodeId,
    pub end: NodeId,
    pub drag: Option<SelectionHandleDrag>,
}

pub(crate) struct SelectionHandleDrag {
    pub pointer: PointerId,
    pub which: SelectionHandle,
    pub editor: NodeId,
    pub position: Point,
}

pub(crate) struct TouchSelectionHold {
    pub pointer: PointerId,
    pub editor: NodeId,
    pub start: Point,
    pub position: Point,
    pub elapsed_ms: f32,
}

fn selection_handle_style() -> Style {
    Style {
        display: Display::Flex,
        position: Position::Fixed,
        z_index: Some(SELECTION_HANDLE_Z_INDEX),
        width: Dimension::Length(SELECTION_HANDLE_SIZE),
        height: Dimension::Length(SELECTION_HANDLE_SIZE),
        radius: Corners::all(SELECTION_HANDLE_SIZE * 0.5),
        border_width: Edges::all(2.0),
        border_color: BorderColors::all(Color::WHITE),
        background: Background::solid(Color::from_rgba8(37, 99, 235, 255)),
        pointer: true,
        cursor: CursorStyle::Pointer,
        focus_ring_width: 0.0,
        ..Style::default()
    }
}

impl Ui {
    pub(crate) fn text_input_viewport(&self, id: NodeId) -> Option<(Point, f32, f32)> {
        let resolved = self.resolved.get(&id)?;
        let rect = *self.layout.rect(id)?;
        let style = &resolved.style;
        let origin = Point::new(
            rect.origin.x + style.border_width.left + style.padding.left,
            rect.origin.y + style.border_width.top + style.padding.top,
        );
        let width =
            (rect.size.width - style.border_width.horizontal() - style.padding.horizontal())
                .max(1.0);
        let height =
            (rect.size.height - style.border_width.vertical() - style.padding.vertical()).max(1.0);
        Some((origin, width, height))
    }

    pub fn editor_scroll_offset(&self, id: NodeId) -> Option<f32> {
        if !self.document.contains(id) {
            return None;
        }
        self.editors
            .get(&id)
            .map(|editor| editor.scroll_y())
            .or_else(|| self.rich_editors.get(&id).map(|editor| editor.scroll_y()))
    }

    pub fn editor_horizontal_scroll(&self, id: NodeId) -> Option<f32> {
        if !self.document.contains(id) {
            return None;
        }
        self.editors
            .get(&id)
            .map(|editor| editor.scroll_x())
            .or_else(|| self.rich_editors.get(&id).map(|_| 0.0))
    }

    pub(crate) fn editor_scroll_y(&self, id: NodeId) -> f32 {
        self.editors
            .get(&id)
            .map(|editor| editor.scroll_y())
            .or_else(|| self.rich_editors.get(&id).map(|editor| editor.scroll_y()))
            .unwrap_or(0.0)
    }

    pub(crate) fn editor_scroll_x(&self, id: NodeId) -> f32 {
        self.editors
            .get(&id)
            .map(spes_text::TextEditor::scroll_x)
            .unwrap_or(0.0)
    }

    pub(crate) fn editor_scroll_limit(&self, id: NodeId) -> f32 {
        self.editor_scroll_limits.get(&id).copied().unwrap_or(0.0)
    }

    pub(crate) fn editor_content_height(
        &mut self,
        resources: &mut UiResources,
        id: NodeId,
    ) -> Option<f32> {
        let resolved = self.resolved.get(&id)?;
        let style = resolved.style.clone();
        let width = self.text_input_viewport(id)?.1;
        if let Some(editor) = self.rich_editors.get(&id) {
            let layout = super::rich::rich_layout(
                resources,
                editor.document(),
                &style,
                width,
                self.color_scheme,
            );
            return Some(layout.size.height);
        }
        let editor = self.editors.get_mut(&id)?;
        let expected = resolved.text.clone().unwrap_or_default();
        let format = text_format(&style.text);
        let layout = editor.layout(&mut resources.text, &expected, &format, Some(width));
        Some(layout.size.height)
    }

    pub(crate) fn sync_editor_scroll_for(
        &mut self,
        resources: &mut UiResources,
        id: NodeId,
        reveal_caret: bool,
    ) -> bool {
        let Some((_, width, viewport_height)) = self.text_input_viewport(id) else {
            return false;
        };
        let Some(style) = self.resolved.get(&id).map(|node| node.style.clone()) else {
            return false;
        };
        let expected = self
            .resolved
            .get(&id)
            .and_then(|node| node.text.clone())
            .unwrap_or_default();
        let (content_size, caret) = if let Some(editor) = self.rich_editors.get_mut(&id) {
            let layout = super::rich::rich_layout(
                resources,
                editor.document(),
                &style,
                width,
                self.color_scheme,
            );
            let caret = editor.caret_rect(&mut resources.text, &layout);
            (layout.size, caret)
        } else {
            let Some(editor) = self.editors.get_mut(&id) else {
                return false;
            };
            let format = text_format(&style.text);
            let layout = editor.layout(&mut resources.text, &expected, &format, Some(width));
            (layout.size, layout.caret)
        };
        let max_scroll = (content_size.height - viewport_height).max(0.0);
        self.editor_scroll_limits.insert(id, max_scroll);
        let current = self.editor_scroll_y(id);
        let mut scroll = current.min(max_scroll);
        if reveal_caret
            && max_scroll > 0.0
            && let Some(caret) = caret
        {
            let caret_top = caret.origin.y;
            let caret_bottom = caret.bottom();
            if caret_top < scroll {
                scroll = caret_top;
            } else if caret_bottom > scroll + viewport_height {
                scroll = caret_bottom - viewport_height;
            }
            scroll = scroll.clamp(0.0, max_scroll);
        }
        let max_scroll_x = if !self.is_multiline_node(id) {
            (content_size.width - width).max(0.0)
        } else {
            0.0
        };
        let current_x = self.editor_scroll_x(id);
        let mut scroll_x = current_x.min(max_scroll_x);
        if reveal_caret
            && max_scroll_x > 0.0
            && let Some(caret) = caret
        {
            let caret_left = caret.origin.x;
            let caret_right = caret.right();
            if caret_left < scroll_x {
                scroll_x = caret_left;
            } else if caret_right > scroll_x + width {
                scroll_x = caret_right - width;
            }
            scroll_x = scroll_x.clamp(0.0, max_scroll_x);
        }
        let mut changed = false;
        if scroll != current {
            if let Some(editor) = self.editors.get_mut(&id) {
                editor.set_scroll_y(scroll);
            } else if let Some(editor) = self.rich_editors.get_mut(&id) {
                editor.set_scroll_y(scroll);
            }
            changed = true;
        }
        if scroll_x != current_x
            && let Some(editor) = self.editors.get_mut(&id)
        {
            editor.set_scroll_x(scroll_x);
            changed = true;
        }
        changed
    }

    pub(crate) fn sync_focused_editor_scroll(
        &mut self,
        resources: &mut UiResources,
        reveal_caret: bool,
    ) {
        let Some(id) = self
            .focused
            .filter(|id| self.document.contains(*id) && self.is_editable(*id))
        else {
            return;
        };
        self.sync_editor_scroll_for(resources, id, reveal_caret);
    }

    pub(crate) fn editor_viewport_clamped_y(
        &self,
        id: NodeId,
        local: Point,
    ) -> Option<(Point, f32)> {
        let (origin, width, height) = self.text_input_viewport(id)?;
        let scroll = self.editor_scroll_y(id);
        let scroll_x = self.editor_scroll_x(id);
        let y = (local.y - origin.y).clamp(0.0, height) + scroll;
        Some((Point::new(local.x - origin.x + scroll_x, y), width))
    }

    pub(crate) fn scroll_editor_with(
        &mut self,
        resources: &mut UiResources,
        id: NodeId,
        delta_y: f32,
    ) -> bool {
        if delta_y == 0.0 {
            return false;
        }
        let Some((_, _, viewport_height)) = self.text_input_viewport(id) else {
            return false;
        };
        let Some(content_height) = self.editor_content_height(resources, id) else {
            return false;
        };
        let max_scroll = (content_height - viewport_height).max(0.0);
        self.editor_scroll_limits.insert(id, max_scroll);
        if max_scroll <= 0.0 {
            return false;
        }
        let current = self.editor_scroll_y(id);
        let next = (current + delta_y).clamp(0.0, max_scroll);
        if next == current {
            return false;
        }
        if let Some(editor) = self.editors.get_mut(&id) {
            editor.set_scroll_y(next);
        } else if let Some(editor) = self.rich_editors.get_mut(&id) {
            editor.set_scroll_y(next);
        } else {
            return false;
        }
        true
    }

    pub(crate) fn selection_auto_scroll_speed(&self, editor: NodeId, point: Point) -> f32 {
        let Some((origin, _, height)) = self.text_input_viewport(editor) else {
            return 0.0;
        };
        let local = self.layout.transform(editor).inverse().apply(point);
        let top = origin.y;
        let bottom = origin.y + height;
        let edge = SELECTION_AUTO_SCROLL_EDGE.min(height * 0.5).max(1.0);
        if local.y < top {
            let distance = (top - local.y).min(edge);
            return -SELECTION_AUTO_SCROLL_SPEED * (0.35 + 0.65 * distance / edge);
        }
        if local.y > bottom {
            let distance = (local.y - bottom).min(edge);
            return SELECTION_AUTO_SCROLL_SPEED * (0.35 + 0.65 * distance / edge);
        }
        if local.y < top + edge {
            let ratio = ((top + edge - local.y) / edge).clamp(0.0, 1.0);
            return -SELECTION_AUTO_SCROLL_SPEED * ratio;
        }
        if local.y > bottom - edge {
            let ratio = ((local.y - (bottom - edge)) / edge).clamp(0.0, 1.0);
            return SELECTION_AUTO_SCROLL_SPEED * ratio;
        }
        0.0
    }

    fn can_scroll_toward(&self, editor: NodeId, speed: f32) -> bool {
        let limit = self.editor_scroll_limit(editor);
        let current = self.editor_scroll_y(editor);
        if speed < 0.0 {
            current > 0.0
        } else {
            speed > 0.0 && current < limit
        }
    }

    pub(crate) fn editor_has_selection(&self, id: NodeId) -> bool {
        self.rich_editors
            .get(&id)
            .map(|editor| editor.has_selection())
            .or_else(|| {
                self.editors
                    .get(&id)
                    .map(spes_text::TextEditor::has_selection)
            })
            .unwrap_or(false)
    }

    fn selection_bounds_local(
        &mut self,
        resources: &mut UiResources,
        id: NodeId,
    ) -> Option<(Rect, Rect)> {
        let (origin, width, _) = self.text_input_viewport(id)?;
        let style = self.resolved.get(&id)?.style.clone();
        let scroll = self.editor_scroll_y(id);
        let scroll_x = self.editor_scroll_x(id);
        let (start, end) = if self.is_rich_node(id) {
            let layout = {
                let editor = self.rich_editors.get(&id)?;
                super::rich::rich_layout(
                    resources,
                    editor.document(),
                    &style,
                    width,
                    self.color_scheme,
                )
            };
            let editor = self.rich_editors.get_mut(&id)?;
            editor.selection_bounds(&mut resources.text, &layout)?
        } else {
            let expected = self
                .resolved
                .get(&id)
                .and_then(|node| node.text.clone())
                .unwrap_or_default();
            let format = text_format(&style.text);
            let editor = self.editors.get_mut(&id)?;
            editor.selection_bounds(&mut resources.text, &expected, &format, width)?
        };
        let offset = Point::new(origin.x - scroll_x, origin.y - scroll);
        let start = Rect::new(
            offset.x + start.origin.x,
            offset.y + start.origin.y,
            start.size.width,
            start.size.height,
        );
        let end = Rect::new(
            offset.x + end.origin.x,
            offset.y + end.origin.y,
            end.size.width,
            end.size.height,
        );
        Some((start, end))
    }

    pub(crate) fn remove_selection_handles(&mut self) -> bool {
        let Some(handles) = self.selection_handles.take() else {
            return false;
        };
        if self.document.contains(handles.start) {
            self.document.remove_node(handles.start);
        }
        if self.document.contains(handles.end) {
            self.document.remove_node(handles.end);
        }
        true
    }

    pub(crate) fn clear_touch_selection(&mut self, resources: &mut UiResources) {
        let had = self.touch_selection.take().is_some();
        self.touch_selection_hold = None;
        let removed = self.remove_selection_handles();
        if had || removed {
            self.update_with(resources);
        }
    }

    pub(crate) fn sync_selection_handles(&mut self, resources: &mut UiResources) -> bool {
        let show = self.touch_selection.filter(|id| {
            self.document.contains(*id)
                && self.is_editable_enabled(*id)
                && self.focused == Some(*id)
                && !self.document.node(*id).role().is_password()
                && self.editor_has_selection(*id)
        });
        if show.is_none() {
            self.touch_selection = None;
            let removed = self.remove_selection_handles();
            if removed {
                self.update_with(resources);
            }
            return removed;
        }
        let editor = show.expect("the selection editor exists");
        let Some((start_rect, end_rect)) = self.selection_bounds_local(resources, editor) else {
            self.touch_selection = None;
            let removed = self.remove_selection_handles();
            if removed {
                self.update_with(resources);
            }
            return removed;
        };
        let transform = self.layout.transform(editor);
        let size = SELECTION_HANDLE_SIZE;
        let half = size * 0.5;
        let start_world = transform.apply(Point::new(start_rect.origin.x, start_rect.origin.y));
        let end_world = transform.apply(Point::new(end_rect.right(), end_rect.bottom()));
        let start_box = Rect::new(start_world.x - half, start_world.y - half, size, size);
        let end_box = Rect::new(end_world.x - half, end_world.y - half, size, size);
        let existing = self
            .selection_handles
            .as_ref()
            .filter(|handles| handles.editor == editor && self.document.contains(handles.start))
            .map(|handles| (handles.start, handles.end));
        if let Some((start, end)) = existing {
            let mut changed = false;
            let current_start = self.layout.rect(start).copied();
            let current_end = self.layout.rect(end).copied();
            if current_start != Some(start_box) {
                self.layout.set_local_override(start, start_box);
                self.scene_painter.invalidate(start);
                changed = true;
            }
            if current_end != Some(end_box) {
                self.layout.set_local_override(end, end_box);
                self.scene_painter.invalidate(end);
                changed = true;
            }
            if changed {
                self.layout.refresh_animated(&self.document);
                self.paint_scene(resources);
                self.generation += 1;
            }
            return changed;
        }
        let removed = self.remove_selection_handles();
        if removed {
            self.update_with(resources);
        }
        let start_style = Style {
            inset: spes_document::Insets {
                left: spes_document::Dimension::Length(start_box.origin.x),
                top: spes_document::Dimension::Length(start_box.origin.y),
                ..spes_document::Insets::default()
            },
            ..selection_handle_style()
        };
        let end_style = Style {
            inset: spes_document::Insets {
                left: spes_document::Dimension::Length(end_box.origin.x),
                top: spes_document::Dimension::Length(end_box.origin.y),
                ..spes_document::Insets::default()
            },
            ..selection_handle_style()
        };
        let root = self.document.root();
        let start = self.document.add_node(
            root,
            Node::new_container(None)
                .with_style(start_style)
                .with_semantic_mode(SemanticMode::Hidden),
        );
        let end = self.document.add_node(
            root,
            Node::new_container(None)
                .with_style(end_style)
                .with_semantic_mode(SemanticMode::Hidden),
        );
        self.selection_handles = Some(SelectionHandles {
            editor,
            start,
            end,
            drag: None,
        });
        self.update_with(resources);
        true
    }

    pub(crate) fn begin_touch_selection_hold(
        &mut self,
        pointer: PointerId,
        editor: NodeId,
        position: Point,
    ) {
        self.touch_selection_hold = Some(TouchSelectionHold {
            pointer,
            editor,
            start: position,
            position,
            elapsed_ms: 0.0,
        });
    }

    pub(crate) fn move_touch_selection_hold(&mut self, pointer: PointerId, position: Point) {
        let Some(hold) = self.touch_selection_hold.as_mut() else {
            return;
        };
        if hold.pointer != pointer {
            return;
        }
        hold.position = position;
        let dx = position.x - hold.start.x;
        let dy = position.y - hold.start.y;
        if dx * dx + dy * dy > super::pointer::TOUCH_SLOP * super::pointer::TOUCH_SLOP {
            self.touch_selection_hold = None;
        }
    }

    pub(crate) fn cancel_touch_selection_hold(&mut self, pointer: PointerId) {
        if self
            .touch_selection_hold
            .as_ref()
            .is_some_and(|hold| hold.pointer == pointer)
        {
            self.touch_selection_hold = None;
        }
    }

    pub(crate) fn activate_touch_selection_on_end(
        &mut self,
        resources: &mut UiResources,
        editor: NodeId,
    ) {
        if self.editor_has_selection(editor) {
            self.touch_selection = Some(editor);
            self.sync_selection_handles(resources);
        }
    }

    fn drag_selection_to(
        &mut self,
        resources: &mut UiResources,
        editor: NodeId,
        which: SelectionHandle,
        point: Point,
    ) -> bool {
        let local = self.layout.transform(editor).inverse().apply(point);
        let Some((hit, width)) = self.editor_viewport_clamped_y(editor, local) else {
            return false;
        };
        if self.is_rich_node(editor) {
            let style = match self.resolved.get(&editor) {
                Some(resolved) => resolved.style.clone(),
                None => return false,
            };
            let Some(layout) = (|| {
                let editor = self.rich_editors.get(&editor)?;
                Some(super::rich::rich_layout(
                    resources,
                    editor.document(),
                    &style,
                    width,
                    self.color_scheme,
                ))
            })() else {
                return false;
            };
            let Some(editor_state) = self.rich_editors.get_mut(&editor) else {
                return false;
            };
            let Some((start, end)) = editor_state.selection_range() else {
                return false;
            };
            let hit = editor_state.hit_position(&mut resources.text, &layout, hit.x, hit.y);
            return match which {
                SelectionHandle::Start => editor_state.set_selection(hit, end),
                SelectionHandle::End => editor_state.set_selection(start, hit),
            };
        }
        let Some(editor_state) = self.editors.get_mut(&editor) else {
            return false;
        };
        let offset = editor_state.offset_at(&mut resources.text, hit.x, hit.y, width);
        let (anchor, focus) = editor_state.selection_offsets();
        if anchor == focus {
            return false;
        }
        let (start, end) = (anchor.min(focus), anchor.max(focus));
        match which {
            SelectionHandle::Start => {
                editor_state.set_selection_offsets(offset, end);
                offset != start
            }
            SelectionHandle::End => {
                editor_state.set_selection_offsets(start, offset);
                offset != end
            }
        }
    }

    pub(crate) fn selection_handle_started(
        &mut self,
        event: &PointerEvent,
        hit: Option<NodeId>,
    ) -> Option<PointerOutcome> {
        let hit = hit?;
        let handles = self.selection_handles.as_mut()?;
        let which = if hit == handles.start {
            SelectionHandle::Start
        } else if hit == handles.end {
            SelectionHandle::End
        } else {
            return None;
        };
        let editor = handles.editor;
        handles.drag = Some(SelectionHandleDrag {
            pointer: event.pointer,
            which,
            editor,
            position: event.position,
        });
        Some(PointerOutcome {
            target: Some(hit),
            events: vec![UiEvent::Pointer {
                event: *event,
                target: Some(hit),
            }],
        })
    }

    pub(crate) fn selection_handle_moved(
        &mut self,
        resources: &mut UiResources,
        event: &PointerEvent,
    ) -> Option<PointerOutcome> {
        let (which, editor, hit) = {
            let handles = self.selection_handles.as_ref()?;
            let drag = handles.drag.as_ref()?;
            if drag.pointer != event.pointer {
                return None;
            }
            let hit = match drag.which {
                SelectionHandle::Start => handles.start,
                SelectionHandle::End => handles.end,
            };
            (drag.which, drag.editor, hit)
        };
        if let Some(handles) = self.selection_handles.as_mut()
            && let Some(drag) = handles.drag.as_mut()
        {
            drag.position = event.position;
        }
        let changed = self.drag_selection_to(resources, editor, which, event.position);
        self.sync_selection_handles(resources);
        if changed {
            self.paint_scene(resources);
            self.generation += 1;
        }
        Some(PointerOutcome {
            target: Some(hit),
            events: vec![UiEvent::Pointer {
                event: *event,
                target: Some(hit),
            }],
        })
    }

    pub(crate) fn selection_handle_ended(
        &mut self,
        event: &PointerEvent,
    ) -> Option<PointerOutcome> {
        let handles = self.selection_handles.as_mut()?;
        let drag = handles.drag.as_ref()?;
        if drag.pointer != event.pointer {
            return None;
        }
        let hit = match drag.which {
            SelectionHandle::Start => handles.start,
            SelectionHandle::End => handles.end,
        };
        handles.drag = None;
        Some(PointerOutcome {
            target: Some(hit),
            events: vec![UiEvent::Pointer {
                event: *event,
                target: Some(hit),
            }],
        })
    }

    pub(crate) fn finish_selection_handle_pointer(&mut self, pointer: PointerId) {
        if let Some(handles) = self.selection_handles.as_mut()
            && handles
                .drag
                .as_ref()
                .is_some_and(|drag| drag.pointer == pointer)
        {
            handles.drag = None;
        }
    }

    pub(crate) fn advance_selection_with(
        &mut self,
        resources: &mut UiResources,
        elapsed_ms: f32,
    ) -> bool {
        let mut changed = false;
        let seconds = elapsed_ms / 1000.0;
        if let Some(mut hold) = self.touch_selection_hold.take() {
            let active = self.pointers.get(&hold.pointer).is_some_and(|state| {
                state.kind == PointerKind::Touch && state.active && state.down == Some(hold.editor)
            });
            if !active || !self.is_editable_enabled(hold.editor) {
                self.touch_selection_hold = None;
            } else {
                hold.elapsed_ms += elapsed_ms;
                if hold.elapsed_ms >= TOUCH_SELECTION_HOLD_MS {
                    self.editor_click(resources, hold.editor, hold.position, 2);
                    self.touch_selection = Some(hold.editor);
                    self.sync_selection_handles(resources);
                    changed = true;
                } else {
                    self.touch_selection_hold = Some(hold);
                }
            }
        }
        if let Some((pointer, which, editor, position)) =
            self.selection_handles.as_ref().and_then(|handles| {
                handles
                    .drag
                    .as_ref()
                    .map(|drag| (drag.pointer, drag.which, drag.editor, drag.position))
            })
        {
            let speed = self.selection_auto_scroll_speed(editor, position);
            if speed != 0.0
                && self.can_scroll_toward(editor, speed)
                && seconds > 0.0
                && self.scroll_editor_with(resources, editor, speed * seconds)
            {
                self.drag_selection_to(resources, editor, which, position);
                self.sync_selection_handles(resources);
                changed = true;
            }
            let _ = pointer;
        }
        let drags: Vec<(NodeId, Point)> = self
            .pointers
            .values()
            .filter_map(|state| {
                if !state.active {
                    return None;
                }
                let editor = state.down?;
                if !self.is_editable_enabled(editor) {
                    return None;
                }
                let dx = state.position.x - state.touch_start.x;
                let dy = state.position.y - state.touch_start.y;
                if dx * dx + dy * dy <= super::pointer::TOUCH_SLOP * super::pointer::TOUCH_SLOP {
                    return None;
                }
                Some((editor, state.position))
            })
            .collect();
        for (editor, position) in drags {
            let speed = self.selection_auto_scroll_speed(editor, position);
            if speed != 0.0
                && self.can_scroll_toward(editor, speed)
                && seconds > 0.0
                && self.scroll_editor_with(resources, editor, speed * seconds)
            {
                self.editor_drag(resources, editor, position);
                if self.touch_selection == Some(editor) {
                    self.sync_selection_handles(resources);
                }
                changed = true;
            }
        }
        changed
    }

    pub(crate) fn selection_auto_scrolling(&self) -> bool {
        if self.touch_selection_hold.is_some() {
            return true;
        }
        if let Some(handles) = self.selection_handles.as_ref()
            && let Some(drag) = handles.drag.as_ref()
        {
            let speed = self.selection_auto_scroll_speed(drag.editor, drag.position);
            if speed != 0.0 && self.can_scroll_toward(drag.editor, speed) {
                return true;
            }
        }
        self.pointers.values().any(|state| {
            if !state.active {
                return false;
            }
            let Some(editor) = state.down else {
                return false;
            };
            if !self.is_editable(editor) {
                return false;
            }
            let dx = state.position.x - state.touch_start.x;
            let dy = state.position.y - state.touch_start.y;
            if dx * dx + dy * dy <= super::pointer::TOUCH_SLOP * super::pointer::TOUCH_SLOP {
                return false;
            }
            let speed = self.selection_auto_scroll_speed(editor, state.position);
            speed != 0.0 && self.can_scroll_toward(editor, speed)
        })
    }
}

#[cfg(test)]
mod tests {
    use crate::{
        Key, KeyInput, KeyState, NamedKey, PointerEvent, PointerPhase, SemanticAction, SemanticId,
        Ui, UiEvent,
    };
    use spes_document::NodeId;
    use spes_geometry::{Point, Size};

    fn multiline_document(lines: usize, height: f32) -> String {
        let text = (0..lines)
            .map(|line| format!("line{line:02}"))
            .collect::<Vec<_>>()
            .join("\\n");
        format!(
            r##"
[data]
text = "{text}"

[ui]
width = 300
height = 200

[[ui.children]]
name = "editor"
role = "multiline_text_input"
text = "{{text}}"
focusable = true
width = 200
height = {height}
font_size = 16
line_height = 20
padding = 4
background = "#102030"
color = "#ffffff"
"##
        )
    }

    fn editor(ui: &Ui) -> NodeId {
        ui.document().find("editor").unwrap()
    }

    #[test]
    fn drag_selection_auto_scrolls_multiline_editor_near_edges() {
        let mut ui = Ui::from_toml(&multiline_document(40, 60.0), Size::new(300.0, 200.0));
        let editor = editor(&ui);
        let rect = *ui.rect(editor).unwrap();
        let start = Point::new(rect.origin.x + 20.0, rect.origin.y + 12.0);
        ui.pointer_down(start);
        ui.pointer_move(start);
        let below = Point::new(
            rect.origin.x + 20.0,
            rect.origin.y + rect.size.height + 80.0,
        );
        ui.pointer_move(below);
        let initial = ui.copy_selection().unwrap_or_default().chars().count();
        for _ in 0..120 {
            ui.advance(0.016);
        }
        let scroll = ui.editor_scroll_offset(editor).unwrap();
        assert!(scroll > 100.0, "auto scroll advanced to {scroll}");
        let selected = ui.copy_selection().unwrap_or_default();
        assert!(
            selected.chars().count() > initial,
            "selection extends while auto scrolling: initial={initial} selected={selected:?} scroll={scroll}"
        );
        assert!(selected.contains("line"), "selection stays textual");
        ui.pointer_up(below);
    }

    #[test]
    fn multiline_click_and_drag_hit_lines_accurately() {
        let document = r##"
[data]
text = "first\nsecond\nthird"

[ui]
width = 300
height = 200

[[ui.children]]
name = "editor"
role = "multiline_text_input"
text = "{text}"
focusable = true
width = 200
height = 100
font_size = 16
line_height = 20
background = "#102030"
color = "#ffffff"
"##;
        let mut ui = Ui::from_toml(document, Size::new(300.0, 200.0));
        let editor = editor(&ui);
        ui.set_focus(Some(editor));
        let rect = *ui.rect(editor).unwrap();
        let second_line = Point::new(rect.origin.x + 2.0, rect.origin.y + 25.0);
        ui.pointer_down(second_line);
        ui.pointer_up(second_line);
        ui.key(KeyInput::new(
            Key::Character("X".to_string()),
            KeyState::Pressed,
        ));
        let text = ui
            .store()
            .expect(&spes_data::Path::parse("text"))
            .as_text()
            .to_string();
        assert_eq!(text, "first\nXsecond\nthird");

        let first = Point::new(rect.origin.x + 2.0, rect.origin.y + 5.0);
        let third = Point::new(rect.origin.x + 2.0, rect.origin.y + 45.0);
        ui.pointer_down(first);
        ui.pointer_move(second_line);
        ui.pointer_move(third);
        ui.pointer_up(third);
        let selected = ui.copy_selection().unwrap_or_default();
        assert!(
            selected.contains("first") && selected.contains("Xsec"),
            "drag spans multiple lines: {selected:?}"
        );
    }

    #[test]
    fn touch_long_press_shows_draggable_selection_handles() {
        let document = r##"
[data]
text = "hello world again"

[ui]
width = 300
height = 200

[[ui.children]]
name = "editor"
role = "text_input"
text = "{text}"
focusable = true
width = 220
height = 40
font_size = 16
background = "#102030"
color = "#ffffff"
"##;
        let mut ui = Ui::from_toml(document, Size::new(300.0, 200.0));
        let editor = editor(&ui);
        ui.set_focus(Some(editor));
        let rect = *ui.rect(editor).unwrap();
        let point = Point::new(rect.origin.x + 8.0, rect.origin.y + rect.size.height * 0.5);
        ui.pointer_event(PointerEvent::touch(
            1,
            PointerPhase::Started,
            point,
            None,
            true,
        ));
        ui.advance(0.5);
        assert_eq!(ui.touch_selection, Some(editor));
        let handles = ui.selection_handles.as_ref().expect("handles exist");
        let start_handle = handles.start;
        let end_handle = handles.end;
        assert!(ui.document().contains(start_handle) && ui.document().contains(end_handle));
        assert!(ui.copy_selection().is_some());
        let handle_rect = *ui.rect(end_handle).unwrap();
        let handle_center = Point::new(
            handle_rect.origin.x + handle_rect.size.width * 0.5,
            handle_rect.origin.y + handle_rect.size.height * 0.5,
        );
        let before = ui.copy_selection().unwrap_or_default();
        let target = Point::new(
            rect.origin.x + 150.0,
            rect.origin.y + rect.size.height * 0.5,
        );
        ui.pointer_event(PointerEvent::touch(
            2,
            PointerPhase::Started,
            handle_center,
            None,
            true,
        ));
        ui.pointer_event(PointerEvent::touch(
            2,
            PointerPhase::Moved,
            target,
            None,
            true,
        ));
        ui.pointer_event(PointerEvent::touch(
            2,
            PointerPhase::Ended,
            target,
            None,
            true,
        ));
        let after = ui.copy_selection().unwrap_or_default();
        assert!(
            after.chars().count() > before.chars().count(),
            "dragging the end handle extends the selection: {before:?} -> {after:?}"
        );
    }

    #[test]
    fn rich_editor_touch_selection_exposes_handles_and_drags() {
        let blocks = (0..18)
            .map(|index| {
                format!(
                    "{{ kind = \"paragraph\", runs = [{{ text = \"paragraph {index:02} content\" }}] }}"
                )
            })
            .collect::<Vec<_>>()
            .join(", ");
        let document = format!(
            r##"
[data.note]
blocks = [{blocks}]

[ui]
width = 320
height = 240

[[ui.children]]
name = "editor"
role = "multiline_text_input"
text = "{{note}}"
focusable = true
width = 200
height = 70
font_size = 16
line_height = 20
background = "#102030"
color = "#ffffff"
"##
        );
        let mut ui = Ui::from_toml(&document, Size::new(320.0, 240.0));
        let editor = editor(&ui);
        ui.set_focus(Some(editor));
        let rect = *ui.rect(editor).unwrap();
        let point = Point::new(rect.origin.x + 10.0, rect.origin.y + 12.0);
        ui.pointer_event(PointerEvent::touch(
            1,
            PointerPhase::Started,
            point,
            None,
            true,
        ));
        ui.advance(0.5);
        assert_eq!(ui.touch_selection, Some(editor));
        assert!(ui.selection_handles.is_some());
        let before = ui.copy_selection().unwrap_or_default();
        assert!(before.contains("paragraph"), "word selection: {before:?}");
        let end_handle = ui.selection_handles.as_ref().unwrap().end;
        let handle_rect = *ui.rect(end_handle).unwrap();
        let center = Point::new(
            handle_rect.origin.x + handle_rect.size.width * 0.5,
            handle_rect.origin.y + handle_rect.size.height * 0.5,
        );
        let target = Point::new(rect.origin.x + 150.0, rect.origin.y + 40.0);
        ui.pointer_event(PointerEvent::touch(
            2,
            PointerPhase::Started,
            center,
            None,
            true,
        ));
        ui.pointer_event(PointerEvent::touch(
            2,
            PointerPhase::Moved,
            target,
            None,
            true,
        ));
        ui.pointer_event(PointerEvent::touch(
            2,
            PointerPhase::Ended,
            target,
            None,
            true,
        ));
        let after = ui.copy_selection().unwrap_or_default();
        assert!(
            after.chars().count() > before.chars().count(),
            "rich handle drag extends selection: {before:?} -> {after:?}"
        );
    }

    #[test]
    fn selection_commands_and_accessible_actions_edit_the_selection() {
        let document = r##"
[data]
text = "hello world"

[ui]
width = 300
height = 200

[[ui.children]]
name = "editor"
role = "text_input"
text = "{text}"
focusable = true
width = 220
height = 40
font_size = 16
background = "#102030"
color = "#ffffff"
"##;
        let mut ui = Ui::from_toml(document, Size::new(300.0, 200.0));
        let editor = editor(&ui);
        ui.set_focus(Some(editor));
        assert!(ui.select_all());
        assert!(
            ui.semantic_action(editor, SemanticAction::CopySelection)
                .is_some()
        );
        let event = ui
            .semantic_action(editor, SemanticAction::CutSelection)
            .expect("cut emits a clipboard request");
        assert!(matches!(event, UiEvent::CutRequested(_)));
        let text = ui
            .store()
            .expect(&spes_data::Path::parse("text"))
            .as_text()
            .to_string();
        assert_eq!(text, "");
        ui.store_mut().set(
            &spes_data::Path::parse("text"),
            spes_data::Value::Text("hello world".to_string()),
        );
        ui.update();
        assert!(ui.select_all());
        ui.semantic_action(editor, SemanticAction::ClearSelection);
        assert_eq!(ui.copy_selection(), None);
        ui.select_all();
        ui.invoke_action("copy", None);
        let events = ui.take_events();
        assert!(events.iter().any(|event| {
            matches!(event, UiEvent::CopyRequested(data) if data.raw_text() == Some("hello world"))
        }), "{events:?}");
        ui.invoke_action("cut", None);
        let text = ui
            .store()
            .expect(&spes_data::Path::parse("text"))
            .as_text()
            .to_string();
        assert_eq!(text, "");
        let events = ui.take_events();
        assert!(events.iter().any(|event| {
            matches!(event, UiEvent::CutRequested(data) if data.raw_text() == Some("hello world"))
        }));
        ui.invoke_action("paste", None);
        assert!(
            ui.take_events()
                .iter()
                .any(|event| matches!(event, UiEvent::PasteRequested))
        );
    }

    #[test]
    fn single_line_input_scrolls_horizontally_to_keep_caret_visible() {
        let source = r##"
            [data]
            text = "abcdefghijklmnopqrstuvwxyz0123456789 again and again and again"

            [ui]
            width = 200
            height = 100

            [[ui.children]]
            name = "field"
            role = "text_input"
            text = "{text}"
            focusable = true
            font_size = 16
            width = 80
            height = 30
            position = "absolute"
            left = 10
            top = 10
        "##;
        let mut ui = Ui::from_toml(source, Size::new(200.0, 100.0));
        let field = ui.document().find("field").unwrap();
        ui.set_focus(Some(field));
        ui.key(KeyInput::new(Key::Named(NamedKey::End), KeyState::Pressed));
        let scroll = ui.editor_horizontal_scroll(field).unwrap();
        assert!(scroll > 0.0, "horizontal scroll {scroll}");
        let rect = *ui.rect(field).unwrap();
        let caret = ui.ime_cursor_area().unwrap();
        assert!(
            caret.origin.x >= rect.origin.x && caret.right() <= rect.right() + 1.0,
            "caret {caret:?} inside input {rect:?}"
        );
        ui.key(KeyInput::new(Key::Named(NamedKey::Home), KeyState::Pressed));
        assert_eq!(ui.editor_horizontal_scroll(field).unwrap(), 0.0);
    }

    #[test]
    fn placeholder_renders_for_empty_inputs_and_masked_fields() {
        let with_placeholder = r##"
            [data]
            text = ""

            [ui]
            width = 160
            height = 60
            background = "#000000"

            [[ui.children]]
            name = "field"
            role = "password_input"
            text = "{text}"
            placeholder = "Password"
            focusable = true
            font_size = 16
            width = 120
            height = 30
            position = "absolute"
            left = 10
            top = 10
        "##;
        let empty = with_placeholder.replace("placeholder = \"Password\"", "");
        let ui = Ui::from_toml(with_placeholder, Size::new(160.0, 60.0));
        let blank = Ui::from_toml(&empty, Size::new(160.0, 60.0));
        assert!(
            ui.scene().instances().len() > blank.scene().instances().len(),
            "placeholder glyphs are painted"
        );
        let field = ui.document().find("field").unwrap();
        assert_eq!(
            ui.resolved(field).unwrap().placeholder.as_deref(),
            Some("Password")
        );
        let semantic = ui
            .semantics()
            .nodes
            .into_iter()
            .find(|node| node.id == SemanticId::Node(field))
            .unwrap();
        assert_eq!(semantic.value.as_deref(), Some(""));
    }
}
