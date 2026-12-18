mod atlas;
mod editor;
mod engine;
mod rich;

pub use atlas::{ATLAS_SIZE, AtlasGlyph, GlyphAtlas, MAX_ATLAS_PAGES, MAX_ATLAS_SIZE};
pub use editor::{EditorLayout, EditorMotion, TextEditor};
pub use engine::{
    FontFeature, FontStretch, FontStyle, FontVariation, GlyphContent, GlyphKey, GlyphRaster,
    PhysicalGlyph, ShapeRequest, ShapedDecoration, ShapedGlyph, ShapedText, TextAlign,
    TextDecoration, TextDirection, TextEngine, TextFormat, TextFormatPatch, TextWrap,
    UnderlineStyle,
};
pub use rich::{
    RichBlockKind, RichDocumentLayout, RichDocumentPos, RichLayoutRect, RichLeafLayout,
    RichLeafSpan, RichStaticText, RichTextEditor, layout_rich_document,
};
