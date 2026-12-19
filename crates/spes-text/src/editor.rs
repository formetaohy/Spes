use crate::engine::{
    ShapeBrush, TextDisplayMap, TextEngine, TextFormat, TextFormatPatch, TextTransform,
    convert_layout,
};
use parley::editing::{Cursor, Selection};
use parley::{Affinity, Layout};
use spes_geometry::{Rect, Size};
use std::ops::Range;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum EditorMotion {
    Left,
    Right,
    Up,
    Down,
    Home,
    End,
    WordLeft,
    WordRight,
    BufferStart,
    BufferEnd,
}

#[derive(Clone, Debug)]
pub struct EditorLayout {
    pub size: Size,
    pub glyphs: Vec<crate::engine::ShapedGlyph>,
    pub decorations: Vec<crate::engine::ShapedDecoration>,
    pub selection: Vec<Rect>,
    pub preedit: Vec<Rect>,
    pub caret: Option<Rect>,
}

#[derive(Clone, Debug, PartialEq)]
struct StyledRange {
    start: usize,
    end: usize,
    patch: TextFormatPatch,
}

#[derive(Clone, Debug, PartialEq)]
struct EditorSnapshot {
    content: String,
    runs: Vec<StyledRange>,
    anchor: usize,
    anchor_affinity: Affinity,
    focus: usize,
    focus_affinity: Affinity,
}

const UNDO_LIMIT: usize = 256;

pub struct TextEditor {
    format: TextFormat,
    content: String,
    width: Option<f32>,
    runs: Vec<StyledRange>,
    layout: Option<Layout<ShapeBrush>>,
    layout_dirty: bool,
    layout_font_revision: u64,
    anchor: usize,
    anchor_affinity: Affinity,
    focus: usize,
    focus_affinity: Affinity,
    preedit: Option<Range<usize>>,
    masked: bool,
    single_line: bool,
    scroll_x: f32,
    scroll_y: f32,
    revision: u64,
    undo: Vec<EditorSnapshot>,
    redo: Vec<EditorSnapshot>,
}

impl TextEditor {
    pub fn new(
        _engine: &mut TextEngine,
        text: &str,
        format: &TextFormat,
        width: Option<f32>,
    ) -> Self {
        let content = text.to_string();
        let runs = initial_runs(content.len());
        let end = content.len();
        Self {
            format: format.clone(),
            content,
            width,
            runs,
            layout: None,
            layout_dirty: true,
            layout_font_revision: 0,
            anchor: end,
            anchor_affinity: Affinity::Downstream,
            focus: end,
            focus_affinity: Affinity::Downstream,
            preedit: None,
            masked: false,
            single_line: false,
            scroll_x: 0.0,
            scroll_y: 0.0,
            revision: 1,
            undo: Vec::new(),
            redo: Vec::new(),
        }
    }

    pub fn new_rich(
        _engine: &mut TextEngine,
        spans: &[(String, TextFormat)],
        format: &TextFormat,
        width: Option<f32>,
    ) -> Self {
        let content: String = spans.iter().map(|(text, _)| text.as_str()).collect();
        let mut editor = Self {
            format: format.clone(),
            runs: initial_runs(content.len()),
            content,
            width,
            layout: None,
            layout_dirty: true,
            layout_font_revision: 0,
            anchor: 0,
            anchor_affinity: Affinity::Downstream,
            focus: 0,
            focus_affinity: Affinity::Downstream,
            preedit: None,
            masked: false,
            single_line: false,
            scroll_x: 0.0,
            scroll_y: 0.0,
            revision: 1,
            undo: Vec::new(),
            redo: Vec::new(),
        };
        editor.set_rich_text(spans, format);
        editor.anchor = editor.content.len();
        editor.focus = editor.content.len();
        editor
    }

    pub fn revision(&self) -> u64 {
        self.revision
    }

    pub fn can_undo(&self) -> bool {
        !self.undo.is_empty()
    }

    pub fn can_redo(&self) -> bool {
        !self.redo.is_empty()
    }

    fn touch(&mut self) {
        self.revision += 1;
    }

    fn snapshot(&self) -> EditorSnapshot {
        EditorSnapshot {
            content: self.content.clone(),
            runs: self.runs.clone(),
            anchor: self.anchor,
            anchor_affinity: self.anchor_affinity,
            focus: self.focus,
            focus_affinity: self.focus_affinity,
        }
    }

    fn record(&mut self) {
        self.undo.push(self.snapshot());
        if self.undo.len() > UNDO_LIMIT {
            self.undo.remove(0);
        }
        self.redo.clear();
    }

    fn restore(&mut self, snapshot: EditorSnapshot) {
        self.content = snapshot.content;
        self.runs = snapshot.runs;
        self.anchor = snapshot.anchor;
        self.anchor_affinity = snapshot.anchor_affinity;
        self.focus = snapshot.focus;
        self.focus_affinity = snapshot.focus_affinity;
        self.preedit = None;
        self.layout_dirty = true;
        self.touch();
    }

    pub fn undo(&mut self) -> bool {
        let Some(snapshot) = self.undo.pop() else {
            return false;
        };
        self.redo.push(self.snapshot());
        self.restore(snapshot);
        true
    }

    pub fn redo(&mut self) -> bool {
        let Some(snapshot) = self.redo.pop() else {
            return false;
        };
        self.undo.push(self.snapshot());
        self.restore(snapshot);
        true
    }

    pub fn run_patches(&self) -> Vec<(Range<usize>, TextFormatPatch)> {
        self.runs
            .iter()
            .map(|run| (run.start..run.end, run.patch.clone()))
            .collect()
    }

    pub fn format(&self) -> &TextFormat {
        &self.format
    }

    pub fn content(&self) -> &str {
        &self.content
    }

    pub fn has_preedit(&self) -> bool {
        self.preedit.is_some()
    }

    pub fn masked(&self) -> bool {
        self.masked
    }

