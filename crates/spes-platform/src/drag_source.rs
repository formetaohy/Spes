use spes_transfer::{DropEffect, TransferData};

#[cfg(target_os = "windows")]
mod windows {
    use super::TransferData;
    use crate::clipboard::encode_png;
    use crate::clipboard::windows::{dibv5, drop_files, register_format, utf16_bytes, wrap_html};
    use spes_transfer::DropEffect;
    use std::ffi::c_void;
    use std::ptr;
    use std::sync::OnceLock;
    use std::sync::atomic::{AtomicUsize, Ordering};
    use windows_sys::Win32::Foundation::{
        BOOL, DRAGDROP_S_CANCEL, DRAGDROP_S_DROP, DRAGDROP_S_USEDEFAULTCURSORS, DV_E_DVASPECT,
        DV_E_FORMATETC, DV_E_LINDEX, DV_E_TYMED, E_NOINTERFACE, E_NOTIMPL, S_OK,
    };
    use windows_sys::Win32::System::Com::{
        DATADIR_GET, DVASPECT_CONTENT, FORMATETC, IAdviseSink, IDataObject, IEnumFORMATETC,
        IEnumSTATDATA, STGMEDIUM, TYMED_HGLOBAL,
    };
    use windows_sys::Win32::System::Memory::{
        GMEM_MOVEABLE, GlobalAlloc, GlobalLock, GlobalUnlock,
    };
    use windows_sys::Win32::System::Ole::{
        DROPEFFECT_COPY, DROPEFFECT_LINK, DROPEFFECT_MOVE, DROPEFFECT_NONE, DoDragDrop,
        IDropSource, OleInitialize,
    };
    use windows_sys::core::{GUID, HRESULT};
    use winit::window::Window;

    const IID_IUNKNOWN: GUID = GUID::from_u128(0x00000000_0000_0000_c000_000000000046);
    const IID_IDATAOBJECT: GUID = GUID::from_u128(0x0000010e_0000_0000_c000_000000000046);
    const IID_IDROPSOURCE: GUID = GUID::from_u128(0x00000121_0000_0000_c000_000000000046);
    const IID_IENUMFORMATETC: GUID = GUID::from_u128(0x00000103_0000_0000_c000_000000000046);
    const S_FALSE: HRESULT = 1;

    #[repr(C)]
    struct ComHeader {
        vtable: *const c_void,
        owner: *mut c_void,
    }

    #[repr(C)]
    struct IUnknownVtbl {
        query_interface: unsafe extern "system" fn(
            this: *mut c_void,
            riid: *const GUID,
            out: *mut *mut c_void,
        ) -> HRESULT,
        add_ref: unsafe extern "system" fn(this: *mut c_void) -> u32,
        release: unsafe extern "system" fn(this: *mut c_void) -> u32,
    }

    #[repr(C)]
    struct IDropSourceVtbl {
        parent: IUnknownVtbl,
        query_continue_drag:
            unsafe extern "system" fn(this: *mut c_void, escape: BOOL, key_state: u32) -> HRESULT,
        give_feedback: unsafe extern "system" fn(this: *mut c_void, effect: u32) -> HRESULT,
    }

    #[repr(C)]
    struct IDataObjectVtbl {
        parent: IUnknownVtbl,
        get_data: unsafe extern "system" fn(
            this: *mut c_void,
            format: *const FORMATETC,
            medium: *mut STGMEDIUM,
        ) -> HRESULT,
        get_data_here: unsafe extern "system" fn(
            this: *mut c_void,
            format: *const FORMATETC,
            medium: *mut STGMEDIUM,
        ) -> HRESULT,
        query_get_data:
            unsafe extern "system" fn(this: *mut c_void, format: *const FORMATETC) -> HRESULT,
        get_canonical_format_etc: unsafe extern "system" fn(
            this: *mut c_void,
            input: *const FORMATETC,
            output: *mut FORMATETC,
        ) -> HRESULT,
        set_data: unsafe extern "system" fn(
            this: *mut c_void,
            format: *const FORMATETC,
            input: *const STGMEDIUM,
            release: BOOL,
        ) -> HRESULT,
        enum_format_etc: unsafe extern "system" fn(
            this: *mut c_void,
            direction: u32,
            enum_format: *mut IEnumFORMATETC,
        ) -> HRESULT,
        d_advise: unsafe extern "system" fn(
            this: *mut c_void,
            format: *const FORMATETC,
            flags: u32,
            sink: *const IAdviseSink,
            connection: *mut u32,
        ) -> HRESULT,
        d_unadvise: unsafe extern "system" fn(this: *mut c_void, connection: u32) -> HRESULT,
        enum_d_advise: unsafe extern "system" fn(
            this: *mut c_void,
            enum_advise: *mut *mut IEnumSTATDATA,
        ) -> HRESULT,
    }

