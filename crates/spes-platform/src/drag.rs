use crate::ViewId;
use spes_transfer::DropEffect;
use std::path::PathBuf;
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
        files: Vec<PathBuf>,
        x: i32,
        y: i32,
        allowed: DropEffect,
    },
    Over {
        view: ViewId,
        files: Vec<PathBuf>,
        x: i32,
        y: i32,
        allowed: DropEffect,
    },
    Leave {
        view: ViewId,
    },
    Drop {
        view: ViewId,
        files: Vec<PathBuf>,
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
    use spes_transfer::DropEffect;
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
    use windows_sys::Win32::System::Ole::{
        CF_HDROP, DROPEFFECT_NONE, OleInitialize, RegisterDragDrop, RevokeDragDrop,
    };
    use windows_sys::Win32::UI::Shell::{DragFinish, DragQueryFileW, HDROP};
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
        files: Mutex<Vec<PathBuf>>,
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

    fn extract_files(data: *const IDataObject) -> Option<(Vec<PathBuf>, HDROP)> {
        let format = FORMATETC {
            cfFormat: CF_HDROP,
            ptd: ptr::null_mut(),
            dwAspect: DVASPECT_CONTENT,
            lindex: -1,
            tymed: TYMED_HGLOBAL as u32,
        };
        let mut medium: STGMEDIUM = unsafe { std::mem::zeroed() };
        let get_data = unsafe { (*(*data).cast::<IDataObjectVtbl>()).get_data };
        let result = unsafe { get_data(data as *mut _, &format, &mut medium) };
        if result < 0 {
            if result != DV_E_FORMATETC {
                panic!("the dropped data object exposes file paths: {result:#x}");
            }
            return None;
        }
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
        Some((files, hdrop))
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
                files: Mutex::new(Vec::new()),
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
            let Some((files, hdrop)) = extract_files(data) else {
                target.hovering = false;
                target.allowed.store(0, Ordering::Relaxed);
                target.shared.set_effect(DropEffect::NONE);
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
            *target.files.lock().expect("drop files lock") = files.clone();
            let (x, y) = client_point(target.hwnd, unsafe { &*point });
            *target.last_point.lock().expect("drop point lock") = Some((x, y));
            target.send(DragEvent::Enter {
                view: target.view,
                files,
                x,
                y,
                allowed,
            });
            unsafe {
                *effect = chosen.bits() as u32;
                DragFinish(hdrop);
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
                let files = target.files.lock().expect("drop files lock").clone();
                target.send(DragEvent::Over {
                    view: target.view,
                    files,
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
                target.files.lock().expect("drop files lock").clear();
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
            let (x, y) = client_point(target.hwnd, unsafe { &*point });
            let extracted = extract_files(data);
            let files = extracted
                .as_ref()
                .map(|(files, _)| files.clone())
                .unwrap_or_default();
            target.hovering = false;
            target.shared.set_effect(DropEffect::NONE);
            target.files.lock().expect("drop files lock").clear();
            target.send(DragEvent::Drop {
                view: target.view,
                files,
                x,
                y,
                allowed,
                effect: chosen,
            });
            if let Some((_, hdrop)) = extracted {
                unsafe {
                    DragFinish(hdrop);
                }
            }
            unsafe {
                *effect = chosen.bits() as u32;
            }
            S_OK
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
