use crate::ViewId;
use spes_transfer::{DropEffect, TransferData};
use std::sync::atomic::{AtomicU32, Ordering};

pub(crate) struct Shared {
    effect: AtomicU32,
}

impl Shared {
    pub fn new() -> Self {
        Self {
            effect: AtomicU32::new(DropEffect::NONE.bits() as u32),
        }
    }

    #[cfg(target_os = "windows")]
    pub fn effect(&self) -> DropEffect {
        DropEffect::from_bits(self.effect.load(Ordering::Relaxed) as u8)
    }

    pub fn set_effect(&self, effect: DropEffect) {
        self.effect.store(effect.bits() as u32, Ordering::Relaxed);
    }
}

#[derive(Clone, Debug, PartialEq)]
pub enum DragEvent {
    Enter {
        view: ViewId,
        data: TransferData,
        x: i32,
        y: i32,
        allowed: DropEffect,
    },
    Over {
        view: ViewId,
        data: TransferData,
        x: i32,
        y: i32,
        allowed: DropEffect,
    },
    Leave {
        view: ViewId,
    },
    Drop {
        view: ViewId,
        data: TransferData,
        x: i32,
        y: i32,
        allowed: DropEffect,
        effect: DropEffect,
    },
}

#[cfg(target_os = "windows")]
mod platform {
    use super::{DragEvent, Shared};
    use crate::{RuntimeEvent, ViewId};
    use spes_transfer::{DropEffect, TransferData, TransferImage};
    use std::ffi::{OsString, c_void};
    use std::os::windows::ffi::OsStringExt;
    use std::path::PathBuf;
    use std::ptr;
    use std::sync::atomic::{AtomicU32, AtomicUsize, Ordering};
    use std::sync::{Arc, Mutex, OnceLock};
    use windows_sys::Win32::Foundation::{
        DV_E_FORMATETC, E_NOINTERFACE, HWND, POINT, POINTL, S_OK,
    };
    use windows_sys::Win32::Graphics::Gdi::ScreenToClient;
    use windows_sys::Win32::System::Com::{
        DVASPECT_CONTENT, FORMATETC, IAdviseSink, IDataObject, IEnumFORMATETC, IEnumSTATDATA,
        STGMEDIUM, TYMED_HGLOBAL,
    };
    use windows_sys::Win32::System::Memory::{GlobalLock, GlobalSize, GlobalUnlock};
    use windows_sys::Win32::System::Ole::{
        CF_DIB, CF_DIBV5, CF_HDROP, CF_UNICODETEXT, DROPEFFECT_NONE, OleInitialize,
        RegisterDragDrop, ReleaseStgMedium, RevokeDragDrop,
    };
    use windows_sys::Win32::UI::Shell::{DragQueryFileW, HDROP};
    use windows_sys::core::{GUID, HRESULT, IUnknown};
    use winit::event_loop::EventLoopProxy;
    use winit::window::Window;

    #[repr(C)]
    struct IUnknownVtbl {
        query_interface: unsafe extern "system" fn(
            this: *mut IUnknown,
            riid: *const GUID,
            ppv_object: *mut *mut c_void,
        ) -> HRESULT,
        add_ref: unsafe extern "system" fn(this: *mut IUnknown) -> u32,
        release: unsafe extern "system" fn(this: *mut IUnknown) -> u32,
    }

