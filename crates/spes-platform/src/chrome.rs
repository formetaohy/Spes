use spes_color::Color;
use spes_document::ColorScheme;
use winit::window::{Theme, Window, WindowAttributes};

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum BackdropMaterial {
    #[default]
    None,
    Mica,
    MicaAlt,
    Acrylic,
    Vibrancy,
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum ThemePreference {
    #[default]
    System,
    Light,
    Dark,
}

#[derive(Clone, Debug, PartialEq)]
pub struct WindowChrome {
    pub decorations: bool,
    pub backdrop: BackdropMaterial,
    pub theme: ThemePreference,
    pub border_color: Option<Color>,
    pub titlebar_color: Option<Color>,
    pub titlebar_text_color: Option<Color>,
}

impl Default for WindowChrome {
    fn default() -> Self {
        Self {
            decorations: true,
            backdrop: BackdropMaterial::None,
            theme: ThemePreference::System,
            border_color: None,
            titlebar_color: None,
            titlebar_text_color: None,
        }
    }
}

pub fn preferred_theme(preference: ThemePreference) -> Option<Theme> {
    match preference {
        ThemePreference::System => None,
        ThemePreference::Light => Some(Theme::Light),
        ThemePreference::Dark => Some(Theme::Dark),
    }
}

pub fn window_icon(data: &spes_image::ImageData) -> winit::window::Icon {
    winit::window::Icon::from_rgba(data.pixels().to_vec(), data.width(), data.height())
        .expect("the window icon pixels are valid")
}

pub fn effective_scheme(preference: ThemePreference, window: &Window) -> ColorScheme {
    match preference {
        ThemePreference::Light => ColorScheme::Light,
        ThemePreference::Dark => ColorScheme::Dark,
        ThemePreference::System => match window.theme() {
            Some(Theme::Dark) => ColorScheme::Dark,
            _ => ColorScheme::Light,
        },
    }
}

pub fn scheme_from_theme(theme: Theme) -> ColorScheme {
    match theme {
        Theme::Light => ColorScheme::Light,
        Theme::Dark => ColorScheme::Dark,
    }
}

pub fn configure_attributes(
    attributes: WindowAttributes,
    chrome: &WindowChrome,
) -> WindowAttributes {
    let mut attributes = attributes
        .with_decorations(chrome.decorations)
        .with_theme(preferred_theme(chrome.theme))
        .with_transparent(!matches!(chrome.backdrop, BackdropMaterial::None));
    #[cfg(target_os = "windows")]
    {
        use winit::platform::windows::WindowAttributesExtWindows;
        attributes = attributes.with_system_backdrop(backdrop_type(chrome.backdrop));
        attributes = attributes.with_drag_and_drop(false);
        if let Some(color) = chrome.border_color {
            attributes = attributes.with_border_color(Some(window_color(color)));
        }
        if let Some(color) = chrome.titlebar_color {
            attributes = attributes.with_title_background_color(Some(window_color(color)));
        }
        if let Some(color) = chrome.titlebar_text_color {
            attributes = attributes.with_title_text_color(window_color(color));
        }
    }
    #[cfg(not(target_os = "windows"))]
    {
        attributes = attributes.with_blur(matches!(
            chrome.backdrop,
            BackdropMaterial::Acrylic | BackdropMaterial::Vibrancy
        ));
    }
    attributes
}

pub fn apply_chrome(window: &Window, chrome: &WindowChrome) {
    window.set_decorations(chrome.decorations);
    #[cfg(target_os = "windows")]
    {
        use winit::platform::windows::{Color as WindowColor, WindowExtWindows};
        window.set_theme(preferred_theme(chrome.theme));
        window.set_system_backdrop(backdrop_type(chrome.backdrop));
        window.set_border_color(chrome.border_color.map(window_color));
        window.set_title_background_color(chrome.titlebar_color.map(window_color));
        window.set_title_text_color(
            chrome
                .titlebar_text_color
                .map_or(WindowColor::SYSTEM_DEFAULT, window_color),
        );
    }
    #[cfg(not(target_os = "windows"))]
    {
        window.set_theme(preferred_theme(chrome.theme));
        window.set_blur(matches!(
            chrome.backdrop,
            BackdropMaterial::Acrylic | BackdropMaterial::Vibrancy
        ));
    }
}

#[cfg(target_os = "windows")]
fn backdrop_type(material: BackdropMaterial) -> winit::platform::windows::BackdropType {
    use winit::platform::windows::BackdropType;
    match material {
        BackdropMaterial::None => BackdropType::None,
        BackdropMaterial::Mica => BackdropType::MainWindow,
        BackdropMaterial::MicaAlt => BackdropType::TabbedWindow,
        BackdropMaterial::Acrylic | BackdropMaterial::Vibrancy => BackdropType::TransientWindow,
    }
}

#[cfg(target_os = "windows")]
fn window_color(color: Color) -> winit::platform::windows::Color {
    let [red, green, blue, _] = color.to_rgba8();
    winit::platform::windows::Color::from_rgb(red, green, blue)
}
