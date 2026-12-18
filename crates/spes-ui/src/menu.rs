use super::{Ui, UiEvent, UiResources};
use crate::input::{Key, KeyInput, KeyState, NamedKey};
use crate::pointer::PointerOutcome;
use spes_color::Color;
use spes_data::{Template, Value};
use spes_document::{
    Align, Background, Binding, BoxShadow, Dimension, Direction, Display, Insets, Node, NodeId,
    Overflow, Position, ResolvedMenu, ResolvedMenuEntry, ResolvedSubmenu, Role, StateStyles, Style,
    StyleLayer, StylePatch, TextStyle, TextWrap,
};
use spes_geometry::{Corners, Edges, Point, Size};
use spes_input::{KeyChord, PointerEvent};

const PANEL_WIDTH: f32 = 240.0;
const PANEL_PADDING: f32 = 6.0;
const ROW_HEIGHT: f32 = 28.0;
const SEPARATOR_HEIGHT: f32 = 9.0;

struct MenuRow {
    node: NodeId,
    action: Option<String>,
    submenu: Option<ResolvedSubmenu>,
    enabled: bool,
    offset_y: f32,
}

struct MenuPanel {
    panel: NodeId,
    x: f32,
    y: f32,
    rows: Vec<MenuRow>,
    parent_row: Option<NodeId>,
}

