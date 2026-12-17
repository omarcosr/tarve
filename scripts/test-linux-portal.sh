#!/usr/bin/env bash
# The Linux XDG desktop portal tests (native/src/system_appearance.rs, tests::portal_bus) against
# fake portals, each in a process of its own on a private session bus. The bus can start a portal
# that never comes up, as one the session is still starting. Then the module's other tests.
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
cargo test --manifest-path "$manifest" --lib "$@" --no-run
for test in a_portal_that_restarts_is_read_again an_ask_waits_for_no_portal_the_bus_is_still_starting an_ask_waits_briefly_for_a_portal_that_never_answers; do
  mapfile -t started < <(dbus-daemon --config-file="$bus/bus.conf" --fork --print-address --print-pid)
  daemon="${started[1]}"
  DBUS_SESSION_BUS_ADDRESS="${started[0]}" TARVE_PORTAL_TEST_BUS=1 \
    cargo test --manifest-path "$manifest" --lib "$@" -- --ignored --exact "system_appearance::tests::portal_bus::$test"
  kill "$daemon"
  daemon=""
done
cargo test --manifest-path "$manifest" --lib "$@" -- system_appearance::
