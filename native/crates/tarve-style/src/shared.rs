//! Thin shared pointers that may point at static data: they keep a `StyleValue` at 16 bytes and a
//! `Style` at 8, and let a macro build styles in `static`s (`Shared::from_static`).
use std::{
    borrow::Cow,
    fmt,
    hash::{Hash, Hasher},
    marker::PhantomData,
    ops::Deref,
    ptr::NonNull,
    sync::atomic::{AtomicUsize, Ordering, fence},
};

/// An `Arc<T>` in one pointer, or a pointer to a `'static` `T` that is never counted or freed.
///
/// Both point at the value: a counted one into its block, after the count; a static one carries a
/// tag in its lowest bit (`T` is at least 2-aligned). Reading the value clears the bit, without a
/// branch: a style lookup goes through here, and a lookup of an absent key is one bit test after
/// it. Cloning a static value copies the pointer.
pub struct Shared<T: 'static> {
    ptr: NonNull<u8>,
    _owns: PhantomData<T>,
}

#[repr(C)]
struct Inner<T> {
    refs: AtomicUsize,
    value: T,
}

const STATIC_TAG: usize = 1;

impl<T: 'static> Shared<T> {
    /// `value`, counted.
    pub fn new(value: T) -> Self {
        let inner = Box::into_raw(Box::new(Inner {
            refs: AtomicUsize::new(1),
            value,
        }));
        // SAFETY: `inner` is a live box; its field's address is not null.
        let value = unsafe { NonNull::new_unchecked((&raw mut (*inner).value).cast::<u8>()) };
        Self {
            ptr: value,
            _owns: PhantomData,
        }
    }

    /// A static value: never counted, never freed. `const`, for styles a macro writes as statics.
    pub const fn from_static(value: &'static T) -> Self {
        assert!(
            std::mem::align_of::<T>() >= 2,
            "a static Shared tags its pointer's low bit"
        );
        let ptr = (value as *const T)
            .cast::<u8>()
            .wrapping_add(STATIC_TAG)
            .cast_mut();
        // SAFETY: a reference plus one is not null.
        Self {
            ptr: unsafe { NonNull::new_unchecked(ptr) },
            _owns: PhantomData,
        }
    }

    #[inline]
    fn is_static(&self) -> bool {
        self.ptr.as_ptr().addr() & STATIC_TAG != 0
    }

    /// The counted block; only for a pointer that is not static.
    #[inline]
    fn block(&self) -> *mut Inner<T> {
        debug_assert!(!self.is_static());
        self.ptr
            .as_ptr()
            .wrapping_sub(std::mem::offset_of!(Inner<T>, value))
            .cast::<Inner<T>>()
    }

    #[inline]
    fn refs(&self) -> &AtomicUsize {
        // SAFETY: an untagged pointer is into a block from `new`, live while counted.
        unsafe { &(*self.block()).refs }
    }

    /// The value.
    #[inline]
    pub fn get(&self) -> &T {
        // SAFETY: with the tag cleared, the pointer is the live `T` (`new`, `from_static`).
        unsafe {
            &*self
                .ptr
                .as_ptr()
                .map_addr(|addr| addr & !STATIC_TAG)
                .cast::<T>()
        }
    }

    /// Whether both point at the same value.
    #[inline]
    pub fn ptr_eq(a: &Self, b: &Self) -> bool {
        a.ptr == b.ptr
    }

    /// How many handles count the value (`usize::MAX` for a static one, never freed).
    #[inline]
    pub fn strong_count(this: &Self) -> usize {
        if this.is_static() {
            usize::MAX
        } else {
            this.refs().load(Ordering::Acquire)
        }
    }

    /// Whether this is the value's only handle (a static value has none of its own).
    #[inline]
    pub fn is_unique(&self) -> bool {
        !self.is_static() && self.refs().load(Ordering::Acquire) == 1
    }

    /// The value to write: in place when this is its only handle, else a copy made first.
    pub fn make_mut(&mut self) -> &mut T
    where
        T: Clone,
    {
        if self.is_static() || self.refs().load(Ordering::Acquire) != 1 {
            *self = Shared::new(self.get().clone());
        }
        // SAFETY: counted with one handle, this one, borrowed mutably: no other reader exists.
        unsafe { &mut *self.ptr.as_ptr().cast::<T>() }
    }

    /// The value, moved out when this is its only handle.
    pub fn unwrap_or_clone(this: Self) -> T
    where
        T: Clone,
    {
        if !this.is_static() && this.refs().load(Ordering::Acquire) == 1 {
            let this = std::mem::ManuallyDrop::new(this);
            // SAFETY: the only handle; its box is taken back and the handle is not dropped.
            let inner = unsafe { Box::from_raw(this.block()) };
            return inner.value;
        }
        this.get().clone()
    }
}

