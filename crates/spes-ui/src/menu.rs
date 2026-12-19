use super::{Ui, UiEvent, UiResources};
use crate::KeyChord;
use crate::input::{Key, KeyInput, KeyState, NamedKey, PointerEvent, PointerPhase};
use crate::pointer::PointerOutcome;
use spes_color::Color;
use spes_data::{Template, Value};
use spes_document::{
    Align, Background, Binding, BoxShadow, Dimension, Direction, Display, ImageBackground,
    ImageFit, Insets, Justify, Node, NodeId, Overflow, Position, ResolvedMenu, ResolvedMenuEntry,
    ResolvedMenuItem, ResolvedSubmenu, Role, StateStyles, Style, StyleLayer, StylePatch,
    TextDecoration, TextStyle, TextWrap, UnderlineStyle, menu_first_char, menu_label_plain,
    menu_label_segments, menu_mnemonic,
};
use spes_geometry::{Corners, Edges, Point, Rect, Size};
use spes_locale::{
    MESSAGE_EDIT_COPY, MESSAGE_EDIT_CUT, MESSAGE_EDIT_NO_SUGGESTIONS, MESSAGE_EDIT_PASTE,
    MESSAGE_EDIT_REDO, MESSAGE_EDIT_SELECT_ALL, MESSAGE_EDIT_UNDO,
};

const PANEL_WIDTH: f32 = 240.0;
const PANEL_PADDING: f32 = 6.0;
const ROW_HEIGHT: f32 = 28.0;
const SEPARATOR_HEIGHT: f32 = 9.0;
const MENU_MARGIN: f32 = 4.0;
const HOVER_OPEN_DELAY: f32 = 0.12;
const ICON_SIZE: f32 = 16.0;
const BAR_HEIGHT: f32 = 28.0;
const OVERLAY_Z_INDEX: i32 = 100_000;
const MENU_BAR_Z_INDEX: i32 = 90_000;
const BUILTIN_EDIT_SOURCE: &str = "\0spes-edit";

struct MenuRow {
    node: NodeId,
    entry_index: usize,
    action: Option<String>,
    submenu: Option<ResolvedSubmenu>,
    enabled: bool,
    mnemonic: Option<char>,
    first_char: Option<char>,
}

struct MenuPanel {
    panel: NodeId,
    scroll: NodeId,
    path: Vec<usize>,
    origin: Point,
    x: f32,
    rows: Vec<MenuRow>,
    parent_row: Option<NodeId>,
}

struct MenuHover {
    row: NodeId,
    since: f32,
}

#[derive(Clone, Copy, Debug, PartialEq)]
enum MenuAnchor {
    Fixed {
        position: Point,
        owner: Option<NodeId>,
    },
    BarEntry(usize),
}

pub(crate) struct MenuOverlay {
    root: NodeId,
    backdrop: NodeId,
    source: String,
    resolved: ResolvedMenu,
    anchor: MenuAnchor,
    color_scheme: spes_document::ColorScheme,
    high_contrast: bool,
    panels: Vec<MenuPanel>,
    previous_focus: Option<NodeId>,
    pending_submenu: Option<MenuHover>,
    hover_row: Option<NodeId>,
    bar_entry: Option<NodeId>,
}

#[derive(Clone)]
pub(crate) struct ClientMenuEntry {
    node: NodeId,
    index: usize,
    entry: ResolvedMenuEntry,
}

#[derive(Clone)]
pub(crate) struct ClientMenuBar {
    name: String,
    root: NodeId,
    resolved: ResolvedMenu,
    color_scheme: spes_document::ColorScheme,
    high_contrast: bool,
    entries: Vec<ClientMenuEntry>,
}

struct OverlaySpec {
    source: String,
    resolved: ResolvedMenu,
    anchor: MenuAnchor,
    paths: Vec<Vec<usize>>,
    positions: Vec<Point>,
    scrolls: Vec<Point>,
    previous_focus: Option<NodeId>,
    focus_path: Option<Vec<usize>>,
    hover_path: Option<Vec<usize>>,
    pending: Option<(Vec<usize>, f32)>,
}

fn resolve_menu_entries<'a>(
    resolved: &'a ResolvedMenu,
    path: &[usize],
) -> Option<&'a [ResolvedMenuEntry]> {
    let mut entries = resolved.items.as_slice();
    for &index in path {
        let ResolvedMenuEntry::Submenu(submenu) = entries.get(index)? else {
            return None;
        };
        entries = &submenu.items;
    }
    Some(entries)
}

fn row_entry_path(overlay: &MenuOverlay, node: NodeId) -> Option<Vec<usize>> {
    let panel = overlay
        .panels
        .iter()
        .find(|panel| panel.rows.iter().any(|row| row.node == node))?;
    let row = panel.rows.iter().find(|row| row.node == node)?;
    let mut path = panel.path.clone();
    path.push(row.entry_index);
    Some(path)
}

fn find_row_by_path<'a>(overlay: &'a MenuOverlay, path: &[usize]) -> Option<&'a MenuRow> {
    let (&last, prefix) = path.split_last()?;
    let panel = overlay
        .panels
        .iter()
        .find(|panel| panel.path.as_slice() == prefix)?;
    panel.rows.iter().find(|row| row.entry_index == last)
}

impl MenuOverlay {
    fn contains(&self, id: NodeId, document: &spes_document::Document) -> bool {
        if !document.contains(id) {
            return false;
        }
        let mut current = Some(id);
        while let Some(node) = current {
            if node == self.root {
                return true;
            }
            current = document.node(node).parent();
        }
        false
    }

    fn top_row(&self, id: NodeId) -> Option<&MenuRow> {
        self.panels.last()?.rows.iter().find(|row| row.node == id)
    }

    fn row_owner(&self, id: NodeId, document: &spes_document::Document) -> Option<(usize, usize)> {
        let mut current = Some(id);
        while let Some(candidate) = current {
            for (panel_index, panel) in self.panels.iter().enumerate() {
                if let Some(row_index) = panel.rows.iter().position(|row| row.node == candidate) {
                    return Some((panel_index, row_index));
                }
            }
            if candidate == self.root {
                break;
            }
            current = document.node(candidate).parent();
        }
        None
    }
}

struct MenuPalette {
    surface: Color,
    border: Color,
    shadow: Color,
    text: Color,
    disabled: Color,
    shortcut: Color,
    hover: Color,
}

impl MenuPalette {
    fn new(dark: bool, high_contrast: bool) -> Self {
        if high_contrast {
            return Self {
                surface: Color::from_rgba8(0, 0, 0, 255),
                border: Color::from_rgba8(255, 255, 255, 255),
                shadow: Color::from_rgba8(0, 0, 0, 0),
                text: Color::from_rgba8(255, 255, 255, 255),
                disabled: Color::from_rgba8(160, 160, 160, 255),
                shortcut: Color::from_rgba8(230, 230, 230, 255),
                hover: Color::from_rgba8(255, 255, 0, 255),
            };
        }
        if dark {
            Self {
                surface: Color::from_rgba8(32, 32, 38, 248),
                border: Color::from_rgba8(255, 255, 255, 26),
                shadow: Color::from_rgba8(0, 0, 0, 110),
                text: Color::from_rgba8(244, 244, 246, 255),
                disabled: Color::from_rgba8(244, 244, 246, 80),
                shortcut: Color::from_rgba8(244, 244, 246, 130),
                hover: Color::from_rgba8(255, 255, 255, 24),
            }
        } else {
            Self {
                surface: Color::from_rgba8(250, 250, 252, 250),
                border: Color::from_rgba8(0, 0, 0, 30),
                shadow: Color::from_rgba8(0, 0, 0, 50),
                text: Color::from_rgba8(24, 24, 28, 255),
                disabled: Color::from_rgba8(24, 24, 28, 90),
                shortcut: Color::from_rgba8(24, 24, 28, 130),
                hover: Color::from_rgba8(0, 0, 0, 20),
            }
        }
    }
}

fn entry_height(entry: &ResolvedMenuEntry) -> f32 {
    match entry {
        ResolvedMenuEntry::Separator => SEPARATOR_HEIGHT,
        ResolvedMenuEntry::Item(_) | ResolvedMenuEntry::Submenu(_) => ROW_HEIGHT,
    }
}

fn panel_height(entries: &[ResolvedMenuEntry]) -> f32 {
    PANEL_PADDING * 2.0 + 2.0 + entries.iter().map(entry_height).sum::<f32>()
}

fn clamp_panel(x: f32, y: f32, height: f32, viewport: Size) -> (f32, f32) {
    let max_x = (viewport.width - PANEL_WIDTH - MENU_MARGIN).max(0.0);
    let max_y = (viewport.height - height - MENU_MARGIN).max(0.0);
    let min_x = MENU_MARGIN.min(max_x);
    let min_y = MENU_MARGIN.min(max_y);
    (x.clamp(min_x, max_x), y.clamp(min_y, max_y))
}

