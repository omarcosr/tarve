#!/usr/bin/env python3
"""A stand-in for xdg-desktop-portal's org.freedesktop.portal.ProxyResolver, for
scripts/test-linux-proxy.sh.

As the portal's (src/proxy-resolver.c), Lookup answers what GLib's default proxy resolver gives
for the URI, so the desktop's proxy settings, a configuration script (PAC) included, decide. For
hosts under fail.invalid it fails, as a portal whose resolver fails does.
"""
import dbus
import dbus.service
import gi
from dbus.mainloop.glib import DBusGMainLoop

gi.require_version("Gio", "2.0")
from gi.repository import Gio, GLib  # noqa: E402

DBusGMainLoop(set_as_default=True)


class ProxyResolver(dbus.service.Object):
    def __init__(self, bus):
        super().__init__(bus, "/org/freedesktop/portal/desktop")
        self.resolver = Gio.ProxyResolver.get_default()

    @dbus.service.method(
        "org.freedesktop.portal.ProxyResolver",
        in_signature="s",
        out_signature="as",
        async_callbacks=("reply", "error"),
    )
    def Lookup(self, uri, reply, error):
        host = GLib.Uri.parse(uri, GLib.UriFlags.NONE).get_host() or ""
        if host.endswith("fail.invalid"):
            error(dbus.DBusException("lookup failed", name="org.freedesktop.DBus.Error.Failed"))
            return

        def done(resolver, result):
            try:
                reply(resolver.lookup_finish(result))
            except GLib.Error as failure:
                error(dbus.DBusException(failure.message))

        self.resolver.lookup_async(uri, None, done)


bus = dbus.SessionBus()
name = dbus.service.BusName("org.freedesktop.portal.Desktop", bus)
portal = ProxyResolver(bus)
GLib.MainLoop().run()
