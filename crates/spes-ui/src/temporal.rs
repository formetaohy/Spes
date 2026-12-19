use super::{Ui, UiEvent, UiResources};
use crate::input::{Key, KeyInput, KeyState, NamedKey};
use spes_color::Color;
use spes_data::{
    Date, DateTime, Month, Time, Value, days_in_month, parse_datetime, parse_time, resolve_path,
    today,
};
use spes_document::{
    Binding, ColorScheme, Display, NodeId, ResolvedNode, ResolvedSpan, Role, TextDecoration,
    TextStylePatch, UnderlineStyle,
};
use spes_geometry::Point;
use std::ops::Range;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum TemporalSegment {
    Year,
    Month,
    Day,
    Hour,
    Minute,
    Second,
}

impl TemporalSegment {
    fn min(self) -> u32 {
        match self {
            Self::Year | Self::Month | Self::Day => 1,
            Self::Hour | Self::Minute | Self::Second => 0,
        }
    }

    fn max(self) -> u32 {
        match self {
            Self::Year => 9999,
            Self::Month => 12,
            Self::Day => 31,
            Self::Hour => 23,
            Self::Minute | Self::Second => 59,
        }
    }

    fn width(self) -> usize {
        match self {
            Self::Year => 4,
            Self::Month | Self::Day | Self::Hour | Self::Minute | Self::Second => 2,
        }
    }
}

fn time_range(segment: TemporalSegment) -> Range<usize> {
    match segment {
        TemporalSegment::Hour => 0..2,
        TemporalSegment::Minute => 3..5,
        TemporalSegment::Second => 6..8,
        _ => unreachable!("a time input carries clock segments"),
    }
}

fn datetime_range(segment: TemporalSegment) -> Range<usize> {
    match segment {
        TemporalSegment::Year => 0..4,
        TemporalSegment::Month => 5..7,
        TemporalSegment::Day => 8..10,
        TemporalSegment::Hour => 11..13,
        TemporalSegment::Minute => 14..16,
        TemporalSegment::Second => 17..19,
    }
}

fn segment_range(role: Role, segment: TemporalSegment) -> Range<usize> {
    match role {
        Role::TimeInput => time_range(segment),
        Role::DateTimeInput => datetime_range(segment),
        _ => panic!("the role {role:?} is not a segmented temporal input"),
    }
}

const TIME_SEGMENTS: [TemporalSegment; 3] = [
    TemporalSegment::Hour,
    TemporalSegment::Minute,
    TemporalSegment::Second,
];

const DATETIME_SEGMENTS: [TemporalSegment; 6] = [
    TemporalSegment::Year,
    TemporalSegment::Month,
    TemporalSegment::Day,
    TemporalSegment::Hour,
    TemporalSegment::Minute,
    TemporalSegment::Second,
];

fn segments(role: Role) -> &'static [TemporalSegment] {
    match role {
        Role::TimeInput => &TIME_SEGMENTS,
        Role::DateTimeInput => &DATETIME_SEGMENTS,
        _ => panic!("the role {role:?} is not a segmented temporal input"),
    }
}

#[derive(Clone, Debug)]
pub(crate) struct TemporalEdit {
    node: NodeId,
    segment: TemporalSegment,
    buffer: String,
}

#[derive(Clone, Copy, Debug, PartialEq)]
enum TemporalValue {
    Time(Time),
    DateTime(DateTime),
}

impl TemporalValue {
    fn into_value(self) -> Value {
        match self {
            Self::Time(time) => Value::Time(time),
            Self::DateTime(datetime) => Value::DateTime(datetime),
        }
    }
}

struct DigitOutcome {
    value: Option<TemporalValue>,
    buffer: String,
    advance: bool,
}

fn midnight() -> Time {
    Time::from_hms(0, 0, 0).expect("midnight is a valid clock time")
}

fn edit_label(role: Role) -> &'static str {
    match role {
        Role::TimeInput => "Edit time",
        Role::DateTimeInput => "Edit date and time",
        _ => panic!("the role {role:?} is not a segmented temporal input"),
    }
}

impl Ui {
    fn temporal_default_value(&self, id: NodeId, role: Role) -> Option<TemporalValue> {
        let resolved = self.resolved.get(&id)?;
        match role {
            Role::TimeInput => {
                let resolved = resolved.time.as_ref()?;
                Some(TemporalValue::Time(
                    resolved.value().or(resolved.min()).unwrap_or_else(midnight),
                ))
            }
            Role::DateTimeInput => {
                let resolved = resolved.datetime.as_ref()?;
                Some(TemporalValue::DateTime(
                    resolved
                        .value()
                        .or(resolved.min())
                        .unwrap_or_else(|| DateTime::new(today(), midnight())),
                ))
            }
            _ => None,
        }
    }

