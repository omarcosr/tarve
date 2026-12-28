//! The system DLLs only Tarve's own code calls (the GPU device and its swap-chain factory,
//! DirectComposition, the backdrop's dispatcher queue, DPAPI, the profiler's DbgHelp, Media
//! Foundation) load when a feature first needs them, from System32 alone. Imported, they would load before every app's
//! `main`, on the way to its first frame, used or not. An export is looked up once; a call then
//! costs an atomic load. When it cannot be, the error names the DLL and the function.
use std::ffi::c_void;
use std::ptr::NonNull;
use std::sync::atomic::{AtomicPtr, Ordering};
use windows::System::DispatcherQueueController;
use windows::Win32::Foundation::HMODULE;
use windows::Win32::Graphics::Direct3D::{D3D_DRIVER_TYPE, D3D_FEATURE_LEVEL};
use windows::Win32::Graphics::Direct3D11::{
    D3D11_CREATE_DEVICE_FLAG, D3D11_SDK_VERSION, ID3D11Device, ID3D11DeviceContext,
};
use windows::Win32::Graphics::DirectComposition::IDCompositionDevice;
use windows::Win32::Graphics::Dxgi::{IDXGIDevice, IDXGIFactory2};
use windows::Win32::System::WinRT::DispatcherQueueOptions;
use windows::core::{GUID, HRESULT, Interface};

/// An export of a DLL, both names NUL-terminated.
pub(crate) struct Export {
    dll: &'static str,
    function: &'static str,
    module: &'static AtomicPtr<c_void>,
}

/// An export that could not be looked up: its DLL did not load from System32, or lacks it.
#[derive(Clone, Copy, Debug)]
pub(crate) struct Missing {
    export: &'static Export,
    code: u32,
}

impl std::fmt::Debug for Export {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(self.function)
    }
}

impl std::fmt::Display for Missing {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        let (dll, function) = (self.export.dll, self.export.function);
        let error = std::io::Error::from_raw_os_error(self.code as i32);
        let name = |text: &'static str| text.trim_end_matches('\0');
        write!(
            f,
            "{} from {} in System32: {error}",
            name(function),
            name(dll)
        )
    }
}

impl From<Missing> for String {
    #[cold]
    #[inline(never)]
    fn from(missing: Missing) -> Self {
        missing.to_string()
    }
}

/// The address of `export`, kept in `address`.
#[cold]
#[inline(never)]
fn look_up(
    address: &AtomicPtr<c_void>,
    export: &'static Export,
) -> Result<NonNull<c_void>, Missing> {
    use windows_sys::Win32::Foundation::GetLastError;
    use windows_sys::Win32::System::LibraryLoader::{
        GetProcAddress, LOAD_LIBRARY_SEARCH_SYSTEM32, LoadLibraryExA,
    };
    // SAFETY: reads the calling thread's last error, right after the call that failed.
    let missing = || Missing {
        export,
        code: unsafe { GetLastError() },
    };
    let mut module = export.module.load(Ordering::Acquire);
    if module.is_null() {
        // SAFETY: a NUL-terminated file name; the module stays loaded for the process.
        module = unsafe {
            LoadLibraryExA(
                export.dll.as_ptr(),
                std::ptr::null_mut(),
                LOAD_LIBRARY_SEARCH_SYSTEM32,
            )
        };
        if module.is_null() {
            return Err(missing());
        }
        export.module.store(module, Ordering::Release);
    }
    // SAFETY: a module this process keeps loaded and a NUL-terminated export name.
    let found = unsafe { GetProcAddress(module, export.function.as_ptr()) }
        .and_then(|found| NonNull::new(found as *mut c_void))
        .ok_or_else(missing)?;
    address.store(found.as_ptr(), Ordering::Release);
    Ok(found)
}