fn state_layer(background: Color) -> StateStyles {
    StateStyles {
        hover: Some(Box::new(StyleLayer {
            patch: StylePatch {
                background: Some(Background::solid(background)),
                ..StylePatch::default()
            },
            bindings: Vec::new(),
            variable_bindings: Vec::new(),
        })),
        focus: Some(Box::new(StyleLayer {
            patch: StylePatch {
                background: Some(Background::solid(background)),
                ..StylePatch::default()
            },
            bindings: Vec::new(),
            variable_bindings: Vec::new(),
        })),
        ..StateStyles::default()
    }
}

fn text_style(color: Color, size: f32, flex_grow: f32) -> Style {
    Style {
        flex_grow,
        flex_shrink: 1.0,
        text: TextStyle {
            color,
            size,
            line_height: Some((size * 1.3).ceil()),
            wrap: TextWrap::None,
            ..TextStyle::default()
        },
        ..Style::default()
    }
}

fn segment_style(color: Color, size: f32, underlined: bool) -> Style {
    let mut style = text_style(color, size, 0.0);
    style.flex_shrink = 0.0;
    if underlined {
        style.text.decoration = TextDecoration {
            underline: UnderlineStyle::Single,
            ..TextDecoration::default()
        };
        style.text.decoration_color = Some(color);
    }
    style
}

fn add_label(
    document: &mut spes_document::Document,
    parent: NodeId,
    label: &str,
    color: Color,
    size: f32,
    prefix: Option<&str>,
) -> NodeId {
    let group = Node::new_container(None).with_style(Style {
        display: Display::Flex,
        direction: Direction::Row,
        align: Align::Center,
        flex_grow: 1.0,
        flex_shrink: 1.0,
        gap: 0.0,
        ..Style::default()
    });
    let group_id = document.add_node(parent, group);
    if let Some(prefix) = prefix {
        let node = Node::new_text(None, Template::literal(prefix))
            .with_style(segment_style(color, size, false));
        document.add_node(group_id, node);
    }
    for segment in menu_label_segments(label) {
        let node = Node::new_text(None, Template::literal(segment.text)).with_style(segment_style(
            color,
            size,
            segment.underlined,
        ));
        document.add_node(group_id, node);
    }
    group_id
}

fn add_icon(
    document: &mut spes_document::Document,
    parent: NodeId,
    icon: &str,
    enabled: bool,
) -> NodeId {
    let style = Style {
        width: Dimension::Length(ICON_SIZE),
        height: Dimension::Length(ICON_SIZE),
        flex_shrink: 0.0,
        background: Background::image(ImageBackground {
            source: icon.to_string(),
            fit: ImageFit::Contain,
            slice: Edges::ZERO,
        }),
        opacity: if enabled { 1.0 } else { 0.5 },
        ..Style::default()
    };
    let node = Node::new_container(None).with_style(style);
    document.add_node(parent, node)
}

struct PanelRequest<'a> {
    entries: &'a [ResolvedMenuEntry],
    path: Vec<usize>,
    position: Point,
    viewport: Size,
    parent_row: Option<NodeId>,
    owner: Option<NodeId>,
}

fn build_panel(
    document: &mut spes_document::Document,
    parent: NodeId,
    palette: &MenuPalette,
    request: PanelRequest<'_>,
) -> MenuPanel {
    let PanelRequest {
        entries,
        path,
        position,
        viewport,
        parent_row,
        owner,
    } = request;
    let content_height = panel_height(entries);
    let max_height =
        (viewport.height - MENU_MARGIN * 2.0).max(ROW_HEIGHT + PANEL_PADDING * 2.0 + 2.0);
    let height = content_height.min(max_height);
    let scrollable = content_height > height + 0.5;
    let (x, y) = clamp_panel(position.x, position.y, height, viewport);
    let panel_style = Style {
        display: Display::Flex,
        direction: Direction::Column,
        align: Align::Stretch,
        width: Dimension::Length(PANEL_WIDTH),
        height: Dimension::Length(height),
        background: Background::solid(palette.surface),
        border_width: Edges::all(1.0),
        border_color: spes_document::BorderColors::all(palette.border),
        radius: Corners::all(8.0),
        shadows: vec![BoxShadow {
            x: 0.0,
            y: 8.0,
            blur: 24.0,
            spread: 0.0,
            color: palette.shadow,
            inset: false,
        }],
        overflow: Overflow::Hidden,
        position: Position::Absolute,
        inset: Insets {
            top: Dimension::Length(y),
            left: Dimension::Length(x),
            ..Insets::default()
        },
        pointer: false,
        ..Style::default()
    };
    let panel_node = Node::new_container(None)
        .with_style(panel_style)
        .with_role(Some(Role::Menu))
        .with_popup_for(owner);
    let panel_id = document.add_node(parent, panel_node);
    let scroll_style = Style {
        display: Display::Flex,
        direction: Direction::Column,
        align: Align::Stretch,
        width: Dimension::Percent(100.0),
        height: Dimension::Percent(100.0),
        padding: Edges::all(PANEL_PADDING),
        overflow: if scrollable {
            Overflow::Scroll
        } else {
            Overflow::Hidden
        },
        pointer: true,
        ..Style::default()
    };
    let scroll_id = document.add_node(panel_id, Node::new_container(None).with_style(scroll_style));
    let mut rows = Vec::new();
    for (entry_index, entry) in entries.iter().enumerate() {
        match entry {
            ResolvedMenuEntry::Separator => {
                let style = Style {
                    width: Dimension::Percent(100.0),
                    height: Dimension::Length(1.0),
                    margin: Edges::new(4.0, 0.0, 4.0, 0.0),
                    background: Background::solid(palette.border),
                    flex_shrink: 0.0,
                    ..Style::default()
                };
                let separator = Node::new_container(None).with_style(style);
                document.add_node(scroll_id, separator);
            }
            ResolvedMenuEntry::Item(item) => {
                let plain = menu_label_plain(&item.label);
                let mnemonic = menu_mnemonic(&item.label);
                let first_char = menu_first_char(&item.label);
                let prefix = if item.checked == Some(true) {
                    Some("✓ ")
                } else if item.checked.is_some() {
                    Some("  ")
                } else {
                    None
                };
                let label_color = if item.enabled {
                    palette.text
                } else {
                    palette.disabled
                };
                let row_style = Style {
                    display: Display::Flex,
                    direction: Direction::Row,
                    align: Align::Center,
                    justify: Justify::SpaceBetween,
                    gap: 8.0,
                    width: Dimension::Percent(100.0),
                    height: Dimension::Length(ROW_HEIGHT),
                    flex_shrink: 0.0,
                    padding: Edges::new(0.0, 10.0, 0.0, 10.0),
                    pointer: item.enabled,
                    focus_ring_width: 0.0,
                    ..Style::default()
                };
                let shortcut_text = item.shortcut.as_ref().map(shortcut_label);
                let mut node = Node::new_container(None)
                    .with_style(row_style)
                    .with_states(if item.enabled {
                        state_layer(palette.hover)
                    } else {
                        StateStyles::default()
                    })
                    .with_focusable(item.enabled)
                    .with_role(Some(Role::MenuItem))
                    .with_label(Some(Template::literal(plain)))
                    .with_access_key(mnemonic.map(|character| character.to_string()))
                    .with_keyboard_shortcut(shortcut_text);
                if let Some(checked) = item.checked {
                    node = node.with_checked(Some(Binding::Literal(Value::Bool(checked))));
                }
                if !item.enabled {
                    node = node.with_disabled(Binding::Literal(Value::Bool(true)));
                }
                let row_id = document.add_node(scroll_id, node);
                if let Some(icon) = &item.icon {
                    add_icon(document, row_id, icon, item.enabled);
                }
                add_label(document, row_id, &item.label, label_color, 14.0, prefix);
                if let Some(shortcut) = &item.shortcut {
                    let shortcut_node =
                        Node::new_text(None, Template::literal(shortcut_label(shortcut)))
                            .with_style(text_style(palette.shortcut, 12.0, 0.0));
                    document.add_node(row_id, shortcut_node);
                }
                rows.push(MenuRow {
                    node: row_id,
                    entry_index,
                    action: Some(item.action.clone()),
                    submenu: None,
                    enabled: item.enabled,
                    mnemonic,
                    first_char,
                });
            }
            ResolvedMenuEntry::Submenu(submenu) => {
                let plain = menu_label_plain(&submenu.label);
                let mnemonic = menu_mnemonic(&submenu.label);
                let first_char = menu_first_char(&submenu.label);
                let label_color = if submenu.enabled {
                    palette.text
                } else {
                    palette.disabled
                };
                let row_style = Style {
                    display: Display::Flex,
                    direction: Direction::Row,
                    align: Align::Center,
                    justify: Justify::SpaceBetween,
                    gap: 8.0,
                    width: Dimension::Percent(100.0),
                    height: Dimension::Length(ROW_HEIGHT),
                    flex_shrink: 0.0,
                    padding: Edges::new(0.0, 10.0, 0.0, 10.0),
                    pointer: submenu.enabled,
                    focus_ring_width: 0.0,
                    ..Style::default()
                };
                let mut node = Node::new_container(None)
                    .with_style(row_style)
                    .with_states(if submenu.enabled {
                        state_layer(palette.hover)
                    } else {
                        StateStyles::default()
                    })
                    .with_focusable(submenu.enabled)
                    .with_role(Some(Role::MenuItem))
                    .with_label(Some(Template::literal(plain)))
                    .with_has_popup(true)
                    .with_access_key(mnemonic.map(|character| character.to_string()))
                    .with_expanded(Some(Binding::Literal(Value::Bool(false))));
                if !submenu.enabled {
                    node = node.with_disabled(Binding::Literal(Value::Bool(true)));
                }
                let row_id = document.add_node(scroll_id, node);
                if let Some(icon) = &submenu.icon {
                    add_icon(document, row_id, icon, submenu.enabled);
                }
                add_label(document, row_id, &submenu.label, label_color, 14.0, None);
                let arrow_node = Node::new_text(None, Template::literal("▸"))
                    .with_style(text_style(palette.shortcut, 12.0, 0.0));
                document.add_node(row_id, arrow_node);
                rows.push(MenuRow {
                    node: row_id,
                    entry_index,
                    action: None,
                    submenu: Some(submenu.clone()),
                    enabled: submenu.enabled,
                    mnemonic,
                    first_char,
                });
            }
        }
    }
    MenuPanel {
        panel: panel_id,
        scroll: scroll_id,
        path,
        origin: position,
        x,
        rows,
        parent_row,
    }
}

