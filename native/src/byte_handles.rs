//! Byte payloads (an image's pixels or file, an app font, the window icon, secureStore data, a
//! pasted image) that cross the C ABI as raw bytes instead of base64 in a frame or an event: one
//! refcounted copy, held here under a handle that frames and events name.
//!
//! A host copies its bytes in once (`tarve_bytes_put`: nothing points into its memory after the
//! call) and names the handle wherever a command or document carries them, where a [`Payload`]
//! reads it as those bytes, shared; it releases the handle once it names it no more
//! (`tarve_bytes_release`). An event leaves native's bytes here as a handle and a length for the
//! host to take (`tarve_bytes_take`), which releases it, and only for a host that said it takes
//! them (the document's `byteHandles`): the others get base64. `tarve_join` drops whatever is
//! left. A handle is never given out twice in a process, so a late release names nobody's bytes.
use base64::Engine as _;
use base64::engine::general_purpose::STANDARD;
use std::collections::BTreeMap;
use std::sync::{Arc, Mutex};

pub(crate) struct Handles {
    next: u32,
    live: BTreeMap<u32, Arc<[u8]>>,
}

impl Handles {
    pub(crate) const fn new() -> Self {
        Self {
            next: 1,
            live: BTreeMap::new(),
        }
    }

    pub(crate) fn put(&mut self, bytes: Arc<[u8]>) -> u32 {
        loop {
            let handle = self.next;
            self.next = self.next.checked_add(1).unwrap_or(1);
            if let std::collections::btree_map::Entry::Vacant(entry) = self.live.entry(handle) {
                entry.insert(bytes);
                return handle;
            }
        }
    }

    pub(crate) fn get(&self, handle: u32) -> Option<Arc<[u8]>> {
        self.live.get(&handle).cloned()
    }

    /// The bytes of `handle` when they fit `capacity`, released; `Err(Some(length))` keeps larger
    /// ones, `Err(None)` is no such handle.
    pub(crate) fn take(
        &mut self,
        handle: u32,
        capacity: usize,
    ) -> Result<Arc<[u8]>, Option<usize>> {
        match self.live.get(&handle) {
            None => Err(None),
            Some(bytes) if bytes.len() > capacity => Err(Some(bytes.len())),
            Some(_) => self.live.remove(&handle).ok_or(None),
        }
    }

    pub(crate) fn release(&mut self, handle: u32) -> bool {
        self.live.remove(&handle).is_some()
    }

    /// Drops every handle; the next one given out is still new.
    pub(crate) fn clear(&mut self) {
        self.live.clear();
    }

    #[cfg(test)]
    pub(crate) fn len(&self) -> usize {
        self.live.len()
    }
}

static HANDLES: Mutex<Handles> = Mutex::new(Handles::new());

fn handles() -> std::sync::MutexGuard<'static, Handles> {
    HANDLES.lock().unwrap_or_else(|p| p.into_inner())
}

pub(crate) fn put(bytes: Arc<[u8]>) -> u32 {
    handles().put(bytes)
}

pub(crate) fn get(handle: u32) -> Result<Arc<[u8]>, String> {
    handles()
        .get(handle)
        .ok_or_else(|| format!("No byte handle {handle}: never put, or already released"))
}

pub(crate) fn take(handle: u32, capacity: usize) -> Result<Arc<[u8]>, Option<usize>> {
    handles().take(handle, capacity)
}

pub(crate) fn release(handle: u32) -> bool {
    handles().release(handle)
}

/// The app closed: what the host did not release goes.
pub(crate) fn clear() {
    handles().clear();
}

/// Bytes an event carries: a handle and their length, which the host takes, when it takes byte
/// handles (`handles`); base64 for the others.
pub(crate) fn event_value(bytes: &[u8], handles: bool) -> serde_json::Value {
    if handles {
        serde_json::json!({"handle": put(Arc::from(bytes)), "length": bytes.len()})
    } else {
        serde_json::Value::String(STANDARD.encode(bytes))
    }
}

