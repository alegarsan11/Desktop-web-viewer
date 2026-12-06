//! `KeyboardEvent.code` (W3C UI Events) -> código evdev.
//!
//! Se usa `code` y no `key`: describe la tecla física, así la distribución de teclado
//! la aplica el compositor del host (igual que con un teclado real).

use evdev::KeyCode as K;

pub fn from_js_code(code: &str) -> Option<K> {
    // Letras: KeyA..KeyZ
    if let Some(l) = code.strip_prefix("Key")
        && l.len() == 1
    {
        return letter(l.as_bytes()[0]);
    }
    // Fila de números: Digit0..Digit9
    if let Some(d) = code.strip_prefix("Digit") {
        return match d {
            "1" => Some(K::KEY_1),
            "2" => Some(K::KEY_2),
            "3" => Some(K::KEY_3),
            "4" => Some(K::KEY_4),
            "5" => Some(K::KEY_5),
            "6" => Some(K::KEY_6),
            "7" => Some(K::KEY_7),
            "8" => Some(K::KEY_8),
            "9" => Some(K::KEY_9),
            "0" => Some(K::KEY_0),
            _ => None,
        };
    }
    Some(match code {
        "Escape" => K::KEY_ESC,
        "Minus" => K::KEY_MINUS,
        "Equal" => K::KEY_EQUAL,
        "Backspace" => K::KEY_BACKSPACE,
        "Tab" => K::KEY_TAB,
        "BracketLeft" => K::KEY_LEFTBRACE,
        "BracketRight" => K::KEY_RIGHTBRACE,
        "Enter" => K::KEY_ENTER,
        "ControlLeft" => K::KEY_LEFTCTRL,
        "Semicolon" => K::KEY_SEMICOLON,
        "Quote" => K::KEY_APOSTROPHE,
        "Backquote" => K::KEY_GRAVE,
        "ShiftLeft" => K::KEY_LEFTSHIFT,
        "Backslash" => K::KEY_BACKSLASH,
        "Comma" => K::KEY_COMMA,
        "Period" => K::KEY_DOT,
        "Slash" => K::KEY_SLASH,
        "ShiftRight" => K::KEY_RIGHTSHIFT,
        "NumpadMultiply" => K::KEY_KPASTERISK,
        "AltLeft" => K::KEY_LEFTALT,
        "Space" => K::KEY_SPACE,
        "CapsLock" => K::KEY_CAPSLOCK,
        "NumLock" => K::KEY_NUMLOCK,
        "ScrollLock" => K::KEY_SCROLLLOCK,
        "F1" => K::KEY_F1,
        "F2" => K::KEY_F2,
        "F3" => K::KEY_F3,
        "F4" => K::KEY_F4,
        "F5" => K::KEY_F5,
        "F6" => K::KEY_F6,
        "F7" => K::KEY_F7,
        "F8" => K::KEY_F8,
        "F9" => K::KEY_F9,
        "F10" => K::KEY_F10,
        "F11" => K::KEY_F11,
        "F12" => K::KEY_F12,
        "Numpad7" => K::KEY_KP7,
        "Numpad8" => K::KEY_KP8,
        "Numpad9" => K::KEY_KP9,
        "NumpadSubtract" => K::KEY_KPMINUS,
        "Numpad4" => K::KEY_KP4,
        "Numpad5" => K::KEY_KP5,
        "Numpad6" => K::KEY_KP6,
        "NumpadAdd" => K::KEY_KPPLUS,
        "Numpad1" => K::KEY_KP1,
        "Numpad2" => K::KEY_KP2,
        "Numpad3" => K::KEY_KP3,
        "Numpad0" => K::KEY_KP0,
        "NumpadDecimal" => K::KEY_KPDOT,
        "IntlBackslash" => K::KEY_102ND,
        "NumpadEnter" => K::KEY_KPENTER,
        "ControlRight" => K::KEY_RIGHTCTRL,
        "NumpadDivide" => K::KEY_KPSLASH,
        "PrintScreen" => K::KEY_SYSRQ,
        "AltRight" => K::KEY_RIGHTALT,
        "Home" => K::KEY_HOME,
        "ArrowUp" => K::KEY_UP,
        "PageUp" => K::KEY_PAGEUP,
        "ArrowLeft" => K::KEY_LEFT,
        "ArrowRight" => K::KEY_RIGHT,
        "End" => K::KEY_END,
        "ArrowDown" => K::KEY_DOWN,
        "PageDown" => K::KEY_PAGEDOWN,
        "Insert" => K::KEY_INSERT,
        "Delete" => K::KEY_DELETE,
        "Pause" => K::KEY_PAUSE,
        "MetaLeft" => K::KEY_LEFTMETA,
        "MetaRight" => K::KEY_RIGHTMETA,
        "ContextMenu" => K::KEY_COMPOSE,
        "NumpadEqual" => K::KEY_KPEQUAL,
        "IntlRo" => K::KEY_RO,
        "IntlYen" => K::KEY_YEN,
        _ => return None,
    })
}