    pub fn scroll_y(&self) -> f32 {
        self.scroll_y
    }

    pub fn set_scroll_y(&mut self, scroll_y: f32) -> bool {
        assert!(
            scroll_y.is_finite() && scroll_y >= 0.0,
            "the editor scroll offset is finite and non-negative"
        );
        if self.scroll_y == scroll_y {
            return false;
        }
        self.scroll_y = scroll_y;
        self.touch();
        true
    }

    pub fn scroll_x(&self) -> f32 {
        self.scroll_x
    }

    pub fn set_scroll_x(&mut self, scroll_x: f32) -> bool {
        assert!(
            scroll_x.is_finite() && scroll_x >= 0.0,
            "the editor horizontal scroll offset is finite and non-negative"
        );
        if self.scroll_x == scroll_x {
            return false;
        }
        self.scroll_x = scroll_x;
        self.touch();
        true
    }

    pub fn single_line(&self) -> bool {
        self.single_line
    }

    pub fn set_single_line(&mut self, single_line: bool) -> bool {
        if self.single_line == single_line {
            return false;
        }
        self.single_line = single_line;
        self.layout_dirty = true;
        self.touch();
        true
    }

    pub fn set_masked(&mut self, masked: bool) -> bool {
        if self.masked == masked {
            return false;
        }
        self.masked = masked;
        self.layout_dirty = true;
        self.touch();
        true
    }

    fn display_map(&self) -> Option<TextDisplayMap> {
        TextDisplayMap::new(&self.content, self.format.transform, self.masked)
    }

    pub fn has_selection(&self) -> bool {
        self.anchor != self.focus
    }

    pub fn selection_offsets(&self) -> (usize, usize) {
        (self.anchor, self.focus)
    }

    pub fn set_selection_offsets(&mut self, anchor: usize, focus: usize) {
        assert!(
            anchor <= self.content.len()
                && focus <= self.content.len()
                && self.content.is_char_boundary(anchor)
                && self.content.is_char_boundary(focus),
            "selection offsets lie on text boundaries"
        );
        if self.anchor != anchor || self.focus != focus {
            self.anchor = anchor;
            self.focus = focus;
            self.anchor_affinity = Affinity::Downstream;
            self.focus_affinity = Affinity::Downstream;
            self.touch();
        }
    }

    pub fn selection_range(&self) -> Option<Range<usize>> {
        (self.anchor != self.focus)
            .then(|| self.anchor.min(self.focus)..self.anchor.max(self.focus))
    }

    pub fn formatted_spans(&self) -> Vec<(String, TextFormat)> {
        self.runs
            .iter()
            .map(|run| {
                let mut format = self.format.clone();
                run.patch.apply(&mut format);
                (self.content[run.start..run.end].to_string(), format)
            })
            .collect()
    }

    pub fn format_at(&self, index: usize) -> TextFormat {
        let mut format = self.format.clone();
        self.patch_at(index).apply(&mut format);
        format
    }

    pub fn set_text(&mut self, _engine: &mut TextEngine, text: &str) -> bool {
        if self.content == text {
            return false;
        }
        self.preedit = None;
        self.content = text.to_string();
        self.runs = initial_runs(self.content.len());
        self.anchor = self.content.len();
        self.anchor_affinity = Affinity::Downstream;
        self.focus = self.content.len();
        self.focus_affinity = Affinity::Downstream;
        self.layout_dirty = true;
        self.undo.clear();
        self.redo.clear();
        self.touch();
        true
    }

    pub fn set_rich_text(&mut self, spans: &[(String, TextFormat)], format: &TextFormat) -> bool {
        let content: String = spans.iter().map(|(text, _)| text.as_str()).collect();
        let mut runs = Vec::new();
        let mut offset = 0;
        for (text, span_format) in spans {
            let end = offset + text.len();
            if end > offset {
                runs.push(StyledRange {
                    start: offset,
                    end,
                    patch: TextFormatPatch::diff(format, span_format),
                });
            }
            offset = end;
        }
        let runs = normalize_runs(runs, content.len());
        let changed = self.content != content || self.runs != runs || self.format != *format;
        let content_changed = self.content != content;
        self.content = content;
        self.runs = runs;
        self.format = format.clone();
        self.preedit = None;
        if content_changed {
            self.anchor = self.content.len();
            self.anchor_affinity = Affinity::Downstream;
            self.focus = self.content.len();
            self.focus_affinity = Affinity::Downstream;
            self.undo.clear();
            self.redo.clear();
        } else {
            self.anchor = self.anchor.min(self.content.len());
            self.focus = self.focus.min(self.content.len());
        }
        self.layout_dirty = true;
        if changed {
            self.touch();
        }
        changed
    }

    pub fn set_format(&mut self, _engine: &mut TextEngine, format: &TextFormat) {
        if &self.format == format {
            return;
        }
        self.format = format.clone();
        self.layout_dirty = true;
        self.touch();
    }

    pub fn apply_patch(&mut self, patch: &TextFormatPatch) -> bool {
        let Some(range) = self.selection_range() else {
            return false;
        };
        let mut next = Vec::new();
        for run in &self.runs {
            if run.end <= range.start || run.start >= range.end {
                next.push(run.clone());
                continue;
            }
            if run.start < range.start {
                next.push(StyledRange {
                    start: run.start,
                    end: range.start,
                    patch: run.patch.clone(),
                });
            }
            let mut merged = run.patch.clone();
            merged.merge(patch);
            next.push(StyledRange {
                start: run.start.max(range.start),
                end: run.end.min(range.end),
                patch: merged,
            });
            if run.end > range.end {
                next.push(StyledRange {
                    start: range.end,
                    end: run.end,
                    patch: run.patch.clone(),
                });
            }
        }
        next.sort_by_key(|run| run.start);
        let next = normalize_runs(next, self.content.len());
        if next != self.runs {
            self.record();
            self.runs = next;
            self.layout_dirty = true;
            self.touch();
        }
        true
    }

