use spes_ui::{
    GesturePhase, ImeEvent, Key, KeyState, Modifiers, NamedKey, PointerPhase, ScrollInput,
    ScrollPhase, ScrollSource,
};
use winit::event::{ElementState, Ime, MouseScrollDelta, TouchPhase};
use winit::keyboard::{Key as WinitKey, ModifiersState, NamedKey as WinitNamedKey};

pub fn key(key: &WinitKey) -> Key {
    match key {
        WinitKey::Named(named) => match named {
            WinitNamedKey::Tab => Key::Named(NamedKey::Tab),
            WinitNamedKey::Enter => Key::Named(NamedKey::Enter),
            WinitNamedKey::Space => Key::Named(NamedKey::Space),
            WinitNamedKey::Escape => Key::Named(NamedKey::Escape),
            WinitNamedKey::Backspace => Key::Named(NamedKey::Backspace),
            WinitNamedKey::Delete => Key::Named(NamedKey::Delete),
            WinitNamedKey::Home => Key::Named(NamedKey::Home),
            WinitNamedKey::End => Key::Named(NamedKey::End),
            WinitNamedKey::ArrowLeft => Key::Named(NamedKey::ArrowLeft),
            WinitNamedKey::ArrowRight => Key::Named(NamedKey::ArrowRight),
            WinitNamedKey::ArrowUp => Key::Named(NamedKey::ArrowUp),
            WinitNamedKey::ArrowDown => Key::Named(NamedKey::ArrowDown),
            _ => Key::Unidentified,
        },
        WinitKey::Character(text) => Key::Character(text.to_string()),
        _ => Key::Unidentified,
    }
}

pub fn modifiers(state: ModifiersState) -> Modifiers {
    Modifiers {
        shift: state.shift_key(),
        control: state.control_key(),
        alt: state.alt_key(),
        super_key: state.super_key(),
    }
}

pub fn key_state(state: ElementState) -> KeyState {
    match state {
        ElementState::Pressed => KeyState::Pressed,
        ElementState::Released => KeyState::Released,
    }
}

pub fn ime(event: Ime) -> ImeEvent {
    match event {
        Ime::Enabled => ImeEvent::Enabled,
        Ime::Preedit(text, cursor) => ImeEvent::Preedit { text, cursor },
        Ime::Commit(text) => ImeEvent::Commit(text),
        Ime::Disabled => ImeEvent::Disabled,
    }
}

pub fn pointer_phase(phase: TouchPhase) -> PointerPhase {
    match phase {
        TouchPhase::Started => PointerPhase::Started,
        TouchPhase::Moved => PointerPhase::Moved,
        TouchPhase::Ended => PointerPhase::Ended,
        TouchPhase::Cancelled => PointerPhase::Cancelled,
    }
}

pub fn scroll_phase(phase: TouchPhase) -> ScrollPhase {
    match phase {
        TouchPhase::Started => ScrollPhase::Started,
        TouchPhase::Moved => ScrollPhase::Moved,
        TouchPhase::Ended => ScrollPhase::Ended,
        TouchPhase::Cancelled => ScrollPhase::Cancelled,
    }
}

pub fn gesture_phase(phase: TouchPhase) -> GesturePhase {
    match phase {
        TouchPhase::Started => GesturePhase::Started,
        TouchPhase::Moved => GesturePhase::Moved,
        TouchPhase::Ended => GesturePhase::Ended,
        TouchPhase::Cancelled => GesturePhase::Cancelled,
    }
}

pub fn scroll(delta: MouseScrollDelta, phase: TouchPhase, scale: f32) -> ScrollInput {
    match delta {
        MouseScrollDelta::LineDelta(x, y) => ScrollInput {
            delta: spes_geometry::Point::new(-x * 40.0, -y * 40.0),
            source: ScrollSource::Wheel,
            phase: ScrollPhase::Moved,
        },
        MouseScrollDelta::PixelDelta(position) => ScrollInput {
            delta: spes_geometry::Point::new(
                -position.x as f32 / scale,
                -position.y as f32 / scale,
            ),
            source: ScrollSource::Trackpad,
            phase: scroll_phase(phase),
        },
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use spes_geometry::Point;
    use winit::dpi::PhysicalPosition;

    #[test]
    fn maps_touch_trackpad_and_gesture_phases() {
        assert_eq!(pointer_phase(TouchPhase::Started), PointerPhase::Started);
        assert_eq!(
            pointer_phase(TouchPhase::Cancelled),
            PointerPhase::Cancelled
        );
        assert_eq!(gesture_phase(TouchPhase::Moved), GesturePhase::Moved);
        let trackpad = scroll(
            MouseScrollDelta::PixelDelta(PhysicalPosition::new(10.0, -20.0)),
            TouchPhase::Moved,
            2.0,
        );
        assert_eq!(trackpad.source, ScrollSource::Trackpad);
        assert_eq!(trackpad.phase, ScrollPhase::Moved);
        assert_eq!(trackpad.delta, Point::new(-5.0, 10.0));
        let wheel = scroll(
            MouseScrollDelta::LineDelta(1.0, -2.0),
            TouchPhase::Moved,
            2.0,
        );
        assert_eq!(wheel.source, ScrollSource::Wheel);
        assert_eq!(wheel.delta, Point::new(-40.0, 80.0));
    }
}
