use crate::engine::{
    ShapedDecoration, ShapedGlyph, TextEngine, TextFormat, alignment, collect_decorations, wrap,
};
use cosmic_text::{
    Action, Buffer, Cursor, Edit, Editor, LayoutRun, Metrics, Motion, Selection, Shaping,
};
use spes_geometry::{Rect, Size};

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
    pub glyphs: Vec<ShapedGlyph>,
    pub decorations: Vec<ShapedDecoration>,
    pub selection: Vec<Rect>,
    pub preedit: Vec<Rect>,
    pub caret: Option<Rect>,
}

pub struct TextEditor {
    editor: Editor<'static>,
    content: String,
    format: TextFormat,
    width: Option<f32>,
    preedit: Option<(Cursor, Cursor)>,
}

impl TextEditor {
    pub fn new(
        engine: &mut TextEngine,
        text: &str,
        format: &TextFormat,
        width: Option<f32>,
    ) -> Self {
        let editor = Editor::new(Buffer::new_empty(metrics(format)));
        let mut editor_state = Self {
            editor,
            content: String::new(),
            format: format.clone(),
            width,
            preedit: None,
        };
        editor_state.configure(engine, text);
        editor_state.set_cursor_to_end();
        editor_state.content = text.to_string();
        editor_state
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
        self.editor.selection_bounds().is_some()
    }

    pub fn set_text(&mut self, engine: &mut TextEngine, text: &str) -> bool {
        if self.content == text {
            return false;
        }
        self.preedit = None;
        self.configure(engine, text);
        self.set_cursor_to_end();
        self.content = text.to_string();
        true
    }

    pub fn set_format(&mut self, engine: &mut TextEngine, format: &TextFormat) {
        if &self.format == format {
            return;
        }
        if self.preedit.is_some() {
            self.cancel_preedit();
        }
        let cursor = self.editor.cursor();
        let text = self.content.clone();
        self.format = format.clone();
        self.configure(engine, &text);
        self.restore_cursor(cursor);
        self.content = text;
    }

    pub fn insert(&mut self, text: &str) -> bool {
        if text.is_empty() {
            return false;
        }
        let before = self.content.clone();
        self.editor.insert_string(text, None);
        self.refresh();
        self.content != before
    }

    pub fn backspace(&mut self, engine: &mut TextEngine) -> bool {
        let before = self.content.clone();
        self.editor
            .action(&mut engine.font_system, Action::Backspace);
        self.refresh();
        self.content != before
    }

    pub fn delete(&mut self, engine: &mut TextEngine) -> bool {
        let before = self.content.clone();
        self.editor.action(&mut engine.font_system, Action::Delete);
        self.refresh();
        self.content != before
    }

    pub fn enter(&mut self, engine: &mut TextEngine) -> bool {
        let before = self.content.clone();
        self.editor.action(&mut engine.font_system, Action::Enter);
        self.refresh();
        self.content != before
    }

    pub fn move_cursor(&mut self, engine: &mut TextEngine, motion: EditorMotion, extend: bool) {
        if extend {
            if self.editor.selection() == Selection::None {
                let anchor = self.editor.cursor();
                self.editor.set_selection(Selection::Normal(anchor));
            }
        } else {
            self.editor.set_selection(Selection::None);
        }
        let motion = match motion {
            EditorMotion::Left => Motion::Left,
            EditorMotion::Right => Motion::Right,
            EditorMotion::Up => Motion::Up,
            EditorMotion::Down => Motion::Down,
            EditorMotion::Home => Motion::Home,
            EditorMotion::End => Motion::End,
            EditorMotion::WordLeft => Motion::LeftWord,
            EditorMotion::WordRight => Motion::RightWord,
            EditorMotion::BufferStart => Motion::BufferStart,
            EditorMotion::BufferEnd => Motion::BufferEnd,
        };
        self.editor
            .action(&mut engine.font_system, Action::Motion(motion));
    }

    pub fn click(&mut self, engine: &mut TextEngine, x: f32, y: f32, width: f32) {
        self.set_width(width);
        self.editor.action(
            &mut engine.font_system,
            Action::Click {
                x: x.round() as i32,
                y: y.round() as i32,
            },
        );
    }

    pub fn drag(&mut self, engine: &mut TextEngine, x: f32, y: f32, width: f32) {
        self.set_width(width);
        self.editor.action(
            &mut engine.font_system,
            Action::Drag {
                x: x.round() as i32,
                y: y.round() as i32,
            },
        );
    }

    pub fn clear_selection(&mut self, engine: &mut TextEngine) {
        self.editor.action(&mut engine.font_system, Action::Escape);
    }

    pub fn select_all(&mut self) {
        let end = self.editor.with_buffer(|buffer| {
            let line = buffer.lines.len().saturating_sub(1);
            let index = buffer.lines.get(line).map_or(0, |line| line.text().len());
            Cursor::new(line, index)
        });
        self.editor
            .set_selection(Selection::Normal(Cursor::new(0, 0)));
        self.editor.set_cursor(end);
    }

    pub fn copy_selection(&self) -> Option<String> {
        self.editor.copy_selection().filter(|text| !text.is_empty())
    }

    pub fn cut_selection(&mut self) -> Option<String> {
        let selected = self.copy_selection()?;
        self.editor.delete_selection();
        self.refresh();
        Some(selected)
    }

