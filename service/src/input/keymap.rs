//! `KeyboardEvent.code` (W3C UI Events) -> código evdev.
//!
//! Se usa `code` y no `key`: describe la tecla física, así la distribución de teclado
//! la aplica el compositor del host (igual que con un teclado real).

use evdev::KeyCode as K;

/// Teclas admitidas: `code` del navegador y su código evdev.
const KEYS: &[(&str, K)] = &[
    ("KeyA", K::KEY_A),
    ("KeyB", K::KEY_B),
    ("KeyC", K::KEY_C),
    ("KeyD", K::KEY_D),
    ("KeyE", K::KEY_E),
    ("KeyF", K::KEY_F),
    ("KeyG", K::KEY_G),
    ("KeyH", K::KEY_H),
    ("KeyI", K::KEY_I),
    ("KeyJ", K::KEY_J),
    ("KeyK", K::KEY_K),
    ("KeyL", K::KEY_L),
    ("KeyM", K::KEY_M),
    ("KeyN", K::KEY_N),
    ("KeyO", K::KEY_O),
    ("KeyP", K::KEY_P),
    ("KeyQ", K::KEY_Q),
    ("KeyR", K::KEY_R),
    ("KeyS", K::KEY_S),
    ("KeyT", K::KEY_T),
    ("KeyU", K::KEY_U),
    ("KeyV", K::KEY_V),
    ("KeyW", K::KEY_W),
    ("KeyX", K::KEY_X),
    ("KeyY", K::KEY_Y),
    ("KeyZ", K::KEY_Z),
    ("Digit0", K::KEY_0),
    ("Digit1", K::KEY_1),
    ("Digit2", K::KEY_2),
    ("Digit3", K::KEY_3),
    ("Digit4", K::KEY_4),
    ("Digit5", K::KEY_5),
    ("Digit6", K::KEY_6),
    ("Digit7", K::KEY_7),
    ("Digit8", K::KEY_8),
    ("Digit9", K::KEY_9),
    ("Escape", K::KEY_ESC),
    ("Minus", K::KEY_MINUS),
    ("Equal", K::KEY_EQUAL),
    ("Backspace", K::KEY_BACKSPACE),
    ("Tab", K::KEY_TAB),
    ("BracketLeft", K::KEY_LEFTBRACE),
    ("BracketRight", K::KEY_RIGHTBRACE),
    ("Enter", K::KEY_ENTER),
    ("ControlLeft", K::KEY_LEFTCTRL),
    ("Semicolon", K::KEY_SEMICOLON),
    ("Quote", K::KEY_APOSTROPHE),
    ("Backquote", K::KEY_GRAVE),
    ("ShiftLeft", K::KEY_LEFTSHIFT),
    ("Backslash", K::KEY_BACKSLASH),
    ("Comma", K::KEY_COMMA),
    ("Period", K::KEY_DOT),
    ("Slash", K::KEY_SLASH),
    ("ShiftRight", K::KEY_RIGHTSHIFT),
    ("NumpadMultiply", K::KEY_KPASTERISK),
    ("AltLeft", K::KEY_LEFTALT),
    ("Space", K::KEY_SPACE),
    ("CapsLock", K::KEY_CAPSLOCK),
    ("NumLock", K::KEY_NUMLOCK),
    ("ScrollLock", K::KEY_SCROLLLOCK),
    ("F1", K::KEY_F1),
    ("F2", K::KEY_F2),
    ("F3", K::KEY_F3),
    ("F4", K::KEY_F4),
    ("F5", K::KEY_F5),
    ("F6", K::KEY_F6),
    ("F7", K::KEY_F7),
    ("F8", K::KEY_F8),
    ("F9", K::KEY_F9),
    ("F10", K::KEY_F10),
    ("F11", K::KEY_F11),
    ("F12", K::KEY_F12),
    ("Numpad7", K::KEY_KP7),
    ("Numpad8", K::KEY_KP8),
    ("Numpad9", K::KEY_KP9),
    ("NumpadSubtract", K::KEY_KPMINUS),
    ("Numpad4", K::KEY_KP4),
    ("Numpad5", K::KEY_KP5),
    ("Numpad6", K::KEY_KP6),
    ("NumpadAdd", K::KEY_KPPLUS),
    ("Numpad1", K::KEY_KP1),
    ("Numpad2", K::KEY_KP2),
    ("Numpad3", K::KEY_KP3),
    ("Numpad0", K::KEY_KP0),
    ("NumpadDecimal", K::KEY_KPDOT),
    ("IntlBackslash", K::KEY_102ND),
    ("NumpadEnter", K::KEY_KPENTER),
    ("ControlRight", K::KEY_RIGHTCTRL),
    ("NumpadDivide", K::KEY_KPSLASH),
    ("PrintScreen", K::KEY_SYSRQ),
    ("AltRight", K::KEY_RIGHTALT),
    ("Home", K::KEY_HOME),
    ("ArrowUp", K::KEY_UP),
    ("PageUp", K::KEY_PAGEUP),
    ("ArrowLeft", K::KEY_LEFT),
    ("ArrowRight", K::KEY_RIGHT),
    ("End", K::KEY_END),
    ("ArrowDown", K::KEY_DOWN),
    ("PageDown", K::KEY_PAGEDOWN),
    ("Insert", K::KEY_INSERT),
    ("Delete", K::KEY_DELETE),
    ("Pause", K::KEY_PAUSE),
    ("MetaLeft", K::KEY_LEFTMETA),
    ("MetaRight", K::KEY_RIGHTMETA),
    ("ContextMenu", K::KEY_COMPOSE),
    ("NumpadEqual", K::KEY_KPEQUAL),
    ("IntlRo", K::KEY_RO),
    ("IntlYen", K::KEY_YEN),
];

pub fn from_js_code(code: &str) -> Option<K> {
    KEYS.iter().find(|(c, _)| *c == code).map(|(_, k)| *k)
}

/// Todas las teclas que puede emitir el teclado virtual.
pub fn all_keys() -> impl Iterator<Item = K> {
    KEYS.iter().map(|(_, k)| *k)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn maps_common_codes() {
        assert_eq!(from_js_code("KeyA"), Some(K::KEY_A));
        assert_eq!(from_js_code("KeyZ"), Some(K::KEY_Z));
        assert_eq!(from_js_code("Digit0"), Some(K::KEY_0));
        assert_eq!(from_js_code("Enter"), Some(K::KEY_ENTER));
        assert_eq!(from_js_code("AltRight"), Some(K::KEY_RIGHTALT));
        assert_eq!(from_js_code("Keya"), None);
        assert_eq!(from_js_code("Unidentified"), None);
    }

    #[test]
    fn table_has_no_duplicates() {
        let codes: std::collections::HashSet<_> = KEYS.iter().map(|(c, _)| c).collect();
        let keys: std::collections::HashSet<_> = all_keys().collect();
        assert_eq!((codes.len(), keys.len()), (KEYS.len(), KEYS.len()));
        assert!(KEYS.len() > 100);
    }
}
