use super::{Ui, UiEvent, UiResources};
use crate::input::{Key, KeyInput, KeyState, NamedKey, PointerEvent};
use crate::pointer::PointerOutcome;
use spes_color::Color;
use spes_data::{
    Date, Month, Template, Value, Weekday, add_days, add_months, days_in_month, parse_date,
    resolve_path, today, weekday_offset,
};
use spes_document::{
    Align, Background, Binding, BorderColors, BoxShadow, ColorScheme, CursorStyle, Dimension,
    Direction, Display, Insets, Justify, Node, NodeId, Overflow, Position, ResolvedDate, Role,
    SemanticMode, StateStyles, Style, StyleLayer, StylePatch, TextAlign, TextDirection, TextStyle,
    TextWrap,
};
use spes_geometry::{Corners, Edges, Rect};
use spes_locale::{
    Length, Locale, Localizer, MESSAGE_DATE_CHOOSE, MESSAGE_DATE_NEXT_MONTH,
    MESSAGE_DATE_PREVIOUS_MONTH,
};

const OVERLAY_Z_INDEX: i32 = 100_000;
const MARGIN: f32 = 4.0;
const WIDTH: f32 = 280.0;
const PADDING: f32 = 12.0;
const HEADER_HEIGHT: f32 = 32.0;
const WEEKDAY_HEIGHT: f32 = 22.0;
const CELL_HEIGHT: f32 = 32.0;
const GAP: f32 = 6.0;
const ROW_GAP: f32 = 2.0;
const WEEKS: usize = 6;
const HEIGHT: f32 = PADDING * 2.0
    + HEADER_HEIGHT
    + GAP
    + WEEKDAY_HEIGHT
    + GAP
    + WEEKS as f32 * CELL_HEIGHT
    + (WEEKS as f32 - 1.0) * ROW_GAP;
const CELL_WIDTH: f32 = (WIDTH - PADDING * 2.0) / 7.0;

pub(crate) struct DateCell {
    pub(crate) node: NodeId,
    pub(crate) date: Date,
    pub(crate) enabled: bool,
}

pub(crate) struct DateOverlay {
    pub(crate) input: NodeId,
    pub(crate) root: NodeId,
    backdrop: NodeId,
    pub(crate) panel: NodeId,
    pub(crate) prev: NodeId,
    pub(crate) next: NodeId,
    pub(crate) cells: Vec<DateCell>,
    pub(crate) active: Date,
    resolved: ResolvedDate,
    color_scheme: ColorScheme,
    high_contrast: bool,
    locale: Locale,
}

impl DateOverlay {
    pub(crate) fn active_node(&self) -> Option<NodeId> {
        self.cells
            .iter()
            .find(|cell| cell.date == self.active)
            .map(|cell| cell.node)
    }

    pub(crate) fn contains(&self, id: NodeId, document: &spes_document::Document) -> bool {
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

    fn cell_at(&self, id: NodeId, document: &spes_document::Document) -> Option<&DateCell> {
        self.cells.iter().find(|cell| {
            cell.node == id
                || (document.contains(id)
                    && document
                        .subtree(cell.node)
                        .into_iter()
                        .any(|node| node == id))
        })
    }
}

struct DatePalette {
    surface: Color,
    border: Color,
    shadow: Color,
    text: Color,
    muted: Color,
    disabled: Color,
    hover: Color,
    selected: Color,
    selected_text: Color,
    active: Color,
    accent: Color,
    today: Color,
}

impl DatePalette {
    fn new(dark: bool) -> Self {
        if dark {
            Self {
                surface: Color::from_rgba8(32, 32, 38, 249),
                border: Color::from_rgba8(255, 255, 255, 28),
                shadow: Color::from_rgba8(0, 0, 0, 120),
                text: Color::from_rgba8(244, 244, 246, 255),
                muted: Color::from_rgba8(244, 244, 246, 130),
                disabled: Color::from_rgba8(244, 244, 246, 60),
                hover: Color::from_rgba8(255, 255, 255, 24),
                selected: Color::from_rgba8(59, 130, 246, 255),
                selected_text: Color::from_rgba8(255, 255, 255, 255),
                active: Color::from_rgba8(255, 255, 255, 20),
                accent: Color::from_rgba8(96, 165, 250, 255),
                today: Color::from_rgba8(255, 255, 255, 40),
            }
        } else {
            Self {
                surface: Color::from_rgba8(250, 250, 252, 252),
                border: Color::from_rgba8(0, 0, 0, 32),
                shadow: Color::from_rgba8(0, 0, 0, 55),
                text: Color::from_rgba8(24, 24, 28, 255),
                muted: Color::from_rgba8(24, 24, 28, 130),
                disabled: Color::from_rgba8(24, 24, 28, 60),
                hover: Color::from_rgba8(0, 0, 0, 16),
                selected: Color::from_rgba8(37, 99, 235, 255),
                selected_text: Color::from_rgba8(255, 255, 255, 255),
                active: Color::from_rgba8(0, 0, 0, 14),
                accent: Color::from_rgba8(37, 99, 235, 255),
                today: Color::from_rgba8(0, 0, 0, 24),
            }
        }
    }