    fn temporal_current_value(&self, id: NodeId, role: Role) -> Option<TemporalValue> {
        let resolved = self.resolved.get(&id)?;
        match role {
            Role::TimeInput => resolved
                .time
                .as_ref()
                .and_then(|time| time.value())
                .map(TemporalValue::Time)
                .or_else(|| self.temporal_default_value(id, role)),
            Role::DateTimeInput => resolved
                .datetime
                .as_ref()
                .and_then(|datetime| datetime.value())
                .map(TemporalValue::DateTime)
                .or_else(|| self.temporal_default_value(id, role)),
            _ => None,
        }
    }

    fn temporal_display(&self, id: NodeId, role: Role) -> Option<String> {
        let resolved = self.resolved.get(&id)?;
        match role {
            Role::TimeInput => resolved
                .time
                .as_ref()
                .map(|time| time.display().to_string()),
            Role::DateTimeInput => resolved
                .datetime
                .as_ref()
                .map(|datetime| datetime.display().to_string()),
            _ => None,
        }
    }

    fn temporal_is_enabled(&self, id: NodeId, role: Role, value: TemporalValue) -> bool {
        let Some(resolved) = self.resolved.get(&id) else {
            return false;
        };
        match (role, value) {
            (Role::TimeInput, TemporalValue::Time(time)) => resolved
                .time
                .as_ref()
                .is_some_and(|resolved| resolved.is_enabled(time)),
            (Role::DateTimeInput, TemporalValue::DateTime(datetime)) => resolved
                .datetime
                .as_ref()
                .is_some_and(|resolved| resolved.is_enabled(datetime)),
            _ => false,
        }
    }

    fn temporal_with_segment(
        &self,
        id: NodeId,
        role: Role,
        segment: TemporalSegment,
        number: u32,
    ) -> Option<TemporalValue> {
        let current = self.temporal_current_value(id, role)?;
        let next = match current {
            TemporalValue::Time(time) => {
                let hour = time.hour();
                let minute = time.minute();
                let second = time.second();
                let nanosecond = time.nanosecond();
                let (hour, minute, second, nanosecond) = match segment {
                    TemporalSegment::Hour => {
                        (u8::try_from(number).ok()?, minute, second, nanosecond)
                    }
                    TemporalSegment::Minute => {
                        (hour, u8::try_from(number).ok()?, second, nanosecond)
                    }
                    TemporalSegment::Second => (hour, minute, u8::try_from(number).ok()?, 0),
                    _ => return None,
                };
                TemporalValue::Time(Time::from_hms_nano(hour, minute, second, nanosecond).ok()?)
            }
            TemporalValue::DateTime(datetime) => {
                let date = datetime.date();
                let time = datetime.time();
                let (date, time) = match segment {
                    TemporalSegment::Year => {
                        let year = i32::try_from(number).ok()?;
                        if !(1..=9999).contains(&year) {
                            return None;
                        }
                        let month = date.month();
                        let day = date.day().min(days_in_month(year, month));
                        (Date::from_calendar_date(year, month, day).ok()?, time)
                    }
                    TemporalSegment::Month => {
                        let month = Month::try_from(u8::try_from(number).ok()?).ok()?;
                        let day = date.day().min(days_in_month(date.year(), month));
                        (
                            Date::from_calendar_date(date.year(), month, day).ok()?,
                            time,
                        )
                    }
                    TemporalSegment::Day => {
                        let day = u8::try_from(number).ok()?;
                        let max = days_in_month(date.year(), date.month());
                        if day == 0 || day > max {
                            return None;
                        }
                        (
                            Date::from_calendar_date(date.year(), date.month(), day).ok()?,
                            time,
                        )
                    }
                    TemporalSegment::Hour => (
                        date,
                        Time::from_hms_nano(
                            u8::try_from(number).ok()?,
                            time.minute(),
                            time.second(),
                            time.nanosecond(),
                        )
                        .ok()?,
                    ),
                    TemporalSegment::Minute => (
                        date,
                        Time::from_hms_nano(
                            time.hour(),
                            u8::try_from(number).ok()?,
                            time.second(),
                            time.nanosecond(),
                        )
                        .ok()?,
                    ),
                    TemporalSegment::Second => (
                        date,
                        Time::from_hms_nano(
                            time.hour(),
                            time.minute(),
                            u8::try_from(number).ok()?,
                            0,
                        )
                        .ok()?,
                    ),
                };
                TemporalValue::DateTime(datetime.with_date(date).with_time(time))
            }
        };
        self.temporal_is_enabled(id, role, next).then_some(next)
    }