fn letter(c: u8) -> Option<K> {
    const LETTERS: [K; 26] = [
        K::KEY_A,
        K::KEY_B,
        K::KEY_C,
        K::KEY_D,
        K::KEY_E,
        K::KEY_F,
        K::KEY_G,
        K::KEY_H,
        K::KEY_I,
        K::KEY_J,
        K::KEY_K,
        K::KEY_L,
        K::KEY_M,
        K::KEY_N,
        K::KEY_O,
        K::KEY_P,
        K::KEY_Q,
        K::KEY_R,
        K::KEY_S,
        K::KEY_T,
        K::KEY_U,
        K::KEY_V,
        K::KEY_W,
        K::KEY_X,
        K::KEY_Y,
        K::KEY_Z,
    ];
    c.is_ascii_uppercase().then(|| LETTERS[(c - b'A') as usize])
}

/// Todas las teclas que puede emitir el teclado virtual.
pub fn all_keys() -> Vec<K> {
    let mut v: Vec<K> = (b'A'..=b'Z').filter_map(letter).collect();
    for c in [
        "Digit0",
        "Digit1",
        "Digit2",
        "Digit3",
        "Digit4",
        "Digit5",
        "Digit6",
        "Digit7",
        "Digit8",
        "Digit9",
        "Escape",
        "Minus",
        "Equal",
        "Backspace",
        "Tab",
        "BracketLeft",
        "BracketRight",
        "Enter",
        "ControlLeft",
        "Semicolon",
        "Quote",
        "Backquote",
        "ShiftLeft",
        "Backslash",
        "Comma",
        "Period",
        "Slash",
        "ShiftRight",
        "NumpadMultiply",
        "AltLeft",
        "Space",
        "CapsLock",
        "NumLock",
        "ScrollLock",
        "F1",
        "F2",
        "F3",
        "F4",
        "F5",
        "F6",
        "F7",
        "F8",
        "F9",
        "F10",
        "F11",
        "F12",
        "Numpad7",
        "Numpad8",
        "Numpad9",
        "NumpadSubtract",
        "Numpad4",
        "Numpad5",
        "Numpad6",
        "NumpadAdd",
        "Numpad1",
        "Numpad2",
        "Numpad3",
        "Numpad0",
        "NumpadDecimal",
        "IntlBackslash",
        "NumpadEnter",
        "ControlRight",
        "NumpadDivide",
        "PrintScreen",
        "AltRight",
        "Home",
        "ArrowUp",
        "PageUp",
        "ArrowLeft",
        "ArrowRight",
        "End",
        "ArrowDown",
        "PageDown",
        "Insert",
        "Delete",
        "Pause",
        "MetaLeft",
        "MetaRight",
        "ContextMenu",
        "NumpadEqual",
        "IntlRo",
        "IntlYen",
    ] {
        v.push(from_js_code(c).expect("tabla de teclas incoherente"));
    }
    v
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
    fn all_keys_is_consistent() {
        let keys = all_keys();
        assert!(keys.len() > 100);
    }
}