    pub fn clear_formatting(&mut self) -> bool {
        let Some(range) = self.selection_range() else {
            return false;
        };
        let mut next = Vec::new();
        for run in &self.runs {
            if run.end <= range.start || run.start >= range.end {
                next.push(run.clone());
                continue;
            }
            if run.start < range.start {
                next.push(StyledRange {
                    start: run.start,
                    end: range.start,
                    patch: run.patch.clone(),
                });
            }
            let start = run.start.max(range.start);
            let end = run.end.min(range.end);
            if start < end {
                next.push(StyledRange {
                    start,
                    end,
                    patch: TextFormatPatch::default(),
                });
            }
            if run.end > range.end {
                next.push(StyledRange {
                    start: range.end,
                    end: run.end,
                    patch: run.patch.clone(),
                });
            }
        }
        let next = normalize_runs(next, self.content.len());
        if next == self.runs {
            return false;
        }
        self.record();
        self.runs = next;
        self.layout_dirty = true;
        self.touch();
        true
    }

    pub fn insert(&mut self, text: &str) -> bool {
        if text.is_empty() {
            return false;
        }
        let range = self.selection_range().unwrap_or(self.focus..self.focus);
        self.preedit = None;
        self.record();
        let start = range.start;
        self.replace(start, range.end, text);
        self.anchor = start + text.len();
        self.anchor_affinity = Affinity::Downstream;
        self.focus = self.anchor;
        self.focus_affinity = Affinity::Downstream;
        self.touch();
        true
    }

    pub fn insert_rich(&mut self, spans: &[(String, TextFormat)]) -> bool {
        let content: String = spans.iter().map(|(text, _)| text.as_str()).collect();
        if content.is_empty() {
            return false;
        }
        let range = self.selection_range().unwrap_or(self.focus..self.focus);
        let start = range.start;
        let end = range.end;
        let inherited = self.patch_at(start);
        self.preedit = None;
        self.record();
        let removed = end - start;
        let inserted = content.len();
        let new_len = self.content.len() - removed + inserted;
        self.content.replace_range(range, &content);
        let mut next = Vec::new();
        for run in self.runs.drain(..) {
            if run.end <= start {
                next.push(run);
                continue;
            }
            if run.start >= end {
                next.push(StyledRange {
                    start: run.start - removed + inserted,
                    end: run.end - removed + inserted,
                    patch: run.patch,
                });
                continue;
            }
            if run.start < start {
                next.push(StyledRange {
                    start: run.start,
                    end: start,
                    patch: run.patch.clone(),
                });
            }
            if run.end > end {
                next.push(StyledRange {
                    start: start + inserted,
                    end: run.end - removed + inserted,
                    patch: run.patch,
                });
            }
        }
        let mut offset = start;
        if spans.is_empty() {
            next.push(StyledRange {
                start,
                end: start + inserted,
                patch: inherited,
            });
        } else {
            for (text, format) in spans {
                let span_end = offset + text.len();
                if span_end > offset {
                    next.push(StyledRange {
                        start: offset,
                        end: span_end,
                        patch: TextFormatPatch::diff(&self.format, format),
                    });
                }
                offset = span_end;
            }
        }
        next.sort_by_key(|run| run.start);
        self.runs = normalize_runs(next, new_len);
        self.layout_dirty = true;
        self.anchor = start + inserted;
        self.anchor_affinity = Affinity::Downstream;
        self.focus = self.anchor;
        self.focus_affinity = Affinity::Downstream;
        self.touch();
        true
    }

    pub fn backspace(&mut self, engine: &mut TextEngine) -> bool {
        if let Some(range) = self.selection_range() {
            self.preedit = None;
            self.record();
            self.replace(range.start, range.end, "");
            self.anchor = range.start;
            self.anchor_affinity = Affinity::Downstream;
            self.focus = range.start;
            self.focus_affinity = Affinity::Downstream;
            self.touch();
            return true;
        }
        if self.focus == 0 {
            return false;
        }
        self.ensure_layout(engine);
        let map = self.display_map();
        let focus_display = map
            .as_ref()
            .map_or(self.focus, |mask| mask.to_display(self.focus));
        let (previous_index, previous_affinity) = {
            let layout = self.layout.as_ref().expect("the editor layout exists");
            let previous = Cursor::from_byte_index(layout, focus_display, self.focus_affinity)
                .previous_visual(layout);
            (previous.index(), previous.affinity())
        };
        let previous_index = map
            .as_ref()
            .map_or(previous_index, |mask| mask.to_real(previous_index));
        if previous_index == self.focus {
            return false;
        }
        self.preedit = None;
        self.record();
        self.replace(previous_index, self.focus, "");
        self.anchor = previous_index;
        self.anchor_affinity = previous_affinity;
        self.focus = previous_index;
        self.focus_affinity = previous_affinity;
        self.touch();
        true
    }

    pub fn delete(&mut self, engine: &mut TextEngine) -> bool {
        if let Some(range) = self.selection_range() {
            self.preedit = None;
            self.record();
            self.replace(range.start, range.end, "");
            self.anchor = range.start;
            self.anchor_affinity = Affinity::Downstream;
            self.focus = range.start;
            self.focus_affinity = Affinity::Downstream;
            self.touch();
            return true;
        }
        if self.focus >= self.content.len() {
            return false;
        }
        self.ensure_layout(engine);
        let map = self.display_map();
        let focus_display = map
            .as_ref()
            .map_or(self.focus, |mask| mask.to_display(self.focus));
        let next_index = {
            let layout = self.layout.as_ref().expect("the editor layout exists");
            Cursor::from_byte_index(layout, focus_display, self.focus_affinity)
                .next_visual(layout)
                .index()
        };
        let next_index = map
            .as_ref()
            .map_or(next_index, |mask| mask.to_real(next_index));
        if next_index == self.focus {
            return false;
        }
        self.preedit = None;
        self.record();
        self.replace(self.focus, next_index, "");
        self.anchor = self.focus;
        self.anchor_affinity = Affinity::Downstream;
        self.focus_affinity = Affinity::Downstream;
        self.touch();
        true
    }