impl<T: 'static> Clone for Shared<T> {
    #[inline]
    fn clone(&self) -> Self {
        if !self.is_static() {
            let old = self.refs().fetch_add(1, Ordering::Relaxed);
            // As `Arc`: a count past isize::MAX is a leak loop; abort before it wraps.
            if old > isize::MAX as usize {
                std::process::abort();
            }
        }
        Self {
            ptr: self.ptr,
            _owns: PhantomData,
        }
    }
}

impl<T: 'static> Shared<T> {
    /// The last handle's drop, out of line as `Arc`'s: a drop that only counts down stays small.
    #[inline(never)]
    fn drop_last(&mut self) {
        fence(Ordering::Acquire);
        // SAFETY: the last handle of a counted block made by `new`.
        drop(unsafe { Box::from_raw(self.block()) });
    }
}

impl<T: 'static> Drop for Shared<T> {
    #[inline]
    fn drop(&mut self) {
        if self.is_static() || self.refs().fetch_sub(1, Ordering::Release) != 1 {
            return;
        }
        self.drop_last();
    }
}

// SAFETY: as `Arc<T>`: the count is atomic and the value only shared.
unsafe impl<T: Send + Sync + 'static> Send for Shared<T> {}
// SAFETY: as `Arc<T>`.
unsafe impl<T: Send + Sync + 'static> Sync for Shared<T> {}

impl<T: 'static> Deref for Shared<T> {
    type Target = T;
    #[inline]
    fn deref(&self) -> &T {
        self.get()
    }
}

impl<T: PartialEq + 'static> PartialEq for Shared<T> {
    #[inline]
    fn eq(&self, other: &Self) -> bool {
        Shared::ptr_eq(self, other) || self.get() == other.get()
    }
}

impl<T: Hash + 'static> Hash for Shared<T> {
    fn hash<H: Hasher>(&self, state: &mut H) {
        self.get().hash(state);
    }
}

impl<T: fmt::Debug + 'static> fmt::Debug for Shared<T> {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        self.get().fmt(f)
    }
}

/// A shared string in one pointer: free text of a style (a font family, a CSS value native
/// parses itself, a colour that is no hex).
#[derive(Clone, PartialEq, Hash)]
pub struct Text(Shared<Cow<'static, str>>);

impl Text {
    /// A static string; `text!("…")` writes one in a `const` or `static`.
    #[allow(
        clippy::ptr_arg,
        reason = "the handle points at this `Cow`, which must live in a static"
    )]
    pub const fn from_static(text: &'static Cow<'static, str>) -> Self {
        Self(Shared::from_static(text))
    }

    pub fn new(text: impl Into<String>) -> Self {
        Self(Shared::new(Cow::Owned(text.into())))
    }

    #[inline]
    pub fn as_str(&self) -> &str {
        self.0.get()
    }

    pub fn ptr_eq(a: &Self, b: &Self) -> bool {
        Shared::ptr_eq(&a.0, &b.0)
    }
}

/// A `Text` from a string literal, usable in `const` and `static` items.
#[macro_export]
macro_rules! text {
    ($text:expr) => {
        $crate::Text::from_static(&::std::borrow::Cow::Borrowed($text))
    };
}

impl Deref for Text {
    type Target = str;
    #[inline]
    fn deref(&self) -> &str {
        self.as_str()
    }
}

impl fmt::Debug for Text {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        fmt::Debug::fmt(self.as_str(), f)
    }
}

impl fmt::Display for Text {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(self.as_str())
    }
}

impl From<&str> for Text {
    fn from(text: &str) -> Self {
        Text::new(text)
    }
}

impl From<String> for Text {
    fn from(text: String) -> Self {
        Text::new(text)
    }
}

impl PartialEq<str> for Text {
    fn eq(&self, other: &str) -> bool {
        self.as_str() == other
    }
}

impl PartialEq<&str> for Text {
    fn eq(&self, other: &&str) -> bool {
        self.as_str() == *other
    }
}

/// A shared list in one pointer (shadows, gradient stops, JSON arrays).
pub struct List<T: Clone + 'static>(Shared<Cow<'static, [T]>>);

