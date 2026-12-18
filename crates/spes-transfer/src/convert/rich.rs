use spes_data::Value;
use std::collections::BTreeMap;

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

pub fn push_style_html(style: &RichStyle, out: &mut String, skip: &[&str]) {
    let mut declarations = Vec::new();
    for (key, css) in [("color", "color"), ("background_color", "background-color")] {
        if skip.contains(&key) {
            continue;
        }
        if let Some(value) = style.get(key) {
            let value = value.as_text();
            declarations.push(format!("{css}:{}", escape_html(value)));
        }
    }
    if !skip.contains(&"font_weight")
        && let Some(weight) = style_weight(style)
    {
        declarations.push(format!("font-weight:{weight}"));
    }
    if !skip.contains(&"font_style")
        && let Some(Value::Text(style_name)) = style.get("font_style")
    {
        declarations.push(format!("font-style:{}", escape_html(style_name)));
    }
    if !skip.contains(&"font_size")
        && let Some(size) = style_font_size(style)
    {
        let text = if size.fract() == 0.0 {
            format!("{}", size as i64)
        } else {
            format!("{size}")
        };
        declarations.push(format!("font-size:{text}px"));
    }
    if !skip.contains(&"font_family")
        && let Some(family) = style_font_family(style)
    {
        declarations.push(format!("font-family:{}", escape_html(family)));
    }
    if !skip.contains(&"text_decoration") {
        let (underline, strike, overline) = style_decoration(style);
        let mut tokens = Vec::new();
        if underline {
            tokens.push("underline");
        }
        if strike {
            tokens.push("line-through");
        }
        if overline {
            tokens.push("overline");
        }
        if !tokens.is_empty() {
            declarations.push(format!("text-decoration:{}", tokens.join(" ")));
        }
    }
    if declarations.is_empty() {
        return;
    }
    out.push_str(" style=\"");
    out.push_str(&declarations.join(";"));
    out.push('"');
}

pub fn escape_html(text: &str) -> String {
    let mut out = String::with_capacity(text.len());
    for character in text.chars() {
        match character {
            '&' => out.push_str("&amp;"),
            '<' => out.push_str("&lt;"),
            '>' => out.push_str("&gt;"),
            '"' => out.push_str("&quot;"),
            '\'' => out.push_str("&#39;"),
            character => out.push(character),
        }
    }
    out
}

pub fn escape_markdown(text: &str) -> String {
    let mut out = String::with_capacity(text.len());
    for character in text.chars() {
        if matches!(
            character,
            '\\' | '*' | '_' | '~' | '`' | '[' | ']' | '<' | '>' | '#'
        ) {
            out.push('\\');
        }
        out.push(character);
    }
    out
}

fn write_plain_blocks(blocks: &[RichBlock], out: &mut String) {
    for (index, block) in blocks.iter().enumerate() {
        if index > 0 && !out.ends_with('\n') {
            out.push('\n');
        }
        match block {
            RichBlock::Paragraph(paragraph) => write_plain_runs(&paragraph.runs, out),
            RichBlock::Heading { paragraph, .. } => write_plain_runs(&paragraph.runs, out),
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
