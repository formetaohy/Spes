use super::{Ui, UiEvent, UiResources};
use crate::input::{Key, KeyInput, KeyState, NamedKey, PointerEvent, PointerPhase};
use crate::pointer::PointerOutcome;
use spes_color::Color;
use spes_data::{Template, Value, resolve_path};
use spes_document::{
    Align, Background, Binding, BorderColors, BoxShadow, ColorScheme, Dimension, Direction,
    Display, Insets, Justify, Node, NodeId, Overflow, Position, ResolvedSelect, Role, SemanticMode,
    StateStyles, Style, StyleLayer, StylePatch, TextDirection, TextStyle, TextWrap,
};
use spes_geometry::{Corners, Edges, Point, Rect};
use std::time::{Duration, Instant};

const OVERLAY_Z_INDEX: i32 = 100_000;
const MARGIN: f32 = 4.0;
const PANEL_PADDING: f32 = 4.0;
const ROW_HEIGHT: f32 = 30.0;
const MAX_HEIGHT: f32 = 320.0;
const MIN_WIDTH: f32 = 120.0;
const TYPEAHEAD_TIMEOUT: Duration = Duration::from_millis(600);

pub(crate) struct SelectRow {
    pub(crate) node: NodeId,
    option: usize,
    enabled: bool,
}

#[derive(Clone, Copy)]
struct SelectAppearance {
    color_scheme: ColorScheme,
    high_contrast: bool,
}

pub(crate) struct SelectOverlay {
    pub(crate) select: NodeId,
    pub(crate) root: NodeId,
    backdrop: NodeId,
    pub(crate) panel: NodeId,
    scroll: NodeId,
    pub(crate) rows: Vec<SelectRow>,
    pub(crate) active: usize,
    resolved: ResolvedSelect,
    color_scheme: ColorScheme,
    high_contrast: bool,
    width: f32,
    height: f32,
    pending_scroll: Option<Point>,
    typeahead: String,
    typeahead_at: Option<Instant>,
}

impl SelectOverlay {
    pub(crate) fn active_option(&self) -> Option<NodeId> {
        self.rows.get(self.active).map(|row| row.node)
    }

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
}

struct SelectPalette {
    surface: Color,
    border: Color,
    shadow: Color,
    text: Color,
    disabled: Color,
    hover: Color,
    selected: Color,
    active: Color,
}

impl SelectPalette {
    fn new(dark: bool) -> Self {
        if dark {
            Self {
                surface: Color::from_rgba8(32, 32, 38, 248),
                border: Color::from_rgba8(255, 255, 255, 26),
                shadow: Color::from_rgba8(0, 0, 0, 110),
                text: Color::from_rgba8(244, 244, 246, 255),
                disabled: Color::from_rgba8(244, 244, 246, 80),
                hover: Color::from_rgba8(255, 255, 255, 24),
                selected: Color::from_rgba8(59, 130, 246, 64),
                active: Color::from_rgba8(59, 130, 246, 110),
            }
        } else {
            Self {
                surface: Color::from_rgba8(250, 250, 252, 250),
                border: Color::from_rgba8(0, 0, 0, 30),
                shadow: Color::from_rgba8(0, 0, 0, 50),
                text: Color::from_rgba8(24, 24, 28, 255),
                disabled: Color::from_rgba8(24, 24, 28, 90),
                hover: Color::from_rgba8(0, 0, 0, 20),
                selected: Color::from_rgba8(37, 99, 235, 42),
                active: Color::from_rgba8(37, 99, 235, 80),
            }
        }
    }

    fn high_contrast() -> Self {
        Self {
            surface: Color::from_rgba8(0, 0, 0, 255),
            border: Color::from_rgba8(255, 255, 255, 255),
            shadow: Color::from_rgba8(0, 0, 0, 0),
            text: Color::from_rgba8(255, 255, 255, 255),
            disabled: Color::from_rgba8(160, 160, 160, 255),
            hover: Color::from_rgba8(48, 48, 48, 255),
            selected: Color::from_rgba8(255, 255, 0, 255),
            active: Color::from_rgba8(0, 128, 128, 255),
        }
    }
}

fn palette(color_scheme: ColorScheme, high_contrast: bool) -> SelectPalette {
    if high_contrast {
        SelectPalette::high_contrast()
    } else {
        SelectPalette::new(color_scheme == ColorScheme::Dark)
    }
}

fn state_layer(background: Color) -> StateStyles {
    StateStyles {
        hover: Some(Box::new(StyleLayer {
            patch: StylePatch {
                background: Some(Background::solid(background)),
                ..StylePatch::default()
            },
            bindings: Vec::new(),
        })),
        ..StateStyles::default()
    }
}

fn row_style(palette: &SelectPalette, enabled: bool, selected: bool, active: bool) -> Style {
    let background = if active {
        Background::solid(palette.active)
    } else if selected {
        Background::solid(palette.selected)
    } else {
        Background::none()
    };
    Style {
        display: Display::Flex,
        direction: Direction::Row,
        align: Align::Center,
        justify: Justify::Start,
        gap: 8.0,
        width: Dimension::Percent(100.0),
        height: Dimension::Length(ROW_HEIGHT),
        flex_shrink: 0.0,
        padding: Edges::new(0.0, 10.0, 0.0, 10.0),
        radius: Corners::all(4.0),
        background,
        pointer: enabled,
        focus_ring_width: 0.0,
        ..Style::default()
    }
}