/// Each `fn` becomes `fn name() -> Result<unsafe extern "system" fn(..) -> output, Missing>`: the
/// export of that name with that signature (as the SDK declares it), looked up on the first call.
macro_rules! exports {
    ($dll:literal in $module:ident: $(fn $name:ident($($argument:ident: $type:ty),* $(,)?) -> $output:ty;)*) => {
        static $module: AtomicPtr<c_void> = AtomicPtr::new(std::ptr::null_mut());
        $(
            #[allow(non_snake_case)]
            #[inline]
            pub(crate) fn $name() -> Result<unsafe extern "system" fn($($argument: $type),*) -> $output, Missing> {
                static ADDRESS: AtomicPtr<c_void> = AtomicPtr::new(std::ptr::null_mut());
                static EXPORT: Export = Export {
                    dll: concat!($dll, "\0"),
                    function: concat!(stringify!($name), "\0"),
                    module: &$module,
                };
                let address = match NonNull::new(ADDRESS.load(Ordering::Acquire)) {
                    Some(address) => address,
                    None => look_up(&ADDRESS, &EXPORT)?,
                };
                // SAFETY: the export's address; the SDK declares it with this signature.
                Ok(unsafe {
                    std::mem::transmute::<NonNull<c_void>, unsafe extern "system" fn($($argument: $type),*) -> $output>(address)
                })
            }
        )*
    };
}

exports! {
    "d3d11.dll" in D3D11:
    fn D3D11CreateDevice(
        adapter: *mut c_void,
        driver: D3D_DRIVER_TYPE,
        software: HMODULE,
        flags: D3D11_CREATE_DEVICE_FLAG,
        levels: *const D3D_FEATURE_LEVEL,
        level_count: u32,
        sdk_version: u32,
        device: *mut *mut c_void,
        level: *mut D3D_FEATURE_LEVEL,
        context: *mut *mut c_void,
    ) -> HRESULT;
}
exports! {
    "dxgi.dll" in DXGI:
    fn CreateDXGIFactory1(interface: *const GUID, factory: *mut *mut c_void) -> HRESULT;
}
exports! {
    "dcomp.dll" in DCOMP:
    fn DCompositionCreateDevice(
        dxgi_device: *mut c_void,
        interface: *const GUID,
        device: *mut *mut c_void,
    ) -> HRESULT;
}
exports! {
    "coremessaging.dll" in COREMESSAGING:
    fn CreateDispatcherQueueController(
        options: DispatcherQueueOptions,
        controller: *mut *mut c_void,
    ) -> HRESULT;
}
exports! {
    "crypt32.dll" in CRYPT32:
    fn CryptProtectData(
        input: *const c_void,
        description: *const u16,
        entropy: *const c_void,
        reserved: *const c_void,
        prompt: *const c_void,
        flags: u32,
        output: *mut c_void,
    ) -> i32;
    fn CryptUnprotectData(
        input: *const c_void,
        description: *mut *mut u16,
        entropy: *const c_void,
        reserved: *const c_void,
        prompt: *const c_void,
        flags: u32,
        output: *mut c_void,
    ) -> i32;
}
exports! {
    "dbghelp.dll" in DBGHELP:
    fn SymSetOptions(options: u32) -> u32;
    fn SymInitializeW(process: isize, path: *const u16, invade: i32) -> i32;
    fn SymFunctionTableAccess64(process: isize, base: u64) -> *mut u8;
    fn SymGetModuleBase64(process: isize, address: u64) -> u64;
    fn StackWalk64(
        machine: u32,
        process: isize,
        thread: isize,
        frame: *mut u8,
        context: *mut c_void,
        read: *const u8,
        table: unsafe extern "system" fn(isize, u64) -> *mut u8,
        base: unsafe extern "system" fn(isize, u64) -> u64,
        translate: *const u8,
    ) -> i32;
    fn SymFromAddrW(process: isize, address: u64, displacement: *mut u64, info: *mut u8) -> i32;
    fn SymAddrIncludeInlineTrace(process: isize, address: u64) -> u32;
    fn SymQueryInlineTrace(
        process: isize,
        start: u64,
        start_context: u32,
        start_return: u64,
        current: u64,
        context: *mut u32,
        index: *mut u32,
    ) -> i32;
    fn SymFromInlineContextW(
        process: isize,
        address: u64,
        inline: u32,
        displacement: *mut u64,
        info: *mut u8,
    ) -> i32;
}

