mod convert;

pub use convert::{
    document_to_html, document_to_markdown, document_to_plain, document_to_rich_text,
    document_to_rtf, html_to_document, html_to_markdown, html_to_plain, html_to_rich,
    markdown_to_document, markdown_to_html, markdown_to_plain, markdown_to_rich, rich_to_document,
    rich_to_html, rich_to_markdown, rich_to_rtf, rtf_from_bytes, rtf_to_document, rtf_to_html,
    rtf_to_markdown, rtf_to_plain, rtf_to_rich,
};
pub use spes_data::{
    RichBlock, RichCell, RichDocument, RichList, RichParagraph, RichRow, RichRun, RichStyle,
    RichTable, TextAlign,
};

use spes_data::RichText;
use std::fmt::{self, Display, Formatter};
use std::path::PathBuf;

pub const MAX_TRANSFER_BYTES: usize = 16 * 1024 * 1024;
pub const MAX_TRANSFER_IMAGE_BYTES: usize = 64 * 1024 * 1024;

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum TransferFormat {
    Text,
    Html,
    Rtf,
    Markdown,
    Files,
    Image,
}

impl TransferFormat {
    pub const fn bit(self) -> TransferFormats {
        match self {
            Self::Text => TransferFormats::TEXT,
            Self::Html => TransferFormats::HTML,
            Self::Rtf => TransferFormats::RTF,
            Self::Markdown => TransferFormats::MARKDOWN,
            Self::Files => TransferFormats::FILES,
            Self::Image => TransferFormats::IMAGE,
        }
    }
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash)]
pub struct TransferFormats(u8);

impl TransferFormats {
    pub const NONE: Self = Self(0);
    pub const TEXT: Self = Self(1);
    pub const HTML: Self = Self(2);
    pub const MARKDOWN: Self = Self(4);
    pub const FILES: Self = Self(8);
    pub const IMAGE: Self = Self(16);
    pub const RTF: Self = Self(32);
    pub const ALL: Self = Self(63);

    pub const fn contains(self, other: Self) -> bool {
        self.0 & other.0 == other.0
    }

    pub const fn intersects(self, other: Self) -> bool {
        self.0 & other.0 != 0
    }

    pub const fn intersect(self, other: Self) -> Self {
        Self(self.0 & other.0)
    }

    pub const fn union(self, other: Self) -> Self {
        Self(self.0 | other.0)
    }

    pub const fn is_empty(self) -> bool {
        self.0 == 0
    }

    pub const fn bits(self) -> u8 {
        self.0
    }
}

impl std::ops::BitOr for TransferFormats {
    type Output = Self;

    fn bitor(self, other: Self) -> Self {
        Self(self.0 | other.0)
    }
}

impl std::ops::BitOrAssign for TransferFormats {
    fn bitor_assign(&mut self, other: Self) {
        self.0 |= other.0;
    }
}

impl std::ops::BitAnd for TransferFormats {
    type Output = Self;

