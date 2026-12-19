use crate::system::{
    NotificationOptions, NotificationResult, SystemError, SystemEvent, SystemRequestId,
};
use crate::{RuntimeEvent, ViewId};
#[cfg(not(target_os = "macos"))]
use notify_rust::{CloseReason, Notification, NotificationResponse, Timeout};
use std::path::PathBuf;
use winit::event_loop::EventLoopProxy;

#[cfg(not(target_os = "macos"))]
fn response_result(response: &NotificationResponse) -> NotificationResult {
    match response {
        NotificationResponse::Default | NotificationResponse::Reply(_) => {
            NotificationResult::Activated { action: None }
        }
        NotificationResponse::Action(action) => NotificationResult::Activated {
            action: Some(action.clone()),
        },
        NotificationResponse::Closed(CloseReason::CloseAction) => NotificationResult::Cancelled,
        NotificationResponse::Closed(_) => NotificationResult::Dismissed,
    }
}

struct TemporaryIcon {
    path: PathBuf,
}

impl TemporaryIcon {
    fn create(
        request: SystemRequestId,
        options: &NotificationOptions,
    ) -> Result<Option<Self>, SystemError> {
        let Some(icon) = options.icon() else {
            return Ok(None);
        };
        let path = std::env::temp_dir().join(format!(
            "spes-notification-{}-{}.png",
            std::process::id(),
            request.raw()
        ));
        image::save_buffer_with_format(
            &path,
            icon.pixels(),
            icon.width(),
            icon.height(),
            image::ColorType::Rgba8,
            image::ImageFormat::Png,
        )
        .map_err(|error| {
            SystemError::new(format!(
                "the notification icon {} cannot be encoded: {error}",
                path.display()
            ))
        })?;
        Ok(Some(Self { path }))
    }

    fn path_text(&self) -> String {
        self.path.to_string_lossy().into_owned()
    }
}

impl Drop for TemporaryIcon {
    fn drop(&mut self) {
        let _ = std::fs::remove_file(&self.path);
    }
}

#[cfg(target_os = "windows")]
struct ComGuard;

#[cfg(target_os = "windows")]
impl ComGuard {
    fn initialize() -> Self {
        use windows::Win32::Foundation::RPC_E_CHANGED_MODE;
        use windows::Win32::System::Com::{COINIT_MULTITHREADED, CoInitializeEx};
        let result = unsafe { CoInitializeEx(None, COINIT_MULTITHREADED) };
        assert!(
            result.is_ok() || result == RPC_E_CHANGED_MODE,
            "the notification worker initializes COM: {result:?}"
        );
        Self
    }
}

#[cfg(target_os = "windows")]
impl Drop for ComGuard {
    fn drop(&mut self) {
        unsafe {
            windows::Win32::System::Com::CoUninitialize();
        }
    }
}

#[cfg(all(not(target_os = "windows"), not(target_os = "macos")))]
struct ComGuard;

#[cfg(all(not(target_os = "windows"), not(target_os = "macos")))]
impl ComGuard {
    fn initialize() -> Self {
        Self
    }
}

#[cfg(target_os = "macos")]
fn run(request: SystemRequestId, options: &NotificationOptions) -> NotificationResult {
    let icon = match TemporaryIcon::create(request, options) {
        Ok(icon) => icon,
        Err(error) => return NotificationResult::Failed(error),
    };
    let mut notification = mac_usernotifications::Notification::new()
        .title(options.title())
        .message(options.body());
    if let Some(icon) = &icon {
        notification = notification.image_path(icon.path_text());
    }
    for action in options.actions() {
        notification = notification.action(mac_usernotifications::Action::button(
            action.id(),
            action.label(),
        ));
    }
    match mac_usernotifications::blocking::request_auth() {
        Ok(true) => {}
        Ok(false) => {
            return NotificationResult::Failed(SystemError::new(
                "the user denied notification permission",
            ));
        }
        Err(error) => return NotificationResult::Failed(SystemError::new(error.to_string())),
    }
    let handle = match notification.send_blocking() {
        Ok(handle) => handle,
        Err(error) => return NotificationResult::Failed(SystemError::new(error.to_string())),
    };
    let response = match mac_usernotifications::block_on_current(handle.response()) {
        Ok(Ok(response)) => response,
        Ok(Err(error)) => return NotificationResult::Failed(SystemError::new(error.to_string())),
        Err(error) => return NotificationResult::Failed(SystemError::new(error.to_string())),
    };
    if response.is_timed_out() || response.is_dismiss_action() || response.close_reason.is_some() {
        NotificationResult::Dismissed
    } else if response.is_default_action() {
        NotificationResult::Activated { action: None }
    } else {
        NotificationResult::Activated {
            action: Some(response.action_identifier.clone()),
        }
    }
}

#[cfg(not(target_os = "macos"))]
fn run(request: SystemRequestId, options: &NotificationOptions) -> NotificationResult {
    let _com = ComGuard::initialize();
    let icon = match TemporaryIcon::create(request, options) {
        Ok(icon) => icon,
        Err(error) => return NotificationResult::Failed(error),
    };
    let mut notification = Notification::new();
    notification
        .appname("Spes")
        .summary(options.title())
        .body(options.body())
        .timeout(Timeout::Default);
    if let Some(icon) = &icon {
        let path = icon.path_text();
        notification.image_path(&path);
    }
    for action in options.actions() {
        notification.action(action.id(), action.label());
    }
    let handle = match notification.show() {
        Ok(handle) => handle,
        Err(error) => return NotificationResult::Failed(SystemError::new(error.to_string())),
    };
    let mut outcome = None;
    if let Err(error) = handle.wait_for_response(|response: &NotificationResponse| {
        outcome = Some(response_result(response));
    }) {
        return NotificationResult::Failed(SystemError::new(error.to_string()));
    }
    outcome.unwrap_or(NotificationResult::Dismissed)
}

pub(crate) fn show(
    request: SystemRequestId,
    view: ViewId,
    options: NotificationOptions,
    proxy: EventLoopProxy<RuntimeEvent>,
) {
    if !crate::desktop_capabilities().notifications {
        if proxy
            .send_event(RuntimeEvent::System(SystemEvent::Notification {
                request,
                view,
                result: NotificationResult::Unsupported,
            }))
            .is_err()
        {
            panic!("the event loop accepts notification results");
        }
        return;
    }
    std::thread::Builder::new()
        .name("spes-notification".to_string())
        .spawn(move || {
            let result = run(request, &options);
            if proxy
                .send_event(RuntimeEvent::System(SystemEvent::Notification {
                    request,
                    view,
                    result,
                }))
                .is_err()
            {
                panic!("the event loop accepts notification results");
            }
        })
        .expect("the notification worker starts");
}

#[cfg(all(test, not(target_os = "macos")))]
mod tests {
    use super::*;

    #[test]
    fn notification_responses_map_to_results() {
        assert_eq!(
            response_result(&NotificationResponse::Default),
            NotificationResult::Activated { action: None }
        );
        assert_eq!(
            response_result(&NotificationResponse::Action("open".to_string())),
            NotificationResult::Activated {
                action: Some("open".to_string())
            }
        );
        assert_eq!(
            response_result(&NotificationResponse::Closed(CloseReason::Expired)),
            NotificationResult::Dismissed
        );
        assert_eq!(
            response_result(&NotificationResponse::Closed(CloseReason::Dismissed)),
            NotificationResult::Dismissed
        );
        assert_eq!(
            response_result(&NotificationResponse::Closed(CloseReason::CloseAction)),
            NotificationResult::Cancelled
        );
    }
}