    fn high_contrast() -> Self {
        Self {
            surface: Color::from_rgba8(0, 0, 0, 255),
            border: Color::from_rgba8(255, 255, 255, 255),
            shadow: Color::from_rgba8(0, 0, 0, 0),
            text: Color::from_rgba8(255, 255, 255, 255),
            muted: Color::from_rgba8(230, 230, 230, 255),
            disabled: Color::from_rgba8(160, 160, 160, 255),
            hover: Color::from_rgba8(48, 48, 48, 255),
            selected: Color::from_rgba8(255, 255, 0, 255),
            selected_text: Color::from_rgba8(0, 0, 0, 255),
            active: Color::from_rgba8(64, 64, 64, 255),
            accent: Color::from_rgba8(0, 255, 255, 255),
            today: Color::from_rgba8(64, 64, 64, 255),
        }
    }
}

fn palette(color_scheme: ColorScheme, high_contrast: bool) -> DatePalette {
    if high_contrast {
        DatePalette::high_contrast()
    } else {
        DatePalette::new(color_scheme == ColorScheme::Dark)
    }
}

fn hover_states(background: Color) -> StateStyles {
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

fn text_style(color: Color, size: f32, weight: u16) -> TextStyle {
    TextStyle {
        color,
        size,
        weight,
        line_height: Some((size * 1.4).ceil()),
        align: TextAlign::Center,
        wrap: TextWrap::None,
        direction: TextDirection::Auto,
        ..TextStyle::default()
    }
}

fn nav_button(
    document: &mut spes_document::Document,
    parent: NodeId,
    palette: &DatePalette,
    label: &str,
    glyph: &str,
) -> NodeId {
    let style = Style {
        display: Display::Flex,
        align: Align::Center,
        justify: Justify::Center,
        width: Dimension::Length(28.0),
        height: Dimension::Length(28.0),
        radius: Corners::all(6.0),
        pointer: true,
        cursor: CursorStyle::Pointer,
        focus_ring_width: 0.0,
        ..Style::default()
    };
    let button = document.add_node(
        parent,
        Node::new_container(None)
            .with_style(style)
            .with_states(hover_states(palette.hover))
            .with_role(Some(Role::Button))
            .with_label(Some(Template::literal(label))),
    );
    document.add_node(
        button,
        Node::new_text(None, Template::literal(glyph))
            .with_style(Style {
                text: text_style(palette.text, 16.0, 500),
                ..Style::default()
            })
            .with_semantic_mode(SemanticMode::Hidden),
    );
    button
}

fn build_overlay(
    document: &mut spes_document::Document,
    color_scheme: ColorScheme,
    high_contrast: bool,
    localizer: &Localizer,
    input: NodeId,
    resolved: &ResolvedDate,
    active: Date,
) -> DateOverlay {
    let palette = palette(color_scheme, high_contrast);
    let year = active.year();
    let month = active.month();
    let week_start = resolved.week_start();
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
        width: Dimension::Length(WIDTH),
        height: Dimension::Length(HEIGHT),
        padding: Edges::all(PADDING),
        row_gap: Some(GAP),
        background: Background::solid(palette.surface),
        border_width: Edges::all(1.0),
        border_color: BorderColors::all(palette.border),
        radius: Corners::all(10.0),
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
            .with_role(Some(Role::Dialog))
            .with_label(Some(Template::literal(
                localizer.message(MESSAGE_DATE_CHOOSE),
            )))
            .with_popup_for(Some(input)),
    );
    let header = document.add_node(
        panel,
        Node::new_container(None).with_style(Style {
            display: Display::Flex,
            direction: Direction::Row,
            align: Align::Center,
            justify: Justify::SpaceBetween,
            width: Dimension::Percent(100.0),
            height: Dimension::Length(HEADER_HEIGHT),
            flex_shrink: 0.0,
            ..Style::default()
        }),
    );
    let prev = nav_button(
        document,
        header,
        &palette,
        &localizer.message(MESSAGE_DATE_PREVIOUS_MONTH),
        "‹",
    );
    document.add_node(
        header,
        Node::new_text(
            None,
            Template::literal(localizer.format_month_year(year, u8::from(month))),
        )
        .with_style(Style {
            flex_grow: 1.0,
            text: text_style(palette.text, 14.0, 600),
            ..Style::default()
        }),
    );
    let next = nav_button(
        document,
        header,
        &palette,
        &localizer.message(MESSAGE_DATE_NEXT_MONTH),
        "›",
    );
    let week_row = document.add_node(
        panel,
        Node::new_container(None)
            .with_style(Style {
                display: Display::Flex,
                direction: Direction::Row,
                align: Align::Center,
                width: Dimension::Percent(100.0),
                height: Dimension::Length(WEEKDAY_HEIGHT),
                flex_shrink: 0.0,
                ..Style::default()
            })
            .with_semantic_mode(SemanticMode::Hidden),
    );
    for index in 0..7u8 {
        let weekday = week_start.nth_next(index);
        document.add_node(
            week_row,
            Node::new_text(
                None,
                Template::literal(localizer.format_weekday_short(weekday)),
            )
            .with_style(Style {
                width: Dimension::Length(CELL_WIDTH),
                height: Dimension::Length(WEEKDAY_HEIGHT),
                text: text_style(palette.muted, 11.0, 500),
                ..Style::default()
            }),
        );
    }
    let first = Date::from_calendar_date(year, month, 1)
        .unwrap_or_else(|_| panic!("the calendar month {year}-{month:?} is valid"));
    let offset = weekday_offset(first.weekday(), week_start);
    let start = add_days(first, -offset).expect("the calendar grid start lies in the date range");
    let today = today();
    let mut cells = Vec::with_capacity(WEEKS * 7);
    for row in 0..WEEKS {
        let row_node = document.add_node(
            panel,
            Node::new_container(None).with_style(Style {
                display: Display::Flex,
                direction: Direction::Row,
                align: Align::Center,
                width: Dimension::Percent(100.0),
                height: Dimension::Length(CELL_HEIGHT),
                flex_shrink: 0.0,
                ..Style::default()
            }),
        );
        for column in 0..7 {
            let date = add_days(start, (row * 7 + column) as i32)
                .expect("the calendar grid day lies in the date range");
            let enabled = resolved.is_enabled(date);
            let selected = resolved.value() == Some(date);
            let is_active = date == active;
            let in_month = date.month() == month && date.year() == year;
            let is_today = date == today;
            let background = if selected {
                Background::solid(palette.selected)
            } else if is_active {
                Background::solid(palette.active)
            } else if is_today {
                Background::solid(palette.today)
            } else {
                Background::none()
            };
            let color = if !enabled {
                palette.disabled
            } else if selected {
                palette.selected_text
            } else if !in_month {
                palette.muted
            } else {
                palette.text
            };
            let mut style = Style {
                display: Display::Flex,
                align: Align::Center,
                justify: Justify::Center,
                width: Dimension::Length(CELL_WIDTH),
                height: Dimension::Length(CELL_HEIGHT),
                radius: Corners::all(6.0),
                background,
                pointer: enabled,
                cursor: if enabled {
                    CursorStyle::Pointer
                } else {
                    CursorStyle::Default
                },
                focus_ring_width: 0.0,
                ..Style::default()
            };
            if is_active && !selected {
                style.border_width = Edges::all(1.0);
                style.border_color = BorderColors::all(palette.accent);
            }
            let mut node = Node::new_container(None)
                .with_style(style)
                .with_role(Some(Role::Button))
                .with_label(Some(Template::literal(
                    localizer.format_date(date, Length::Long),
                )))
                .with_selected(Some(Binding::Literal(Value::Bool(selected))));
            if enabled && !selected {
                node = node.with_states(hover_states(palette.hover));
            }
            if !enabled {
                node = node.with_disabled(Binding::Literal(Value::Bool(true)));
            }
            let cell = document.add_node(row_node, node);
            document.add_node(
                cell,
                Node::new_text(None, Template::literal(date.day().to_string()))
                    .with_style(Style {
                        text: text_style(color, 13.0, 400),
                        ..Style::default()
                    })
                    .with_semantic_mode(SemanticMode::Hidden),
            );
            cells.push(DateCell {
                node: cell,
                date,
                enabled,
            });
        }
    }
    DateOverlay {
        input,
        root: overlay_root,
        backdrop,
        panel,
        prev,
        next,
        cells,
        active,
        resolved: resolved.clone(),
        color_scheme,
        high_contrast,
        locale: localizer.locale().clone(),
    }
}

fn shift_active(date: Date, days: i32) -> Option<Date> {
    add_days(date, days)
}

fn month_shift_active(date: Date, months: i32) -> Option<Date> {
    add_months(date, months)
}

fn week_start_active(date: Date, week_start: Weekday) -> Date {
    let offset = weekday_offset(date.weekday(), week_start);
    add_days(date, -offset).expect("the week start lies in the date range")
}

fn week_end_active(date: Date, week_start: Weekday) -> Date {
    let offset = weekday_offset(date.weekday(), week_start);
    add_days(date, 6 - offset).expect("the week end lies in the date range")
}

fn month_bounds(year: i32, month: Month) -> (Date, Date) {
    let first =
        Date::from_calendar_date(year, month, 1).expect("the calendar month has a valid first day");
    let last = Date::from_calendar_date(year, month, days_in_month(year, month))
        .expect("the calendar month has a valid last day");
    (first, last)
}

impl Ui {
    pub fn date_open(&self) -> bool {
        self.date_overlay.is_some()
    }

