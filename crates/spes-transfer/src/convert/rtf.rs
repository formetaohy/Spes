use super::rich::{
    RichBlock, RichCell, RichDocument, RichList, RichParagraph, RichRow, RichRun, RichStyle,
    RichTable, TextAlign, hex_color, parse_color, push_run, style_background, style_color,
    style_decoration, style_font_family, style_font_size, style_is_bold, style_is_italic,
    style_link,
};
use rclip_rtf::{Codepage, ControlSymbol, Token, Tokenizer};
use spes_data::Value;
use std::collections::BTreeMap;

#[derive(Clone, Debug)]
enum Node {
    Word(String, Option<i32>),
    Symbol(ControlSymbol),
    Text(String),
    Raw(u8),
    Group(Vec<Node>),
}

fn parse_tree(bytes: &[u8]) -> Option<Vec<Node>> {
    let mut stack: Vec<Vec<Node>> = vec![Vec::new()];
    for token in Tokenizer::new(bytes) {
        let token = token.ok()?;
        match token {
            Token::GroupStart => stack.push(Vec::new()),
            Token::GroupEnd => {
                let group = stack.pop()?;
                stack.last_mut()?.push(Node::Group(group));
            }
            Token::ControlWord { name, param } => {
                stack.last_mut()?.push(Node::Word(name.to_string(), param));
            }
            Token::ControlSymbol(symbol) => stack.last_mut()?.push(Node::Symbol(symbol)),
            Token::Text(text) => stack.last_mut()?.push(Node::Text(text.to_string())),
            Token::RawByte(byte) => stack.last_mut()?.push(Node::Raw(byte)),
            Token::Binary(_) => {}
        }
    }
    if stack.len() != 1 {
        return None;
    }
    stack.pop()
}

fn group_head(nodes: &[Node]) -> (bool, Option<&str>) {
    let mut ignorable = false;
    for node in nodes {
        match node {
            Node::Symbol(ControlSymbol::Ignorable) => ignorable = true,
            Node::Word(name, _) => return (ignorable, Some(name.as_str())),
            Node::Text(text) if text.trim().is_empty() => continue,
            _ => break,
        }
    }
    (ignorable, None)
}

fn skip_destination(name: &str) -> bool {
    matches!(
        name,
        "fonttbl"
            | "colortbl"
            | "stylesheet"
            | "info"
            | "pict"
            | "object"
            | "header"
            | "footer"
            | "headerl"
            | "headerr"
            | "headerf"
            | "footerl"
            | "footerr"
            | "footerf"
            | "footnote"
            | "annotation"
            | "generator"
            | "listtable"
            | "listoverridetable"
            | "rsidtbl"
            | "themedata"
            | "colorschememapping"
            | "latentstyles"
            | "datastore"
            | "xmlnstbl"
            | "mmathPr"
            | "nonesttables"
            | "filetbl"
            | "revtbl"
            | "bkmkstart"
            | "bkmkend"
            | "shpinst"
            | "shprslt"
            | "fldinst"
            | "listtext"
            | "pntext"
    )
}

fn decode_symbol_byte(codepage: Codepage, byte: u8) -> char {
    if byte < 0x80 {
        char::from(byte)
    } else {
        codepage.decode_lossy(byte)
    }
}

fn scan_tables(
    nodes: &[Node],
    fonts: &mut BTreeMap<u16, String>,
    colors: &mut Vec<Option<(u8, u8, u8)>>,
) {
    for node in nodes {
        let Node::Group(children) = node else {
            continue;
        };
        let (ignorable, destination) = group_head(children);
        if ignorable {
            continue;
        }
        match destination {
            Some("fonttbl") => parse_font_table(children, fonts),
            Some("colortbl") => parse_color_table(children, colors),
            _ => scan_tables(children, fonts, colors),
        }
    }
}

fn parse_font_table(children: &[Node], fonts: &mut BTreeMap<u16, String>) {
    for node in children {
        let Node::Group(entries) = node else {
            continue;
        };
        let mut id = None;
        let mut name = String::new();
        let mut after_id = false;
        for entry in entries {
            match entry {
                Node::Word(word, param) if word == "f" && id.is_none() => {
                    id = Some(param.unwrap_or(0).max(0) as u16);
                    after_id = true;
                }
                Node::Word(_, _) if id.is_some() => {}
                Node::Text(text) if after_id => {
                    for character in text.chars() {
                        if character == ';' {
                            break;
                        }
                        name.push(character);
                    }
                }
                Node::Symbol(ControlSymbol::Literal(character)) if after_id => {
                    name.push(*character)
                }
                Node::Symbol(ControlSymbol::HexByte(byte)) if after_id => {
                    name.push(Codepage::Windows1252.decode_lossy(*byte));
                }
                _ => {}
            }
        }
        if let Some(id) = id {
            let trimmed = name.trim().to_string();
            fonts.insert(id, trimmed);
        }
    }
}

