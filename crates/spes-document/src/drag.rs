use crate::node::Binding;
use spes_data::Template;

#[derive(Clone, Debug, PartialEq)]
pub struct DragSourceSpec {
    text: Option<Template>,
    html: Option<Template>,
    markdown: Option<Template>,
    rtf: Option<Template>,
    files: Option<Binding>,
    image: Option<Template>,
}

impl DragSourceSpec {
    pub(crate) fn new(
        text: Option<Template>,
        html: Option<Template>,
        markdown: Option<Template>,
        rtf: Option<Template>,
        files: Option<Binding>,
        image: Option<Template>,
    ) -> Self {
        assert!(
            text.is_some()
                || html.is_some()
                || markdown.is_some()
                || rtf.is_some()
                || files.is_some()
                || image.is_some(),
            "a drag source declares at least one payload field"
        );
        Self {
            text,
            html,
            markdown,
            rtf,
            files,
            image,
        }
    }

    pub fn text(&self) -> Option<&Template> {
        self.text.as_ref()
    }

    pub fn html(&self) -> Option<&Template> {
        self.html.as_ref()
    }

    pub fn markdown(&self) -> Option<&Template> {
        self.markdown.as_ref()
    }

    pub fn rtf(&self) -> Option<&Template> {
        self.rtf.as_ref()
    }

    pub fn files(&self) -> Option<&Binding> {
        self.files.as_ref()
    }

    pub fn image(&self) -> Option<&Template> {
        self.image.as_ref()
    }
}

pub(crate) fn parse_drag_source(table: &toml::map::Map<String, toml::Value>) -> DragSourceSpec {
    for key in table.keys() {
        assert!(
            matches!(
                key.as_str(),
                "text" | "html" | "markdown" | "rtf" | "files" | "image"
            ),
            "unknown drag source property {key:?}"
        );
    }
    let template = |key: &str| {
        table.get(key).map(|value| {
            Template::parse(
                value
                    .as_str()
                    .unwrap_or_else(|| panic!("drag source {key} is a string template")),
            )
        })
    };
    let text = template("text");
    let html = template("html");
    let markdown = template("markdown");
    let rtf = template("rtf");
    let files = table.get("files").map(Binding::parse_toml);
    let image = template("image");
    DragSourceSpec::new(text, html, markdown, rtf, files, image)
}
