use super::{TransferData, encode_png};
use spes_transfer::rtf_from_bytes;
use std::mem::size_of;
use std::os::windows::ffi::OsStrExt;
use std::path::PathBuf;
use std::ptr;
use std::time::Duration;
use windows_sys::Win32::Foundation::{GetLastError, GlobalFree, HANDLE, HGLOBAL, POINT};
use windows_sys::Win32::Graphics::Gdi::{BI_BITFIELDS, BITMAPV5HEADER, LCS_GM_IMAGES};
use windows_sys::Win32::System::DataExchange::{
    CloseClipboard, EmptyClipboard, GetClipboardData, OpenClipboard, RegisterClipboardFormatW,
    SetClipboardData,
};
use windows_sys::Win32::System::Memory::{
    GMEM_MOVEABLE, GlobalAlloc, GlobalLock, GlobalSize, GlobalUnlock,
};
use windows_sys::Win32::System::Ole::{CF_DIBV5, CF_HDROP, CF_UNICODETEXT};
use windows_sys::Win32::UI::Shell::DROPFILES;

struct ClipboardSession;

impl ClipboardSession {
    fn open() -> Self {
        for _ in 0..10 {
            if unsafe { OpenClipboard(0) } != 0 {
                return Self;
            }
            std::thread::sleep(Duration::from_millis(5));
        }
        panic!("the system clipboard opens");
    }
}

impl Drop for ClipboardSession {
    fn drop(&mut self) {
        unsafe {
            let _ = CloseClipboard();
        }
    }
}

pub(crate) fn register_format(name: &str) -> u32 {
    let mut wide: Vec<u16> = name.encode_utf16().collect();
    wide.push(0);
    let format = unsafe { RegisterClipboardFormatW(wide.as_ptr()) };
    assert!(format != 0, "the clipboard format {name:?} registers");
    format
}

pub(crate) fn read_format(name: &str) -> Option<Vec<u8>> {
    let format = register_format(name);
    let _session = ClipboardSession::open();
    let handle = unsafe { GetClipboardData(format) };
    if handle == 0 {
        return None;
    }
    let memory = handle as HGLOBAL;
    let size = unsafe { GlobalSize(memory) };
    if size == 0 {
        return None;
    }
    let pointer = unsafe { GlobalLock(memory) };
    assert!(!pointer.is_null(), "the clipboard memory locks");
    let bytes = unsafe { std::slice::from_raw_parts(pointer.cast::<u8>(), size) }.to_vec();
    unsafe {
        let _ = GlobalUnlock(memory);
    }
    Some(bytes)
}

pub(super) fn read_rtf() -> Option<String> {
    read_format("Rich Text Format").and_then(|bytes| rtf_from_bytes(&bytes))
}

fn set_clipboard_data(format: u32, bytes: &[u8]) {
    let size = bytes.len().max(1);
    let memory = unsafe { GlobalAlloc(GMEM_MOVEABLE, size) };
    assert!(!memory.is_null(), "the clipboard allocation succeeds");
    let pointer = unsafe { GlobalLock(memory) };
    assert!(!pointer.is_null(), "the clipboard allocation locks");
    unsafe {
        ptr::copy_nonoverlapping(bytes.as_ptr(), pointer.cast::<u8>(), bytes.len());
        let _ = GlobalUnlock(memory);
    }
    let stored = unsafe { SetClipboardData(format, memory as HANDLE) };
    if stored == 0 {
        let error = unsafe { GetLastError() };
        unsafe {
            GlobalFree(memory);
        }
        panic!("the clipboard accepts format {format}: error {error}");
    }
}

pub(crate) fn utf16_bytes(text: &str) -> Vec<u8> {
    let mut units: Vec<u16> = text.encode_utf16().collect();
    units.push(0);
    let mut bytes = Vec::with_capacity(units.len() * 2);
    for unit in units {
        bytes.extend_from_slice(&unit.to_le_bytes());
    }
    bytes
}

pub(crate) fn wrap_html(content: &str) -> String {
    let version = "Version:0.9";
    let start_html = "\r\nStartHTML:";
    let end_html = "\r\nEndHTML:";
    let start_fragment = "\r\nStartFragment:";
    let end_fragment = "\r\nEndFragment:";
    let fragment_start = "\r\n<html>\r\n<body>\r\n<!--StartFragment-->\r\n";
    let fragment_end = "\r\n<!--EndFragment-->\r\n</body>\r\n</html>";
    let header_len = version.len()
        + start_html.len()
        + 10
        + end_html.len()
        + 10
        + start_fragment.len()
        + 10
        + end_fragment.len()
        + 10;
    let start_html_offset = header_len + 2;
    let start_fragment_offset = header_len + fragment_start.len();
    let end_fragment_offset = start_fragment_offset + content.len();
    let end_html_offset = end_fragment_offset + fragment_end.len();
    format!(
        "{version}{start_html}{start_html_offset:010}{end_html}{end_html_offset:010}{start_fragment}{start_fragment_offset:010}{end_fragment}{end_fragment_offset:010}{fragment_start}{content}{fragment_end}"
    )
}