fn shortcut_label(shortcut: &KeyChord) -> String {
    shortcut.to_string()
}

fn overlay_root_node() -> Node {
    Node::new_container(None).with_style(Style {
        display: Display::Flex,
        position: Position::Fixed,
        z_index: Some(OVERLAY_Z_INDEX),
        inset: Insets {
            top: Dimension::Length(0.0),
            left: Dimension::Length(0.0),
            ..Insets::default()
        },
        width: Dimension::Percent(100.0),
        height: Dimension::Percent(100.0),
        pointer: false,
        overflow: Overflow::Visible,
        ..Style::default()
    })
}

fn backdrop_node(top: f32) -> Node {
    Node::new_container(None).with_style(Style {
        display: Display::Flex,
        position: Position::Absolute,
        inset: Insets {
            top: Dimension::Length(top),
            left: Dimension::Length(0.0),
            ..Insets::default()
        },
        width: Dimension::Percent(100.0),
        height: Dimension::Percent(100.0),
        pointer: true,
        ..Style::default()
    })
}

fn chars_match(left: char, right: char) -> bool {
    left.to_lowercase().eq(right.to_lowercase())
}

fn row_matches_mnemonic(row: &MenuRow, character: char) -> bool {
    row.mnemonic
        .is_some_and(|mnemonic| chars_match(mnemonic, character))
}

fn row_matches_first(row: &MenuRow, character: char) -> bool {
    row.first_char
        .is_some_and(|first| chars_match(first, character))
}

impl Ui {
    pub fn menu_state(&self, name: &str) -> Option<ResolvedMenu> {
        self.document
            .menu(name)
            .map(|menu| menu.resolve(&self.store))
    }

    pub fn app_menu_state(&self) -> Option<ResolvedMenu> {
        self.document
            .app_menu()
            .and_then(|name| self.menu_state(name))
    }

    pub fn menu_open(&self) -> bool {
        self.menu_overlay.is_some()
    }

    pub fn menu_icon(&self, name: &str) -> Option<spes_image::ImageData> {
        let handle = self.resources();
        let mut resources = handle
            .lock()
            .expect("ui resources are not borrowed recursively");
        resources.images.image_data(name)
    }

    pub fn open_menu(&mut self, name: &str, position: Point) -> bool {
        self.with_resources(|ui, resources| ui.open_menu_with(resources, name, position))
    }

    pub(crate) fn open_menu_with(
        &mut self,
        resources: &mut UiResources,
        name: &str,
        position: Point,
    ) -> bool {
        self.open_menu_owned_with(resources, name, position, None)
    }

    fn open_menu_owned_with(
        &mut self,
        resources: &mut UiResources,
        name: &str,
        position: Point,
        owner: Option<NodeId>,
    ) -> bool {
        self.update_with(resources);
        self.open_named_menu_with(
            resources,
            name,
            MenuAnchor::Fixed { position, owner },
            Vec::new(),
        )
    }

    fn open_named_menu_with(
        &mut self,
        resources: &mut UiResources,
        name: &str,
        anchor: MenuAnchor,
        path: Vec<usize>,
    ) -> bool {
        let Some(resolved) = self.menu_state(name) else {
            return false;
        };
        if self.menu_overlay.is_some() {
            self.close_menu_with(resources);
        }
        let previous_focus = self.focused;
        let spec = OverlaySpec {
            source: name.to_string(),
            resolved,
            anchor,
            paths: vec![path],
            positions: Vec::new(),
            scrolls: Vec::new(),
            previous_focus,
            focus_path: None,
            hover_path: None,
            pending: None,
        };
        if !self.install_overlay_with(spec) {
            return false;
        }
        self.update_with(resources);
        true
    }

    fn install_overlay_with(&mut self, spec: OverlaySpec) -> bool {
        self.remove_select_overlay();
        self.remove_date_overlay();
        let Some(first_path) = spec.paths.first() else {
            return false;
        };
        if resolve_menu_entries(&spec.resolved, first_path).is_none_or(|entries| entries.is_empty())
        {
            return false;
        }
        let bar_entry_node = match spec.anchor {
            MenuAnchor::BarEntry(index) => self.menu_bar.as_ref().and_then(|bar| {
                bar.entries
                    .iter()
                    .find(|entry| entry.index == index)
                    .map(|entry| entry.node)
            }),
            MenuAnchor::Fixed { .. } => None,
        };
        if matches!(spec.anchor, MenuAnchor::BarEntry(_)) && bar_entry_node.is_none() {
            return false;
        }
        let anchor_owner = match spec.anchor {
            MenuAnchor::Fixed { owner, .. } => owner,
            MenuAnchor::BarEntry(_) => None,
        };
        let top_position = match spec.anchor {
            MenuAnchor::Fixed { position, .. } => position,
            MenuAnchor::BarEntry(_) => {
                if let Some(position) = spec.positions.first() {
                    *position
                } else {
                    let node = bar_entry_node.expect("the client menu bar entry exists");
                    let bounds = *self
                        .layout
                        .visual_bounds(node)
                        .expect("the client menu bar entry has layout bounds");
                    Point::new(bounds.origin.x, bounds.bottom() + 2.0)
                }
            }
        };
        let palette = MenuPalette::new(
            self.color_scheme == spes_document::ColorScheme::Dark,
            self.high_contrast,
        );
        let root = self.document.root();
        let overlay_root = self.document.add_node(root, overlay_root_node());
        let top = if self.menu_bar.is_some() {
            BAR_HEIGHT
        } else {
            0.0
        };
        let backdrop = self.document.add_node(overlay_root, backdrop_node(top));
        if let Some(entry) = bar_entry_node {
            assert!(
                self.document.contains(entry),
                "the client menu bar entry exists before its menu opens"
            );
            self.set_expanded_binding(entry, true);
        }
        let mut panels: Vec<MenuPanel> = Vec::new();
        let mut pending_scrolls = Vec::new();
        for (depth, path) in spec.paths.iter().enumerate() {
            let Some(entries) = resolve_menu_entries(&spec.resolved, path) else {
                break;
            };
            if entries.is_empty() {
                break;
            }
            let parent_row = if depth == 0 {
                None
            } else {
                let parent_path = &path[..path.len() - 1];
                let entry_index = *path.last().expect("a nested menu path names its row");
                let Some(parent_panel) = panels.iter().find(|panel| panel.path == parent_path)
                else {
                    break;
                };
                let Some(row) = parent_panel
                    .rows
                    .iter()
                    .find(|row| row.entry_index == entry_index)
                else {
                    break;
                };
                if !row.enabled || row.submenu.is_none() {
                    break;
                }
                Some(row.node)
            };
            let position = if depth == 0 {
                top_position
            } else {
                spec.positions.get(depth).copied().unwrap_or_else(|| {
                    Point::new(
                        panels[depth - 1].x + PANEL_WIDTH - 4.0,
                        panels[depth - 1].origin.y,
                    )
                })
            };
            let owner = if depth == 0 {
                bar_entry_node.or(anchor_owner)
            } else {
                parent_row
            };
            let panel = build_panel(
                &mut self.document,
                overlay_root,
                &palette,
                PanelRequest {
                    entries,
                    path: path.clone(),
                    position,
                    viewport: self.viewport,
                    parent_row,
                    owner,
                },
            );
            if let Some(offset) = spec.scrolls.get(depth).copied()
                && offset != Point::ZERO
            {
                pending_scrolls.push((panel.scroll, offset));
            }
            if let Some(row) = parent_row {
                self.set_expanded_binding(row, true);
            }
            panels.push(panel);
        }
        if panels.is_empty() {
            self.document.remove_node(overlay_root);
            return false;
        }
        self.menu_scroll_restore = pending_scrolls;
        let mut overlay = MenuOverlay {
            root: overlay_root,
            backdrop,
            source: spec.source,
            resolved: spec.resolved,
            anchor: spec.anchor,
            color_scheme: self.color_scheme,
            high_contrast: self.high_contrast,
            panels,
            previous_focus: spec.previous_focus,
            pending_submenu: None,
            hover_row: None,
            bar_entry: bar_entry_node,
        };
        let focus_node = spec
            .focus_path
            .as_deref()
            .and_then(|path| find_row_by_path(&overlay, path))
            .filter(|row| row.enabled)
            .map(|row| row.node)
            .or_else(|| {
                overlay
                    .panels
                    .last()
                    .and_then(|panel| panel.rows.iter().find(|row| row.enabled))
                    .map(|row| row.node)
            });
        overlay.hover_row = spec
            .hover_path
            .as_deref()
            .and_then(|path| find_row_by_path(&overlay, path))
            .map(|row| row.node);
        overlay.pending_submenu = spec.pending.and_then(|(path, since)| {
            find_row_by_path(&overlay, &path).map(|row| MenuHover {
                row: row.node,
                since,
            })
        });
        self.menu_overlay = Some(overlay);
        self.focused = focus_node;
        self.focus_visible = false;
        self.focus_ring_dirty = true;
        true
    }

