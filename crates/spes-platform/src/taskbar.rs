use crate::system::{SystemError, TaskbarOperation, TaskbarResult};
use winit::window::Window;

pub(crate) fn apply(window: Option<&Window>, operation: &TaskbarOperation) -> TaskbarResult {
    #[cfg(target_os = "windows")]
    {
        windows::apply(window, operation)
    }
    #[cfg(target_os = "macos")]
    {
        let _ = window;
        macos::apply(operation)
    }
    #[cfg(target_os = "linux")]
    {
        let _ = window;
        linux::apply(operation)
    }
    #[cfg(not(any(target_os = "windows", target_os = "macos", target_os = "linux")))]
    {
        let _ = (window, operation);
        TaskbarResult::Unsupported
    }
}

#[cfg(any(target_os = "windows", target_os = "macos", target_os = "linux"))]
fn absolute_document_path(path: &std::path::Path) -> Result<std::path::PathBuf, SystemError> {
    if path.as_os_str().is_empty() {
        return Err(SystemError::new("a recent document path is not empty"));
    }
    if path.is_absolute() {
        Ok(path.to_path_buf())
    } else {
        let current = std::env::current_dir().map_err(|error| {
            SystemError::new(format!("the current directory is unavailable: {error}"))
        })?;
        Ok(current.join(path))
    }
}

#[cfg(target_os = "windows")]
mod windows {
    use super::{TaskbarOperation, TaskbarResult, absolute_document_path};
    use crate::system::{SystemError, TaskbarBadge, TaskbarProgress};
    use std::collections::HashMap;
    use std::ffi::c_void;
    use std::os::windows::ffi::OsStrExt;
    use std::path::Path;
    use std::sync::{LazyLock, Mutex};
    use windows::Win32::Foundation::{COLORREF, HWND, RECT, RPC_E_CHANGED_MODE};
    use windows::Win32::Graphics::Gdi::{
        BI_RGB, BITMAPINFO, BITMAPINFOHEADER, CreateBitmap, CreateCompatibleDC, CreateDIBSection,
        CreateFontW, DEFAULT_CHARSET, DIB_RGB_COLORS, DT_CENTER, DT_SINGLELINE, DT_VCENTER,
        DeleteDC, DeleteObject, DrawTextW, FW_BOLD, GetDC, HGDIOBJ, ReleaseDC, SelectObject,
        SetBkMode, SetTextColor, TRANSPARENT,
    };
    use windows::Win32::System::Com::{
        CLSCTX_INPROC_SERVER, COINIT_APARTMENTTHREADED, CoCreateInstance, CoInitializeEx,
        CoUninitialize,
    };
    use windows::Win32::UI::Shell::{
        ITaskbarList3, TBPF_ERROR, TBPF_INDETERMINATE, TBPF_NOPROGRESS, TBPF_NORMAL, TBPF_PAUSED,
    };
    use windows::Win32::UI::WindowsAndMessaging::{
        CreateIconIndirect, DestroyIcon, HICON, ICONINFO,
    };
    use windows::core::{GUID, HSTRING, PCWSTR, w};
    use winit::raw_window_handle::{HasWindowHandle, RawWindowHandle};
    use winit::window::Window;

    const CLSID_TASKBAR_LIST: GUID = GUID::from_u128(0x56fdf344_fd6d_11d0_958a_006097c9a090);
    static OVERLAY_ICONS: LazyLock<Mutex<HashMap<isize, isize>>> =
        LazyLock::new(|| Mutex::new(HashMap::new()));

    struct ComApartment;

    impl ComApartment {
        fn initialize() -> Result<Self, SystemError> {
            let result = unsafe { CoInitializeEx(None, COINIT_APARTMENTTHREADED) };
            if result.is_ok() || result == RPC_E_CHANGED_MODE {
                Ok(Self)
            } else {
                Err(SystemError::new(format!(
                    "the taskbar COM apartment cannot initialize: {result:?}"
                )))
            }
        }
    }

    impl Drop for ComApartment {
        fn drop(&mut self) {
            unsafe {
                CoUninitialize();
            }
        }
    }

