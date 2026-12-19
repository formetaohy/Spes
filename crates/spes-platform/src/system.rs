use crate::{RuntimeEvent, ViewId};
use spes_image::ImageData;
use std::error::Error;
use std::fmt::{self, Display, Formatter};
use std::path::PathBuf;
use std::sync::Arc;
use winit::event_loop::EventLoopProxy;
use winit::window::Window;

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub struct SystemRequestId(u64);

impl SystemRequestId {
    pub fn raw(self) -> u64 {
        self.0
    }

    pub(crate) fn from_raw(raw: u64) -> Self {
        Self(raw)
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum FileDialogKind {
    OpenFile,
    OpenFiles,
    SaveFile,
    PickFolder,
    PickFolders,
}

impl FileDialogKind {
    fn supports_filters(self) -> bool {
        matches!(self, Self::OpenFile | Self::OpenFiles | Self::SaveFile)
    }

    fn supports_create_directories(self) -> bool {
        matches!(self, Self::SaveFile | Self::PickFolder | Self::PickFolders)
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct FileDialogFilter {
    name: String,
    extensions: Vec<String>,
}

impl FileDialogFilter {
    pub fn new(
        name: impl Into<String>,
        extensions: impl IntoIterator<Item = impl Into<String>>,
    ) -> Self {
        let name = name.into();
        assert!(!name.is_empty(), "a file dialog filter names its type");
        let extensions: Vec<String> = extensions.into_iter().map(Into::into).collect();
        assert!(
            !extensions.is_empty(),
            "a file dialog filter lists at least one extension"
        );
        for extension in &extensions {
            assert!(
                !extension.is_empty()
                    && extension
                        .chars()
                        .all(|character| character.is_ascii_alphanumeric()),
                "a file dialog extension is non-empty ASCII alphanumeric: {extension:?}"
            );
        }
        Self { name, extensions }
    }

    pub fn name(&self) -> &str {
        &self.name
    }

    pub fn extensions(&self) -> &[String] {
        &self.extensions
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct FileDialogOptions {
    kind: FileDialogKind,
    title: Option<String>,
    directory: Option<PathBuf>,
    file_name: Option<String>,
    filters: Vec<FileDialogFilter>,
    can_create_directories: bool,
}

impl FileDialogOptions {
    fn of_kind(kind: FileDialogKind) -> Self {
        Self {
            kind,
            title: None,
            directory: None,
            file_name: None,
            filters: Vec::new(),
            can_create_directories: kind.supports_create_directories(),
        }
    }

    pub fn open_file() -> Self {
        Self::of_kind(FileDialogKind::OpenFile)
    }

    pub fn open_files() -> Self {
        Self::of_kind(FileDialogKind::OpenFiles)
    }

    pub fn save_file() -> Self {
        Self::of_kind(FileDialogKind::SaveFile)
    }

    pub fn pick_folder() -> Self {
        Self::of_kind(FileDialogKind::PickFolder)
    }

    pub fn pick_folders() -> Self {
        Self::of_kind(FileDialogKind::PickFolders)
    }

    pub fn with_title(mut self, title: impl Into<String>) -> Self {
        let title = title.into();
        assert!(!title.is_empty(), "a file dialog title is not empty");
        self.title = Some(title);
        self
    }

    pub fn with_directory(mut self, directory: impl Into<PathBuf>) -> Self {
        let directory = directory.into();
        assert!(
            !directory.as_os_str().is_empty(),
            "a file dialog directory is not empty"
        );
        self.directory = Some(directory);
        self
    }

    pub fn with_file_name(mut self, file_name: impl Into<String>) -> Self {
        assert!(
            self.kind == FileDialogKind::SaveFile,
            "only a save dialog sets an initial file name"
        );
        let file_name = file_name.into();
        assert!(!file_name.is_empty(), "a suggested file name is not empty");
        self.file_name = Some(file_name);
        self
    }

    pub fn with_filter(mut self, filter: FileDialogFilter) -> Self {
        assert!(
            self.kind.supports_filters(),
            "a folder dialog has no file type filters"
        );
        self.filters.push(filter);
        self
    }

    pub fn with_can_create_directories(mut self, can_create_directories: bool) -> Self {
        assert!(
            self.kind.supports_create_directories(),
            "an open dialog does not create directories"
        );
        self.can_create_directories = can_create_directories;
        self
    }

    pub fn kind(&self) -> FileDialogKind {
        self.kind
    }

    pub fn title(&self) -> Option<&str> {
        self.title.as_deref()
    }

    pub fn directory(&self) -> Option<&PathBuf> {
        self.directory.as_ref()
    }

    pub fn file_name(&self) -> Option<&str> {
        self.file_name.as_deref()
    }

    pub fn filters(&self) -> &[FileDialogFilter] {
        &self.filters
    }

    pub fn can_create_directories(&self) -> bool {
        self.can_create_directories
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum FileDialogResult {
    Selected(Vec<PathBuf>),
    Cancelled,
}

impl FileDialogResult {
    pub fn is_cancelled(&self) -> bool {
        matches!(self, Self::Cancelled)
    }

    pub fn paths(&self) -> &[PathBuf] {
        match self {
            Self::Selected(paths) => paths,
            Self::Cancelled => &[],
        }
    }
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum MessageDialogLevel {
    #[default]
    Info,
    Warning,
    Error,
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum MessageDialogButtons {
    #[default]
    Ok,
    OkCancel,
    YesNo,
    YesNoCancel,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct MessageDialogOptions {
    title: Option<String>,
    description: String,
    level: MessageDialogLevel,
    buttons: MessageDialogButtons,
}

impl MessageDialogOptions {
    pub fn new(description: impl Into<String>) -> Self {
        let description = description.into();
        assert!(
            !description.is_empty(),
            "a message dialog has a non-empty description"
        );
        Self {
            title: None,
            description,
            level: MessageDialogLevel::default(),
            buttons: MessageDialogButtons::default(),
        }
    }

    pub fn with_title(mut self, title: impl Into<String>) -> Self {
        let title = title.into();
        assert!(!title.is_empty(), "a message dialog title is not empty");
        self.title = Some(title);
        self
    }

    pub fn with_level(mut self, level: MessageDialogLevel) -> Self {
        self.level = level;
        self
    }

    pub fn with_buttons(mut self, buttons: MessageDialogButtons) -> Self {
        self.buttons = buttons;
        self
    }

    pub fn title(&self) -> Option<&str> {
        self.title.as_deref()
    }

    pub fn description(&self) -> &str {
        &self.description
    }

    pub fn level(&self) -> MessageDialogLevel {
        self.level
    }

    pub fn buttons(&self) -> MessageDialogButtons {
        self.buttons
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum MessageDialogResult {
    Ok,
    Cancel,
    Yes,
    No,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct NotificationAction {
    id: String,
    label: String,
}

impl NotificationAction {
    pub fn new(id: impl Into<String>, label: impl Into<String>) -> Self {
        let id = id.into();
        let label = label.into();
        assert!(!id.is_empty(), "a notification action has a non-empty id");
        assert!(
            !label.is_empty(),
            "a notification action has a non-empty label"
        );
        Self { id, label }
    }

    pub fn id(&self) -> &str {
        &self.id
    }

    pub fn label(&self) -> &str {
        &self.label
    }
}

#[derive(Clone, Debug, PartialEq)]
pub struct NotificationOptions {
    title: String,
    body: String,
    icon: Option<ImageData>,
    actions: Vec<NotificationAction>,
}

impl NotificationOptions {
    pub fn new(title: impl Into<String>, body: impl Into<String>) -> Self {
        let title = title.into();
        assert!(!title.is_empty(), "a notification has a non-empty title");
        Self {
            title,
            body: body.into(),
            icon: None,
            actions: Vec::new(),
        }
    }

    pub fn with_icon(mut self, icon: ImageData) -> Self {
        self.icon = Some(icon);
        self
    }

    pub fn with_action(mut self, action: NotificationAction) -> Self {
        assert!(
            !self.actions.iter().any(|existing| existing.id == action.id),
            "notification action ids are unique"
        );
        self.actions.push(action);
        self
    }

    pub fn title(&self) -> &str {
        &self.title
    }

    pub fn body(&self) -> &str {
        &self.body
    }

    pub fn icon(&self) -> Option<&ImageData> {
        self.icon.as_ref()
    }

    pub fn actions(&self) -> &[NotificationAction] {
        &self.actions
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum NotificationResult {
    Activated { action: Option<String> },
    Dismissed,
    Cancelled,
    Unsupported,
    Failed(SystemError),
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub enum TaskbarProgress {
    None,
    Indeterminate,
    Normal(f32),
    Paused(f32),
    Error(f32),
}

impl TaskbarProgress {
    pub(crate) fn validate(self) {
        if let Self::Normal(value) | Self::Paused(value) | Self::Error(value) = self {
            assert!(
                value.is_finite() && (0.0..=1.0).contains(&value),
                "a taskbar progress fraction is finite and within 0..=1, found {value}"
            );
        }
    }

    pub fn fraction(self) -> Option<f32> {
        match self {
            Self::Normal(value) | Self::Paused(value) | Self::Error(value) => Some(value),
            Self::None | Self::Indeterminate => None,
        }
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum TaskbarBadge {
    Count(u32),
    Text(String),
}

impl TaskbarBadge {
    pub fn count(count: u32) -> Self {
        Self::Count(count)
    }

    pub fn text(text: impl Into<String>) -> Self {
        let text = text.into();
        assert!(!text.is_empty(), "a taskbar badge has non-empty text");
        Self::Text(text)
    }

    pub fn label(&self) -> String {
        match self {
            Self::Count(count) => count.to_string(),
            Self::Text(text) => text.clone(),
        }
    }
}

#[derive(Clone, Debug, PartialEq)]
pub enum TaskbarOperation {
    Progress(TaskbarProgress),
    Badge(Option<TaskbarBadge>),
    RecentDocument(PathBuf),
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum TaskbarResult {
    Applied,
    Unsupported,
    Failed(SystemError),
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct DesktopCapabilities {
    pub notifications: bool,
    pub notification_actions: bool,
    pub notification_icons: bool,
    pub taskbar_progress: bool,
    pub taskbar_badge: bool,
    pub recent_documents: bool,
}

pub fn desktop_capabilities() -> DesktopCapabilities {
    DesktopCapabilities {
        notifications: cfg!(any(
            target_os = "windows",
            target_os = "macos",
            target_os = "linux"
        )),
        notification_actions: cfg!(any(
            target_os = "windows",
            target_os = "macos",
            target_os = "linux"
        )),
        notification_icons: cfg!(any(
            target_os = "windows",
            target_os = "macos",
            target_os = "linux"
        )),
        taskbar_progress: cfg!(any(target_os = "windows", target_os = "macos")),
        taskbar_badge: cfg!(any(target_os = "windows", target_os = "macos")),
        recent_documents: cfg!(any(
            target_os = "windows",
            target_os = "macos",
            target_os = "linux"
        )),
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct SystemError {
    message: String,
}

impl SystemError {
    pub(crate) fn new(message: impl Into<String>) -> Self {
        Self {
            message: message.into(),
        }
    }

    pub fn message(&self) -> &str {
        &self.message
    }
}

impl Display for SystemError {
    fn fmt(&self, output: &mut Formatter<'_>) -> fmt::Result {
        output.write_str(&self.message)
    }
}

impl Error for SystemError {}

impl From<opener::OpenError> for SystemError {
    fn from(error: opener::OpenError) -> Self {
        Self::new(error.to_string())
    }
}

#[derive(Clone, Debug, PartialEq)]
pub enum SystemEvent {
    Dialog {
        request: SystemRequestId,
        view: ViewId,
        result: FileDialogResult,
    },
    OpenUrl {
        request: SystemRequestId,
        view: ViewId,
        result: Result<(), SystemError>,
    },
    OpenPath {
        request: SystemRequestId,
        view: ViewId,
        result: Result<(), SystemError>,
    },
    RevealPath {
        request: SystemRequestId,
        view: ViewId,
        result: Result<(), SystemError>,
    },
    MessageDialog {
        request: SystemRequestId,
        view: ViewId,
        result: MessageDialogResult,
    },
    Notification {
        request: SystemRequestId,
        view: ViewId,
        result: NotificationResult,
    },
    Taskbar {
        request: SystemRequestId,
        view: ViewId,
        operation: TaskbarOperation,
        result: TaskbarResult,
    },
}

impl SystemEvent {
    pub fn request(&self) -> SystemRequestId {
        match self {
            Self::Dialog { request, .. }
            | Self::OpenUrl { request, .. }
            | Self::OpenPath { request, .. }
            | Self::RevealPath { request, .. }
            | Self::MessageDialog { request, .. }
            | Self::Notification { request, .. }
            | Self::Taskbar { request, .. } => *request,
        }
    }

    pub fn view(&self) -> ViewId {
        match self {
            Self::Dialog { view, .. }
            | Self::OpenUrl { view, .. }
            | Self::OpenPath { view, .. }
            | Self::RevealPath { view, .. }
            | Self::MessageDialog { view, .. }
            | Self::Notification { view, .. }
            | Self::Taskbar { view, .. } => *view,
        }
    }
}

pub(crate) enum ExternalOperation {
    OpenUrl(String),
    OpenPath(PathBuf),
    RevealPath(PathBuf),
}

pub(crate) fn validate_url(url: &str) -> String {
    let parsed = url::Url::parse(url)
        .unwrap_or_else(|error| panic!("open_url receives an absolute URL: {error}"));
    assert!(
        !parsed.scheme().is_empty(),
        "an opened URL declares a scheme"
    );
    parsed.into()
}

fn build_dialog(window: Option<&Window>, options: &FileDialogOptions) -> rfd::FileDialog {
    let mut dialog = rfd::FileDialog::new();
    if let Some(window) = window {
        dialog = dialog.set_parent(window);
    }
    if let Some(title) = options.title() {
        dialog = dialog.set_title(title);
    }
    if let Some(directory) = options.directory() {
        dialog = dialog.set_directory(directory);
    }
    if let Some(file_name) = options.file_name() {
        dialog = dialog.set_file_name(file_name);
    }
    for filter in options.filters() {
        dialog = dialog.add_filter(filter.name(), filter.extensions());
    }
    dialog.set_can_create_directories(options.can_create_directories())
}

fn run_dialog(dialog: rfd::FileDialog, kind: FileDialogKind) -> FileDialogResult {
    let paths = match kind {
        FileDialogKind::OpenFile => dialog.pick_file().into_iter().collect::<Vec<_>>(),
        FileDialogKind::OpenFiles => dialog.pick_files().unwrap_or_default(),
        FileDialogKind::SaveFile => dialog.save_file().into_iter().collect::<Vec<_>>(),
        FileDialogKind::PickFolder => dialog.pick_folder().into_iter().collect::<Vec<_>>(),
        FileDialogKind::PickFolders => dialog.pick_folders().unwrap_or_default(),
    };
    if paths.is_empty() {
        FileDialogResult::Cancelled
    } else {
        FileDialogResult::Selected(paths)
    }
}

pub(crate) fn spawn_file_dialog(
    request: SystemRequestId,
    view: ViewId,
    options: FileDialogOptions,
    window: Option<Arc<Window>>,
    proxy: EventLoopProxy<RuntimeEvent>,
) {
    let dialog = build_dialog(window.as_deref(), &options);
    let kind = options.kind();
    std::thread::Builder::new()
        .name("spes-file-dialog".to_string())
        .spawn(move || {
            let _parent = window;
            let result = run_dialog(dialog, kind);
            if proxy
                .send_event(RuntimeEvent::System(SystemEvent::Dialog {
                    request,
                    view,
                    result,
                }))
                .is_err()
            {
                panic!("the event loop accepts file dialog results");
            }
        })
        .expect("the file dialog worker starts");
}

fn message_level(level: MessageDialogLevel) -> rfd::MessageLevel {
    match level {
        MessageDialogLevel::Info => rfd::MessageLevel::Info,
        MessageDialogLevel::Warning => rfd::MessageLevel::Warning,
        MessageDialogLevel::Error => rfd::MessageLevel::Error,
    }
}

fn message_buttons(buttons: MessageDialogButtons) -> rfd::MessageButtons {
    match buttons {
        MessageDialogButtons::Ok => rfd::MessageButtons::Ok,
        MessageDialogButtons::OkCancel => rfd::MessageButtons::OkCancel,
        MessageDialogButtons::YesNo => rfd::MessageButtons::YesNo,
        MessageDialogButtons::YesNoCancel => rfd::MessageButtons::YesNoCancel,
    }
}

fn build_message_dialog(
    window: Option<&Window>,
    options: &MessageDialogOptions,
) -> rfd::MessageDialog {
    let mut dialog = rfd::MessageDialog::new()
        .set_description(options.description())
        .set_level(message_level(options.level()))
        .set_buttons(message_buttons(options.buttons()));
    if let Some(title) = options.title() {
        dialog = dialog.set_title(title);
    }
    if let Some(window) = window {
        dialog = dialog.set_parent(window);
    }
    dialog
}

fn run_message_dialog(dialog: rfd::MessageDialog) -> MessageDialogResult {
    match dialog.show() {
        rfd::MessageDialogResult::Ok => MessageDialogResult::Ok,
        rfd::MessageDialogResult::Cancel => MessageDialogResult::Cancel,
        rfd::MessageDialogResult::Yes => MessageDialogResult::Yes,
        rfd::MessageDialogResult::No => MessageDialogResult::No,
        rfd::MessageDialogResult::Custom(label) => {
            panic!("standard message dialog buttons do not produce the custom result {label:?}")
        }
    }
}

pub(crate) fn spawn_message_dialog(
    request: SystemRequestId,
    view: ViewId,
    options: MessageDialogOptions,
    window: Option<Arc<Window>>,
    proxy: EventLoopProxy<RuntimeEvent>,
) {
    let dialog = build_message_dialog(window.as_deref(), &options);
    std::thread::Builder::new()
        .name("spes-message-dialog".to_string())
        .spawn(move || {
            let _parent = window;
            let result = run_message_dialog(dialog);
            if proxy
                .send_event(RuntimeEvent::System(SystemEvent::MessageDialog {
                    request,
                    view,
                    result,
                }))
                .is_err()
            {
                panic!("the event loop accepts message dialog results");
            }
        })
        .expect("the message dialog worker starts");
}

pub(crate) fn spawn_external(
    request: SystemRequestId,
    view: ViewId,
    operation: ExternalOperation,
    proxy: EventLoopProxy<RuntimeEvent>,
) {
    std::thread::Builder::new()
        .name("spes-external".to_string())
        .spawn(move || {
            let event = match operation {
                ExternalOperation::OpenUrl(url) => SystemEvent::OpenUrl {
                    request,
                    view,
                    result: opener::open_browser(url).map_err(SystemError::from),
                },
                ExternalOperation::OpenPath(path) => SystemEvent::OpenPath {
                    request,
                    view,
                    result: opener::open(path).map_err(SystemError::from),
                },
                ExternalOperation::RevealPath(path) => SystemEvent::RevealPath {
                    request,
                    view,
                    result: opener::reveal(path).map_err(SystemError::from),
                },
            };
            if proxy.send_event(RuntimeEvent::System(event)).is_err() {
                panic!("the event loop accepts external operation results");
            }
        })
        .expect("the external operation worker starts");
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn file_dialog_options_build_valid_requests() {
        let options = FileDialogOptions::save_file()
            .with_title("Export")
            .with_directory("exports")
            .with_file_name("notes.toml")
            .with_filter(FileDialogFilter::new("TOML", ["toml"]));
        assert_eq!(options.kind(), FileDialogKind::SaveFile);
        assert_eq!(options.title(), Some("Export"));
        assert_eq!(options.directory(), Some(&PathBuf::from("exports")));
        assert_eq!(options.file_name(), Some("notes.toml"));
        assert_eq!(options.filters().len(), 1);
        assert_eq!(options.filters()[0].extensions(), ["toml"]);
        assert!(options.can_create_directories());
        let folder = FileDialogOptions::pick_folder();
        assert_eq!(folder.kind(), FileDialogKind::PickFolder);
        assert!(folder.can_create_directories());
        assert!(folder.filters().is_empty());
        assert!(FileDialogResult::Cancelled.is_cancelled());
        assert_eq!(
            FileDialogResult::Selected(vec![PathBuf::from("a.txt")]).paths(),
            [PathBuf::from("a.txt")]
        );
    }

    #[test]
    fn message_dialog_options_build_valid_requests() {
        let options = MessageDialogOptions::new("Discard unsaved changes?")
            .with_title("Confirm")
            .with_level(MessageDialogLevel::Warning)
            .with_buttons(MessageDialogButtons::YesNoCancel);
        assert_eq!(options.title(), Some("Confirm"));
        assert_eq!(options.description(), "Discard unsaved changes?");
        assert_eq!(options.level(), MessageDialogLevel::Warning);
        assert_eq!(options.buttons(), MessageDialogButtons::YesNoCancel);
        let plain = MessageDialogOptions::new("Saved");
        assert_eq!(plain.title(), None);
        assert_eq!(plain.level(), MessageDialogLevel::Info);
        assert_eq!(plain.buttons(), MessageDialogButtons::Ok);
    }

    #[test]
    fn notification_options_carry_actions_and_icons() {
        let icon = ImageData::new(1, 1, vec![255, 0, 0, 255]);
        let options = NotificationOptions::new("Build finished", "All targets succeeded")
            .with_icon(icon.clone())
            .with_action(NotificationAction::new("open", "Open"))
            .with_action(NotificationAction::new("dismiss", "Dismiss"));
        assert_eq!(options.title(), "Build finished");
        assert_eq!(options.body(), "All targets succeeded");
        assert_eq!(options.icon(), Some(&icon));
        assert_eq!(options.actions().len(), 2);
        assert_eq!(options.actions()[0].id(), "open");
        assert_eq!(options.actions()[0].label(), "Open");
    }

    #[test]
    #[should_panic]
    fn notification_action_ids_are_unique() {
        let _ = NotificationOptions::new("Title", "Body")
            .with_action(NotificationAction::new("open", "Open"))
            .with_action(NotificationAction::new("open", "Open again"));
    }

    #[test]
    fn taskbar_values_validate_and_describe() {
        assert_eq!(TaskbarBadge::count(12).label(), "12");
        assert_eq!(TaskbarBadge::text("new").label(), "new");
        TaskbarProgress::None.validate();
        TaskbarProgress::Indeterminate.validate();
        TaskbarProgress::Normal(0.0).validate();
        TaskbarProgress::Paused(0.5).validate();
        TaskbarProgress::Error(1.0).validate();
        assert_eq!(TaskbarProgress::Error(0.25).fraction(), Some(0.25));
        assert_eq!(TaskbarProgress::Indeterminate.fraction(), None);
    }

    #[test]
    #[should_panic]
    fn taskbar_progress_rejects_out_of_range_fractions() {
        TaskbarProgress::Normal(1.25).validate();
    }

    #[test]
    fn desktop_capabilities_match_the_platform_backends() {
        let capabilities = desktop_capabilities();
        assert_eq!(
            capabilities.notifications,
            cfg!(any(
                target_os = "windows",
                target_os = "macos",
                target_os = "linux"
            ))
        );
        assert_eq!(
            capabilities.taskbar_progress,
            cfg!(any(target_os = "windows", target_os = "macos"))
        );
        assert_eq!(
            capabilities.taskbar_badge,
            cfg!(any(target_os = "windows", target_os = "macos"))
        );
        assert_eq!(
            capabilities.recent_documents,
            cfg!(any(
                target_os = "windows",
                target_os = "macos",
                target_os = "linux"
            ))
        );
    }
}
