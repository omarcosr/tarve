//! The window's input scope (Windows): what the touch keyboard lays out for the focused field
//! (`inputMode`). msctf's `SetInputScope` is looked up the first time a field asks for a scope,
//! so a window whose fields set none never loads it.
use std::sync::OnceLock;
use windows_sys::Win32::{
    Foundation::HWND,
    System::LibraryLoader::{GetProcAddress, LoadLibraryW},
};

/// SetInputScope(hwnd, inputScope) -> HRESULT.
type SetInputScope = unsafe extern "system" fn(HWND, i32) -> i32;

fn set_input_scope() -> Option<SetInputScope> {
    static FOUND: OnceLock<Option<usize>> = OnceLock::new();
    let address = *FOUND.get_or_init(|| {
        let name: Vec<u16> = "msctf.dll".encode_utf16().chain([0]).collect();
        // SAFETY: a NUL-terminated system library name; the module stays loaded for the process.
        unsafe {
            let module = LoadLibraryW(name.as_ptr());
            if module.is_null() {
                return None;
            }
            GetProcAddress(module, c"SetInputScope".as_ptr().cast())
                .map(|function| function as usize)
        }
    });
    // SAFETY: msctf's SetInputScope has had this signature since Windows XP.
    address.map(|address| unsafe { std::mem::transmute::<usize, SetInputScope>(address) })
}

/// Gives `window` input scope `scope` (`keyboard_hints::windows`).
pub(crate) fn set(window: &winit::window::Window, scope: i32) {
    use winit::raw_window_handle::{HasWindowHandle, RawWindowHandle};
    let Ok(handle) = window.window_handle() else {
        return;
    };
    let RawWindowHandle::Win32(handle) = handle.as_raw() else {
        return;
    };
    if let Some(set) = set_input_scope() {
        // SAFETY: the window's own handle, alive while `window` is.
        unsafe {
            set(handle.hwnd.get() as HWND, scope);
        }
    }
}
