#!/usr/bin/env bash
# The X11 global hotkey tests (native/src/global_hotkeys/tests.rs, x11_display): real grabs on an
# Xvfb server of their own with two screens, pressed through XTEST, one at a time; layouts load
# through xkbcomp, which Xvfb needs too. Then the module's other tests. The Wayland portal's run in
# scripts/test-linux-portal.sh. Needs Xvfb (xvfb-run). Cargo options (--target-dir …) pass through:
#   bash scripts/test-linux-hotkeys.sh [cargo test options]
set -euo pipefail
root="$(cd "$(dirname "$0")/.." && pwd)"
manifest="$root/native/Cargo.toml"
cargo test --manifest-path "$manifest" -p tarve_native --lib "$@" --no-run
# -noreset: otherwise Xvfb resets once a test's last connection closes, and drops the next test's
# connection while it does.
xvfb-run -a -s "-noreset -screen 0 640x480x24 -screen 1 640x480x24" \
  cargo test --manifest-path "$manifest" -p tarve_native --lib "$@" -- --ignored --test-threads=1 global_hotkeys::tests::x11_display
cargo test --manifest-path "$manifest" -p tarve_native --lib "$@" -- global_hotkeys::
