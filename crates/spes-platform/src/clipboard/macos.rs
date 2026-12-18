use super::{TransferData, encode_png};
use objc2::rc::{Retained, autoreleasepool};
use objc2::runtime::ProtocolObject;
use objc2_app_kit::{
    NSPasteboard, NSPasteboardItem, NSPasteboardTypeFileURL, NSPasteboardTypeHTML,
    NSPasteboardTypePNG, NSPasteboardTypeString, NSPasteboardWriting,
};
use objc2_foundation::{NSArray, NSData, NSString, NSURL};
use std::ffi::c_void;

fn data_from_bytes(bytes: &[u8]) -> objc2::rc::Retained<NSData> {
    unsafe { NSData::dataWithBytes_length(bytes.as_ptr() as *const c_void, bytes.len()) }
}

pub(super) fn write_transfer(data: &TransferData) {
    let plain = data.plain_text();
    let rich = data.raw_html().is_some() || data.raw_markdown().is_some();
    let html = if rich { data.html() } else { None };
    let image = data.image();
    let files = data.files();
    assert!(
        plain.is_some() || html.is_some() || image.is_some() || !files.is_empty(),
        "validated clipboard data carries a payload"
    );
    autoreleasepool(|_| {
        let pasteboard = NSPasteboard::generalPasteboard();
        pasteboard.clearContents();
        let mut objects: Vec<Retained<ProtocolObject<dyn NSPasteboardWriting>>> = Vec::new();
        if plain.is_some() || html.is_some() || image.is_some() {
            let item = NSPasteboardItem::new();
            if let Some(text) = plain {
                let string = NSString::from_str(&text);
                assert!(
                    item.setString_forType(&string, unsafe { NSPasteboardTypeString }),
                    "the pasteboard item accepts plain text"
                );
            }
            if let Some(html) = html {
                let string = NSString::from_str(&html);
                assert!(
                    item.setString_forType(&string, unsafe { NSPasteboardTypeHTML }),
                    "the pasteboard item accepts HTML"
                );
            }
            if let Some(image) = image {
                let encoded = encode_png(image);
                let data = data_from_bytes(&encoded);
                assert!(
                    item.setData_forType(&data, unsafe { NSPasteboardTypePNG }),
                    "the pasteboard item accepts PNG image data"
                );
            }
            objects.push(ProtocolObject::from_retained(item));
        }
        for file in files {
            let item = NSPasteboardItem::new();
            let path = NSString::from_str(&file.to_string_lossy());
            let url = NSURL::fileURLWithPath(&path);
            let absolute = url
                .absoluteString()
                .expect("a file URL has an absolute string");
            assert!(
                item.setString_forType(&absolute, unsafe { NSPasteboardTypeFileURL }),
                "the pasteboard item accepts a file URL"
            );
            objects.push(ProtocolObject::from_retained(item));
        }
        let array = NSArray::from_retained_slice(&objects);
        assert!(
            pasteboard.writeObjects(&array),
            "the pasteboard accepts the clipboard items"
        );
    });
}
