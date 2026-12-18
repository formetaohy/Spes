use crate::value::Value;
use std::collections::BTreeMap;
use std::ops::Range;

pub type RichStyle = BTreeMap<String, Value>;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum TextAlign {
    Left,
    Center,
    Right,
    Justify,
}

impl TextAlign {
    pub fn parse(name: &str) -> Option<Self> {
        match name.trim().to_ascii_lowercase().as_str() {
            "left" | "start" => Some(Self::Left),
            "center" | "centre" => Some(Self::Center),
            "right" | "end" => Some(Self::Right),
            "justify" => Some(Self::Justify),
            _ => None,
        }
    }

    pub fn name(self) -> &'static str {
        match self {
            Self::Left => "left",
            Self::Center => "center",
            Self::Right => "right",
            Self::Justify => "justify",
        }
    }
}

#[derive(Clone, Debug, Default, PartialEq)]
pub struct RichDocument {
    pub blocks: Vec<RichBlock>,
}

impl RichDocument {
    pub fn new(blocks: Vec<RichBlock>) -> Self {
        Self { blocks }
    }

    pub fn is_empty(&self) -> bool {
        self.blocks.is_empty()
    }

    pub fn plain_text(&self) -> String {
        let mut out = String::new();
        write_plain_blocks(&self.blocks, &mut out);
        out.trim().to_string()
    }
}

#[derive(Clone, Debug, PartialEq)]
pub enum RichBlock {
    Paragraph(RichParagraph),
    Heading {
        level: u8,
        paragraph: RichParagraph,
    },
    List(RichList),
    Table(RichTable),
    CodeBlock {
        language: Option<String>,
        text: String,
    },
    BlockQuote(Vec<RichBlock>),
}

impl RichBlock {
    pub fn paragraph(text: impl Into<String>) -> Self {
        Self::Paragraph(RichParagraph::new(vec![RichRun::plain(text)]))
    }

    pub fn heading(level: u8, text: impl Into<String>) -> Self {
        assert!(
            (1..=6).contains(&level),
            "a heading level lies between 1 and 6"
        );
        Self::Heading {
            level,
            paragraph: RichParagraph::new(vec![RichRun::plain(text)]),
        }
    }

    pub fn paragraph_text(&self) -> Option<String> {
        match self {
            Self::Paragraph(paragraph) | Self::Heading { paragraph, .. } => Some(paragraph.text()),
            Self::CodeBlock { text, .. } => Some(text.clone()),
            Self::List(_) | Self::Table(_) | Self::BlockQuote(_) => None,
        }
    }
}

#[derive(Clone, Debug, Default, PartialEq)]
pub struct RichParagraph {
    pub align: Option<TextAlign>,
    pub runs: Vec<RichRun>,
}

impl RichParagraph {
    pub fn new(runs: Vec<RichRun>) -> Self {
        Self { align: None, runs }
    }

    pub fn is_empty(&self) -> bool {
        self.runs.iter().all(|run| run.text.is_empty())
    }

    pub fn text(&self) -> String {
        self.runs.iter().map(|run| run.text.as_str()).collect()
    }

    pub fn text_len(&self) -> usize {
        self.runs.iter().map(|run| run.text.len()).sum()
    }

    pub fn apply_style(&mut self, range: Range<usize>, properties: &RichStyle) -> bool {
        if range.start >= range.end || properties.is_empty() {
            return false;
        }
        let mut next = Vec::new();
        let mut offset = 0usize;
        for run in &self.runs {
            let start = offset;
            let end = start + run.text.len();
            offset = end;
            if end <= range.start || start >= range.end {
                next.push(run.clone());
                continue;
            }
            let clipped_start = start.max(range.start);
            let clipped_end = end.min(range.end);
            if start < clipped_start {
                next.push(RichRun::new(
                    &run.text[..clipped_start - start],
                    run.style.clone(),
                ));
            }
            let mut style = run.style.clone();
            for (key, value) in properties {
                style.insert(key.clone(), value.clone());
            }
            next.push(RichRun::new(
                &run.text[clipped_start - start..clipped_end - start],
                style,
            ));
            if clipped_end < end {
                next.push(RichRun::new(
                    &run.text[clipped_end - start..],
                    run.style.clone(),
                ));
            }
        }
        normalize_runs(&mut next);
        if next == self.runs {
            return false;
        }
        self.runs = next;
        true
    }