    pub(super) fn apply(window: Option<&Window>, operation: &TaskbarOperation) -> TaskbarResult {
        match operation {
            TaskbarOperation::RecentDocument(path) => add_recent(path),
            TaskbarOperation::Progress(progress) => {
                let Some(window) = window else {
                    return TaskbarResult::Unsupported;
                };
                with_taskbar(window, |list, hwnd| set_progress(list, hwnd, *progress))
            }
            TaskbarOperation::Badge(badge) => {
                let Some(window) = window else {
                    return TaskbarResult::Unsupported;
                };
                with_taskbar(window, |list, hwnd| set_badge(list, hwnd, badge.as_ref()))
            }
        }
    }

    fn with_taskbar(
        window: &Window,
        action: impl FnOnce(&ITaskbarList3, HWND) -> windows::core::Result<()>,
    ) -> TaskbarResult {
        let handle = match window.window_handle() {
            Ok(handle) => handle.as_raw(),
            Err(error) => {
                return TaskbarResult::Failed(SystemError::new(format!(
                    "the window handle is unavailable: {error}"
                )));
            }
        };
        let RawWindowHandle::Win32(handle) = handle else {
            return TaskbarResult::Failed(SystemError::new(
                "the Windows window exposes no Win32 handle",
            ));
        };
        let hwnd = HWND(handle.hwnd.get() as *mut c_void);
        let _com = match ComApartment::initialize() {
            Ok(com) => com,
            Err(error) => return TaskbarResult::Failed(error),
        };
        let result = (|| -> windows::core::Result<()> {
            let list: ITaskbarList3 =
                unsafe { CoCreateInstance(&CLSID_TASKBAR_LIST, None, CLSCTX_INPROC_SERVER)? };
            unsafe {
                list.HrInit()?;
            }
            action(&list, hwnd)
        })();
        match result {
            Ok(()) => TaskbarResult::Applied,
            Err(error) => TaskbarResult::Failed(SystemError::new(error.to_string())),
        }
    }

    fn set_progress(
        list: &ITaskbarList3,
        hwnd: HWND,
        progress: TaskbarProgress,
    ) -> windows::core::Result<()> {
        progress.validate();
        unsafe {
            match progress {
                TaskbarProgress::None => list.SetProgressState(hwnd, TBPF_NOPROGRESS)?,
                TaskbarProgress::Indeterminate => {
                    list.SetProgressState(hwnd, TBPF_INDETERMINATE)?;
                }
                TaskbarProgress::Normal(fraction) => {
                    list.SetProgressState(hwnd, TBPF_NORMAL)?;
                    let value = u64::from((fraction * 10_000.0).round() as u32);
                    list.SetProgressValue(hwnd, value, 10_000)?;
                }
                TaskbarProgress::Paused(fraction) => {
                    list.SetProgressState(hwnd, TBPF_PAUSED)?;
                    let value = u64::from((fraction * 10_000.0).round() as u32);
                    list.SetProgressValue(hwnd, value, 10_000)?;
                }
                TaskbarProgress::Error(fraction) => {
                    list.SetProgressState(hwnd, TBPF_ERROR)?;
                    let value = u64::from((fraction * 10_000.0).round() as u32);
                    list.SetProgressValue(hwnd, value, 10_000)?;
                }
            }
        }
        Ok(())
    }

    fn set_badge(
        list: &ITaskbarList3,
        hwnd: HWND,
        badge: Option<&TaskbarBadge>,
    ) -> windows::core::Result<()> {
        let key = hwnd.0 as isize;
        let previous = OVERLAY_ICONS
            .lock()
            .expect("the overlay icon table is not poisoned")
            .remove(&key);
        if let Some(badge) = badge {
            let label = badge.label();
            let icon = create_badge_icon(&label)?;
            let description = HSTRING::from(&label);
            unsafe {
                list.SetOverlayIcon(hwnd, icon, &description)?;
            }
            OVERLAY_ICONS
                .lock()
                .expect("the overlay icon table is not poisoned")
                .insert(key, icon.0 as isize);
        } else {
            unsafe {
                list.SetOverlayIcon(hwnd, HICON::default(), PCWSTR::null())?;
            }
        }
        if let Some(previous) = previous {
            unsafe {
                let _ = DestroyIcon(HICON(previous as *mut c_void));
            }
        }
        Ok(())
    }