    fn temporal_segment_number(
        &self,
        id: NodeId,
        role: Role,
        segment: TemporalSegment,
    ) -> Option<u32> {
        let current = self.temporal_current_value(id, role)?;
        Some(match (current, segment) {
            (TemporalValue::Time(time), TemporalSegment::Hour) => u32::from(time.hour()),
            (TemporalValue::Time(time), TemporalSegment::Minute) => u32::from(time.minute()),
            (TemporalValue::Time(time), TemporalSegment::Second) => u32::from(time.second()),
            (TemporalValue::DateTime(datetime), TemporalSegment::Year) => {
                u32::try_from(datetime.date().year()).unwrap_or(1)
            }
            (TemporalValue::DateTime(datetime), TemporalSegment::Month) => {
                u32::from(u8::from(datetime.date().month()))
            }
            (TemporalValue::DateTime(datetime), TemporalSegment::Day) => {
                u32::from(datetime.date().day())
            }
            (TemporalValue::DateTime(datetime), TemporalSegment::Hour) => {
                u32::from(datetime.time().hour())
            }
            (TemporalValue::DateTime(datetime), TemporalSegment::Minute) => {
                u32::from(datetime.time().minute())
            }
            (TemporalValue::DateTime(datetime), TemporalSegment::Second) => {
                u32::from(datetime.time().second())
            }
            _ => return None,
        })
    }

    fn temporal_adjust_segment(
        &self,
        id: NodeId,
        role: Role,
        segment: TemporalSegment,
        delta: i32,
    ) -> Option<TemporalValue> {
        let current = self.temporal_current_value(id, role)?;
        let value = self.temporal_segment_number(id, role, segment)?;
        let (min, max) = (segment.min(), segment.max());
        let max = if segment == TemporalSegment::Day {
            match current {
                TemporalValue::DateTime(datetime) => u32::from(days_in_month(
                    datetime.date().year(),
                    datetime.date().month(),
                )),
                TemporalValue::Time(_) => return None,
            }
        } else {
            max
        };
        let next = if segment == TemporalSegment::Year {
            (value as i32)
                .saturating_add(delta)
                .clamp(min as i32, max as i32) as u32
        } else {
            let span = max as i32 - min as i32 + 1;
            (value as i32 - min as i32 + delta).rem_euclid(span) as u32 + min
        };
        self.temporal_with_segment(id, role, segment, next)
    }

    fn type_temporal_digit(
        &self,
        id: NodeId,
        role: Role,
        segment: TemporalSegment,
        buffer: &str,
        digit: char,
    ) -> DigitOutcome {
        let width = segment.width();
        let (min, max) = (segment.min(), segment.max());
        let mut raw = buffer.to_string();
        raw.push(digit);
        let parsed: u32 = raw
            .parse()
            .expect("a temporal digit buffer holds ASCII digits");
        if raw.len() >= width {
            let candidate = if parsed >= min && parsed <= max {
                Some(parsed)
            } else {
                digit
                    .to_digit(10)
                    .filter(|last| *last >= min && *last <= max)
            };
            let value =
                candidate.and_then(|number| self.temporal_with_segment(id, role, segment, number));
            return DigitOutcome {
                advance: value.is_some(),
                value,
                buffer: String::new(),
            };
        }
        let remaining = width - raw.len();
        let factor = 10u32.pow(remaining as u32);
        let low = parsed.saturating_mul(factor);
        let high = low.saturating_add(factor.saturating_sub(1));
        let has_continuation = low <= max && high >= min;
        if parsed >= min && parsed <= max {
            let value = self.temporal_with_segment(id, role, segment, parsed);
            let advance = !has_continuation && value.is_some();
            return DigitOutcome {
                buffer: if has_continuation { raw } else { String::new() },
                value,
                advance,
            };
        }
        DigitOutcome {
            buffer: if has_continuation { raw } else { String::new() },
            value: None,
            advance: false,
        }
    }

    fn active_temporal_segment(&self, id: NodeId, role: Role) -> TemporalSegment {
        self.temporal_edit
            .as_ref()
            .filter(|edit| edit.node == id)
            .map_or(segments(role)[0], |edit| edit.segment)
    }