    #[repr(C)]
    struct IEnumFORMATETCVtbl {
        parent: IUnknownVtbl,
        next: unsafe extern "system" fn(
            this: *mut c_void,
            count: u32,
            formats: *mut FORMATETC,
            fetched: *mut u32,
        ) -> HRESULT,
        skip: unsafe extern "system" fn(this: *mut c_void, count: u32) -> HRESULT,
        reset: unsafe extern "system" fn(this: *mut c_void) -> HRESULT,
        clone: unsafe extern "system" fn(this: *mut c_void, out: *mut IEnumFORMATETC) -> HRESULT,
    }

    struct StoredFormat {
        format: FORMATETC,
        bytes: Vec<u8>,
    }

    struct DragSourceData {
        refcount: AtomicUsize,
        data_object: ComHeader,
        drop_source: ComHeader,
        formats: Vec<StoredFormat>,
    }

    struct EnumFormatData {
        refcount: AtomicUsize,
        header: ComHeader,
        formats: Vec<FORMATETC>,
        index: usize,
    }

    static DATA_OBJECT_VTABLE: IDataObjectVtbl = IDataObjectVtbl {
        parent: IUnknownVtbl {
            query_interface,
            add_ref: drag_add_ref,
            release: drag_release,
        },
        get_data: data_get_data,
        get_data_here: data_get_data_here,
        query_get_data: data_query_get_data,
        get_canonical_format_etc: data_get_canonical_format_etc,
        set_data: data_set_data,
        enum_format_etc: data_enum_format_etc,
        d_advise: data_d_advise,
        d_unadvise: data_d_unadvise,
        enum_d_advise: data_enum_d_advise,
    };

    static DROP_SOURCE_VTABLE: IDropSourceVtbl = IDropSourceVtbl {
        parent: IUnknownVtbl {
            query_interface,
            add_ref: drag_add_ref,
            release: drag_release,
        },
        query_continue_drag: source_query_continue_drag,
        give_feedback: source_give_feedback,
    };

    static ENUM_FORMAT_VTABLE: IEnumFORMATETCVtbl = IEnumFORMATETCVtbl {
        parent: IUnknownVtbl {
            query_interface: enum_query_interface,
            add_ref: enum_add_ref,
            release: enum_release,
        },
        next: enum_next,
        skip: enum_skip,
        reset: enum_reset,
        clone: enum_clone,
    };

    fn guid_eq(left: &GUID, right: &GUID) -> bool {
        left.data1 == right.data1
            && left.data2 == right.data2
            && left.data3 == right.data3
            && left.data4 == right.data4
    }

    fn init_ole() {
        static INITIALIZED: OnceLock<()> = OnceLock::new();
        INITIALIZED.get_or_init(|| {
            let result = unsafe { OleInitialize(ptr::null()) };
            assert!(
                result == 0 || result == 1,
                "OLE initializes for the drag source: {result:#x}"
            );
        });
    }

    fn header<'a>(this: *mut c_void) -> &'a ComHeader {
        unsafe { &*(this as *const ComHeader) }
    }

    fn drag_data<'a>(this: *mut c_void) -> &'a DragSourceData {
        let owner = header(this).owner as *const DragSourceData;
        unsafe { &*owner }
    }