    fn create_badge_icon(label: &str) -> windows::core::Result<HICON> {
        const SIZE: i32 = 32;
        let info = BITMAPINFO {
            bmiHeader: BITMAPINFOHEADER {
                biSize: std::mem::size_of::<BITMAPINFOHEADER>() as u32,
                biWidth: SIZE,
                biHeight: -SIZE,
                biPlanes: 1,
                biBitCount: 32,
                biCompression: BI_RGB.0,
                ..Default::default()
            },
            ..Default::default()
        };
        let screen = unsafe { GetDC(None) };
        let mut bits: *mut c_void = std::ptr::null_mut();
        let bitmap =
            unsafe { CreateDIBSection(Some(screen), &info, DIB_RGB_COLORS, &mut bits, None, 0)? };
        let mut alpha = vec![0u8; (SIZE * SIZE) as usize];
        let pixels = bits.cast::<u8>();
        for y in 0..SIZE {
            for x in 0..SIZE {
                let distance = ((x as f32 - 15.5).powi(2) + (y as f32 - 15.5).powi(2)).sqrt();
                let coverage = (16.0 - distance).clamp(0.0, 1.0);
                let index = ((y * SIZE + x) * 4) as usize;
                let alpha_byte = (coverage * 255.0).round() as u8;
                alpha[(y * SIZE + x) as usize] = alpha_byte;
                unsafe {
                    *pixels.add(index) = 48;
                    *pixels.add(index + 1) = 48;
                    *pixels.add(index + 2) = 224;
                    *pixels.add(index + 3) = alpha_byte;
                }
            }
        }
        let memory = unsafe { CreateCompatibleDC(Some(screen)) };
        let old = unsafe { SelectObject(memory, HGDIOBJ(bitmap.0)) };
        let text: String = label.chars().take(4).collect();
        let mut wide: Vec<u16> = text.encode_utf16().collect();
        let font = unsafe {
            CreateFontW(
                -18,
                0,
                0,
                0,
                FW_BOLD.0 as i32,
                0,
                0,
                0,
                DEFAULT_CHARSET,
                windows::Win32::Graphics::Gdi::FONT_OUTPUT_PRECISION(0),
                windows::Win32::Graphics::Gdi::FONT_CLIP_PRECISION(0),
                windows::Win32::Graphics::Gdi::FONT_QUALITY(0),
                0,
                w!("Segoe UI"),
            )
        };
        let old_font = unsafe { SelectObject(memory, HGDIOBJ(font.0)) };
        unsafe {
            SetBkMode(memory, TRANSPARENT);
            SetTextColor(memory, COLORREF(0x00FFFFFF));
        }
        let mut rect = RECT {
            left: 0,
            top: 0,
            right: SIZE,
            bottom: SIZE,
        };
        unsafe {
            DrawTextW(
                memory,
                &mut wide,
                &mut rect,
                DT_CENTER | DT_VCENTER | DT_SINGLELINE,
            );
            for (index, value) in alpha.iter().enumerate() {
                *pixels.add(index * 4 + 3) = *value;
            }
            SelectObject(memory, old_font);
            let _ = DeleteObject(HGDIOBJ(font.0));
            SelectObject(memory, old);
            let _ = DeleteDC(memory);
            ReleaseDC(None, screen);
        }
        let mask = unsafe { CreateBitmap(SIZE, SIZE, 1, 1, None) };
        let icon_info = ICONINFO {
            fIcon: windows::core::BOOL(1),
            xHotspot: 0,
            yHotspot: 0,
            hbmMask: mask,
            hbmColor: bitmap,
        };
        let icon = unsafe { CreateIconIndirect(&icon_info) };
        unsafe {
            let _ = DeleteObject(HGDIOBJ(mask.0));
            let _ = DeleteObject(HGDIOBJ(bitmap.0));
        }
        icon
    }

    fn add_recent(path: &Path) -> TaskbarResult {
        let absolute = match absolute_document_path(path) {
            Ok(path) => path,
            Err(error) => return TaskbarResult::Failed(error),
        };
        let mut wide: Vec<u16> = absolute
            .as_os_str()
            .encode_wide()
            .chain(std::iter::once(0))
            .collect();
        unsafe {
            windows_sys::Win32::UI::Shell::SHAddToRecentDocs(
                windows_sys::Win32::UI::Shell::SHARD_PATHW as u32,
                wide.as_mut_ptr().cast::<c_void>(),
            );
        }
        TaskbarResult::Applied
    }
}