    pub(crate) fn apply_temporal_meta(&self, id: NodeId, resolved: &mut ResolvedNode) {
        let role = self.document.node(id).role();
        if !matches!(role, Role::TimeInput | Role::DateTimeInput) || self.focused != Some(id) {
            return;
        }
        let Some(display) = self.temporal_display(id, role) else {
            return;
        };
        if display.is_empty() {
            return;
        }
        let active = self.active_temporal_segment(id, role);
        let accent = if self.high_contrast {
            Color::from_rgba8(0, 255, 255, 255)
        } else if self.color_scheme == ColorScheme::Dark {
            Color::from_rgba8(96, 165, 250, 255)
        } else {
            Color::from_rgba8(37, 99, 235, 255)
        };
        let active_patch = TextStylePatch {
            color: Some(accent),
            decoration: Some(TextDecoration {
                underline: UnderlineStyle::Single,
                ..TextDecoration::default()
            }),
            decoration_color: Some(accent),
            ..TextStylePatch::default()
        };
        let mut spans = Vec::new();
        let mut cursor = 0;
        for segment in segments(role) {
            let range = segment_range(role, *segment);
            let start = range.start.min(display.len());
            let end = range.end.min(display.len());
            if start > cursor {
                spans.push(ResolvedSpan {
                    text: display[cursor..start].to_string(),
                    style: TextStylePatch::default(),
                });
            }
            if end > start {
                spans.push(ResolvedSpan {
                    text: display[start..end].to_string(),
                    style: if *segment == active {
                        active_patch.clone()
                    } else {
                        TextStylePatch::default()
                    },
                });
            }
            cursor = cursor.max(end);
        }
        if cursor < display.len() {
            spans.push(ResolvedSpan {
                text: display[cursor..].to_string(),
                style: TextStylePatch::default(),
            });
        }
        resolved.spans = spans;
    }

    fn refresh_temporal_style_with(&mut self, resources: &mut UiResources, id: NodeId) {
        if self.document.contains(id) && self.resolved.contains_key(&id) {
            self.apply_state_change(resources, &[Some(id)]);
        }
    }

    pub(crate) fn sync_temporal_focus(&mut self, focus: Option<NodeId>) {
        if self
            .temporal_edit
            .as_ref()
            .is_some_and(|edit| Some(edit.node) != focus)
        {
            self.temporal_edit = None;
        }
    }

    pub(crate) fn begin_temporal_pointer_segment(&mut self, id: NodeId, position: Point) {
        let role = self.document.node(id).role();
        if !matches!(role, Role::TimeInput | Role::DateTimeInput) {
            return;
        }
        let Some(rect) = self.layout.rect(id).copied() else {
            return;
        };
        let Some(resolved) = self.resolved.get(&id) else {
            return;
        };
        let local = self.layout.transform(id).inverse().apply(position);
        let inset = resolved.style.border_width;
        let padding = resolved.style.padding;
        let left = rect.origin.x + inset.left + padding.left;
        let right = rect.origin.x + rect.size.width - inset.right - padding.right;
        let ratio = if right > left {
            ((local.x - left) / (right - left)).clamp(0.0, 0.9999)
        } else {
            0.0
        };
        let display = self
            .temporal_display(id, role)
            .filter(|display| !display.is_empty());
        let segment = match display {
            Some(display) => {
                let chars = display.chars().count().max(1);
                let index = (ratio * chars as f32) as usize;
                let byte = display
                    .char_indices()
                    .nth(index)
                    .map_or(display.len(), |(offset, _)| offset);
                segments(role)
                    .iter()
                    .copied()
                    .find(|segment| {
                        let range = segment_range(role, *segment);
                        byte < range.end
                    })
                    .unwrap_or(
                        *segments(role)
                            .last()
                            .expect("temporal inputs have segments"),
                    )
            }
            None => segments(role)[0],
        };
        self.temporal_edit = Some(TemporalEdit {
            node: id,
            segment,
            buffer: String::new(),
        });
    }

    fn commit_temporal_with(
        &mut self,
        resources: &mut UiResources,
        id: NodeId,
        value: TemporalValue,
        coalesce: bool,
        label: &str,
    ) -> Option<UiEvent> {
        if !self.document.contains(id) {
            return None;
        }
        let role = self.document.node(id).role();
        match (role, value) {
            (Role::TimeInput, TemporalValue::Time(_))
            | (Role::DateTimeInput, TemporalValue::DateTime(_)) => {}
            _ => return None,
        }
        let node = self.document.node(id);
        let Some(Binding::Path(path)) = node.value_binding().cloned() else {
            return None;
        };
        let resolved_node = self.resolved.get(&id)?;
        if !resolved_node.visible
            || resolved_node.disabled
            || resolved_node.read_only
            || resolved_node.style.display == Display::None
        {
            return None;
        }
        let enabled = match (role, value) {
            (Role::TimeInput, TemporalValue::Time(time)) => {
                let resolved = resolved_node.time.as_ref()?;
                if resolved.value() == Some(time) {
                    return None;
                }
                resolved.is_enabled(time)
            }
            (Role::DateTimeInput, TemporalValue::DateTime(datetime)) => {
                let resolved = resolved_node.datetime.as_ref()?;
                if resolved.value() == Some(datetime) {
                    return None;
                }
                resolved.is_enabled(datetime)
            }
            _ => return None,
        };
        if !enabled {
            return None;
        }
        let path = resolve_path(&path, node.scope());
        if coalesce {
            let key = self.edit_history_key(id);
            self.store.begin_coalesced_transaction(label, key);
        } else {
            self.finish_edit_session();
            self.store.begin_transaction(label);
        }
        if !self.store.set_exact(&path, value.into_value()) {
            self.store.commit_transaction();
            return None;
        }
        self.update_with(resources);
        let event = match value {
            TemporalValue::Time(time) => UiEvent::TimeChanged {
                node: id,
                value: time,
            },
            TemporalValue::DateTime(datetime) => UiEvent::DateTimeChanged {
                node: id,
                value: datetime,
            },
        };
        self.events.push(event.clone());
        let session = self.edit_session;
        self.invoke_change_action_with(resources, id);
        if self.edit_session.is_none()
            && let Some(session) = session
        {
            self.edit_session = Some(session);
        }
        self.store.commit_transaction();
        Some(event)
    }

