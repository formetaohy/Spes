pub fn system_reduce_motion() -> bool {
    imp::reduce_motion()
}

#[cfg(target_os = "windows")]
mod imp {
    use windows_sys::Win32::UI::WindowsAndMessaging::{
        SPI_GETCLIENTAREAANIMATION, SystemParametersInfoW,
    };

    pub fn reduce_motion() -> bool {
        let mut enabled: i32 = 0;
        let result = unsafe {
            SystemParametersInfoW(SPI_GETCLIENTAREAANIMATION, 0, (&raw mut enabled).cast(), 0)
        };
        assert!(result != 0, "the system animation preference is readable");
        enabled == 0
    }
}

#[cfg(target_os = "macos")]
mod imp {
    use objc2_app_kit::NSWorkspace;

    pub fn reduce_motion() -> bool {
        NSWorkspace::sharedWorkspace().accessibilityDisplayShouldReduceMotion()
    }
}

#[cfg(target_os = "linux")]
mod imp {
    use std::process::Command;

    pub fn reduce_motion() -> bool {
        let Ok(output) = Command::new("gsettings")
            .args(["get", "org.gnome.desktop.interface", "enable-animations"])
            .output()
        else {
            return false;
        };
        output.status.success() && String::from_utf8_lossy(&output.stdout).trim() == "false"
    }
}

#[cfg(not(any(target_os = "windows", target_os = "macos", target_os = "linux")))]
mod imp {
    pub fn reduce_motion() -> bool {
        false
    }
}