/// Media Foundation (`media`'s video), which Windows N editions lack without the Media Feature
/// Pack and Windows Server without its Media Foundation feature: imported, a Rust app would not
/// start there, and delay-loaded, the library's first call would end the process. Its functions as
/// the SDK declares them, an export that cannot be looked up returned as their error.
#[cfg(feature = "media")]
#[allow(non_snake_case)]
pub(crate) mod media_foundation {
    use super::{Missing, made};
    use windows::Win32::Media::MediaFoundation::{
        IMFAttributes, IMFByteStream, IMFDXGIDeviceManager, IMFMediaType, IMFSourceReader,
    };
    use windows::Win32::System::Com::IStream;
    use windows::core::{HRESULT, HSTRING, Interface, Result};

    pub(super) mod export {
        use super::super::*;
        exports! {
            "mfplat.dll" in MFPLAT:
            fn MFStartup(version: u32, flags: u32) -> HRESULT;
            fn MFCreateAttributes(attributes: *mut *mut c_void, size: u32) -> HRESULT;
            fn MFCreateDXGIDeviceManager(token: *mut u32, manager: *mut *mut c_void) -> HRESULT;
            fn MFCreateMFByteStreamOnStream(stream: *mut c_void, bytes: *mut *mut c_void) -> HRESULT;
            fn MFCreateMediaType(kind: *mut *mut c_void) -> HRESULT;
        }
        exports! {
            "mfreadwrite.dll" in MFREADWRITE:
            fn MFCreateSourceReaderFromByteStream(
                bytes: *mut c_void,
                attributes: *mut c_void,
                reader: *mut *mut c_void,
            ) -> HRESULT;
            fn MFCreateSourceReaderFromURL(
                url: *const u16,
                attributes: *mut c_void,
                reader: *mut *mut c_void,
            ) -> HRESULT;
        }
    }

    fn error(missing: Missing) -> windows::core::Error {
        HRESULT::from_win32(missing.code).into()
    }

    /// # Safety
    /// As the SDK's `MFStartup`.
    pub(crate) unsafe fn MFStartup(version: u32, flags: u32) -> Result<()> {
        let call = export::MFStartup().map_err(error)?;
        // SAFETY: the caller's contract.
        unsafe { call(version, flags) }.ok()
    }

    /// # Safety
    /// As the SDK's `MFCreateAttributes`.
    pub(crate) unsafe fn MFCreateAttributes(
        attributes: *mut Option<IMFAttributes>,
        size: u32,
    ) -> Result<()> {
        let call = export::MFCreateAttributes().map_err(error)?;
        // SAFETY: the caller's contract; an interface option is its pointer.
        unsafe { call(attributes.cast(), size) }.ok()
    }

    /// # Safety
    /// As the SDK's `MFCreateDXGIDeviceManager`.
    pub(crate) unsafe fn MFCreateDXGIDeviceManager(
        token: *mut u32,
        manager: *mut Option<IMFDXGIDeviceManager>,
    ) -> Result<()> {
        let call = export::MFCreateDXGIDeviceManager().map_err(error)?;
        // SAFETY: the caller's contract; an interface option is its pointer.
        unsafe { call(token, manager.cast()) }.ok()
    }

    /// # Safety
    /// As the SDK's `MFCreateMFByteStreamOnStream`.
    pub(crate) unsafe fn MFCreateMFByteStreamOnStream(stream: &IStream) -> Result<IMFByteStream> {
        let call = export::MFCreateMFByteStreamOnStream().map_err(error)?;
        let mut bytes = std::ptr::null_mut();
        // SAFETY: a live stream and out pointer; the reference the call handed over (or null).
        unsafe { made(call(stream.as_raw(), &mut bytes), bytes) }
    }

