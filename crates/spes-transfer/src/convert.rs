use scraper::node::Node;
use scraper::{Html, Node as ScraperNode};
use spes_data::{RichText, RichTextSpan, Value};
use std::collections::BTreeMap;
use std::ops::Deref;

type Style = BTreeMap<String, Value>;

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

fn push_style_html(spec: &Style, out: &mut String) {
    let mut declarations = Vec::new();
    if let Some(Value::Text(color)) = spec.get("color") {
        declarations.push(format!("color:{color}"));
    }
    if let Some(Value::Text(color)) = spec.get("background_color") {
        declarations.push(format!("background-color:{color}"));
    }
    if let Some(Value::Int(weight)) = spec.get("font_weight") {
        declarations.push(format!("font-weight:{weight}"));
    } else if let Some(Value::Text(style)) = spec.get("font_style") {
        declarations.push(format!("font-style:{style}"));
    }
    if let Some(Value::Float(size)) = spec.get("font_size") {
        declarations.push(format!("font-size:{size}px"));
    } else if let Some(Value::Int(size)) = spec.get("font_size") {
        declarations.push(format!("font-size:{size}px"));
    }
    if let Some(Value::Text(family)) = spec.get("font_family") {
        declarations.push(format!("font-family:{}", escape_html(family)));
    }
    if let Some(Value::Text(decoration)) = spec.get("text_decoration") {
        let mut tokens = Vec::new();
        if decoration.contains("underline") || decoration.contains("double_underline") {
            tokens.push("underline");
        }
        if decoration.contains("strikethrough") {
            tokens.push("line-through");
        }
        if decoration.contains("overline") {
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

fn style_runs(rich: &RichText) -> Vec<(String, Style)> {
    let chars: Vec<char> = rich.text().chars().collect();
    let mut runs: Vec<(String, Style)> = Vec::new();
    let mut cursor = 0usize;
    while cursor < chars.len() {
        let active = rich
            .spans()
            .iter()
            .find(|span| span.start <= cursor && cursor < span.end);
        let end = active.map_or_else(
            || {
                rich.spans()
                    .iter()
                    .filter(|span| span.start > cursor)
                    .map(|span| span.start)
                    .min()
                    .unwrap_or(chars.len())
            },
            |span| span.end,
        );
        let text: String = chars[cursor..end].iter().collect();
        let style = active.map_or_else(Style::new, |span| span.style.clone());
        if let Some((last_text, last_style)) = runs.last_mut()
            && *last_style == style
        {
            last_text.push_str(&text);
        } else {
            runs.push((text, style));
        }
        cursor = end;
    }
    runs
}

pub fn rich_to_html(rich: &RichText) -> String {
    let mut out = String::new();
    for (text, style) in style_runs(rich) {
        if style.is_empty() {
            out.push_str(&escape_html(&text));
            continue;
        }
        out.push_str("<span");
        push_style_html(&style, &mut out);
        out.push('>');
        out.push_str(&escape_html(&text));
        out.push_str("</span>");
    }
    out
}

fn is_block(name: &str) -> bool {
    matches!(
        name,
        "p" | "div"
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
            | "li"
            | "ul"
            | "ol"
            | "blockquote"
            | "pre"
            | "table"
            | "tr"
            | "td"
            | "th"
    )
}

fn html_root(html: &str) -> Html {
    Html::parse_fragment(html)
}

fn parse_css_declarations(style: &str, target: &mut Style) {
    for declaration in style.split(';') {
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
                target.insert("color".to_string(), Value::Text(value.to_string()));
            }
            "background-color" | "background" => {
                target.insert(
                    "background_color".to_string(),
                    Value::Text(value.to_string()),
                );
            }
            "font-weight" => {
                if let Ok(weight) = value.parse::<i64>() {
                    target.insert("font_weight".to_string(), Value::Int(weight));
                } else if value == "bold" {
                    target.insert("font_weight".to_string(), Value::Int(700));
                }
            }
            "font-style" => {
                target.insert("font_style".to_string(), Value::Text(value.to_string()));
            }
            "font-size" => {
                let number = value.trim_end_matches("px").trim();
                if let Ok(size) = number.parse::<f64>() {
                    target.insert("font_size".to_string(), Value::Float(size));
                }
            }
            "font-family" => {
                let family = value.trim_matches(['\'', '"']).to_string();
                target.insert("font_family".to_string(), Value::Text(family));
            }
            "text-decoration" | "text-decoration-line" => {
                let mut tokens = Vec::new();
                for token in value.split_whitespace() {
                    match token {
                        "underline" => tokens.push("underline"),
                        "line-through" => tokens.push("strikethrough"),
                        "overline" => tokens.push("overline"),
                        _ => {}
                    }
                }
                if !tokens.is_empty() {
                    target.insert("text_decoration".to_string(), Value::Text(tokens.join(" ")));
                }
            }
            _ => {}
        }
    }
}

fn merge_decoration(style: &mut Style, token: &str) {
    let existing = match style.get("text_decoration") {
        Some(Value::Text(text)) => text.clone(),
        _ => String::new(),
    };
    if existing.split_whitespace().any(|part| part == token) {
        return;
    }
    let value = if existing.is_empty() {
        token.to_string()
    } else {
        format!("{existing} {token}")
    };
    style.insert("text_decoration".to_string(), Value::Text(value));
}

fn apply_html_element(style: &mut Style, name: &str, css: Option<&str>) {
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
        _ => {}
    }
    if let Some(css) = css {
        parse_css_declarations(css, style);
    }
}