    pub fn remove_style_key(&mut self, range: Range<usize>, key: &str) -> bool {
        if range.start >= range.end {
            return false;
        }
        let mut next = Vec::new();
        let mut offset = 0usize;
        for run in &self.runs {
            let start = offset;
            let end = start + run.text.len();
            offset = end;
            if end <= range.start || start >= range.end || !run.style.contains_key(key) {
                next.push(run.clone());
                continue;
            }
            let clipped_start = start.max(range.start);
            let clipped_end = end.min(range.end);
            if start < clipped_start {
                next.push(RichRun::new(
                    &run.text[..clipped_start - start],
                    run.style.clone(),
                ));
            }
            let mut style = run.style.clone();
            style.remove(key);
            next.push(RichRun::new(
                &run.text[clipped_start - start..clipped_end - start],
                style,
            ));
            if clipped_end < end {
                next.push(RichRun::new(
                    &run.text[clipped_end - start..],
                    run.style.clone(),
                ));
            }
        }
        normalize_runs(&mut next);
        if next == self.runs {
            return false;
        }
        self.runs = next;
        true
    }

    pub fn split_at(&self, byte: usize) -> (RichParagraph, RichParagraph) {
        let text_len = self.text_len();
        assert!(byte <= text_len, "a paragraph split lies within its text");
        assert!(
            self.text().is_char_boundary(byte),
            "a paragraph split lies on a character boundary"
        );
        let mut left = Vec::new();
        let mut right = Vec::new();
        let mut offset = 0usize;
        for run in &self.runs {
            let start = offset;
            let end = start + run.text.len();
            offset = end;
            if end <= byte {
                left.push(run.clone());
                continue;
            }
            if start >= byte {
                right.push(run.clone());
                continue;
            }
            let local = byte - start;
            left.push(RichRun::new(&run.text[..local], run.style.clone()));
            right.push(RichRun::new(&run.text[local..], run.style.clone()));
        }
        normalize_runs(&mut left);
        normalize_runs(&mut right);
        (
            RichParagraph {
                align: self.align,
                runs: left,
            },
            RichParagraph {
                align: self.align,
                runs: right,
            },
        )
    }

    pub fn append(&mut self, other: &RichParagraph) {
        self.runs.extend(other.runs.iter().cloned());
        normalize_runs(&mut self.runs);
    }

    pub fn range_runs(&self, range: Range<usize>) -> Vec<RichRun> {
        assert!(
            range.start <= range.end && range.end <= self.text_len(),
            "a paragraph range lies within its text"
        );
        let mut out = Vec::new();
        let mut offset = 0usize;
        for run in &self.runs {
            let start = offset;
            let end = start + run.text.len();
            offset = end;
            if end <= range.start || start >= range.end {
                continue;
            }
            let clipped_start = start.max(range.start);
            let clipped_end = end.min(range.end);
            out.push(RichRun::new(
                &run.text[clipped_start - start..clipped_end - start],
                run.style.clone(),
            ));
        }
        normalize_runs(&mut out);
        out
    }

    pub fn style_at(&self, byte: usize) -> RichStyle {
        let mut offset = 0usize;
        for run in &self.runs {
            let start = offset;
            let end = start + run.text.len();
            offset = end;
            if start <= byte && byte < end {
                return run.style.clone();
            }
        }
        RichStyle::new()
    }
}

#[derive(Clone, Debug, PartialEq)]
pub struct RichRun {
    pub text: String,
    pub style: RichStyle,
}

impl RichRun {
    pub fn new(text: impl Into<String>, style: RichStyle) -> Self {
        Self {
            text: text.into(),
            style,
        }
    }

    pub fn plain(text: impl Into<String>) -> Self {
        Self {
            text: text.into(),
            style: RichStyle::new(),
        }
    }
}

#[derive(Clone, Debug, PartialEq)]
pub struct RichList {
    pub ordered: bool,
    pub start: u64,
    pub items: Vec<Vec<RichBlock>>,
}

#[derive(Clone, Debug, Default, PartialEq)]
pub struct RichTable {
    pub alignments: Vec<Option<TextAlign>>,
    pub rows: Vec<RichRow>,
}

#[derive(Clone, Debug, Default, PartialEq)]
pub struct RichRow {
    pub cells: Vec<RichCell>,
}

#[derive(Clone, Debug, Default, PartialEq)]
pub struct RichCell {
    pub blocks: Vec<RichBlock>,
    pub align: Option<TextAlign>,
    pub header: bool,
}

