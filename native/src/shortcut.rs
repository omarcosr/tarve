//! What a key press means to shortcuts, apart from winit: the desktop runtime decides it here
//! (`runtime::shortcut_key`), and so does the WebAssembly build for @tarve/test's key presses
//! (web.rs `shortcutKey`), so the two cannot drift.

use swash::text::{Codepoint as _, Script};

/// What the US layout types on each key, without Shift and with it, by the key's DOM `code`
/// (which winit's `KeyCode` variants spell the same way): `us_keys!(table)` hands the list to the
/// `table!` macro, which makes of it the table its caller needs.
// rustfmt reads the `'$'` key as a macro variable.
#[rustfmt::skip]
macro_rules! us_keys {
    ($table:ident) => {
        $table! {
            KeyA 'a' 'A', KeyB 'b' 'B', KeyC 'c' 'C', KeyD 'd' 'D', KeyE 'e' 'E', KeyF 'f' 'F',
            KeyG 'g' 'G', KeyH 'h' 'H', KeyI 'i' 'I', KeyJ 'j' 'J', KeyK 'k' 'K', KeyL 'l' 'L',
            KeyM 'm' 'M', KeyN 'n' 'N', KeyO 'o' 'O', KeyP 'p' 'P', KeyQ 'q' 'Q', KeyR 'r' 'R',
            KeyS 's' 'S', KeyT 't' 'T', KeyU 'u' 'U', KeyV 'v' 'V', KeyW 'w' 'W', KeyX 'x' 'X',
            KeyY 'y' 'Y', KeyZ 'z' 'Z',
            Digit1 '1' '!', Digit2 '2' '@', Digit3 '3' '#', Digit4 '4' '$', Digit5 '5' '%',
            Digit6 '6' '^', Digit7 '7' '&', Digit8 '8' '*', Digit9 '9' '(', Digit0 '0' ')',
            Minus '-' '_', Equal '=' '+', BracketLeft '[' '{', BracketRight ']' '}',
            Backslash '\\' '|', Semicolon ';' ':', Quote '\'' '"', Backquote '`' '~',
            Comma ',' '<', Period '.' '>', Slash '/' '?',
        }
    };
}
#[cfg(not(target_arch = "wasm32"))]
pub(crate) use us_keys;

/// What the US layout types on the key with the DOM `code`, without Shift and with it.
#[cfg(target_arch = "wasm32")]
pub(crate) fn us_at(code: &str) -> Option<(char, char)> {
    macro_rules! by_code_name {
        ($($code:ident $plain:literal $shifted:literal),* $(,)?) => {
            [$((stringify!($code), $plain, $shifted)),*]
        };
    }
    const KEYS: [(&str, char, char); 47] = us_keys!(by_code_name);
    KEYS.iter()
        .find(|(name, ..)| *name == code)
        .map(|&(_, plain, shifted)| (plain, shifted))
}

/// Where shortcuts take the US key at a key press's place.
#[derive(Clone, Copy, Debug, PartialEq)]
pub(crate) enum UsKey {
    /// Nowhere: they match the key itself only.
    None,
    /// After the key itself.
    Fallback(char),
    /// Instead of the key itself.
    Instead(char),
}

/// As in browsers and native toolkits, a non-Latin layout keeps the US shortcuts at their US
/// places: a key typing a letter or mark of its script (Ctrl+С) is matched as itself, then as the
/// US key (Ctrl+C); one typing punctuation or a digit (Hebrew's `/` on Q) means the US key. Latin
/// layouts (AZERTY, QWERTZ, Dvorak) keep their own keys, and so does a character typed while AltGr
/// is held (`altgr`). The key's script is that of `own`, its unmodified character; `us` is what the
/// US layout types at its place without Shift and with it (None where it has no key), and `shift`
/// picks which. `latin_layout` tells whether the active layout types Latin letters (None where the
/// platform does not say); only punctuation and digits ask it.
pub(crate) fn us_key(
    own: &str,
    us: Option<(char, char)>,
    shift: bool,
    altgr: bool,
    latin_layout: impl FnOnce() -> Option<bool>,
) -> UsKey {
    if altgr {
        return UsKey::None;
    }
    let mut chars = own.chars();
    let (Some(own), None, Some((plain, shifted))) = (chars.next(), chars.next(), us) else {
        return UsKey::None;
    };
    let us = if shift { shifted } else { plain };
    let script = own.script();
    if script == Script::Latin {
        UsKey::None
    } else if script.is_real() {
        UsKey::Fallback(us)
    } else if latin_layout() == Some(false) {
        UsKey::Instead(us)
    } else {
        UsKey::None
    }
}

/// A character key's name: its upper case, or the character itself where that is not one
/// character (`ß`, not `SS`), as `normalizeHotkey` writes it.
pub(crate) fn character_name(ch: char) -> char {
    let mut upper = ch.to_uppercase();
    match (upper.next(), upper.next()) {
        (Some(upper), None) => upper,
        _ => ch,
    }
}