    pub fn set_preedit(&mut self, text: &str) {
        if let Some((start, end)) = self.preedit {
            self.editor.set_selection(Selection::None);
            self.editor.delete_range(start, end);
            self.editor.set_cursor(start);
        } else if self.editor.selection_bounds().is_some() {
            self.editor.delete_selection();
        }
        let start = self.editor.cursor();
        if text.is_empty() {
            self.preedit = None;
            self.refresh();
            return;
        }
        let end = self.editor.insert_at(start, text, None);
        self.editor.set_cursor(end);
        self.preedit = Some((start, end));
        self.refresh();
    }

    pub fn cancel_preedit(&mut self) -> bool {
        let Some((start, end)) = self.preedit.take() else {
            return false;
        };
        self.editor.set_selection(Selection::None);
        self.editor.delete_range(start, end);
        self.editor.set_cursor(start);
        self.refresh();
        true
    }

    pub fn finish_preedit(&mut self) -> bool {
        let had = self.preedit.take().is_some();
        if had {
            self.refresh();
        }
        had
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
            self.set_width_option(width);
        }
        self.editor.shape_as_needed(&mut engine.font_system, false);
        let cursor = self.editor.cursor();
        let selection = self.editor.selection_bounds();
        let preedit = self.preedit;
        let mut result = EditorLayout {
            size: Size::ZERO,
            glyphs: Vec::new(),
            decorations: Vec::new(),
            selection: Vec::new(),
            preedit: Vec::new(),
            caret: None,
        };
        let format = self.format.clone();
        let formats = [&format];
        self.editor.with_buffer(|buffer| {
            let fallback_width = buffer.size().0.unwrap_or(0.0);
            for run in buffer.layout_runs() {
                result.size.width = result.size.width.max(run.line_w);
                result.size.height = result.size.height.max(run.line_top + run.line_height);
                for glyph in run.glyphs {
                    result.glyphs.push(ShapedGlyph {
                        glyph: glyph.clone(),
                        line_y: run.line_y,
                    });
                }
                result
                    .decorations
                    .extend(collect_decorations(&run, &formats));
                if let Some((start, end)) = selection {
                    append_highlights(&mut result.selection, &run, start, end, fallback_width);
                }
                if let Some((start, end)) = preedit {
                    append_highlights(&mut result.preedit, &run, start, end, fallback_width);
                }
                if run.line_i == cursor.line
                    && result.caret.is_none()
                    && let Some(x) = run.cursor_position(&cursor)
                {
                    result.caret = Some(Rect::new(x, run.line_top, 1.0, run.line_height));
                }
            }
        });
        result
    }

    fn configure(&mut self, engine: &mut TextEngine, text: &str) {
        let metrics = metrics(&self.format);
        let family = engine.resolve_family(self.format.family.as_deref());
        let attrs = engine.attrs(&self.format, &family);
        let wrap = wrap(self.format.wrap);
        let alignment = alignment(self.format.align);
        let width = self.width;
        self.editor.with_buffer_mut(|buffer| {
            buffer.set_metrics(metrics);
            buffer.set_size(width, None);
            buffer.set_wrap(wrap);
            buffer.set_text(text, &attrs, Shaping::Advanced, alignment);
        });
    }

    fn set_width(&mut self, width: f32) {
        self.set_width_option(Some(width));
    }

    fn set_width_option(&mut self, width: Option<f32>) {
        if self.width == width {
            return;
        }
        self.width = width;
        self.editor
            .with_buffer_mut(|buffer| buffer.set_size(width, None));
    }

    fn refresh(&mut self) {
        self.content = self.editor.with_buffer(|buffer| {
            let mut text = String::new();
            for (index, line) in buffer.lines.iter().enumerate() {
                if index > 0 {
                    text.push('\n');
                }
                text.push_str(line.text());
            }
            text
        });
    }

    fn set_cursor_to_end(&mut self) {
        let end = self.editor.with_buffer(|buffer| {
            let line = buffer.lines.len().saturating_sub(1);
            let index = buffer.lines.get(line).map_or(0, |line| line.text().len());
            Cursor::new(line, index)
        });
        self.editor.set_cursor(end);
        self.editor.set_selection(Selection::None);
    }

    fn restore_cursor(&mut self, cursor: Cursor) {
        let cursor = self.editor.with_buffer(|buffer| {
            if buffer.lines.is_empty() {
                return Cursor::default();
            }
            let line = cursor.line.min(buffer.lines.len() - 1);
            let text = buffer.lines[line].text();
            let mut index = cursor.index.min(text.len());
            while !text.is_char_boundary(index) {
                index -= 1;
            }
            Cursor::new(line, index)
        });
        self.editor.set_cursor(cursor);
        self.editor.set_selection(Selection::None);
    }
}

fn metrics(format: &TextFormat) -> Metrics {
    Metrics::new(
        format.size,
        format.line_height.unwrap_or(format.size * 1.25),
    )
}

fn append_highlights(
    output: &mut Vec<Rect>,
    run: &LayoutRun<'_>,
    start: Cursor,
    end: Cursor,
    fallback_width: f32,
) {
    let highlights: Vec<(f32, f32)> = run.highlight(start, end).collect();
    if highlights.is_empty() {
        if run.glyphs.is_empty()
            && run.line_i >= start.line
            && run.line_i <= end.line
            && (start.line != end.line || start.index != end.index)
        {
            output.push(Rect::new(
                0.0,
                run.line_top,
                fallback_width.max(run.line_w).max(1.0),
                run.line_height,
            ));
        }
        return;
    }
    for (x, width) in highlights {
        output.push(Rect::new(x, run.line_top, width, run.line_height));
    }
}