pub fn normalize_runs(runs: &mut Vec<RichRun>) {
    runs.retain(|run| !run.text.is_empty());
    let mut merged: Vec<RichRun> = Vec::with_capacity(runs.len());
    for run in runs.drain(..) {
        if let Some(last) = merged.last_mut()
            && last.style == run.style
        {
            last.text.push_str(&run.text);
            continue;
        }
        merged.push(run);
    }
    *runs = merged;
}

pub fn push_run(runs: &mut Vec<RichRun>, text: &str, style: &RichStyle) {
    if text.is_empty() {
        return;
    }
    if let Some(last) = runs.last_mut()
        && last.style == *style
    {
        last.text.push_str(text);
        return;
    }
    runs.push(RichRun::new(text, style.clone()));
}

pub fn merge_style(layers: &[RichStyle]) -> RichStyle {
    let mut style = RichStyle::new();
    for layer in layers {
        for (key, value) in layer {
            style.insert(key.clone(), value.clone());
        }
    }
    style
}

pub fn style_is_bold(style: &RichStyle) -> bool {
    matches!(style.get("font_weight"), Some(Value::Int(weight)) if *weight >= 600)
}

pub fn style_weight(style: &RichStyle) -> Option<i64> {
    match style.get("font_weight") {
        Some(Value::Int(weight)) => Some(*weight),
        _ => None,
    }
}

pub fn style_is_italic(style: &RichStyle) -> bool {
    matches!(
        style.get("font_style"),
        Some(Value::Text(value)) if value == "italic" || value == "oblique"
    )
}

pub fn style_is_monospace(style: &RichStyle) -> bool {
    matches!(
        style.get("font_family"),
        Some(Value::Text(family)) if family.eq_ignore_ascii_case("monospace")
    )
}

pub fn style_decoration(style: &RichStyle) -> (bool, bool, bool) {
    let value = match style.get("text_decoration") {
        Some(Value::Text(value)) => value.as_str(),
        _ => "",
    };
    (
        value.contains("underline"),
        value.contains("strikethrough"),
        value.contains("overline"),
    )
}

pub fn style_font_size(style: &RichStyle) -> Option<f64> {
    match style.get("font_size") {
        Some(Value::Float(size)) => Some(*size),
        Some(Value::Int(size)) => Some(*size as f64),
        _ => None,
    }
}

pub fn style_font_family(style: &RichStyle) -> Option<&str> {
    match style.get("font_family") {
        Some(Value::Text(family)) if !family.is_empty() => Some(family.as_str()),
        _ => None,
    }
}

pub fn style_color(style: &RichStyle) -> Option<&str> {
    match style.get("color") {
        Some(Value::Text(color)) => Some(color.as_str()),
        _ => None,
    }
}

pub fn style_background(style: &RichStyle) -> Option<&str> {
    match style.get("background_color") {
        Some(Value::Text(color)) => Some(color.as_str()),
        _ => None,
    }
}

pub fn style_link(style: &RichStyle) -> Option<&str> {
    match style.get("link") {
        Some(Value::Text(link)) if !link.is_empty() => Some(link.as_str()),
        _ => None,
    }
}

pub fn parse_color(value: &str) -> Option<(u8, u8, u8)> {
    let value = value.trim().to_ascii_lowercase();
    let named = match value.as_str() {
        "black" => Some((0, 0, 0)),
        "white" => Some((255, 255, 255)),
        "red" => Some((255, 0, 0)),
        "green" => Some((0, 128, 0)),
        "blue" => Some((0, 0, 255)),
        "yellow" => Some((255, 255, 0)),
        "aqua" | "cyan" => Some((0, 255, 255)),
        "fuchsia" | "magenta" => Some((255, 0, 255)),
        "gray" | "grey" => Some((128, 128, 128)),
        "orange" => Some((255, 165, 0)),
        "purple" => Some((128, 0, 128)),
        "transparent" => None,
        _ => None,
    };
    if let Some(color) = named {
        return Some(color);
    }
    let hex = value.strip_prefix('#')?;
    let byte = |digits: &str| u8::from_str_radix(digits, 16).ok();
    match hex.len() {
        3 => {
            let mut chars = hex.chars();
            let red = chars.next()?.to_digit(16)? as u8 * 17;
            let green = chars.next()?.to_digit(16)? as u8 * 17;
            let blue = chars.next()?.to_digit(16)? as u8 * 17;
            Some((red, green, blue))
        }
        6 => Some((byte(&hex[0..2])?, byte(&hex[2..4])?, byte(&hex[4..6])?)),
        8 => Some((byte(&hex[0..2])?, byte(&hex[2..4])?, byte(&hex[4..6])?)),
        _ => None,
    }
}

