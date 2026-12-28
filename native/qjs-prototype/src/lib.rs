//! QuickJS-ng (rquickjs) for tarve_native's `qjs-prototype`, through a crate of its own: Cargo
//! turns an optional dependency on for every target, so under the Android engine's name `android-js`
//! (a default feature) would build it on the desktop, and it refuses one crate under two names once
//! both features are on (`--all-features`, which cargo-deny resolves).
pub use rquickjs::*;