    pub(crate) fn sync_menu_overlay_with(&mut self, resources: &mut UiResources) {
        let Some(overlay) = self.menu_overlay.as_ref() else {
            return;
        };
        if overlay.source == BUILTIN_EDIT_SOURCE {
            let stale_theme = overlay.color_scheme != self.color_scheme
                || overlay.high_contrast != self.high_contrast;
            if stale_theme {
                self.close_menu_with(resources);
            }
            return;
        }
        let Some(resolved) = self.menu_state(&overlay.source) else {
            self.close_menu_with(resources);
            return;
        };
        let bar_entry = match overlay.anchor {
            MenuAnchor::BarEntry(index) => self.menu_bar.as_ref().and_then(|bar| {
                bar.entries
                    .iter()
                    .find(|entry| entry.index == index)
                    .map(|entry| entry.node)
            }),
            MenuAnchor::Fixed { .. } => None,
        };
        if matches!(overlay.anchor, MenuAnchor::BarEntry(_)) && bar_entry.is_none() {
            self.close_menu_with(resources);
            return;
        }
        if resolved == overlay.resolved
            && overlay.color_scheme == self.color_scheme
            && overlay.high_contrast == self.high_contrast
        {
            if let MenuAnchor::BarEntry(_) = overlay.anchor {
                let node = bar_entry.expect("the bar entry exists");
                let previous = overlay.bar_entry;
                if previous != Some(node) {
                    if let Some(old) = previous
                        && self.document.contains(old)
                    {
                        self.set_expanded_binding(old, false);
                    }
                    if let Some(overlay) = self.menu_overlay.as_mut() {
                        overlay.bar_entry = Some(node);
                    }
                    self.set_expanded_binding(node, true);
                }
            }
            return;
        }
        let overlay = self.menu_overlay.take().expect("the overlay is open");
        let focus_path = self.focused.and_then(|id| row_entry_path(&overlay, id));
        let hover_path = overlay
            .hover_row
            .and_then(|id| row_entry_path(&overlay, id));
        let pending = overlay
            .pending_submenu
            .as_ref()
            .and_then(|hover| row_entry_path(&overlay, hover.row).map(|path| (path, hover.since)));
        let paths = overlay
            .panels
            .iter()
            .map(|panel| panel.path.clone())
            .collect();
        let positions = overlay.panels.iter().map(|panel| panel.origin).collect();
        let scrolls = overlay
            .panels
            .iter()
            .map(|panel| {
                self.scrolls
                    .get(&panel.scroll)
                    .map_or(Point::ZERO, |state| state.offset)
            })
            .collect();
        let previous_focus = overlay.previous_focus;
        let source = overlay.source;
        let anchor = overlay.anchor;
        if self.document.contains(overlay.root) {
            self.document.remove_node(overlay.root);
        }
        self.install_overlay_with(OverlaySpec {
            source,
            resolved,
            anchor,
            paths,
            positions,
            scrolls,
            previous_focus,
            focus_path,
            hover_path,
            pending,
        });
    }

    pub fn open_context_menu(&mut self, point: Point) -> bool {
        self.with_resources(|ui, resources| {
            ui.update_with(resources);
            let Some(hit) = ui.hit_node_any(point) else {
                return false;
            };
            let mut current = Some(hit);
            let mut editable = None;
            while let Some(id) = current {
                let node = ui.document.node(id);
                if let Some(name) = node.context_menu() {
                    let name = name.to_string();
                    return ui.open_menu_owned_with(resources, &name, point, Some(id));
                }
                if editable.is_none() && node.role().is_text_input() && ui.is_editable_enabled(id) {
                    editable = Some(id);
                }
                current = node.parent();
            }
            let Some(id) = editable else {
                return false;
            };
            if ui.focused != Some(id) {
                ui.set_focus_with(resources, Some(id));
            }
            if !ui.editor_has_selection(id) {
                ui.editor_click(resources, id, point, 1);
            }
            ui.open_editing_menu_with(resources, id, point)
        })
    }

    fn editing_command_shortcut(key: &str) -> KeyChord {
        let modifier = if cfg!(target_os = "macos") {
            "super"
        } else {
            "ctrl"
        };
        KeyChord::parse(&format!("{modifier}+{key}"))
    }

    fn editing_menu(&self, id: NodeId) -> ResolvedMenu {
        let role = self.document.node(id).role();
        let password = role.is_password();
        let has_selection = self.editor_has_selection(id);
        let localizer = self.store.localizer();
        let item = |message: &str, action: &str, enabled: bool, shortcut: Option<KeyChord>| {
            ResolvedMenuEntry::Item(ResolvedMenuItem {
                label: localizer.message(message),
                icon: None,
                action: action.to_string(),
                shortcut,
                enabled,
                checked: None,
            })
        };
        let mut items = Vec::new();
        if let Some(issue_index) = self.spelling_issue_index_at_caret(id)
            && let Some(issue) = self
                .spell_issues
                .get(&id)
                .and_then(|issues| issues.get(issue_index))
        {
            if issue.suggestions().is_empty() {
                items.push(item(
                    MESSAGE_EDIT_NO_SUGGESTIONS,
                    &format!("{}{issue_index}:", crate::spell::MENU_SPELL_ACTION_PREFIX),
                    false,
                    None,
                ));
            } else {
                for (suggestion_index, suggestion) in issue.suggestions().iter().enumerate() {
                    items.push(ResolvedMenuEntry::Item(ResolvedMenuItem {
                        label: suggestion.clone(),
                        icon: None,
                        action: format!(
                            "{}{issue_index}:{suggestion_index}",
                            crate::spell::MENU_SPELL_ACTION_PREFIX
                        ),
                        shortcut: None,
                        enabled: true,
                        checked: None,
                    }));
                }
            }
            items.push(ResolvedMenuEntry::Separator);
        }
        items.extend([
            item(
                MESSAGE_EDIT_UNDO,
                "undo",
                self.can_undo(),
                Some(Self::editing_command_shortcut("z")),
            ),
            item(
                MESSAGE_EDIT_REDO,
                "redo",
                self.can_redo(),
                Some(Self::editing_command_shortcut("y")),
            ),
            ResolvedMenuEntry::Separator,
            item(
                MESSAGE_EDIT_CUT,
                "cut",
                !password && has_selection,
                Some(Self::editing_command_shortcut("x")),
            ),
            item(
                MESSAGE_EDIT_COPY,
                "copy",
                !password && has_selection,
                Some(Self::editing_command_shortcut("c")),
            ),
            item(
                MESSAGE_EDIT_PASTE,
                "paste",
                true,
                Some(Self::editing_command_shortcut("v")),
            ),
            item(
                MESSAGE_EDIT_SELECT_ALL,
                "select_all",
                true,
                Some(Self::editing_command_shortcut("a")),
            ),
        ]);
        ResolvedMenu { items }
    }

    fn open_editing_menu_with(
        &mut self,
        resources: &mut UiResources,
        id: NodeId,
        position: Point,
    ) -> bool {
        if !self.document.contains(id) || !self.is_editable_enabled(id) {
            return false;
        }
        let resolved = self.editing_menu(id);
        if self.menu_overlay.is_some() {
            self.close_menu_with(resources);
        }
        let previous_focus = self.focused;
        let spec = OverlaySpec {
            source: BUILTIN_EDIT_SOURCE.to_string(),
            resolved,
            anchor: MenuAnchor::Fixed {
                position,
                owner: Some(id),
            },
            paths: vec![Vec::new()],
            positions: Vec::new(),
            scrolls: Vec::new(),
            previous_focus,
            focus_path: None,
            hover_path: None,
            pending: None,
        };
        if !self.install_overlay_with(spec) {
            return false;
        }
        self.update_with(resources);
        true
    }

