use muda::accelerator::KeyAccelerator;
use muda::{CheckMenuItem, IsMenuItem, Menu, MenuId, MenuItem, PredefinedMenuItem, Submenu};
use spes_document::{ResolvedMenu, ResolvedMenuEntry, ResolvedMenuItem, ResolvedSubmenu};
use spes_ui::{Key, KeyChord, NamedKey, Ui};
use std::collections::HashMap;
use tray_icon::{TrayIcon, TrayIconBuilder, TrayIconEvent};
use winit::window::Window;

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct TrayIconData {
    width: u32,
    height: u32,
    rgba: Vec<u8>,
}

impl TrayIconData {
    pub fn from_rgba(width: u32, height: u32, rgba: Vec<u8>) -> Self {
        assert!(width > 0 && height > 0, "a tray icon has a non-zero size");
        let expected = width
            .checked_mul(height)
            .and_then(|pixels| usize::try_from(pixels).ok())
            .and_then(|pixels| pixels.checked_mul(4))
            .expect("the tray icon byte count fits in memory");
        assert_eq!(
            rgba.len(),
            expected,
            "a tray icon stores tightly packed RGBA pixels"
        );
        Self {
            width,
            height,
            rgba,
        }
    }

    pub fn width(&self) -> u32 {
        self.width
    }

    pub fn height(&self) -> u32 {
        self.height
    }