    #[repr(C)]
    struct IDataObjectVtbl {
        parent: IUnknownVtbl,
        get_data: unsafe extern "system" fn(
            this: *mut IDataObject,
            format: *const FORMATETC,
            medium: *mut STGMEDIUM,
        ) -> HRESULT,
        get_data_here: unsafe extern "system" fn(
            this: *mut IDataObject,
            format: *const FORMATETC,
            medium: *mut STGMEDIUM,
        ) -> HRESULT,
        query_get_data:
            unsafe extern "system" fn(this: *mut IDataObject, format: *const FORMATETC) -> HRESULT,
        get_canonical_format_etc: unsafe extern "system" fn(
            this: *mut IDataObject,
            input: *const FORMATETC,
            output: *mut FORMATETC,
        ) -> HRESULT,
        set_data: unsafe extern "system" fn(
            this: *mut IDataObject,
            format: *const FORMATETC,
            input: *const FORMATETC,
            release: i32,
        ) -> HRESULT,
        enum_format_etc: unsafe extern "system" fn(
            this: *mut IDataObject,
            direction: u32,
            enum_format: *mut *mut IEnumFORMATETC,
        ) -> HRESULT,
        d_advise: unsafe extern "system" fn(
            this: *mut IDataObject,
            format: *const FORMATETC,
            flags: u32,
            sink: *const IAdviseSink,
            connection: *mut u32,
        ) -> HRESULT,
        d_unadvise: unsafe extern "system" fn(this: *mut IDataObject, connection: u32) -> HRESULT,
        enum_d_advise: unsafe extern "system" fn(
            this: *mut IDataObject,
            enum_advise: *mut *const IEnumSTATDATA,
        ) -> HRESULT,
    }

    #[repr(C)]
    struct IDropTargetVtbl {
        parent: IUnknownVtbl,
        drag_enter: unsafe extern "system" fn(
            this: *mut IDropTarget,
            data: *const IDataObject,
            key_state: u32,
            point: *const POINTL,
            effect: *mut u32,
        ) -> HRESULT,
        drag_over: unsafe extern "system" fn(
            this: *mut IDropTarget,
            key_state: u32,
            point: *const POINTL,
            effect: *mut u32,
        ) -> HRESULT,
        drag_leave: unsafe extern "system" fn(this: *mut IDropTarget) -> HRESULT,
        drop: unsafe extern "system" fn(
            this: *mut IDropTarget,
            data: *const IDataObject,
            key_state: u32,
            point: *const POINTL,
            effect: *mut u32,
        ) -> HRESULT,
    }

    #[repr(C)]
    struct IDropTarget {
        lp_vtbl: *const IDropTargetVtbl,
    }

    #[repr(C)]
    struct DropTargetData {
        interface: IDropTarget,
        refcount: AtomicUsize,
        shared: Arc<Shared>,
        proxy: EventLoopProxy<RuntimeEvent>,
        view: ViewId,
        hwnd: HWND,
        allowed: AtomicU32,
        hovering: bool,
        last_point: Mutex<Option<(i32, i32)>>,
        transfer: Mutex<Option<TransferData>>,
    }

    pub(crate) struct DropTarget {
        data: *mut DropTargetData,
    }

    static DROP_TARGET_VTBL: IDropTargetVtbl = IDropTargetVtbl {
        parent: IUnknownVtbl {
            query_interface: DropTargetData::query_interface,
            add_ref: DropTargetData::add_ref,
            release: DropTargetData::release,
        },
        drag_enter: DropTargetData::drag_enter,
        drag_over: DropTargetData::drag_over,
        drag_leave: DropTargetData::drag_leave,
        drop: DropTargetData::drop,
    };

    fn init_ole() {
        static INITIALIZED: OnceLock<()> = OnceLock::new();
        INITIALIZED.get_or_init(|| {
            let result = unsafe { OleInitialize(ptr::null()) };
            assert!(
                result == 0 || result == 1,
                "OLE initializes for the native drop target: {result:#x}"
            );
        });
    }

    fn client_point(hwnd: HWND, point: &POINTL) -> (i32, i32) {
        let mut client = POINT {
            x: point.x,
            y: point.y,
        };
        let ok = unsafe { ScreenToClient(hwnd, &mut client) };
        assert!(ok != 0, "the drop point converts to client coordinates");
        (client.x, client.y)
    }

    fn get_medium(data: *const IDataObject, cf_format: u16) -> Option<STGMEDIUM> {
        let format = FORMATETC {
            cfFormat: cf_format,
            ptd: ptr::null_mut(),
            dwAspect: DVASPECT_CONTENT,
            lindex: -1,
            tymed: TYMED_HGLOBAL as u32,
        };
        let mut medium: STGMEDIUM = unsafe { std::mem::zeroed() };
        let get_data = unsafe { (*(*data).cast::<IDataObjectVtbl>()).get_data };
        let result = unsafe { get_data(data as *mut _, &format, &mut medium) };
        if result < 0 {
            if result == DV_E_FORMATETC {
                return None;
            }
            panic!("the dropped data object exposes format {cf_format}: {result:#x}");
        }
        Some(medium)
    }