#[cfg(target_os = "macos")]
mod macos {
    use super::{TaskbarOperation, TaskbarResult, absolute_document_path};
    use crate::system::{SystemError, TaskbarBadge, TaskbarProgress};
    use objc2::rc::autoreleasepool;
    use objc2::{MainThreadMarker, MainThreadOnly};
    use objc2_app_kit::{
        NSApplication, NSDocumentController, NSProgressIndicator, NSProgressIndicatorStyle,
    };
    use objc2_foundation::{NSPoint, NSRect, NSSize, NSString, NSURL};

    pub(super) fn apply(operation: &TaskbarOperation) -> TaskbarResult {
        let Some(mtm) = MainThreadMarker::new() else {
            return TaskbarResult::Failed(SystemError::new(
                "taskbar operations run on the main thread",
            ));
        };
        autoreleasepool(|_| match operation {
            TaskbarOperation::Progress(progress) => set_progress(mtm, *progress),
            TaskbarOperation::Badge(badge) => set_badge(mtm, badge.as_ref()),
            TaskbarOperation::RecentDocument(path) => {
                let absolute = match absolute_document_path(path) {
                    Ok(path) => path,
                    Err(error) => return TaskbarResult::Failed(error),
                };
                let Some(text) = absolute.to_str() else {
                    return TaskbarResult::Failed(SystemError::new(
                        "the recent document path is valid UTF-8",
                    ));
                };
                let url = NSURL::fileURLWithPath(&NSString::from_str(text));
                NSDocumentController::sharedDocumentController(mtm).noteNewRecentDocumentURL(&url);
                TaskbarResult::Applied
            }
        })
    }

    fn set_progress(mtm: MainThreadMarker, progress: TaskbarProgress) -> TaskbarResult {
        progress.validate();
        let dock = NSApplication::sharedApplication(mtm).dockTile();
        if progress == TaskbarProgress::None {
            dock.setContentView(None);
            dock.display();
            return TaskbarResult::Applied;
        }
        let size = dock.size();
        let width = (size.width * 0.7).max(48.0);
        let indicator = NSProgressIndicator::initWithFrame(
            NSProgressIndicator::alloc(mtm),
            NSRect::new(
                NSPoint::new((size.width - width) * 0.5, size.height * 0.12),
                NSSize::new(width, 14.0),
            ),
        );
        indicator.setStyle(NSProgressIndicatorStyle::Bar);
        indicator.setMinValue(0.0);
        indicator.setMaxValue(1.0);
        match progress {
            TaskbarProgress::None => unreachable!(),
            TaskbarProgress::Indeterminate => {
                indicator.setIndeterminate(true);
                unsafe {
                    indicator.startAnimation(None);
                }
            }
            TaskbarProgress::Normal(fraction) => {
                indicator.setIndeterminate(false);
                indicator.setDoubleValue(f64::from(fraction));
            }
            TaskbarProgress::Paused(fraction) | TaskbarProgress::Error(fraction) => {
                indicator.setIndeterminate(false);
                indicator.setDoubleValue(f64::from(fraction));
            }
        }
        indicator.sizeToFit();
        dock.setContentView(Some(&indicator));
        dock.display();
        TaskbarResult::Applied
    }

    fn set_badge(mtm: MainThreadMarker, badge: Option<&TaskbarBadge>) -> TaskbarResult {
        let dock = NSApplication::sharedApplication(mtm).dockTile();
        match badge {
            None => {
                dock.setBadgeLabel(None);
                dock.setShowsApplicationBadge(false);
            }
            Some(badge) => {
                let label = NSString::from_str(&badge.label());
                dock.setBadgeLabel(Some(&label));
                dock.setShowsApplicationBadge(true);
            }
        }
        dock.display();
        TaskbarResult::Applied
    }
}

#[cfg(target_os = "linux")]
mod linux {
    use super::{TaskbarOperation, TaskbarResult, absolute_document_path};
    use crate::system::SystemError;
    use std::path::PathBuf;