    pub fn delete_word_backward(&mut self, engine: &mut TextEngine) -> bool {
        if let Some(range) = self.selection_range() {
            self.preedit = None;
            self.record();
            self.replace(range.start, range.end, "");
            self.anchor = range.start;
            self.anchor_affinity = Affinity::Downstream;
            self.focus = range.start;
            self.focus_affinity = Affinity::Downstream;
            self.touch();
            return true;
        }
        if self.focus == 0 {
            return false;
        }
        self.ensure_layout(engine);
        let map = self.display_map();
        let focus_display = map
            .as_ref()
            .map_or(self.focus, |mask| mask.to_display(self.focus));
        let previous_index = {
            let layout = self.layout.as_ref().expect("the editor layout exists");
            Cursor::from_byte_index(layout, focus_display, self.focus_affinity)
                .previous_visual_word(layout)
                .index()
        };
        let previous_index = map
            .as_ref()
            .map_or(previous_index, |mask| mask.to_real(previous_index));
        if previous_index >= self.focus {
            return false;
        }
        self.preedit = None;
        self.record();
        self.replace(previous_index, self.focus, "");
        self.anchor = previous_index;
        self.anchor_affinity = Affinity::Downstream;
        self.focus = previous_index;
        self.focus_affinity = Affinity::Downstream;
        self.touch();
        true
    }

    pub fn delete_word_forward(&mut self, engine: &mut TextEngine) -> bool {
        if let Some(range) = self.selection_range() {
            self.preedit = None;
            self.record();
            self.replace(range.start, range.end, "");
            self.anchor = range.start;
            self.anchor_affinity = Affinity::Downstream;
            self.focus = range.start;
            self.focus_affinity = Affinity::Downstream;
            self.touch();
            return true;
        }
        if self.focus >= self.content.len() {
            return false;
        }
        self.ensure_layout(engine);
        let map = self.display_map();
        let focus_display = map
            .as_ref()
            .map_or(self.focus, |mask| mask.to_display(self.focus));
        let next_index = {
            let layout = self.layout.as_ref().expect("the editor layout exists");
            Cursor::from_byte_index(layout, focus_display, self.focus_affinity)
                .next_visual_word(layout)
                .index()
        };
        let next_index = map
            .as_ref()
            .map_or(next_index, |mask| mask.to_real(next_index));
        if next_index <= self.focus {
            return false;
        }
        self.preedit = None;
        self.record();
        self.replace(self.focus, next_index, "");
        self.anchor = self.focus;
        self.anchor_affinity = Affinity::Downstream;
        self.focus_affinity = Affinity::Downstream;
        self.touch();
        true
    }

    pub fn enter(&mut self, _engine: &mut TextEngine) -> bool {
        self.insert("\n")
    }

    pub fn move_cursor(&mut self, engine: &mut TextEngine, motion: EditorMotion, extend: bool) {
        self.ensure_layout(engine);
        let map = self.display_map();
        let display_len = map
            .as_ref()
            .map_or(self.content.len(), |mask| mask.display.len());
        let anchor_display = map
            .as_ref()
            .map_or(self.anchor, |mask| mask.to_display(self.anchor));
        let focus_display = map
            .as_ref()
            .map_or(self.focus, |mask| mask.to_display(self.focus));
        let layout = self.layout.as_ref().expect("the editor layout exists");
        let selection = Selection::new(
            Cursor::from_byte_index(layout, anchor_display, self.anchor_affinity),
            Cursor::from_byte_index(layout, focus_display, self.focus_affinity),
        );
        let next = match motion {
            EditorMotion::Left => selection.previous_visual(layout, extend),
            EditorMotion::Right => selection.next_visual(layout, extend),
            EditorMotion::Up => selection.previous_line(layout, extend),
            EditorMotion::Down => selection.next_line(layout, extend),
            EditorMotion::Home => selection.line_start(layout, extend),
            EditorMotion::End => selection.line_end(layout, extend),
            EditorMotion::WordLeft => selection.previous_visual_word(layout, extend),
            EditorMotion::WordRight => selection.next_visual_word(layout, extend),
            EditorMotion::BufferStart => {
                let cursor = Cursor::from_byte_index(layout, 0, Affinity::Downstream);
                if extend {
                    selection.extend(cursor)
                } else {
                    Selection::new(cursor, cursor)
                }
            }
            EditorMotion::BufferEnd => {
                let cursor = Cursor::from_byte_index(layout, display_len, Affinity::Downstream);
                if extend {
                    selection.extend(cursor)
                } else {
                    Selection::new(cursor, cursor)
                }
            }
        };
        let anchor_display = next.anchor().index();
        let anchor_affinity = next.anchor().affinity();
        let focus_display = next.focus().index();
        let focus_affinity = next.focus().affinity();
        let anchor = map
            .as_ref()
            .map_or(anchor_display, |mask| mask.to_real(anchor_display));
        let focus = map
            .as_ref()
            .map_or(focus_display, |mask| mask.to_real(focus_display));
        if anchor != self.anchor
            || focus != self.focus
            || anchor_affinity != self.anchor_affinity
            || focus_affinity != self.focus_affinity
        {
            self.anchor = anchor;
            self.anchor_affinity = anchor_affinity;
            self.focus = focus;
            self.focus_affinity = focus_affinity;
            self.touch();
        }
    }

    pub fn click(&mut self, engine: &mut TextEngine, x: f32, y: f32, width: f32) {
        self.set_width(width);
        self.ensure_layout(engine);
        let map = self.display_map();
        let cursor = {
            let layout = self.layout.as_ref().expect("the editor layout exists");
            Cursor::from_point(layout, x, y)
        };
        let index = map
            .as_ref()
            .map_or(cursor.index(), |mask| mask.to_real(cursor.index()));
        let affinity = cursor.affinity();
        if self.anchor != index
            || self.focus != index
            || self.anchor_affinity != affinity
            || self.focus_affinity != affinity
        {
            self.anchor = index;
            self.anchor_affinity = affinity;
            self.focus = index;
            self.focus_affinity = affinity;
            self.touch();
        }
    }