/// `event_value` for bytes already shared: the handle holds them as they are, no copy.
pub(crate) fn event_shared(bytes: Arc<[u8]>, handles: bool) -> serde_json::Value {
    if handles {
        let length = bytes.len();
        serde_json::json!({"handle": put(bytes), "length": length})
    } else {
        serde_json::Value::String(STANDARD.encode(&bytes))
    }
}

/// Bytes a command or document carries: base64 text (JSON, the Go host), or the handle a host put
/// them under, read as the bytes it holds.
#[derive(Clone)]
pub enum Payload {
    Base64(String),
    Shared(Arc<[u8]>),
}

/// A payload's bytes: those a handle holds, shared, or what its base64 decoded to.
pub enum Bytes {
    Shared(Arc<[u8]>),
    Decoded(Vec<u8>),
}

impl std::ops::Deref for Bytes {
    type Target = [u8];
    fn deref(&self) -> &[u8] {
        match self {
            Self::Shared(bytes) => bytes,
            Self::Decoded(bytes) => bytes,
        }
    }
}

impl AsRef<[u8]> for Bytes {
    fn as_ref(&self) -> &[u8] {
        self
    }
}

impl From<Bytes> for Arc<[u8]> {
    fn from(bytes: Bytes) -> Self {
        match bytes {
            Bytes::Shared(bytes) => bytes,
            Bytes::Decoded(bytes) => Self::from(bytes),
        }
    }
}

impl Payload {
    pub(crate) fn bytes(&self) -> Result<Bytes, base64::DecodeError> {
        match self {
            Self::Base64(text) => STANDARD.decode(text).map(Bytes::Decoded),
            Self::Shared(bytes) => Ok(Bytes::Shared(bytes.clone())),
        }
    }

    /// The length of base64 text, which limits check before decoding it.
    pub(crate) fn base64_len(&self) -> Option<usize> {
        match self {
            Self::Base64(text) => Some(text.len()),
            Self::Shared(_) => None,
        }
    }
}

impl std::fmt::Debug for Payload {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Self::Base64(text) => f.debug_tuple("Base64").field(text).finish(),
            Self::Shared(bytes) => write!(f, "Shared({} bytes)", bytes.len()),
        }
    }
}

impl PartialEq for Payload {
    fn eq(&self, other: &Self) -> bool {
        match (self, other) {
            (Self::Base64(a), Self::Base64(b)) => a == b,
            (Self::Shared(a), Self::Shared(b)) => Arc::ptr_eq(a, b) || a == b,
            _ => false,
        }
    }
}

impl serde::Serialize for Payload {
    fn serialize<S: serde::Serializer>(&self, serializer: S) -> Result<S::Ok, S::Error> {
        match self {
            Self::Base64(text) => serializer.serialize_str(text),
            Self::Shared(bytes) => serializer.serialize_str(&STANDARD.encode(bytes)),
        }
    }
}