    pub(super) fn apply(operation: &TaskbarOperation) -> TaskbarResult {
        match operation {
            TaskbarOperation::Progress(_) | TaskbarOperation::Badge(_) => {
                TaskbarResult::Unsupported
            }
            TaskbarOperation::RecentDocument(path) => add_recent(path),
        }
    }

    fn recent_data_home() -> Option<PathBuf> {
        if let Some(value) = std::env::var_os("XDG_DATA_HOME")
            && !value.is_empty()
        {
            return Some(PathBuf::from(value));
        }
        let home = std::env::var_os("HOME")?;
        if home.is_empty() {
            return None;
        }
        Some(PathBuf::from(home).join(".local").join("share"))
    }

    fn add_recent(path: &std::path::Path) -> TaskbarResult {
        let absolute = match absolute_document_path(path) {
            Ok(path) => path,
            Err(error) => return TaskbarResult::Failed(error),
        };
        let Ok(url) = url::Url::from_file_path(&absolute) else {
            return TaskbarResult::Failed(SystemError::new(format!(
                "the recent document path {} cannot be represented as a file URL",
                absolute.display()
            )));
        };
        let Some(data_home) = recent_data_home() else {
            return TaskbarResult::Failed(SystemError::new(
                "the XDG data directory is unavailable",
            ));
        };
        let file = data_home.join("recently-used.xbel");
        let existing = match std::fs::read_to_string(&file) {
            Ok(text) => Some(text),
            Err(error) if error.kind() == std::io::ErrorKind::NotFound => None,
            Err(error) => {
                return TaskbarResult::Failed(SystemError::new(format!(
                    "the recent documents file {} cannot be read: {error}",
                    file.display()
                )));
            }
        };
        let updated = upsert_bookmark(
            existing.as_deref(),
            url.as_str(),
            &timestamp_now(),
            &executable_uri(),
        );
        if let Some(parent) = file.parent()
            && let Err(error) = std::fs::create_dir_all(parent)
        {
            return TaskbarResult::Failed(SystemError::new(format!(
                "the recent documents directory {} cannot be created: {error}",
                parent.display()
            )));
        }
        if let Err(error) = std::fs::write(&file, updated) {
            return TaskbarResult::Failed(SystemError::new(format!(
                "the recent documents file {} cannot be written: {error}",
                file.display()
            )));
        }
        TaskbarResult::Applied
    }

    fn executable_uri() -> String {
        std::env::current_exe()
            .ok()
            .and_then(|path| url::Url::from_file_path(path).ok())
            .map(|url| url.to_string())
            .unwrap_or_else(|| "spes".to_string())
    }

    fn timestamp_now() -> String {
        let seconds = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .expect("the system clock is after the Unix epoch")
            .as_secs() as i64;
        let days = seconds.div_euclid(86_400);
        let time = seconds.rem_euclid(86_400);
        let (year, month, day) = civil_from_days(days);
        let hour = time / 3_600;
        let minute = (time % 3_600) / 60;
        let second = time % 60;
        format!("{year:04}-{month:02}-{day:02}T{hour:02}:{minute:02}:{second:02}Z")
    }

    fn civil_from_days(days: i64) -> (i64, i64, i64) {
        let z = days + 719_468;
        let era = if z >= 0 { z } else { z - 146_096 } / 146_097;
        let day_of_era = z - era * 146_097;
        let year_of_era =
            (day_of_era - day_of_era / 1_460 + day_of_era / 36_524 - day_of_era / 146_096) / 365;
        let year = year_of_era + era * 400;
        let day_of_year = day_of_era - (365 * year_of_era + year_of_era / 4 - year_of_era / 100);
        let month_prime = (5 * day_of_year + 2) / 153;
        let day = day_of_year - (153 * month_prime + 2) / 5 + 1;
        let month = month_prime + if month_prime < 10 { 3 } else { -9 };
        (year + i64::from(month <= 2), month, day)
    }

