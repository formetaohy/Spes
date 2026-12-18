use super::{TransferData, encode_png};
use objc2::rc::{Retained, autoreleasepool};
use objc2::runtime::ProtocolObject;
use objc2_app_kit::{
    NSPasteboard, NSPasteboardItem, NSPasteboardTypeHTML, NSPasteboardTypePNG, NSPasteboardTypeRTF,
    NSPasteboardTypeString, NSPasteboardTypeTIFF, NSPasteboardWriting,
};
use objc2_foundation::{NSArray, NSData, NSString, NSURL};
use spes_transfer::{TransferImage, rtf_from_bytes};
use std::ffi::c_void;
use std::io::Cursor;
use std::ptr::NonNull;

fn data_from_bytes(bytes: &[u8]) -> objc2::rc::Retained<NSData> {
    unsafe { NSData::dataWithBytes_length(bytes.as_ptr() as *const c_void, bytes.len()) }
}

fn encode_tiff(image: &TransferImage) -> Vec<u8> {
    let pixels = image::RgbaImage::from_raw(image.width(), image.height(), image.pixels().to_vec())
        .expect("the transfer image pixels match its dimensions");
    let mut bytes = Cursor::new(Vec::new());
    image::DynamicImage::ImageRgba8(pixels)
        .write_to(&mut bytes, image::ImageFormat::Tiff)
        .expect("the transfer image encodes as TIFF");
    bytes.into_inner()
}

pub(super) fn read_image() -> Option<TransferImage> {
    let pasteboard = NSPasteboard::generalPasteboard();
    for (kind, format) in [
        (unsafe { NSPasteboardTypePNG }, image::ImageFormat::Png),
        (unsafe { NSPasteboardTypeTIFF }, image::ImageFormat::Tiff),
    ] {
        let Some(data) = pasteboard.dataForType(kind) else {
            continue;
        };
        let length = data.length();
        if length == 0 {
            continue;
        }
        let mut bytes = vec![0u8; length];
        let pointer = NonNull::new(bytes.as_mut_ptr().cast::<c_void>())
            .expect("a non-empty buffer has a pointer");
        unsafe {
            data.getBytes_length(pointer, length);
        }
        if let Ok(decoded) = image::load_from_memory_with_format(&bytes, format) {
            let rgba = decoded.to_rgba8();
            return Some(TransferImage::from_rgba(
                rgba.width(),
                rgba.height(),
                rgba.into_raw(),
            ));
        }
    }
    None
}

pub(super) fn read_rtf() -> Option<String> {
    let pasteboard = NSPasteboard::generalPasteboard();
    let data = pasteboard.dataForType(unsafe { NSPasteboardTypeRTF })?;
    let length = data.length();
    if length == 0 {
        return None;
    }
    let mut bytes = vec![0u8; length];
    let pointer = NonNull::new(bytes.as_mut_ptr().cast::<c_void>())
        .expect("a non-empty buffer has a pointer");
    unsafe {
        data.getBytes_length(pointer, length);
    }
    rtf_from_bytes(&bytes)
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
    autoreleasepool(|_| {
        let pasteboard = NSPasteboard::generalPasteboard();
        pasteboard.clearContents();
        let mut objects: Vec<Retained<ProtocolObject<dyn NSPasteboardWriting>>> = Vec::new();
        if plain.is_some() || html.is_some() || rtf.is_some() || image.is_some() {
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
            if let Some(rtf) = rtf {
                let data = data_from_bytes(rtf.as_bytes());
                assert!(
                    item.setData_forType(&data, unsafe { NSPasteboardTypeRTF }),
                    "the pasteboard item accepts RTF data"
                );
            }
            if let Some(image) = image {
                let encoded = encode_png(image);
                let data = data_from_bytes(&encoded);
                assert!(
                    item.setData_forType(&data, unsafe { NSPasteboardTypePNG }),
                    "the pasteboard item accepts PNG image data"
                );
                let tiff = encode_tiff(image);
                let data = data_from_bytes(&tiff);
                assert!(
                    item.setData_forType(&data, unsafe { NSPasteboardTypeTIFF }),
                    "the pasteboard item accepts TIFF image data"
                );
            }
            objects.push(ProtocolObject::from_retained(item));
        }
        for file in files {
            let path = NSString::from_str(&file.to_string_lossy());
            let url = NSURL::fileURLWithPath(&path);
            objects.push(ProtocolObject::from_retained(url));
        }
        let array = NSArray::from_retained_slice(&objects);
        assert!(
            pasteboard.writeObjects(&array),
            "the pasteboard accepts the clipboard items"
        );
    });
}
