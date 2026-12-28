//! Windows: the library loads the system DLLs of the GPU, accessibility, shell and proxy code only
//! when it first calls them (delay loading). Loading the library is on the path to the first frame;
//! dxgi, which wgpu imports (`vello-gpu`), loads when the GPU code first calls it, winhttp with the
//! first remote image or media request that needs it, and iphlpapi with the first
//! (native/src/net/windows.rs). The DLLs only Tarve's own code calls (the GPU device,
//! DirectComposition, the backdrop's dispatcher queue, DPAPI, the profiler's DbgHelp, Media
//! Foundation) it loads itself (native/src/system_dll.rs). scripts/native-imports.ts keeps both out
//! of the import table. Every delay-loaded DLL is part of Windows itself, N editions and Server
//! with the Desktop Experience included (a missing one would end the process at its first call);
//! Media Foundation, which those leave to the Media Feature Pack and a Server feature, is not.
//!
//! Every DLL the library imports is Windows' own and loads from System32 alone, whichever folder
//! the host's dlopen searches first (Bun: the library's; Node.js, txiki.js, Go: the executable's):
//! the ones it imports (`/DEPENDENTLOADFLAG`) and the delay-loaded ones with their dependencies
//! (src/delay_load.rs). The flag does not reach what those DLLs import, forward to or load as they
//! start, so the ones that would pull such a DLL in with the library are delay-loaded too: opengl32
//! (wgpu's GL backend; it imports glu32) and advapi32 (ring's fallback RtlGenRandom forwards to
//! cryptbase).
fn main() {
    println!("cargo:rerun-if-changed=build.rs");
    println!("cargo:rustc-check-cfg=cfg(tarve_delay_load)");
    let windows = std::env::var("CARGO_CFG_TARGET_OS").is_ok_and(|os| os == "windows");
    let msvc = std::env::var("CARGO_CFG_TARGET_ENV").is_ok_and(|env| env == "msvc");
    if !(windows && msvc) {
        return;
    }
    println!("cargo:rustc-cdylib-link-arg=/DEPENDENTLOADFLAG:0x800");
    if std::env::var_os("TARVE_NO_DELAYLOAD").is_some() {
        return;
    }
    for dll in [
        "dxgi.dll",
        "uiautomationcore.dll",
        "oleaut32.dll",
        "shell32.dll",
        "winhttp.dll",
        "iphlpapi.dll",
        "opengl32.dll",
        "advapi32.dll",
    ] {
        println!("cargo:rustc-cdylib-link-arg=/DELAYLOAD:{dll}");
    }
    println!("cargo:rustc-cdylib-link-arg=delayimp.lib");
    println!("cargo:rustc-cfg=tarve_delay_load");
}