    pub fn close_menu(&mut self) {
        self.with_resources(|ui, resources| ui.close_menu_with(resources));
    }

    pub(crate) fn close_menu_with(&mut self, resources: &mut UiResources) {
        let Some(overlay) = self.menu_overlay.take() else {
            return;
        };
        if let Some(entry) = overlay.bar_entry
            && self.document.contains(entry)
        {
            self.document
                .set_expanded(entry, Some(Binding::Literal(Value::Bool(false))));
        }
        if self.document.contains(overlay.root) {
            self.document.remove_node(overlay.root);
        }
        self.update_with(resources);
        let old = self.focused;
        if let Some(previous) = overlay.previous_focus
            && self.document.contains(previous)
            && self.is_focusable_node(previous)
        {
            self.focused = Some(previous);
            self.focus_visible = false;
            self.focus_ring_dirty = true;
            self.apply_state_change(resources, &[old, Some(previous)]);
        } else {
            self.focused = None;
            self.focus_visible = false;
            self.focus_ring_dirty = old.is_some();
            if self.focus_ring_dirty {
                self.apply_state_change(resources, &[old]);
            }
        }
    }

    fn focus_menu_row(&mut self, resources: &mut UiResources, row: NodeId) {
        let old = self.focused;
        self.cancel_preedit_for(old);
        self.focused = Some(row);
        self.focus_visible = false;
        self.focus_ring_dirty = true;
        self.apply_state_change(resources, &[old, Some(row)]);
        self.scroll_into_view(resources, row);
    }

    fn set_expanded_binding(&mut self, node: NodeId, expanded: bool) {
        if self.document.contains(node) {
            self.document
                .set_expanded(node, Some(Binding::Literal(Value::Bool(expanded))));
        }
    }

    fn open_submenu_with(&mut self, resources: &mut UiResources, row_node: NodeId) -> bool {
        let Some((panel_index, row_index)) = self
            .menu_overlay
            .as_ref()
            .and_then(|overlay| overlay.row_owner(row_node, &self.document))
        else {
            return false;
        };
        let (submenu, panel_x, parent_path, entry_index, panel_count) = {
            let overlay = self.menu_overlay.as_ref().expect("the overlay is open");
            let panel = &overlay.panels[panel_index];
            let row = &panel.rows[row_index];
            if !row.enabled {
                return false;
            }
            let Some(submenu) = row.submenu.clone() else {
                return false;
            };
            (
                submenu,
                panel.x,
                panel.path.clone(),
                row.entry_index,
                overlay.panels.len(),
            )
        };
        if panel_count >= 8 {
            return false;
        }
        if panel_count > panel_index + 1 {
            self.truncate_panels_with(resources, panel_index + 1);
        }
        let palette = MenuPalette::new(
            self.color_scheme == spes_document::ColorScheme::Dark,
            self.high_contrast,
        );
        let row_bounds = self
            .layout
            .visual_bounds(row_node)
            .expect("the menu row has layout bounds");
        let right = panel_x + PANEL_WIDTH - 4.0;
        let left = panel_x - PANEL_WIDTH + 4.0;
        let right_fits = right + PANEL_WIDTH <= self.viewport.width - MENU_MARGIN;
        let left_fits = left >= MENU_MARGIN;
        let x = if right_fits {
            right
        } else if left_fits {
            left
        } else {
            (self.viewport.width - PANEL_WIDTH - MENU_MARGIN).max(MENU_MARGIN)
        };
        let position = Point::new(x, row_bounds.origin.y);
        let overlay_root = self
            .menu_overlay
            .as_ref()
            .expect("the overlay is open")
            .root;
        let mut child_path = parent_path;
        child_path.push(entry_index);
        let panel = build_panel(
            &mut self.document,
            overlay_root,
            &palette,
            PanelRequest {
                entries: &submenu.items,
                path: child_path,
                position,
                viewport: self.viewport,
                parent_row: Some(row_node),
                owner: Some(row_node),
            },
        );
        let first_row = panel
            .rows
            .iter()
            .find(|row| row.enabled)
            .map(|row| row.node);
        self.set_expanded_binding(row_node, true);
        self.menu_overlay
            .as_mut()
            .expect("the overlay is open")
            .panels
            .push(panel);
        if let Some(overlay) = self.menu_overlay.as_mut() {
            overlay.pending_submenu = None;
            overlay.hover_row = Some(row_node);
        }
        self.update_with(resources);
        if let Some(row) = first_row {
            self.focus_menu_row(resources, row);
        }
        true
    }

    fn truncate_panels_with(&mut self, resources: &mut UiResources, keep: usize) {
        let mut removed = Vec::new();
        if let Some(overlay) = self.menu_overlay.as_mut() {
            while overlay.panels.len() > keep {
                let panel = overlay.panels.pop().expect("a child panel exists");
                removed.push(panel);
            }
        }
        if removed.is_empty() {
            return;
        }
        let mut closed_rows = Vec::new();
        for panel in removed {
            closed_rows.push(panel.parent_row);
            if self.document.contains(panel.panel) {
                self.document.remove_node(panel.panel);
            }
        }
        for row in closed_rows.into_iter().flatten() {
            self.set_expanded_binding(row, false);
        }
        self.update_with(resources);
    }

    fn close_submenu_with(&mut self, resources: &mut UiResources) -> bool {
        let parent_row = {
            let Some(overlay) = self.menu_overlay.as_mut() else {
                return false;
            };
            if overlay.panels.len() <= 1 {
                return false;
            }
            let panel = overlay.panels.pop().expect("a child panel exists");
            if self.document.contains(panel.panel) {
                self.document.remove_node(panel.panel);
            }
            panel.parent_row
        };
        if let Some(row) = parent_row {
            self.set_expanded_binding(row, false);
        }
        if let Some(overlay) = self.menu_overlay.as_mut() {
            overlay.pending_submenu = None;
        }
        self.update_with(resources);
        if let Some(row) = parent_row
            && self.document.contains(row)
        {
            self.focus_menu_row(resources, row);
        }
        true
    }

    fn activate_menu_row_with(&mut self, resources: &mut UiResources, row: NodeId) {
        let Some(overlay) = self.menu_overlay.as_ref() else {
            return;
        };
        let Some(entry) = overlay.top_row(row) else {
            return;
        };
        if !entry.enabled {
            return;
        }
        if entry.submenu.is_some() {
            self.open_submenu_with(resources, row);
            return;
        }
        let action = entry.action.clone();
        self.close_menu_with(resources);
        if let Some(action) = action {
            self.invoke_action_with(resources, &action, None);
        }
    }

    pub(crate) fn menu_shortcut(&self, input: &KeyInput) -> Option<String> {
        if input.state != KeyState::Pressed || input.repeat {
            return None;
        }
        let chord = KeyChord::new(input.key.clone(), input.modifiers);
        for menu in self.document.menus().values() {
            let resolved = menu.resolve(&self.store);
            if let Some(action) = resolved.find_action(&chord) {
                return Some(action.to_string());
            }
        }
        None
    }

    fn active_menu_rows(&self) -> Option<(Vec<NodeId>, Vec<MenuRow>, Option<NodeId>)> {
        let overlay = self.menu_overlay.as_ref()?;
        let panel = overlay.panels.last()?;
        let rows = panel
            .rows
            .iter()
            .map(|row| MenuRow {
                node: row.node,
                entry_index: row.entry_index,
                action: row.action.clone(),
                submenu: row.submenu.clone(),
                enabled: row.enabled,
                mnemonic: row.mnemonic,
                first_char: row.first_char,
            })
            .collect::<Vec<_>>();
        let nodes = rows.iter().map(|row| row.node).collect();
        Some((nodes, rows, self.focused))
    }

    fn focus_matching_menu_row(
        &mut self,
        resources: &mut UiResources,
        character: char,
        mnemonic_only: bool,
        activate: bool,
    ) -> bool {
        let Some((_, rows, focused)) = self.active_menu_rows() else {
            return false;
        };
        let mnemonic_match = rows
            .iter()
            .find(|row| row.enabled && row_matches_mnemonic(row, character))
            .map(|row| row.node);
        let target = if let Some(node) = mnemonic_match {
            Some(node)
        } else if mnemonic_only {
            None
        } else {
            let enabled: Vec<&MenuRow> = rows.iter().filter(|row| row.enabled).collect();
            if enabled.is_empty() {
                None
            } else {
                let start = focused
                    .and_then(|id| enabled.iter().position(|row| row.node == id))
                    .map_or(0, |index| index + 1);
                enabled
                    .iter()
                    .cycle()
                    .skip(start)
                    .take(enabled.len())
                    .find(|row| row_matches_first(row, character))
                    .map(|row| row.node)
            }
        };
        let Some(target) = target else {
            return false;
        };
        if activate {
            self.focus_menu_row(resources, target);
            self.activate_menu_row_with(resources, target);
        } else {
            self.focus_menu_row(resources, target);
        }
        true
    }

