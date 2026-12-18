use spes_ui::{ImeEvent, Key, KeyState, Modifiers, NamedKey};
use winit::event::{ElementState, Ime};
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