pub(crate) fn dibv5(image: &spes_transfer::TransferImage) -> Vec<u8> {
    let width = image.width() as usize;
    let height = image.height() as usize;
    let header_size = size_of::<BITMAPV5HEADER>();
    let pixel_bytes = width * height * 4;
    let mut header: BITMAPV5HEADER = unsafe { std::mem::zeroed() };
    header.bV5Size = header_size as u32;
    header.bV5Width = width as i32;
    header.bV5Height = height as i32;
    header.bV5Planes = 1;
    header.bV5BitCount = 32;
    header.bV5Compression = BI_BITFIELDS;
    header.bV5SizeImage = pixel_bytes as u32;
    header.bV5RedMask = 0x00ff_0000;
    header.bV5GreenMask = 0x0000_ff00;
    header.bV5BlueMask = 0x0000_00ff;
    header.bV5AlphaMask = 0xff00_0000;
    header.bV5CSType = u32::from_le_bytes(*b"sRGB");
    header.bV5Intent = LCS_GM_IMAGES as u32;
    let header_bytes = unsafe {
        std::slice::from_raw_parts(&header as *const BITMAPV5HEADER as *const u8, header_size)
    };
    let mut bytes = Vec::with_capacity(header_size + pixel_bytes);
    bytes.extend_from_slice(header_bytes);
    let pixels = image.pixels();
    for row in (0..height).rev() {
        for column in 0..width {
            let offset = (row * width + column) * 4;
            bytes.push(pixels[offset + 2]);
            bytes.push(pixels[offset + 1]);
            bytes.push(pixels[offset]);
            bytes.push(pixels[offset + 3]);
        }
    }
    bytes
}

pub(crate) fn drop_files(files: &[PathBuf]) -> Vec<u8> {
    let header = DROPFILES {
        pFiles: size_of::<DROPFILES>() as u32,
        pt: POINT { x: 0, y: 0 },
        fNC: 0,
        fWide: 1,
    };
    let header_bytes = unsafe {
        std::slice::from_raw_parts(
            &header as *const DROPFILES as *const u8,
            size_of::<DROPFILES>(),
        )
    };
    let mut bytes = Vec::new();
    bytes.extend_from_slice(header_bytes);
    let mut units = Vec::new();
    for file in files {
        units.extend(file.as_os_str().encode_wide());
        units.push(0);
    }
    units.push(0);
    for unit in units {
        bytes.extend_from_slice(&unit.to_le_bytes());
    }
    bytes
}

pub(super) fn write_transfer(data: &TransferData) {
    let plain = data.plain_text();
    let rich =
        data.raw_html().is_some() || data.raw_markdown().is_some() || data.raw_rtf().is_some();
    let html = if rich { data.html() } else { None };
    let rtf = if rich { data.rtf() } else { None };
    let markdown = data.raw_markdown().map(str::to_string);
    let image = data.image();
    let files = data.files();
    assert!(
        plain.is_some() || html.is_some() || image.is_some() || !files.is_empty(),
        "validated clipboard data carries a payload"
    );
    let _session = ClipboardSession::open();
    let cleared = unsafe { EmptyClipboard() };
    assert!(cleared != 0, "the system clipboard empties");
    if let Some(image) = image {
        let png = encode_png(image);
        let png_format = register_format("PNG");
        set_clipboard_data(png_format, &png);
        let dib = dibv5(image);
        set_clipboard_data(u32::from(CF_DIBV5), &dib);
    }
    if let Some(html) = html {
        let payload = wrap_html(&html);
        let html_format = register_format("HTML Format");
        set_clipboard_data(html_format, payload.as_bytes());
    }
    if let Some(rtf) = rtf {
        let rtf_format = register_format("Rich Text Format");
        set_clipboard_data(rtf_format, rtf.as_bytes());
    }
    if let Some(markdown) = markdown {
        let markdown_format = register_format("text/markdown");
        set_clipboard_data(markdown_format, markdown.as_bytes());
    }
    if let Some(text) = plain {
        set_clipboard_data(u32::from(CF_UNICODETEXT), &utf16_bytes(&text));
    }
    if !files.is_empty() {
        set_clipboard_data(u32::from(CF_HDROP), &drop_files(files));
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use spes_transfer::TransferImage;
    use std::path::Path;

    #[test]
    fn html_payload_offsets_point_at_the_fragment() {
        let payload = wrap_html("<b>hi</b>");
        let start = payload
            .split("StartFragment:")
            .nth(1)
            .and_then(|rest| rest.get(..10))
            .and_then(|digits| digits.parse::<usize>().ok())
            .expect("the payload carries StartFragment");
        let end = payload
            .split("EndFragment:")
            .nth(1)
            .and_then(|rest| rest.get(..10))
            .and_then(|digits| digits.parse::<usize>().ok())
            .expect("the payload carries EndFragment");
        assert_eq!(&payload[start..end], "<b>hi</b>");
    }

    #[test]
    fn dib_and_file_payloads_are_well_formed() {
        let image = TransferImage::from_rgba(2, 1, vec![255, 0, 0, 255, 0, 255, 0, 255]);
        let dib = dibv5(&image);
        assert_eq!(dib.len(), size_of::<BITMAPV5HEADER>() + 8);
        let header = unsafe { std::ptr::read_unaligned(dib.as_ptr() as *const BITMAPV5HEADER) };
        assert_eq!(header.bV5Width, 2);
        assert_eq!(header.bV5Height, 1);
        assert_eq!(
            &dib[size_of::<BITMAPV5HEADER>()..],
            &[0, 0, 255, 255, 0, 255, 0, 255]
        );
        let files = drop_files(&[PathBuf::from("report.txt")]);
        assert_eq!(files.len(), size_of::<DROPFILES>() + 24);
        let dropfiles = unsafe { std::ptr::read_unaligned(files.as_ptr() as *const DROPFILES) };
        let fwide = dropfiles.fWide;
        assert_eq!(fwide, 1);
        let _ = Path::new("report.txt");
    }
}