fn row_text_style(color: Color) -> Style {
    Style {
        flex_grow: 1.0,
        flex_shrink: 1.0,
        text: TextStyle {
            color,
            size: 14.0,
            line_height: Some(20.0),
            wrap: TextWrap::None,
            direction: TextDirection::Auto,
            ..TextStyle::default()
        },
        ..Style::default()
    }
}

fn overlay_root_node() -> Node {
    Node::new_container(None)
        .with_style(Style {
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
        .with_semantic_mode(SemanticMode::Transparent)
}

fn backdrop_node() -> Node {
    Node::new_container(None)
        .with_style(Style {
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
        .with_semantic_mode(SemanticMode::Hidden)
}

fn build_overlay(
    document: &mut spes_document::Document,
    viewport: spes_geometry::Size,
    appearance: SelectAppearance,
    select: NodeId,
    resolved: &ResolvedSelect,
    active: usize,
    anchor: Rect,
) -> SelectOverlay {
    let color_scheme = appearance.color_scheme;
    let high_contrast = appearance.high_contrast;
    let palette = palette(color_scheme, high_contrast);
    let multi = document.node(select).multiselectable();
    let max_width = (viewport.width - MARGIN * 2.0).max(MIN_WIDTH);
    let width = anchor.size.width.max(MIN_WIDTH).min(max_width);
    let content_height = PANEL_PADDING * 2.0 + resolved.options().len() as f32 * ROW_HEIGHT;
    let max_height = (viewport.height - MARGIN * 2.0).clamp(ROW_HEIGHT, MAX_HEIGHT);
    let height = content_height.min(max_height);
    let scrollable = content_height > height + 0.5;
    let root = document.root();
    let overlay_root = document.add_node(root, overlay_root_node());
    let backdrop = document.add_node(overlay_root, backdrop_node());
    let panel_style = Style {
        display: Display::Flex,
        direction: Direction::Column,
        align: Align::Stretch,
        position: Position::Fixed,
        z_index: Some(1),
        inset: Insets {
            top: Dimension::Length(0.0),
            left: Dimension::Length(0.0),
            ..Insets::default()
        },
        width: Dimension::Length(width),
        height: Dimension::Length(height),
        background: Background::solid(palette.surface),
        border_width: Edges::all(1.0),
        border_color: BorderColors::all(palette.border),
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
        pointer: true,
        focus_ring_width: 0.0,
        ..Style::default()
    };
    let panel = document.add_node(
        overlay_root,
        Node::new_container(None)
            .with_style(panel_style)
            .with_role(Some(Role::ListBox))
            .with_popup_for(Some(select)),
    );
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
    let scroll = document.add_node(panel, Node::new_container(None).with_style(scroll_style));
    let mut rows = Vec::with_capacity(resolved.options().len());
    for (index, option) in resolved.options().iter().enumerate() {
        let enabled = !option.disabled();
        let selected = resolved.is_selected(index);
        let prefix = if multi {
            if selected { "✓ " } else { "  " }
        } else {
            ""
        };
        let style = row_style(&palette, enabled, selected, index == active);
        let mut node = Node::new_container(None)
            .with_style(style)
            .with_states(if enabled {
                state_layer(palette.hover)
            } else {
                StateStyles::default()
            })
            .with_role(Some(Role::Option))
            .with_label(Some(Template::literal(option.label())))
            .with_selected(Some(Binding::Literal(Value::Bool(selected))));
        if !enabled {
            node = node.with_disabled(Binding::Literal(Value::Bool(true)));
        }
        let row_id = document.add_node(scroll, node);
        let color = if enabled {
            palette.text
        } else {
            palette.disabled
        };
        let text = format!("{prefix}{}", option.label());
        document.add_node(
            row_id,
            Node::new_text(None, Template::literal(text)).with_style(row_text_style(color)),
        );
        rows.push(SelectRow {
            node: row_id,
            option: index,
            enabled,
        });
    }
    SelectOverlay {
        select,
        root: overlay_root,
        backdrop,
        panel,
        scroll,
        rows,
        active,
        resolved: resolved.clone(),
        color_scheme,
        high_contrast,
        width,
        height,
        pending_scroll: None,
        typeahead: String::new(),
        typeahead_at: None,
    }
}

fn first_enabled(resolved: &ResolvedSelect) -> usize {
    resolved
        .options()
        .iter()
        .position(|option| !option.disabled())
        .unwrap_or(0)
}

impl Ui {
    pub fn select_open(&self) -> bool {
        self.select_overlay.is_some()
    }

    pub(crate) fn select_overlay_contains(&self, id: NodeId) -> bool {
        self.select_overlay
            .as_ref()
            .is_some_and(|overlay| overlay.contains(id, &self.document))
    }

    pub(crate) fn sync_select_overlay_with(&mut self) {
        let Some(overlay) = self.select_overlay.as_ref() else {
            return;
        };
        let select = overlay.select;
        if !self.document.contains(select) {
            self.remove_select_overlay();
            return;
        }
        let Some(resolved_node) = self.resolved.get(&select) else {
            self.remove_select_overlay();
            return;
        };
        let valid = resolved_node.visible
            && !resolved_node.disabled
            && resolved_node.style.display != Display::None;
        let Some(resolved_select) = resolved_node.select.as_ref().filter(|_| valid) else {
            self.remove_select_overlay();
            return;
        };
        if overlay.resolved == *resolved_select
            && overlay.color_scheme == self.color_scheme
            && overlay.high_contrast == self.high_contrast
        {
            return;
        }
        let previous = self
            .select_overlay
            .take()
            .expect("the select overlay is open");
        let previous_active = previous
            .rows
            .get(previous.active)
            .filter(|row| row.enabled)
            .map(|row| row.option)
            .filter(|index| {
                resolved_select
                    .options()
                    .get(*index)
                    .is_some_and(|option| !option.disabled())
            })
            .unwrap_or_else(|| first_enabled(resolved_select));
        let scroll_offset = self
            .scrolls
            .get(&previous.scroll)
            .map_or(Point::ZERO, |state| state.offset);
        let anchor = self
            .layout
            .visual_bounds(select)
            .copied()
            .unwrap_or(Rect::ZERO);
        if self.document.contains(previous.root) {
            self.document.remove_node(previous.root);
        }
        let mut next = build_overlay(
            &mut self.document,
            self.viewport,
            SelectAppearance {
                color_scheme: self.color_scheme,
                high_contrast: self.high_contrast,
            },
            select,
            resolved_select,
            previous_active,
            anchor,
        );
        next.pending_scroll = Some(scroll_offset);
        self.select_overlay = Some(next);
    }

    pub(crate) fn sync_select_layout(&mut self) -> bool {
        let Some(overlay) = self.select_overlay.as_ref() else {
            return false;
        };
        let Some(anchor) = self.layout.visual_bounds(overlay.select).copied() else {
            return false;
        };
        let width = overlay
            .width
            .min((self.viewport.width - MARGIN * 2.0).max(MIN_WIDTH));
        let height = overlay
            .height
            .min((self.viewport.height - MARGIN * 2.0).max(ROW_HEIGHT));
        let max_x = (self.viewport.width - MARGIN - width).max(MARGIN);
        let x = anchor.origin.x.clamp(MARGIN, max_x);
        let below = self.viewport.height - MARGIN - anchor.bottom();
        let above = anchor.origin.y - MARGIN;
        let prefer_above = below < height && above > below;
        let raw_y = if prefer_above {
            anchor.origin.y - height
        } else {
            anchor.bottom()
        };
        let max_y = (self.viewport.height - MARGIN - height).max(MARGIN);
        let y = raw_y.clamp(MARGIN, max_y);
        let rect = Rect::new(x, y, width, height);
        let moved = self.layout.set_local_override(overlay.panel, rect);
        if moved {
            self.layout.refresh_animated(&self.document);
        }
        moved
    }

    pub(crate) fn apply_select_pending_scroll(&mut self) -> bool {
        let Some(overlay) = self.select_overlay.as_mut() else {
            return false;
        };
        let Some(pending) = overlay.pending_scroll.take() else {
            return false;
        };
        let scroll = overlay.scroll;
        let Some(state) = self.scrolls.get_mut(&scroll) else {
            return false;
        };
        if !state.scroll_to(pending) {
            return false;
        }
        let offset = state.offset;
        self.layout.set_scroll_offset(scroll, offset)
    }

    pub(crate) fn remove_select_overlay(&mut self) {
        if let Some(overlay) = self.select_overlay.take()
            && self.document.contains(overlay.root)
        {
            self.document.remove_node(overlay.root);
        }
    }

    pub(crate) fn close_select_with(&mut self, resources: &mut UiResources) {
        if self.select_overlay.is_none() {
            return;
        }
        self.remove_select_overlay();
        self.update_with(resources);
    }

    pub(crate) fn open_select_with(&mut self, resources: &mut UiResources, id: NodeId) -> bool {
        self.update_with(resources);
        if self.menu_overlay.is_some() {
            self.close_menu_with(resources);
            self.update_with(resources);
        }
        if self.date_overlay.is_some() {
            self.close_date_with(resources);
            self.update_with(resources);
        }
        if self.select_overlay.is_some() {
            self.close_select_with(resources);
            self.update_with(resources);
        }
        if !self.document.contains(id) || !self.document.node(id).role().is_select() {
            return false;
        }
        let Some(resolved_node) = self.resolved.get(&id) else {
            return false;
        };
        if !resolved_node.visible
            || resolved_node.disabled
            || resolved_node.read_only
            || resolved_node.style.display == Display::None
        {
            return false;
        }
        let Some(resolved) = resolved_node.select.clone() else {
            return false;
        };
        assert!(
            !resolved.options().is_empty(),
            "a select with the select role lists at least one option"
        );
        let Some(anchor) = self.layout.visual_bounds(id).copied() else {
            return false;
        };
        let active = resolved
            .selected()
            .first()
            .copied()
            .filter(|index| {
                resolved
                    .options()
                    .get(*index)
                    .is_some_and(|option| !option.disabled())
            })
            .unwrap_or_else(|| first_enabled(&resolved));
        let overlay = build_overlay(
            &mut self.document,
            self.viewport,
            SelectAppearance {
                color_scheme: self.color_scheme,
                high_contrast: self.high_contrast,
            },
            id,
            &resolved,
            active,
            anchor,
        );
        self.select_overlay = Some(overlay);
        self.update_with(resources);
        self.reveal_select_active_with(resources);
        true
    }

    fn reveal_select_active_with(&mut self, resources: &mut UiResources) {
        let Some((row, scroll)) = self.select_overlay.as_ref().and_then(|overlay| {
            overlay
                .rows
                .get(overlay.active)
                .map(|row| (row.node, overlay.scroll))
        }) else {
            return;
        };
        let scrollable = self
            .scrolls
            .get(&scroll)
            .is_some_and(|state| state.limit.width > 0.0 || state.limit.height > 0.0);
        if !scrollable {
            return;
        }
        if self.scroll_into_view(resources, row) {
            self.update_with(resources);
        }
    }

    fn set_select_active_with(&mut self, resources: &mut UiResources, index: usize) -> bool {
        let Some(overlay) = self.select_overlay.as_ref() else {
            return false;
        };
        let Some(row) = overlay.rows.get(index) else {
            return false;
        };
        if !row.enabled || overlay.active == index {
            return false;
        }
        let old = overlay.active;
        let old_node = overlay.rows[old].node;
        let new_node = row.node;
        let old_option = overlay.rows[old].option;
        let new_option = row.option;
        let resolved = overlay.resolved.clone();
        let palette = palette(self.color_scheme, self.high_contrast);
        let old_selected = resolved.is_selected(old_option);
        let new_selected = resolved.is_selected(new_option);
        let old_enabled = overlay.rows[old].enabled;
        let new_enabled = row.enabled;
        if let Some(overlay) = self.select_overlay.as_mut() {
            overlay.active = index;
        }
        self.document.set_style(
            old_node,
            row_style(&palette, old_enabled, old_selected, false),
        );
        self.document.set_style(
            new_node,
            row_style(&palette, new_enabled, new_selected, true),
        );
        self.update_with(resources);
        self.reveal_select_active_with(resources);
        true
    }

    fn move_select_active_with(&mut self, resources: &mut UiResources, direction: isize) -> bool {
        let Some(overlay) = self.select_overlay.as_ref() else {
            return false;
        };
        let count = overlay.rows.len();
        if count == 0 {
            return false;
        }
        let mut index = overlay.active as isize;
        for _ in 0..count {
            index = (index + direction).rem_euclid(count as isize);
            let candidate = index as usize;
            if overlay.rows[candidate].enabled {
                return self.set_select_active_with(resources, candidate);
            }
        }
        false
    }

    fn jump_select_active_with(&mut self, resources: &mut UiResources, end: bool) -> bool {
        let Some(overlay) = self.select_overlay.as_ref() else {
            return false;
        };
        let target = if end {
            overlay.rows.iter().rposition(|row| row.enabled)
        } else {
            overlay.rows.iter().position(|row| row.enabled)
        };
        match target {
            Some(index) => self.set_select_active_with(resources, index),
            None => false,
        }
    }

    fn select_typeahead_with(&mut self, resources: &mut UiResources, text: &str) {
        let Some(overlay) = self.select_overlay.as_mut() else {
            return;
        };
        let now = Instant::now();
        let expired = overlay
            .typeahead_at
            .is_none_or(|at| now.duration_since(at) > TYPEAHEAD_TIMEOUT);
        if expired {
            overlay.typeahead.clear();
        }
        overlay.typeahead.push_str(&text.to_lowercase());
        overlay.typeahead_at = Some(now);
        let buffer = overlay.typeahead.clone();
        let single_char_cycle = buffer.chars().count() > 1
            && buffer
                .chars()
                .all(|character| character == buffer.chars().next().unwrap());
        let query = if single_char_cycle {
            buffer.chars().next().unwrap().to_string()
        } else {
            buffer.clone()
        };
        let rows = &overlay.rows;
        let resolved = &overlay.resolved;
        let count = rows.len();
        if count == 0 {
            return;
        }
        let start = if expired { 0 } else { overlay.active + 1 };
        let mut target = None;
        for offset in 0..count {
            let index = (start + offset) % count;
            let row = &rows[index];
            if !row.enabled {
                continue;
            }
            let label = resolved.options()[row.option].label().to_lowercase();
            if label.starts_with(&query) {
                target = Some(index);
                break;
            }
        }
        if let Some(index) = target {
            self.set_select_active_with(resources, index);
        }
    }

    fn commit_select_active_with(&mut self, resources: &mut UiResources, close: bool) -> bool {
        let Some((select, option)) = self.select_overlay.as_ref().and_then(|overlay| {
            let row = overlay.rows.get(overlay.active)?;
            row.enabled.then_some((overlay.select, row.option))
        }) else {
            return false;
        };
        self.select_option_with(resources, select, option, close)
            .is_some()
    }

    fn select_option_with(
        &mut self,
        resources: &mut UiResources,
        select: NodeId,
        option: usize,
        close: bool,
    ) -> Option<UiEvent> {
        if !self.document.contains(select) {
            return None;
        }
        let node = self.document.node(select);
        if !node.role().is_select() {
            return None;
        }
        let Some(Binding::Path(path)) = node.value_binding().cloned() else {
            if close {
                self.close_select_with(resources);
            }
            return None;
        };
        let resolved_node = self.resolved.get(&select)?;
        if !resolved_node.visible
            || resolved_node.disabled
            || resolved_node.read_only
            || resolved_node.style.display == Display::None
        {
            return None;
        }
        let resolved = resolved_node.select.clone()?;
        let chosen = resolved.options().get(option)?;
        if chosen.disabled() {
            return None;
        }
        let multi = node.multiselectable();
        let next = if multi {
            let mut selected = resolved.selected().to_vec();
            if let Some(position) = selected.iter().position(|index| *index == option) {
                selected.remove(position);
            } else {
                selected.push(option);
            }
            selected.sort_unstable();
            Value::List(
                selected
                    .into_iter()
                    .map(|index| resolved.options()[index].value().clone())
                    .collect(),
            )
        } else {
            chosen.value().clone()
        };
        if next == *resolved.value() {
            if close {
                self.close_select_with(resources);
            }
            return None;
        }
        let path = resolve_path(&path, node.scope());
        self.store.begin_transaction("Select option");
        if !self.store.set_exact(&path, next.clone()) {
            self.store.commit_transaction();
            return None;
        }
        if close {
            self.remove_select_overlay();
        }
        self.update_with(resources);
        let event = UiEvent::SelectChanged {
            node: select,
            value: next,
        };
        self.events.push(event.clone());
        self.invoke_change_action_with(resources, select);
        self.store.commit_transaction();
        Some(event)
    }

    pub(crate) fn select_option_click_with(
        &mut self,
        resources: &mut UiResources,
        id: NodeId,
    ) -> bool {
        let Some((select, option, enabled)) = self.select_overlay.as_ref().and_then(|overlay| {
            overlay
                .rows
                .iter()
                .find(|row| row.node == id)
                .map(|row| (overlay.select, row.option, row.enabled))
        }) else {
            return false;
        };
        if !enabled {
            return true;
        }
        let multi = self.document.node(select).multiselectable();
        self.select_option_with(resources, select, option, !multi);
        true
    }

    pub(crate) fn handle_select_pointer(
        &mut self,
        resources: &mut UiResources,
        event: PointerEvent,
        mut outcome: PointerOutcome,
    ) -> PointerOutcome {
        if self.select_overlay.is_none() {
            return outcome;
        }
        if event.phase == PointerPhase::Moved
            && !self
                .pointers
                .get(&event.pointer)
                .is_some_and(|state| state.active)
            && let Some(target) = outcome.target
            && let Some(index) = self
                .select_overlay
                .as_ref()
                .and_then(|overlay| overlay.rows.iter().position(|row| row.node == target))
            && self
                .select_overlay
                .as_ref()
                .is_some_and(|overlay| overlay.rows[index].enabled)
        {
            self.set_select_active_with(resources, index);
        }
        let backdrop = self
            .select_overlay
            .as_ref()
            .expect("the select overlay is open")
            .backdrop;
        let mut clicked = None;
        outcome.events.retain(|event| match event {
            UiEvent::Click(id) if self.select_overlay_contains(*id) => {
                clicked = Some(*id);
                false
            }
            UiEvent::Pointer {
                target: Some(target),
                ..
            } if self.select_overlay_contains(*target) => false,
            UiEvent::FocusChanged(Some(target)) if self.select_overlay_contains(*target) => false,
            _ => true,
        });
        if let Some(id) = clicked {
            if id == backdrop {
                self.close_select_with(resources);
            } else if self.select_overlay.is_some()
                && !self.select_option_click_with(resources, id)
                && let Some(overlay) = self.select_overlay.as_ref()
                && overlay.contains(id, &self.document)
                && id != overlay.panel
                && id != overlay.scroll
            {
                let row = self
                    .document
                    .subtree(id)
                    .into_iter()
                    .find(|node| overlay.rows.iter().any(|row| row.node == *node));
                if let Some(row) = row {
                    self.select_option_click_with(resources, row);
                }
            }
        }
        PointerOutcome {
            target: None,
            events: outcome.events,
        }
    }

    pub(crate) fn select_overlay_key_with(
        &mut self,
        resources: &mut UiResources,
        input: &KeyInput,
    ) -> Option<Option<UiEvent>> {
        self.select_overlay.as_ref()?;
        if input.state != KeyState::Pressed {
            return Some(None);
        }
        let select = self
            .select_overlay
            .as_ref()
            .expect("the select overlay is open")
            .select;
        match &input.key {
            Key::Named(NamedKey::Tab) => {
                self.close_select_with(resources);
                let old = self.focused;
                let next = self.move_focus(resources, input.modifiers.shift);
                let event = if next != old {
                    UiEvent::FocusChanged(next)
                } else {
                    UiEvent::UnhandledKey(input.clone())
                };
                Some(Some(event))
            }
            Key::Named(NamedKey::Escape) => {
                self.close_select_with(resources);
                Some(None)
            }
            Key::Named(NamedKey::ArrowDown) => {
                self.move_select_active_with(resources, 1);
                Some(None)
            }
            Key::Named(NamedKey::ArrowUp) => {
                self.move_select_active_with(resources, -1);
                Some(None)
            }
            Key::Named(NamedKey::Home) => {
                self.jump_select_active_with(resources, false);
                Some(None)
            }
            Key::Named(NamedKey::End) => {
                self.jump_select_active_with(resources, true);
                Some(None)
            }
            Key::Named(NamedKey::PageDown) => {
                let step = self
                    .select_overlay
                    .as_ref()
                    .map_or(1, |overlay| ((overlay.height / ROW_HEIGHT) as isize).max(1));
                self.move_select_active_with(resources, step);
                Some(None)
            }
            Key::Named(NamedKey::PageUp) => {
                let step = self.select_overlay.as_ref().map_or(1, |overlay| {
                    -((overlay.height / ROW_HEIGHT) as isize).max(1)
                });
                self.move_select_active_with(resources, step);
                Some(None)
            }
            Key::Named(NamedKey::Enter) => {
                self.commit_select_active_with(resources, true);
                Some(None)
            }
            Key::Named(NamedKey::Space) => {
                let multi = self.document.node(select).multiselectable();
                self.commit_select_active_with(resources, !multi);
                Some(None)
            }
            Key::Character(text)
                if !input.modifiers.control
                    && !input.modifiers.super_key
                    && !input.modifiers.alt =>
            {
                self.select_typeahead_with(resources, text);
                Some(None)
            }
            _ => Some(None),
        }
    }

    pub(crate) fn select_key_with(
        &mut self,
        resources: &mut UiResources,
        input: &KeyInput,
    ) -> Option<Option<UiEvent>> {
        if input.state != KeyState::Pressed {
            return None;
        }
        let id = self.focused?;
        if !self.document.node(id).role().is_select() {
            return None;
        }
        if input.modifiers.control || input.modifiers.super_key || input.modifiers.alt {
            return None;
        }
        let resolved_node = self.resolved.get(&id)?;
        if !resolved_node.visible
            || resolved_node.disabled
            || resolved_node.style.display == Display::None
        {
            return None;
        }
        let had_selection = resolved_node
            .select
            .as_ref()
            .is_some_and(|select| !select.selected().is_empty());
        match &input.key {
            Key::Named(NamedKey::ArrowDown) => {
                if self.open_select_with(resources, id) && had_selection {
                    self.move_select_active_with(resources, 1);
                }
                Some(None)
            }
            Key::Named(NamedKey::ArrowUp) => {
                if self.open_select_with(resources, id) {
                    if had_selection {
                        self.move_select_active_with(resources, -1);
                    } else {
                        self.jump_select_active_with(resources, true);
                    }
                }
                Some(None)
            }
            Key::Named(NamedKey::Home) => {
                if self.open_select_with(resources, id) {
                    self.jump_select_active_with(resources, false);
                }
                Some(None)
            }
            Key::Named(NamedKey::End) => {
                if self.open_select_with(resources, id) {
                    self.jump_select_active_with(resources, true);
                }
                Some(None)
            }
            Key::Character(text) if !text.is_empty() => {
                if self.open_select_with(resources, id) {
                    self.select_typeahead_with(resources, text);
                }
                Some(None)
            }
            _ => None,
        }
    }
}

#[cfg(test)]
mod tests {
    use crate::{
        Key, KeyInput, KeyState, NamedKey, PopupKind, SemanticAction, SemanticId, Ui, UiEvent,
    };
    use spes_data::{Path, Value};
    use spes_document::Role;
    use spes_geometry::{Point, Size};

    const SELECT: &str = r##"
        [data]
        fruits = [
            { label = "Apple", value = "apple" },
            { label = "Banana", value = "banana" },
            { label = "Cherry", value = "cherry", disabled = true },
            { label = "Date", value = "date" }
        ]
        choice = "apple"
        changes = 0

        [actions]
        bump = { add = { path = "changes", by = 1 } }

        [ui]
        width = 400
        height = 300

        [[ui.children]]
        name = "fruit"
        role = "select"
        label = "Fruit"
        options = "{fruits}"
        value = "{choice}"
        placeholder = "Pick fruit"
        on_change = "bump"
        focusable = true
        width = 200
        height = 36
        position = "absolute"
        left = 20
        top = 20
    "##;

    fn press(key: NamedKey) -> KeyInput {
        KeyInput::new(Key::Named(key), KeyState::Pressed)
    }

    fn typed(text: &str) -> KeyInput {
        KeyInput::new(Key::Character(text.to_string()), KeyState::Pressed)
    }

    fn option_label(ui: &mut Ui, kind: PopupKind) -> Option<String> {
        let semantics = ui.semantics();
        let select = semantics
            .nodes
            .iter()
            .find(|node| node.role == Role::Select)?;
        if select.has_popup != Some(kind) {
            return None;
        }
        let active = select.active_descendant?;
        semantics
            .nodes
            .iter()
            .find(|node| node.id == active)
            .and_then(|node| node.label.clone())
    }

    #[test]
    fn select_opens_selects_by_keyboard_pointer_typeahead_and_undoes_once() {
        let mut ui = Ui::from_toml(SELECT, Size::new(400.0, 300.0));
        let select = ui.document().find("fruit").unwrap();
        assert_eq!(
            ui.resolved(select)
                .unwrap()
                .select
                .as_ref()
                .unwrap()
                .display(),
            "Apple"
        );
        let rect = *ui.rect(select).unwrap();
        let center = Point::new(
            rect.origin.x + rect.size.width * 0.5,
            rect.origin.y + rect.size.height * 0.5,
        );
        ui.pointer_down(center);
        assert_eq!(ui.pointer_up(center), Some(UiEvent::Click(select)));
        assert!(ui.select_open());
        let semantics = ui.semantics();
        let select_node = semantics
            .nodes
            .iter()
            .find(|node| node.id == SemanticId::Node(select))
            .unwrap();
        assert_eq!(select_node.role, Role::Select);
        assert_eq!(select_node.expanded, Some(true));
        assert_eq!(select_node.has_popup, Some(PopupKind::Listbox));
        assert_eq!(select_node.value.as_deref(), Some("Apple"));
        let panel = semantics
            .nodes
            .iter()
            .find(|node| node.role == Role::ListBox)
            .unwrap();
        assert_eq!(select_node.controls, vec![panel.id]);
        let apple_id = semantics
            .nodes
            .iter()
            .find(|node| node.role == Role::Option && node.label.as_deref() == Some("Apple"))
            .unwrap()
            .id;
        assert_eq!(select_node.active_descendant, Some(apple_id));
        assert_eq!(
            option_label(&mut ui, PopupKind::Listbox).as_deref(),
            Some("Apple")
        );

        assert_eq!(ui.key(press(NamedKey::ArrowDown)), None);
        assert_eq!(
            option_label(&mut ui, PopupKind::Listbox).as_deref(),
            Some("Banana")
        );
        assert_eq!(ui.key(press(NamedKey::ArrowDown)), None);
        assert_eq!(
            option_label(&mut ui, PopupKind::Listbox).as_deref(),
            Some("Date")
        );
        assert_eq!(ui.key(press(NamedKey::Enter)), None);
        assert!(!ui.select_open());
        assert_eq!(ui.store().expect(&Path::parse("choice")).as_text(), "date");
        let events = ui.take_events();
        assert!(events.iter().any(|event| matches!(
            event,
            UiEvent::SelectChanged { node, value: Value::Text(value) }
                if *node == select && value == "date"
        )));
        assert!(events.iter().any(|event| matches!(
            event,
            UiEvent::Action { name, .. } if name == "bump"
        )));
        assert_eq!(ui.store().expect(&Path::parse("changes")).as_int(), 1);
        assert!(ui.undo());
        assert_eq!(ui.store().expect(&Path::parse("choice")).as_text(), "apple");
        assert_eq!(ui.store().expect(&Path::parse("changes")).as_int(), 0);

        ui.set_focus(Some(select));
        assert_eq!(ui.key(typed("b")), None);
        assert!(ui.select_open());
        assert_eq!(
            option_label(&mut ui, PopupKind::Listbox).as_deref(),
            Some("Banana")
        );
        assert_eq!(ui.key(press(NamedKey::Enter)), None);
        assert_eq!(
            ui.store().expect(&Path::parse("choice")).as_text(),
            "banana"
        );

        ui.set_focus(Some(select));
        assert_eq!(ui.key(press(NamedKey::ArrowDown)), None);
        assert!(ui.select_open());
        assert_eq!(
            option_label(&mut ui, PopupKind::Listbox).as_deref(),
            Some("Date")
        );
        assert_eq!(ui.key(press(NamedKey::Escape)), None);
        assert!(!ui.select_open());

        assert!(ui.semantic_action(select, SemanticAction::Expand).is_some());
        assert!(ui.select_open());
        assert_eq!(
            ui.semantic_action(select, SemanticAction::Collapse),
            Some(UiEvent::Click(select))
        );
        assert!(!ui.select_open());
    }

    #[test]
    fn select_pointer_clicks_options_and_backdrop_dismisses() {
        let mut ui = Ui::from_toml(SELECT, Size::new(400.0, 300.0));
        let select = ui.document().find("fruit").unwrap();
        let rect = *ui.rect(select).unwrap();
        let center = Point::new(
            rect.origin.x + rect.size.width * 0.5,
            rect.origin.y + rect.size.height * 0.5,
        );
        ui.pointer_down(center);
        ui.pointer_up(center);
        assert!(ui.select_open());
        let banana = ui
            .semantics()
            .nodes
            .into_iter()
            .find(|node| node.role == Role::Option && node.label.as_deref() == Some("Banana"))
            .unwrap();
        let banana_center = Point::new(
            banana.bounds.origin.x + banana.bounds.size.width * 0.5,
            banana.bounds.origin.y + banana.bounds.size.height * 0.5,
        );
        ui.pointer_move(banana_center);
        assert_eq!(
            option_label(&mut ui, PopupKind::Listbox).as_deref(),
            Some("Banana")
        );
        ui.pointer_down(banana_center);
        ui.pointer_up(banana_center);
        assert!(!ui.select_open());
        assert_eq!(
            ui.store().expect(&Path::parse("choice")).as_text(),
            "banana"
        );

        ui.set_focus(Some(select));
        ui.pointer_down(center);
        ui.pointer_up(center);
        assert!(ui.select_open());
        ui.pointer_down(Point::new(380.0, 280.0));
        ui.pointer_up(Point::new(380.0, 280.0));
        assert!(!ui.select_open());
        assert_eq!(ui.focused(), Some(select));
        assert_eq!(
            ui.store().expect(&Path::parse("choice")).as_text(),
            "banana"
        );
    }

    #[test]
    fn multi_select_toggles_without_closing_and_validates_selection_and_toggles() {
        let source = r##"
            [data]
            picked = []
            agreed = false
            chosen = ""

            [ui]
            width = 300
            height = 200

            [[ui.children]]
            name = "tags"
            role = "select"
            label = "Tags"
            options = [
                { label = "A", value = "a" },
                { label = "B", value = "b" }
            ]
            value = "{picked}"
            multiselectable = true
            focusable = true
            width = 160
            height = 32
            position = "absolute"
            left = 10
            top = 10

            [[ui.children]]
            name = "agree"
            role = "checkbox"
            label = "Agree"
            checked = "{agreed}"
            validate = { required = true, message = "must agree" }
            focusable = true
            width = 30
            height = 30
            position = "absolute"
            left = 10
            top = 60

            [[ui.children]]
            name = "choice"
            role = "select"
            label = "Choice"
            placeholder = "Pick one"
            options = [
                { label = "One", value = "one" },
                { label = "Two", value = "two" }
            ]
            value = "{chosen}"
            validate = { required = true, message = "choose one" }
            focusable = true
            width = 160
            height = 32
            position = "absolute"
            left = 10
            top = 110
        "##;
        let mut ui = Ui::from_toml(source, Size::new(300.0, 200.0));
        let tags = ui.document().find("tags").unwrap();
        let agree = ui.document().find("agree").unwrap();
        let choice = ui.document().find("choice").unwrap();
        let root = ui.document().root();
        assert_eq!(ui.validation_error(agree), Some("must agree"));
        assert!(!ui.form_valid(root));
        let agree_rect = *ui.rect(agree).unwrap();
        let agree_point = Point::new(
            agree_rect.origin.x + agree_rect.size.width * 0.5,
            agree_rect.origin.y + agree_rect.size.height * 0.5,
        );
        ui.pointer_down(agree_point);
        ui.pointer_up(agree_point);
        assert!(ui.store().expect(&Path::parse("agreed")).as_bool());
        assert_eq!(ui.validation_error(agree), None);

        assert_eq!(
            ui.resolved(choice).unwrap().text.as_deref(),
            Some("Pick one")
        );
        assert!(
            ui.resolved(choice)
                .unwrap()
                .select
                .as_ref()
                .unwrap()
                .display()
                .is_empty()
        );
        assert_eq!(ui.validation_error(choice), Some("choose one"));
        assert!(!ui.form_valid(root));

        ui.set_focus(Some(tags));
        assert_eq!(ui.key(press(NamedKey::ArrowDown)), None);
        assert!(ui.select_open());
        assert_eq!(ui.key(press(NamedKey::Space)), None);
        assert!(ui.select_open());
        assert_eq!(
            ui.store().expect(&Path::parse("picked")).as_list(),
            &[Value::Text("a".to_string())]
        );
        assert_eq!(ui.key(press(NamedKey::ArrowDown)), None);
        assert_eq!(ui.key(press(NamedKey::Space)), None);
        assert_eq!(
            ui.store().expect(&Path::parse("picked")).as_list(),
            &[Value::Text("a".to_string()), Value::Text("b".to_string())]
        );
        assert_eq!(ui.key(press(NamedKey::Escape)), None);
        assert!(!ui.select_open());
        assert!(ui.undo());
        assert_eq!(
            ui.store().expect(&Path::parse("picked")).as_list(),
            &[Value::Text("a".to_string())]
        );

        ui.set_focus(Some(choice));
        assert_eq!(ui.key(typed("t")), None);
        assert!(ui.select_open());
        assert_eq!(ui.key(press(NamedKey::Enter)), None);
        assert_eq!(ui.store().expect(&Path::parse("chosen")).as_text(), "two");
        assert_eq!(ui.validation_error(choice), None);
        assert!(ui.form_valid(root));
    }
}