pub fn hex_color((red, green, blue): (u8, u8, u8)) -> String {
    format!("#{red:02x}{green:02x}{blue:02x}")
}

pub fn canonical_decoration(tokens: &[&str]) -> String {
    let mut out = Vec::new();
    for token in ["underline", "strikethrough", "overline"] {
        if tokens.contains(&token) {
            out.push(token);
        }
    }
    out.join(" ")
}

fn write_plain_blocks(blocks: &[RichBlock], out: &mut String) {
    for (index, block) in blocks.iter().enumerate() {
        if index > 0 && !out.ends_with('\n') {
            out.push('\n');
        }
        match block {
            RichBlock::Paragraph(paragraph) | RichBlock::Heading { paragraph, .. } => {
                write_plain_runs(&paragraph.runs, out)
            }
            RichBlock::List(list) => {
                for (item_index, item) in list.items.iter().enumerate() {
                    if item_index > 0 && !out.ends_with('\n') {
                        out.push('\n');
                    }
                    if list.ordered {
                        out.push_str(&format!("{}. ", list.start + item_index as u64));
                    } else {
                        out.push_str("- ");
                    }
                    let mut item_text = String::new();
                    write_plain_blocks(item, &mut item_text);
                    out.push_str(item_text.trim());
                }
            }
            RichBlock::Table(table) => {
                for (row_index, row) in table.rows.iter().enumerate() {
                    if row_index > 0 {
                        out.push('\n');
                    }
                    for (cell_index, cell) in row.cells.iter().enumerate() {
                        if cell_index > 0 {
                            out.push('\t');
                        }
                        let mut cell_text = String::new();
                        write_plain_blocks(&cell.blocks, &mut cell_text);
                        out.push_str(cell_text.trim());
                    }
                }
            }
            RichBlock::CodeBlock { text, .. } => out.push_str(text.trim_end()),
            RichBlock::BlockQuote(blocks) => {
                let mut inner = String::new();
                write_plain_blocks(blocks, &mut inner);
                out.push_str(&inner);
            }
        }
    }
}

fn write_plain_runs(runs: &[RichRun], out: &mut String) {
    for run in runs {
        out.push_str(&run.text);
    }
}

pub(crate) fn parse_rich_document(
    table: &toml::map::Map<String, toml::Value>,
) -> Option<RichDocument> {
    if table.len() != 1 || !table.contains_key("blocks") {
        return None;
    }
    let blocks = table
        .get("blocks")
        .and_then(toml::Value::as_array)
        .expect("a rich document blocks field is an array");
    Some(RichDocument::new(
        blocks.iter().map(parse_toml_block).collect(),
    ))
}

