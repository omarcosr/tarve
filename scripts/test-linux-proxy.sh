#!/usr/bin/env bash
# The Linux system proxy test (native/src/net/tests.rs,
# the_desktop_settings_send_their_scripts_hosts_through_its_proxy): GNOME's proxy settings name a
# configuration script (PAC), a stand-in for xdg-desktop-portal's ProxyResolver
# (scripts/proxy-resolver-portal.py, GLib's default resolver as the portal's) answers on a private
# session bus, and GLib's PAC runner (glib-pacrunner, activated by that bus) runs the script the
# test writes. The settings live in a scratch keyfile, not the user's. The module's other tests
# run first, then without_a_portal_requests_go_to_the_host on the bus before the stand-in holds
# the portal's name. Needs dbus-daemon, python3-dbus, python3-gi and glib-networking. Cargo
# options (--target-dir …) pass through:
#   bash scripts/test-linux-proxy.sh [cargo test options]
set -euo pipefail
root="$(cd "$(dirname "$0")/.." && pwd)"
manifest="$root/native/Cargo.toml"
scratch="$(mktemp -d)"
daemon=""
portal=""
cleanup() {
  if [ -n "$portal" ]; then kill "$portal" 2>/dev/null || true; fi
  if [ -n "$daemon" ]; then kill "$daemon" 2>/dev/null || true; fi
  rm -rf "$scratch"
}
trap cleanup EXIT
# GLib's GNOME resolver serves only a GNOME session.
export XDG_CURRENT_DESKTOP=GNOME XDG_CONFIG_HOME="$scratch/config" GSETTINGS_BACKEND=keyfile GIO_USE_PROXY_RESOLVER=gnome
export TARVE_PROXY_TEST_SCRIPT="$scratch/proxy.pac"
touch "$TARVE_PROXY_TEST_SCRIPT"
gsettings set org.gnome.system.proxy autoconfig-url "file://$TARVE_PROXY_TEST_SCRIPT"
gsettings set org.gnome.system.proxy mode auto
cargo test --manifest-path "$manifest" -p tarve_native --lib "$@" -- net::
mapfile -t started < <(dbus-daemon --session --fork --print-address --print-pid)
export DBUS_SESSION_BUS_ADDRESS="${started[0]}"
daemon="${started[1]}"
cargo test --manifest-path "$manifest" -p tarve_native --lib "$@" -- --ignored --exact \
  net::tests::without_a_portal_requests_go_to_the_host
python3 "$root/scripts/proxy-resolver-portal.py" &
portal=$!
gdbus wait --session --timeout 10 org.freedesktop.portal.Desktop
cargo test --manifest-path "$manifest" -p tarve_native --lib "$@" -- --ignored --exact \
  net::tests::the_desktop_settings_send_their_scripts_hosts_through_its_proxy