    pub fn offset_at(&mut self, engine: &mut TextEngine, x: f32, y: f32, width: f32) -> usize {
        self.set_width(width);
        self.ensure_layout(engine);
        let map = self.display_map();
        let index = {
            let layout = self.layout.as_ref().expect("the editor layout exists");
            Cursor::from_point(layout, x, y).index()
        };
        map.as_ref().map_or(index, |mask| mask.to_real(index))
    }

    pub fn selection_bounds(
        &mut self,
        engine: &mut TextEngine,
        expected: &str,
        format: &TextFormat,
        width: f32,
    ) -> Option<(Rect, Rect)> {
        let _ = self.layout(engine, expected, format, Some(width));
        let range = self.selection_range()?;
        let map = self.display_map();
        let start = map
            .as_ref()
            .map_or(range.start, |mask| mask.to_display(range.start));
        let end = map
            .as_ref()
            .map_or(range.end, |mask| mask.to_display(range.end));
        let layout = self.layout.as_ref()?;
        let start_cursor = Cursor::from_byte_index(layout, start, Affinity::Downstream);
        let end_cursor = Cursor::from_byte_index(layout, end, Affinity::Downstream);
        Some((
            rect_from_bbox(start_cursor.geometry(layout, 1.0)),
            rect_from_bbox(end_cursor.geometry(layout, 1.0)),
        ))
    }

    pub fn drag(&mut self, engine: &mut TextEngine, x: f32, y: f32, width: f32) {
        self.set_width(width);
        self.ensure_layout(engine);
        let map = self.display_map();
        let cursor = {
            let layout = self.layout.as_ref().expect("the editor layout exists");
            Cursor::from_point(layout, x, y)
        };
        let index = map
            .as_ref()
            .map_or(cursor.index(), |mask| mask.to_real(cursor.index()));
        let affinity = cursor.affinity();
        if self.focus != index || self.focus_affinity != affinity {
            self.focus = index;
            self.focus_affinity = affinity;
            self.touch();
        }
    }

    pub fn select_word_at(&mut self, engine: &mut TextEngine, x: f32, y: f32, width: f32) {
        self.set_width(width);
        self.ensure_layout(engine);
        let map = self.display_map();
        let (anchor, focus) = {
            let layout = self.layout.as_ref().expect("the editor layout exists");
            let selection = Selection::word_from_point(layout, x, y);
            (selection.anchor(), selection.focus())
        };
        let anchor = map
            .as_ref()
            .map_or((anchor.index(), anchor.affinity()), |mask| {
                (mask.to_real(anchor.index()), anchor.affinity())
            });
        let focus = map
            .as_ref()
            .map_or((focus.index(), focus.affinity()), |mask| {
                (mask.to_real(focus.index()), focus.affinity())
            });
        self.set_selection_cursors(anchor, focus);
    }

    pub fn select_line_at(&mut self, engine: &mut TextEngine, x: f32, y: f32, width: f32) {
        self.set_width(width);
        self.ensure_layout(engine);
        let map = self.display_map();
        let (anchor, focus) = {
            let layout = self.layout.as_ref().expect("the editor layout exists");
            let selection = Selection::hard_line_from_point(layout, x, y);
            (selection.anchor(), selection.focus())
        };
        let anchor = map
            .as_ref()
            .map_or((anchor.index(), anchor.affinity()), |mask| {
                (mask.to_real(anchor.index()), anchor.affinity())
            });
        let focus = map
            .as_ref()
            .map_or((focus.index(), focus.affinity()), |mask| {
                (mask.to_real(focus.index()), focus.affinity())
            });
        self.set_selection_cursors(anchor, focus);
    }

    fn set_selection_cursors(
        &mut self,
        (anchor_index, anchor_affinity): (usize, Affinity),
        (focus_index, focus_affinity): (usize, Affinity),
    ) {
        if self.anchor != anchor_index
            || self.focus != focus_index
            || self.anchor_affinity != anchor_affinity
            || self.focus_affinity != focus_affinity
        {
            self.anchor = anchor_index;
            self.anchor_affinity = anchor_affinity;
            self.focus = focus_index;
            self.focus_affinity = focus_affinity;
            self.touch();
        }
    }

    pub fn clear_selection(&mut self, _engine: &mut TextEngine) {
        if self.focus != self.anchor || self.focus_affinity != self.anchor_affinity {
            self.focus = self.anchor;
            self.focus_affinity = self.anchor_affinity;
            self.touch();
        }
    }

    pub fn select_all(&mut self) {
        if self.anchor != 0
            || self.focus != self.content.len()
            || self.anchor_affinity != Affinity::Downstream
            || self.focus_affinity != Affinity::Downstream
        {
            self.anchor = 0;
            self.anchor_affinity = Affinity::Downstream;
            self.focus = self.content.len();
            self.focus_affinity = Affinity::Downstream;
            self.touch();
        }
    }

    pub fn select(&mut self, range: Range<usize>) {
        assert!(
            range.start <= range.end
                && range.end <= self.content.len()
                && self.content.is_char_boundary(range.start)
                && self.content.is_char_boundary(range.end),
            "the selection range lies on text boundaries"
        );
        if self.anchor != range.start
            || self.focus != range.end
            || self.anchor_affinity != Affinity::Downstream
            || self.focus_affinity != Affinity::Downstream
        {
            self.anchor = range.start;
            self.anchor_affinity = Affinity::Downstream;
            self.focus = range.end;
            self.focus_affinity = Affinity::Downstream;
            self.touch();
        }
    }