impl<'de> serde::Deserialize<'de> for Payload {
    fn deserialize<D: serde::Deserializer<'de>>(deserializer: D) -> Result<Self, D::Error> {
        struct Visitor;
        impl serde::de::Visitor<'_> for Visitor {
            type Value = Payload;
            fn expecting(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
                f.write_str("base64 text or a byte handle")
            }
            fn visit_str<E: serde::de::Error>(self, text: &str) -> Result<Payload, E> {
                Ok(Payload::Base64(text.to_owned()))
            }
            fn visit_string<E: serde::de::Error>(self, text: String) -> Result<Payload, E> {
                Ok(Payload::Base64(text))
            }
            fn visit_u64<E: serde::de::Error>(self, handle: u64) -> Result<Payload, E> {
                let handle = u32::try_from(handle)
                    .map_err(|_| E::custom(format!("No byte handle {handle}")))?;
                get(handle).map(Payload::Shared).map_err(E::custom)
            }
            fn visit_i64<E: serde::de::Error>(self, handle: i64) -> Result<Payload, E> {
                let handle = u64::try_from(handle)
                    .map_err(|_| E::custom(format!("No byte handle {handle}")))?;
                self.visit_u64(handle)
            }
        }
        deserializer.deserialize_any(Visitor)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_handle_holds_one_copy_until_released_or_taken_and_is_never_given_again() {
        let mut handles = Handles::new();
        let a = handles.put(Arc::from(&b"abc"[..]));
        let b = handles.put(Arc::from(&b"de"[..]));
        assert_ne!(a, b);
        let shared = handles.get(a).unwrap();
        assert!(Arc::ptr_eq(&shared, &handles.get(a).unwrap()));
        assert!(handles.release(a));
        assert!(!handles.release(a));
        assert_eq!(handles.get(a), None);
        // Too small a buffer leaves the bytes; one that fits takes them.
        assert_eq!(handles.take(b, 1), Err(Some(2)));
        assert_eq!(&*handles.take(b, 2).unwrap(), b"de");
        assert_eq!(handles.take(b, 2), Err(None));
        let c = handles.put(Arc::from(&b"f"[..]));
        handles.clear();
        assert_eq!(handles.len(), 0);
        assert_eq!(handles.get(c), None);
        assert!(![a, b, c].contains(&handles.put(Arc::from(&b"g"[..]))));
    }

    #[test]
    fn handles_skip_zero_and_live_ones_when_the_counter_wraps() {
        let mut handles = Handles::new();
        handles.next = u32::MAX;
        assert_eq!(handles.put(Arc::from(&b"a"[..])), u32::MAX);
        assert_eq!(handles.put(Arc::from(&b"b"[..])), 1);
        handles.next = 1;
        assert_eq!(handles.put(Arc::from(&b"c"[..])), 2);
    }

    #[test]
    fn a_payload_reads_base64_or_the_bytes_of_a_live_handle() {
        let base64: Payload = serde_json::from_str(r#""AQID""#).unwrap();
        assert_eq!(&*base64.bytes().unwrap(), &[1, 2, 3]);
        let handle = put(Arc::from(&[4u8, 5, 6][..]));
        let shared: Payload = serde_json::from_value(serde_json::json!(handle)).unwrap();
        assert_eq!(&*shared.bytes().unwrap(), &[4, 5, 6]);
        // The same bytes as base64, in what a payload writes back as JSON.
        assert_eq!(
            serde_json::to_value(&shared).unwrap(),
            serde_json::json!("BAUG")
        );
        assert!(release(handle));
        let error = serde_json::from_value::<Payload>(serde_json::json!(handle)).unwrap_err();
        assert!(
            error
                .to_string()
                .contains(&format!("No byte handle {handle}"))
        );
        assert!(serde_json::from_value::<Payload>(serde_json::json!(-1)).is_err());
        assert!(Payload::Base64("%%".into()).bytes().is_err());
    }

    #[test]
    fn event_bytes_are_base64_unless_the_host_takes_handles() {
        assert_eq!(event_value(&[1, 2, 3], false), serde_json::json!("AQID"));
        let value = event_value(&[1, 2, 3], true);
        assert_eq!(value["length"], serde_json::json!(3));
        let handle = u32::try_from(value["handle"].as_u64().unwrap()).unwrap();
        assert_eq!(&*take(handle, 3).unwrap(), &[1, 2, 3]);
        assert!(!release(handle));
    }

    #[test]
    fn shared_event_bytes_reach_the_host_without_a_copy() {
        let bytes: Arc<[u8]> = Arc::from(&[7u8, 8][..]);
        assert_eq!(
            event_shared(bytes.clone(), false),
            serde_json::json!("Bwg=")
        );
        let value = event_shared(bytes.clone(), true);
        assert_eq!(value["length"], serde_json::json!(2));
        let handle = u32::try_from(value["handle"].as_u64().unwrap()).unwrap();
        assert!(Arc::ptr_eq(&take(handle, 2).unwrap(), &bytes));
    }
}
