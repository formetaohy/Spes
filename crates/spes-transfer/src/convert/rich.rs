pub use spes_data::{
    RichBlock, RichCell, RichDocument, RichList, RichParagraph, RichRow, RichRun, RichStyle,
    RichTable, TextAlign, canonical_decoration, hex_color, merge_style, parse_color, push_run,
    style_background, style_color, style_decoration, style_font_family, style_font_size,
    style_is_bold, style_is_italic, style_is_monospace, style_link, style_weight,
};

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
        && let Some(spes_data::Value::Text(style_name)) = style.get("font_style")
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
