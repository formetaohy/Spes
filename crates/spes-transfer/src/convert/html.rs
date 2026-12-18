use super::rich::{
    RichBlock, RichCell, RichDocument, RichList, RichParagraph, RichRow, RichRun, RichStyle,
    RichTable, TextAlign, escape_html, push_run, push_style_html, style_decoration,
    style_font_family, style_is_bold, style_is_italic, style_is_monospace, style_link,
    style_weight,
};
use scraper::node::Node;
use scraper::{Html, Node as ScraperNode};
use spes_data::Value;

fn is_block_element(name: &str) -> bool {
    matches!(
        name,
        "html"
            | "body"
            | "p"
            | "div"
            | "section"
            | "article"
            | "header"
            | "footer"
            | "main"
            | "aside"
            | "nav"
            | "h1"
            | "h2"
            | "h3"
            | "h4"
            | "h5"
            | "h6"
            | "ul"
            | "ol"
            | "li"
            | "table"
            | "thead"
            | "tbody"
            | "tfoot"
            | "tr"
            | "td"
            | "th"
            | "blockquote"
            | "pre"
            | "hr"
    )
}

fn is_skipped(name: &str) -> bool {
    matches!(name, "script" | "style" | "noscript" | "head")
}

fn parse_align(value: &str) -> Option<TextAlign> {
    TextAlign::parse(value)
}

fn parse_length_px(value: &str) -> Option<f64> {
    let value = value.trim().to_ascii_lowercase();
    if let Some(number) = value.strip_suffix("px") {
        return number.trim().parse::<f64>().ok();
    }
    if let Some(number) = value.strip_suffix("pt") {
        return number
            .trim()
            .parse::<f64>()
            .ok()
            .map(|points| points * 4.0 / 3.0);
    }
    if let Some(number) = value.strip_suffix("em") {
        return number.trim().parse::<f64>().ok().map(|em| em * 16.0);
    }
    None
}

fn parse_css_declarations(css: &str, style: &mut RichStyle) -> Option<TextAlign> {
    let mut align = None;
    for declaration in css.split(';') {
        let Some((key, value)) = declaration.split_once(':') else {
            continue;
        };
        let key = key.trim().to_ascii_lowercase();
        let value = value.trim();
        if value.is_empty() {
            continue;
        }
        match key.as_str() {
            "color" => {
                style.insert("color".to_string(), Value::Text(value.to_string()));
            }
            "background-color" | "background" => {
                style.insert(
                    "background_color".to_string(),
                    Value::Text(value.to_string()),
                );
            }
            "font-weight" => match value.to_ascii_lowercase().as_str() {
                "bold" | "bolder" => {
                    style.insert("font_weight".to_string(), Value::Int(700));
                }
                "normal" => {
                    style.insert("font_weight".to_string(), Value::Int(400));
                }
                "lighter" => {
                    style.insert("font_weight".to_string(), Value::Int(300));
                }
                other => {
                    if let Ok(weight) = other.parse::<i64>() {
                        style.insert("font_weight".to_string(), Value::Int(weight));
                    }
                }
            },
            "font-style" => {
                style.insert(
                    "font_style".to_string(),
                    Value::Text(value.to_ascii_lowercase()),
                );
            }
            "font-size" => {
                if let Some(size) = parse_length_px(value) {
                    style.insert("font_size".to_string(), Value::Float(size));
                }
            }
            "font-family" => {
                let family = value
                    .split(',')
                    .next()
                    .unwrap_or(value)
                    .trim()
                    .trim_matches(['\'', '"'])
                    .to_string();
                if !family.is_empty() {
                    style.insert("font_family".to_string(), Value::Text(family));
                }
            }
            "text-decoration" | "text-decoration-line" => {
                let mut tokens = Vec::new();
                for token in value.split_whitespace() {
                    match token.to_ascii_lowercase().as_str() {
                        "underline" => tokens.push("underline"),
                        "line-through" => tokens.push("strikethrough"),
                        "overline" => tokens.push("overline"),
                        "none" => {}
                        _ => {}
                    }
                }
                if tokens.is_empty() {
                    style.remove("text_decoration");
                } else {
                    style.insert(
                        "text_decoration".to_string(),
                        Value::Text(super::rich::canonical_decoration(&tokens)),
                    );
                }
            }
            "text-align" => {
                align = parse_align(value);
            }
            _ => {}
        }
    }
    align
}