    fn medium_bytes(medium: &STGMEDIUM) -> Vec<u8> {
        let memory = unsafe { medium.u.hGlobal };
        let size = unsafe { GlobalSize(memory) };
        if size == 0 {
            return Vec::new();
        }
        let pointer = unsafe { GlobalLock(memory) };
        assert!(!pointer.is_null(), "the dropped clipboard memory locks");
        let bytes = unsafe { std::slice::from_raw_parts(pointer.cast::<u8>(), size) }.to_vec();
        unsafe {
            let _ = GlobalUnlock(memory);
        }
        bytes
    }

    fn release_medium(medium: &mut STGMEDIUM) {
        unsafe {
            ReleaseStgMedium(medium);
        }
    }

    fn extract_hdrop(data: *const IDataObject) -> Option<(Vec<PathBuf>, STGMEDIUM)> {
        let medium = get_medium(data, CF_HDROP)?;
        let hdrop = unsafe { medium.u.hGlobal } as HDROP;
        let mut files = Vec::new();
        let count = unsafe { DragQueryFileW(hdrop, 0xffff_ffff, ptr::null_mut(), 0) };
        for index in 0..count {
            let length = unsafe { DragQueryFileW(hdrop, index, ptr::null_mut(), 0) } as usize;
            let mut buffer = vec![0u16; length + 1];
            unsafe {
                DragQueryFileW(hdrop, index, buffer.as_mut_ptr(), buffer.len() as u32);
            }
            buffer.truncate(length);
            files.push(PathBuf::from(OsString::from_wide(&buffer)));
        }
        Some((files, medium))
    }

    fn decode_utf16(bytes: &[u8]) -> Option<String> {
        if bytes.len() < 2 {
            return None;
        }
        let mut units = Vec::with_capacity(bytes.len() / 2);
        for [low, high] in bytes.as_chunks::<2>().0 {
            let unit = u16::from_le_bytes([*low, *high]);
            if unit == 0 {
                break;
            }
            units.push(unit);
        }
        if units.is_empty() {
            return None;
        }
        Some(String::from_utf16(&units).expect("the dropped text is valid UTF-16"))
    }

    fn header_offset(text: &str, key: &str) -> Option<usize> {
        let start = text.find(key)? + key.len();
        let rest = &text[start..];
        let digits: String = rest
            .chars()
            .skip_while(|character| *character == ' ')
            .take_while(|character| character.is_ascii_digit())
            .collect();
        digits.parse().ok()
    }

    fn decode_cf_html(bytes: &[u8]) -> Option<String> {
        let header_len = bytes.len().min(4096);
        let header = String::from_utf8_lossy(&bytes[..header_len]);
        if let (Some(start), Some(end)) = (
            header_offset(&header, "StartFragment:"),
            header_offset(&header, "EndFragment:"),
        ) && start <= end
            && end <= bytes.len()
        {
            let fragment = String::from_utf8_lossy(&bytes[start..end]).into_owned();
            if !fragment.is_empty() {
                return Some(fragment);
            }
        }
        let text = String::from_utf8_lossy(bytes);
        let start = text.find("<!--StartFragment-->")? + "<!--StartFragment-->".len();
        let end = text[start..].find("<!--EndFragment-->")? + start;
        let fragment = text[start..end].trim_matches(['\r', '\n']).to_string();
        (!fragment.is_empty()).then_some(fragment)
    }

    fn read_u16(bytes: &[u8], offset: usize) -> u16 {
        u16::from_le_bytes([bytes[offset], bytes[offset + 1]])
    }

    fn read_u32(bytes: &[u8], offset: usize) -> u32 {
        u32::from_le_bytes([
            bytes[offset],
            bytes[offset + 1],
            bytes[offset + 2],
            bytes[offset + 3],
        ])
    }