fn parse_color_table(children: &[Node], colors: &mut Vec<Option<(u8, u8, u8)>>) {
    let mut red = 0u8;
    let mut green = 0u8;
    let mut blue = 0u8;
    for node in children {
        match node {
            Node::Word(word, param) => match word.as_str() {
                "red" => red = param.unwrap_or(0).clamp(0, 255) as u8,
                "green" => green = param.unwrap_or(0).clamp(0, 255) as u8,
                "blue" => blue = param.unwrap_or(0).clamp(0, 255) as u8,
                _ => {}
            },
            Node::Text(text) => {
                for character in text.chars() {
                    if character == ';' {
                        if colors.is_empty() {
                            colors.push(None);
                        } else {
                            colors.push(Some((red, green, blue)));
                        }
                        red = 0;
                        green = 0;
                        blue = 0;
                    }
                }
            }
            _ => {}
        }
    }
}

#[derive(Clone, Debug, Default, PartialEq)]
struct CharState {
    bold: bool,
    italic: bool,
    underline: bool,
    strike: bool,
    size_half_points: Option<u16>,
    font: Option<u16>,
    foreground: Option<u16>,
    background: Option<u16>,
    link: Option<String>,
}

#[derive(Clone, Debug, Default, PartialEq)]
struct ParagraphState {
    runs: Vec<RichRun>,
    align: Option<TextAlign>,
    li: i32,
    fi: i32,
    outline: Option<u8>,
    intable: bool,
}

enum Entry {
    Block(RichBlock),
    QuoteParagraph(RichParagraph),
    TableRow(RichRow),
    ListItem {
        level: u32,
        ordered: bool,
        index: u64,
        blocks: Vec<RichBlock>,
    },
}

struct Builder {
    fonts: BTreeMap<u16, String>,
    colors: Vec<Option<(u8, u8, u8)>>,
    codepage: Codepage,
    style: CharState,
    uc_skip: usize,
    skip_chars: usize,
    pending_high: Option<(u16, RichStyle)>,
    paragraph: ParagraphState,
    cell_blocks: Vec<RichBlock>,
    row_cells: Vec<RichCell>,
    row_header: bool,
    entries: Vec<Entry>,
}

impl Builder {
    fn new(fonts: BTreeMap<u16, String>, colors: Vec<Option<(u8, u8, u8)>>) -> Self {
        Self {
            fonts,
            colors,
            codepage: Codepage::Windows1252,
            style: CharState::default(),
            uc_skip: 1,
            skip_chars: 0,
            pending_high: None,
            paragraph: ParagraphState::default(),
            cell_blocks: Vec::new(),
            row_cells: Vec::new(),
            row_header: false,
            entries: Vec::new(),
        }
    }

    fn style_map(&self, style: &CharState) -> RichStyle {
        let mut map = RichStyle::new();
        if style.bold {
            map.insert("font_weight".to_string(), Value::Int(700));
        }
        if style.italic {
            map.insert("font_style".to_string(), Value::Text("italic".to_string()));
        }
        let mut decorations = Vec::new();
        if style.underline {
            decorations.push("underline");
        }
        if style.strike {
            decorations.push("strikethrough");
        }
        if !decorations.is_empty() {
            map.insert(
                "text_decoration".to_string(),
                Value::Text(decorations.join(" ")),
            );
        }
        if let Some(size) = style.size_half_points {
            let pixels = ((f64::from(size) * 2.0 / 3.0) * 100.0).round() / 100.0;
            map.insert("font_size".to_string(), Value::Float(pixels));
        }
        if let Some(font) = style.font
            && let Some(name) = self.fonts.get(&font)
            && !name.is_empty()
        {
            map.insert("font_family".to_string(), Value::Text(name.clone()));
        }
        if let Some(color) = style
            .foreground
            .and_then(|index| self.colors.get(index as usize).copied().flatten())
        {
            map.insert("color".to_string(), Value::Text(hex_color(color)));
        }
        if let Some(color) = style
            .background
            .and_then(|index| self.colors.get(index as usize).copied().flatten())
        {
            map.insert(
                "background_color".to_string(),
                Value::Text(hex_color(color)),
            );
        }
        if let Some(link) = &style.link {
            map.insert("link".to_string(), Value::Text(link.clone()));
        }
        map
    }

    fn push_char(&mut self, character: char) {
        let style = self.style_map(&self.style);
        push_run(&mut self.paragraph.runs, &character.to_string(), &style);
    }

    fn flush_pending_high(&mut self) {
        if let Some((_, style)) = self.pending_high.take() {
            push_run(&mut self.paragraph.runs, "\u{FFFD}", &style);
        }
    }