fn merge_decoration(style: &mut RichStyle, token: &str) {
    let existing = match style.get("text_decoration") {
        Some(Value::Text(text)) => text.clone(),
        _ => String::new(),
    };
    let mut tokens: Vec<&str> = existing.split_whitespace().collect();
    if !tokens.contains(&token) {
        tokens.push(token);
    }
    style.insert(
        "text_decoration".to_string(),
        Value::Text(super::rich::canonical_decoration(&tokens)),
    );
}

fn apply_tag_style(
    style: &mut RichStyle,
    name: &str,
    element: &scraper::node::Element,
) -> Option<TextAlign> {
    match name {
        "b" | "strong" => {
            style.insert("font_weight".to_string(), Value::Int(700));
        }
        "i" | "em" => {
            style.insert("font_style".to_string(), Value::Text("italic".to_string()));
        }
        "u" | "ins" => merge_decoration(style, "underline"),
        "s" | "del" | "strike" => merge_decoration(style, "strikethrough"),
        "code" | "kbd" | "samp" | "pre" => {
            style.insert(
                "font_family".to_string(),
                Value::Text("monospace".to_string()),
            );
        }
        "mark" => {
            style.insert(
                "background_color".to_string(),
                Value::Text("yellow".to_string()),
            );
        }
        "a" => {
            if let Some(href) = element.attr("href")
                && !href.is_empty()
            {
                style.insert("link".to_string(), Value::Text(href.to_string()));
            }
        }
        _ => {}
    }
    let mut align = element.attr("align").and_then(parse_align);
    if let Some(css) = element.attr("style")
        && let Some(css_align) = parse_css_declarations(css, style)
    {
        align = Some(css_align);
    }
    align
}

fn apply_block_element_style(
    inherited: &RichStyle,
    element: &scraper::node::Element,
) -> (RichStyle, Option<TextAlign>) {
    let mut style = inherited.clone();
    let align = apply_tag_style(&mut style, element.name(), element);
    (style, align)
}

fn has_block_child(node: &ego_tree::NodeRef<'_, ScraperNode>) -> bool {
    node.children().any(|child| match child.value() {
        Node::Element(element) => is_block_element(element.name()),
        _ => false,
    })
}

enum InlineFragment {
    Text(String, RichStyle),
    Break(RichStyle),
}

struct InlineFragments {
    fragments: Vec<InlineFragment>,
}

impl InlineFragments {
    fn new() -> Self {
        Self {
            fragments: Vec::new(),
        }
    }

    fn text(&mut self, text: &str, style: &RichStyle) {
        if !text.is_empty() {
            self.fragments
                .push(InlineFragment::Text(text.to_string(), style.clone()));
        }
    }

    fn line_break(&mut self, style: &RichStyle) {
        self.fragments.push(InlineFragment::Break(style.clone()));
    }

    fn collect_node(&mut self, node: &ego_tree::NodeRef<'_, ScraperNode>, inherited: &RichStyle) {
        match node.value() {
            Node::Text(text) => self.text(text, inherited),
            Node::Element(element) => {
                let name = element.name();
                if is_skipped(name) {
                    return;
                }
                if name == "br" {
                    self.line_break(inherited);
                    return;
                }
                if matches!(name, "img" | "input" | "hr") {
                    return;
                }
                let mut style = inherited.clone();
                apply_tag_style(&mut style, name, element);
                for child in node.children() {
                    self.collect_node(&child, &style);
                }
            }
            _ => {
                for child in node.children() {
                    self.collect_node(&child, inherited);
                }
            }
        }
    }