fn parse_toml_block(value: &toml::Value) -> RichBlock {
    let table = value.as_table().expect("a rich document block is a table");
    let kind = table
        .get("kind")
        .and_then(toml::Value::as_str)
        .expect("a rich document block declares kind");
    let expect_keys = |allowed: &[&str]| {
        for key in table.keys() {
            assert!(
                key == "kind" || allowed.contains(&key.as_str()),
                "unknown rich block property {key:?} for kind {kind:?}"
            );
        }
    };
    match kind {
        "paragraph" => {
            expect_keys(&["align", "runs"]);
            RichBlock::Paragraph(parse_toml_paragraph(table))
        }
        "heading" => {
            expect_keys(&["level", "align", "runs"]);
            let level = table
                .get("level")
                .and_then(toml::Value::as_integer)
                .expect("a heading declares an integer level");
            let level = u8::try_from(level).expect("a heading level fits in a byte");
            assert!(
                (1..=6).contains(&level),
                "a heading level lies between 1 and 6"
            );
            RichBlock::Heading {
                level,
                paragraph: parse_toml_paragraph(table),
            }
        }
        "list" => {
            expect_keys(&["ordered", "start", "items"]);
            let ordered = table
                .get("ordered")
                .map(|value| value.as_bool().expect("ordered is a bool"))
                .unwrap_or(false);
            let start = table
                .get("start")
                .map(|value| {
                    let start = value.as_integer().expect("a list start is an integer");
                    u64::try_from(start).expect("a list start is non-negative")
                })
                .unwrap_or(1);
            let items = table
                .get("items")
                .and_then(toml::Value::as_array)
                .expect("a list declares an items array")
                .iter()
                .map(|item| {
                    let table = item.as_table().expect("a list item is a table");
                    for key in table.keys() {
                        assert!(key == "blocks", "unknown list item property {key:?}");
                    }
                    let blocks = table
                        .get("blocks")
                        .and_then(toml::Value::as_array)
                        .expect("a list item declares blocks");
                    blocks.iter().map(parse_toml_block).collect()
                })
                .collect();
            RichBlock::List(RichList {
                ordered,
                start,
                items,
            })
        }
        "table" => {
            expect_keys(&["alignments", "rows"]);
            let alignments = table
                .get("alignments")
                .map(|value| {
                    value
                        .as_array()
                        .expect("table alignments is an array")
                        .iter()
                        .map(|alignment| {
                            let name = alignment.as_str().expect("a table alignment is a string");
                            Some(
                                TextAlign::parse(name)
                                    .unwrap_or_else(|| panic!("unknown alignment {name:?}")),
                            )
                        })
                        .collect()
                })
                .unwrap_or_default();
            let rows = table
                .get("rows")
                .and_then(toml::Value::as_array)
                .expect("a table declares rows")
                .iter()
                .map(|row| {
                    let row = row.as_table().expect("a table row is a table");
                    for key in row.keys() {
                        assert!(key == "cells", "unknown table row property {key:?}");
                    }
                    let cells = row
                        .get("cells")
                        .and_then(toml::Value::as_array)
                        .expect("a table row declares cells")
                        .iter()
                        .map(|cell| {
                            let cell = cell.as_table().expect("a table cell is a table");
                            for key in cell.keys() {
                                assert!(
                                    matches!(key.as_str(), "blocks" | "align" | "header"),
                                    "unknown table cell property {key:?}"
                                );
                            }
                            let header = cell
                                .get("header")
                                .map(|value| value.as_bool().expect("header is a bool"))
                                .unwrap_or(false);
                            let align = cell.get("align").map(|value| {
                                let name = value.as_str().expect("a cell alignment is a string");
                                TextAlign::parse(name)
                                    .unwrap_or_else(|| panic!("unknown alignment {name:?}"))
                            });
                            let blocks = cell
                                .get("blocks")
                                .and_then(toml::Value::as_array)
                                .expect("a table cell declares blocks");
                            RichCell {
                                blocks: blocks.iter().map(parse_toml_block).collect(),
                                align,
                                header,
                            }
                        })
                        .collect();
                    RichRow { cells }
                })
                .collect();
            RichBlock::Table(RichTable { alignments, rows })
        }
        "code" | "code_block" => {
            expect_keys(&["language", "text"]);
            let language = table.get("language").map(|value| {
                value
                    .as_str()
                    .expect("code language is a string")
                    .to_string()
            });
            let text = table
                .get("text")
                .and_then(toml::Value::as_str)
                .expect("a code block declares text")
                .to_string();
            RichBlock::CodeBlock { language, text }
        }
        "quote" | "block_quote" => {
            expect_keys(&["blocks"]);
            let blocks = table
                .get("blocks")
                .and_then(toml::Value::as_array)
                .expect("a quote declares blocks")
                .iter()
                .map(parse_toml_block)
                .collect();
            RichBlock::BlockQuote(blocks)
        }
        other => panic!("unknown rich block kind {other:?}"),
    }
}

fn parse_toml_paragraph(table: &toml::map::Map<String, toml::Value>) -> RichParagraph {
    let align = table.get("align").map(|value| {
        let name = value.as_str().expect("paragraph align is a string");
        TextAlign::parse(name).unwrap_or_else(|| panic!("unknown alignment {name:?}"))
    });
    let runs = match table.get("runs") {
        Some(value) => value
            .as_array()
            .expect("paragraph runs is an array")
            .iter()
            .map(|run| {
                let run = run.as_table().expect("a rich run is a table");
                let text = run
                    .get("text")
                    .and_then(toml::Value::as_str)
                    .expect("a rich run declares text")
                    .to_string();
                let mut style = RichStyle::new();
                for (key, value) in run {
                    if key == "text" {
                        continue;
                    }
                    style.insert(key.clone(), Value::from_toml(value.clone()));
                }
                RichRun::new(text, style)
            })
            .collect(),
        None => Vec::new(),
    };
    RichParagraph { align, runs }
}