    pub fn rgba(&self) -> &[u8] {
        &self.rgba
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct TrayOptions {
    pub tooltip: String,
    pub icon: TrayIconData,
    pub menu: Option<String>,
    pub on_click: Option<String>,
    pub menu_on_left_click: bool,
}

impl TrayOptions {
    pub fn new(tooltip: impl Into<String>, icon: TrayIconData) -> Self {
        Self {
            tooltip: tooltip.into(),
            icon,
            menu: None,
            on_click: None,
            menu_on_left_click: true,
        }
    }

    pub fn with_menu(mut self, menu: impl Into<String>) -> Self {
        self.menu = Some(menu.into());
        self
    }

    pub fn with_on_click(mut self, action: impl Into<String>) -> Self {
        self.on_click = Some(action.into());
        self
    }

    pub fn with_menu_on_left_click(mut self, enabled: bool) -> Self {
        self.menu_on_left_click = enabled;
        self
    }
}

enum NativeItem {
    Item(MenuItem),
    Check(CheckMenuItem),
    Submenu(Submenu),
}

#[derive(Clone, Debug, PartialEq, Eq)]
struct NativeSnapshot {
    label: String,
    enabled: bool,
    checked: Option<bool>,
}

struct NativeMenu {
    menu: Menu,
    items: HashMap<String, NativeItem>,
    snapshots: HashMap<String, NativeSnapshot>,
    actions: HashMap<String, String>,
}

trait MenuContainer {
    fn attach(&self, item: &dyn IsMenuItem);
}

impl MenuContainer for Menu {
    fn attach(&self, item: &dyn IsMenuItem) {
        self.append(item).expect("the native menu accepts its item");
    }
}

impl MenuContainer for Submenu {
    fn attach(&self, item: &dyn IsMenuItem) {
        self.append(item)
            .expect("the native submenu accepts its item");
    }
}

fn escape_mnemonic(label: &str) -> String {
    label.replace('&', "&&")
}

fn native_accelerator(shortcut: &KeyChord) -> KeyAccelerator {
    let modifiers = shortcut.modifiers();
    let mut text = String::new();
    if modifiers.control {
        text.push_str("ctrl+");
    }
    if modifiers.alt {
        text.push_str("alt+");
    }
    if modifiers.shift {
        text.push_str("shift+");
    }
    if modifiers.super_key {
        text.push_str("super+");
    }
    match shortcut.key() {
        Key::Character(character) => text.push_str(character),
        Key::Named(named) => text.push_str(match named {
            NamedKey::Tab => "tab",
            NamedKey::Enter => "enter",
            NamedKey::Space => "space",
            NamedKey::Escape => "escape",
            NamedKey::Backspace => "backspace",
            NamedKey::Delete => "delete",
            NamedKey::Home => "home",
            NamedKey::End => "end",
            NamedKey::ArrowLeft => "left",
            NamedKey::ArrowRight => "right",
            NamedKey::ArrowUp => "up",
            NamedKey::ArrowDown => "down",
        }),
        Key::Unidentified => panic!("a menu shortcut uses a recognized key"),
    }
    text.parse::<KeyAccelerator>().unwrap_or_else(|error| {
        panic!("the menu shortcut {text:?} is a native accelerator: {error}")
    })
}

fn item_id(prefix: &str, path: &[usize]) -> String {
    let mut id = String::from(prefix);
    for index in path {
        id.push('/');
        id.push_str(&index.to_string());
    }
    id
}

fn build_item(
    prefix: &str,
    path: &[usize],
    item: &ResolvedMenuItem,
    items: &mut HashMap<String, NativeItem>,
    snapshots: &mut HashMap<String, NativeSnapshot>,
    actions: &mut HashMap<String, String>,
) -> Box<dyn IsMenuItem> {
    let id = item_id(prefix, path);
    actions.insert(id.clone(), item.action.clone());
    snapshots.insert(
        id.clone(),
        NativeSnapshot {
            label: item.label.clone(),
            enabled: item.enabled,
            checked: item.checked,
        },
    );
    let label = escape_mnemonic(&item.label);
    if let Some(checked) = item.checked {
        let entry =
            CheckMenuItem::with_id(MenuId::new(id.clone()), label, item.enabled, checked, None);
        if let Some(shortcut) = &item.shortcut {
            entry
                .set_key_accelerator(Some(native_accelerator(shortcut)))
                .expect("the check menu item accepts its accelerator");
        }
        items.insert(id, NativeItem::Check(entry.clone()));
        Box::new(entry)
    } else {
        let entry = MenuItem::with_id(MenuId::new(id.clone()), label, item.enabled, None);
        if let Some(shortcut) = &item.shortcut {
            entry
                .set_key_accelerator(Some(native_accelerator(shortcut)))
                .expect("the menu item accepts its accelerator");
        }
        items.insert(id, NativeItem::Item(entry.clone()));
        Box::new(entry)
    }
}

fn build_submenu(
    prefix: &str,
    path: &[usize],
    submenu: &ResolvedSubmenu,
    items: &mut HashMap<String, NativeItem>,
    snapshots: &mut HashMap<String, NativeSnapshot>,
    actions: &mut HashMap<String, String>,
) -> Submenu {
    let id = item_id(prefix, path);
    let handle = Submenu::with_id(
        MenuId::new(id.clone()),
        escape_mnemonic(&submenu.label),
        submenu.enabled,
    );
    snapshots.insert(
        id.clone(),
        NativeSnapshot {
            label: submenu.label.clone(),
            enabled: submenu.enabled,
            checked: None,
        },
    );
    items.insert(id, NativeItem::Submenu(handle.clone()));
    for (index, entry) in submenu.items.iter().enumerate() {
        let mut child_path = path.to_vec();
        child_path.push(index);
        append_entry(
            &handle,
            prefix,
            &child_path,
            entry,
            items,
            snapshots,
            actions,
        );
    }
    handle
}

fn append_entry(
    container: &impl MenuContainer,
    prefix: &str,
    path: &[usize],
    entry: &ResolvedMenuEntry,
    items: &mut HashMap<String, NativeItem>,
    snapshots: &mut HashMap<String, NativeSnapshot>,
    actions: &mut HashMap<String, String>,
) {
    match entry {
        ResolvedMenuEntry::Separator => {
            let separator = PredefinedMenuItem::separator();
            container.attach(&separator);
        }
        ResolvedMenuEntry::Item(item) => {
            let handle = build_item(prefix, path, item, items, snapshots, actions);
            container.attach(handle.as_ref());
        }
        ResolvedMenuEntry::Submenu(submenu) => {
            let handle = build_submenu(prefix, path, submenu, items, snapshots, actions);
            container.attach(&handle);
        }
    }
}

fn sync_entry(
    prefix: &str,
    path: &[usize],
    entry: &ResolvedMenuEntry,
    items: &HashMap<String, NativeItem>,
    snapshots: &mut HashMap<String, NativeSnapshot>,
    actions: &mut HashMap<String, String>,
) {
    match entry {
        ResolvedMenuEntry::Separator => {}
        ResolvedMenuEntry::Item(item) => {
            let id = item_id(prefix, path);
            actions.insert(id.clone(), item.action.clone());
            let next = NativeSnapshot {
                label: item.label.clone(),
                enabled: item.enabled,
                checked: item.checked,
            };
            let previous = snapshots
                .get(&id)
                .unwrap_or_else(|| panic!("the native menu item {id:?} exists"));
            if *previous == next {
                return;
            }
            let handle = items
                .get(&id)
                .unwrap_or_else(|| panic!("the native menu item {id:?} exists"));
            let label_changed = previous.label != next.label;
            let enabled_changed = previous.enabled != next.enabled;
            let checked_changed = previous.checked != next.checked;
            match handle {
                NativeItem::Item(entry) => {
                    if label_changed {
                        entry.set_text(escape_mnemonic(&item.label));
                    }
                    if enabled_changed {
                        entry.set_enabled(item.enabled);
                    }
                }
                NativeItem::Check(entry) => {
                    if label_changed {
                        entry.set_text(escape_mnemonic(&item.label));
                    }
                    if enabled_changed {
                        entry.set_enabled(item.enabled);
                    }
                    if checked_changed && let Some(checked) = item.checked {
                        entry.set_checked(checked);
                    }
                }
                NativeItem::Submenu(_) => panic!("the id {id:?} names a menu item"),
            }
            snapshots.insert(id, next);
        }
        ResolvedMenuEntry::Submenu(submenu) => {
            let id = item_id(prefix, path);
            let next = NativeSnapshot {
                label: submenu.label.clone(),
                enabled: submenu.enabled,
                checked: None,
            };
            let previous = snapshots
                .get(&id)
                .unwrap_or_else(|| panic!("the native submenu {id:?} exists"));
            if *previous != next {
                let handle = items
                    .get(&id)
                    .unwrap_or_else(|| panic!("the native submenu {id:?} exists"));
                let NativeItem::Submenu(handle) = handle else {
                    panic!("the id {id:?} names a submenu");
                };
                if previous.label != next.label {
                    handle.set_text(escape_mnemonic(&submenu.label));
                }
                if previous.enabled != next.enabled {
                    handle.set_enabled(submenu.enabled);
                }
                snapshots.insert(id, next);
            }
            for (index, entry) in submenu.items.iter().enumerate() {
                let mut child_path = path.to_vec();
                child_path.push(index);
                sync_entry(prefix, &child_path, entry, items, snapshots, actions);
            }
        }
    }
}

impl NativeMenu {
    fn build(prefix: &str, resolved: &ResolvedMenu) -> Self {
        let menu = Menu::new();
        let mut items = HashMap::new();
        let mut snapshots = HashMap::new();
        let mut actions = HashMap::new();
        for (index, entry) in resolved.items.iter().enumerate() {
            append_entry(
                &menu,
                prefix,
                &[index],
                entry,
                &mut items,
                &mut snapshots,
                &mut actions,
            );
        }
        Self {
            menu,
            items,
            snapshots,
            actions,
        }
    }

    fn sync(&mut self, prefix: &str, resolved: &ResolvedMenu) {
        self.actions.clear();
        for (index, entry) in resolved.items.iter().enumerate() {
            sync_entry(
                prefix,
                &[index],
                entry,
                &self.items,
                &mut self.snapshots,
                &mut self.actions,
            );
        }
    }
}

struct AppMenu {
    name: String,
    menu: NativeMenu,
}

struct Tray {
    options: TrayOptions,
    icon: TrayIcon,
    menu: Option<NativeMenu>,
}

pub(crate) struct Shell {
    app_menu: Option<AppMenu>,
    app_state: Option<ResolvedMenu>,
    app_revision: Option<u64>,
    tray: Option<Tray>,
    tray_state: Option<ResolvedMenu>,
    tray_revision: Option<u64>,
}

impl Shell {
    pub fn new() -> Self {
        Self {
            app_menu: None,
            app_state: None,
            app_revision: None,
            tray: None,
            tray_state: None,
            tray_revision: None,
        }
    }

    pub fn invalidate(&mut self) {
        self.app_revision = None;
        self.tray_revision = None;
    }

    pub fn native_app_menu_supported() -> bool {
        cfg!(any(target_os = "windows", target_os = "macos"))
    }

    pub fn attach_window(&mut self, ui: &Ui, window: &Window) {
        if !Self::native_app_menu_supported() {
            return;
        }
        let Some(name) = ui.document().app_menu() else {
            return;
        };
        if self.app_menu.as_ref().is_none_or(|menu| menu.name != name) {
            let resolved = ui
                .menu_state(name)
                .unwrap_or_else(|| panic!("the application menu {name:?} resolves"));
            let prefix = format!("app:{name}");
            let menu = NativeMenu::build(&prefix, &resolved);
            #[cfg(target_os = "macos")]
            menu.menu.init_for_nsapp();
            self.app_menu = Some(AppMenu {
                name: name.to_string(),
                menu,
            });
            self.app_state = Some(resolved);
            self.app_revision = Some(ui.store().revision());
        }
        #[cfg(target_os = "windows")]
        {
            let menu = &self
                .app_menu
                .as_ref()
                .expect("the application menu exists")
                .menu;
            attach_window_menu(&menu.menu, window);
        }
        #[cfg(not(target_os = "windows"))]
        let _ = window;
    }

    pub fn detach_window(&mut self, window: &Window) {
        #[cfg(target_os = "windows")]
        if let Some(app) = &self.app_menu {
            detach_window_menu(&app.menu.menu, window);
        }
        #[cfg(not(target_os = "windows"))]
        let _ = window;
    }

    pub fn set_tray(&mut self, options: TrayOptions, resolved: Option<&ResolvedMenu>) {
        self.tray = None;
        self.tray_state = None;
        self.tray_revision = None;
        let menu = options.menu.as_ref().map(|name| {
            let resolved = resolved.unwrap_or_else(|| {
                panic!("the tray menu {name:?} resolves from the active document")
            });
            let prefix = format!("tray:{name}");
            NativeMenu::build(&prefix, resolved)
        });
        self.tray_state = resolved.cloned();
        let icon = tray_icon::Icon::from_rgba(
            options.icon.rgba.clone(),
            options.icon.width,
            options.icon.height,
        )
        .expect("the tray icon pixels are valid");
        let tray_menu = menu
            .as_ref()
            .map(|menu| Box::new(menu.menu.clone()) as Box<dyn muda::ContextMenu>)
            .unwrap_or_else(|| Box::new(Menu::new()));
        let icon_handle = TrayIconBuilder::new()
            .with_tooltip(&options.tooltip)
            .with_icon(icon)
            .with_menu_on_left_click(options.menu_on_left_click)
            .with_menu(tray_menu)
            .build()
            .expect("the system tray icon is created");
        self.tray = Some(Tray {
            options,
            icon: icon_handle,
            menu,
        });
    }

    pub fn sync(&mut self, ui: &Ui) {
        let revision = ui.store().revision();
        if let Some(app) = self.app_menu.as_ref()
            && self.app_revision != Some(revision)
            && let Some(resolved) = ui.menu_state(&app.name)
        {
            if self.app_state.as_ref() != Some(&resolved) {
                let prefix = format!("app:{}", app.name);
                self.app_menu
                    .as_mut()
                    .expect("the application menu exists")
                    .menu
                    .sync(&prefix, &resolved);
                self.app_state = Some(resolved);
            }
            self.app_revision = Some(revision);
        }
        if self.tray.is_some() && self.tray_revision != Some(revision) {
            let name = self
                .tray
                .as_ref()
                .and_then(|tray| tray.options.menu.clone());
            if let Some(name) = name
                && let Some(resolved) = ui.menu_state(&name)
                && self.tray_state.as_ref() != Some(&resolved)
            {
                let prefix = format!("tray:{name}");
                if let Some(tray) = self.tray.as_mut()
                    && let Some(menu) = tray.menu.as_mut()
                {
                    menu.sync(&prefix, &resolved);
                }
                self.tray_state = Some(resolved);
            }
            self.tray_revision = Some(revision);
        }
    }

    pub fn action_for(&self, id: &str) -> Option<String> {
        if let Some(action) = self
            .app_menu
            .as_ref()
            .and_then(|menu| menu.menu.actions.get(id))
        {
            return Some(action.clone());
        }
        self.tray
            .as_ref()
            .and_then(|tray| tray.menu.as_ref())
            .and_then(|menu| menu.actions.get(id))
            .cloned()
    }

    pub fn tray_click_action(&self, event: &TrayIconEvent) -> Option<Option<String>> {
        let TrayIconEvent::Click {
            id,
            button: tray_icon::MouseButton::Left,
            button_state: tray_icon::MouseButtonState::Up,
            ..
        } = event
        else {
            return None;
        };
        let tray = self.tray.as_ref()?;
        if tray.icon.id() != id {
            return None;
        }
        Some(tray.options.on_click.clone())
    }
}

#[cfg(target_os = "windows")]
fn window_hwnd(window: &Window) -> isize {
    use winit::raw_window_handle::{HasWindowHandle, RawWindowHandle};
    let handle = window
        .window_handle()
        .expect("the window exposes its native handle");
    match handle.as_raw() {
        RawWindowHandle::Win32(handle) => handle.hwnd.get(),
        _ => panic!("the Windows window uses a Win32 handle"),
    }
}

#[cfg(target_os = "windows")]
fn attach_window_menu(menu: &Menu, window: &Window) {
    let hwnd = window_hwnd(window);
    unsafe {
        menu.init_for_hwnd(hwnd)
            .expect("the native menu attaches to the window");
    }
}

#[cfg(target_os = "windows")]
fn detach_window_menu(menu: &Menu, window: &Window) {
    let hwnd = window_hwnd(window);
    unsafe {
        let _ = menu.remove_for_hwnd(hwnd);
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[cfg(not(target_os = "macos"))]
    use spes_document::{ResolvedMenu, ResolvedMenuEntry, ResolvedMenuItem, ResolvedSubmenu};

    #[cfg(not(target_os = "macos"))]
    fn item(label: &str, action: &str, enabled: bool, checked: Option<bool>) -> ResolvedMenuEntry {
        ResolvedMenuEntry::Item(ResolvedMenuItem {
            label: label.to_string(),
            action: action.to_string(),
            shortcut: None,
            enabled,
            checked,
        })
    }

    #[test]
    #[cfg(not(target_os = "macos"))]
    fn native_menu_sync_updates_labels_enabled_and_checked_state() {
        let initial = ResolvedMenu {
            items: vec![
                item("Run", "run", true, None),
                item("Wrap", "wrap", true, Some(false)),
                ResolvedMenuEntry::Submenu(ResolvedSubmenu {
                    label: "More".to_string(),
                    enabled: true,
                    items: vec![item("Nested", "nested", true, None)],
                }),
            ],
        };
        let mut menu = NativeMenu::build("test", &initial);
        assert_eq!(menu.actions.get("test/0").map(String::as_str), Some("run"));
        assert_eq!(
            menu.actions.get("test/2/0").map(String::as_str),
            Some("nested")
        );
        let updated = ResolvedMenu {
            items: vec![
                item("Run!", "run", false, None),
                item("Wrap!", "wrap", false, Some(true)),
                ResolvedMenuEntry::Submenu(ResolvedSubmenu {
                    label: "More!".to_string(),
                    enabled: false,
                    items: vec![item("Nested", "nested", false, None)],
                }),
            ],
        };
        menu.sync("test", &updated);
        let NativeItem::Item(run) = menu.items.get("test/0").expect("run exists") else {
            panic!("run is an item");
        };
        assert_eq!(run.text(), "Run!");
        assert!(!run.is_enabled());
        let NativeItem::Check(wrap) = menu.items.get("test/1").expect("wrap exists") else {
            panic!("wrap is a check item");
        };
        assert_eq!(wrap.text(), "Wrap!");
        assert!(!wrap.is_enabled());
        assert!(wrap.is_checked());
        let NativeItem::Submenu(more) = menu.items.get("test/2").expect("more exists") else {
            panic!("more is a submenu");
        };
        assert_eq!(more.text(), "More!");
        assert!(!more.is_enabled());
        let NativeItem::Item(nested) = menu.items.get("test/2/0").expect("nested exists") else {
            panic!("nested is an item");
        };
        assert!(!nested.is_enabled());
    }

    #[test]
    fn menu_shortcuts_map_to_native_accelerators() {
        let ctrl_shift_s = native_accelerator(&KeyChord::parse("Ctrl+Shift+S"));
        assert!(ctrl_shift_s.matches(
            muda::accelerator::Modifiers::CONTROL | muda::accelerator::Modifiers::SHIFT,
            muda::accelerator::Key::Character("s".to_string()),
        ));
        let alt_left = native_accelerator(&KeyChord::parse("Alt+arrow_left"));
        assert!(alt_left.matches(
            muda::accelerator::Modifiers::ALT,
            muda::accelerator::Key::Named(muda::accelerator::NamedKey::ArrowLeft),
        ));
    }
}