    pub(crate) fn date_overlay_contains(&self, id: NodeId) -> bool {
        self.date_overlay
            .as_ref()
            .is_some_and(|overlay| overlay.contains(id, &self.document))
    }

    pub(crate) fn date_overlay_root(&self) -> Option<NodeId> {
        self.date_overlay.as_ref().map(|overlay| overlay.root)
    }

    pub(crate) fn remove_date_overlay(&mut self) {
        if let Some(overlay) = self.date_overlay.take()
            && self.document.contains(overlay.root)
        {
            self.document.remove_node(overlay.root);
        }
    }

    pub(crate) fn close_date_with(&mut self, resources: &mut UiResources) {
        if self.date_overlay.is_none() {
            return;
        }
        self.remove_date_overlay();
        self.update_with(resources);
    }

    fn rebuild_date_overlay_with(&mut self, active: Date) -> bool {
        let Some(overlay) = self.date_overlay.as_ref() else {
            return false;
        };
        let input = overlay.input;
        let resolved = overlay.resolved.clone();
        let color_scheme = self.color_scheme;
        let previous = self.date_overlay.take().expect("the date overlay is open");
        if self.document.contains(previous.root) {
            self.document.remove_node(previous.root);
        }
        let next = build_overlay(
            &mut self.document,
            color_scheme,
            self.high_contrast,
            self.store.localizer(),
            input,
            &resolved,
            active,
        );
        self.date_overlay = Some(next);
        true
    }