    pub(crate) fn menu_key_with(
        &mut self,
        resources: &mut UiResources,
        input: KeyInput,
    ) -> Option<UiEvent> {
        if input.state != KeyState::Pressed {
            return None;
        }
        if input.repeat {
            return None;
        }
        match input.key {
            Key::Named(NamedKey::Escape) => {
                if !self.close_submenu_with(resources) {
                    self.close_menu_with(resources);
                }
                None
            }
            Key::Named(NamedKey::ArrowUp) => {
                self.move_menu_focus(resources, true);
                None
            }
            Key::Named(NamedKey::ArrowDown) => {
                self.move_menu_focus(resources, false);
                None
            }
            Key::Named(NamedKey::Home) => {
                self.focus_menu_edge(resources, false);
                None
            }
            Key::Named(NamedKey::End) => {
                self.focus_menu_edge(resources, true);
                None
            }
            Key::Named(NamedKey::ArrowRight) => {
                let active = self.active_menu_row();
                let has_submenu = active
                    .and_then(|row| {
                        self.menu_overlay
                            .as_ref()
                            .and_then(|overlay| overlay.top_row(row))
                    })
                    .is_some_and(|row| row.submenu.is_some());
                if has_submenu {
                    if let Some(row) = active {
                        self.open_submenu_with(resources, row);
                    }
                } else if self
                    .menu_overlay
                    .as_ref()
                    .is_some_and(|overlay| overlay.panels.len() == 1)
                {
                    self.switch_bar_menu_with(resources, 1);
                }
                None
            }
            Key::Named(NamedKey::ArrowLeft) => {
                if !self.close_submenu_with(resources) && !self.switch_bar_menu_with(resources, -1)
                {
                    self.close_menu_with(resources);
                }
                None
            }
            Key::Named(NamedKey::Enter | NamedKey::Space) => {
                if let Some(row) = self.active_menu_row() {
                    self.activate_menu_row_with(resources, row);
                }
                None
            }
            Key::Character(text) if !input.modifiers.control && !input.modifiers.super_key => {
                let mut characters = text.chars();
                if let (Some(character), None) = (characters.next(), characters.next()) {
                    if input.modifiers.alt {
                        self.focus_matching_menu_row(resources, character, true, true);
                    } else {
                        self.focus_matching_menu_row(resources, character, false, false);
                    }
                }
                None
            }
            _ => None,
        }
    }

    fn active_menu_row(&self) -> Option<NodeId> {
        let overlay = self.menu_overlay.as_ref()?;
        let focused = self.focused?;
        overlay
            .top_row(focused)
            .filter(|row| row.enabled)
            .map(|row| row.node)
    }

    fn switch_bar_menu_with(&mut self, resources: &mut UiResources, delta: isize) -> bool {
        let Some(overlay) = self.menu_overlay.as_ref() else {
            return false;
        };
        let MenuAnchor::BarEntry(current) = overlay.anchor else {
            return false;
        };
        let Some(bar) = self.menu_bar.as_ref() else {
            return false;
        };
        let candidates: Vec<usize> = bar
            .entries
            .iter()
            .filter_map(|entry| match &entry.entry {
                ResolvedMenuEntry::Submenu(submenu) if submenu.enabled => Some(entry.index),
                _ => None,
            })
            .collect();
        if candidates.is_empty() {
            return true;
        }
        let position = candidates
            .iter()
            .position(|index| *index == current)
            .unwrap_or(0);
        let next = (position as isize + delta).rem_euclid(candidates.len() as isize) as usize;
        let index = candidates[next];
        if index == current {
            return true;
        }
        let name = bar.name.clone();
        let _ =
            self.open_named_menu_with(resources, &name, MenuAnchor::BarEntry(index), vec![index]);
        true
    }

    pub(crate) fn menu_expand_with(&mut self, resources: &mut UiResources, id: NodeId) -> bool {
        if self
            .menu_bar
            .as_ref()
            .is_some_and(|bar| bar.entries.iter().any(|entry| entry.node == id))
        {
            if self
                .menu_overlay
                .as_ref()
                .is_some_and(|overlay| overlay.bar_entry == Some(id))
            {
                return true;
            }
            return self.handle_bar_click_with(resources, id);
        }
        let Some(overlay) = self.menu_overlay.as_ref() else {
            return false;
        };
        let Some(row) = overlay.top_row(id) else {
            return false;
        };
        if !row.enabled || row.submenu.is_none() {
            return false;
        }
        let child_open = overlay
            .panels
            .iter()
            .any(|panel| panel.parent_row == Some(id));
        if child_open {
            return true;
        }
        self.open_submenu_with(resources, id)
    }

    pub(crate) fn menu_collapse_with(&mut self, resources: &mut UiResources, id: NodeId) -> bool {
        if self
            .menu_overlay
            .as_ref()
            .is_some_and(|overlay| overlay.bar_entry == Some(id))
        {
            self.close_menu_with(resources);
            return true;
        }
        let child_panel = self.menu_overlay.as_ref().and_then(|overlay| {
            overlay
                .panels
                .iter()
                .position(|panel| panel.parent_row == Some(id))
        });
        let Some(panel_index) = child_panel else {
            return false;
        };
        self.truncate_panels_with(resources, panel_index);
        if self.document.contains(id)
            && self
                .menu_overlay
                .as_ref()
                .is_some_and(|overlay| overlay.top_row(id).is_some())
        {
            self.focus_menu_row(resources, id);
        }
        true
    }

    pub(crate) fn context_menu_for_node_with(
        &mut self,
        resources: &mut UiResources,
        id: NodeId,
    ) -> bool {
        if !self.document.contains(id) {
            return false;
        }
        if let Some(name) = self.document.node(id).context_menu().map(str::to_string) {
            let position = self
                .layout
                .visual_bounds(id)
                .map_or(Point::new(MENU_MARGIN, BAR_HEIGHT + MENU_MARGIN), |rect| {
                    Point::new(rect.origin.x, rect.bottom())
                });
            return self.open_menu_owned_with(resources, &name, position, Some(id));
        }
        let mut current = Some(id);
        let mut editable = None;
        while let Some(candidate) = current {
            let node = self.document.node(candidate);
            if node.role().is_text_input() && self.is_editable_enabled(candidate) {
                editable = Some(candidate);
                break;
            }
            current = node.parent();
        }
        let Some(editable) = editable else {
            return false;
        };
        let position = self
            .layout
            .visual_bounds(editable)
            .map_or(Point::new(MENU_MARGIN, BAR_HEIGHT + MENU_MARGIN), |rect| {
                Point::new(rect.origin.x, rect.bottom())
            });
        if self.focused != Some(editable) {
            self.set_focus_with(resources, Some(editable));
        }
        self.open_editing_menu_with(resources, editable, position)
    }

    fn move_menu_focus(&mut self, resources: &mut UiResources, reverse: bool) {
        let Some(overlay) = self.menu_overlay.as_ref() else {
            return;
        };
        let Some(panel) = overlay.panels.last() else {
            return;
        };
        let enabled: Vec<NodeId> = panel
            .rows
            .iter()
            .filter(|row| row.enabled)
            .map(|row| row.node)
            .collect();
        if enabled.is_empty() {
            return;
        }
        let next = match self
            .focused
            .and_then(|id| enabled.iter().position(|row| *row == id))
        {
            Some(index) if reverse => enabled[(index + enabled.len() - 1) % enabled.len()],
            Some(index) => enabled[(index + 1) % enabled.len()],
            None if reverse => enabled[enabled.len() - 1],
            None => enabled[0],
        };
        self.focus_menu_row(resources, next);
    }

    fn focus_menu_edge(&mut self, resources: &mut UiResources, end: bool) {
        let Some(overlay) = self.menu_overlay.as_ref() else {
            return;
        };
        let Some(panel) = overlay.panels.last() else {
            return;
        };
        let enabled: Vec<NodeId> = panel
            .rows
            .iter()
            .filter(|row| row.enabled)
            .map(|row| row.node)
            .collect();
        let Some(&target) = enabled.get(if end {
            enabled.len().saturating_sub(1)
        } else {
            0
        }) else {
            return;
        };
        self.focus_menu_row(resources, target);
    }