    fn set_temporal_segment_with(
        &mut self,
        resources: &mut UiResources,
        id: NodeId,
        segment: TemporalSegment,
    ) {
        if let Some(edit) = self.temporal_edit.as_mut() {
            edit.segment = segment;
            edit.buffer.clear();
        }
        self.refresh_temporal_style_with(resources, id);
    }

    pub(crate) fn temporal_input_key_with(
        &mut self,
        resources: &mut UiResources,
        input: &KeyInput,
    ) -> Option<Option<UiEvent>> {
        if input.state != KeyState::Pressed {
            return None;
        }
        let id = self.focused?;
        let role = self.document.node(id).role();
        if !matches!(role, Role::TimeInput | Role::DateTimeInput) {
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
        let read_only = resolved_node.read_only;
        let segs = segments(role);
        if self
            .temporal_edit
            .as_ref()
            .is_none_or(|edit| edit.node != id)
        {
            self.temporal_edit = Some(TemporalEdit {
                node: id,
                segment: segs[0],
                buffer: String::new(),
            });
        }
        let current_segment = self
            .temporal_edit
            .as_ref()
            .expect("the temporal edit is initialized")
            .segment;
        let index = segs
            .iter()
            .position(|segment| *segment == current_segment)
            .expect("the active temporal segment belongs to the role");
        if read_only {
            return matches!(
                input.key,
                Key::Named(
                    NamedKey::ArrowLeft
                        | NamedKey::ArrowRight
                        | NamedKey::ArrowUp
                        | NamedKey::ArrowDown
                        | NamedKey::Home
                        | NamedKey::End
                        | NamedKey::Enter
                        | NamedKey::Escape
                )
            )
            .then_some(None);
        }
        match &input.key {
            Key::Named(NamedKey::ArrowLeft) => {
                let next = segs[index.saturating_sub(1)];
                self.set_temporal_segment_with(resources, id, next);
                Some(None)
            }
            Key::Named(NamedKey::ArrowRight) => {
                let next = segs[(index + 1).min(segs.len() - 1)];
                self.set_temporal_segment_with(resources, id, next);
                Some(None)
            }
            Key::Named(NamedKey::Home) => {
                let next = segs[0];
                self.set_temporal_segment_with(resources, id, next);
                Some(None)
            }
            Key::Named(NamedKey::End) => {
                let next = *segs.last().expect("temporal inputs have segments");
                self.set_temporal_segment_with(resources, id, next);
                Some(None)
            }
            Key::Named(NamedKey::ArrowUp | NamedKey::ArrowDown) => {
                let delta = if matches!(input.key, Key::Named(NamedKey::ArrowUp)) {
                    1
                } else {
                    -1
                };
                if let Some(edit) = self.temporal_edit.as_mut() {
                    edit.buffer.clear();
                }
                if let Some(value) = self.temporal_adjust_segment(id, role, current_segment, delta)
                {
                    self.commit_temporal_with(resources, id, value, true, edit_label(role));
                }
                Some(None)
            }
            Key::Named(NamedKey::Backspace | NamedKey::Delete) => {
                if let Some(edit) = self.temporal_edit.as_mut() {
                    edit.buffer.clear();
                }
                if let Some(value) =
                    self.temporal_with_segment(id, role, current_segment, current_segment.min())
                {
                    self.commit_temporal_with(resources, id, value, true, edit_label(role));
                }
                Some(None)
            }
            Key::Named(NamedKey::Enter) => {
                if let Some(edit) = self.temporal_edit.as_mut() {
                    edit.buffer.clear();
                }
                self.finish_edit_session();
                Some(None)
            }
            Key::Named(NamedKey::Escape) => {
                if let Some(edit) = self.temporal_edit.as_mut() {
                    edit.buffer.clear();
                }
                self.finish_edit_session();
                None
            }
            Key::Character(text) => {
                let mut handled = false;
                let mut segment = current_segment;
                let mut buffer = self
                    .temporal_edit
                    .as_ref()
                    .expect("the temporal edit is initialized")
                    .buffer
                    .clone();
                for ch in text.chars() {
                    if !ch.is_ascii_digit() {
                        continue;
                    }
                    handled = true;
                    let outcome = self.type_temporal_digit(id, role, segment, &buffer, ch);
                    buffer = outcome.buffer;
                    if outcome.advance {
                        let at = segs
                            .iter()
                            .position(|candidate| *candidate == segment)
                            .expect("the active temporal segment belongs to the role");
                        segment = segs[(at + 1).min(segs.len() - 1)];
                    }
                    if let Some(edit) = self.temporal_edit.as_mut() {
                        edit.segment = segment;
                        edit.buffer = buffer.clone();
                    }
                    if let Some(value) = outcome.value {
                        self.commit_temporal_with(resources, id, value, true, edit_label(role));
                    }
                }
                if handled {
                    self.refresh_temporal_style_with(resources, id);
                    Some(None)
                } else {
                    None
                }
            }
            _ => None,
        }
    }

    pub(crate) fn time_semantic_set_value_with(
        &mut self,
        resources: &mut UiResources,
        id: NodeId,
        text: String,
    ) -> Option<UiEvent> {
        if !self.document.node(id).role().is_time_input() {
            return None;
        }
        let time = parse_time(text.trim())?;
        if let Some(edit) = self.temporal_edit.as_mut().filter(|edit| edit.node == id) {
            edit.buffer.clear();
        }
        self.commit_temporal_with(resources, id, TemporalValue::Time(time), false, "Set time")
    }

    pub(crate) fn datetime_semantic_set_value_with(
        &mut self,
        resources: &mut UiResources,
        id: NodeId,
        text: String,
    ) -> Option<UiEvent> {
        if !self.document.node(id).role().is_datetime_input() {
            return None;
        }
        let datetime = parse_datetime(text.trim())?;
        if let Some(edit) = self.temporal_edit.as_mut().filter(|edit| edit.node == id) {
            edit.buffer.clear();
        }
        self.commit_temporal_with(
            resources,
            id,
            TemporalValue::DateTime(datetime),
            false,
            "Set date and time",
        )
    }

    pub(crate) fn temporal_semantic_step_with(
        &mut self,
        resources: &mut UiResources,
        id: NodeId,
        direction: f32,
    ) -> Option<UiEvent> {
        let role = self.document.node(id).role();
        if !matches!(role, Role::TimeInput | Role::DateTimeInput) {
            return None;
        }
        let segment = self
            .temporal_edit
            .as_ref()
            .filter(|edit| edit.node == id)
            .map_or(segments(role)[0], |edit| edit.segment);
        let delta = if direction >= 0.0 { 1 } else { -1 };
        let value = self.temporal_adjust_segment(id, role, segment, delta)?;
        if let Some(edit) = self.temporal_edit.as_mut().filter(|edit| edit.node == id) {
            edit.buffer.clear();
        }
        let label = match role {
            Role::TimeInput => "Adjust time",
            Role::DateTimeInput => "Adjust date and time",
            _ => unreachable!("the role is a temporal input"),
        };
        self.commit_temporal_with(resources, id, value, false, label)
    }
}

#[cfg(test)]
mod tests {
    use crate::{SemanticAction, SemanticId, Ui, UiEvent};
    use spes_data::{Path, Value, parse_datetime, parse_time};
    use spes_document::Role;
    use spes_geometry::Size;