    fn push_unit(&mut self, unit: u16) {
        if let Some((high, style)) = self.pending_high.take() {
            if (0xDC00..=0xDFFF).contains(&unit) {
                let code =
                    0x10000 + ((u32::from(high) - 0xD800) << 10) + (u32::from(unit) - 0xDC00);
                let character = char::from_u32(code).expect("a surrogate pair encodes a scalar");
                push_run(&mut self.paragraph.runs, &character.to_string(), &style);
                return;
            }
            push_run(&mut self.paragraph.runs, "\u{FFFD}", &style);
        }
        if (0xD800..=0xDBFF).contains(&unit) {
            let style = self.style_map(&self.style);
            self.pending_high = Some((unit, style));
            return;
        }
        if let Some(character) = char::from_u32(u32::from(unit)) {
            self.push_char(character);
        }
    }

    fn push_char_checked(&mut self, character: char) {
        if self.skip_chars > 0 {
            self.skip_chars -= 1;
            return;
        }
        self.flush_pending_high();
        self.push_char(character);
    }

    fn push_text_checked(&mut self, text: &str) {
        for character in text.chars() {
            self.push_char_checked(character);
        }
    }

    fn reset_paragraph_properties(&mut self) {
        self.paragraph.align = None;
        self.paragraph.li = 0;
        self.paragraph.fi = 0;
        self.paragraph.outline = None;
        self.paragraph.intable = false;
    }

    fn end_paragraph(&mut self) {
        self.flush_pending_high();
        let runs = std::mem::take(&mut self.paragraph.runs);
        if runs.is_empty() {
            return;
        }
        let mut block = if let Some(level) = self.paragraph.outline {
            RichBlock::Heading {
                level: level.saturating_add(1).min(6),
                paragraph: RichParagraph {
                    align: self.paragraph.align,
                    runs,
                },
            }
        } else {
            RichBlock::Paragraph(RichParagraph {
                align: self.paragraph.align,
                runs,
            })
        };
        if self.paragraph.intable {
            self.cell_blocks.push(block);
            return;
        }
        if self.paragraph.li > 0
            && self.paragraph.fi < 0
            && let Some((ordered, index)) = strip_list_marker(&mut block)
        {
            let level = ((self.paragraph.li / 360).max(1) as u32) - 1;
            self.entries.push(Entry::ListItem {
                level,
                ordered,
                index,
                blocks: vec![block],
            });
            return;
        }
        if self.paragraph.li > 0 && self.paragraph.fi == 0 {
            if let RichBlock::Paragraph(paragraph) = block {
                self.entries.push(Entry::QuoteParagraph(paragraph));
                return;
            }
            self.entries.push(Entry::Block(block));
            return;
        }
        self.entries.push(Entry::Block(block));
    }

    fn end_cell(&mut self) {
        if !self.paragraph.runs.is_empty() {
            self.end_paragraph();
        }
        let align = self.paragraph.align;
        let mut blocks = std::mem::take(&mut self.cell_blocks);
        if blocks.is_empty() {
            blocks.push(RichBlock::Paragraph(RichParagraph::default()));
        }
        for block in &mut blocks {
            match block {
                RichBlock::Paragraph(paragraph) | RichBlock::Heading { paragraph, .. } => {
                    paragraph.align = None
                }
                _ => {}
            }
        }
        self.row_cells.push(RichCell {
            blocks,
            align,
            header: self.row_header,
        });
        self.paragraph.intable = false;
    }

    fn end_row(&mut self) {
        if !self.paragraph.runs.is_empty() {
            self.end_cell();
        }
        if !self.row_cells.is_empty() {
            self.entries.push(Entry::TableRow(RichRow {
                cells: std::mem::take(&mut self.row_cells),
            }));
        }
        self.row_header = false;
    }

    fn begin_row(&mut self) {
        self.row_cells.clear();
        self.row_header = false;
    }

    fn instruction_text(nodes: &[Node]) -> String {
        let mut out = String::new();
        for node in nodes {
            match node {
                Node::Text(text) => out.push_str(text),
                Node::Word(word, _) if word == "fldinst" => {}
                Node::Word(_, _) => {}
                Node::Symbol(ControlSymbol::Literal(character)) => out.push(*character),
                Node::Group(children) => out.push_str(&Self::instruction_text(children)),
                _ => {}
            }
        }
        out
    }

    fn hyperlink_from_instruction(instruction: &str) -> Option<String> {
        let lower = instruction.to_ascii_lowercase();
        let start = lower.find("hyperlink")? + "hyperlink".len();
        let rest = instruction[start..].trim_start();
        if let Some(quoted) = rest.strip_prefix('"') {
            let end = quoted.find('"')?;
            return Some(quoted[..end].to_string());
        }
        let token = rest
            .split_whitespace()
            .next()
            .filter(|token| !token.is_empty())?;
        Some(token.to_string())
    }