    fn finish(self) -> Vec<RichRun> {
        let mut chars: Vec<(char, RichStyle)> = Vec::new();
        let mut pending_space: Option<RichStyle> = None;
        for fragment in self.fragments {
            match fragment {
                InlineFragment::Text(text, style) => {
                    for character in text.chars() {
                        if character.is_whitespace() {
                            if !chars.is_empty()
                                && chars.last().is_some_and(|(last, _)| *last != '\n')
                            {
                                pending_space.get_or_insert_with(|| style.clone());
                            }
                            continue;
                        }
                        if let Some(space_style) = pending_space.take()
                            && !chars.is_empty()
                            && chars.last().is_some_and(|(last, _)| *last != '\n')
                        {
                            chars.push((' ', space_style));
                        }
                        chars.push((character, style.clone()));
                    }
                }
                InlineFragment::Break(style) => {
                    pending_space = None;
                    while chars.last().is_some_and(|(last, _)| *last == ' ') {
                        chars.pop();
                    }
                    if chars.last().is_none_or(|(last, _)| *last != '\n') {
                        chars.push(('\n', style));
                    }
                }
            }
        }
        let mut runs = Vec::new();
        let mut current_style: Option<RichStyle> = None;
        let mut current_text = String::new();
        for (character, style) in chars {
            if current_style
                .as_ref()
                .is_some_and(|current| *current == style)
            {
                current_text.push(character);
                continue;
            }
            if let Some(previous) = current_style.take() {
                push_run(&mut runs, &current_text, &previous);
                current_text.clear();
            }
            current_style = Some(style);
            current_text.push(character);
        }
        if let Some(previous) = current_style {
            push_run(&mut runs, &current_text, &previous);
        }
        runs
    }
}

fn collect_inline_children(
    node: &ego_tree::NodeRef<'_, ScraperNode>,
    inherited: &RichStyle,
) -> Vec<RichRun> {
    let mut fragments = InlineFragments::new();
    for child in node.children() {
        fragments.collect_node(&child, inherited);
    }
    fragments.finish()
}

fn flush_inline(
    nodes: &mut Vec<ego_tree::NodeRef<'_, ScraperNode>>,
    inherited: &RichStyle,
    blocks: &mut Vec<RichBlock>,
) {
    if nodes.is_empty() {
        return;
    }
    let mut fragments = InlineFragments::new();
    for node in nodes.drain(..) {
        fragments.collect_node(&node, inherited);
    }
    let runs = fragments.finish();
    if !runs.is_empty() {
        blocks.push(RichBlock::Paragraph(RichParagraph::new(runs)));
    }
}

fn parse_children(
    node: &ego_tree::NodeRef<'_, ScraperNode>,
    inherited: &RichStyle,
    blocks: &mut Vec<RichBlock>,
) {
    let mut inline = Vec::new();
    for child in node.children() {
        match child.value() {
            Node::Element(element) => {
                let name = element.name();
                if is_skipped(name) {
                    continue;
                }
                if is_block_element(name) {
                    flush_inline(&mut inline, inherited, blocks);
                    parse_block_element(&child, inherited, blocks);
                } else {
                    inline.push(child);
                }
            }
            Node::Text(_) => inline.push(child),
            _ => inline.push(child),
        }
    }
    flush_inline(&mut inline, inherited, blocks);
}

fn parse_list_item(
    node: &ego_tree::NodeRef<'_, ScraperNode>,
    inherited: &RichStyle,
) -> Vec<RichBlock> {
    let element = match node.value() {
        Node::Element(element) => element,
        _ => return Vec::new(),
    };
    let (style, _) = apply_block_element_style(inherited, element);
    let mut blocks = Vec::new();
    parse_children(node, &style, &mut blocks);
    blocks
}

fn parse_list(
    node: &ego_tree::NodeRef<'_, ScraperNode>,
    ordered: bool,
    inherited: &RichStyle,
) -> RichList {
    let element = match node.value() {
        Node::Element(element) => element,
        _ => unreachable!("a list node is an element"),
    };
    let start = if ordered {
        element
            .attr("start")
            .and_then(|value| value.trim().parse::<u64>().ok())
            .unwrap_or(1)
    } else {
        1
    };
    let (item_style, _) = apply_block_element_style(inherited, element);
    let mut items = Vec::new();
    for child in node.children() {
        if let Node::Element(child_element) = child.value() {
            match child_element.name() {
                "li" => items.push(parse_list_item(&child, &item_style)),
                "ul" | "ol" => {
                    let nested = parse_list(&child, child_element.name() == "ol", &item_style);
                    if let Some(last) = items.last_mut() {
                        last.push(RichBlock::List(nested));
                    } else {
                        items.push(vec![RichBlock::List(nested)]);
                    }
                }
                _ => {}
            }
        }
    }
    RichList {
        ordered,
        start,
        items,
    }
}