    fn read_i32(bytes: &[u8], offset: usize) -> i32 {
        i32::from_le_bytes([
            bytes[offset],
            bytes[offset + 1],
            bytes[offset + 2],
            bytes[offset + 3],
        ])
    }

    fn decode_dib(bytes: &[u8]) -> Option<TransferImage> {
        if bytes.len() < 40 {
            return None;
        }
        let header_size = read_u32(bytes, 0) as usize;
        if header_size < 40 || header_size > bytes.len() {
            return None;
        }
        let width = read_i32(bytes, 4);
        let height = read_i32(bytes, 8);
        let bit_count = read_u16(bytes, 14);
        let compression = read_u32(bytes, 16);
        if width <= 0 || height == 0 {
            return None;
        }
        let width = width as usize;
        let top_down = height < 0;
        let height = height.unsigned_abs() as usize;
        let mut red_mask = 0x00ff_0000u32;
        let mut green_mask = 0x0000_ff00u32;
        let mut blue_mask = 0x0000_00ffu32;
        let mut alpha_mask = if bit_count == 32 { 0xff00_0000 } else { 0 };
        let mut palette_offset = header_size;
        if compression == 3 {
            if header_size >= 108 {
                red_mask = read_u32(bytes, 40);
                green_mask = read_u32(bytes, 44);
                blue_mask = read_u32(bytes, 48);
                alpha_mask = read_u32(bytes, 52);
            } else {
                if bytes.len() < header_size + 12 {
                    return None;
                }
                red_mask = read_u32(bytes, header_size);
                green_mask = read_u32(bytes, header_size + 4);
                blue_mask = read_u32(bytes, header_size + 8);
                palette_offset = header_size + 12;
            }
        } else if compression != 0 {
            return None;
        }
        let colors_used = if header_size >= 36 {
            read_u32(bytes, 32) as usize
        } else {
            0
        };
        if bit_count <= 8 {
            if colors_used == 0 || colors_used > 256 {
                return None;
            }
            palette_offset += colors_used * 4;
        }
        let bytes_per_pixel = (bit_count as usize).div_ceil(8);
        if !matches!(bit_count, 24 | 32) || palette_offset > bytes.len() {
            return None;
        }
        let stride = (width * bit_count as usize).div_ceil(32) * 4;
        let needed = stride.checked_mul(height)?;
        if bytes.len() < palette_offset + needed {
            return None;
        }
        let channel = |pixel: u32, mask: u32| -> u8 {
            if mask == 0 {
                return 0;
            }
            let shift = mask.trailing_zeros();
            let max = mask >> shift;
            let value = (pixel & mask) >> shift;
            ((value * 255) / max) as u8
        };
        let mut pixels = vec![0u8; width * height * 4];
        let mut any_alpha = false;
        for row in 0..height {
            let source_row = if top_down { row } else { height - 1 - row };
            let source = palette_offset + source_row * stride;
            for column in 0..width {
                let offset = source + column * bytes_per_pixel;
                let (red, green, blue, alpha) = if bit_count == 32 {
                    let pixel = read_u32(bytes, offset);
                    (
                        channel(pixel, red_mask),
                        channel(pixel, green_mask),
                        channel(pixel, blue_mask),
                        if alpha_mask != 0 {
                            channel(pixel, alpha_mask)
                        } else {
                            255
                        },
                    )
                } else {
                    (bytes[offset + 2], bytes[offset + 1], bytes[offset], 255)
                };
                if alpha != 0 {
                    any_alpha = true;
                }
                let target = (row * width + column) * 4;
                pixels[target] = red;
                pixels[target + 1] = green;
                pixels[target + 2] = blue;
                pixels[target + 3] = if bit_count == 32 && alpha_mask != 0 {
                    alpha
                } else {
                    255
                };
            }
        }
        if bit_count == 32 && alpha_mask != 0 && !any_alpha {
            for pixel in pixels.as_chunks_mut::<4>().0 {
                pixel[3] = 255;
            }
        }
        Some(TransferImage::from_rgba(
            width as u32,
            height as u32,
            pixels,
        ))
    }