    fn hover_menu_pointer(
        &mut self,
        resources: &mut UiResources,
        event: &PointerEvent,
        target: Option<NodeId>,
    ) {
        if event.phase != PointerPhase::Moved {
            return;
        }
        if self
            .pointers
            .get(&event.pointer)
            .is_some_and(|state| state.active)
        {
            return;
        }
        let Some((panel_index, row_index)) = target.and_then(|id| {
            self.menu_overlay
                .as_ref()
                .and_then(|overlay| overlay.row_owner(id, &self.document))
        }) else {
            if let Some(overlay) = self.menu_overlay.as_mut() {
                overlay.hover_row = None;
                overlay.pending_submenu = None;
            }
            return;
        };
        let row_node = {
            let overlay = self.menu_overlay.as_ref().expect("the overlay is open");
            if overlay.hover_row == Some(overlay.panels[panel_index].rows[row_index].node) {
                return;
            }
            overlay.panels[panel_index].rows[row_index].node
        };
        let (enabled, submenu, child_open, child_count) = {
            let overlay = self.menu_overlay.as_ref().expect("the overlay is open");
            let row = &overlay.panels[panel_index].rows[row_index];
            let child_open = overlay
                .panels
                .get(panel_index + 1)
                .is_some_and(|child| child.parent_row == Some(row.node));
            (
                row.enabled,
                row.submenu.is_some(),
                child_open,
                overlay.panels.len(),
            )
        };
        {
            let overlay = self.menu_overlay.as_mut().expect("the overlay is open");
            overlay.hover_row = Some(row_node);
            overlay.pending_submenu = None;
        }
        if child_count > panel_index + 1 && !child_open {
            self.truncate_panels_with(resources, panel_index + 1);
        }
        if !enabled {
            return;
        }
        if self.focused != Some(row_node) {
            self.focus_menu_row(resources, row_node);
        }
        if !submenu {
            if self
                .menu_overlay
                .as_ref()
                .is_some_and(|overlay| overlay.panels.len() > panel_index + 1)
            {
                self.truncate_panels_with(resources, panel_index + 1);
            }
            return;
        }
        if child_open {
            return;
        }
        let now = self.motion_time();
        if self
            .menu_overlay
            .as_ref()
            .is_some_and(|overlay| overlay.panels.len() > panel_index + 1)
        {
            self.open_submenu_with(resources, row_node);
        } else if let Some(overlay) = self.menu_overlay.as_mut() {
            overlay.pending_submenu = Some(MenuHover {
                row: row_node,
                since: now,
            });
        }
    }

    pub(crate) fn advance_menu_with(&mut self, resources: &mut UiResources) -> bool {
        let due = self
            .menu_overlay
            .as_ref()
            .and_then(|overlay| overlay.pending_submenu.as_ref())
            .is_some_and(|hover| self.motion_time() >= hover.since + HOVER_OPEN_DELAY);
        if !due {
            return false;
        }
        let Some(row) = self
            .menu_overlay
            .as_mut()
            .and_then(|overlay| overlay.pending_submenu.take())
            .map(|hover| hover.row)
        else {
            return false;
        };
        self.open_submenu_with(resources, row)
    }

    pub(crate) fn menu_pending(&self) -> bool {
        self.menu_overlay
            .as_ref()
            .is_some_and(|overlay| overlay.pending_submenu.is_some())
    }

    pub(crate) fn apply_menu_scroll_restore(&mut self) -> bool {
        if self.menu_scroll_restore.is_empty() {
            return false;
        }
        let pending = std::mem::take(&mut self.menu_scroll_restore);
        let mut changed = false;
        for (scroll_id, offset) in pending {
            if !self.document.contains(scroll_id) {
                continue;
            }
            let Some(state) = self.scrolls.get_mut(&scroll_id) else {
                continue;
            };
            if state.scroll_to(offset) {
                let target = state.offset;
                if self.layout.set_scroll_offset(scroll_id, target) {
                    changed = true;
                }
            }
        }
        if changed {
            self.layout.refresh_scrolled(&self.document);
        }
        changed
    }

    pub(crate) fn handle_menu_pointer(
        &mut self,
        resources: &mut UiResources,
        event: PointerEvent,
        mut outcome: PointerOutcome,
    ) -> PointerOutcome {
        if event.phase == PointerPhase::Moved
            && !self
                .pointers
                .get(&event.pointer)
                .is_some_and(|state| state.active)
            && let Some(target) = outcome.target
            && let Some(bar) = self.menu_bar.as_ref()
            && let Some(entry) = bar.entries.iter().find(|entry| entry.node == target)
        {
            let current = self
                .menu_overlay
                .as_ref()
                .and_then(|overlay| match overlay.anchor {
                    MenuAnchor::BarEntry(index) => Some(index),
                    MenuAnchor::Fixed { .. } => None,
                });
            if current == Some(entry.index) {
                return PointerOutcome {
                    target: None,
                    events: outcome.events,
                };
            }
            let switchable = matches!(
                &entry.entry,
                ResolvedMenuEntry::Submenu(submenu) if submenu.enabled
            );
            if switchable {
                let name = bar.name.clone();
                let index = entry.index;
                self.open_named_menu_with(
                    resources,
                    &name,
                    MenuAnchor::BarEntry(index),
                    vec![index],
                );
                return PointerOutcome {
                    target: None,
                    events: outcome.events,
                };
            }
        }
        let backdrop = self
            .menu_overlay
            .as_ref()
            .expect("the menu overlay is open")
            .backdrop;
        let hover_target = outcome.target;
        self.hover_menu_pointer(resources, &event, hover_target);
        let bar = self.menu_bar.clone();
        let mut clicked = None;
        let mut bar_click = None;
        outcome.events.retain(|event| match event {
            UiEvent::Click(id) if self.overlay_contains(*id) => {
                clicked = Some(*id);
                false
            }
            UiEvent::Click(id)
                if bar
                    .as_ref()
                    .is_some_and(|bar| bar.entries.iter().any(|entry| entry.node == *id)) =>
            {
                bar_click = Some(*id);
                false
            }
            UiEvent::Pointer {
                target: Some(target),
                ..
            } if self.overlay_contains(*target) => false,
            UiEvent::FocusChanged(Some(target)) if self.overlay_contains(*target) => false,
            _ => true,
        });
        if let Some(id) = bar_click {
            self.handle_bar_click_with(resources, id);
        } else if let Some(id) = clicked {
            if id == backdrop {
                self.close_menu_with(resources);
            } else {
                let (action, submenu) = self
                    .menu_overlay
                    .as_ref()
                    .and_then(|overlay| overlay.top_row(id))
                    .map_or((None, false), |row| {
                        (row.action.clone(), row.submenu.is_some())
                    });
                if submenu {
                    self.open_submenu_with(resources, id);
                } else if let Some(action) = action {
                    self.close_menu_with(resources);
                    self.invoke_action_with(resources, &action, None);
                } else {
                    self.close_menu_with(resources);
                }
            }
        }
        PointerOutcome {
            target: None,
            events: outcome.events,
        }
    }

    fn handle_bar_click_with(&mut self, resources: &mut UiResources, node: NodeId) -> bool {
        let Some(bar) = self.menu_bar.clone() else {
            return false;
        };
        let Some(entry) = bar.entries.iter().find(|entry| entry.node == node).cloned() else {
            return false;
        };
        match entry.entry {
            ResolvedMenuEntry::Separator => false,
            ResolvedMenuEntry::Item(item) => {
                if !item.enabled {
                    return false;
                }
                if self.menu_overlay.is_some() {
                    self.close_menu_with(resources);
                }
                self.invoke_action_with(resources, &item.action, None);
                true
            }
            ResolvedMenuEntry::Submenu(submenu) => {
                if !submenu.enabled {
                    return false;
                }
                if self
                    .menu_overlay
                    .as_ref()
                    .is_some_and(|overlay| overlay.bar_entry == Some(node))
                {
                    self.close_menu_with(resources);
                    return true;
                }
                self.open_named_menu_with(
                    resources,
                    &bar.name,
                    MenuAnchor::BarEntry(entry.index),
                    vec![entry.index],
                )
            }
        }
    }

    pub(crate) fn handle_menu_trigger(
        &mut self,
        resources: &mut UiResources,
        outcome: PointerOutcome,
    ) -> PointerOutcome {
        let mut trigger = None;
        for event in &outcome.events {
            if let UiEvent::Click(id) = event {
                if self
                    .menu_bar
                    .as_ref()
                    .is_some_and(|bar| bar.entries.iter().any(|entry| entry.node == *id))
                {
                    trigger = Some((*id, None));
                    break;
                }
                if self.document.contains(*id)
                    && let Some(name) = self.document.node(*id).menu()
                {
                    trigger = Some((*id, Some(name.to_string())));
                    break;
                }
            }
        }
        if let Some((id, name)) = trigger {
            if let Some(name) = name {
                let position = self
                    .layout
                    .visual_bounds(id)
                    .map_or(Point::new(8.0, 8.0), |rect| {
                        Point::new(rect.origin.x, rect.bottom() + 2.0)
                    });
                self.open_menu_owned_with(resources, &name, position, Some(id));
            } else {
                self.handle_bar_click_with(resources, id);
            }
        }
        outcome
    }