fn parse_table_rows(
    node: &ego_tree::NodeRef<'_, ScraperNode>,
    in_head: bool,
    inherited: &RichStyle,
    rows: &mut Vec<RichRow>,
) {
    for child in node.children() {
        let Node::Element(element) = child.value() else {
            continue;
        };
        match element.name() {
            "thead" | "tbody" | "tfoot" => {
                let head = in_head || element.name() == "thead";
                parse_table_rows(&child, head, inherited, rows);
            }
            "tr" => {
                let (row_style, _) = apply_block_element_style(inherited, element);
                let mut cells = Vec::new();
                for cell in child.children() {
                    let Node::Element(cell_element) = cell.value() else {
                        continue;
                    };
                    let name = cell_element.name();
                    if name != "td" && name != "th" {
                        continue;
                    }
                    let (cell_style, cell_align) =
                        apply_block_element_style(&row_style, cell_element);
                    let mut blocks = Vec::new();
                    parse_children(&cell, &cell_style, &mut blocks);
                    if blocks.is_empty() {
                        blocks.push(RichBlock::Paragraph(RichParagraph::default()));
                    }
                    cells.push(RichCell {
                        blocks,
                        align: cell_align,
                        header: name == "th" || in_head,
                    });
                }
                rows.push(RichRow { cells });
            }
            _ => {}
        }
    }
}

fn parse_table(node: &ego_tree::NodeRef<'_, ScraperNode>, inherited: &RichStyle) -> RichTable {
    let element = match node.value() {
        Node::Element(element) => element,
        _ => unreachable!("a table node is an element"),
    };
    let (style, _) = apply_block_element_style(inherited, element);
    let mut rows = Vec::new();
    parse_table_rows(node, false, &style, &mut rows);
    let column_count = rows
        .iter()
        .map(|row| row.cells.len())
        .max()
        .unwrap_or_default();
    let mut alignments = vec![None; column_count];
    if let Some(first) = rows.first() {
        for (index, cell) in first.cells.iter().enumerate() {
            alignments[index] = cell.align;
        }
    }
    RichTable { alignments, rows }
}

fn raw_text(node: &ego_tree::NodeRef<'_, ScraperNode>, out: &mut String) {
    match node.value() {
        Node::Text(text) => out.push_str(text),
        Node::Element(element) => {
            if element.name() == "br" {
                out.push('\n');
                return;
            }
            for child in node.children() {
                raw_text(&child, out);
            }
        }
        _ => {
            for child in node.children() {
                raw_text(&child, out);
            }
        }
    }
}

fn code_language(element: &scraper::node::Element) -> Option<String> {
    element
        .attr("class")
        .and_then(|class| {
            class
                .split_whitespace()
                .find_map(|token| token.strip_prefix("language-"))
        })
        .map(str::to_string)
}