    fn decode_image(bytes: &[u8]) -> Option<TransferImage> {
        let decoded = image::load_from_memory(bytes).ok()?;
        let rgba = decoded.to_rgba8();
        Some(TransferImage::from_rgba(
            rgba.width(),
            rgba.height(),
            rgba.into_raw(),
        ))
    }

    fn extract_image(data: *const IDataObject) -> Option<TransferImage> {
        if let Some(mut medium) = get_medium(
            data,
            u16::try_from(crate::clipboard::windows::register_format("PNG"))
                .expect("the PNG clipboard format fits in u16"),
        ) {
            let bytes = medium_bytes(&medium);
            release_medium(&mut medium);
            if let Some(image) = decode_image(&bytes) {
                return Some(image);
            }
        }
        for format in [CF_DIBV5, CF_DIB] {
            if let Some(mut medium) = get_medium(data, format) {
                let bytes = medium_bytes(&medium);
                release_medium(&mut medium);
                if let Some(image) = decode_dib(&bytes) {
                    return Some(image);
                }
            }
        }
        None
    }

    fn extract_transfer(data: *const IDataObject) -> Option<TransferData> {
        let mut files = Vec::new();
        if let Some((extracted, mut medium)) = extract_hdrop(data) {
            files = extracted;
            release_medium(&mut medium);
        }
        let text = get_medium(data, CF_UNICODETEXT).and_then(|mut medium| {
            let bytes = medium_bytes(&medium);
            release_medium(&mut medium);
            decode_utf16(&bytes)
        });
        let html = get_medium(
            data,
            u16::try_from(crate::clipboard::windows::register_format("HTML Format"))
                .expect("the HTML clipboard format fits in u16"),
        )
        .and_then(|mut medium| {
            let bytes = medium_bytes(&medium);
            release_medium(&mut medium);
            decode_cf_html(&bytes)
        });
        let rtf = get_medium(
            data,
            u16::try_from(crate::clipboard::windows::register_format(
                "Rich Text Format",
            ))
            .expect("the RTF clipboard format fits in u16"),
        )
        .and_then(|mut medium| {
            let bytes = medium_bytes(&medium);
            release_medium(&mut medium);
            spes_transfer::rtf_from_bytes(&bytes)
        });
        let image = extract_image(data);
        TransferData::from_parts(text, html, None, rtf, files, image)
    }

    fn preferred(allowed: DropEffect) -> DropEffect {
        if allowed.is_none() {
            DropEffect::NONE
        } else {
            allowed.preferred()
        }
    }

    impl DropTarget {
        pub fn register(
            window: &Window,
            view: ViewId,
            proxy: EventLoopProxy<RuntimeEvent>,
            shared: Arc<Shared>,
        ) -> Option<Self> {
            use winit::raw_window_handle::{HasWindowHandle, RawWindowHandle};
            let handle = window
                .window_handle()
                .expect("the window exposes its native handle");
            let RawWindowHandle::Win32(handle) = handle.as_raw() else {
                panic!("the Windows window uses a Win32 handle");
            };
            let hwnd = handle.hwnd.get() as HWND;
            init_ole();
            let data = Box::new(DropTargetData {
                interface: IDropTarget {
                    lp_vtbl: &DROP_TARGET_VTBL,
                },
                refcount: AtomicUsize::new(1),
                shared,
                proxy,
                view,
                hwnd,
                allowed: AtomicU32::new(0),
                hovering: false,
                last_point: Mutex::new(None),
                transfer: Mutex::new(None),
            });
            let raw = Box::into_raw(data);
            let target = unsafe { &mut (*raw).interface as *mut IDropTarget as *mut c_void };
            let result = unsafe { RegisterDragDrop(hwnd, target as _) };
            assert_eq!(result, S_OK, "the window registers its native drop target");
            Some(Self { data: raw })
        }
    }

    impl Drop for DropTarget {
        fn drop(&mut self) {
            let data = unsafe { &*self.data };
            unsafe {
                let _ = RevokeDragDrop(data.hwnd);
                DropTargetData::release(&mut (*self.data).interface as *mut _ as *mut IUnknown);
            }
        }
    }

