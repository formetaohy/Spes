use crate::engine::{ShapeBrush, TextEngine, TextFormat, TextFormatPatch, convert_layout};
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
    focus: usize,
}

const UNDO_LIMIT: usize = 256;

pub struct TextEditor {
    format: TextFormat,
    content: String,
    width: Option<f32>,
    runs: Vec<StyledRange>,
    layout: Option<Layout<ShapeBrush>>,
    layout_dirty: bool,
    anchor: usize,
    focus: usize,
    preedit: Option<Range<usize>>,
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
            anchor: end,
            focus: end,
            preedit: None,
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
            anchor: 0,
            focus: 0,
            preedit: None,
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
            focus: self.focus,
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
        self.focus = snapshot.focus;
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

    pub fn has_selection(&self) -> bool {
        self.anchor != self.focus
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
        self.focus = self.content.len();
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
            self.focus = self.content.len();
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
        self.focus = self.anchor;
        self.touch();
        true
    }

    pub fn backspace(&mut self, engine: &mut TextEngine) -> bool {
        if let Some(range) = self.selection_range() {
            self.preedit = None;
            self.record();
            self.replace(range.start, range.end, "");
            self.anchor = range.start;
            self.focus = range.start;
            self.touch();
            return true;
        }
        if self.focus == 0 {
            return false;
        }
        self.ensure_layout(engine);
        let previous = {
            let layout = self.layout.as_ref().expect("the editor layout exists");
            Cursor::from_byte_index(layout, self.focus, Affinity::Downstream)
                .previous_visual(layout)
                .index()
        };
        if previous == self.focus {
            return false;
        }
        self.preedit = None;
        self.record();
        self.replace(previous, self.focus, "");
        self.anchor = previous;
        self.focus = previous;
        self.touch();
        true
    }

    pub fn delete(&mut self, engine: &mut TextEngine) -> bool {
        if let Some(range) = self.selection_range() {
            self.preedit = None;
            self.record();
            self.replace(range.start, range.end, "");
            self.anchor = range.start;
            self.focus = range.start;
            self.touch();
            return true;
        }
        if self.focus >= self.content.len() {
            return false;
        }
        self.ensure_layout(engine);
        let next = {
            let layout = self.layout.as_ref().expect("the editor layout exists");
            Cursor::from_byte_index(layout, self.focus, Affinity::Downstream)
                .next_visual(layout)
                .index()
        };
        if next == self.focus {
            return false;
        }
        self.preedit = None;
        self.record();
        self.replace(self.focus, next, "");
        self.touch();
        true
    }

    pub fn enter(&mut self, _engine: &mut TextEngine) -> bool {
        self.insert("\n")
    }

    pub fn move_cursor(&mut self, engine: &mut TextEngine, motion: EditorMotion, extend: bool) {
        self.ensure_layout(engine);
        let layout = self.layout.as_ref().expect("the editor layout exists");
        let selection = Selection::new(
            Cursor::from_byte_index(layout, self.anchor, Affinity::Downstream),
            Cursor::from_byte_index(layout, self.focus, Affinity::Downstream),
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
                let cursor =
                    Cursor::from_byte_index(layout, self.content.len(), Affinity::Downstream);
                if extend {
                    selection.extend(cursor)
                } else {
                    Selection::new(cursor, cursor)
                }
            }
        };
        let anchor = next.anchor().index();
        let focus = next.focus().index();
        if anchor != self.anchor || focus != self.focus {
            self.anchor = anchor;
            self.focus = focus;
            self.touch();
        }
    }

    pub fn click(&mut self, engine: &mut TextEngine, x: f32, y: f32, width: f32) {
        self.set_width(width);
        self.ensure_layout(engine);
        let index = {
            let layout = self.layout.as_ref().expect("the editor layout exists");
            Cursor::from_point(layout, x, y).index()
        };
        if self.anchor != index || self.focus != index {
            self.anchor = index;
            self.focus = index;
            self.touch();
        }
    }

    pub fn drag(&mut self, engine: &mut TextEngine, x: f32, y: f32, width: f32) {
        self.set_width(width);
        self.ensure_layout(engine);
        let index = {
            let layout = self.layout.as_ref().expect("the editor layout exists");
            Cursor::from_point(layout, x, y).index()
        };
        if self.focus != index {
            self.focus = index;
            self.touch();
        }
    }

    pub fn clear_selection(&mut self, _engine: &mut TextEngine) {
        if self.focus != self.anchor {
            self.focus = self.anchor;
            self.touch();
        }
    }

    pub fn select_all(&mut self) {
        if self.anchor != 0 || self.focus != self.content.len() {
            self.anchor = 0;
            self.focus = self.content.len();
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
        if self.anchor != range.start || self.focus != range.end {
            self.anchor = range.start;
            self.focus = range.end;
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
        self.focus = range.start;
        self.touch();
        Some(selected)
    }

    pub fn set_preedit(&mut self, text: &str) {
        if let Some(range) = self.preedit.take() {
            self.replace(range.start, range.end, "");
            self.anchor = range.start;
            self.focus = range.start;
        } else if let Some(range) = self.selection_range() {
            self.replace(range.start, range.end, "");
            self.anchor = range.start;
            self.focus = range.start;
        }
        let start = self.focus;
        if text.is_empty() {
            self.touch();
            return;
        }
        self.replace(start, start, text);
        self.focus = start + text.len();
        self.anchor = self.focus;
        self.preedit = Some(start..self.focus);
        self.touch();
    }

    pub fn cancel_preedit(&mut self) -> bool {
        let Some(range) = self.preedit.take() else {
            return false;
        };
        self.replace(range.start, range.end, "");
        self.anchor = range.start;
        self.focus = range.start;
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
        let layout = self.layout.as_ref().expect("the editor layout exists");
        let shaped = convert_layout(layout);
        let selection = Selection::new(
            Cursor::from_byte_index(layout, self.anchor, Affinity::Downstream),
            Cursor::from_byte_index(layout, self.focus, Affinity::Downstream),
        );
        let mut selection_rects = Vec::new();
        selection.geometry_with(layout, |rect, _| {
            selection_rects.push(rect_from_bbox(rect));
        });
        let mut preedit_rects = Vec::new();
        if let Some(range) = self.preedit.clone() {
            let preedit = Selection::new(
                Cursor::from_byte_index(layout, range.start, Affinity::Downstream),
                Cursor::from_byte_index(layout, range.end, Affinity::Downstream),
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

    fn ensure_layout(&mut self, engine: &mut TextEngine) {
        if !self.layout_dirty && self.layout.is_some() {
            return;
        }
        self.layout_dirty = false;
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
        self.layout = Some(engine.build_layout(&borrowed, self.width));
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

fn rect_from_bbox(bbox: parley::BoundingBox) -> Rect {
    Rect::new(
        bbox.x0 as f32,
        bbox.y0 as f32,
        (bbox.x1 - bbox.x0) as f32,
        (bbox.y1 - bbox.y0) as f32,
    )
}