    fn handle_field(&mut self, nodes: &[Node]) {
        let mut url = None;
        for node in nodes {
            if let Node::Group(children) = node {
                let (_, destination) = group_head(children);
                if destination == Some("fldinst") {
                    url = Self::hyperlink_from_instruction(&Self::instruction_text(children));
                }
            }
        }
        for node in nodes {
            if let Node::Group(children) = node {
                let (_, destination) = group_head(children);
                if destination == Some("fldrslt") {
                    let saved = self.style.clone();
                    if let Some(url) = &url {
                        self.style.link = Some(url.clone());
                    }
                    self.walk_scoped(children);
                    self.style = saved;
                }
            }
        }
    }

    fn walk_group(&mut self, nodes: &[Node]) {
        let (ignorable, destination) = group_head(nodes);
        if destination == Some("field") {
            self.handle_field(nodes);
            return;
        }
        if ignorable || destination.is_some_and(skip_destination) {
            return;
        }
        self.walk_scoped(nodes);
    }

    fn walk_scoped(&mut self, nodes: &[Node]) {
        let saved_style = self.style.clone();
        let saved_uc = self.uc_skip;
        let saved_skip = self.skip_chars;
        self.walk_nodes(nodes);
        self.style = saved_style;
        self.uc_skip = saved_uc;
        self.skip_chars = saved_skip;
    }

    fn walk_nodes(&mut self, nodes: &[Node]) {
        for node in nodes {
            match node {
                Node::Group(children) => self.walk_group(children),
                Node::Word(name, param) => self.handle_word(name, *param),
                Node::Symbol(symbol) => self.handle_symbol(*symbol),
                Node::Text(text) => self.push_text_checked(text),
                Node::Raw(byte) => {
                    let character = decode_symbol_byte(self.codepage, *byte);
                    self.push_char_checked(character);
                }
            }
        }
    }

    fn handle_symbol(&mut self, symbol: ControlSymbol) {
        match symbol {
            ControlSymbol::Literal(character) => self.push_char_checked(character),
            ControlSymbol::HexByte(byte) => {
                let character = decode_symbol_byte(self.codepage, byte);
                self.push_char_checked(character);
            }
            ControlSymbol::NonBreakingSpace => self.push_char_checked('\u{00A0}'),
            ControlSymbol::OptionalHyphen => self.push_char_checked('\u{00AD}'),
            ControlSymbol::NonBreakingHyphen => self.push_char_checked('\u{2011}'),
            ControlSymbol::EmbeddedParagraph => self.end_paragraph(),
            ControlSymbol::Ignorable | ControlSymbol::Other(_) => {}
        }
    }

    fn handle_word(&mut self, name: &str, param: Option<i32>) {
        match name {
            "pard" => self.reset_paragraph_properties(),
            "ql" => self.paragraph.align = None,
            "qc" => self.paragraph.align = Some(TextAlign::Center),
            "qr" => self.paragraph.align = Some(TextAlign::Right),
            "qj" => self.paragraph.align = Some(TextAlign::Justify),
            "li" => self.paragraph.li = param.unwrap_or(0),
            "fi" => self.paragraph.fi = param.unwrap_or(0),
            "outlinelevel" => self.paragraph.outline = param.map(|value| value.clamp(0, 8) as u8),
            "intbl" => self.paragraph.intable = true,
            "trowd" => self.begin_row(),
            "trhdr" => self.row_header = true,
            "cellx" => {}
            "par" => self.end_paragraph(),
            "cell" => self.end_cell(),
            "row" => self.end_row(),
            "line" => self.push_char_checked('\n'),
            "tab" => self.push_char_checked('\t'),
            "plain" => {
                let link = self.style.link.take();
                self.style = CharState {
                    link,
                    ..CharState::default()
                };
            }
            "b" => self.style.bold = param != Some(0),
            "i" => self.style.italic = param != Some(0),
            "ul" => self.style.underline = param != Some(0),
            "ulnone" => self.style.underline = false,
            "strike" | "striked" => self.style.strike = param != Some(0),
            "fs" => {
                self.style.size_half_points = param
                    .map(|value| value.max(0) as u16)
                    .filter(|value| *value > 0)
            }
            "f" => self.style.font = param.map(|value| value.max(0) as u16),
            "cf" => {
                self.style.foreground = param.map(|value| value.max(0) as u16).filter(|v| *v > 0)
            }
            "highlight" | "cb" => {
                self.style.background = param.map(|value| value.max(0) as u16).filter(|v| *v > 0)
            }
            "uc" => self.uc_skip = param.unwrap_or(1).max(0) as usize,
            "u" => {
                let unit = param.unwrap_or(0) as i16 as u16;
                self.push_unit(unit);
                self.skip_chars = self.uc_skip;
            }
            "ansicpg" => {
                if let Some(code) = param {
                    self.codepage = Codepage::from_ansicpg(code.clamp(0, u16::MAX as i32) as u16);
                }
            }
            _ => {}
        }
    }