    impl DropTargetData {
        unsafe fn from_interface<'a>(this: *mut IUnknown) -> &'a mut Self {
            unsafe { &mut *(this as *mut Self) }
        }

        unsafe extern "system" fn query_interface(
            this: *mut IUnknown,
            riid: *const GUID,
            ppv_object: *mut *mut c_void,
        ) -> HRESULT {
            const IID_IUNKNOWN: GUID = GUID::from_u128(0x00000000_0000_0000_c000_000000000046);
            const IID_IDROPTARGET: GUID = GUID::from_u128(0x00000122_0000_0000_c000_000000000046);
            fn same(left: &GUID, right: &GUID) -> bool {
                left.data1 == right.data1
                    && left.data2 == right.data2
                    && left.data3 == right.data3
                    && left.data4 == right.data4
            }
            let requested = unsafe { &*riid };
            if !same(requested, &IID_IUNKNOWN) && !same(requested, &IID_IDROPTARGET) {
                unsafe {
                    *ppv_object = ptr::null_mut();
                }
                return E_NOINTERFACE;
            }
            let data = unsafe { Self::from_interface(this) };
            data.refcount.fetch_add(1, Ordering::Release);
            unsafe {
                *ppv_object = this as *mut c_void;
            }
            S_OK
        }

        unsafe extern "system" fn add_ref(this: *mut IUnknown) -> u32 {
            let data = unsafe { Self::from_interface(this) };
            (data.refcount.fetch_add(1, Ordering::Release) + 1) as u32
        }

        unsafe extern "system" fn release(this: *mut IUnknown) -> u32 {
            let data = unsafe { Self::from_interface(this) };
            let count = data.refcount.fetch_sub(1, Ordering::Release) - 1;
            if count == 0 {
                drop(unsafe { Box::from_raw(this as *mut DropTargetData) });
            }
            count as u32
        }

        fn send(&self, event: DragEvent) {
            if self.proxy.send_event(RuntimeEvent::Drag(event)).is_err() {
                panic!("the event loop accepts drag events");
            }
        }

        unsafe extern "system" fn drag_enter(
            this: *mut IDropTarget,
            data: *const IDataObject,
            _key_state: u32,
            point: *const POINTL,
            effect: *mut u32,
        ) -> HRESULT {
            let target = unsafe { &mut *(this as *mut DropTargetData) };
            let allowed = DropEffect::from_bits(unsafe { *effect } as u8);
            let Some(transfer) = extract_transfer(data) else {
                target.hovering = false;
                target.allowed.store(0, Ordering::Relaxed);
                target.shared.set_effect(DropEffect::NONE);
                *target.transfer.lock().expect("drop transfer lock") = None;
                unsafe {
                    *effect = DROPEFFECT_NONE;
                }
                return S_OK;
            };
            let chosen = preferred(allowed);
            target
                .allowed
                .store(allowed.bits() as u32, Ordering::Relaxed);
            target.shared.set_effect(chosen);
            target.hovering = true;
            *target.transfer.lock().expect("drop transfer lock") = Some(transfer.clone());
            let (x, y) = client_point(target.hwnd, unsafe { &*point });
            *target.last_point.lock().expect("drop point lock") = Some((x, y));
            target.send(DragEvent::Enter {
                view: target.view,
                data: transfer,
                x,
                y,
                allowed,
            });
            unsafe {
                *effect = chosen.bits() as u32;
            }
            S_OK
        }