fn collapse_html_text(text: &str) -> String {
    let mut out = String::with_capacity(text.len());
    let mut pending_space = false;
    for character in text.chars() {
        if character.is_whitespace() {
            pending_space = true;
            continue;
        }
        if pending_space {
            out.push(' ');
            pending_space = false;
        }
        out.push(character);
    }
    if pending_space {
        out.push(' ');
    }
    out
}

struct RichCollector {
    text: String,
    chars: usize,
    spans: Vec<RichTextSpan>,
}

impl RichCollector {
    fn new() -> Self {
        Self {
            text: String::new(),
            chars: 0,
            spans: Vec::new(),
        }
    }

    fn push(&mut self, value: &str, style: &Style) {
        if value.is_empty() {
            return;
        }
        let start = self.chars;
        self.text.push_str(value);
        self.chars += value.chars().count();
        if start == self.chars || style.is_empty() {
            return;
        }
        if let Some(last) = self.spans.last_mut()
            && last.end == start
            && last.style == *style
        {
            last.end = self.chars;
            return;
        }
        self.spans
            .push(RichTextSpan::new(start, self.chars, style.clone()));
    }

    fn newline(&mut self, style: &Style) {
        if !self.text.is_empty() && !self.text.ends_with('\n') {
            self.push("\n", style);
        }
    }

    fn finish(mut self) -> RichText {
        while self.text.ends_with('\n') {
            self.text.pop();
            self.chars -= 1;
        }
        self.spans.retain(|span| span.end <= self.chars);
        RichText::new(self.text, self.spans)
    }
}

fn walk_rich(
    node: &ego_tree::NodeRef<'_, ScraperNode>,
    inherited: &Style,
    collector: &mut RichCollector,
) {
    match node.value() {
        Node::Text(text) => {
            let collapsed = collapse_html_text(text.deref());
            collector.push(&collapsed, inherited);
        }
        Node::Element(element) => {
            let name = element.name();
            if matches!(name, "script" | "style" | "noscript" | "head") {
                return;
            }
            if name == "br" {
                collector.push("\n", &Style::new());
                return;
            }
            let block = is_block(name);
            if block {
                collector.newline(inherited);
            }
            let mut style = inherited.clone();
            apply_html_element(&mut style, name, element.attr("style"));
            for child in node.children() {
                walk_rich(&child, &style, collector);
            }
            if block {
                collector.newline(&style);
            }
        }
        _ => {
            for child in node.children() {
                walk_rich(&child, inherited, collector);
            }
        }
    }
}

pub fn html_to_rich(html: &str) -> RichText {
    let document = html_root(html);
    let mut collector = RichCollector::new();
    let style = Style::new();
    walk_rich(&document.tree.root(), &style, &mut collector);
    collector.finish()
}

