//! Meter of bench/rust-native. `bench-native-harness <scene> <exe> [args...]` launches one app with
//! SCENE=<scene>, measures it from outside and prints one JSON line; `bench-native-harness idle <ms>`
//! prints how busy the machine is, `bench-native-harness pointer <ms>` whether something moves the
//! pointer. Scenes and measures: src/meter/scenes.rs.

// The cross-framework meter's helpers, private to it: this benchmark's scenes are its child module.
#[allow(dead_code, unused_imports, clippy::all)]
mod meter {
    include!(concat!(env!("OUT_DIR"), "/meter.rs"));
    pub(crate) mod diag;
    pub(crate) mod scenes;
}

fn main() {
    meter::scenes::main();
}