    const TEMPORAL: &str = r##"
        [data]
        alarm = 07:30:00
        min_time = 06:00:00
        max_time = 09:00:00
        meeting = 2026-12-19T10:00:00
        min_meeting = 2020-01-01T00:00:00
        max_meeting = 2030-12-31T23:59:59
        changes = 0

        [actions]
        bump = { add = { path = "changes", by = 1 } }

        [ui]
        width = 480
        height = 320

        [[ui.children]]
        name = "alarm"
        role = "time_input"
        value = "{alarm}"
        min = "{min_time}"
        max = "{max_time}"
        label = "Alarm"
        placeholder = "Set time"
        on_change = "bump"
        focusable = true
        pointer = true
        width = 200
        height = 36
        position = "absolute"
        left = 20
        top = 20

        [[ui.children]]
        name = "meeting"
        role = "date_time_input"
        value = "{meeting}"
        min = "{min_meeting}"
        max = "{max_meeting}"
        label = "Meeting"
        on_change = "bump"
        focusable = true
        pointer = true
        width = 260
        height = 36
        position = "absolute"
        left = 20
        top = 80
    "##;

    fn value_of(ui: &Ui, path: &str) -> Value {
        ui.store().expect(&Path::parse(path)).clone()
    }

    fn type_text(ui: &mut Ui, text: &str) {
        for ch in text.chars() {
            ui.key(crate::KeyInput::new(
                crate::Key::Character(ch.to_string()),
                crate::KeyState::Pressed,
            ));
        }
    }