fn walk_plain(node: &ego_tree::NodeRef<'_, ScraperNode>, out: &mut String) {
    match node.value() {
        Node::Text(text) => out.push_str(text.deref()),
        Node::Element(element) => {
            let name = element.name();
            if matches!(name, "script" | "style" | "noscript" | "head") {
                return;
            }
            if name == "br" {
                out.push('\n');
                return;
            }
            let block = is_block(name);
            if block && !out.is_empty() && !out.ends_with('\n') {
                out.push('\n');
            }
            for child in node.children() {
                walk_plain(&child, out);
            }
            if block && !out.ends_with('\n') {
                out.push('\n');
            }
        }
        _ => {
            for child in node.children() {
                walk_plain(&child, out);
            }
        }
    }
}

fn normalize_plain(text: &str) -> String {
    let mut lines = Vec::new();
    let mut current = String::new();
    for character in text.chars() {
        if character == '\n' {
            let line = current.trim_end();
            if !line.is_empty() || !lines.is_empty() {
                lines.push(line.to_string());
            }
            current.clear();
        } else if character.is_whitespace() && !current.ends_with(' ') {
            current.push(' ');
        } else if !character.is_whitespace() {
            current.push(character);
        }
    }
    let last = current.trim();
    if !last.is_empty() {
        lines.push(last.to_string());
    }
    let mut out = lines.join("\n");
    while out.contains("\n\n\n") {
        out = out.replace("\n\n\n", "\n\n");
    }
    out.trim().to_string()
}

pub fn html_to_plain(html: &str) -> String {
    let document = html_root(html);
    let mut out = String::new();
    walk_plain(&document.tree.root(), &mut out);
    normalize_plain(&out)
}

fn markdown_options() -> pulldown_cmark::Options {
    pulldown_cmark::Options::ENABLE_STRIKETHROUGH | pulldown_cmark::Options::ENABLE_TASKLISTS
}

fn heading_prefix(level: pulldown_cmark::HeadingLevel) -> &'static str {
    match level {
        pulldown_cmark::HeadingLevel::H1 => "# ",
        pulldown_cmark::HeadingLevel::H2 => "## ",
        pulldown_cmark::HeadingLevel::H3 => "### ",
        pulldown_cmark::HeadingLevel::H4 => "#### ",
        pulldown_cmark::HeadingLevel::H5 => "##### ",
        pulldown_cmark::HeadingLevel::H6 => "###### ",
    }
}

fn heading_tag(level: pulldown_cmark::HeadingLevel) -> &'static str {
    match level {
        pulldown_cmark::HeadingLevel::H1 => "h1",
        pulldown_cmark::HeadingLevel::H2 => "h2",
        pulldown_cmark::HeadingLevel::H3 => "h3",
        pulldown_cmark::HeadingLevel::H4 => "h4",
        pulldown_cmark::HeadingLevel::H5 => "h5",
        pulldown_cmark::HeadingLevel::H6 => "h6",
    }
}