    /// # Safety
    /// As the SDK's `MFCreateMediaType`.
    pub(crate) unsafe fn MFCreateMediaType() -> Result<IMFMediaType> {
        let call = export::MFCreateMediaType().map_err(error)?;
        let mut kind = std::ptr::null_mut();
        // SAFETY: a live out pointer; the reference the call handed over (or null).
        unsafe { made(call(&mut kind), kind) }
    }

    /// # Safety
    /// As the SDK's `MFCreateSourceReaderFromByteStream`.
    pub(crate) unsafe fn MFCreateSourceReaderFromByteStream(
        bytes: &IMFByteStream,
        attributes: &IMFAttributes,
    ) -> Result<IMFSourceReader> {
        let call = export::MFCreateSourceReaderFromByteStream().map_err(error)?;
        let mut reader = std::ptr::null_mut();
        // SAFETY: live objects and out pointer; the reference the call handed over (or null).
        unsafe {
            made(
                call(bytes.as_raw(), attributes.as_raw(), &mut reader),
                reader,
            )
        }
    }

    /// # Safety
    /// As the SDK's `MFCreateSourceReaderFromURL`.
    pub(crate) unsafe fn MFCreateSourceReaderFromURL(
        url: &HSTRING,
        attributes: &IMFAttributes,
    ) -> Result<IMFSourceReader> {
        let call = export::MFCreateSourceReaderFromURL().map_err(error)?;
        let mut reader = std::ptr::null_mut();
        // SAFETY: a NUL-terminated URL, live attributes and out pointer; the reference the call
        // handed over (or null).
        unsafe { made(call(url.as_ptr(), attributes.as_raw(), &mut reader), reader) }
    }
}

#[cfg(all(test, feature = "media"))]
thread_local! {
    /// Makes `media_foundation_present` look for a DLL no Windows has, on this thread.
    pub(crate) static MEDIA_FOUNDATION_MISSING: std::cell::Cell<bool> = const { std::cell::Cell::new(false) };
}

/// Whether Media Foundation's DLLs load from System32, checked once per process before its first
/// call: when they do not, the error a video fails with says what Windows lacks.
#[cfg(feature = "media")]
pub(crate) fn media_foundation_present() -> Result<(), String> {
    use media_foundation::export;
    let lacking = |missing: Missing| {
        format!(
            "video is not supported on this Windows: Media Foundation did not load ({missing}); \
             Windows N editions get it with the Media Feature Pack, Windows Server with its Media \
             Foundation feature"
        )
    };
    #[cfg(test)]
    if MEDIA_FOUNDATION_MISSING.get() {
        static ADDRESS: AtomicPtr<c_void> = AtomicPtr::new(std::ptr::null_mut());
        static MODULE: AtomicPtr<c_void> = AtomicPtr::new(std::ptr::null_mut());
        static GONE: Export = Export {
            dll: "tarve-missing-mfplat.dll\0",
            function: "MFStartup\0",
            module: &MODULE,
        };
        return look_up(&ADDRESS, &GONE).map(drop).map_err(lacking);
    }
    static CHECKED: std::sync::OnceLock<Result<(), String>> = std::sync::OnceLock::new();
    CHECKED
        .get_or_init(|| {
            export::MFStartup()
                .and_then(|_| export::MFCreateSourceReaderFromURL())
                .map(drop)
                .map_err(lacking)
        })
        .clone()
}

/// The System32 DLLs wgpu loads by bare name as an instance starts its Vulkan (vulkan-1), DX12
/// (d3d12, dxgi, FXC's d3dcompiler_47) or GL (opengl32) backend, a search that tries the
/// executable's folder first: loaded from System32 beforehand and held until this drops, wgpu's
/// load finds them loaded. One that System32 lacks is left to wgpu's search.
#[cfg(feature = "vello-gpu")]
pub(crate) struct WgpuLibraries([*mut c_void; 5]);

