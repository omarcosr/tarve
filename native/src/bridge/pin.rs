/// Keeps this library mapped until the process ends, for every entry point that starts threads:
/// Node.js frees it (FreeLibrary) while exiting, under threads still running its code.
pub(crate) fn pin_library() {
    #[cfg(target_os = "windows")]
    {
        static PINNED: std::sync::Once = std::sync::Once::new();
        PINNED.call_once(|| {
            use windows_sys::Win32::System::LibraryLoader::{
                GET_MODULE_HANDLE_EX_FLAG_FROM_ADDRESS, GET_MODULE_HANDLE_EX_FLAG_PIN,
                GetModuleHandleExW,
            };
            let mut module = std::ptr::null_mut();
            // SAFETY: the address lies inside this module and `module` is a valid out pointer.
            unsafe {
                GetModuleHandleExW(
                    GET_MODULE_HANDLE_EX_FLAG_PIN | GET_MODULE_HANDLE_EX_FLAG_FROM_ADDRESS,
                    (pin_library as *const ()).cast::<u16>(),
                    &mut module,
                );
            }
        });
    }
}
