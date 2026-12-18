use crate::{RuntimeEvent, ViewId};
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

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct SystemError {
    message: String,
}

impl SystemError {
    fn new(message: impl Into<String>) -> Self {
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
}

impl SystemEvent {
    pub fn request(&self) -> SystemRequestId {
        match self {
            Self::Dialog { request, .. }
            | Self::OpenUrl { request, .. }
            | Self::OpenPath { request, .. }
            | Self::RevealPath { request, .. } => *request,
        }
    }

    pub fn view(&self) -> ViewId {
        match self {
            Self::Dialog { view, .. }
            | Self::OpenUrl { view, .. }
            | Self::OpenPath { view, .. }
            | Self::RevealPath { view, .. } => *view,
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
}
