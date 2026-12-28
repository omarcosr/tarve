#!/usr/bin/env bash
# The Linux session-bus tests against real D-Bus traffic on a private session bus, each in a
# process of its own: show-in-folder against a fake file manager (src/files/linux.rs), secureStore
# against a fake Secret Service whose keyring starts locked (src/device/secret_service.rs), the
# app's MPRIS player (src/mpris.rs, and one whose bus never answers), other apps' players read,
# controlled and followed (src/media_sessions/mpris.rs) and the icon theme setting followed through
# a fake desktop portal (src/files/icon_theme.rs). Then the modules' other tests.
# Needs dbus-daemon. Cargo options (--target-dir …) pass through:
#   bash scripts/test-linux-session-bus.sh [cargo test options]
set -euo pipefail
root="$(cd "$(dirname "$0")/.." && pwd)"
manifest="$root/native/Cargo.toml"
bus="$(mktemp -d)"
daemon=""
cleanup() {
  if [ -n "$daemon" ]; then kill "$daemon" 2>/dev/null || true; fi
  rm -rf "$bus"
}
trap cleanup EXIT
cat > "$bus/bus.conf" <<EOF
<!DOCTYPE busconfig PUBLIC "-//freedesktop//DTD D-Bus Bus Configuration 1.0//EN"
 "http://www.freedesktop.org/standards/dbus/1.0/busconfig.dtd">
<busconfig>
  <type>session</type>
  <listen>unix:dir=$bus</listen>
  <auth>EXTERNAL</auth>
  <policy context="default">
    <allow send_destination="*" eavesdrop="true"/>
    <allow eavesdrop="true"/>
    <allow own="*"/>
  </policy>
</busconfig>
EOF
cargo test --manifest-path "$manifest" -p tarve_native --lib "$@" --no-run
for test in \
  files::linux::tests::show_items_reaches_the_file_manager_on_the_session_bus \
  device::secret_service::tests::secrets_live_in_the_keyring_and_the_app_keeps_a_token \
  mpris::tests::the_player_is_on_the_bus_and_its_controls_reach_the_app \
  mpris::tests::dropping_a_player_never_waits_for_the_bus \
  media_sessions::mpris::tests::players_on_the_bus_are_listed_controlled_and_followed \
  files::icon_theme::tests::the_theme_setting_is_read_once_until_the_portal_says_it_changed; do
  mapfile -t started < <(dbus-daemon --config-file="$bus/bus.conf" --fork --print-address --print-pid)
  daemon="${started[1]}"
  DBUS_SESSION_BUS_ADDRESS="${started[0]}" TARVE_SESSION_BUS_TEST=1 \
    cargo test --manifest-path "$manifest" -p tarve_native --lib "$@" -- --ignored --exact "$test"
  kill "$daemon"
  daemon=""
done
cargo test --manifest-path "$manifest" -p tarve_native --lib "$@" -- files:: device:: mpris:: media_sessions::