    pub fn copy_selection(&self) -> Option<String> {
        let range = self.selection_range()?;
        self.content
            .get(range)
            .filter(|text| !text.is_empty())
            .map(str::to_string)
    }

    pub fn cut_selection(&mut self) -> Option<String> {
        let selected = self.copy_selection()?;
        let range = self.selection_range().expect("the selection is non-empty");
        self.preedit = None;
        self.record();
        self.replace(range.start, range.end, "");
        self.anchor = range.start;
        self.anchor_affinity = Affinity::Downstream;
        self.focus = range.start;
        self.focus_affinity = Affinity::Downstream;
        self.touch();
        Some(selected)
    }

    pub fn set_preedit(&mut self, text: &str) {
        if let Some(range) = self.preedit.take() {
            self.replace(range.start, range.end, "");
            self.anchor = range.start;
            self.anchor_affinity = Affinity::Downstream;
            self.focus = range.start;
            self.focus_affinity = Affinity::Downstream;
        } else if let Some(range) = self.selection_range() {
            self.replace(range.start, range.end, "");
            self.anchor = range.start;
            self.anchor_affinity = Affinity::Downstream;
            self.focus = range.start;
            self.focus_affinity = Affinity::Downstream;
        }
        let start = self.focus;
        if text.is_empty() {
            self.touch();
            return;
        }
        self.replace(start, start, text);
        self.focus = start + text.len();
        self.focus_affinity = Affinity::Downstream;
        self.anchor = self.focus;
        self.anchor_affinity = Affinity::Downstream;
        self.preedit = Some(start..self.focus);
        self.touch();
    }

    pub fn cancel_preedit(&mut self) -> bool {
        let Some(range) = self.preedit.take() else {
            return false;
        };
        self.replace(range.start, range.end, "");
        self.anchor = range.start;
        self.anchor_affinity = Affinity::Downstream;
        self.focus = range.start;
        self.focus_affinity = Affinity::Downstream;
        self.touch();
        true
    }

    pub fn finish_preedit(&mut self) -> bool {
        let finished = self.preedit.take().is_some();
        if finished {
            self.touch();
        }
        finished
    }

    pub fn layout(
        &mut self,
        engine: &mut TextEngine,
        expected: &str,
        format: &TextFormat,
        width: Option<f32>,
    ) -> EditorLayout {
        self.set_format(engine, format);
        if self.preedit.is_none() && self.content != expected {
            self.set_text(engine, expected);
        }
        if self.width != width {
            self.width = width;
            self.layout_dirty = true;
        }
        self.ensure_layout(engine);
        let map = self.display_map();
        let layout = self.layout.as_ref().expect("the editor layout exists");
        let shaped = convert_layout(layout);
        let anchor_display = map
            .as_ref()
            .map_or(self.anchor, |mask| mask.to_display(self.anchor));
        let focus_display = map
            .as_ref()
            .map_or(self.focus, |mask| mask.to_display(self.focus));
        let anchor = Cursor::from_byte_index(layout, anchor_display, self.anchor_affinity);
        let focus = Cursor::from_byte_index(layout, focus_display, self.focus_affinity);
        let selection = Selection::new(anchor, focus);
        let mut selection_rects = Vec::new();
        selection.geometry_with(layout, |rect, _| {
            selection_rects.push(rect_from_bbox(rect));
        });
        let mut preedit_rects = Vec::new();
        if let Some(range) = self.preedit.clone() {
            let start = map
                .as_ref()
                .map_or(range.start, |mask| mask.to_display(range.start));
            let end = map
                .as_ref()
                .map_or(range.end, |mask| mask.to_display(range.end));
            let preedit = Selection::new(
                Cursor::from_byte_index(layout, start, Affinity::Downstream),
                Cursor::from_byte_index(layout, end, Affinity::Downstream),
            );
            preedit.geometry_with(layout, |rect, _| {
                preedit_rects.push(rect_from_bbox(rect));
            });
        }
        let caret = rect_from_bbox(selection.focus().geometry(layout, 1.0));
        EditorLayout {
            size: shaped.size,
            glyphs: shaped.glyphs,
            decorations: shaped.decorations,
            selection: selection_rects,
            preedit: preedit_rects,
            caret: Some(caret),
        }
    }

    pub fn spelling_rects(
        &mut self,
        engine: &mut TextEngine,
        expected: &str,
        format: &TextFormat,
        width: f32,
        start: usize,
        end: usize,
    ) -> Vec<Rect> {
        self.range_rects(engine, expected, format, width, start, end)
    }

    pub fn range_rects(
        &mut self,
        engine: &mut TextEngine,
        expected: &str,
        format: &TextFormat,
        width: f32,
        start: usize,
        end: usize,
    ) -> Vec<Rect> {
        if self.masked || self.content != expected || start >= end || end > self.content.len() {
            return Vec::new();
        }
        self.set_format(engine, format);
        self.set_width(width);
        self.ensure_layout(engine);
        let layout = self.layout.as_ref().expect("the editor layout exists");
        let start = clamp_boundary(&self.content, start);
        let end = clamp_boundary(&self.content, end);
        if start >= end {
            return Vec::new();
        }
        let map = self.display_map();
        let start = map.as_ref().map_or(start, |map| map.to_display(start));
        let end = map.as_ref().map_or(end, |map| map.to_display(end));
        let selection = Selection::new(
            Cursor::from_byte_index(layout, start, Affinity::Downstream),
            Cursor::from_byte_index(layout, end, Affinity::Downstream),
        );
        let mut rects = Vec::new();
        selection.geometry_with(layout, |bbox, _| {
            rects.push(rect_from_bbox(bbox));
        });
        rects
    }