    fn finish(mut self) -> RichDocument {
        self.flush_pending_high();
        if !self.paragraph.runs.is_empty() {
            self.end_paragraph();
        }
        if !self.row_cells.is_empty() {
            self.end_row();
        }
        RichDocument::new(normalize_entries(self.entries))
    }
}

fn strip_list_marker(block: &mut RichBlock) -> Option<(bool, u64)> {
    let paragraph = match block {
        RichBlock::Paragraph(paragraph) => paragraph,
        RichBlock::Heading { paragraph, .. } => paragraph,
        _ => return None,
    };
    let first_text = paragraph.runs.first()?.text.clone();
    let first = first_text.chars().next()?;
    let (ordered, index, marker_bytes) = if first.is_ascii_digit() {
        let digit_end = first_text
            .char_indices()
            .take_while(|(_, character)| character.is_ascii_digit())
            .last()
            .map(|(offset, character)| offset + character.len_utf8())?;
        let rest = &first_text[digit_end..];
        if !rest.starts_with(".\t") && !rest.starts_with(". ") {
            return None;
        }
        let index = first_text[..digit_end].parse::<u64>().ok()?;
        (true, index, digit_end + 2)
    } else if matches!(first, '•' | '·' | '-' | '*') {
        let first_len = first.len_utf8();
        let rest = &first_text[first_len..];
        if !rest.starts_with('\t') && !rest.starts_with(' ') {
            return None;
        }
        (false, 1, first_len + 1)
    } else {
        return None;
    };
    if let Some(run) = paragraph.runs.first_mut() {
        run.text.replace_range(..marker_bytes, "");
        if run.text.is_empty() && paragraph.runs.len() > 1 {
            paragraph.runs.remove(0);
        }
    }
    Some((ordered, index))
}

fn match_item(entries: &[Entry], index: usize, level: u32) -> Option<(bool, u64)> {
    match entries.get(index) {
        Some(Entry::ListItem {
            level: item_level,
            ordered,
            index,
            ..
        }) if *item_level == level => Some((*ordered, *index)),
        _ => None,
    }
}

fn consume_list(entries: &[Entry], index: &mut usize, level: u32) -> RichList {
    let (ordered, first_index) =
        match_item(entries, *index, level).expect("a list starts with an item at its level");
    let start = if ordered { first_index } else { 1 };
    let mut items = Vec::new();
    while let Some((item_ordered, _)) = match_item(entries, *index, level) {
        if item_ordered != ordered {
            break;
        }
        let Entry::ListItem { blocks, .. } = &entries[*index] else {
            break;
        };
        let mut item_blocks = blocks.clone();
        *index += 1;
        while let Some(Entry::ListItem {
            level: nested_level,
            ..
        }) = entries.get(*index)
            && *nested_level > level
        {
            let nested_level = *nested_level;
            let nested = consume_list(entries, index, nested_level);
            item_blocks.push(RichBlock::List(nested));
        }
        items.push(item_blocks);
    }
    RichList {
        ordered,
        start,
        items,
    }
}

fn normalize_entries(entries: Vec<Entry>) -> Vec<RichBlock> {
    let mut blocks = Vec::new();
    let mut index = 0usize;
    while index < entries.len() {
        match &entries[index] {
            Entry::Block(block) => {
                blocks.push(block.clone());
                index += 1;
            }
            Entry::QuoteParagraph(_) => {
                let mut paragraphs = Vec::new();
                while let Some(Entry::QuoteParagraph(paragraph)) = entries.get(index) {
                    paragraphs.push(RichBlock::Paragraph(paragraph.clone()));
                    index += 1;
                }
                blocks.push(RichBlock::BlockQuote(paragraphs));
            }
            Entry::TableRow(_) => {
                let mut rows = Vec::new();
                while let Some(Entry::TableRow(row)) = entries.get(index) {
                    rows.push(row.clone());
                    index += 1;
                }
                let columns = rows
                    .iter()
                    .map(|row| row.cells.len())
                    .max()
                    .unwrap_or_default();
                let mut alignments = vec![None; columns];
                if let Some(first) = rows.first() {
                    for (column, cell) in first.cells.iter().enumerate() {
                        alignments[column] = cell.align;
                    }
                }
                blocks.push(RichBlock::Table(RichTable { alignments, rows }));
            }
            Entry::ListItem { level, .. } => {
                let level = *level;
                let list = consume_list(&entries, &mut index, level);
                blocks.push(RichBlock::List(list));
            }
        }
    }
    blocks
}