    fn set_date_view_with(&mut self, resources: &mut UiResources, active: Date) -> bool {
        if !self.rebuild_date_overlay_with(active) {
            return false;
        }
        self.update_with(resources);
        true
    }

    fn move_date_active_with(&mut self, resources: &mut UiResources, days: i32) -> bool {
        let Some(overlay) = self.date_overlay.as_ref() else {
            return false;
        };
        let Some(next) = shift_active(overlay.active, days) else {
            return false;
        };
        self.set_date_view_with(resources, next)
    }

    fn shift_date_active_months_with(&mut self, resources: &mut UiResources, months: i32) -> bool {
        let Some(overlay) = self.date_overlay.as_ref() else {
            return false;
        };
        let Some(next) = month_shift_active(overlay.active, months) else {
            return false;
        };
        self.set_date_view_with(resources, next)
    }

    fn jump_date_active_week_with(&mut self, resources: &mut UiResources, end: bool) -> bool {
        let Some(overlay) = self.date_overlay.as_ref() else {
            return false;
        };
        let week_start = overlay.resolved.week_start();
        let next = if end {
            week_end_active(overlay.active, week_start)
        } else {
            week_start_active(overlay.active, week_start)
        };
        self.set_date_view_with(resources, next)
    }

    fn jump_date_active_month_with(&mut self, resources: &mut UiResources, end: bool) -> bool {
        let Some(overlay) = self.date_overlay.as_ref() else {
            return false;
        };
        let (first, last) = month_bounds(overlay.active.year(), overlay.active.month());
        let next = if end { last } else { first };
        self.set_date_view_with(resources, next)
    }

