use super::{TransferData, encode_png};
use clipboard_rs::{Clipboard, ClipboardContent, ClipboardContext};

pub(super) fn read_rtf() -> Option<String> {
    let context = ClipboardContext::new().ok()?;
    context.get_rich_text().ok().filter(|text| !text.is_empty())
}

pub(super) fn write_transfer(data: &TransferData) {
    let plain = data.plain_text();
    let rich =
        data.raw_html().is_some() || data.raw_markdown().is_some() || data.raw_rtf().is_some();
    let html = if rich { data.html() } else { None };
    let rtf = if rich { data.rtf() } else { None };
    let image = data.image();
    let files = data.files();
    assert!(
        plain.is_some() || html.is_some() || image.is_some() || !files.is_empty(),
        "validated clipboard data carries a payload"
    );
    let context = ClipboardContext::new().expect("the system clipboard is available");
    let mut contents = Vec::new();
    if let Some(image) = image {
        contents.push(ClipboardContent::Other(
            "image/png".to_string(),
            encode_png(image),
        ));
    }
    if let Some(html) = html {
        contents.push(ClipboardContent::Html(html));
    }
    if let Some(rtf) = rtf {
        contents.push(ClipboardContent::Rtf(rtf));
    }
    if let Some(text) = plain {
        contents.push(ClipboardContent::Text(text));
    }
    if !files.is_empty() {
        contents.push(ClipboardContent::Files(
            files
                .iter()
                .map(|file| file.to_string_lossy().into_owned())
                .collect(),
        ));
    }
    context
        .set(contents)
        .expect("the system clipboard accepts the transfer payload");
}