pub fn markdown_to_html(markdown: &str) -> String {
    use pulldown_cmark::{Event, Parser, Tag, TagEnd};
    let parser = Parser::new_ext(markdown, markdown_options());
    let mut out = String::new();
    for event in parser {
        match event {
            Event::Start(tag) => match tag {
                Tag::Paragraph => out.push_str("<p>"),
                Tag::Heading { level, .. } => {
                    out.push('<');
                    out.push_str(heading_tag(level));
                    out.push('>');
                }
                Tag::BlockQuote(_) => out.push_str("<blockquote>"),
                Tag::CodeBlock(_) => out.push_str("<pre><code>"),
                Tag::List(Some(start)) => {
                    if start == 1 {
                        out.push_str("<ol>");
                    } else {
                        out.push_str(&format!("<ol start=\"{start}\">"));
                    }
                }
                Tag::List(None) => out.push_str("<ul>"),
                Tag::Item => out.push_str("<li>"),
                Tag::Emphasis => out.push_str("<em>"),
                Tag::Strong => out.push_str("<strong>"),
                Tag::Strikethrough => out.push_str("<del>"),
                Tag::Link { dest_url, .. } => {
                    out.push_str("<a href=\"");
                    out.push_str(&escape_html(&dest_url));
                    out.push_str("\">");
                }
                Tag::Image { dest_url, .. } => {
                    out.push_str("<img src=\"");
                    out.push_str(&escape_html(&dest_url));
                    out.push_str("\" alt=\"");
                }
                _ => {}
            },
            Event::End(tag) => match tag {
                TagEnd::Paragraph => out.push_str("</p>\n"),
                TagEnd::Heading(level) => {
                    out.push_str("</");
                    out.push_str(heading_tag(level));
                    out.push_str(">\n");
                }
                TagEnd::BlockQuote(_) => out.push_str("</blockquote>\n"),
                TagEnd::CodeBlock => out.push_str("</code></pre>\n"),
                TagEnd::List(ordered) => out.push_str(if ordered { "</ol>\n" } else { "</ul>\n" }),
                TagEnd::Item => out.push_str("</li>\n"),
                TagEnd::Emphasis => out.push_str("</em>"),
                TagEnd::Strong => out.push_str("</strong>"),
                TagEnd::Strikethrough => out.push_str("</del>"),
                TagEnd::Link => out.push_str("</a>"),
                TagEnd::Image => out.push_str("\">"),
                _ => {}
            },
            Event::Text(text) => out.push_str(&escape_html(&text)),
            Event::Code(text) => {
                out.push_str("<code>");
                out.push_str(&escape_html(&text));
                out.push_str("</code>");
            }
            Event::SoftBreak => out.push('\n'),
            Event::HardBreak => out.push_str("<br>\n"),
            Event::Rule => out.push_str("<hr>\n"),
            Event::Html(text) | Event::InlineHtml(text) => out.push_str(&escape_html(&text)),
            _ => {}
        }
    }
    out.trim_end().to_string()
}

pub fn markdown_to_plain(markdown: &str) -> String {
    use pulldown_cmark::{Event, Parser, Tag, TagEnd};
    let parser = Parser::new_ext(markdown, markdown_options());
    let mut out = String::new();
    for event in parser {
        match event {
            Event::Start(Tag::Item) => out.push_str("- "),
            Event::Start(Tag::Heading { level, .. }) => out.push_str(heading_prefix(level)),
            Event::End(
                TagEnd::Paragraph | TagEnd::Heading(_) | TagEnd::Item | TagEnd::CodeBlock,
            ) => out.push('\n'),
            Event::End(TagEnd::List(_)) => out.push('\n'),
            Event::Text(text) => out.push_str(&text),
            Event::Code(text) => out.push_str(&text),
            Event::SoftBreak => out.push(' '),
            Event::HardBreak | Event::Rule => out.push('\n'),
            Event::Html(text) | Event::InlineHtml(text) => {
                out.push_str(&html_to_plain(&text));
            }
            _ => {}
        }
    }
    normalize_plain(&out)
}

fn merge_styles(stack: &[Style]) -> Style {
    let mut style = Style::new();
    for layer in stack {
        for (key, value) in layer {
            style.insert(key.clone(), value.clone());
        }
    }
    style
}