    #[test]
    fn time_input_edits_segments_with_single_session_undo_and_bounds() {
        let mut ui = Ui::from_toml(TEMPORAL, Size::new(480.0, 320.0));
        let alarm = ui.document().find("alarm").unwrap();
        assert_eq!(
            ui.resolved(alarm).unwrap().text.as_deref(),
            Some("07:30:00")
        );
        let semantics = ui.semantics();
        let node = semantics
            .nodes
            .iter()
            .find(|node| node.id == SemanticId::Node(alarm))
            .unwrap();
        assert_eq!(node.role, Role::TimeInput);
        assert_eq!(node.value.as_deref(), Some("07:30:00"));
        assert!(node.time_writable);

        ui.set_focus(Some(alarm));
        ui.key(crate::KeyInput::new(
            crate::Key::Named(crate::NamedKey::ArrowRight),
            crate::KeyState::Pressed,
        ));
        for _ in 0..2 {
            ui.key(crate::KeyInput::new(
                crate::Key::Named(crate::NamedKey::ArrowUp),
                crate::KeyState::Pressed,
            ));
        }
        assert_eq!(
            value_of(&ui, "alarm"),
            Value::Time(parse_time("07:32:00").unwrap())
        );
        assert_eq!(value_of(&ui, "changes"), Value::Int(2));
        let events = ui.take_events();
        assert!(events.iter().any(|event| matches!(
            event,
            UiEvent::TimeChanged { node, value } if *node == alarm && *value == parse_time("07:32:00").unwrap()
        )));
        assert!(ui.undo());
        assert_eq!(
            value_of(&ui, "alarm"),
            Value::Time(parse_time("07:30:00").unwrap())
        );
        assert_eq!(value_of(&ui, "changes"), Value::Int(0));

        ui.set_focus(Some(alarm));
        ui.key(crate::KeyInput::new(
            crate::Key::Named(crate::NamedKey::Home),
            crate::KeyState::Pressed,
        ));
        type_text(&mut ui, "10");
        assert_eq!(
            value_of(&ui, "alarm"),
            Value::Time(parse_time("07:30:00").unwrap())
        );
        type_text(&mut ui, "08");
        assert_eq!(
            value_of(&ui, "alarm"),
            Value::Time(parse_time("08:30:00").unwrap())
        );
        assert!(ui.undo());
        assert_eq!(
            value_of(&ui, "alarm"),
            Value::Time(parse_time("07:30:00").unwrap())
        );

        ui.set_focus(None);
        assert!(matches!(
            ui.semantic_action(alarm, SemanticAction::SetValue("06:15:30".into())),
            Some(UiEvent::TimeChanged { node, value })
                if node == alarm && value == parse_time("06:15:30").unwrap()
        ));
        assert!(matches!(
            ui.semantic_action(alarm, SemanticAction::Increment),
            Some(UiEvent::TimeChanged { node, value })
                if node == alarm && value == parse_time("07:15:30").unwrap()
        ));
        assert!(matches!(
            ui.semantic_action(alarm, SemanticAction::Increment),
            Some(UiEvent::TimeChanged { node, value })
                if node == alarm && value == parse_time("08:15:30").unwrap()
        ));
        assert!(
            ui.semantic_action(alarm, SemanticAction::Increment)
                .is_none()
        );
        assert!(
            ui.semantic_action(alarm, SemanticAction::SetValue("10:00:00".into()))
                .is_none()
        );
        assert!(
            ui.semantic_action(alarm, SemanticAction::SetValue("not a time".into()))
                .is_none()
        );

        ui.store_mut().set(
            &Path::parse("alarm"),
            Value::Time(parse_time("05:00:00").unwrap()),
        );
        ui.update();
        assert_eq!(ui.validation_error(alarm), Some("time is before minimum"));
        ui.store_mut().set(
            &Path::parse("alarm"),
            Value::Time(parse_time("10:00:00").unwrap()),
        );
        ui.update();
        assert_eq!(ui.validation_error(alarm), Some("time is after maximum"));
        ui.store_mut().set(&Path::parse("alarm"), Value::Null);
        ui.update();
        assert_eq!(
            ui.resolved(alarm).unwrap().text.as_deref(),
            Some("Set time")
        );
        assert_eq!(ui.validation_error(alarm), None);
    }