        unsafe extern "system" fn drag_over(
            this: *mut IDropTarget,
            _key_state: u32,
            point: *const POINTL,
            effect: *mut u32,
        ) -> HRESULT {
            let target = unsafe { &mut *(this as *mut DropTargetData) };
            if !target.hovering {
                unsafe {
                    *effect = DROPEFFECT_NONE;
                }
                return S_OK;
            }
            let allowed = DropEffect::from_bits(target.allowed.load(Ordering::Relaxed) as u8);
            let current = target.shared.effect().intersect(allowed);
            let (x, y) = client_point(target.hwnd, unsafe { &*point });
            let mut last = target.last_point.lock().expect("drop point lock");
            if *last != Some((x, y)) {
                *last = Some((x, y));
                let transfer = target
                    .transfer
                    .lock()
                    .expect("drop transfer lock")
                    .clone()
                    .expect("a hovering drag carries transfer data");
                target.send(DragEvent::Over {
                    view: target.view,
                    data: transfer,
                    x,
                    y,
                    allowed,
                });
            }
            drop(last);
            unsafe {
                *effect = current.bits() as u32;
            }
            S_OK
        }

        unsafe extern "system" fn drag_leave(this: *mut IDropTarget) -> HRESULT {
            let target = unsafe { &mut *(this as *mut DropTargetData) };
            if target.hovering {
                target.hovering = false;
                target.shared.set_effect(DropEffect::NONE);
                *target.transfer.lock().expect("drop transfer lock") = None;
                target.send(DragEvent::Leave { view: target.view });
            }
            S_OK
        }

        unsafe extern "system" fn drop(
            this: *mut IDropTarget,
            data: *const IDataObject,
            _key_state: u32,
            point: *const POINTL,
            effect: *mut u32,
        ) -> HRESULT {
            let target = unsafe { &mut *(this as *mut DropTargetData) };
            let allowed = DropEffect::from_bits(target.allowed.load(Ordering::Relaxed) as u8);
            let chosen = target.shared.effect().intersect(allowed);
            let transfer = target
                .transfer
                .lock()
                .expect("drop transfer lock")
                .take()
                .or_else(|| extract_transfer(data));
            let Some(transfer) = transfer else {
                target.hovering = false;
                unsafe {
                    *effect = DROPEFFECT_NONE;
                }
                return S_OK;
            };
            let (x, y) = client_point(target.hwnd, unsafe { &*point });
            target.hovering = false;
            target.shared.set_effect(DropEffect::NONE);
            target.send(DragEvent::Drop {
                view: target.view,
                data: transfer,
                x,
                y,
                allowed,
                effect: chosen,
            });
            unsafe {
                *effect = chosen.bits() as u32;
            }
            S_OK
        }
    }

    #[cfg(test)]
    mod tests {
        use super::*;

        #[test]
        fn dropped_html_text_and_dib_payloads_decode() {
            let wrapped = crate::clipboard::windows::wrap_html("<b>rich</b>");
            assert_eq!(
                decode_cf_html(wrapped.as_bytes()).as_deref(),
                Some("<b>rich</b>")
            );
            let text = crate::clipboard::windows::utf16_bytes("dropped");
            assert_eq!(decode_utf16(&text).as_deref(), Some("dropped"));
            let mut dib = vec![0u8; 40 + 8];
            dib[..4].copy_from_slice(&40u32.to_le_bytes());
            dib[4..8].copy_from_slice(&2i32.to_le_bytes());
            dib[8..12].copy_from_slice(&1i32.to_le_bytes());
            dib[12..14].copy_from_slice(&1u16.to_le_bytes());
            dib[14..16].copy_from_slice(&32u16.to_le_bytes());
            dib[20..24].copy_from_slice(&8u32.to_le_bytes());
            dib[40..48].copy_from_slice(&[0, 0, 255, 255, 0, 255, 0, 255]);
            let image = decode_dib(&dib).expect("the DIB payload decodes");
            assert_eq!((image.width(), image.height()), (2, 1));
            assert_eq!(image.pixels(), &[255, 0, 0, 255, 0, 255, 0, 255]);
        }
    }
}

#[cfg(target_os = "windows")]
pub(crate) use platform::DropTarget;

#[cfg(not(target_os = "windows"))]
pub(crate) struct DropTarget;

#[cfg(not(target_os = "windows"))]
impl DropTarget {
    pub fn register(
        _window: &winit::window::Window,
        _view: ViewId,
        _proxy: winit::event_loop::EventLoopProxy<crate::RuntimeEvent>,
        _shared: std::sync::Arc<Shared>,
    ) -> Option<Self> {
        None
    }
}