    unsafe extern "system" fn query_interface(
        this: *mut c_void,
        riid: *const GUID,
        out: *mut *mut c_void,
    ) -> HRESULT {
        let info = header(this);
        let owner = info.owner as *mut DragSourceData;
        let requested = unsafe { &*riid };
        let target = if guid_eq(requested, &IID_IUNKNOWN) {
            this
        } else if guid_eq(requested, &IID_IDATAOBJECT) {
            unsafe { &(*owner).data_object as *const ComHeader as *mut c_void }
        } else if guid_eq(requested, &IID_IDROPSOURCE) {
            unsafe { &(*owner).drop_source as *const ComHeader as *mut c_void }
        } else {
            unsafe {
                *out = ptr::null_mut();
            }
            return E_NOINTERFACE;
        };
        unsafe {
            (*owner).refcount.fetch_add(1, Ordering::Release);
            *out = target;
        }
        S_OK
    }

    unsafe extern "system" fn drag_add_ref(this: *mut c_void) -> u32 {
        let owner = header(this).owner as *const DragSourceData;
        let data = unsafe { &*owner };
        (data.refcount.fetch_add(1, Ordering::Release) + 1) as u32
    }

    unsafe extern "system" fn drag_release(this: *mut c_void) -> u32 {
        let owner = header(this).owner as *mut DragSourceData;
        let data = unsafe { &*owner };
        let count = data.refcount.fetch_sub(1, Ordering::Release) - 1;
        if count == 0 {
            drop(unsafe { Box::from_raw(owner) });
        }
        count as u32
    }

    unsafe extern "system" fn source_query_continue_drag(
        _this: *mut c_void,
        escape: BOOL,
        key_state: u32,
    ) -> HRESULT {
        if escape != 0 {
            return DRAGDROP_S_CANCEL;
        }
        if key_state & 1 == 0 {
            return DRAGDROP_S_DROP;
        }
        S_OK
    }

    unsafe extern "system" fn source_give_feedback(_this: *mut c_void, _effect: u32) -> HRESULT {
        DRAGDROP_S_USEDEFAULTCURSORS
    }