    #[test]
    fn time_input_pointer_selects_segment_and_rejects_out_of_range_adjustment() {
        let mut ui = Ui::from_toml(TEMPORAL, Size::new(480.0, 320.0));
        let alarm = ui.document().find("alarm").unwrap();
        let rect = *ui.layout.rect(alarm).unwrap();
        let right = spes_geometry::Point::new(rect.right() - 8.0, rect.origin.y + 12.0);
        ui.pointer_down(right);
        ui.pointer_up(right);
        assert_eq!(ui.focused(), Some(alarm));
        ui.key(crate::KeyInput::new(
            crate::Key::Named(crate::NamedKey::ArrowUp),
            crate::KeyState::Pressed,
        ));
        assert_eq!(
            value_of(&ui, "alarm"),
            Value::Time(parse_time("07:30:01").unwrap())
        );

        ui.store_mut().set(
            &Path::parse("alarm"),
            Value::Time(parse_time("08:59:59").unwrap()),
        );
        ui.update();
        ui.set_focus(Some(alarm));
        ui.key(crate::KeyInput::new(
            crate::Key::Named(crate::NamedKey::Home),
            crate::KeyState::Pressed,
        ));
        ui.key(crate::KeyInput::new(
            crate::Key::Named(crate::NamedKey::ArrowUp),
            crate::KeyState::Pressed,
        ));
        assert_eq!(
            value_of(&ui, "alarm"),
            Value::Time(parse_time("08:59:59").unwrap())
        );
    }

    #[test]
    fn datetime_input_segments_semantics_and_validation() {
        let mut ui = Ui::from_toml(TEMPORAL, Size::new(480.0, 320.0));
        let meeting = ui.document().find("meeting").unwrap();
        assert_eq!(
            ui.resolved(meeting).unwrap().text.as_deref(),
            Some("2026-12-19T10:00:00")
        );
        let semantics = ui.semantics();
        let node = semantics
            .nodes
            .iter()
            .find(|node| node.id == SemanticId::Node(meeting))
            .unwrap();
        assert_eq!(node.role, Role::DateTimeInput);
        assert_eq!(node.value.as_deref(), Some("2026-12-19T10:00:00"));
        assert!(node.time_writable);

        ui.set_focus(Some(meeting));
        type_text(&mut ui, "2027");
        assert_eq!(
            value_of(&ui, "meeting"),
            Value::DateTime(parse_datetime("2027-12-19T10:00:00").unwrap())
        );
        ui.key(crate::KeyInput::new(
            crate::Key::Named(crate::NamedKey::ArrowDown),
            crate::KeyState::Pressed,
        ));
        assert_eq!(
            value_of(&ui, "meeting"),
            Value::DateTime(parse_datetime("2027-11-19T10:00:00").unwrap())
        );
        let events = ui.take_events();
        assert!(events.iter().any(|event| matches!(
            event,
            UiEvent::DateTimeChanged { node, value }
                if *node == meeting && *value == parse_datetime("2027-11-19T10:00:00").unwrap()
        )));
        assert!(ui.undo());
        assert_eq!(
            value_of(&ui, "meeting"),
            Value::DateTime(parse_datetime("2026-12-19T10:00:00").unwrap())
        );
        assert_eq!(value_of(&ui, "changes"), Value::Int(0));

        assert!(matches!(
            ui.semantic_action(meeting, SemanticAction::SetValue("2026-12-31T23:59:59".into())),
            Some(UiEvent::DateTimeChanged { node, value })
                if node == meeting
                    && value == parse_datetime("2026-12-31T23:59:59").unwrap()
        ));
        ui.set_focus(None);
        assert!(matches!(
            ui.semantic_action(meeting, SemanticAction::Decrement),
            Some(UiEvent::DateTimeChanged { node, value })
                if node == meeting
                    && value == parse_datetime("2025-12-31T23:59:59").unwrap()
        ));
        assert!(
            ui.semantic_action(
                meeting,
                SemanticAction::SetValue("2031-01-01T00:00:00".into())
            )
            .is_none()
        );

        ui.store_mut().set(
            &Path::parse("meeting"),
            Value::DateTime(parse_datetime("2031-01-01T00:00:00").unwrap()),
        );
        ui.update();
        assert_eq!(
            ui.validation_error(meeting),
            Some("datetime is after maximum")
        );
        ui.store_mut().set(
            &Path::parse("meeting"),
            Value::DateTime(parse_datetime("2019-12-31T23:59:59").unwrap()),
        );
        ui.update();
        assert_eq!(
            ui.validation_error(meeting),
            Some("datetime is before minimum")
        );
    }
}
