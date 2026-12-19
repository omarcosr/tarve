//! Windows: the library loads the system DLLs of the GPU, accessibility, shell and proxy code only
//! when it first calls them (delay loading). Loading the library is on the path to the first frame;
//! the GPU device is created on another thread (d3d11::prewarm) and the CPU renderer draws the
//! first frames, so d3d11, dxgi and dcomp load there instead of in the app's `dlopen`; winhttp
//! loads with the first remote image or media request that needs it, and iphlpapi with the first
//! (src/net/windows.rs), propsys when a jump list reads back links the user removed
//! (src/jump_list.rs). scripts/native-imports.ts keeps these out of the import table.
fn main() {
    println!("cargo:rerun-if-changed=build.rs");
    let windows = std::env::var("CARGO_CFG_TARGET_OS").is_ok_and(|os| os == "windows");
    let msvc = std::env::var("CARGO_CFG_TARGET_ENV").is_ok_and(|env| env == "msvc");
    if !(windows && msvc) || std::env::var_os("TARVE_NO_DELAYLOAD").is_some() {
        return;
    }
    for dll in [
        "d3d11.dll",
        "dxgi.dll",
        "dcomp.dll",
        "uiautomationcore.dll",
        "oleaut32.dll",
        "shell32.dll",
        "winhttp.dll",
        "iphlpapi.dll",
        "propsys.dll",
    ] {
        println!("cargo:rustc-cdylib-link-arg=/DELAYLOAD:{dll}");
    }
    println!("cargo:rustc-cdylib-link-arg=delayimp.lib");
}