fn walk_tree(nodes: &[Node], builder: &mut Builder) {
    for node in nodes {
        match node {
            Node::Group(children) => {
                let (_, destination) = group_head(children);
                if destination == Some("rtf") {
                    builder.walk_nodes(children);
                } else {
                    builder.walk_group(children);
                }
            }
            _ => builder.walk_nodes(std::slice::from_ref(node)),
        }
    }
}

fn parse_rtf(bytes: &[u8]) -> Option<RichDocument> {
    let tree = parse_tree(bytes)?;
    let mut fonts = BTreeMap::new();
    let mut colors = Vec::new();
    scan_tables(&tree, &mut fonts, &mut colors);
    let mut builder = Builder::new(fonts, colors);
    walk_tree(&tree, &mut builder);
    Some(builder.finish())
}

pub fn parse(rtf: &str) -> RichDocument {
    parse_rtf(rtf.as_bytes()).unwrap_or_default()
}

pub fn parse_bytes(bytes: &[u8]) -> Option<String> {
    if bytes.is_empty() {
        return None;
    }
    parse_rtf(bytes).map(|document| render(&document))
}

struct Writer {
    fonts: Vec<(u16, String)>,
    font_ids: BTreeMap<String, u16>,
    colors: Vec<(u8, u8, u8)>,
    color_ids: BTreeMap<(u8, u8, u8), u16>,
}

impl Writer {
    fn new(document: &RichDocument) -> Self {
        let mut writer = Self {
            fonts: vec![(0, "Arial".to_string())],
            font_ids: BTreeMap::from([("Arial".to_string(), 0u16)]),
            colors: Vec::new(),
            color_ids: BTreeMap::new(),
        };
        writer.collect_blocks(&document.blocks);
        writer
    }

    fn collect_style(&mut self, style: &RichStyle) {
        if let Some(family) = style_font_family(style)
            && !self.font_ids.contains_key(family)
        {
            let id = self.fonts.len() as u16;
            self.font_ids.insert(family.to_string(), id);
            self.fonts.push((id, family.to_string()));
        }
        for color in [style_color(style), style_background(style)]
            .into_iter()
            .flatten()
        {
            if let Some(rgb) = parse_color(color)
                && !self.color_ids.contains_key(&rgb)
            {
                let id = (self.colors.len() + 1) as u16;
                self.color_ids.insert(rgb, id);
                self.colors.push(rgb);
            }
        }
    }

    fn collect_runs(&mut self, runs: &[RichRun]) {
        for run in runs {
            self.collect_style(&run.style);
        }
    }

    fn collect_blocks(&mut self, blocks: &[RichBlock]) {
        for block in blocks {
            match block {
                RichBlock::Paragraph(paragraph) | RichBlock::Heading { paragraph, .. } => {
                    self.collect_runs(&paragraph.runs)
                }
                RichBlock::List(list) => {
                    for item in &list.items {
                        self.collect_blocks(item);
                    }
                }
                RichBlock::Table(table) => {
                    for row in &table.rows {
                        for cell in &row.cells {
                            self.collect_blocks(&cell.blocks);
                        }
                    }
                }
                RichBlock::CodeBlock { text, .. } => {
                    let mut style = RichStyle::new();
                    style.insert(
                        "font_family".to_string(),
                        Value::Text("monospace".to_string()),
                    );
                    self.collect_style(&style);
                    let _ = text;
                }
                RichBlock::BlockQuote(blocks) => self.collect_blocks(blocks),
            }
        }
    }
}

fn write_rtf_text(text: &str, out: &mut String) {
    for character in text.chars() {
        match character {
            '\\' => out.push_str("\\\\"),
            '{' => out.push_str("\\{"),
            '}' => out.push_str("\\}"),
            '\n' => out.push_str("\\line "),
            '\t' => out.push_str("\\tab "),
            '\r' => {}
            character if character.is_ascii() && !character.is_control() => out.push(character),
            character => {
                let mut units = [0u16; 2];
                for unit in character.encode_utf16(&mut units) {
                    let signed = *unit as i16 as i32;
                    out.push_str(&format!("\\u{signed}?"));
                }
            }
        }
    }
}

fn write_rtf_font_name(name: &str, out: &mut String) {
    for character in name.chars() {
        match character {
            '\\' | '{' | '}' | ';' => {}
            character if character.is_ascii() && !character.is_control() => out.push(character),
            character => {
                let mut units = [0u16; 2];
                for unit in character.encode_utf16(&mut units) {
                    let signed = *unit as i16 as i32;
                    out.push_str(&format!("\\u{signed}?"));
                }
            }
        }
    }
}

