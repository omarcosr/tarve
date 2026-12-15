//! Whether the active keyboard layout types Latin letters on its letter keys (AZERTY and Dvorak
//! do; Russian, Greek and Hebrew do not), as macOS's "ASCII capable". None where the platform
//! does not tell it: winit gives Linux (X11, Wayland) no layout.

#[cfg(target_os = "windows")]
pub(super) fn latin() -> Option<bool> {
    use std::cell::Cell;
    use std::ffi::c_void;
    #[link(name = "user32")]
    unsafe extern "system" {
        fn GetKeyboardLayout(thread: u32) -> *mut c_void;
        fn MapVirtualKeyExW(code: u32, map_type: u32, layout: *mut c_void) -> u32;
        fn ToUnicodeEx(
            key: u32,
            scan: u32,
            state: *const u8,
            text: *mut u16,
            capacity: i32,
            flags: u32,
            layout: *mut c_void,
        ) -> i32;
    }
    const MAPVK_VK_TO_VSC: u32 = 0;
    // Leaves the thread's keyboard state, a pending dead key included, as it was.
    const KEEP_KEYBOARD_STATE: u32 = 0x4;
    thread_local! {
        static LAST: Cell<Option<(usize, bool)>> = const { Cell::new(None) };
    }
    // Thread 0 is this one, the window's: its key messages are translated with this layout.
    let layout = unsafe { GetKeyboardLayout(0) };
    if let Some((last, latin)) = LAST.get()
        && last == layout as usize
    {
        return Some(latin);
    }
    // What each letter key types with no modifier held (MAPVK_VK_TO_CHAR would name every
    // layout's VK_A..VK_Z by its Latin capital).
    let state = [0_u8; 256];
    let latin = (u32::from(b'A')..=u32::from(b'Z')).any(|vk| {
        let mut text = [0_u16; 4];
        let typed = unsafe {
            let scan = MapVirtualKeyExW(vk, MAPVK_VK_TO_VSC, layout);
            ToUnicodeEx(
                vk,
                scan,
                state.as_ptr(),
                text.as_mut_ptr(),
                text.len() as i32,
                KEEP_KEYBOARD_STATE,
                layout,
            )
        };
        typed > 0
            && char::from_u32(u32::from(text[0])).is_some_and(|typed| typed.is_ascii_alphabetic())
    });
    LAST.set(Some((layout as usize, latin)));
    Some(latin)
}

#[cfg(target_os = "macos")]
pub(super) fn latin() -> Option<bool> {
    use std::ffi::c_void;
    #[link(name = "Carbon", kind = "framework")]
    unsafe extern "C" {
        static kTISPropertyInputSourceIsASCIICapable: *const c_void;
        fn TISCopyCurrentKeyboardLayoutInputSource() -> *mut c_void;
        fn TISGetInputSourceProperty(source: *mut c_void, key: *const c_void) -> *const c_void;
    }
    #[link(name = "CoreFoundation", kind = "framework")]
    unsafe extern "C" {
        fn CFBooleanGetValue(boolean: *const c_void) -> u8;
        fn CFRelease(object: *const c_void);
    }
    unsafe {
        let source = TISCopyCurrentKeyboardLayoutInputSource();
        if source.is_null() {
            return None;
        }
        let capable = TISGetInputSourceProperty(source, kTISPropertyInputSourceIsASCIICapable);
        let latin = (!capable.is_null()).then(|| CFBooleanGetValue(capable) != 0);
        CFRelease(source);
        latin
    }
}

#[cfg(not(any(target_os = "windows", target_os = "macos")))]
pub(super) fn latin() -> Option<bool> {
    None
}
