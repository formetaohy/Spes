mod document;
mod path;
mod rich;
mod scope;
mod store;
mod template;
mod value;

pub use document::{
    RichBlock, RichCell, RichDocument, RichList, RichParagraph, RichRow, RichRun, RichStyle,
    RichTable, TextAlign, canonical_decoration, hex_color, merge_style, normalize_runs,
    parse_color, push_run, style_background, style_color, style_decoration, style_font_family,
    style_font_size, style_is_bold, style_is_italic, style_is_monospace, style_link, style_weight,
};
pub use path::{Path, Segment};
pub use rich::{RichText, RichTextSpan};
pub use scope::{
    Scope, ScopeBinding, TreeItemScope, concrete_path, path_dependencies, resolve_path,
    resolve_value,
};
pub use store::Store;
pub use template::Template;
pub use value::Value;