pub(crate) struct MenuOverlay {
    root: NodeId,
    backdrop: NodeId,
    panels: Vec<MenuPanel>,
    previous_focus: Option<NodeId>,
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
    fn new(dark: bool) -> Self {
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
    let max_x = (viewport.width - PANEL_WIDTH).max(0.0);
    let max_y = (viewport.height - height).max(0.0);
    (x.clamp(0.0, max_x), y.clamp(0.0, max_y))
}

fn state_layer(background: Color) -> StateStyles {
    StateStyles {
        hover: Some(StyleLayer {
            patch: StylePatch {
                background: Some(Background::Solid(background)),
                ..StylePatch::default()
            },
            bindings: Vec::new(),
        }),
        focus: Some(StyleLayer {
            patch: StylePatch {
                background: Some(Background::Solid(background)),
                ..StylePatch::default()
            },
            bindings: Vec::new(),
        }),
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

struct PanelRequest<'a> {
    entries: &'a [ResolvedMenuEntry],
    position: Point,
    viewport: Size,
    parent_row: Option<NodeId>,
}

fn build_panel(
    document: &mut spes_document::Document,
    parent: NodeId,
    palette: &MenuPalette,
    request: PanelRequest<'_>,
) -> MenuPanel {
    let PanelRequest {
        entries,
        position,
        viewport,
        parent_row,
    } = request;
    let height = panel_height(entries);
    let (x, y) = clamp_panel(position.x, position.y, height, viewport);
    let panel_style = Style {
        display: Display::Flex,
        direction: Direction::Column,
        align: Align::Stretch,
        width: Dimension::Length(PANEL_WIDTH),
        height: Dimension::Length(height),
        padding: Edges::all(PANEL_PADDING),
        background: Background::Solid(palette.surface),
        border_width: Edges::all(1.0),
        border_color: palette.border,
        radius: Corners::all(8.0),
        shadows: vec![BoxShadow {
            x: 0.0,
            y: 8.0,
            blur: 24.0,
            spread: 0.0,
            color: palette.shadow,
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
        .with_role(Some(Role::Menu));
    let panel_id = document.add_node(parent, panel_node);
    let mut rows = Vec::new();
    let mut offset = PANEL_PADDING;
    for entry in entries {
        match entry {
            ResolvedMenuEntry::Separator => {
                let style = Style {
                    width: Dimension::Percent(100.0),
                    height: Dimension::Length(1.0),
                    margin: Edges::new(4.0, 0.0, 4.0, 0.0),
                    background: Background::Solid(palette.border),
                    flex_shrink: 0.0,
                    ..Style::default()
                };
                let separator = Node::new_container(None).with_style(style);
                document.add_node(panel_id, separator);
                offset += SEPARATOR_HEIGHT;
            }
            ResolvedMenuEntry::Item(item) => {
                let label = if item.checked == Some(true) {
                    format!("✓ {}", item.label)
                } else if item.checked.is_some() {
                    format!("  {}", item.label)
                } else {
                    item.label.clone()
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
                    justify: spes_document::Justify::SpaceBetween,
                    gap: 8.0,
                    width: Dimension::Percent(100.0),
                    height: Dimension::Length(ROW_HEIGHT),
                    flex_shrink: 0.0,
                    padding: Edges::new(0.0, 10.0, 0.0, 10.0),
                    pointer: item.enabled,
                    focus_ring_width: 0.0,
                    ..Style::default()
                };
                let mut node = Node::new_container(None)
                    .with_style(row_style)
                    .with_states(if item.enabled {
                        state_layer(palette.hover)
                    } else {
                        StateStyles::default()
                    })
                    .with_focusable(item.enabled)
                    .with_role(Some(Role::MenuItem))
                    .with_label(Some(Template::literal(item.label.clone())));
                if let Some(checked) = item.checked {
                    node = node.with_checked(Some(Binding::Literal(Value::Bool(checked))));
                }
                if !item.enabled {
                    node = node.with_disabled(Binding::Literal(Value::Bool(true)));
                }
                let row_id = document.add_node(panel_id, node);
                let label_node = Node::new_text(None, Template::literal(label))
                    .with_style(text_style(label_color, 14.0, 1.0));
                document.add_node(row_id, label_node);
                if let Some(shortcut) = &item.shortcut {
                    let shortcut_node =
                        Node::new_text(None, Template::literal(shortcut_label(shortcut)))
                            .with_style(text_style(palette.shortcut, 12.0, 0.0));
                    document.add_node(row_id, shortcut_node);
                }
                rows.push(MenuRow {
                    node: row_id,
                    action: Some(item.action.clone()),
                    submenu: None,
                    enabled: item.enabled,
                    offset_y: offset,
                });
                offset += ROW_HEIGHT;
            }
            ResolvedMenuEntry::Submenu(submenu) => {
                let label_color = if submenu.enabled {
                    palette.text
                } else {
                    palette.disabled
                };
                let row_style = Style {
                    display: Display::Flex,
                    direction: Direction::Row,
                    align: Align::Center,
                    justify: spes_document::Justify::SpaceBetween,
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
                    .with_label(Some(Template::literal(submenu.label.clone())))
                    .with_expanded(Some(Binding::Literal(Value::Bool(false))));
                if !submenu.enabled {
                    node = node.with_disabled(Binding::Literal(Value::Bool(true)));
                }
                let row_id = document.add_node(panel_id, node);
                let label_node = Node::new_text(None, Template::literal(submenu.label.clone()))
                    .with_style(text_style(label_color, 14.0, 1.0));
                document.add_node(row_id, label_node);
                let arrow_node = Node::new_text(None, Template::literal("▸"))
                    .with_style(text_style(palette.shortcut, 12.0, 0.0));
                document.add_node(row_id, arrow_node);
                rows.push(MenuRow {
                    node: row_id,
                    action: None,
                    submenu: Some(submenu.clone()),
                    enabled: submenu.enabled,
                    offset_y: offset,
                });
                offset += ROW_HEIGHT;
            }
        }
    }
    MenuPanel {
        panel: panel_id,
        x,
        y,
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
        position: Position::Absolute,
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

fn backdrop_node() -> Node {
    Node::new_container(None).with_style(Style {
        display: Display::Flex,
        position: Position::Absolute,
        inset: Insets {
            top: Dimension::Length(0.0),
            left: Dimension::Length(0.0),
            ..Insets::default()
        },
        width: Dimension::Percent(100.0),
        height: Dimension::Percent(100.0),
        pointer: true,
        ..Style::default()
    })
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

    pub fn open_menu(&mut self, name: &str, position: Point) -> bool {
        self.with_resources(|ui, resources| ui.open_menu_with(resources, name, position))
    }

    pub(crate) fn open_menu_with(
        &mut self,
        resources: &mut UiResources,
        name: &str,
        position: Point,
    ) -> bool {
        self.update_with(resources);
        let Some(menu) = self.document.menu(name) else {
            return false;
        };
        let resolved = menu.resolve(&self.store);
        self.open_resolved_menu_with(resources, &resolved, position)
    }

    pub(crate) fn open_resolved_menu_with(
        &mut self,
        resources: &mut UiResources,
        menu: &ResolvedMenu,
        position: Point,
    ) -> bool {
        if menu.items.is_empty() {
            return false;
        }
        if self.menu_overlay.is_some() {
            self.close_menu_with(resources);
        }
        let previous_focus = self.focused;
        let palette = MenuPalette::new(self.color_scheme == spes_document::ColorScheme::Dark);
        let root = self.document.root();
        let overlay_root = self.document.add_node(root, overlay_root_node());
        let backdrop_palette = backdrop_node();
        let backdrop = self.document.add_node(overlay_root, backdrop_palette);
        let panel = build_panel(
            &mut self.document,
            overlay_root,
            &palette,
            PanelRequest {
                entries: &menu.items,
                position,
                viewport: self.viewport,
                parent_row: None,
            },
        );
        let first_row = panel
            .rows
            .iter()
            .find(|row| row.enabled)
            .map(|row| row.node);
        self.menu_overlay = Some(MenuOverlay {
            root: overlay_root,
            backdrop,
            panels: vec![panel],
            previous_focus,
        });
        self.update_with(resources);
        if let Some(row) = first_row {
            self.focus_menu_row(resources, row);
        }
        true
    }

    pub fn open_context_menu(&mut self, point: Point) -> bool {
        self.with_resources(|ui, resources| {
            ui.update_with(resources);
            let Some(hit) = ui.hit_node_any(point) else {
                return false;
            };
            let mut current = Some(hit);
            while let Some(id) = current {
                let node = ui.document.node(id);
                if let Some(name) = node.context_menu() {
                    let name = name.to_string();
                    return ui.open_menu_with(resources, &name, point);
                }
                current = node.parent();
            }
            false
        })
    }

    pub fn close_menu(&mut self) {
        self.with_resources(|ui, resources| ui.close_menu_with(resources));
    }

    pub(crate) fn close_menu_with(&mut self, resources: &mut UiResources) {
        let Some(overlay) = self.menu_overlay.take() else {
            return;
        };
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
    }

    fn open_submenu_with(&mut self, resources: &mut UiResources, row_node: NodeId) -> bool {
        let (submenu, parent_x, parent_y, offset_y, overlay_root, panel_count) = {
            let Some(overlay) = self.menu_overlay.as_ref() else {
                return false;
            };
            let Some(panel) = overlay.panels.last() else {
                return false;
            };
            let Some(row) = panel.rows.iter().find(|row| row.node == row_node) else {
                return false;
            };
            if !row.enabled {
                return false;
            }
            let Some(submenu) = row.submenu.clone() else {
                return false;
            };
            (
                submenu,
                panel.x,
                panel.y,
                row.offset_y,
                overlay.root,
                overlay.panels.len(),
            )
        };
        if panel_count >= 4 {
            return false;
        }
        let palette = MenuPalette::new(self.color_scheme == spes_document::ColorScheme::Dark);
        let position = Point::new(parent_x + PANEL_WIDTH - 4.0, parent_y + offset_y);
        let panel = build_panel(
            &mut self.document,
            overlay_root,
            &palette,
            PanelRequest {
                entries: &submenu.items,
                position,
                viewport: self.viewport,
                parent_row: Some(row_node),
            },
        );
        let first_row = panel
            .rows
            .iter()
            .find(|row| row.enabled)
            .map(|row| row.node);
        self.menu_overlay
            .as_mut()
            .expect("the overlay is open")
            .panels
            .push(panel);
        self.update_with(resources);
        if let Some(row) = first_row {
            self.focus_menu_row(resources, row);
        }
        true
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
            Key::Named(NamedKey::ArrowRight) => {
                if let Some(row) = self.active_menu_row() {
                    self.open_submenu_with(resources, row);
                }
                None
            }
            Key::Named(NamedKey::ArrowLeft) => {
                if !self.close_submenu_with(resources) {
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

    pub(crate) fn handle_menu_pointer(
        &mut self,
        resources: &mut UiResources,
        event: PointerEvent,
        mut outcome: PointerOutcome,
    ) -> PointerOutcome {
        let backdrop = self
            .menu_overlay
            .as_ref()
            .expect("the menu overlay is open")
            .backdrop;
        let mut clicked = None;
        outcome.events.retain(|event| match event {
            UiEvent::Click(id) if self.overlay_contains(*id) => {
                clicked = Some(*id);
                false
            }
            UiEvent::Pointer {
                target: Some(target),
                ..
            } if self.overlay_contains(*target) => false,
            UiEvent::FocusChanged(Some(target)) if self.overlay_contains(*target) => false,
            _ => true,
        });
        let _ = event;
        if let Some(id) = clicked {
            if id == backdrop {
                self.close_menu_with(resources);
            } else {
                let action = self
                    .menu_overlay
                    .as_ref()
                    .and_then(|overlay| overlay.top_row(id))
                    .and_then(|row| row.action.clone());
                let submenu = self
                    .menu_overlay
                    .as_ref()
                    .and_then(|overlay| overlay.top_row(id))
                    .is_some_and(|row| row.submenu.is_some());
                if submenu {
                    self.open_submenu_with(resources, id);
                } else if let Some(action) = action {
                    self.close_menu_with(resources);
                    self.invoke_action_with(resources, &action, None);
                } else if self.menu_overlay.as_ref().is_some_and(|_| true) {
                    self.close_menu_with(resources);
                }
            }
        }
        PointerOutcome {
            target: None,
            events: outcome.events,
        }
    }

    fn overlay_contains(&self, id: NodeId) -> bool {
        self.menu_overlay
            .as_ref()
            .is_some_and(|overlay| overlay.contains(id, &self.document))
    }

    pub(crate) fn handle_menu_trigger(
        &mut self,
        resources: &mut UiResources,
        outcome: PointerOutcome,
    ) -> PointerOutcome {
        let mut trigger = None;
        for event in &outcome.events {
            if let UiEvent::Click(id) = event
                && self.document.contains(*id)
                && let Some(name) = self.document.node(*id).menu()
            {
                trigger = Some((name.to_string(), *id));
                break;
            }
        }
        if let Some((name, id)) = trigger {
            let position = self
                .layout
                .visual_bounds(id)
                .map_or(Point::new(8.0, 8.0), |rect| {
                    Point::new(rect.origin.x, rect.bottom() + 2.0)
                });
            self.open_menu_with(resources, &name, position);
        }
        outcome
    }
}