    pub(super) fn upsert_bookmark(
        existing: Option<&str>,
        uri: &str,
        timestamp: &str,
        executable: &str,
    ) -> String {
        let entry = bookmark_entry(uri, timestamp, executable);
        let Some(existing) = existing else {
            return format!(
                "<?xml version=\"1.0\" encoding=\"UTF-8\"?>\n<xbel version=\"1.0\" xmlns:bookmark=\"http://www.freedesktop.org/standards/desktop-bookmarks\" xmlns:mime=\"http://www.freedesktop.org/standards/shared-mime-info\">\n{entry}</xbel>\n"
            );
        };
        let needle = format!("href=\"{}\"", xml_escape(uri));
        let mut output = existing.to_string();
        let mut search_from = 0usize;
        while let Some(relative) = output[search_from..].find("<bookmark ") {
            let start = search_from + relative;
            let tag_end = output[start..]
                .find('>')
                .map(|offset| start + offset + 1)
                .unwrap_or(output.len());
            let close = output[tag_end..]
                .find("</bookmark>")
                .map(|offset| tag_end + offset + "</bookmark>".len());
            let Some(close) = close else {
                break;
            };
            let block = &output[start..close];
            if block.contains(&needle) {
                output.replace_range(start..close, "");
                search_from = start;
            } else {
                search_from = close;
            }
        }
        if let Some(index) = output.rfind("</xbel>") {
            output.replace_range(index..index, &entry);
            output
        } else {
            format!(
                "<?xml version=\"1.0\" encoding=\"UTF-8\"?>\n<xbel version=\"1.0\" xmlns:bookmark=\"http://www.freedesktop.org/standards/desktop-bookmarks\" xmlns:mime=\"http://www.freedesktop.org/standards/shared-mime-info\">\n{entry}</xbel>\n"
            )
        }
    }

    fn bookmark_entry(uri: &str, timestamp: &str, executable: &str) -> String {
        let uri = xml_escape(uri);
        let executable = xml_escape(executable);
        format!(
            "  <bookmark href=\"{uri}\" added=\"{timestamp}\" modified=\"{timestamp}\" visited=\"{timestamp}\">\n    <info>\n      <metadata owner=\"http://freedesktop.org\">\n        <bookmark:applications>\n          <bookmark:application name=\"Spes\" exec=\"{executable}\" count=\"1\" modified=\"{timestamp}\"/>\n        </bookmark:applications>\n      </metadata>\n    </info>\n  </bookmark>\n"
        )
    }

    fn xml_escape(text: &str) -> String {
        text.replace('&', "&amp;")
            .replace('<', "&lt;")
            .replace('>', "&gt;")
            .replace('"', "&quot;")
            .replace('\'', "&apos;")
    }

    #[cfg(test)]
    mod tests {
        use super::upsert_bookmark;

        #[test]
        fn recent_bookmarks_are_replaced_and_inserted() {
            let first = upsert_bookmark(None, "file:///a%20b.txt", "2026-01-01T00:00:00Z", "spes");
            assert!(first.contains("href=\"file:///a%20b.txt\""));
            assert!(first.contains("</xbel>"));
            let second = upsert_bookmark(
                Some(&first),
                "file:///a%20b.txt",
                "2026-01-02T00:00:00Z",
                "spes",
            );
            assert_eq!(second.matches("<bookmark href=").count(), 1);
            assert!(second.contains("2026-01-02T00:00:00Z"));
            let third = upsert_bookmark(
                Some(&second),
                "file:///c.txt",
                "2026-01-03T00:00:00Z",
                "spes",
            );
            assert_eq!(third.matches("<bookmark href=").count(), 2);
            assert!(third.contains("file:///a%20b.txt"));
            assert!(third.contains("file:///c.txt"));
            assert_eq!(third.matches("</xbel>").count(), 1);
        }
    }
}

#[cfg(all(test, not(target_os = "linux")))]
mod tests {
    use crate::system::{TaskbarBadge, TaskbarProgress};

    #[test]
    fn taskbar_badge_and_progress_validate() {
        assert_eq!(TaskbarBadge::count(3).label(), "3");
        assert_eq!(TaskbarBadge::text("new").label(), "new");
        let progress = TaskbarProgress::Normal(0.5);
        progress.validate();
        assert_eq!(progress.fraction(), Some(0.5));
        assert_eq!(TaskbarProgress::Indeterminate.fraction(), None);
    }

    #[test]
    #[should_panic]
    fn taskbar_progress_rejects_out_of_range_fraction() {
        TaskbarProgress::Normal(1.5).validate();
    }
}
