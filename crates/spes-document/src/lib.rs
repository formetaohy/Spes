mod document;
mod node;
mod parse;
mod style;

pub use document::Document;
pub use node::{Binding, Node, NodeId, NodeKind, ResolvedNode};
pub use parse::{DocumentFile, parse_document};
pub use style::{
    Align, Background, Dimension, Direction, Display, GradientDirection, Insets, Justify, Overflow,
    Position, Style, TextAlign, TextStyle, TextWrap,
};

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parses_nested_ui_and_data() {
        let file = parse_document(
            r##"
            [data]
            title = "Spes"

            [ui]
            name = "root"
            width = 320
            padding = 16
            background = "#101010"

            [[ui.children]]
            name = "title"
            text = "Hello {title}"
            color = "#ffffff"
            font_size = 24
            "##,
        );
        let root = file.document.root();
        assert_eq!(file.document.node(root).name(), Some("root"));
        assert_eq!(file.document.node(root).style().padding.top, 16.0);
        let title = file.document.find("title").expect("title node exists");
        assert_eq!(file.document.node(title).kind(), NodeKind::Text);
        assert_eq!(
            file.document
                .node(title)
                .text()
                .expect("text template")
                .resolve(&spes_data::Store::new(file.data)),
            "Hello Spes"
        );
    }

    #[test]
    #[should_panic(expected = "unknown node property")]
    fn rejects_unknown_property() {
        parse_document("[ui]\ncolour = \"#fff\"\n");
    }

    #[test]
    fn removes_subtree_and_names() {
        let mut file = parse_document(
            r##"
            [ui]
            name = "root"

            [[ui.children]]
            name = "panel"
            background = "#ffffff"
            "##,
        );
        let panel = file.document.find("panel").expect("panel exists");
        file.document.remove_node(panel);
        assert!(file.document.find("panel").is_none());
        assert!(
            file.document
                .node(file.document.root())
                .children()
                .is_empty()
        );
    }
}