impl<T: Clone + 'static> List<T> {
    /// A static list; `List::from_static(&Cow::Borrowed(&[…]))` in a `const` or `static`.
    #[allow(
        clippy::ptr_arg,
        reason = "the handle points at this `Cow`, which must live in a static"
    )]
    pub const fn from_static(items: &'static Cow<'static, [T]>) -> Self {
        Self(Shared::from_static(items))
    }

    pub fn new(items: Vec<T>) -> Self {
        Self(Shared::new(Cow::Owned(items)))
    }

    #[inline]
    pub fn as_slice(&self) -> &[T] {
        self.0.get()
    }

    /// The items to change, copied first unless this list is their only handle.
    pub fn make_mut(&mut self) -> &mut Vec<T> {
        self.0.make_mut().to_mut()
    }

    pub fn ptr_eq(a: &Self, b: &Self) -> bool {
        Shared::ptr_eq(&a.0, &b.0)
    }
}

impl<T: Clone + 'static> Clone for List<T> {
    #[inline]
    fn clone(&self) -> Self {
        Self(self.0.clone())
    }
}

impl<T: Clone + 'static> Deref for List<T> {
    type Target = [T];
    #[inline]
    fn deref(&self) -> &[T] {
        self.as_slice()
    }
}

impl<T: Clone + PartialEq + 'static> PartialEq for List<T> {
    fn eq(&self, other: &Self) -> bool {
        List::ptr_eq(self, other) || self.as_slice() == other.as_slice()
    }
}

impl<T: Clone + Hash + 'static> Hash for List<T> {
    fn hash<H: Hasher>(&self, state: &mut H) {
        self.as_slice().hash(state);
    }
}

impl<T: Clone + fmt::Debug + 'static> fmt::Debug for List<T> {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_list().entries(self.as_slice()).finish()
    }
}

impl<T: Clone + 'static> From<Vec<T>> for List<T> {
    fn from(items: Vec<T>) -> Self {
        List::new(items)
    }
}

impl<T: Clone + 'static> FromIterator<T> for List<T> {
    fn from_iter<I: IntoIterator<Item = T>>(iter: I) -> Self {
        List::new(iter.into_iter().collect())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::Arc;

    #[test]
    fn counted_values_drop_once_and_statics_never() {
        let tracker = Arc::new(());
        let shared = Shared::new(tracker.clone());
        let copies: Vec<_> = (0..8).map(|_| shared.clone()).collect();
        assert_eq!(Arc::strong_count(&tracker), 2);
        drop(shared);
        drop(copies);
        assert_eq!(Arc::strong_count(&tracker), 1);

        static NUMBER: u64 = 7;
        let fixed = Shared::from_static(&NUMBER);
        let copy = fixed.clone();
        assert_eq!(*copy, 7);
        assert!(Shared::ptr_eq(&fixed, &copy));
    }

    #[test]
    fn make_mut_copies_shared_and_static_values() {
        let mut a = Shared::new(vec![1, 2]);
        let b = a.clone();
        a.make_mut().push(3);
        assert_eq!(*b, vec![1, 2]);
        assert_eq!(*a, vec![1, 2, 3]);
        let before = a.get().as_ptr();
        a.make_mut().push(4);
        assert_eq!(a.get().as_ptr(), before, "a lone handle writes in place");

        static FIXED: Cow<'static, str> = Cow::Borrowed("fixed");
        let mut text = Shared::from_static(&FIXED);
        text.make_mut().to_mut().push('!');
        assert_eq!(text.get().as_ref(), "fixed!");
        assert_eq!(FIXED.as_ref(), "fixed");
    }

    #[test]
    fn texts_and_lists_build_in_consts() {
        const NAME: Text = text!("Inter");
        const STOPS: List<u32> = List::from_static(&Cow::Borrowed(&[1, 2, 3]));
        assert_eq!(NAME.as_str(), "Inter");
        assert_eq!(STOPS.as_slice(), &[1, 2, 3]);
        assert_eq!(NAME, Text::new("Inter"));
        assert_eq!(std::mem::size_of::<Text>(), 8);
        assert_eq!(std::mem::size_of::<Option<Text>>(), 8);
    }

    #[test]
    fn handles_cross_threads() {
        let shared = Shared::new(String::from("x"));
        let threads: Vec<_> = (0..4)
            .map(|_| {
                let shared = shared.clone();
                std::thread::spawn(move || {
                    for _ in 0..1000 {
                        drop(shared.clone());
                    }
                    shared.len()
                })
            })
            .collect();
        for thread in threads {
            assert_eq!(thread.join().unwrap(), 1);
        }
        assert_eq!(Shared::unwrap_or_clone(shared), "x");
    }
}