fn parse_block_element(
    node: &ego_tree::NodeRef<'_, ScraperNode>,
    inherited: &RichStyle,
    blocks: &mut Vec<RichBlock>,
) {
    let Node::Element(element) = node.value() else {
        parse_children(node, inherited, blocks);
        return;
    };
    let name = element.name();
    if is_skipped(name) {
        return;
    }
    match name {
        "p" => {
            let (style, align) = apply_block_element_style(inherited, element);
            let runs = collect_inline_children(node, &style);
            if !runs.is_empty() {
                blocks.push(RichBlock::Paragraph(RichParagraph { align, runs }));
            }
        }
        "html" | "body" | "div" | "section" | "article" | "header" | "footer" | "main"
        | "aside" | "nav" | "figure" | "figcaption" => {
            let (style, align) = apply_block_element_style(inherited, element);
            if has_block_child(node) {
                parse_children(node, &style, blocks);
            } else {
                let runs = collect_inline_children(node, &style);
                if !runs.is_empty() {
                    blocks.push(RichBlock::Paragraph(RichParagraph { align, runs }));
                }
            }
        }
        "h1" | "h2" | "h3" | "h4" | "h5" | "h6" => {
            let level = name[1..].parse::<u8>().expect("a heading level digit");
            let (style, align) = apply_block_element_style(inherited, element);
            let runs = collect_inline_children(node, &style);
            blocks.push(RichBlock::Heading {
                level,
                paragraph: RichParagraph { align, runs },
            });
        }
        "ul" | "ol" => {
            blocks.push(RichBlock::List(parse_list(node, name == "ol", inherited)));
        }
        "table" => {
            blocks.push(RichBlock::Table(parse_table(node, inherited)));
        }
        "blockquote" => {
            let (style, _) = apply_block_element_style(inherited, element);
            let mut inner = Vec::new();
            parse_children(node, &style, &mut inner);
            if !inner.is_empty() {
                blocks.push(RichBlock::BlockQuote(inner));
            }
        }
        "pre" => {
            let mut text = String::new();
            raw_text(node, &mut text);
            let language = node
                .children()
                .find_map(|child| match child.value() {
                    Node::Element(child_element) if child_element.name() == "code" => {
                        code_language(child_element)
                    }
                    _ => None,
                })
                .or_else(|| code_language(element));
            blocks.push(RichBlock::CodeBlock { language, text });
        }
        "li" | "tr" | "td" | "th" | "thead" | "tbody" | "tfoot" => {
            parse_children(node, inherited, blocks);
        }
        "hr" => {}
        _ => {
            let (style, _) = apply_block_element_style(inherited, element);
            parse_children(node, &style, blocks);
        }
    }
}

pub fn parse_html(html: &str) -> RichDocument {
    let document = Html::parse_fragment(html);
    let mut blocks = Vec::new();
    parse_children(&document.tree.root(), &RichStyle::new(), &mut blocks);
    RichDocument::new(blocks)
}

pub(crate) fn render_runs_html(runs: &[RichRun], out: &mut String) {
    for run in runs {
        let mut inner = escape_html(&run.text);
        if style_is_monospace(&run.style) {
            inner = format!("<code>{inner}</code>");
        }
        let mut css = RichStyle::new();
        if let Some(weight) = style_weight(&run.style)
            && weight != 700
            && !(style_is_bold(&run.style) && weight == 700)
        {
            css.insert("font_weight".to_string(), Value::Int(weight));
        }
        if !style_is_italic(&run.style)
            && let Some(Value::Text(font_style)) = run.style.get("font_style")
        {
            css.insert("font_style".to_string(), Value::Text(font_style.clone()));
        }
        for key in ["color", "background_color", "font_size"] {
            if let Some(value) = run.style.get(key) {
                css.insert(key.to_string(), value.clone());
            }
        }
        if !style_is_monospace(&run.style)
            && let Some(family) = style_font_family(&run.style)
        {
            css.insert("font_family".to_string(), Value::Text(family.to_string()));
        }
        let (underline, strike, overline) = style_decoration(&run.style);
        if overline {
            let mut decoration = String::from("overline");
            if underline {
                decoration.push_str(" underline");
            }
            if strike {
                decoration.push_str(" strikethrough");
            }
            css.insert("text_decoration".to_string(), Value::Text(decoration));
        }
        if style_is_italic(&run.style) {
            inner = format!("<em>{inner}</em>");
        }
        if style_is_bold(&run.style) {
            inner = format!("<strong>{inner}</strong>");
        }
        if underline && !overline {
            inner = format!("<u>{inner}</u>");
        }
        if strike && !overline {
            inner = format!("<del>{inner}</del>");
        }
        if let Some(link) = style_link(&run.style) {
            inner = format!("<a href=\"{}\">{inner}</a>", escape_html(link));
        }
        let mut extra = String::new();
        push_style_html(&css, &mut extra, &[]);
        if !extra.is_empty() {
            inner = format!("<span{extra}>{inner}</span>");
        }
        out.push_str(&inner);
    }
}