    fn find_format<'a>(data: &'a DragSourceData, format: &FORMATETC) -> Option<&'a StoredFormat> {
        data.formats
            .iter()
            .find(|stored| stored.format.cfFormat == format.cfFormat)
    }

    fn check_format(format: &FORMATETC) -> Result<(), HRESULT> {
        if format.dwAspect != DVASPECT_CONTENT {
            return Err(DV_E_DVASPECT);
        }
        if format.lindex != -1 {
            return Err(DV_E_LINDEX);
        }
        if format.tymed & (TYMED_HGLOBAL as u32) == 0 {
            return Err(DV_E_TYMED);
        }
        Ok(())
    }

    unsafe extern "system" fn data_get_data(
        this: *mut c_void,
        format: *const FORMATETC,
        medium: *mut STGMEDIUM,
    ) -> HRESULT {
        let requested = unsafe { &*format };
        if let Err(error) = check_format(requested) {
            return error;
        }
        let Some(stored) = find_format(drag_data(this), requested) else {
            return DV_E_FORMATETC;
        };
        let memory = unsafe { GlobalAlloc(GMEM_MOVEABLE, stored.bytes.len().max(1)) };
        assert!(!memory.is_null(), "the drag allocation succeeds");
        let pointer = unsafe { GlobalLock(memory) };
        assert!(!pointer.is_null(), "the drag allocation locks");
        unsafe {
            ptr::copy_nonoverlapping(
                stored.bytes.as_ptr(),
                pointer.cast::<u8>(),
                stored.bytes.len(),
            );
            let _ = GlobalUnlock(memory);
            let out = &mut *medium;
            out.tymed = TYMED_HGLOBAL as u32;
            out.u.hGlobal = memory;
            out.pUnkForRelease = ptr::null_mut();
        }
        S_OK
    }

    unsafe extern "system" fn data_get_data_here(
        _this: *mut c_void,
        _format: *const FORMATETC,
        _medium: *mut STGMEDIUM,
    ) -> HRESULT {
        E_NOTIMPL
    }

    unsafe extern "system" fn data_query_get_data(
        this: *mut c_void,
        format: *const FORMATETC,
    ) -> HRESULT {
        let requested = unsafe { &*format };
        if let Err(error) = check_format(requested) {
            return error;
        }
        if find_format(drag_data(this), requested).is_some() {
            S_OK
        } else {
            DV_E_FORMATETC
        }
    }

    unsafe extern "system" fn data_get_canonical_format_etc(
        _this: *mut c_void,
        _input: *const FORMATETC,
        _output: *mut FORMATETC,
    ) -> HRESULT {
        E_NOTIMPL
    }

    unsafe extern "system" fn data_set_data(
        _this: *mut c_void,
        _format: *const FORMATETC,
        _input: *const STGMEDIUM,
        _release: BOOL,
    ) -> HRESULT {
        E_NOTIMPL
    }

    fn create_enum(formats: Vec<FORMATETC>, index: usize) -> *mut EnumFormatData {
        let mut data = Box::new(EnumFormatData {
            refcount: AtomicUsize::new(1),
            header: ComHeader {
                vtable: &ENUM_FORMAT_VTABLE as *const IEnumFORMATETCVtbl as *const c_void,
                owner: ptr::null_mut(),
            },
            formats,
            index,
        });
        let pointer = &mut *data as *mut EnumFormatData;
        data.header.owner = pointer as *mut c_void;
        Box::into_raw(data)
    }

    unsafe extern "system" fn data_enum_format_etc(
        this: *mut c_void,
        direction: u32,
        enum_format: *mut IEnumFORMATETC,
    ) -> HRESULT {
        if direction != DATADIR_GET as u32 {
            unsafe {
                *enum_format = ptr::null_mut();
            }
            return E_NOTIMPL;
        }
        let formats = drag_data(this)
            .formats
            .iter()
            .map(|stored| stored.format)
            .collect();
        let raw = create_enum(formats, 0);
        unsafe {
            *enum_format = &(*raw).header as *const ComHeader as *mut c_void;
        }
        S_OK
    }

    unsafe extern "system" fn data_d_advise(
        _this: *mut c_void,
        _format: *const FORMATETC,
        _flags: u32,
        _sink: *const IAdviseSink,
        _connection: *mut u32,
    ) -> HRESULT {
        E_NOTIMPL
    }

    unsafe extern "system" fn data_d_unadvise(_this: *mut c_void, _connection: u32) -> HRESULT {
        E_NOTIMPL
    }

    unsafe extern "system" fn data_enum_d_advise(
        _this: *mut c_void,
        _enum_advise: *mut *mut IEnumSTATDATA,
    ) -> HRESULT {
        E_NOTIMPL
    }

    fn enum_data<'a>(this: *mut c_void) -> &'a EnumFormatData {
        unsafe { &*(header(this).owner as *const EnumFormatData) }
    }

    unsafe extern "system" fn enum_query_interface(
        this: *mut c_void,
        riid: *const GUID,
        out: *mut *mut c_void,
    ) -> HRESULT {
        let requested = unsafe { &*riid };
        if !guid_eq(requested, &IID_IUNKNOWN) && !guid_eq(requested, &IID_IENUMFORMATETC) {
            unsafe {
                *out = ptr::null_mut();
            }
            return E_NOINTERFACE;
        }
        let data = enum_data(this);
        data.refcount.fetch_add(1, Ordering::Release);
        unsafe {
            *out = this;
        }
        S_OK
    }

    unsafe extern "system" fn enum_add_ref(this: *mut c_void) -> u32 {
        let data = enum_data(this);
        (data.refcount.fetch_add(1, Ordering::Release) + 1) as u32
    }

    unsafe extern "system" fn enum_release(this: *mut c_void) -> u32 {
        let info = header(this);
        let owner = info.owner as *mut EnumFormatData;
        let data = unsafe { &*owner };
        let count = data.refcount.fetch_sub(1, Ordering::Release) - 1;
        if count == 0 {
            drop(unsafe { Box::from_raw(owner) });
        }
        count as u32
    }

    unsafe extern "system" fn enum_next(
        this: *mut c_void,
        count: u32,
        formats: *mut FORMATETC,
        fetched: *mut u32,
    ) -> HRESULT {
        let info = header(this);
        let data = unsafe { &mut *(info.owner as *mut EnumFormatData) };
        let mut written = 0u32;
        while written < count && data.index < data.formats.len() {
            unsafe {
                *formats.add(written as usize) = data.formats[data.index];
            }
            data.index += 1;
            written += 1;
        }
        if !fetched.is_null() {
            unsafe {
                *fetched = written;
            }
        }
        if written == count { S_OK } else { S_FALSE }
    }

    unsafe extern "system" fn enum_skip(this: *mut c_void, count: u32) -> HRESULT {
        let info = header(this);
        let data = unsafe { &mut *(info.owner as *mut EnumFormatData) };
        let remaining = data.formats.len().saturating_sub(data.index);
        let skipped = (count as usize).min(remaining);
        data.index += skipped;
        if skipped == count as usize {
            S_OK
        } else {
            S_FALSE
        }
    }

    unsafe extern "system" fn enum_reset(this: *mut c_void) -> HRESULT {
        let info = header(this);
        let data = unsafe { &mut *(info.owner as *mut EnumFormatData) };
        data.index = 0;
        S_OK
    }

    unsafe extern "system" fn enum_clone(this: *mut c_void, out: *mut IEnumFORMATETC) -> HRESULT {
        let data = enum_data(this);
        let raw = create_enum(data.formats.clone(), data.index);
        unsafe {
            *out = &(*raw).header as *const ComHeader as *mut c_void;
        }
        S_OK
    }

    fn stored_format(cf_format: u16, bytes: Vec<u8>) -> StoredFormat {
        StoredFormat {
            format: FORMATETC {
                cfFormat: cf_format,
                ptd: ptr::null_mut(),
                dwAspect: DVASPECT_CONTENT,
                lindex: -1,
                tymed: TYMED_HGLOBAL as u32,
            },
            bytes,
        }
    }

    fn build_formats(data: &TransferData) -> Vec<StoredFormat> {
        let mut formats = Vec::new();
        let rich =
            data.raw_html().is_some() || data.raw_markdown().is_some() || data.raw_rtf().is_some();
        if rich && let Some(html) = data.html() {
            let format = register_format("HTML Format");
            formats.push(stored_format(
                u16::try_from(format).expect("the HTML clipboard format fits in u16"),
                wrap_html(&html).into_bytes(),
            ));
        }
        if rich && let Some(rtf) = data.rtf() {
            let format = register_format("Rich Text Format");
            formats.push(stored_format(
                u16::try_from(format).expect("the RTF clipboard format fits in u16"),
                rtf.into_bytes(),
            ));
        }
        if let Some(markdown) = data.raw_markdown() {
            let format = register_format("text/markdown");
            formats.push(stored_format(
                u16::try_from(format).expect("the Markdown clipboard format fits in u16"),
                markdown.as_bytes().to_vec(),
            ));
        }
        if let Some(image) = data.image() {
            let png_format = register_format("PNG");
            formats.push(stored_format(
                u16::try_from(png_format).expect("the PNG clipboard format fits in u16"),
                encode_png(image),
            ));
            formats.push(stored_format(
                windows_sys::Win32::System::Ole::CF_DIBV5,
                dibv5(image),
            ));
        }
        if let Some(text) = data.plain_text() {
            formats.push(stored_format(
                windows_sys::Win32::System::Ole::CF_UNICODETEXT,
                utf16_bytes(&text),
            ));
        }
        if !data.files().is_empty() {
            formats.push(stored_format(
                windows_sys::Win32::System::Ole::CF_HDROP,
                drop_files(data.files()),
            ));
        }
        formats
    }

    pub(super) fn start_drag(_window: &Window, data: &TransferData) -> DropEffect {
        let formats = build_formats(data);
        if formats.is_empty() {
            return DropEffect::NONE;
        }
        init_ole();
        let source = Box::new(DragSourceData {
            refcount: AtomicUsize::new(1),
            data_object: ComHeader {
                vtable: &DATA_OBJECT_VTABLE as *const IDataObjectVtbl as *const c_void,
                owner: ptr::null_mut(),
            },
            drop_source: ComHeader {
                vtable: &DROP_SOURCE_VTABLE as *const IDropSourceVtbl as *const c_void,
                owner: ptr::null_mut(),
            },
            formats,
        });
        let raw = Box::into_raw(source);
        unsafe {
            (*raw).data_object.owner = raw as *mut c_void;
            (*raw).drop_source.owner = raw as *mut c_void;
        }
        let data_object = unsafe { &(*raw).data_object as *const ComHeader as IDataObject };
        let drop_source = unsafe { &(*raw).drop_source as *const ComHeader as IDropSource };
        let allowed = DROPEFFECT_COPY | DROPEFFECT_MOVE | DROPEFFECT_LINK;
        let mut effect = DROPEFFECT_NONE;
        let result = unsafe { DoDragDrop(data_object, drop_source, allowed, &mut effect) };
        unsafe {
            drag_release(data_object);
        }
        if result != S_OK && result != DRAGDROP_S_DROP && result != DRAGDROP_S_CANCEL {
            panic!("the drag operation completes: {result:#x}");
        }
        if result == DRAGDROP_S_CANCEL {
            DropEffect::NONE
        } else {
            DropEffect::from_bits(effect as u8)
        }
    }

    #[cfg(test)]
    mod tests {
        use super::*;
        use windows_sys::Win32::Foundation::GlobalFree;

        #[test]
        fn drag_source_data_object_exposes_formats_and_enumeration() {
            let data = TransferData::from_parts(
                Some("hello".to_string()),
                Some("<b>hello</b>".to_string()),
                None,
                Some("{\\rtf1 hello}".to_string()),
                vec![std::path::PathBuf::from("a.txt")],
                None,
            )
            .expect("the drag payload exists");
            let formats = build_formats(&data);
            assert_eq!(formats.len(), 4);
            let source = Box::new(DragSourceData {
                refcount: AtomicUsize::new(1),
                data_object: ComHeader {
                    vtable: &DATA_OBJECT_VTABLE as *const IDataObjectVtbl as *const c_void,
                    owner: ptr::null_mut(),
                },
                drop_source: ComHeader {
                    vtable: &DROP_SOURCE_VTABLE as *const IDropSourceVtbl as *const c_void,
                    owner: ptr::null_mut(),
                },
                formats,
            });
            let raw = Box::into_raw(source);
            unsafe {
                (*raw).data_object.owner = raw as *mut c_void;
                (*raw).drop_source.owner = raw as *mut c_void;
            }
            let object = unsafe { &(*raw).data_object as *const ComHeader as *mut c_void };
            let text_format = FORMATETC {
                cfFormat: windows_sys::Win32::System::Ole::CF_UNICODETEXT,
                ptd: ptr::null_mut(),
                dwAspect: DVASPECT_CONTENT,
                lindex: -1,
                tymed: TYMED_HGLOBAL as u32,
            };
            assert_eq!(unsafe { data_query_get_data(object, &text_format) }, S_OK);
            let mut medium: STGMEDIUM = unsafe { std::mem::zeroed() };
            assert_eq!(
                unsafe { data_get_data(object, &text_format, &mut medium) },
                S_OK
            );
            let expected = utf16_bytes("hello");
            let pointer = unsafe { GlobalLock(medium.u.hGlobal) };
            let bytes = unsafe { std::slice::from_raw_parts(pointer.cast::<u8>(), expected.len()) };
            assert_eq!(bytes, expected.as_slice());
            unsafe {
                let _ = GlobalUnlock(medium.u.hGlobal);
                GlobalFree(medium.u.hGlobal);
            }
            let missing = FORMATETC {
                cfFormat: 4242,
                ptd: ptr::null_mut(),
                dwAspect: DVASPECT_CONTENT,
                lindex: -1,
                tymed: TYMED_HGLOBAL as u32,
            };
            assert_eq!(
                unsafe { data_query_get_data(object, &missing) },
                DV_E_FORMATETC
            );
            let mut enumerator: IEnumFORMATETC = ptr::null_mut();
            assert_eq!(
                unsafe { data_enum_format_etc(object, DATADIR_GET as u32, &mut enumerator) },
                S_OK
            );
            let mut formats: [FORMATETC; 4] = unsafe { std::mem::zeroed() };
            let mut fetched = 0u32;
            assert_eq!(
                unsafe { enum_next(enumerator, 4, formats.as_mut_ptr(), &mut fetched) },
                S_OK
            );
            assert_eq!(fetched, 4);
            assert_eq!(unsafe { enum_release(enumerator) }, 0);
            assert_eq!(unsafe { drag_release(object) }, 0);
        }
    }
}

pub(crate) fn start_drag(window: &winit::window::Window, data: &TransferData) -> DropEffect {
    #[cfg(target_os = "windows")]
    {
        windows::start_drag(window, data)
    }
    #[cfg(not(target_os = "windows"))]
    {
        let _ = (window, data);
        DropEffect::NONE
    }
}
