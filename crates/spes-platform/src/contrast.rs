pub fn system_high_contrast() -> bool {
    imp::high_contrast()
}

#[cfg(target_os = "windows")]
mod imp {
    use core::mem::size_of;
    use windows_sys::Win32::UI::Accessibility::{HCF_HIGHCONTRASTON, HIGHCONTRASTW};
    use windows_sys::Win32::UI::WindowsAndMessaging::{SPI_GETHIGHCONTRAST, SystemParametersInfoW};

    pub fn high_contrast() -> bool {
        let mut info = HIGHCONTRASTW {
            cbSize: size_of::<HIGHCONTRASTW>() as u32,
            dwFlags: 0,
            lpszDefaultScheme: core::ptr::null_mut(),
        };
        let result = unsafe {
            SystemParametersInfoW(
                SPI_GETHIGHCONTRAST,
                size_of::<HIGHCONTRASTW>() as u32,
                (&raw mut info).cast(),
                0,
            )
        };
        assert!(
            result != 0,
            "the system high contrast preference is readable"
        );
        info.dwFlags & HCF_HIGHCONTRASTON != 0
    }
}

#[cfg(target_os = "macos")]
mod imp {
    use objc2_app_kit::NSWorkspace;

    pub fn high_contrast() -> bool {
        NSWorkspace::sharedWorkspace().accessibilityDisplayShouldIncreaseContrast()
    }
}

#[cfg(target_os = "linux")]
mod imp {
    use std::process::Command;

    pub fn high_contrast() -> bool {
        let Ok(output) = Command::new("gsettings")
            .args(["get", "org.gnome.desktop.a11y.interface", "high-contrast"])
            .output()
        else {
            return false;
        };
        output.status.success() && String::from_utf8_lossy(&output.stdout).trim() == "true"
    }
}

#[cfg(not(any(target_os = "windows", target_os = "macos", target_os = "linux")))]
mod imp {
    pub fn high_contrast() -> bool {
        false
    }
}