#[cfg(feature = "vello-gpu")]
impl WgpuLibraries {
    pub(crate) fn hold(backends: vello::wgpu::Backends) -> Self {
        use vello::wgpu;
        use windows_sys::Win32::System::LibraryLoader::{
            LOAD_LIBRARY_SEARCH_SYSTEM32, LoadLibraryExA,
        };
        let dx12 = backends.contains(wgpu::Backends::DX12);
        let names = [
            (c"vulkan-1.dll", backends.contains(wgpu::Backends::VULKAN)),
            (c"d3d12.dll", dx12),
            (c"dxgi.dll", dx12),
            (c"d3dcompiler_47.dll", dx12),
            (c"opengl32.dll", backends.contains(wgpu::Backends::GL)),
        ];
        Self(names.map(|(name, wanted)| {
            if !wanted {
                return std::ptr::null_mut();
            }
            // SAFETY: a NUL-terminated system library name; the module is freed on drop.
            unsafe {
                LoadLibraryExA(
                    name.as_ptr().cast(),
                    std::ptr::null_mut(),
                    LOAD_LIBRARY_SEARCH_SYSTEM32,
                )
            }
        }))
    }
}

#[cfg(feature = "vello-gpu")]
impl Drop for WgpuLibraries {
    fn drop(&mut self) {
        for module in self.0 {
            if !module.is_null() {
                // SAFETY: a module `hold` loaded, freed once.
                unsafe { windows_sys::Win32::Foundation::FreeLibrary(module) };
            }
        }
    }
}

/// A device and its immediate context, as far as `D3D11CreateDevice` made them.
type DeviceAndContext = (Option<ID3D11Device>, Option<ID3D11DeviceContext>);

/// `D3D11CreateDevice` on the default adapter.
pub(crate) fn create_d3d11_device(
    driver: D3D_DRIVER_TYPE,
    flags: D3D11_CREATE_DEVICE_FLAG,
    levels: Option<&[D3D_FEATURE_LEVEL]>,
) -> Result<windows::core::Result<DeviceAndContext>, Missing> {
    let create = D3D11CreateDevice()?;
    let (mut device, mut context) = (std::ptr::null_mut(), std::ptr::null_mut());
    let levels = levels.unwrap_or_default();
    // SAFETY: the documented arguments; the out pointers are live locals.
    let result = unsafe {
        create(
            std::ptr::null_mut(),
            driver,
            HMODULE::default(),
            flags,
            if levels.is_empty() {
                std::ptr::null()
            } else {
                levels.as_ptr()
            },
            levels.len() as u32,
            D3D11_SDK_VERSION,
            &mut device,
            std::ptr::null_mut(),
            &mut context,
        )
    };
    // SAFETY: references the call handed over (or null).
    let made = unsafe {
        (
            owned::<ID3D11Device>(device),
            owned::<ID3D11DeviceContext>(context),
        )
    };
    Ok(result.ok().map(|()| made))
}

/// `CreateDXGIFactory1`, as the 1.2 factory (swap chains for windows and composition).
pub(crate) fn create_dxgi_factory() -> Result<windows::core::Result<IDXGIFactory2>, Missing> {
    let create = CreateDXGIFactory1()?;
    let mut factory = std::ptr::null_mut();
    // SAFETY: the interface's id and a live out pointer.
    let result = unsafe { create(&IDXGIFactory2::IID, &mut factory) };
    // SAFETY: the reference the call handed over (or null).
    Ok(unsafe { made(result, factory) })
}

/// `DCompositionCreateDevice` on `device`.
pub(crate) fn create_composition_device(
    device: &IDXGIDevice,
) -> Result<windows::core::Result<IDCompositionDevice>, Missing> {
    let create = DCompositionCreateDevice()?;
    let mut composition = std::ptr::null_mut();
    // SAFETY: a live DXGI device, the interface's id and a live out pointer.
    let result = unsafe { create(device.as_raw(), &IDCompositionDevice::IID, &mut composition) };
    // SAFETY: the reference the call handed over (or null).
    Ok(unsafe { made(result, composition) })
}

