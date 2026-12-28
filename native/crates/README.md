# native/crates

`native/Cargo.toml` is the root of a Cargo workspace: the `tarve_native` package (at `native/`, the
library Rust apps link as an rlib), `tarve-native-cdylib` (the shared library every other host
loads, built from tarve_native under the same file name and delay-loading its system DLLs in its
build.rs) plus the crates split out of it here. `cargo build`, `test` and `clippy` with
`--manifest-path native/Cargo.toml` cover every member (`default-members`) except
`native/qjs-prototype` (feature `qjs-prototype`'s QuickJS); the scripts keep building the shared
library from that manifest, into the same `native/target*` directories.
`vendor/` holds patched dependencies (`[patch.crates-io]`), not members.

Shared dependencies are declared once in `[workspace.dependencies]`; a member names them with
`workspace = true` and adds the features (and target cfgs) it needs.

## Split so far

Leaf modules with no `crate::`/`super::` use of tarve_native's internals. lib.rs aliases each one
(`use tarve_zlib as zlib;`), so `crate::zlib::…` call sites did not change.

| Crate | Was | Gating in tarve_native |
| --- | --- | --- |
| `tarve-zlib` | `src/zlib.rs` | always (txiki.js C ABI, Android QuickJS host, wasm PNG encoder) |
| `tarve-syntax` | `src/syntax.rs` | always; feature `syntax` turns on its `highlight` (syntect + two-face, Oniguruma natively, fancy-regex on wasm32) |
| `tarve-stretch` | `src/stretch.rs` | feature `media`, not wasm32 |
| `tarve-downmix` | `src/downmix.rs` | feature `media`, not wasm32; aliased on Windows only (its one user is the D3D11 video reader); rodio is not built for wasm32 |

Release builds use LTO (fat, or thin in `release-dev`), so code inlines across crates as it did
inside one crate. Small hot functions called per sample or per span (`Stretcher::push`/`pull`,
`HighlightKind::key`) are `#[inline]` so dev and `fast-release` builds, which have no LTO across
crates, inline them too.

Not moved: `svg.rs` and `shadow.rs` paint through `crate::paint::PaintTarget`, `environment.rs`
reads `crate::protocol`, `x11_state.rs` takes `protocol::WindowOptions`. They go with the crates
below once those exist.

## Planned split

Leaves first, so each step compiles and tests alone:

1. `tarve-tree`: the node tree, styles and taffy layout (`tree*`, `protocol` types it consumes).
2. `tarve-text`: parley shaping, rich text and Markdown (`text*`, `rich*`, `shadow`), over `tarve-syntax`.
3. `tarve-paint`: the backend-neutral paint commands and display list (`paint*`, `svg`, `glass`).
4. Renderers, one crate each behind the paint interface: `tarve-render-vello` (wgpu, feature
   `vello-gpu`), `tarve-render-d3d11` (Windows: `d3d11*`, `gpu_timer`), `tarve-render-cpu`
   (vello_cpu, `cpu_display*`).
5. `tarve-platform-*`: windowing and OS services per target (`tarve-platform-windows`: dwm,
   message window, desktop widgets, SMTC, exe icons; `tarve-platform-linux`: X11 state, tray,
   surface GL; `tarve-platform-android`: activity, JNI, QuickJS host).
6. `tarve-media`: `<audio>`/`<video>` (`media*`, `video*`, `media_sessions`), over
   `tarve-stretch` and `tarve-downmix`.

`tarve_native` keeps the C ABI bridge, the runtime loop, and the features that pick which crates go
in; `tarve-native-cdylib` forwards those features under the same names.