    pub(crate) fn menu_click_with(&mut self, resources: &mut UiResources, id: NodeId) -> bool {
        if self
            .menu_bar
            .as_ref()
            .is_some_and(|bar| bar.entries.iter().any(|entry| entry.node == id))
        {
            return self.handle_bar_click_with(resources, id);
        }
        if self.menu_overlay.as_ref().is_some_and(|overlay| {
            overlay.contains(id, &self.document)
                && overlay.top_row(id).is_some()
                && overlay.top_row(id).is_some_and(|row| row.enabled)
        }) {
            self.activate_menu_row_with(resources, id);
            return true;
        }
        false
    }

    pub(crate) fn overlay_contains(&self, id: NodeId) -> bool {
        self.menu_overlay
            .as_ref()
            .is_some_and(|overlay| overlay.contains(id, &self.document))
            || self.select_overlay_contains(id)
            || self.date_overlay_contains(id)
    }

    pub(crate) fn overlay_root(&self) -> Option<NodeId> {
        self.menu_overlay
            .as_ref()
            .map(|overlay| overlay.root)
            .or_else(|| self.select_overlay.as_ref().map(|overlay| overlay.root))
            .or_else(|| self.date_overlay_root())
    }

    pub(crate) fn sync_client_menu_bar(&mut self) {
        if let Some(bar) = self.menu_bar.as_ref()
            && !self.document.contains(bar.root)
        {
            self.menu_bar = None;
        }
        if !self.client_menu_bar_enabled {
            if let Some(bar) = self.menu_bar.take()
                && self.document.contains(bar.root)
            {
                self.document.remove_node(bar.root);
            }
            return;
        }
        let Some(name) = self.document.app_menu().map(str::to_string) else {
            if let Some(bar) = self.menu_bar.take()
                && self.document.contains(bar.root)
            {
                self.document.remove_node(bar.root);
            }
            return;
        };
        let resolved = self
            .menu_state(&name)
            .unwrap_or_else(|| panic!("the application menu {name:?} resolves"));
        if let Some(bar) = self.menu_bar.as_ref()
            && bar.name == name
            && bar.resolved == resolved
            && bar.color_scheme == self.color_scheme
            && bar.high_contrast == self.high_contrast
            && self.document.contains(bar.root)
        {
            return;
        }
        if let Some(bar) = self.menu_bar.take()
            && self.document.contains(bar.root)
        {
            self.document.remove_node(bar.root);
        }
        let palette = MenuPalette::new(
            self.color_scheme == spes_document::ColorScheme::Dark,
            self.high_contrast,
        );
        let bar_style = Style {
            display: Display::Flex,
            direction: Direction::Row,
            align: Align::Center,
            gap: 2.0,
            padding: Edges::new(0.0, 4.0, 0.0, 4.0),
            width: Dimension::Percent(100.0),
            height: Dimension::Length(BAR_HEIGHT),
            position: Position::Fixed,
            z_index: Some(MENU_BAR_Z_INDEX),
            inset: Insets {
                top: Dimension::Length(0.0),
                left: Dimension::Length(0.0),
                ..Insets::default()
            },
            background: Background::solid(palette.surface),
            border_width: Edges::ZERO,
            overflow: Overflow::Hidden,
            pointer: false,
            ..Style::default()
        };
        let root = self.document.root();
        let bar_root = self.document.add_node(
            root,
            Node::new_container(None)
                .with_style(bar_style)
                .with_role(Some(Role::MenuBar)),
        );
        let separator_style = Style {
            position: Position::Absolute,
            width: Dimension::Percent(100.0),
            height: Dimension::Length(1.0),
            inset: Insets {
                top: Dimension::Length(BAR_HEIGHT - 1.0),
                left: Dimension::Length(0.0),
                ..Insets::default()
            },
            background: Background::solid(palette.border),
            ..Style::default()
        };
        self.document.add_node(
            bar_root,
            Node::new_container(None).with_style(separator_style),
        );
        let mut entries = Vec::new();
        for (index, entry) in resolved.items.iter().enumerate() {
            let (label, enabled) = match entry {
                ResolvedMenuEntry::Separator => continue,
                ResolvedMenuEntry::Item(item) => (item.label.as_str(), item.enabled),
                ResolvedMenuEntry::Submenu(submenu) => (submenu.label.as_str(), submenu.enabled),
            };
            let plain = menu_label_plain(label);
            let mnemonic = menu_mnemonic(label);
            let label_color = if enabled {
                palette.text
            } else {
                palette.disabled
            };
            let row_style = Style {
                display: Display::Flex,
                direction: Direction::Row,
                align: Align::Center,
                height: Dimension::Length(22.0),
                padding: Edges::new(0.0, 8.0, 0.0, 8.0),
                radius: Corners::all(4.0),
                pointer: enabled,
                focus_ring_width: 0.0,
                flex_shrink: 0.0,
                ..Style::default()
            };
            let mut node = Node::new_container(None)
                .with_style(row_style)
                .with_states(if enabled {
                    state_layer(palette.hover)
                } else {
                    StateStyles::default()
                })
                .with_focusable(enabled)
                .with_role(Some(Role::MenuItem))
                .with_label(Some(Template::literal(plain)))
                .with_access_key(mnemonic.map(|character| character.to_string()));
            if matches!(entry, ResolvedMenuEntry::Submenu(_)) {
                node = node
                    .with_has_popup(true)
                    .with_expanded(Some(Binding::Literal(Value::Bool(false))));
            }
            if let ResolvedMenuEntry::Item(item) = entry
                && let Some(shortcut) = &item.shortcut
            {
                node = node.with_keyboard_shortcut(Some(shortcut_label(shortcut)));
            }
            if !enabled {
                node = node.with_disabled(Binding::Literal(Value::Bool(true)));
            }
            let node_id = self.document.add_node(bar_root, node);
            add_label(&mut self.document, node_id, label, label_color, 13.0, None);
            entries.push(ClientMenuEntry {
                node: node_id,
                index,
                entry: entry.clone(),
            });
        }
        self.menu_bar = Some(ClientMenuBar {
            name,
            root: bar_root,
            resolved,
            color_scheme: self.color_scheme,
            high_contrast: self.high_contrast,
            entries,
        });
    }

    pub fn set_client_menu_bar(&mut self, enabled: bool) {
        self.with_resources(|ui, resources| {
            ui.client_menu_bar_enabled = enabled;
            ui.sync_client_menu_bar();
            ui.update_with(resources);
        });
    }

    pub fn client_menu_bar_enabled(&self) -> bool {
        self.client_menu_bar_enabled
    }

    pub fn client_menu_bar_visible(&self) -> bool {
        self.menu_bar.is_some()
    }

    pub fn open_menu_bar(&mut self) -> bool {
        self.with_resources(|ui, resources| {
            ui.update_with(resources);
            let Some(bar) = ui.menu_bar.clone() else {
                return false;
            };
            let first_submenu = bar.entries.iter().find(|entry| match &entry.entry {
                ResolvedMenuEntry::Submenu(submenu) => submenu.enabled,
                _ => false,
            });
            if let Some(entry) = first_submenu {
                return ui.open_named_menu_with(
                    resources,
                    &bar.name,
                    MenuAnchor::BarEntry(entry.index),
                    vec![entry.index],
                );
            }
            ui.open_named_menu_with(
                resources,
                &bar.name,
                MenuAnchor::Fixed {
                    position: Point::new(MENU_MARGIN, BAR_HEIGHT + 2.0),
                    owner: None,
                },
                Vec::new(),
            )
        })
    }

    pub(crate) fn menu_bar_mnemonic_with(
        &mut self,
        resources: &mut UiResources,
        input: &KeyInput,
    ) -> bool {
        if !self.client_menu_bar_enabled
            || !input.modifiers.alt
            || input.modifiers.control
            || input.modifiers.super_key
        {
            return false;
        }
        let Key::Character(text) = &input.key else {
            return false;
        };
        let mut characters = text.chars();
        let (Some(character), None) = (characters.next(), characters.next()) else {
            return false;
        };
        let Some(index) = self.menu_bar.as_ref().and_then(|bar| {
            bar.entries.iter().position(|entry| {
                let (label, enabled) = match &entry.entry {
                    ResolvedMenuEntry::Separator => return false,
                    ResolvedMenuEntry::Item(item) => (item.label.as_str(), item.enabled),
                    ResolvedMenuEntry::Submenu(submenu) => {
                        (submenu.label.as_str(), submenu.enabled)
                    }
                };
                enabled
                    && menu_mnemonic(label).is_some_and(|mnemonic| chars_match(mnemonic, character))
            })
        }) else {
            return false;
        };
        let node = self
            .menu_bar
            .as_ref()
            .expect("the client menu bar exists")
            .entries[index]
            .node;
        self.handle_bar_click_with(resources, node)
    }

    pub fn menu_bar_bounds(&self) -> Option<(NodeId, Rect)> {
        let bar = self.menu_bar.as_ref()?;
        let bounds = self.layout.visual_bounds(bar.root)?;
        Some((bar.root, *bounds))
    }
}
