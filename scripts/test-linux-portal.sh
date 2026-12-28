#!/usr/bin/env bash
# The Linux XDG desktop portal tests (native/src/system_appearance.rs and
# native/src/global_hotkeys/tests.rs, portal_bus) against fake portals, each in a process of its own
# on a private session bus. The bus can start a portal that never comes up, as one the session is
# still starting. Then the modules' other tests.
# Needs dbus-daemon. Cargo options (--target-dir …) pass through:
#   bash scripts/test-linux-portal.sh [cargo test options]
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
mkdir "$bus/services"
printf '[D-BUS Service]\nName=org.freedesktop.portal.Desktop\nExec=/bin/sleep 30\n' > "$bus/services/portal.service"
cat > "$bus/bus.conf" <<EOF
<!DOCTYPE busconfig PUBLIC "-//freedesktop//DTD D-Bus Bus Configuration 1.0//EN"
 "http://www.freedesktop.org/standards/dbus/1.0/busconfig.dtd">
<busconfig>
  <type>session</type>
  <listen>unix:dir=$bus</listen>
  <auth>EXTERNAL</auth>
  <servicedir>$bus/services</servicedir>
  <policy context="default">
    <allow send_destination="*" eavesdrop="true"/>
    <allow eavesdrop="true"/>
    <allow own="*"/>
  </policy>
</busconfig>
EOF
cargo test --manifest-path "$manifest" -p tarve_native --lib "$@" --no-run
for test in \
  system_appearance::tests::portal_bus::a_portal_that_restarts_is_read_again \
  system_appearance::tests::portal_bus::an_ask_waits_for_no_portal_the_bus_is_still_starting \
  system_appearance::tests::portal_bus::an_ask_waits_briefly_for_a_portal_that_never_answers \
  global_hotkeys::tests::portal_bus::a_bound_shortcut_reports_its_activations_until_its_session_closes \
  global_hotkeys::tests::portal_bus::a_shortcut_the_user_turns_down_is_denied_and_its_session_closed \
  global_hotkeys::tests::portal_bus::a_portal_without_global_shortcuts_answers_unsupported \
  global_hotkeys::tests::portal_bus::a_portal_that_never_answers_fails_a_register_in_time \
  global_hotkeys::tests::portal_bus::an_open_dialog_holds_up_no_unregister_and_no_exit \
  global_hotkeys::tests::portal_bus::the_service_goes_without_waiting_for_a_portal_still_starting \
  global_hotkeys::tests::portal_bus::a_portal_that_comes_up_later_serves_the_next_register \
  global_hotkeys::tests::portal_bus::a_session_the_desktop_closes_lets_its_hotkey_go \
  global_hotkeys::tests::portal_bus::a_portal_that_restarts_lets_the_hotkeys_of_the_last_go_to_be_registered_again \
  global_hotkeys::tests::portal_bus::a_register_whose_dialog_the_portal_took_with_it_is_answered \
  global_hotkeys::tests::portal_bus::a_shortcut_the_desktop_rebinds_holds_its_new_keys \
  global_hotkeys::tests::portal_bus::shortcuts_the_desktop_binds_to_the_same_keys_are_one_hotkey; do
  mapfile -t started < <(dbus-daemon --config-file="$bus/bus.conf" --fork --print-address --print-pid)
  daemon="${started[1]}"
  DBUS_SESSION_BUS_ADDRESS="${started[0]}" TARVE_PORTAL_TEST_BUS=1 \
    cargo test --manifest-path "$manifest" -p tarve_native --lib "$@" -- --ignored --exact "$test"
  kill "$daemon"
  daemon=""
done
cargo test --manifest-path "$manifest" -p tarve_native --lib "$@" -- system_appearance:: global_hotkeys::