    fn ensure_layout(&mut self, engine: &mut TextEngine) {
        if self.layout_font_revision != engine.font_revision() {
            self.layout_font_revision = engine.font_revision();
            self.layout_dirty = true;
        }
        if !self.layout_dirty && self.layout.is_some() {
            return;
        }
        self.layout_dirty = false;
        let max_width = if self.single_line { None } else { self.width };
        if let Some(map) = TextDisplayMap::new(&self.content, self.format.transform, self.masked) {
            if self.masked {
                let mut format = self.format.clone();
                format.transform = TextTransform::NONE;
                let layout = engine.build_layout(&[(&map.display, &format)], max_width);
                self.layout = Some(layout);
                return;
            }
            let spans: Vec<(String, TextFormat)> = if self.content.is_empty() {
                let mut format = self.format.clone();
                format.transform = TextTransform::NONE;
                vec![(String::new(), format)]
            } else {
                self.runs
                    .iter()
                    .filter_map(|run| {
                        let start = map.to_display(run.start);
                        let end = if run.end >= self.content.len() {
                            map.display.len()
                        } else {
                            map.to_display(run.end)
                        };
                        if end <= start {
                            return None;
                        }
                        let mut format = self.format.clone();
                        run.patch.apply(&mut format);
                        format.transform = TextTransform::NONE;
                        Some((map.display[start..end].to_string(), format))
                    })
                    .collect()
            };
            let borrowed: Vec<(&str, &TextFormat)> = spans
                .iter()
                .map(|(text, format)| (text.as_str(), format))
                .collect();
            self.layout = Some(engine.build_layout(&borrowed, max_width));
            return;
        }
        let spans: Vec<(String, TextFormat)> = if self.content.is_empty() {
            vec![(String::new(), self.format.clone())]
        } else {
            self.runs
                .iter()
                .map(|run| {
                    let mut format = self.format.clone();
                    run.patch.apply(&mut format);
                    (self.content[run.start..run.end].to_string(), format)
                })
                .collect()
        };
        let borrowed: Vec<(&str, &TextFormat)> = spans
            .iter()
            .map(|(text, format)| (text.as_str(), format))
            .collect();
        self.layout = Some(engine.build_layout(&borrowed, max_width));
    }

    fn set_width(&mut self, width: f32) {
        let next = Some(width);
        if self.width != next {
            self.width = next;
            self.layout_dirty = true;
        }
    }

    fn patch_at(&self, index: usize) -> TextFormatPatch {
        if self.runs.is_empty() {
            return TextFormatPatch::default();
        }
        let index = index.min(self.content.len());
        if index == 0 {
            return self.runs[0].patch.clone();
        }
        let target = index;
        for run in &self.runs {
            if run.start < target && target <= run.end {
                return run.patch.clone();
            }
        }
        self.runs
            .last()
            .expect("the editor has style runs")
            .patch
            .clone()
    }

    fn replace(&mut self, start: usize, end: usize, text: &str) {
        assert!(
            start <= end && end <= self.content.len(),
            "the replaced range lies within the text"
        );
        let inherited = self.patch_at(start);
        let removed = end - start;
        let inserted = text.len();
        let new_len = self.content.len() - removed + inserted;
        self.content.replace_range(start..end, text);
        let mut next = Vec::new();
        for run in self.runs.drain(..) {
            if run.end <= start {
                next.push(run);
                continue;
            }
            if run.start >= end {
                next.push(StyledRange {
                    start: run.start - removed + inserted,
                    end: run.end - removed + inserted,
                    patch: run.patch,
                });
                continue;
            }
            if run.start < start {
                next.push(StyledRange {
                    start: run.start,
                    end: start,
                    patch: run.patch.clone(),
                });
            }
            if run.end > end {
                next.push(StyledRange {
                    start: start + inserted,
                    end: run.end - removed + inserted,
                    patch: run.patch,
                });
            }
        }
        if inserted > 0 {
            next.push(StyledRange {
                start,
                end: start + inserted,
                patch: inherited,
            });
        }
        next.sort_by_key(|run| run.start);
        self.runs = normalize_runs(next, new_len);
        self.layout_dirty = true;
    }
}

fn initial_runs(len: usize) -> Vec<StyledRange> {
    if len == 0 {
        Vec::new()
    } else {
        vec![StyledRange {
            start: 0,
            end: len,
            patch: TextFormatPatch::default(),
        }]
    }
}

fn normalize_runs(mut runs: Vec<StyledRange>, len: usize) -> Vec<StyledRange> {
    runs.retain(|run| run.start < run.end);
    if len == 0 {
        assert!(runs.is_empty(), "empty text carries no style runs");
        return runs;
    }
    runs.sort_by_key(|run| run.start);
    let mut out: Vec<StyledRange> = Vec::new();
    let mut cursor = 0;
    for run in runs {
        assert_eq!(
            run.start, cursor,
            "style runs cover the text without gaps or overlaps"
        );
        if let Some(last) = out.last_mut()
            && last.patch == run.patch
        {
            last.end = run.end;
        } else {
            out.push(run);
        }
        cursor = out.last().expect("a run was pushed").end;
    }
    assert_eq!(cursor, len, "style runs cover the whole text");
    out
}

fn clamp_boundary(text: &str, mut offset: usize) -> usize {
    offset = offset.min(text.len());
    while offset > 0 && !text.is_char_boundary(offset) {
        offset -= 1;
    }
    offset
}