fn align_attribute(align: Option<TextAlign>, out: &mut String) {
    if let Some(align) = align
        && align != TextAlign::Left
    {
        out.push_str(&format!(" style=\"text-align:{}\"", align.name()));
    }
}

fn render_cell_blocks(blocks: &[RichBlock], out: &mut String) {
    if let [RichBlock::Paragraph(paragraph)] = blocks {
        render_runs_html(&paragraph.runs, out);
        return;
    }
    render_blocks(blocks, out);
}

fn render_blocks(blocks: &[RichBlock], out: &mut String) {
    for (index, block) in blocks.iter().enumerate() {
        if index > 0 {
            out.push('\n');
        }
        match block {
            RichBlock::Paragraph(paragraph) => {
                out.push_str("<p");
                align_attribute(paragraph.align, out);
                out.push('>');
                render_runs_html(&paragraph.runs, out);
                out.push_str("</p>");
            }
            RichBlock::Heading { level, paragraph } => {
                out.push_str(&format!("<h{level}"));
                align_attribute(paragraph.align, out);
                out.push('>');
                render_runs_html(&paragraph.runs, out);
                out.push_str(&format!("</h{level}>"));
            }
            RichBlock::List(list) => {
                if list.ordered {
                    if list.start == 1 {
                        out.push_str("<ol>");
                    } else {
                        out.push_str(&format!("<ol start=\"{}\">", list.start));
                    }
                } else {
                    out.push_str("<ul>");
                }
                for item in &list.items {
                    out.push_str("<li>");
                    render_cell_blocks(item, out);
                    out.push_str("</li>");
                }
                out.push_str(if list.ordered { "</ol>" } else { "</ul>" });
            }
            RichBlock::Table(table) => {
                out.push_str("<table>");
                for row in &table.rows {
                    out.push_str("<tr>");
                    for (column, cell) in row.cells.iter().enumerate() {
                        let tag = if cell.header { "th" } else { "td" };
                        out.push('<');
                        out.push_str(tag);
                        let align = cell
                            .align
                            .or_else(|| table.alignments.get(column).copied().flatten());
                        align_attribute(align, out);
                        out.push('>');
                        render_cell_blocks(&cell.blocks, out);
                        out.push_str("</");
                        out.push_str(tag);
                        out.push('>');
                    }
                    out.push_str("</tr>");
                }
                out.push_str("</table>");
            }
            RichBlock::CodeBlock { language, text } => {
                out.push_str("<pre><code");
                if let Some(language) = language {
                    out.push_str(&format!(" class=\"language-{}\"", escape_html(language)));
                }
                out.push('>');
                out.push_str(&escape_html(text));
                out.push_str("</code></pre>");
            }
            RichBlock::BlockQuote(blocks) => {
                out.push_str("<blockquote>");
                render_blocks(blocks, out);
                out.push_str("</blockquote>");
            }
        }
    }
}

pub fn render_html(document: &RichDocument) -> String {
    let mut out = String::new();
    render_blocks(&document.blocks, &mut out);
    out
}

pub(crate) fn render_block_html(block: &RichBlock) -> String {
    let mut out = String::new();
    render_blocks(std::slice::from_ref(block), &mut out);
    out
}

pub(crate) fn style_from_inline_tag(tag: &str) -> Option<RichStyle> {
    let name = tag
        .trim()
        .trim_start_matches('<')
        .trim_start_matches('/')
        .trim_end_matches('>')
        .trim_end_matches('/')
        .trim()
        .split(|character: char| character.is_whitespace() || character == '/')
        .next()?
        .to_ascii_lowercase();
    let fragment = Html::parse_fragment(&format!("{tag}x"));
    for node in fragment.tree.root().descendants() {
        if let Node::Element(element) = node.value()
            && element.name().eq_ignore_ascii_case(&name)
        {
            let mut style = RichStyle::new();
            let _ = apply_tag_style(&mut style, element.name(), element);
            return Some(style);
        }
    }
    None
}
