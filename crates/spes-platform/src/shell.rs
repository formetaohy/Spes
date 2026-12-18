use muda::accelerator::KeyAccelerator;
use muda::{
    CheckMenuItem, IconMenuItem, IsMenuItem, Menu, MenuId, MenuItem, PredefinedMenuItem, Submenu,
};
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
    Icon(IconMenuItem),
    Check(CheckMenuItem),
    Submenu(Submenu),
}

#[derive(Clone, Debug, PartialEq, Eq)]
struct NativeSnapshot {
    label: String,
    icon: Option<String>,
    enabled: bool,
    checked: Option<bool>,
}

struct MenuTables {
    items: HashMap<String, NativeItem>,
    snapshots: HashMap<String, NativeSnapshot>,
    actions: HashMap<String, String>,
}

#[derive(Clone, Debug, PartialEq, Eq)]
enum MenuShape {
    Separator,
    Item {
        action: String,
        shortcut: Option<KeyChord>,
        checked: bool,
        icon: bool,
    },
    Submenu(Vec<MenuShape>),
}

fn entry_shape(entry: &ResolvedMenuEntry) -> MenuShape {
    match entry {
        ResolvedMenuEntry::Separator => MenuShape::Separator,
        ResolvedMenuEntry::Item(item) => MenuShape::Item {
            action: item.action.clone(),
            shortcut: item.shortcut.clone(),
            checked: item.checked.is_some(),
            icon: item.icon.is_some(),
        },
        ResolvedMenuEntry::Submenu(submenu) => MenuShape::Submenu(
            submenu
                .items
                .iter()
                .map(entry_shape)
                .collect::<Vec<MenuShape>>(),
        ),
    }
}

fn menu_shape(resolved: &ResolvedMenu) -> Vec<MenuShape> {
    resolved.items.iter().map(entry_shape).collect()
}

struct NativeMenu {
    menu: Menu,
    tables: MenuTables,
    shape: Vec<MenuShape>,
}