pub fn markdown_to_rich(markdown: &str) -> RichText {
    use pulldown_cmark::{Event, Parser, Tag, TagEnd};
    let parser = Parser::new_ext(markdown, markdown_options());
    let mut collector = RichCollector::new();
    let mut stack: Vec<Style> = Vec::new();
    let mut items = 0usize;
    let mut image_depth = 0usize;
    for event in parser {
        match event {
            Event::Start(tag) => match tag {
                Tag::Strong => {
                    let mut layer = Style::new();
                    layer.insert("font_weight".to_string(), Value::Int(700));
                    stack.push(layer);
                }
                Tag::Emphasis => {
                    let mut layer = Style::new();
                    layer.insert("font_style".to_string(), Value::Text("italic".to_string()));
                    stack.push(layer);
                }
                Tag::Strikethrough => {
                    let mut layer = Style::new();
                    merge_decoration(&mut layer, "strikethrough");
                    stack.push(layer);
                }
                Tag::CodeBlock(_) => {
                    let mut layer = Style::new();
                    layer.insert(
                        "font_family".to_string(),
                        Value::Text("monospace".to_string()),
                    );
                    stack.push(layer);
                    collector.newline(&merge_styles(&stack));
                }
                Tag::Item => {
                    items += 1;
                    collector.newline(&Style::new());
                    collector.push("- ", &Style::new());
                }
                Tag::Heading { level, .. } => {
                    collector.newline(&Style::new());
                    collector.push(heading_prefix(level), &Style::new());
                }
                Tag::Paragraph => collector.newline(&Style::new()),
                Tag::Image { .. } => image_depth += 1,
                Tag::HtmlBlock => {}
                _ => {}
            },
            Event::End(tag) => match tag {
                TagEnd::Strong | TagEnd::Emphasis | TagEnd::Strikethrough | TagEnd::CodeBlock => {
                    stack.pop();
                    if matches!(tag, TagEnd::CodeBlock) {
                        collector.newline(&Style::new());
                    }
                }
                TagEnd::Paragraph
                | TagEnd::Heading(_)
                | TagEnd::Item
                | TagEnd::BlockQuote(_)
                | TagEnd::List(_) => collector.newline(&Style::new()),
                TagEnd::Image => image_depth = image_depth.saturating_sub(1),
                _ => {}
            },
            Event::Text(text) => {
                if image_depth == 0 {
                    let style = merge_styles(&stack);
                    collector.push(&text, &style);
                }
            }
            Event::Code(text) => {
                let mut style = merge_styles(&stack);
                style.insert(
                    "font_family".to_string(),
                    Value::Text("monospace".to_string()),
                );
                collector.push(&text, &style);
            }
            Event::SoftBreak => collector.push(" ", &Style::new()),
            Event::HardBreak => collector.push("\n", &Style::new()),
            Event::Rule => collector.push("\n", &Style::new()),
            Event::Html(text) | Event::InlineHtml(text) => {
                let rich = html_to_rich(&text);
                let style = merge_styles(&stack);
                collector.push(rich.text(), &style);
            }
            _ => {}
        }
    }
    let _ = items;
    collector.finish()
}

fn md_node_text(node: &ego_tree::NodeRef<'_, ScraperNode>) -> String {
    let mut out = String::new();
    for descendant in node.descendants() {
        if let Node::Text(text) = descendant.value() {
            out.push_str(text.deref());
        }
    }
    out
}

fn md_children(node: &ego_tree::NodeRef<'_, ScraperNode>) -> String {
    node.children().map(|child| md_node(&child)).collect()
}

fn md_node(node: &ego_tree::NodeRef<'_, ScraperNode>) -> String {
    match node.value() {
        Node::Text(text) => collapse_html_text(text.deref()),
        Node::Element(element) => {
            let name = element.name();
            if matches!(name, "script" | "style" | "noscript" | "head") {
                return String::new();
            }
            match name {
                "br" => "\n".to_string(),
                "strong" | "b" => format!("**{}**", md_children(node).trim()),
                "em" | "i" => format!("*{}*", md_children(node).trim()),
                "del" | "s" | "strike" => format!("~~{}~~", md_children(node).trim()),
                "code" => format!("`{}`", md_node_text(node)),
                "pre" => format!("\n\n```\n{}\n```\n\n", md_node_text(node).trim_end()),
                "h1" | "h2" | "h3" | "h4" | "h5" | "h6" => {
                    let level = name[1..].parse::<usize>().expect("a heading level");
                    format!("\n\n{} {}\n\n", "#".repeat(level), md_children(node).trim())
                }
                "p" | "div" | "section" | "article" | "header" | "footer" | "main" => {
                    format!("\n\n{}\n\n", md_children(node).trim())
                }
                "li" => format!("- {}\n", md_children(node).trim()),
                "ul" | "ol" => format!("\n{}\n", md_children(node).trim()),
                "blockquote" => {
                    let inner = md_children(node);
                    let quoted: Vec<String> = inner
                        .trim()
                        .lines()
                        .map(|line| format!("> {}", line.trim()))
                        .collect();
                    format!("\n{}\n", quoted.join("\n"))
                }
                "a" => {
                    let inner = md_children(node);
                    match element.attr("href") {
                        Some(href) if !href.is_empty() => {
                            format!("[{}]({})", inner.trim(), href)
                        }
                        _ => inner,
                    }
                }
                _ => md_children(node),
            }
        }
        _ => md_children(node),
    }
}