fn align_control(align: Option<TextAlign>) -> &'static str {
    match align {
        None | Some(TextAlign::Left) => "\\ql",
        Some(TextAlign::Center) => "\\qc",
        Some(TextAlign::Right) => "\\qr",
        Some(TextAlign::Justify) => "\\qj",
    }
}

fn write_runs(runs: &[RichRun], writer: &Writer, out: &mut String) {
    for run in runs {
        let mut props = String::new();
        if style_is_bold(&run.style) {
            props.push_str("\\b");
        }
        if style_is_italic(&run.style) {
            props.push_str("\\i");
        }
        let (underline, strike, _) = style_decoration(&run.style);
        if underline {
            props.push_str("\\ul");
        }
        if strike {
            props.push_str("\\strike");
        }
        if let Some(size) = style_font_size(&run.style) {
            let half_points = (size * 1.5).round().clamp(1.0, f64::from(u16::MAX)) as u16;
            props.push_str(&format!("\\fs{half_points}"));
        }
        if let Some(family) = style_font_family(&run.style)
            && let Some(id) = writer.font_ids.get(family)
        {
            props.push_str(&format!("\\f{id}"));
        }
        if let Some(color) = style_color(&run.style)
            && let Some(rgb) = parse_color(color)
            && let Some(id) = writer.color_ids.get(&rgb)
        {
            props.push_str(&format!("\\cf{id}"));
        }
        if let Some(color) = style_background(&run.style)
            && let Some(rgb) = parse_color(color)
            && let Some(id) = writer.color_ids.get(&rgb)
        {
            props.push_str(&format!("\\highlight{id}"));
        }
        let mut content = String::new();
        out.push('{');
        out.push_str("\\plain");
        if !props.is_empty() {
            out.push_str(&props);
        }
        out.push(' ');
        write_rtf_text(&run.text, &mut content);
        if let Some(link) = style_link(&run.style) {
            let mut url = String::new();
            write_rtf_text(link, &mut url);
            out.push_str(&format!(
                "{{\\field{{\\*\\fldinst HYPERLINK \"{url}\"}}{{\\fldrslt {content}}}}}"
            ));
        } else {
            out.push_str(&content);
        }
        out.push('}');
    }
}

fn write_paragraph(
    paragraph: &RichParagraph,
    writer: &Writer,
    outline: Option<u8>,
    quote: bool,
    list: Option<(u32, &str)>,
    out: &mut String,
) {
    out.push_str("\\pard");
    out.push_str(align_control(paragraph.align));
    if let Some(level) = outline {
        out.push_str(&format!("\\outlinelevel{}", level.saturating_sub(1)));
    }
    if let Some((level, marker)) = list {
        let indent = 360 * i64::from(level);
        out.push_str(&format!("\\li{indent}\\fi-360 "));
        out.push_str("\\plain ");
        write_rtf_text(marker, out);
        write_rtf_text("\t", out);
    } else if quote {
        out.push_str("\\li360\\fi0 ");
        out.push_str("\\plain ");
    } else {
        out.push_str("\\plain ");
    }
    write_runs(&paragraph.runs, writer, out);
    out.push_str("\\par\n");
}

fn cell_runs(blocks: &[RichBlock]) -> Vec<RichRun> {
    let mut runs = Vec::new();
    for (index, block) in blocks.iter().enumerate() {
        if index > 0 {
            runs.push(RichRun::plain("\n"));
        }
        match block {
            RichBlock::Paragraph(paragraph) | RichBlock::Heading { paragraph, .. } => {
                for run in &paragraph.runs {
                    push_run(&mut runs, &run.text, &run.style);
                }
            }
            RichBlock::List(list) => {
                for (item_index, item) in list.items.iter().enumerate() {
                    if item_index > 0 {
                        push_run(&mut runs, "\n", &RichStyle::new());
                    }
                    for run in cell_runs(item) {
                        push_run(&mut runs, &run.text, &run.style);
                    }
                }
            }
            RichBlock::Table(table) => {
                for row in &table.rows {
                    for cell in &row.cells {
                        for run in cell_runs(&cell.blocks) {
                            push_run(&mut runs, &run.text, &run.style);
                        }
                    }
                }
            }
            RichBlock::CodeBlock { text, .. } => {
                let mut style = RichStyle::new();
                style.insert(
                    "font_family".to_string(),
                    Value::Text("monospace".to_string()),
                );
                push_run(&mut runs, text, &style);
            }
            RichBlock::BlockQuote(blocks) => {
                for run in cell_runs(blocks) {
                    push_run(&mut runs, &run.text, &run.style);
                }
            }
        }
    }
    runs
}

