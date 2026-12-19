use spes_geometry::Point;
use std::fmt::{self, Display, Formatter};

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum PointerId {
    Mouse,
    Pen(u64),
    Touch(u64),
}

impl PointerId {
    pub fn is_touch(self) -> bool {
        matches!(self, Self::Touch(_))
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum PointerKind {
    Mouse,
    Pen,
    Touch,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum PointerPhase {
    Started,
    Moved,
    Ended,
    Cancelled,
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct PointerEvent {
    pub pointer: PointerId,
    pub kind: PointerKind,
    pub phase: PointerPhase,
    pub position: Point,
    pub pressure: Option<f32>,
    pub primary: bool,
    pub modifiers: Modifiers,
}

impl PointerEvent {
    pub fn mouse(phase: PointerPhase, position: Point) -> Self {
        Self {
            pointer: PointerId::Mouse,
            kind: PointerKind::Mouse,
            phase,
            position,
            pressure: None,
            primary: true,
            modifiers: Modifiers::default(),
        }
    }

    pub fn touch(
        id: u64,
        phase: PointerPhase,
        position: Point,
        pressure: Option<f32>,
        primary: bool,
    ) -> Self {
        Self {
            pointer: PointerId::Touch(id),
            kind: PointerKind::Touch,
            phase,
            position,
            pressure,
            primary,
            modifiers: Modifiers::default(),
        }
    }

    pub fn with_modifiers(mut self, modifiers: Modifiers) -> Self {
        self.modifiers = modifiers;
        self
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ScrollSource {
    Wheel,
    Trackpad,
    Touch,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ScrollPhase {
    Started,
    Moved,
    Ended,
    Cancelled,
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct ScrollInput {
    pub delta: Point,
    pub source: ScrollSource,
    pub phase: ScrollPhase,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum GesturePhase {
    Started,
    Moved,
    Ended,
    Cancelled,
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub enum GestureKind {
    Pinch { scale: f32 },
    Rotate { radians: f32 },
    Pan { delta: Point },
    DoubleTap,
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct GestureInput {
    pub kind: GestureKind,
    pub phase: GesturePhase,
    pub position: Option<Point>,
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash)]
pub struct Modifiers {
    pub shift: bool,
    pub control: bool,
    pub alt: bool,
    pub super_key: bool,
}

impl Modifiers {
    pub fn command(self) -> bool {
        self.control || self.super_key
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum NamedKey {
    Tab,
    Enter,
    Space,
    Escape,
    Backspace,
    Delete,
    Home,
    End,
    PageUp,
    PageDown,
    ArrowLeft,
    ArrowRight,
    ArrowUp,
    ArrowDown,
    Function(u8),
    Insert,
    ContextMenu,
    Pause,
    PrintScreen,
}

impl NamedKey {
    pub fn name(self) -> &'static str {
        named_name(self)
    }

    pub fn function(number: u8) -> Self {
        assert!(
            (1..=35).contains(&number),
            "a function key number lies between 1 and 35"
        );
        Self::Function(number)
    }
}

#[derive(Clone, Debug, PartialEq, Eq, Hash)]
pub enum Key {
    Named(NamedKey),
    Character(String),
    Unidentified,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum KeyState {
    Pressed,
    Released,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct KeyInput {
    pub key: Key,
    pub state: KeyState,
    pub modifiers: Modifiers,
    pub repeat: bool,
}

impl KeyInput {
    pub fn new(key: Key, state: KeyState) -> Self {
        Self {
            key,
            state,
            modifiers: Modifiers::default(),
            repeat: false,
        }
    }

    pub fn with_modifiers(mut self, modifiers: Modifiers) -> Self {
        self.modifiers = modifiers;
        self
    }

    pub fn repeat(mut self, repeat: bool) -> Self {
        self.repeat = repeat;
        self
    }
}

#[derive(Clone, Debug, PartialEq, Eq, Hash)]
pub struct KeyChord {
    key: Key,
    modifiers: Modifiers,
}

impl KeyChord {
    pub fn new(key: Key, modifiers: Modifiers) -> Self {
        let key = normalize_key(key);
        Self { key, modifiers }
    }

    pub fn parse(text: &str) -> Self {
        let trimmed = text.trim();
        assert!(
            !trimmed.is_empty(),
            "a key chord has a non-empty textual form"
        );
        let mut modifiers = Modifiers::default();
        let mut key = None;
        for token in trimmed.split('+') {
            let token = token.trim();
            assert!(!token.is_empty(), "key chord {text:?} has an empty token");
            let lower = token.to_ascii_lowercase();
            match lower.as_str() {
                "ctrl" | "control" => {
                    assert!(
                        key.is_none(),
                        "key chord {text:?} defines a modifier after its key"
                    );
                    assert!(!modifiers.control, "key chord {text:?} repeats control");
                    modifiers.control = true;
                }
                "alt" => {
                    assert!(
                        key.is_none(),
                        "key chord {text:?} defines a modifier after its key"
                    );
                    assert!(!modifiers.alt, "key chord {text:?} repeats alt");
                    modifiers.alt = true;
                }
                "shift" => {
                    assert!(
                        key.is_none(),
                        "key chord {text:?} defines a modifier after its key"
                    );
                    assert!(!modifiers.shift, "key chord {text:?} repeats shift");
                    modifiers.shift = true;
                }
                "super" | "meta" | "cmd" | "win" => {
                    assert!(
                        key.is_none(),
                        "key chord {text:?} defines a modifier after its key"
                    );
                    assert!(!modifiers.super_key, "key chord {text:?} repeats super");
                    modifiers.super_key = true;
                }
                _ => {
                    assert!(
                        key.is_none(),
                        "key chord {text:?} defines more than one key"
                    );
                    key = Some(parse_key_name(&lower, token));
                }
            }
        }
        let key = key.unwrap_or_else(|| panic!("key chord {text:?} defines no key"));
        Self::new(key, modifiers)
    }

    pub fn key(&self) -> &Key {
        &self.key
    }

    pub fn modifiers(&self) -> Modifiers {
        self.modifiers
    }

    pub fn matches(&self, input: &KeyInput) -> bool {
        self.modifiers == input.modifiers && keys_match(&self.key, &input.key)
    }
}

impl Display for KeyChord {
    fn fmt(&self, out: &mut Formatter<'_>) -> fmt::Result {
        let modifiers = [
            (self.modifiers.control, "ctrl"),
            (self.modifiers.alt, "alt"),
            (self.modifiers.shift, "shift"),
            (self.modifiers.super_key, "super"),
        ];
        for (active, name) in modifiers {
            if active {
                write!(out, "{name}+")?;
            }
        }
        match &self.key {
            Key::Named(named) => out.write_str(named_name(*named)),
            Key::Character(text) => out.write_str(text),
            Key::Unidentified => out.write_str("unidentified"),
        }
    }
}

fn parse_key_name(lower: &str, original: &str) -> Key {
    match lower {
        "tab" => Key::Named(NamedKey::Tab),
        "enter" | "return" => Key::Named(NamedKey::Enter),
        "space" => Key::Named(NamedKey::Space),
        "escape" | "esc" => Key::Named(NamedKey::Escape),
        "backspace" => Key::Named(NamedKey::Backspace),
        "delete" | "del" => Key::Named(NamedKey::Delete),
        "home" => Key::Named(NamedKey::Home),
        "end" => Key::Named(NamedKey::End),
        "pageup" | "page_up" => Key::Named(NamedKey::PageUp),
        "pagedown" | "page_down" => Key::Named(NamedKey::PageDown),
        "arrow_left" | "left" => Key::Named(NamedKey::ArrowLeft),
        "arrow_right" | "right" => Key::Named(NamedKey::ArrowRight),
        "arrow_up" | "up" => Key::Named(NamedKey::ArrowUp),
        "arrow_down" | "down" => Key::Named(NamedKey::ArrowDown),
        "insert" | "ins" => Key::Named(NamedKey::Insert),
        "context_menu" | "contextmenu" | "menu" | "apps" => Key::Named(NamedKey::ContextMenu),
        "pause" => Key::Named(NamedKey::Pause),
        "print_screen" | "printscreen" | "prtsc" => Key::Named(NamedKey::PrintScreen),
        "plus" => Key::Character("+".to_string()),
        _ => {
            if let Some(number) = lower
                .strip_prefix('f')
                .and_then(|digits| digits.parse::<u8>().ok())
                .filter(|number| (1..=35).contains(number))
            {
                return Key::Named(NamedKey::Function(number));
            }
            let mut characters = original.chars();
            let character = characters
                .next()
                .unwrap_or_else(|| panic!("empty key token"));
            assert!(
                characters.next().is_none(),
                "unknown key name {original:?} in chord"
            );
            Key::Character(character.to_string())
        }
    }
}

fn normalize_key(key: Key) -> Key {
    match key {
        Key::Character(text) => {
            let mut characters = text.chars();
            match (characters.next(), characters.next()) {
                (Some(character), None) if character.is_ascii_uppercase() => {
                    Key::Character(character.to_ascii_lowercase().to_string())
                }
                _ => Key::Character(text),
            }
        }
        other => other,
    }
}

fn keys_match(left: &Key, right: &Key) -> bool {
    match (left, right) {
        (Key::Named(a), Key::Named(b)) => a == b,
        (Key::Character(a), Key::Character(b)) => {
            a == b || (a.is_ascii() && b.is_ascii() && a.len() == 1 && a.eq_ignore_ascii_case(b))
        }
        _ => false,
    }
}

fn named_name(named: NamedKey) -> &'static str {
    match named {
        NamedKey::Tab => "tab",
        NamedKey::Enter => "enter",
        NamedKey::Space => "space",
        NamedKey::Escape => "escape",
        NamedKey::Backspace => "backspace",
        NamedKey::Delete => "delete",
        NamedKey::Home => "home",
        NamedKey::End => "end",
        NamedKey::PageUp => "page_up",
        NamedKey::PageDown => "page_down",
        NamedKey::ArrowLeft => "arrow_left",
        NamedKey::ArrowRight => "arrow_right",
        NamedKey::ArrowUp => "arrow_up",
        NamedKey::ArrowDown => "arrow_down",
        NamedKey::Function(number) => function_key_name(number),
        NamedKey::Insert => "insert",
        NamedKey::ContextMenu => "context_menu",
        NamedKey::Pause => "pause",
        NamedKey::PrintScreen => "print_screen",
    }
}

const FUNCTION_KEY_NAMES: [&str; 35] = [
    "f1", "f2", "f3", "f4", "f5", "f6", "f7", "f8", "f9", "f10", "f11", "f12", "f13", "f14", "f15",
    "f16", "f17", "f18", "f19", "f20", "f21", "f22", "f23", "f24", "f25", "f26", "f27", "f28",
    "f29", "f30", "f31", "f32", "f33", "f34", "f35",
];

fn function_key_name(number: u8) -> &'static str {
    assert!(
        (1..=35).contains(&number),
        "a function key number lies between 1 and 35"
    );
    FUNCTION_KEY_NAMES[usize::from(number - 1)]
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parses_and_matches_chords() {
        let chord = KeyChord::parse("Ctrl+Shift+S");
        let input = KeyInput::new(Key::Character("S".into()), KeyState::Pressed).with_modifiers(
            Modifiers {
                control: true,
                shift: true,
                ..Modifiers::default()
            },
        );
        assert!(chord.matches(&input));
        assert_eq!(chord.to_string(), "ctrl+shift+s");
        let plain = KeyChord::parse("Escape");
        assert!(!plain.matches(&input));
        assert_eq!(plain.key(), &Key::Named(NamedKey::Escape));
    }

    #[test]
    fn parses_function_and_extended_named_keys() {
        for (chord, key, name) in [
            ("F1", NamedKey::Function(1), "f1"),
            ("Ctrl+F12", NamedKey::Function(12), "f12"),
            ("Shift+F35", NamedKey::Function(35), "f35"),
            ("Insert", NamedKey::Insert, "insert"),
            ("ContextMenu", NamedKey::ContextMenu, "context_menu"),
            ("Pause", NamedKey::Pause, "pause"),
            ("PrintScreen", NamedKey::PrintScreen, "print_screen"),
        ] {
            let parsed = KeyChord::parse(chord);
            assert_eq!(parsed.key(), &Key::Named(key));
            assert_eq!(key.name(), name);
        }
        let input = KeyInput::new(Key::Named(NamedKey::Function(3)), KeyState::Pressed)
            .with_modifiers(Modifiers {
                control: true,
                ..Modifiers::default()
            });
        assert!(KeyChord::parse("ctrl+f3").matches(&input));
        assert_eq!(KeyChord::parse("ctrl+f3").to_string(), "ctrl+f3");
    }
}
