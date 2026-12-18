use crate::node::Binding;
use spes_data::{Store, Template, Value};
use spes_input::KeyChord;

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct MenuLabelSegment {
    pub text: String,
    pub underlined: bool,
}

pub fn menu_label_segments(label: &str) -> Vec<MenuLabelSegment> {
    fn push(segments: &mut Vec<MenuLabelSegment>, character: char, underlined: bool) {
        if let Some(last) = segments.last_mut()
            && last.underlined == underlined
        {
            last.text.push(character);
            return;
        }
        segments.push(MenuLabelSegment {
            text: character.to_string(),
            underlined,
        });
    }
    let mut segments = Vec::new();
    let mut characters = label.chars();
    while let Some(character) = characters.next() {
        if character == '&' {
            match characters.next() {
                Some('&') => push(&mut segments, '&', false),
                Some(mnemonic) => push(&mut segments, mnemonic, true),
                None => {}
            }
        } else {
            push(&mut segments, character, false);
        }
    }
    segments
}

pub fn menu_label_plain(label: &str) -> String {
    menu_label_segments(label)
        .into_iter()
        .map(|segment| segment.text)
        .collect()
}

pub fn menu_mnemonic(label: &str) -> Option<char> {
    menu_label_segments(label)
        .iter()
        .find(|segment| segment.underlined)
        .and_then(|segment| segment.text.chars().next())
}

pub fn menu_first_char(label: &str) -> Option<char> {
    menu_label_plain(label).chars().next()
}

#[derive(Clone, Debug, PartialEq)]
pub struct Menu {
    items: Vec<MenuEntry>,
}

impl Menu {
    pub fn new(items: Vec<MenuEntry>) -> Self {
        assert!(!items.is_empty(), "a menu declares at least one entry");
        Self { items }
    }

    pub fn items(&self) -> &[MenuEntry] {
        &self.items
    }

    pub fn resolve(&self, store: &Store) -> ResolvedMenu {
        ResolvedMenu {
            items: resolve_entries(&self.items, store),
        }
    }
}

#[derive(Clone, Debug, PartialEq)]
pub enum MenuEntry {
    Item(MenuItemSpec),
    Separator,
    Submenu(SubmenuSpec),
}

#[derive(Clone, Debug, PartialEq)]
pub struct MenuItemSpec {
    label: Template,
    icon: Option<Template>,
    action: String,
    shortcut: Option<KeyChord>,
    enabled: Binding,
    checked: Option<Binding>,
}

impl MenuItemSpec {
    pub(crate) fn new(
        label: Template,
        icon: Option<Template>,
        action: String,
        shortcut: Option<KeyChord>,
        enabled: Binding,
        checked: Option<Binding>,
    ) -> Self {
        Self {
            label,
            icon,
            action,
            shortcut,
            enabled,
            checked,
        }
    }

    pub fn label(&self) -> &Template {
        &self.label
    }

    pub fn icon(&self) -> Option<&Template> {
        self.icon.as_ref()
    }

    pub fn action(&self) -> &str {
        &self.action
    }

    pub fn shortcut(&self) -> Option<&KeyChord> {
        self.shortcut.as_ref()
    }

    pub fn enabled(&self) -> &Binding {
        &self.enabled
    }

    pub fn checked(&self) -> Option<&Binding> {
        self.checked.as_ref()
    }
}

#[derive(Clone, Debug, PartialEq)]
pub struct SubmenuSpec {
    label: Template,
    icon: Option<Template>,
    enabled: Binding,
    items: Vec<MenuEntry>,
}

impl SubmenuSpec {
    pub(crate) fn new(
        label: Template,
        icon: Option<Template>,
        enabled: Binding,
        items: Vec<MenuEntry>,
    ) -> Self {
        assert!(!items.is_empty(), "a submenu declares at least one entry");
        Self {
            label,
            icon,
            enabled,
            items,
        }
    }

    pub fn label(&self) -> &Template {
        &self.label
    }

    pub fn icon(&self) -> Option<&Template> {
        self.icon.as_ref()
    }

    pub fn enabled(&self) -> &Binding {
        &self.enabled
    }

    pub fn items(&self) -> &[MenuEntry] {
        &self.items
    }
}

#[derive(Clone, Debug, PartialEq)]
pub struct ResolvedMenu {
    pub items: Vec<ResolvedMenuEntry>,
}

#[derive(Clone, Debug, PartialEq)]
pub enum ResolvedMenuEntry {
    Item(ResolvedMenuItem),
    Separator,
    Submenu(ResolvedSubmenu),
}

#[derive(Clone, Debug, PartialEq)]
pub struct ResolvedMenuItem {
    pub label: String,
    pub icon: Option<String>,
    pub action: String,
    pub shortcut: Option<KeyChord>,
    pub enabled: bool,
    pub checked: Option<bool>,
}