    fn bitand(self, other: Self) -> Self {
        self.intersect(other)
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct TransferImage {
    width: u32,
    height: u32,
    pixels: Vec<u8>,
}

impl TransferImage {
    pub fn from_rgba(width: u32, height: u32, pixels: Vec<u8>) -> Self {
        assert!(
            width > 0 && height > 0,
            "a transfer image has a non-zero size"
        );
        let expected = u64::from(width)
            .checked_mul(u64::from(height))
            .and_then(|pixels| pixels.checked_mul(4))
            .and_then(|bytes| usize::try_from(bytes).ok())
            .expect("the transfer image byte count fits in memory");
        assert_eq!(
            pixels.len(),
            expected,
            "a transfer image stores tightly packed RGBA pixels"
        );
        Self {
            width,
            height,
            pixels,
        }
    }

    pub fn width(&self) -> u32 {
        self.width
    }

    pub fn height(&self) -> u32 {
        self.height
    }

    pub fn pixels(&self) -> &[u8] {
        &self.pixels
    }

    pub fn into_pixels(self) -> Vec<u8> {
        self.pixels
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum TransferError {
    Empty,
    NoText,
    TooLarge { bytes: usize, limit: usize },
    ImageTooLarge { bytes: usize, limit: usize },
    NulByte,
    ControlCharacter(char),
}

impl Display for TransferError {
    fn fmt(&self, out: &mut Formatter<'_>) -> fmt::Result {
        match self {
            Self::Empty => write!(out, "the transfer payload carries no content"),
            Self::NoText => write!(out, "the transfer payload has no pasteable text"),
            Self::TooLarge { bytes, limit } => {
                write!(
                    out,
                    "the transfer payload holds {bytes} bytes, over the {limit}-byte limit"
                )
            }
            Self::ImageTooLarge { bytes, limit } => {
                write!(
                    out,
                    "the transfer image holds {bytes} bytes, over the {limit}-byte limit"
                )
            }
            Self::NulByte => write!(out, "the transfer text contains a NUL byte"),
            Self::ControlCharacter(character) => {
                write!(
                    out,
                    "the transfer text contains control character U+{:04X}",
                    u32::from(*character)
                )
            }
        }
    }
}

impl std::error::Error for TransferError {}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash)]
pub struct DropEffect(u8);

impl DropEffect {
    pub const NONE: Self = Self(0);
    pub const COPY: Self = Self(1);
    pub const MOVE: Self = Self(2);
    pub const LINK: Self = Self(4);
    pub const ALL: Self = Self(7);

    pub const fn from_bits(bits: u8) -> Self {
        Self(bits & 0x7)
    }

    pub const fn is_none(self) -> bool {
        self.0 == 0
    }

    pub const fn contains(self, other: Self) -> bool {
        self.0 & other.0 == other.0
    }

    pub const fn intersect(self, other: Self) -> Self {
        Self(self.0 & other.0)
    }

    pub const fn preferred(self) -> Self {
        if self.contains(Self::COPY) {
            Self::COPY
        } else if self.contains(Self::MOVE) {
            Self::MOVE
        } else if self.contains(Self::LINK) {
            Self::LINK
        } else {
            Self::NONE
        }
    }

    pub const fn bits(self) -> u8 {
        self.0
    }
}

impl std::ops::BitOr for DropEffect {
    type Output = Self;

    fn bitor(self, other: Self) -> Self {
        Self(self.0 | other.0)
    }
}

impl std::ops::BitOrAssign for DropEffect {
    fn bitor_assign(&mut self, other: Self) {
        self.0 |= other.0;
    }
}

impl std::ops::BitAnd for DropEffect {
    type Output = Self;

    fn bitand(self, other: Self) -> Self {
        self.intersect(other)
    }
}

#[derive(Clone, Debug, PartialEq)]
pub struct TransferData {
    text: Option<String>,
    html: Option<String>,
    markdown: Option<String>,
    rtf: Option<String>,
    files: Vec<PathBuf>,
    image: Option<TransferImage>,
}

impl TransferData {
    pub fn from_text(text: impl Into<String>) -> Self {
        let text = text.into();
        assert!(!text.is_empty(), "transfer text is non-empty");
        Self {
            text: Some(text),
            html: None,
            markdown: None,
            rtf: None,
            files: Vec::new(),
            image: None,
        }
    }

    pub fn from_html(html: impl Into<String>, plain: Option<String>) -> Self {
        let html = html.into();
        assert!(!html.is_empty(), "transfer HTML is non-empty");
        Self {
            text: plain,
            html: Some(html),
            markdown: None,
            rtf: None,
            files: Vec::new(),
            image: None,
        }
    }

    pub fn from_markdown(markdown: impl Into<String>, plain: Option<String>) -> Self {
        let markdown = markdown.into();
        assert!(!markdown.is_empty(), "transfer Markdown is non-empty");
        Self {
            text: plain,
            html: None,
            markdown: Some(markdown),
            rtf: None,
            files: Vec::new(),
            image: None,
        }
    }

    pub fn from_rtf(rtf: impl Into<String>, plain: Option<String>) -> Self {
        let rtf = rtf.into();
        assert!(!rtf.is_empty(), "transfer RTF is non-empty");
        Self {
            text: plain,
            html: None,
            markdown: None,
            rtf: Some(rtf),
            files: Vec::new(),
            image: None,
        }
    }

    pub fn from_rich(rich: &RichText) -> Self {
        assert!(
            !rich.text().is_empty(),
            "rich transfer content carries text"
        );
        Self {
            text: Some(rich.text().to_string()),
            html: Some(rich_to_html(rich)),
            markdown: Some(rich_to_markdown(rich)),
            rtf: Some(rich_to_rtf(rich)),
            files: Vec::new(),
            image: None,
        }
    }

    pub fn from_document(document: &RichDocument) -> Self {
        let text = document_to_plain(document);
        let html = document_to_html(document);
        let markdown = document_to_markdown(document);
        assert!(
            !text.is_empty() || !html.is_empty(),
            "rich transfer content carries text"
        );
        Self {
            text: (!text.is_empty()).then_some(text),
            html: (!html.is_empty()).then_some(html),
            markdown: (!markdown.is_empty()).then_some(markdown),
            rtf: Some(document_to_rtf(document)),
            files: Vec::new(),
            image: None,
        }
    }

    pub fn from_files(paths: impl IntoIterator<Item = PathBuf>) -> Self {
        let files: Vec<PathBuf> = paths.into_iter().collect();
        assert!(!files.is_empty(), "file transfer carries at least one path");
        for file in &files {
            assert!(
                !file.as_os_str().is_empty(),
                "a transferred file path is non-empty"
            );
        }
        Self {
            text: None,
            html: None,
            markdown: None,
            rtf: None,
            files,
            image: None,
        }
    }

    pub fn from_image(image: TransferImage) -> Self {
        Self {
            text: None,
            html: None,
            markdown: None,
            rtf: None,
            files: Vec::new(),
            image: Some(image),
        }
    }

    pub fn from_parts(
        text: Option<String>,
        html: Option<String>,
        markdown: Option<String>,
        rtf: Option<String>,
        files: Vec<PathBuf>,
        image: Option<TransferImage>,
    ) -> Option<Self> {
        let files: Vec<PathBuf> = files
            .into_iter()
            .filter(|file| !file.as_os_str().is_empty())
            .collect();
        let data = Self {
            text: text.filter(|value| !value.is_empty()),
            html: html.filter(|value| !value.is_empty()),
            markdown: markdown.filter(|value| !value.is_empty()),
            rtf: rtf.filter(|value| !value.is_empty()),
            files,
            image,
        };
        (!data.is_empty()).then_some(data)
    }

    pub fn is_empty(&self) -> bool {
        self.text.is_none()
            && self.html.is_none()
            && self.markdown.is_none()
            && self.rtf.is_none()
            && self.files.is_empty()
            && self.image.is_none()
    }

    pub fn formats(&self) -> TransferFormats {
        let mut formats = TransferFormats::NONE;
        if self.text.is_some() {
            formats |= TransferFormats::TEXT;
        }
        if self.html.is_some() {
            formats |= TransferFormats::HTML;
        }
        if self.markdown.is_some() {
            formats |= TransferFormats::MARKDOWN;
        }
        if self.rtf.is_some() {
            formats |= TransferFormats::RTF;
        }
        if !self.files.is_empty() {
            formats |= TransferFormats::FILES;
        }
        if self.image.is_some() {
            formats |= TransferFormats::IMAGE;
        }
        formats
    }

    pub fn supports(&self, format: TransferFormat) -> bool {
        self.formats().contains(format.bit())
    }

    pub fn select(
        &self,
        preferred: impl IntoIterator<Item = TransferFormat>,
    ) -> Option<TransferFormat> {
        let available = self.formats();
        preferred
            .into_iter()
            .find(|format| available.contains(format.bit()))
    }

    pub fn select_available(&self, requested: TransferFormats) -> Option<TransferFormat> {
        let available = self.formats().intersect(requested);
        [
            TransferFormat::Html,
            TransferFormat::Rtf,
            TransferFormat::Markdown,
            TransferFormat::Text,
            TransferFormat::Image,
            TransferFormat::Files,
        ]
        .into_iter()
        .find(|format| available.contains(format.bit()))
    }

    pub fn raw_text(&self) -> Option<&str> {
        self.text.as_deref()
    }

    pub fn raw_html(&self) -> Option<&str> {
        self.html.as_deref()
    }

    pub fn raw_markdown(&self) -> Option<&str> {
        self.markdown.as_deref()
    }

    pub fn raw_rtf(&self) -> Option<&str> {
        self.rtf.as_deref()
    }

    pub fn files(&self) -> &[PathBuf] {
        &self.files
    }

    pub fn image(&self) -> Option<&TransferImage> {
        self.image.as_ref()
    }

    pub fn with_text(mut self, text: impl Into<String>) -> Self {
        let text = text.into();
        assert!(!text.is_empty(), "transfer text is non-empty");
        self.text = Some(text);
        self
    }

    pub fn with_markdown(mut self, markdown: impl Into<String>) -> Self {
        let markdown = markdown.into();
        assert!(!markdown.is_empty(), "transfer Markdown is non-empty");
        self.markdown = Some(markdown);
        self
    }

    pub fn with_rtf(mut self, rtf: impl Into<String>) -> Self {
        let rtf = rtf.into();
        assert!(!rtf.is_empty(), "transfer RTF is non-empty");
        self.rtf = Some(rtf);
        self
    }

    pub fn plain_text(&self) -> Option<String> {
        if let Some(text) = &self.text {
            return Some(text.clone());
        }
        if let Some(markdown) = &self.markdown {
            return Some(markdown_to_plain(markdown));
        }
        if let Some(html) = &self.html {
            return Some(html_to_plain(html));
        }
        self.rtf.as_deref().map(rtf_to_plain)
    }

    pub fn html(&self) -> Option<String> {
        if let Some(html) = &self.html {
            return Some(html.clone());
        }
        if let Some(markdown) = &self.markdown {
            return Some(markdown_to_html(markdown));
        }
        if let Some(rtf) = &self.rtf {
            return Some(rtf_to_html(rtf));
        }
        self.text.as_ref().map(|text| escape_text_html(text))
    }

    pub fn markdown(&self) -> Option<String> {
        if let Some(markdown) = &self.markdown {
            return Some(markdown.clone());
        }
        if let Some(html) = &self.html {
            return Some(html_to_markdown(html));
        }
        if let Some(rtf) = &self.rtf {
            return Some(rtf_to_markdown(rtf));
        }
        self.text
            .as_ref()
            .map(|text| convert::escape_markdown(text))
    }

    pub fn rtf(&self) -> Option<String> {
        if let Some(rtf) = &self.rtf {
            return Some(rtf.clone());
        }
        if let Some(html) = &self.html {
            return Some(document_to_rtf(&html_to_document(html)));
        }
        if let Some(markdown) = &self.markdown {
            return Some(document_to_rtf(&markdown_to_document(markdown)));
        }
        self.rich_text().map(|rich| rich_to_rtf(&rich))
    }

    pub fn document(&self) -> Option<RichDocument> {
        if let Some(html) = &self.html {
            return Some(html_to_document(html));
        }
        if let Some(rtf) = &self.rtf {
            return Some(rtf_to_document(rtf));
        }
        if let Some(markdown) = &self.markdown {
            return Some(markdown_to_document(markdown));
        }
        self.text
            .as_ref()
            .map(|text| rich_to_document(&RichText::plain(text.clone())))
    }

    pub fn rich_text(&self) -> Option<RichText> {
        if let Some(html) = &self.html {
            return Some(html_to_rich(html));
        }
        if let Some(rtf) = &self.rtf {
            let rich = rtf_to_rich(rtf);
            if !rich.text().is_empty() {
                return Some(rich);
            }
        }
        if let Some(markdown) = &self.markdown {
            return Some(markdown_to_rich(markdown));
        }
        self.text.as_ref().map(|text| RichText::plain(text.clone()))
    }

    pub fn validate(&self) -> Result<(), TransferError> {
        if self.is_empty() {
            return Err(TransferError::Empty);
        }
        let mut total = 0usize;
        for value in [&self.text, &self.html, &self.markdown, &self.rtf]
            .into_iter()
            .flatten()
        {
            if value.as_bytes().contains(&0) {
                return Err(TransferError::NulByte);
            }
            total = total.saturating_add(value.len());
            if total > MAX_TRANSFER_BYTES {
                return Err(TransferError::TooLarge {
                    bytes: total,
                    limit: MAX_TRANSFER_BYTES,
                });
            }
        }
        if let Some(image) = &self.image {
            let bytes = image.pixels.len();
            if bytes > MAX_TRANSFER_IMAGE_BYTES {
                return Err(TransferError::ImageTooLarge {
                    bytes,
                    limit: MAX_TRANSFER_IMAGE_BYTES,
                });
            }
        }
        Ok(())
    }

    pub fn paste_text(&self) -> Result<String, TransferError> {
        self.validate()?;
        let text = self.plain_text().ok_or(TransferError::NoText)?;
        let mut normalized = String::with_capacity(text.len());
        let mut chars = text.chars().peekable();
        while let Some(character) = chars.next() {
            match character {
                '\0' => return Err(TransferError::NulByte),
                '\r' => {
                    if chars.peek() == Some(&'\n') {
                        chars.next();
                    }
                    normalized.push('\n');
                }
                '\n' | '\t' => normalized.push(character),
                character if character.is_control() => {
                    return Err(TransferError::ControlCharacter(character));
                }
                character => normalized.push(character),
            }
        }
        if normalized.is_empty() {
            return Err(TransferError::Empty);
        }
        Ok(normalized)
    }
}

pub fn escape_text_html(text: &str) -> String {
    convert::escape_html(text)
}

#[cfg(test)]
mod tests {
    use super::*;
    use spes_data::RichTextSpan;
    use spes_data::Value;
    use std::collections::BTreeMap;

    #[test]
    fn rich_text_round_trips_through_html_and_markdown() {
        let mut style = BTreeMap::new();
        style.insert("font_weight".to_string(), Value::Int(700));
        style.insert("color".to_string(), Value::Text("#ff0000".to_string()));
        let rich = RichText::new("Hello brave world", vec![RichTextSpan::new(0, 5, style)]);
        let data = TransferData::from_rich(&rich);
        assert_eq!(data.raw_text(), Some("Hello brave world"));
        let html = data.html().expect("rich data exposes HTML");
        assert!(html.contains("font-weight:700"), "{html}");
        assert!(html.contains("color:#ff0000"), "{html}");
        let parsed = html_to_rich(&html);
        assert_eq!(parsed.text(), "Hello brave world");
        assert!(
            parsed
                .spans()
                .iter()
                .any(|span| span.style.get("font_weight") == Some(&Value::Int(700)))
        );
        let markdown = data.markdown().expect("rich data exposes Markdown");
        assert!(markdown.contains("**Hello**"), "{markdown}");
        let from_markdown = markdown_to_rich(&markdown);
        assert_eq!(from_markdown.text(), "Hello brave world");
        assert!(
            from_markdown
                .spans()
                .iter()
                .any(|span| span.style.get("font_weight") == Some(&Value::Int(700)))
        );
        let rtf = data.rtf().expect("rich data exposes RTF");
        assert!(rtf.starts_with("{\\rtf1"), "{rtf}");
        let from_rtf = rtf_to_rich(&rtf);
        assert_eq!(from_rtf.text(), "Hello brave world");
        let bold = from_rtf
            .spans()
            .iter()
            .find(|span| span.style.get("font_weight") == Some(&Value::Int(700)))
            .expect("RTF preserves bold weight");
        assert_eq!((bold.start, bold.end), (0, 5));
        let red = from_rtf
            .spans()
            .iter()
            .find(|span| {
                matches!(
                    span.style.get("color"),
                    Some(Value::Text(color)) if color == "#ff0000"
                )
            })
            .expect("RTF preserves color");
        assert_eq!((red.start, red.end), (0, 5));
        assert_eq!(data.plain_text().as_deref(), Some("Hello brave world"));
        assert_eq!(from_rtf.spans()[0].start, 0);
    }

    #[test]
    fn markdown_and_html_convert_both_directions() {
        let markdown = "# Title\n\nSome **bold** and *soft* text with `code`.\n\n- one\n- two\n";
        let html = markdown_to_html(markdown);
        assert!(html.contains("<h1>Title</h1>"), "{html}");
        assert!(html.contains("<strong>bold</strong>"), "{html}");
        assert!(html.contains("<em>soft</em>"), "{html}");
        assert!(html.contains("<li>one</li>"), "{html}");
        let plain = markdown_to_plain(markdown);
        assert!(plain.contains("Title"));
        assert!(plain.contains("bold and soft text"));
        assert!(!plain.contains('<'));
        let converted = html_to_markdown(&html);
        assert!(
            converted.contains("# Title"),
            "html={html}\nmarkdown={converted}"
        );
        assert!(converted.contains("**bold**"), "{converted}");
        assert!(converted.contains("- one"), "{converted}");
    }

    #[test]
    fn paste_validation_normalizes_and_rejects_unsafe_content() {
        let text = TransferData::from_text("line1\r\nline2\rline3\tend");
        assert_eq!(text.paste_text().unwrap(), "line1\nline2\nline3\tend");
        let nul = TransferData::from_text("bad\0text");
        assert_eq!(nul.validate(), Err(TransferError::NulByte));
        let control = TransferData::from_text("bad\u{0007}text");
        assert_eq!(
            control.paste_text(),
            Err(TransferError::ControlCharacter('\u{0007}'))
        );
        let files = TransferData::from_files([PathBuf::from("report.txt")]);
        assert_eq!(files.paste_text(), Err(TransferError::NoText));
        assert_eq!(
            TransferData::from_parts(None, None, None, None, Vec::new(), None),
            None
        );
    }

    #[test]
    fn image_transfer_validates_and_negotiates_formats() {
        let image = TransferImage::from_rgba(2, 1, vec![255, 0, 0, 255, 0, 255, 0, 255]);
        let data = TransferData::from_image(image.clone());
        assert_eq!(data.formats(), TransferFormats::IMAGE);
        assert_eq!(
            data.select([TransferFormat::Text, TransferFormat::Image]),
            Some(TransferFormat::Image)
        );
        assert_eq!(data.select([TransferFormat::Text]), None);
        assert_eq!(
            data.select_available(TransferFormats::TEXT | TransferFormats::IMAGE),
            Some(TransferFormat::Image)
        );
        assert_eq!(data.validate(), Ok(()));
        assert_eq!(data.paste_text(), Err(TransferError::NoText));
        let rich = TransferData::from_html("<b>hello</b>", Some("hello".to_string()));
        assert_eq!(
            rich.select([
                TransferFormat::Image,
                TransferFormat::Html,
                TransferFormat::Text
            ]),
            Some(TransferFormat::Html)
        );
        assert_eq!(
            rich.select_available(TransferFormats::TEXT | TransferFormats::HTML),
            Some(TransferFormat::Html)
        );
        assert_eq!(
            rich.select_available(TransferFormats::TEXT | TransferFormats::FILES),
            Some(TransferFormat::Text)
        );
        let merged = TransferData::from_parts(
            Some("caption".to_string()),
            None,
            None,
            None,
            Vec::new(),
            Some(image),
        )
        .expect("mixed transfer data exists");
        assert_eq!(
            merged.formats(),
            TransferFormats::TEXT | TransferFormats::IMAGE
        );
    }

    #[test]
    fn drop_effects_intersect_and_choose_a_preference() {
        let allowed = DropEffect::LINK | DropEffect::MOVE | DropEffect::COPY;
        assert_eq!(allowed.preferred(), DropEffect::COPY);
        let target = DropEffect::MOVE | DropEffect::LINK;
        assert_eq!(allowed.intersect(target).preferred(), DropEffect::MOVE);
        assert_eq!(
            DropEffect::LINK.intersect(DropEffect::COPY),
            DropEffect::NONE
        );
        assert!(allowed.contains(DropEffect::MOVE));
        assert_eq!(
            DropEffect::from_bits(allowed.bits()).preferred(),
            DropEffect::COPY
        );
        assert!(DropEffect::from_bits(0).is_none());
    }
}