    pub(crate) fn open_date_with(&mut self, resources: &mut UiResources, id: NodeId) -> bool {
        self.update_with(resources);
        if self.menu_overlay.is_some() {
            self.close_menu_with(resources);
            self.update_with(resources);
        }
        if self.select_overlay.is_some() {
            self.close_select_with(resources);
            self.update_with(resources);
        }
        if self.date_overlay.is_some() {
            self.close_date_with(resources);
            self.update_with(resources);
        }
        if !self.document.contains(id) || !self.document.node(id).role().is_date_input() {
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
        let Some(resolved) = resolved_node.date.clone() else {
            return false;
        };
        let active = resolved.value().unwrap_or_else(today);
        let overlay = build_overlay(
            &mut self.document,
            self.color_scheme,
            self.high_contrast,
            self.store.localizer(),
            id,
            &resolved,
            active,
        );
        self.date_overlay = Some(overlay);
        self.update_with(resources);
        true
    }

    pub(crate) fn sync_date_overlay_with(&mut self) {
        let Some(overlay) = self.date_overlay.as_ref() else {
            return;
        };
        let input = overlay.input;
        if !self.document.contains(input) {
            self.remove_date_overlay();
            return;
        }
        let Some(resolved_node) = self.resolved.get(&input) else {
            self.remove_date_overlay();
            return;
        };
        let valid = resolved_node.visible
            && !resolved_node.disabled
            && resolved_node.style.display != Display::None;
        let Some(resolved) = resolved_node.date.clone().filter(|_| valid) else {
            self.remove_date_overlay();
            return;
        };
        if overlay.resolved == resolved
            && overlay.color_scheme == self.color_scheme
            && overlay.high_contrast == self.high_contrast
            && overlay.locale == *self.store.localizer().locale()
        {
            return;
        }
        let previous = self.date_overlay.take().expect("the date overlay is open");
        let value_changed = previous.resolved.value() != resolved.value();
        let active = if value_changed && let Some(value) = resolved.value() {
            value
        } else if resolved.is_enabled(previous.active) {
            previous.active
        } else {
            resolved.value().unwrap_or(previous.active)
        };
        if self.document.contains(previous.root) {
            self.document.remove_node(previous.root);
        }
        let next = build_overlay(
            &mut self.document,
            self.color_scheme,
            self.high_contrast,
            self.store.localizer(),
            input,
            &resolved,
            active,
        );
        self.date_overlay = Some(next);
    }

    pub(crate) fn sync_date_layout(&mut self) -> bool {
        let Some(overlay) = self.date_overlay.as_ref() else {
            return false;
        };
        let Some(anchor) = self.layout.visual_bounds(overlay.input).copied() else {
            return false;
        };
        let width = WIDTH.min((self.viewport.width - MARGIN * 2.0).max(0.0));
        let height = HEIGHT.min((self.viewport.height - MARGIN * 2.0).max(0.0));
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
        let moved = self
            .layout
            .set_local_override(overlay.panel, Rect::new(x, y, width, height));
        if moved {
            self.layout.refresh_animated(&self.document);
        }
        moved
    }

    fn commit_date_with(
        &mut self,
        resources: &mut UiResources,
        input: NodeId,
        date: Date,
        close: bool,
    ) -> Option<UiEvent> {
        if !self.document.contains(input) {
            return None;
        }
        let node = self.document.node(input);
        if !node.role().is_date_input() {
            return None;
        }
        let Some(Binding::Path(path)) = node.value_binding().cloned() else {
            return None;
        };
        let resolved_node = self.resolved.get(&input)?;
        if !resolved_node.visible
            || resolved_node.disabled
            || resolved_node.read_only
            || resolved_node.style.display == Display::None
        {
            return None;
        }
        let resolved = resolved_node.date.clone()?;
        if !resolved.is_enabled(date) {
            return None;
        }
        if resolved.value() == Some(date) {
            if close {
                self.remove_date_overlay();
                self.update_with(resources);
            }
            return None;
        }
        let path = resolve_path(&path, node.scope());
        self.store.begin_transaction("Select date");
        if !self.store.set_exact(&path, Value::Date(date)) {
            self.store.commit_transaction();
            return None;
        }
        if close {
            self.remove_date_overlay();
        }
        self.update_with(resources);
        let event = UiEvent::DateChanged {
            node: input,
            value: date,
        };
        self.events.push(event.clone());
        self.invoke_change_action_with(resources, input);
        self.store.commit_transaction();
        Some(event)
    }

    fn date_nav_click_with(&mut self, resources: &mut UiResources, id: NodeId) -> bool {
        let Some(overlay) = self.date_overlay.as_ref() else {
            return false;
        };
        if id == overlay.prev {
            let Some(next) = month_shift_active(overlay.active, -1) else {
                return false;
            };
            return self.set_date_view_with(resources, next);
        }
        if id == overlay.next {
            let Some(next) = month_shift_active(overlay.active, 1) else {
                return false;
            };
            return self.set_date_view_with(resources, next);
        }
        false
    }

    pub(crate) fn date_overlay_click_with(
        &mut self,
        resources: &mut UiResources,
        id: NodeId,
    ) -> bool {
        let Some((input, backdrop, nav, cell)) = self.date_overlay.as_ref().map(|overlay| {
            let cell = overlay
                .cell_at(id, &self.document)
                .map(|cell| (cell.date, cell.enabled));
            (
                overlay.input,
                overlay.backdrop,
                id == overlay.prev || id == overlay.next,
                cell,
            )
        }) else {
            return false;
        };
        if id == backdrop {
            self.close_date_with(resources);
            return true;
        }
        if nav && self.date_nav_click_with(resources, id) {
            return true;
        }
        if let Some((date, enabled)) = cell {
            if enabled {
                self.commit_date_with(resources, input, date, true);
            }
            return true;
        }
        false
    }

    pub(crate) fn handle_date_pointer(
        &mut self,
        _resources: &mut UiResources,
        _event: PointerEvent,
        mut outcome: PointerOutcome,
    ) -> PointerOutcome {
        if self.date_overlay.is_none() {
            return outcome;
        }
        let backdrop = self
            .date_overlay
            .as_ref()
            .expect("the date overlay is open")
            .backdrop;
        let mut clicked = None;
        outcome.events.retain(|event| match event {
            UiEvent::Click(id) if self.date_overlay_contains(*id) => {
                clicked = Some(*id);
                false
            }
            UiEvent::Pointer {
                target: Some(target),
                ..
            } if self.date_overlay_contains(*target) => false,
            UiEvent::FocusChanged(Some(target)) if self.date_overlay_contains(*target) => false,
            _ => true,
        });
        if let Some(id) = clicked {
            if id == backdrop {
                self.close_date_with(_resources);
            } else if self.date_overlay.is_some() {
                self.date_overlay_click_with(_resources, id);
            }
        }
        PointerOutcome {
            target: None,
            events: outcome.events,
        }
    }

    pub(crate) fn date_overlay_key_with(
        &mut self,
        resources: &mut UiResources,
        input: &KeyInput,
    ) -> Option<Option<UiEvent>> {
        let overlay = self.date_overlay.as_ref()?;
        if input.state != KeyState::Pressed {
            return Some(None);
        }
        let active = overlay.active;
        match &input.key {
            Key::Named(NamedKey::Tab) => {
                self.close_date_with(resources);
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
                self.close_date_with(resources);
                Some(None)
            }
            Key::Named(NamedKey::ArrowLeft) => {
                self.move_date_active_with(resources, -1);
                Some(None)
            }
            Key::Named(NamedKey::ArrowRight) => {
                self.move_date_active_with(resources, 1);
                Some(None)
            }
            Key::Named(NamedKey::ArrowUp) => {
                self.move_date_active_with(resources, -7);
                Some(None)
            }
            Key::Named(NamedKey::ArrowDown) => {
                self.move_date_active_with(resources, 7);
                Some(None)
            }
            Key::Named(NamedKey::PageUp) => {
                let months = if input.modifiers.shift { -12 } else { -1 };
                self.shift_date_active_months_with(resources, months);
                Some(None)
            }
            Key::Named(NamedKey::PageDown) => {
                let months = if input.modifiers.shift { 12 } else { 1 };
                self.shift_date_active_months_with(resources, months);
                Some(None)
            }
            Key::Named(NamedKey::Home) => {
                if input.modifiers.control {
                    self.jump_date_active_month_with(resources, false);
                } else {
                    self.jump_date_active_week_with(resources, false);
                }
                Some(None)
            }
            Key::Named(NamedKey::End) => {
                if input.modifiers.control {
                    self.jump_date_active_month_with(resources, true);
                } else {
                    self.jump_date_active_week_with(resources, true);
                }
                Some(None)
            }
            Key::Named(NamedKey::Enter | NamedKey::Space) => {
                let Some(overlay) = self.date_overlay.as_ref() else {
                    return Some(None);
                };
                let cell = overlay
                    .cells
                    .iter()
                    .find(|cell| cell.date == active)
                    .map(|cell| (cell.enabled, cell.date));
                let Some((enabled, date)) = cell else {
                    return Some(None);
                };
                if enabled {
                    let input = overlay.input;
                    self.commit_date_with(resources, input, date, true);
                }
                Some(None)
            }
            _ => Some(None),
        }
    }

    pub(crate) fn date_input_key_with(
        &mut self,
        resources: &mut UiResources,
        input: &KeyInput,
    ) -> Option<Option<UiEvent>> {
        if input.state != KeyState::Pressed {
            return None;
        }
        let id = self.focused?;
        if !self.document.node(id).role().is_date_input() {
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
        match &input.key {
            Key::Named(
                NamedKey::ArrowDown | NamedKey::ArrowUp | NamedKey::Enter | NamedKey::Space,
            ) => {
                self.open_date_with(resources, id);
                Some(None)
            }
            _ => None,
        }
    }

    pub(crate) fn date_semantic_set_value_with(
        &mut self,
        resources: &mut UiResources,
        id: NodeId,
        text: String,
    ) -> Option<UiEvent> {
        if !self.document.node(id).role().is_date_input() {
            return None;
        }
        let date = parse_date(text.trim())?;
        let resolved = self.resolved.get(&id)?.date.clone()?;
        if !resolved.is_enabled(date) {
            return None;
        }
        self.commit_date_with(resources, id, date, false)
    }
}

#[cfg(test)]
mod tests {
    use crate::{
        Key, KeyInput, KeyState, Modifiers, NamedKey, PopupKind, SemanticAction, SemanticId, Ui,
        UiEvent,
    };
    use spes_data::{Path, Value, parse_date};
    use spes_document::Role;
    use spes_geometry::{Point, Size};

    const DATE: &str = r##"
        [data]
        birthday = 2026-01-15
        min_date = 2026-01-05
        max_date = 2026-01-25
        changes = 0

        [actions]
        bump = { add = { path = "changes", by = 1 } }

        [ui]
        width = 420
        height = 360

        [[ui.children]]
        name = "birthday"
        role = "date_input"
        value = "{birthday}"
        min = "{min_date}"
        max = "{max_date}"
        label = "Birthday"
        placeholder = "Pick a date"
        on_change = "bump"
        focusable = true
        pointer = true
        week_start = "sunday"
        width = 200
        height = 36
        position = "absolute"
        left = 20
        top = 20
    "##;

    fn press(key: NamedKey) -> KeyInput {
        KeyInput::new(Key::Named(key), KeyState::Pressed)
    }

    fn press_with(key: NamedKey, modifiers: Modifiers) -> KeyInput {
        KeyInput::new(Key::Named(key), KeyState::Pressed).with_modifiers(modifiers)
    }

    fn date_of(ui: &Ui, path: &str) -> Value {
        ui.store().expect(&Path::parse(path)).clone()
    }

    fn semantic_label(ui: &Ui, label: &str) -> Option<crate::SemanticsNode> {
        ui.semantics()
            .nodes
            .into_iter()
            .find(|node| node.label.as_deref() == Some(label))
    }

    #[test]
    fn date_input_opens_navigates_commits_and_undoes() {
        let mut ui = Ui::from_toml(DATE, Size::new(420.0, 360.0));
        let field = ui.document().find("birthday").unwrap();
        assert_eq!(
            ui.resolved(field).unwrap().text.as_deref(),
            Some("2026-01-15")
        );
        let semantics = ui.semantics();
        let input = semantics
            .nodes
            .iter()
            .find(|node| node.id == SemanticId::Node(field))
            .expect("the date input is semantic");
        assert_eq!(input.role, Role::DateInput);
        assert_eq!(input.value.as_deref(), Some("2026-01-15"));
        assert_eq!(input.has_popup, Some(PopupKind::Dialog));
        assert_eq!(input.expanded, Some(false));

        ui.set_focus(Some(field));
        assert!(ui.key(press(NamedKey::ArrowDown)).is_none());
        assert!(ui.date_open());
        let semantics = ui.semantics();
        let input = semantics
            .nodes
            .iter()
            .find(|node| node.id == SemanticId::Node(field))
            .expect("the date input is semantic");
        assert_eq!(input.expanded, Some(true));
        let panel = input
            .controls
            .first()
            .copied()
            .expect("the input controls its panel");
        let panel_node = semantics
            .nodes
            .iter()
            .find(|node| node.id == panel)
            .expect("the calendar panel is semantic");
        assert_eq!(panel_node.role, Role::Dialog);
        assert_eq!(panel_node.popup_for, Some(SemanticId::Node(field)));
        let active = input.active_descendant.expect("the active day is exposed");
        assert_eq!(
            semantics
                .nodes
                .iter()
                .find(|node| node.id == active)
                .and_then(|node| node.label.as_deref()),
            Some("January 15, 2026")
        );
        assert!(semantic_label(&ui, "December 28, 2025").is_some());

        ui.key(press(NamedKey::ArrowRight));
        let input = ui
            .semantics()
            .nodes
            .into_iter()
            .find(|node| node.id == SemanticId::Node(field))
            .unwrap();
        let active = input.active_descendant.unwrap();
        assert_eq!(
            ui.semantics()
                .nodes
                .iter()
                .find(|node| node.id == active)
                .and_then(|node| node.label.as_deref()),
            Some("January 16, 2026")
        );
        ui.key(press(NamedKey::Enter));
        assert!(!ui.date_open());
        assert_eq!(
            date_of(&ui, "birthday"),
            Value::Date(parse_date("2026-01-16").unwrap())
        );
        assert_eq!(date_of(&ui, "changes"), Value::Int(1));
        assert!(ui.take_events().iter().any(|event| matches!(
            event,
            UiEvent::DateChanged { node, value }
                if *node == field && *value == parse_date("2026-01-16").unwrap()
        )));
        assert!(ui.undo());
        assert_eq!(
            date_of(&ui, "birthday"),
            Value::Date(parse_date("2026-01-15").unwrap())
        );
        assert_eq!(date_of(&ui, "changes"), Value::Int(0));
    }

    #[test]
    fn date_overlay_rebuilds_with_high_contrast_palette() {
        let mut ui = Ui::from_toml(DATE, Size::new(420.0, 360.0));
        let field = ui.document().find("birthday").unwrap();
        ui.set_focus(Some(field));
        ui.key(press(NamedKey::ArrowDown));
        assert!(ui.date_open());
        let panel = ui.date_overlay.as_ref().unwrap().panel;
        let normal = ui
            .resolved(panel)
            .unwrap()
            .style
            .background
            .solid_color()
            .expect("the calendar panel has a solid background");
        assert!(normal.to_rgba8()[0] > 200);
        assert!(ui.set_high_contrast(true));
        let panel = ui.date_overlay.as_ref().unwrap().panel;
        let contrast = ui
            .resolved(panel)
            .unwrap()
            .style
            .background
            .solid_color()
            .expect("the contrast calendar panel has a solid background");
        assert_eq!(contrast.to_rgba8(), [0, 0, 0, 255]);
    }

    #[test]
    fn date_input_bounds_pointer_selection_and_semantic_set_value() {
        let mut ui = Ui::from_toml(DATE, Size::new(420.0, 360.0));
        let field = ui.document().find("birthday").unwrap();
        ui.set_focus(Some(field));
        ui.key(press(NamedKey::ArrowDown));
        ui.key(press_with(NamedKey::PageDown, Modifiers::default()));
        let active = ui
            .semantics()
            .nodes
            .into_iter()
            .find(|node| node.id == SemanticId::Node(field))
            .and_then(|node| node.active_descendant)
            .unwrap();
        assert_eq!(
            ui.semantics()
                .nodes
                .iter()
                .find(|node| node.id == active)
                .and_then(|node| node.label.as_deref()),
            Some("February 15, 2026")
        );
        ui.key(press(NamedKey::Enter));
        assert!(ui.date_open());
        assert_eq!(
            date_of(&ui, "birthday"),
            Value::Date(parse_date("2026-01-15").unwrap())
        );
        ui.key(press(NamedKey::Escape));
        assert!(!ui.date_open());

        ui.key(press(NamedKey::Space));
        assert!(ui.date_open());
        let cell = semantic_label(&ui, "January 17, 2026").expect("the day cell exists");
        let center = Point::new(
            cell.bounds.origin.x + cell.bounds.size.width * 0.5,
            cell.bounds.origin.y + cell.bounds.size.height * 0.5,
        );
        ui.pointer_down(center);
        ui.pointer_up(center);
        assert!(!ui.date_open());
        assert_eq!(
            date_of(&ui, "birthday"),
            Value::Date(parse_date("2026-01-17").unwrap())
        );

        assert!(matches!(
            ui.semantic_action(field, SemanticAction::SetValue("2026-01-20".into())),
            Some(UiEvent::DateChanged { node, value })
                if node == field && value == parse_date("2026-01-20").unwrap()
        ));
        assert_eq!(
            date_of(&ui, "birthday"),
            Value::Date(parse_date("2026-01-20").unwrap())
        );
        assert!(
            ui.semantic_action(field, SemanticAction::SetValue("2026-01-30".into()))
                .is_none()
        );
        assert!(
            ui.semantic_action(field, SemanticAction::SetValue("not a date".into()))
                .is_none()
        );

        ui.store_mut().set(
            &Path::parse("birthday"),
            Value::Date(parse_date("2026-01-03").unwrap()),
        );
        ui.update();
        assert_eq!(ui.validation_error(field), Some("date is before minimum"));
        ui.store_mut().set(
            &Path::parse("birthday"),
            Value::Date(parse_date("2026-01-30").unwrap()),
        );
        ui.update();
        assert_eq!(ui.validation_error(field), Some("date is after maximum"));
        ui.store_mut().set(&Path::parse("birthday"), Value::Null);
        ui.update();
        assert_eq!(
            ui.resolved(field).unwrap().text.as_deref(),
            Some("Pick a date")
        );
        assert_eq!(ui.validation_error(field), None);
    }
}