impl NativeMenu {
    fn structure_matches(&self, resolved: &ResolvedMenu) -> bool {
        self.shape == menu_shape(resolved)
    }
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

fn icon_from_data(data: spes_image::ImageData) -> Option<muda::Icon> {
    muda::Icon::from_rgba(data.pixels().to_vec(), data.width(), data.height()).ok()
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
    icons: &dyn Fn(&str) -> Option<muda::Icon>,
    tables: &mut MenuTables,
) -> Box<dyn IsMenuItem> {
    let id = item_id(prefix, path);
    tables.actions.insert(id.clone(), item.action.clone());
    tables.snapshots.insert(
        id.clone(),
        NativeSnapshot {
            label: item.label.clone(),
            icon: item.icon.clone(),
            enabled: item.enabled,
            checked: item.checked,
        },
    );
    let label = item.label.as_str();
    if let Some(checked) = item.checked {
        let entry =
            CheckMenuItem::with_id(MenuId::new(id.clone()), label, item.enabled, checked, None);
        if let Some(shortcut) = &item.shortcut {
            entry
                .set_key_accelerator(Some(native_accelerator(shortcut)))
                .expect("the check menu item accepts its accelerator");
        }
        tables.items.insert(id, NativeItem::Check(entry.clone()));
        Box::new(entry)
    } else if item.icon.is_some() {
        let icon = item.icon.as_deref().and_then(icons);
        let entry = IconMenuItem::with_id(MenuId::new(id.clone()), label, item.enabled, icon, None);
        if let Some(shortcut) = &item.shortcut {
            entry
                .set_key_accelerator(Some(native_accelerator(shortcut)))
                .expect("the icon menu item accepts its accelerator");
        }
        tables.items.insert(id, NativeItem::Icon(entry.clone()));
        Box::new(entry)
    } else {
        let entry = MenuItem::with_id(MenuId::new(id.clone()), label, item.enabled, None);
        if let Some(shortcut) = &item.shortcut {
            entry
                .set_key_accelerator(Some(native_accelerator(shortcut)))
                .expect("the menu item accepts its accelerator");
        }
        tables.items.insert(id, NativeItem::Item(entry.clone()));
        Box::new(entry)
    }
}

fn build_submenu(
    prefix: &str,
    path: &[usize],
    submenu: &ResolvedSubmenu,
    icons: &dyn Fn(&str) -> Option<muda::Icon>,
    tables: &mut MenuTables,
) -> Submenu {
    let id = item_id(prefix, path);
    let handle = Submenu::with_id(MenuId::new(id.clone()), &submenu.label, submenu.enabled);
    if let Some(icon) = submenu.icon.as_deref().and_then(icons) {
        handle.set_icon(Some(icon));
    }
    tables.snapshots.insert(
        id.clone(),
        NativeSnapshot {
            label: submenu.label.clone(),
            icon: submenu.icon.clone(),
            enabled: submenu.enabled,
            checked: None,
        },
    );
    tables.items.insert(id, NativeItem::Submenu(handle.clone()));
    for (index, entry) in submenu.items.iter().enumerate() {
        let mut child_path = path.to_vec();
        child_path.push(index);
        append_entry(&handle, prefix, &child_path, entry, icons, tables);
    }
    handle
}

fn append_entry(
    container: &impl MenuContainer,
    prefix: &str,
    path: &[usize],
    entry: &ResolvedMenuEntry,
    icons: &dyn Fn(&str) -> Option<muda::Icon>,
    tables: &mut MenuTables,
) {
    match entry {
        ResolvedMenuEntry::Separator => {
            let separator = PredefinedMenuItem::separator();
            container.attach(&separator);
        }
        ResolvedMenuEntry::Item(item) => {
            let handle = build_item(prefix, path, item, icons, tables);
            container.attach(handle.as_ref());
        }
        ResolvedMenuEntry::Submenu(submenu) => {
            let handle = build_submenu(prefix, path, submenu, icons, tables);
            container.attach(&handle);
        }
    }
}

fn sync_entry(
    prefix: &str,
    path: &[usize],
    entry: &ResolvedMenuEntry,
    icons: &dyn Fn(&str) -> Option<muda::Icon>,
    icons_dirty: bool,
    tables: &mut MenuTables,
) {
    match entry {
        ResolvedMenuEntry::Separator => {}
        ResolvedMenuEntry::Item(item) => {
            let id = item_id(prefix, path);
            tables.actions.insert(id.clone(), item.action.clone());
            let next = NativeSnapshot {
                label: item.label.clone(),
                icon: item.icon.clone(),
                enabled: item.enabled,
                checked: item.checked,
            };
            let previous = tables
                .snapshots
                .get(&id)
                .unwrap_or_else(|| panic!("the native menu item {id:?} exists"));
            if *previous == next && !(icons_dirty && next.icon.is_some()) {
                return;
            }
            let handle = tables
                .items
                .get(&id)
                .unwrap_or_else(|| panic!("the native menu item {id:?} exists"));
            let label_changed = previous.label != next.label;
            let enabled_changed = previous.enabled != next.enabled;
            let checked_changed = previous.checked != next.checked;
            let icon_changed = previous.icon != next.icon || (icons_dirty && next.icon.is_some());
            match handle {
                NativeItem::Item(entry) => {
                    if label_changed {
                        entry.set_text(&item.label);
                    }
                    if enabled_changed {
                        entry.set_enabled(item.enabled);
                    }
                }
                NativeItem::Icon(entry) => {
                    if label_changed {
                        entry.set_text(&item.label);
                    }
                    if enabled_changed {
                        entry.set_enabled(item.enabled);
                    }
                    if icon_changed {
                        let icon = item.icon.as_deref().and_then(icons);
                        entry.set_icon(icon);
                    }
                }
                NativeItem::Check(entry) => {
                    if label_changed {
                        entry.set_text(&item.label);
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
            tables.snapshots.insert(id, next);
        }
        ResolvedMenuEntry::Submenu(submenu) => {
            let id = item_id(prefix, path);
            let next = NativeSnapshot {
                label: submenu.label.clone(),
                icon: submenu.icon.clone(),
                enabled: submenu.enabled,
                checked: None,
            };
            let previous = tables
                .snapshots
                .get(&id)
                .unwrap_or_else(|| panic!("the native submenu {id:?} exists"));
            if *previous != next || (icons_dirty && next.icon.is_some()) {
                let handle = tables
                    .items
                    .get(&id)
                    .unwrap_or_else(|| panic!("the native submenu {id:?} exists"));
                let NativeItem::Submenu(handle) = handle else {
                    panic!("the id {id:?} names a submenu");
                };
                if previous.label != next.label {
                    handle.set_text(&submenu.label);
                }
                if previous.enabled != next.enabled {
                    handle.set_enabled(submenu.enabled);
                }
                if previous.icon != next.icon || (icons_dirty && next.icon.is_some()) {
                    let icon = submenu.icon.as_deref().and_then(icons);
                    handle.set_icon(icon);
                }
                tables.snapshots.insert(id, next);
            }
            for (index, entry) in submenu.items.iter().enumerate() {
                let mut child_path = path.to_vec();
                child_path.push(index);
                sync_entry(prefix, &child_path, entry, icons, icons_dirty, tables);
            }
        }
    }
}

impl NativeMenu {
    fn build(
        prefix: &str,
        resolved: &ResolvedMenu,
        icons: &dyn Fn(&str) -> Option<muda::Icon>,
    ) -> Self {
        let menu = Menu::new();
        let mut tables = MenuTables {
            items: HashMap::new(),
            snapshots: HashMap::new(),
            actions: HashMap::new(),
        };
        for (index, entry) in resolved.items.iter().enumerate() {
            append_entry(&menu, prefix, &[index], entry, icons, &mut tables);
        }
        Self {
            menu,
            tables,
            shape: menu_shape(resolved),
        }
    }

    fn sync(
        &mut self,
        prefix: &str,
        resolved: &ResolvedMenu,
        icons: &dyn Fn(&str) -> Option<muda::Icon>,
        icons_dirty: bool,
    ) {
        assert!(
            self.structure_matches(resolved),
            "the native menu rebuilds before in-place synchronization"
        );
        self.tables.actions.clear();
        for (index, entry) in resolved.items.iter().enumerate() {
            sync_entry(
                prefix,
                &[index],
                entry,
                icons,
                icons_dirty,
                &mut self.tables,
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
    app_icon_revision: Option<u64>,
    app_menu_revision: Option<u64>,
    #[cfg(target_os = "windows")]
    attached_windows: Vec<isize>,
    tray: Option<Tray>,
    tray_state: Option<ResolvedMenu>,
    tray_revision: Option<u64>,
    tray_icon_revision: Option<u64>,
    tray_menu_revision: Option<u64>,
}

impl Shell {
    pub fn new() -> Self {
        Self {
            app_menu: None,
            app_state: None,
            app_revision: None,
            app_icon_revision: None,
            app_menu_revision: None,
            #[cfg(target_os = "windows")]
            attached_windows: Vec::new(),
            tray: None,
            tray_state: None,
            tray_revision: None,
            tray_icon_revision: None,
            tray_menu_revision: None,
        }
    }

    pub fn invalidate(&mut self) {
        self.app_revision = None;
        self.app_icon_revision = None;
        self.app_menu_revision = None;
        self.tray_revision = None;
        self.tray_icon_revision = None;
        self.tray_menu_revision = None;
    }

    pub fn native_app_menu_supported() -> bool {
        cfg!(any(target_os = "windows", target_os = "macos"))
    }

    pub fn attach_window(&mut self, ui: &Ui, window: &Window) {
        if !Self::native_app_menu_supported() {
            return;
        }
        #[cfg(target_os = "windows")]
        let hwnd = {
            let hwnd = window_hwnd(window);
            if !self.attached_windows.contains(&hwnd) {
                self.attached_windows.push(hwnd);
            }
            hwnd
        };
        let rebuilt = self.sync_app_menu(ui);
        #[cfg(target_os = "windows")]
        if !rebuilt {
            let _ = hwnd;
            if let Some(menu) = &self.app_menu {
                attach_window_menu(&menu.menu.menu, window);
            }
        }
        #[cfg(not(target_os = "windows"))]
        {
            let _ = (rebuilt, window);
        }
    }

    pub fn detach_window(&mut self, window: &Window) {
        #[cfg(target_os = "windows")]
        if let Some(app) = &self.app_menu {
            detach_window_menu(&app.menu.menu, window);
            let hwnd = window_hwnd(window);
            self.attached_windows.retain(|attached| *attached != hwnd);
        }
        #[cfg(not(target_os = "windows"))]
        let _ = window;
    }

    fn clear_app_menu(&mut self) {
        #[cfg(target_os = "windows")]
        if let Some(menu) = &self.app_menu {
            for hwnd in &self.attached_windows {
                let _ = unsafe { menu.menu.menu.remove_for_hwnd(*hwnd) };
            }
        }
        #[cfg(target_os = "macos")]
        if let Some(menu) = &self.app_menu {
            menu.menu.menu.remove_for_nsapp();
        }
        self.app_menu = None;
        self.app_state = None;
    }

    fn sync_app_menu(&mut self, ui: &Ui) -> bool {
        if !Self::native_app_menu_supported() {
            return false;
        }
        let revision = ui.store().revision();
        let menu_revision = ui.document().menu_revision();
        let icon_revision = ui.image_revision();
        if self.app_revision == Some(revision)
            && self.app_menu_revision == Some(menu_revision)
            && self.app_icon_revision == Some(icon_revision)
        {
            return false;
        }
        let Some(name) = ui.document().app_menu().map(str::to_string) else {
            self.clear_app_menu();
            self.app_revision = Some(revision);
            self.app_menu_revision = Some(menu_revision);
            self.app_icon_revision = Some(icon_revision);
            return false;
        };
        let resolved = ui
            .menu_state(&name)
            .unwrap_or_else(|| panic!("the application menu {name:?} resolves"));
        let icons_dirty = self.app_icon_revision != Some(icon_revision);
        let prefix = format!("app:{name}");
        let icons = |icon: &str| ui.menu_icon(icon).and_then(icon_from_data);
        let same_name = self.app_menu.as_ref().is_some_and(|menu| menu.name == name);
        let rebuild = !same_name
            || self
                .app_menu
                .as_ref()
                .is_none_or(|menu| !menu.menu.structure_matches(&resolved));
        if rebuild {
            self.clear_app_menu();
            let next = NativeMenu::build(&prefix, &resolved, &icons);
            #[cfg(target_os = "windows")]
            for hwnd in &self.attached_windows {
                unsafe { next.menu.init_for_hwnd(*hwnd) }
                    .expect("the native menu attaches to its window");
            }
            #[cfg(target_os = "macos")]
            next.menu.init_for_nsapp();
            self.app_menu = Some(AppMenu { name, menu: next });
        } else if self.app_state.as_ref() != Some(&resolved) || icons_dirty {
            self.app_menu
                .as_mut()
                .expect("the application menu exists")
                .menu
                .sync(&prefix, &resolved, &icons, icons_dirty);
        }
        self.app_state = Some(resolved);
        self.app_revision = Some(revision);
        self.app_menu_revision = Some(menu_revision);
        self.app_icon_revision = Some(icon_revision);
        rebuild
    }

    fn sync_tray(&mut self, ui: &Ui) {
        if self.tray.is_none() {
            return;
        }
        let revision = ui.store().revision();
        let menu_revision = ui.document().menu_revision();
        let icon_revision = ui.image_revision();
        if self.tray_revision == Some(revision)
            && self.tray_menu_revision == Some(menu_revision)
            && self.tray_icon_revision == Some(icon_revision)
        {
            return;
        }
        let name = self
            .tray
            .as_ref()
            .and_then(|tray| tray.options.menu.clone());
        if let Some(name) = name
            && let Some(resolved) = ui.menu_state(&name)
        {
            let icons_dirty = self.tray_icon_revision != Some(icon_revision);
            if self.tray_state.as_ref() != Some(&resolved) || icons_dirty {
                let prefix = format!("tray:{name}");
                let icons = |icon: &str| ui.menu_icon(icon).and_then(icon_from_data);
                if let Some(tray) = self.tray.as_mut()
                    && let Some(menu) = tray.menu.as_mut()
                {
                    if menu.structure_matches(&resolved) {
                        menu.sync(&prefix, &resolved, &icons, icons_dirty);
                    } else {
                        let next = NativeMenu::build(&prefix, &resolved, &icons);
                        tray.icon.set_menu(Some(
                            Box::new(next.menu.clone()) as Box<dyn muda::ContextMenu>
                        ));
                        tray.menu = Some(next);
                    }
                }
                self.tray_state = Some(resolved);
            }
        }
        self.tray_revision = Some(revision);
        self.tray_menu_revision = Some(menu_revision);
        self.tray_icon_revision = Some(icon_revision);
    }

    pub fn set_tray(&mut self, ui: &Ui, options: TrayOptions, resolved: Option<&ResolvedMenu>) {
        self.tray = None;
        self.tray_state = None;
        self.tray_revision = Some(ui.store().revision());
        self.tray_icon_revision = Some(ui.image_revision());
        self.tray_menu_revision = Some(ui.document().menu_revision());
        let icons = |name: &str| ui.menu_icon(name).and_then(icon_from_data);
        let menu = options.menu.as_ref().map(|name| {
            let resolved = resolved.unwrap_or_else(|| {
                panic!("the tray menu {name:?} resolves from the active document")
            });
            let prefix = format!("tray:{name}");
            NativeMenu::build(&prefix, resolved, &icons)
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
        self.sync_app_menu(ui);
        self.sync_tray(ui);
    }

    pub fn action_for(&self, id: &str) -> Option<String> {
        if let Some(action) = self
            .app_menu
            .as_ref()
            .and_then(|menu| menu.menu.tables.actions.get(id))
        {
            return Some(action.clone());
        }
        self.tray
            .as_ref()
            .and_then(|tray| tray.menu.as_ref())
            .and_then(|menu| menu.tables.actions.get(id))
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
            icon: None,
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
                    icon: None,
                    enabled: true,
                    items: vec![item("Nested", "nested", true, None)],
                }),
            ],
        };
        let mut menu = NativeMenu::build("test", &initial, &|_| None);
        assert_eq!(
            menu.tables.actions.get("test/0").map(String::as_str),
            Some("run")
        );
        assert_eq!(
            menu.tables.actions.get("test/2/0").map(String::as_str),
            Some("nested")
        );
        let updated = ResolvedMenu {
            items: vec![
                item("Run!", "run", false, None),
                item("Wrap!", "wrap", false, Some(true)),
                ResolvedMenuEntry::Submenu(ResolvedSubmenu {
                    label: "More!".to_string(),
                    icon: None,
                    enabled: false,
                    items: vec![item("Nested", "nested", false, None)],
                }),
            ],
        };
        menu.sync("test", &updated, &|_| None, false);
        let NativeItem::Item(run) = menu.tables.items.get("test/0").expect("run exists") else {
            panic!("run is an item");
        };
        assert_eq!(run.text(), "Run!");
        assert!(!run.is_enabled());
        let NativeItem::Check(wrap) = menu.tables.items.get("test/1").expect("wrap exists") else {
            panic!("wrap is a check item");
        };
        assert_eq!(wrap.text(), "Wrap!");
        assert!(!wrap.is_enabled());
        assert!(wrap.is_checked());
        let NativeItem::Submenu(more) = menu.tables.items.get("test/2").expect("more exists")
        else {
            panic!("more is a submenu");
        };
        assert_eq!(more.text(), "More!");
        assert!(!more.is_enabled());
        let NativeItem::Item(nested) = menu.tables.items.get("test/2/0").expect("nested exists")
        else {
            panic!("nested is an item");
        };
        assert!(!nested.is_enabled());
    }

    #[test]
    #[cfg(not(target_os = "macos"))]
    fn native_menu_and_tray_resolve_the_same_icons_and_refresh_async_data() {
        use spes_document::ResolvedMenuItem;
        let initial = ResolvedMenu {
            items: vec![ResolvedMenuEntry::Item(ResolvedMenuItem {
                label: "Action".to_string(),
                icon: Some("icon".to_string()),
                action: "go".to_string(),
                shortcut: None,
                enabled: true,
                checked: None,
            })],
        };
        let mut menu = NativeMenu::build("app:test", &initial, &|_| None);
        assert!(matches!(
            menu.tables.items.get("app:test/0"),
            Some(NativeItem::Icon(_))
        ));
        let loaded = |name: &str| {
            (name == "icon").then(|| muda::Icon::from_rgba(vec![255, 0, 0, 255], 1, 1).unwrap())
        };
        menu.sync("app:test", &initial, &loaded, true);
        assert!(matches!(
            menu.tables.items.get("app:test/0"),
            Some(NativeItem::Icon(_))
        ));
        let tray = NativeMenu::build("tray:test", &initial, &loaded);
        assert!(matches!(
            tray.tables.items.get("tray:test/0"),
            Some(NativeItem::Icon(_))
        ));
        assert_eq!(
            menu.tables.actions.get("app:test/0").map(String::as_str),
            Some("go")
        );
        assert_eq!(
            tray.tables.actions.get("tray:test/0").map(String::as_str),
            Some("go")
        );
    }

    #[test]
    #[cfg(not(target_os = "macos"))]
    fn native_menu_detects_structural_changes_and_rebuilds_tables() {
        let initial = ResolvedMenu {
            items: vec![
                item("Run", "run", true, None),
                ResolvedMenuEntry::Separator,
                ResolvedMenuEntry::Submenu(ResolvedSubmenu {
                    label: "More".to_string(),
                    icon: None,
                    enabled: true,
                    items: vec![item("Nested", "nested", true, None)],
                }),
            ],
        };
        let menu = NativeMenu::build("test", &initial, &|_| None);
        let relabeled = ResolvedMenu {
            items: vec![
                item("Run again", "run", false, None),
                ResolvedMenuEntry::Separator,
                ResolvedMenuEntry::Submenu(ResolvedSubmenu {
                    label: "More...".to_string(),
                    icon: None,
                    enabled: false,
                    items: vec![item("Nested again", "nested", false, None)],
                }),
            ],
        };
        assert!(menu.structure_matches(&relabeled));
        let added = ResolvedMenu {
            items: vec![
                item("Fresh", "fresh", true, None),
                item("Run", "run", true, None),
                ResolvedMenuEntry::Separator,
                ResolvedMenuEntry::Submenu(ResolvedSubmenu {
                    label: "More".to_string(),
                    icon: None,
                    enabled: true,
                    items: vec![item("Nested", "nested", true, None)],
                }),
            ],
        };
        assert!(!menu.structure_matches(&added));
        let replaced_submenu = ResolvedMenu {
            items: vec![
                item("Run", "run", true, None),
                ResolvedMenuEntry::Separator,
                ResolvedMenuEntry::Submenu(ResolvedSubmenu {
                    label: "More".to_string(),
                    icon: None,
                    enabled: true,
                    items: vec![
                        item("Nested", "nested", true, None),
                        item("Other", "other", true, None),
                    ],
                }),
            ],
        };
        assert!(!menu.structure_matches(&replaced_submenu));
        let reordered = ResolvedMenu {
            items: vec![
                item("Run", "run", true, None),
                item("Later", "later", true, None),
                ResolvedMenuEntry::Separator,
            ],
        };
        assert!(!menu.structure_matches(&reordered));
        let rebuilt = NativeMenu::build("test", &added, &|_| None);
        assert!(rebuilt.structure_matches(&added));
        assert_eq!(
            rebuilt.tables.actions.get("test/0").map(String::as_str),
            Some("fresh")
        );
        assert_eq!(
            rebuilt.tables.actions.get("test/1").map(String::as_str),
            Some("run")
        );
        assert_eq!(
            rebuilt.tables.actions.get("test/3/0").map(String::as_str),
            Some("nested")
        );
        assert!(!rebuilt.tables.actions.contains_key("test/2"));
        let submenu_rebuilt = NativeMenu::build("test", &replaced_submenu, &|_| None);
        assert!(submenu_rebuilt.structure_matches(&replaced_submenu));
        assert_eq!(
            submenu_rebuilt
                .tables
                .actions
                .get("test/2/1")
                .map(String::as_str),
            Some("other")
        );
        let mut in_place = NativeMenu::build("test", &initial, &|_| None);
        in_place.sync("test", &relabeled, &|_| None, false);
        let NativeItem::Item(run) = in_place.tables.items.get("test/0").expect("run exists") else {
            panic!("run is an item");
        };
        assert_eq!(run.text(), "Run again");
        assert!(!run.is_enabled());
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