#[derive(Clone, Debug, PartialEq)]
pub struct ResolvedSubmenu {
    pub label: String,
    pub icon: Option<String>,
    pub enabled: bool,
    pub items: Vec<ResolvedMenuEntry>,
}

impl ResolvedMenu {
    pub fn find_action(&self, shortcut: &KeyChord) -> Option<&str> {
        fn search<'a>(entries: &'a [ResolvedMenuEntry], shortcut: &KeyChord) -> Option<&'a str> {
            for entry in entries {
                match entry {
                    ResolvedMenuEntry::Item(item) => {
                        if item.enabled && item.shortcut.as_ref() == Some(shortcut) {
                            return Some(&item.action);
                        }
                    }
                    ResolvedMenuEntry::Separator => {}
                    ResolvedMenuEntry::Submenu(submenu) if submenu.enabled => {
                        if let Some(action) = search(&submenu.items, shortcut) {
                            return Some(action);
                        }
                    }
                    ResolvedMenuEntry::Submenu(_) => {}
                }
            }
            None
        }
        search(&self.items, shortcut)
    }
}

fn resolve_entries(entries: &[MenuEntry], store: &Store) -> Vec<ResolvedMenuEntry> {
    entries
        .iter()
        .map(|entry| match entry {
            MenuEntry::Separator => ResolvedMenuEntry::Separator,
            MenuEntry::Item(item) => ResolvedMenuEntry::Item(ResolvedMenuItem {
                label: item.label.resolve(store),
                icon: item.icon.as_ref().map(|icon| icon.resolve(store)),
                action: item.action.clone(),
                shortcut: item.shortcut.clone(),
                enabled: item.enabled.resolve_scoped(store, None).as_bool(),
                checked: item
                    .checked
                    .as_ref()
                    .map(|binding| binding.resolve_scoped(store, None).as_bool()),
            }),
            MenuEntry::Submenu(submenu) => ResolvedMenuEntry::Submenu(ResolvedSubmenu {
                label: submenu.label.resolve(store),
                icon: submenu.icon.as_ref().map(|icon| icon.resolve(store)),
                enabled: submenu.enabled.resolve_scoped(store, None).as_bool(),
                items: resolve_entries(&submenu.items, store),
            }),
        })
        .collect()
}

pub(crate) fn parse_menu(table: &toml::map::Map<String, toml::Value>) -> Menu {
    for key in table.keys() {
        assert!(key == "items", "unknown menu property {key:?}");
    }
    let items = table
        .get("items")
        .expect("a menu defines its items")
        .as_array()
        .expect("menu items are an array of tables");
    Menu::new(parse_entries(items))
}

fn parse_entries(items: &[toml::Value]) -> Vec<MenuEntry> {
    items
        .iter()
        .map(|item| {
            let table = item.as_table().expect("a menu entry is a table");
            if let Some(separator) = table.get("separator") {
                assert_eq!(
                    table.len(),
                    1,
                    "a separator entry declares no other properties"
                );
                assert!(
                    separator.as_bool().expect("separator is a bool"),
                    "a separator entry is enabled"
                );
                return MenuEntry::Separator;
            }
            for key in table.keys() {
                assert!(
                    matches!(
                        key.as_str(),
                        "label" | "icon" | "action" | "shortcut" | "enabled" | "checked" | "items"
                    ),
                    "unknown menu item property {key:?}"
                );
            }
            let label = Template::parse(
                table
                    .get("label")
                    .expect("a menu item defines a label")
                    .as_str()
                    .expect("a menu label is a string template"),
            );
            let icon = table.get("icon").map(|value| {
                Template::parse(value.as_str().expect("a menu icon is a string template"))
            });
            let enabled = match table.get("enabled") {
                Some(value) => Binding::parse_toml(value),
                None => Binding::Literal(Value::Bool(true)),
            };
            if let Some(items) = table.get("items") {
                assert!(
                    !table.contains_key("action")
                        && !table.contains_key("shortcut")
                        && !table.contains_key("checked"),
                    "a submenu declares items instead of an action, shortcut or check state"
                );
                let items = items
                    .as_array()
                    .expect("submenu items are an array of tables");
                return MenuEntry::Submenu(SubmenuSpec::new(
                    label,
                    icon,
                    enabled,
                    parse_entries(items),
                ));
            }
            let action = table
                .get("action")
                .expect("a menu item defines an action")
                .as_str()
                .expect("a menu action is a string")
                .to_string();
            let shortcut = table
                .get("shortcut")
                .map(|value| KeyChord::parse(value.as_str().expect("a shortcut is a string")));
            let checked = table.get("checked").map(Binding::parse_toml);
            MenuEntry::Item(MenuItemSpec::new(
                label, icon, action, shortcut, enabled, checked,
            ))
        })
        .collect()
}