pub fn html_to_markdown(html: &str) -> String {
    let document = html_root(html);
    let raw = md_node(&document.tree.root());
    let mut out = String::new();
    let mut pending_blank = false;
    for line in raw.lines() {
        let line = line.trim();
        if line.is_empty() {
            if !out.is_empty() {
                pending_blank = true;
            }
            continue;
        }
        if pending_blank {
            out.push_str("\n\n");
            pending_blank = false;
        } else if !out.is_empty() && !out.ends_with('\n') {
            out.push('\n');
        }
        out.push_str(line);
    }
    out
}

fn markdown_marks(style: &Style) -> (bool, bool, bool, bool) {
    let bold = matches!(style.get("font_weight"), Some(Value::Int(weight)) if *weight >= 600);
    let italic = matches!(
        style.get("font_style"),
        Some(Value::Text(value)) if value == "italic" || value == "oblique"
    );
    let decoration = match style.get("text_decoration") {
        Some(Value::Text(value)) => value.as_str(),
        _ => "",
    };
    let strike = decoration.contains("strikethrough");
    let underline = decoration.contains("underline");
    (bold, italic, strike, underline)
}

pub fn rich_to_markdown(rich: &RichText) -> String {
    let mut out = String::new();
    for (text, style) in style_runs(rich) {
        let escaped = escape_markdown(&text);
        let (bold, italic, strike, underline) = markdown_marks(&style);
        let mut segment = escaped;
        if underline {
            segment = format!("<u>{segment}</u>");
        }
        if strike {
            segment = format!("~~{segment}~~");
        }
        if bold && italic {
            segment = format!("***{segment}***");
        } else if bold {
            segment = format!("**{segment}**");
        } else if italic {
            segment = format!("*{segment}*");
        }
        let has_css = style.contains_key("color")
            || style.contains_key("background_color")
            || style.contains_key("font_size")
            || style
                .get("font_family")
                .and_then(|value| match value {
                    Value::Text(family) => Some(family.as_str()),
                    _ => None,
                })
                .is_some_and(|family| family != "monospace");
        if has_css {
            let mut css = Style::new();
            for key in ["color", "background_color", "font_size", "font_family"] {
                if let Some(value) = style.get(key) {
                    css.insert(key.to_string(), value.clone());
                }
            }
            let mut tag = String::from("<span");
            push_style_html(&css, &mut tag);
            tag.push('>');
            segment = format!("{tag}{segment}</span>");
        }
        out.push_str(&segment);
    }
    out
}

fn parse_rtf_color(value: &str) -> Option<rclip_rtf::Color> {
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
    if let Some((red, green, blue)) = named {
        return Some(rclip_rtf::Color::new(red, green, blue));
    }
    let hex = value.strip_prefix('#')?;
    let byte = |digits: &str| u8::from_str_radix(digits, 16).ok();
    match hex.len() {
        3 => {
            let mut chars = hex.chars();
            let red = chars.next()?.to_digit(16)? as u8 * 17;
            let green = chars.next()?.to_digit(16)? as u8 * 17;
            let blue = chars.next()?.to_digit(16)? as u8 * 17;
            Some(rclip_rtf::Color::new(red, green, blue))
        }
        6 => Some(rclip_rtf::Color::new(
            byte(&hex[0..2])?,
            byte(&hex[2..4])?,
            byte(&hex[4..6])?,
        )),
        _ => None,
    }
}

