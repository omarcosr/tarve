//! Native node ids made from an element's arena key (elements the app gave an `id` take that
//! instead: `Dom::native_id`), read back from events with no map between them.
use super::Key;

/// A native node's id.
pub(crate) type NativeId = String;

pub(crate) fn native_id(key: Key) -> NativeId {
    let mut buf = [0u8; 21];
    let mut id = String::with_capacity(12);
    id.push_str(written(key, &mut buf));
    id
}

/// `native_id` as a node set holds it, made with one allocation.
pub(crate) fn shared_native_id(key: Key) -> std::sync::Arc<str> {
    std::sync::Arc::from(written(key, &mut [0u8; 21]))
}

/// `key`'s id written at the end of `buf` (two u32s and the dot): without the formatting
/// machinery, which a list of thousands of nodes pays for each.
fn written(key: Key, buf: &mut [u8; 21]) -> &str {
    let mut at = buf.len();
    for (n, dot) in [(key.generation, true), (key.index, false)] {
        let mut n = n;
        loop {
            at -= 1;
            buf[at] = b'0' + (n % 10) as u8;
            n /= 10;
            if n == 0 {
                break;
            }
        }
        if dot {
            at -= 1;
            buf[at] = b'.';
        }
    }
    std::str::from_utf8(&buf[at..]).expect("ascii digits")
}

/// What follows an anonymous text's id in the id of the run of the element it holds (TSX's
/// `<text id>/run:0`): the run is the element's, the node is the text's.
pub(crate) const OWN_RUN: &str = "/run:0";

/// The id `window` (one `open_window` opened) holds an element the app named `id` under: each
/// window names its elements apart, as each TSX window is an app of its own. Commands carry it
/// until they are routed to the window, which takes `id` itself (api/window.rs `unscope`).
pub(crate) fn scoped(window: &str, id: &str) -> String {
    format!("\0{window}\0{id}")
}

/// The window and the app's id of an id `scoped` made.
pub(crate) fn unscoped(id: &str) -> Option<(&str, &str)> {
    id.strip_prefix('\0')?.split_once('\0')
}

/// The element an id made by `native_id` names.
pub(crate) fn key_of(id: &str) -> Option<Key> {
    let (index, generation) = id.split_once('.')?;
    Some(Key {
        index: index.parse().ok()?,
        generation: generation.parse().ok()?,
    })
}