/// `CreateDispatcherQueueController` with `options`.
pub(crate) fn create_dispatcher_queue_controller(
    options: DispatcherQueueOptions,
) -> Result<windows::core::Result<DispatcherQueueController>, Missing> {
    let create = CreateDispatcherQueueController()?;
    let mut controller = std::ptr::null_mut();
    // SAFETY: the options by value and a live out pointer.
    let result = unsafe { create(options, &mut controller) };
    // SAFETY: the reference the call handed over (or null).
    Ok(unsafe { made(result, controller) })
}

/// Takes over a COM reference a call returned through an out pointer.
///
/// # Safety
/// `raw` is null or an owned reference to a `T`.
unsafe fn owned<T: Interface>(raw: *mut c_void) -> Option<T> {
    // SAFETY: the caller's contract.
    (!raw.is_null()).then(|| unsafe { T::from_raw(raw) })
}

/// The object a creating call returned with `result`.
///
/// # Safety
/// As `owned`.
unsafe fn made<T: Interface>(result: HRESULT, raw: *mut c_void) -> windows::core::Result<T> {
    // SAFETY: the caller's contract.
    let object = unsafe { owned::<T>(raw) };
    result.ok()?;
    object.ok_or_else(|| windows::Win32::Foundation::E_POINTER.into())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_missing_dll_or_export_names_both() {
        static ADDRESS: AtomicPtr<c_void> = AtomicPtr::new(std::ptr::null_mut());
        static MODULE: AtomicPtr<c_void> = AtomicPtr::new(std::ptr::null_mut());
        static NOTHING: Export = Export {
            dll: "tarve-no-such-library.dll\0",
            function: "TarveNothing\0",
            module: &MODULE,
        };
        let text = look_up(&ADDRESS, &NOTHING).unwrap_err().to_string();
        assert!(
            text.starts_with("TarveNothing from tarve-no-such-library.dll in System32: "),
            "{text}"
        );
        assert!(text.ends_with("(os error 126)"), "{text}");

        static KERNEL32: AtomicPtr<c_void> = AtomicPtr::new(std::ptr::null_mut());
        static NO_EXPORT: Export = Export {
            dll: "kernel32.dll\0",
            function: "TarveNoSuchExport\0",
            module: &KERNEL32,
        };
        let text = String::from(look_up(&ADDRESS, &NO_EXPORT).unwrap_err());
        assert!(
            text.starts_with("TarveNoSuchExport from kernel32.dll in System32: "),
            "{text}"
        );
        assert!(text.ends_with("(os error 127)"), "{text}");
        assert!(ADDRESS.load(Ordering::Relaxed).is_null());
    }

    #[test]
    fn an_export_is_looked_up_once() {
        static ADDRESS: AtomicPtr<c_void> = AtomicPtr::new(std::ptr::null_mut());
        static KERNEL32: AtomicPtr<c_void> = AtomicPtr::new(std::ptr::null_mut());
        static TICKS: Export = Export {
            dll: "kernel32.dll\0",
            function: "GetTickCount64\0",
            module: &KERNEL32,
        };
        let first = look_up(&ADDRESS, &TICKS).unwrap();
        assert_eq!(ADDRESS.load(Ordering::Relaxed), first.as_ptr());
        assert!(!KERNEL32.load(Ordering::Relaxed).is_null());
        let options = SymSetOptions().unwrap();
        assert_eq!(SymSetOptions().unwrap() as usize, options as usize);
    }

    #[test]
    fn a_dll_loads_from_system32() {
        SymSetOptions().unwrap();
        let module = DBGHELP.load(Ordering::Relaxed);
        let mut path = vec![0u16; 1024];
        // SAFETY: a loaded module and a buffer of that many units.
        let length = unsafe {
            windows_sys::Win32::System::LibraryLoader::GetModuleFileNameW(
                module,
                path.as_mut_ptr(),
                path.len() as u32,
            )
        } as usize;
        let path = String::from_utf16_lossy(&path[..length]).to_lowercase();
        assert!(path.ends_with(r"\system32\dbghelp.dll"), "{path}");
    }
}