fn style_rtf_props(style: &Style) -> rclip_rtf::WriteProps<'_> {
    let bold = matches!(style.get("font_weight"), Some(Value::Int(weight)) if *weight >= 600);
    let italic = matches!(
        style.get("font_style"),
        Some(Value::Text(value)) if value == "italic" || value == "oblique"
    );
    let decoration = match style.get("text_decoration") {
        Some(Value::Text(value)) => value.as_str(),
        _ => "",
    };
    let underline = decoration.contains("underline");
    let strike = decoration.contains("strikethrough");
    let size_half_points = match style.get("font_size") {
        Some(Value::Float(size)) => Some(rclip_rtf::half_points((*size * 0.75) as f32)),
        Some(Value::Int(size)) => Some(rclip_rtf::half_points((*size as f32) * 0.75)),
        _ => None,
    };
    let font = match style.get("font_family") {
        Some(Value::Text(family)) if !family.is_empty() => Some(family.as_str()),
        _ => None,
    };
    let foreground = style.get("color").and_then(|value| match value {
        Value::Text(color) => parse_rtf_color(color),
        _ => None,
    });
    let background = style.get("background_color").and_then(|value| match value {
        Value::Text(color) => parse_rtf_color(color),
        _ => None,
    });
    rclip_rtf::WriteProps {
        bold,
        italic,
        underline,
        strike,
        size_half_points,
        font,
        foreground,
        background,
    }
}

pub fn rich_to_rtf(rich: &RichText) -> String {
    let runs = style_runs(rich);
    let mut writer = rclip_rtf::Writer::new();
    for (text, style) in &runs {
        writer.push(text, &style_rtf_props(style));
    }
    String::from_utf8(writer.finish()).expect("the RTF writer emits ASCII")
}

fn rtf_hex(color: rclip_rtf::Color) -> String {
    format!("#{:02x}{:02x}{:02x}", color.red, color.green, color.blue)
}

pub fn rtf_to_rich(rtf: &str) -> RichText {
    let Ok(document) = rclip_rtf::Document::parse(rtf.as_bytes()) else {
        return RichText::plain(String::new());
    };
    let mut spans = Vec::new();
    for run in &document.runs {
        let props = run.props;
        let mut style = Style::new();
        if props.bold {
            style.insert("font_weight".to_string(), Value::Int(700));
        }
        if props.italic {
            style.insert("font_style".to_string(), Value::Text("italic".to_string()));
        }
        let mut decorations = Vec::new();
        if props.underline {
            decorations.push("underline");
        }
        if props.strike {
            decorations.push("strikethrough");
        }
        if !decorations.is_empty() {
            style.insert(
                "text_decoration".to_string(),
                Value::Text(decorations.join(" ")),
            );
        }
        if props.size_half_points != rclip_rtf::CharProps::DEFAULT.size_half_points {
            let pixels = ((f64::from(props.size_half_points) * 2.0 / 3.0) * 100.0).round() / 100.0;
            style.insert("font_size".to_string(), Value::Float(pixels));
        }
        if let Some(color) = props.foreground.and_then(|index| document.color(index)) {
            style.insert("color".to_string(), Value::Text(rtf_hex(color)));
        }
        if let Some(color) = props.background.and_then(|index| document.color(index)) {
            style.insert("background_color".to_string(), Value::Text(rtf_hex(color)));
        }
        if let Some(font) = props.font.and_then(|id| document.font(id))
            && !font.name.is_empty()
        {
            style.insert("font_family".to_string(), Value::Text(font.name.clone()));
        }
        if style.is_empty() || run.range.start >= run.range.end {
            continue;
        }
        let start = document.text[..run.range.start].chars().count();
        let end = document.text[..run.range.end].chars().count();
        spans.push(RichTextSpan::new(start, end, style));
    }
    RichText::new(document.text, spans)
}

pub fn rtf_to_plain(rtf: &str) -> String {
    rtf_to_rich(rtf).text().to_string()
}

pub fn rtf_from_bytes(bytes: &[u8]) -> Option<String> {
    if bytes.is_empty() {
        return None;
    }
    if let Ok(document) = rclip_rtf::Document::parse(bytes) {
        return Some(
            String::from_utf8(document.to_rtf()).expect("the canonical RTF writer emits ASCII"),
        );
    }
    String::from_utf8(bytes.to_vec()).ok()
}