fn write_blocks(blocks: &[RichBlock], writer: &Writer, quote: bool, out: &mut String) {
    for block in blocks {
        match block {
            RichBlock::Paragraph(paragraph) => {
                write_paragraph(paragraph, writer, None, quote, None, out)
            }
            RichBlock::Heading { level, paragraph } => {
                write_paragraph(paragraph, writer, Some(*level), quote, None, out)
            }
            RichBlock::List(list) => write_list(list, writer, 1, out),
            RichBlock::Table(table) => {
                let columns = table
                    .rows
                    .iter()
                    .map(|row| row.cells.len())
                    .max()
                    .unwrap_or(0);
                for row in &table.rows {
                    out.push_str("\\trowd\\trgaph108\\trleft0");
                    if !row.cells.is_empty() && row.cells.iter().all(|cell| cell.header) {
                        out.push_str("\\trhdr");
                    }
                    for column in 0..columns {
                        out.push_str(&format!("\\cellx{}", 1800 * (column as i64 + 1)));
                    }
                    out.push('\n');
                    for column in 0..columns {
                        let cell = row.cells.get(column);
                        let align = cell
                            .and_then(|cell| cell.align)
                            .or_else(|| table.alignments.get(column).copied().flatten());
                        out.push_str("\\pard\\intbl");
                        out.push_str(align_control(align));
                        out.push_str("\\plain ");
                        if let Some(cell) = cell {
                            let runs = cell_runs(&cell.blocks);
                            write_runs(&runs, writer, out);
                        }
                        out.push_str("\\cell ");
                    }
                    out.push_str("\\row\n");
                }
            }
            RichBlock::CodeBlock { text, .. } => {
                let mut style = RichStyle::new();
                style.insert(
                    "font_family".to_string(),
                    Value::Text("monospace".to_string()),
                );
                let paragraph = RichParagraph::new(vec![RichRun::new(text.clone(), style)]);
                write_paragraph(&paragraph, writer, None, quote, None, out);
            }
            RichBlock::BlockQuote(blocks) => write_blocks(blocks, writer, true, out),
        }
    }
}

fn write_list(list: &RichList, writer: &Writer, level: u32, out: &mut String) {
    for (item_index, item) in list.items.iter().enumerate() {
        let marker = if list.ordered {
            format!("{}.", list.start + item_index as u64)
        } else {
            "•".to_string()
        };
        let mut first_paragraph = true;
        for block in item {
            match block {
                RichBlock::Paragraph(paragraph) => {
                    if first_paragraph {
                        write_paragraph(
                            paragraph,
                            writer,
                            None,
                            false,
                            Some((level, &marker)),
                            out,
                        );
                        first_paragraph = false;
                    } else {
                        out.push_str("\\pard\\li");
                        out.push_str(&(360 * i64::from(level)).to_string());
                        out.push_str("\\fi0 ");
                        out.push_str("\\plain ");
                        write_runs(&paragraph.runs, writer, out);
                        out.push_str("\\par\n");
                    }
                }
                RichBlock::Heading { paragraph, .. } if first_paragraph => {
                    write_paragraph_inline(paragraph, writer, Some(level), &marker, out);
                    first_paragraph = false;
                }
                RichBlock::List(nested) => write_list(nested, writer, level + 1, out),
                other => write_blocks(std::slice::from_ref(other), writer, false, out),
            }
        }
    }
}

fn write_paragraph_inline(
    paragraph: &RichParagraph,
    writer: &Writer,
    level: Option<u32>,
    marker: &str,
    out: &mut String,
) {
    let level = level.unwrap_or(1);
    out.push_str("\\pard");
    out.push_str(align_control(paragraph.align));
    let indent = 360 * i64::from(level);
    out.push_str(&format!("\\li{indent}\\fi-360 "));
    out.push_str("\\plain ");
    write_rtf_text(marker, out);
    write_rtf_text("\t", out);
    write_runs(&paragraph.runs, writer, out);
    out.push_str("\\par\n");
}

pub fn render(document: &RichDocument) -> String {
    let writer = Writer::new(document);
    let mut body = String::new();
    write_blocks(&document.blocks, &writer, false, &mut body);
    let mut out = String::from("{\\rtf1\\ansi\\ansicpg1252\\deff0\\uc1");
    out.push_str("{\\fonttbl");
    for (id, name) in &writer.fonts {
        out.push_str(&format!("{{\\f{id}\\fnil\\fcharset0 "));
        write_rtf_font_name(name, &mut out);
        out.push_str(";}");
    }
    out.push('}');
    out.push_str("{\\colortbl;");
    for (red, green, blue) in &writer.colors {
        out.push_str(&format!("\\red{red}\\green{green}\\blue{blue};"));
    }
    out.push('}');
    out.push_str(&body);
    out.push('}');
    out
}
