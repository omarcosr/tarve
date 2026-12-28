#!/usr/bin/env bash
# The Linux system state tests against real D-Bus traffic (native/src/system_state/tests.rs,
# tests::linux_bus): fake logind, UPower, GNOME's session manager, org.freedesktop.PowerManagement
# and org.freedesktop.ScreenSaver on a private bus that stands for both the system and the session
# bus, each test in a process and on a bus of its own (a test may stop its bus); glibc's formats
# from locales generated here. Then the module's other tests.
# Needs dbus-daemon and localedef. Cargo options (--target-dir …) pass through:
#   bash scripts/test-linux-system-state.sh [cargo test options]
set -euo pipefail
root="$(cd "$(dirname "$0")/.." && pwd)"
manifest="$root/native/Cargo.toml"
work="$(mktemp -d)"
daemon=""
cleanup() {
  if [ -n "$daemon" ]; then kill "$daemon" 2>/dev/null || true; fi
  rm -rf "$work"
}
trap cleanup EXIT
cat > "$work/bus.conf" <<EOF
<!DOCTYPE busconfig PUBLIC "-//freedesktop//DTD D-Bus Bus Configuration 1.0//EN"
 "http://www.freedesktop.org/standards/dbus/1.0/busconfig.dtd">
<busconfig>
  <type>session</type>
  <listen>unix:dir=$work</listen>
  <auth>EXTERNAL</auth>
  <policy context="default">
    <allow send_destination="*" eavesdrop="true"/>
    <allow eavesdrop="true"/>
    <allow own="*"/>
  </policy>
</busconfig>
EOF
# localedef exits with 1 when it only warned and wrote the locale.
mkdir "$work/locales"
for locale in fr_FR sv_SE ru_RU ja_JP ko_KR; do
  localedef -i "$locale" -f UTF-8 "$work/locales/$locale.UTF-8" || [ "$?" -eq 1 ]
done
cargo test --manifest-path "$manifest" -p tarve_native --lib "$@" --no-run
for test in \
  a_suspend_reaches_the_app_before_the_system_goes \
  upower_starting_late_and_leaving_is_followed_until_the_bus_goes \
  a_upower_that_never_answers_holds_a_suspend_up_only_so_long \
  on_gnome_the_session_manager_holds_the_suspend_and_the_idle \
  elsewhere_power_management_and_the_screen_saver_hold \
  a_display_the_screen_saver_alone_keeps_on_is_held \
  a_change_gnome_never_answers_lets_its_connection_go_and_the_next_asks_anew \
  with_nothing_to_hold_the_system_the_answer_says_so \
  a_logind_that_never_answers_holds_up_neither_the_windows_nor_the_next_change; do
  mapfile -t started < <(dbus-daemon --config-file="$work/bus.conf" --fork --print-address --print-pid)
  daemon="${started[1]}"
  DBUS_SYSTEM_BUS_ADDRESS="${started[0]}" DBUS_SESSION_BUS_ADDRESS="${started[0]}" \
    TARVE_SYSTEM_STATE_TEST_BUS="$daemon" \
    cargo test --manifest-path "$manifest" -p tarve_native --lib "$@" -- --ignored --exact "system_state::tests::linux_bus::$test"
  kill "$daemon" 2>/dev/null || true
  daemon=""
done
LOCPATH="$work/locales" cargo test --manifest-path "$manifest" -p tarve_native --lib "$@" -- --ignored --exact \
  system_state::tests::linux_bus::glibc_formats_keep_their_separators_and_a_missing_locale_reads_as_c
cargo test --manifest-path "$manifest" -p tarve_native --lib "$@" -- system_state::
