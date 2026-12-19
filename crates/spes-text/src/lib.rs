mod accessibility;
mod atlas;
mod editor;
mod engine;
mod rich;
mod search;
mod spell;

pub use accessibility::{
    MAX_TEXT_RUN_CLUSTERS, TextAccessibilityLayout, TextAccessibilityStyle, TextRunFragment,
    layout_text_accessibility,
};
pub use atlas::{ATLAS_SIZE, AtlasGlyph, GlyphAtlas, MAX_ATLAS_PAGES, MAX_ATLAS_SIZE};
pub use editor::{EditorLayout, EditorMotion, TextEditor};
pub use engine::{
    FontFeature, FontStretch, FontStyle, FontVariation, GlyphContent, GlyphKey, GlyphRaster,
    PhysicalGlyph, ShapeRequest, ShapedDecoration, ShapedGlyph, ShapedText, TextAlign,
    TextDecoration, TextDirection, TextEngine, TextFormat, TextFormatPatch, TextIndent,
    TextLineBreak, TextOverflow, TextOverflowWrap, TextTransform, TextWordBreak, TextWrap,
    UnderlineStyle,
};
pub use rich::{
    RichBlockKind, RichDocumentLayout, RichDocumentPos, RichLayoutRect, RichLeafLayout,
    RichLeafSpan, RichOutlineKind, RichOutlineNode, RichStaticText, RichTableContext,
    RichTextEditor, layout_rich_document, layout_rich_document_with_scheme, rich_range_rects,
    rich_semantic_text, rich_spelling_range_rects, rich_spelling_text,
};
pub use search::{SearchQuery, TextSearchMatch};
pub use spell::SpellingIssue;

pub const MASK_CHARACTER: &str = "•";

pub fn mask_text(content: &str) -> String {
    use unicode_segmentation::UnicodeSegmentation;
    MASK_CHARACTER.repeat(content.graphemes(true).count())
}