fn rect_from_bbox(bbox: parley::BoundingBox) -> Rect {
    Rect::new(
        bbox.x0 as f32,
        bbox.y0 as f32,
        (bbox.x1 - bbox.x0) as f32,
        (bbox.y1 - bbox.y0) as f32,
    )
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::engine::TextDirection;

    fn format(size: f32) -> TextFormat {
        TextFormat {
            size,
            ..TextFormat::default()
        }
    }

    #[test]
    fn bidi_clicks_motion_selection_and_caret_geometry() {
        let mut engine = TextEngine::new();
        let rtl = TextFormat {
            direction: TextDirection::Rtl,
            ..format(20.0)
        };
        let text = "مرحبا";
        let mut editor = TextEditor::new(&mut engine, text, &rtl, Some(200.0));
        let layout = editor.layout(&mut engine, text, &rtl, Some(200.0));
        let y = layout.size.height * 0.5;
        editor.click(&mut engine, 199.5, y, 200.0);
        assert!(
            editor.focus <= 2,
            "right edge is the logical start in RTL: {}",
            editor.focus
        );
        editor.click(&mut engine, 0.5, y, 200.0);
        assert_eq!(
            editor.focus,
            text.len(),
            "left edge is the logical end in RTL"
        );
        editor.move_cursor(&mut engine, EditorMotion::BufferStart, false);
        assert_eq!(editor.focus, 0);
        let limit = text.chars().count() + 2;
        let mut steps = 0;
        while editor.focus < text.len() && steps < limit {
            editor.move_cursor(&mut engine, EditorMotion::Left, false);
            steps += 1;
        }
        assert_eq!(editor.focus, text.len());
        editor.select(0..text.len());
        let selected = editor.layout(&mut engine, text, &rtl, Some(200.0));
        assert!(!selected.selection.is_empty());
        assert!(
            selected
                .selection
                .iter()
                .all(|rect| rect.size.height > 0.0 && rect.size.width >= 0.0)
        );
        assert!(selected.caret.is_some());

        let mixed_format = format(20.0);
        let mixed = "abc مرحبا def";
        let mut mixed_editor = TextEditor::new(&mut engine, mixed, &mixed_format, None);
        let mixed_layout = mixed_editor.layout(&mut engine, mixed, &mixed_format, Some(220.0));
        let line_height = mixed_layout.size.height;
        let mut saw_upstream = false;
        for step in 0..=48 {
            let x = 220.0 * step as f32 / 48.0;
            mixed_editor.click(&mut engine, x, line_height * 0.5, 220.0);
            assert!(mixed.is_char_boundary(mixed_editor.focus));
            saw_upstream |= mixed_editor.focus_affinity == Affinity::Upstream;
            let first = mixed_editor.layout(&mut engine, mixed, &mixed_format, Some(220.0));
            let second = mixed_editor.layout(&mut engine, mixed, &mixed_format, Some(220.0));
            assert_eq!(first.caret, second.caret);
            assert_eq!(first.selection, second.selection);
        }
        assert!(
            saw_upstream,
            "bidi boundary clicks retain upstream affinity"
        );
        mixed_editor.move_cursor(&mut engine, EditorMotion::BufferEnd, false);
        mixed_editor.move_cursor(&mut engine, EditorMotion::BufferStart, false);
        mixed_editor.move_cursor(&mut engine, EditorMotion::WordRight, true);
        let layout = mixed_editor.layout(&mut engine, mixed, &mixed_format, Some(220.0));
        assert!(!layout.selection.is_empty());
    }

    #[test]
    fn ime_preedit_preserves_character_boundaries_and_selection_geometry() {
        let mut engine = TextEngine::new();
        let base = format(20.0);
        let mut editor = TextEditor::new(&mut engine, "abcd", &base, Some(160.0));
        editor.select(1..3);
        editor.set_preedit("你好");
        assert_eq!(editor.content(), "a你好d");
        assert!(editor.has_preedit());
        let layout = editor.layout(&mut engine, "abcd", &base, Some(160.0));
        assert!(!layout.preedit.is_empty());
        assert!(editor.content().is_char_boundary(editor.focus));
        editor.set_preedit("世界");
        assert_eq!(editor.content(), "a世界d");
        layout_with(&mut editor, &mut engine, &base);
        assert!(editor.finish_preedit());
        assert!(!editor.has_preedit());
        assert!(editor.insert("!"));
        assert_eq!(editor.content(), "a世界!d");
        editor.backspace(&mut engine);
        assert_eq!(editor.content(), "a世界d");
    }

    #[test]
    fn masked_editor_shapes_bullets_and_edits_real_content() {
        let mut engine = TextEngine::new();
        let base = format(20.0);
        let text = "a👨‍👩‍👧‍👦b";
        let mut editor = TextEditor::new(&mut engine, text, &base, Some(220.0));
        assert!(editor.set_masked(true));
        assert!(!editor.set_masked(true));
        let layout = editor.layout(&mut engine, text, &base, Some(220.0));
        assert_eq!(layout.glyphs.len(), 3);
        assert!(layout.size.width > 0.0);
        editor.move_cursor(&mut engine, EditorMotion::Left, false);
        assert_eq!(editor.selection_offsets().1, "a👨‍👩‍👧‍👦".len());
        editor.move_cursor(&mut engine, EditorMotion::Left, false);
        assert_eq!(editor.selection_offsets().1, 1);
        assert!(editor.insert("x"));
        assert_eq!(editor.content(), "ax👨‍👩‍👧‍👦b");
        let layout = editor.layout(&mut engine, "ax👨‍👩‍👧‍👦b", &base, Some(220.0));
        assert_eq!(layout.glyphs.len(), 4);
        editor.select_all();
        let layout = editor.layout(&mut engine, "ax👨‍👩‍👧‍👦b", &base, Some(220.0));
        assert!(!layout.selection.is_empty());
        editor.click(&mut engine, 1000.0, layout.size.height * 0.5, 220.0);
        let end = editor.content().len();
        assert_eq!(editor.selection_offsets(), (end, end));
        editor.set_masked(false);
        let layout = editor.layout(&mut engine, "ax👨‍👩‍👧‍👦b", &base, Some(220.0));
        assert!(layout.glyphs.len() >= 4);
        let mut wide = TextEditor::new(&mut engine, "Ada Lovelace", &base, Some(180.0));
        assert!(wide.set_masked(true));
        let layout = wide.layout(&mut engine, "Ada Lovelace", &base, Some(180.0));
        assert_eq!(layout.glyphs.len(), 12);
    }

    fn layout_with(editor: &mut TextEditor, engine: &mut TextEngine, format: &TextFormat) {
        let text = editor.content().to_string();
        let _ = editor.layout(engine, &text, format, Some(160.0));
    }
}
