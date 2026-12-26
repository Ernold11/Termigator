#!/usr/bin/env python3
"""logind's sleep part for a test (crates/termigator/tests/vault_smoke.rs), never packaged.

Runs on the bus in DBUS_SYSTEM_BUS_ADDRESS, a private one: refuses the real system bus. Gives out
one delay lock, says that a sleep is coming and checks that the lock is let go in time. Nothing
sleeps. Prints `released` (exit 0) or what went wrong (exit 1).
"""
import os
import select
import sys

import dbus
import dbus.service
from dbus.mainloop.glib import DBusGMainLoop
from gi.repository import GLib

NAME = "org.freedesktop.login1"
MANAGER = NAME + ".Manager"

if "DBUS_SYSTEM_BUS_ADDRESS" not in os.environ:
    sys.exit("set DBUS_SYSTEM_BUS_ADDRESS to a private bus")

loop = GLib.MainLoop()
DBusGMainLoop(set_as_default=True)
failure = "no Inhibit call within 60 s"


class Manager(dbus.service.Object):
    @dbus.service.method(MANAGER, in_signature="ssss", out_signature="h")
    def Inhibit(self, what, who, why, mode):
        print("inhibit", what, mode, flush=True)
        ours, theirs = os.pipe()
        GLib.timeout_add(500, self.sleep, ours)
        lock = dbus.types.UnixFd(theirs)
        os.close(theirs)
        return lock

    @dbus.service.signal(MANAGER, signature="b")
    def PrepareForSleep(self, start):
        pass

    def sleep(self, ours):
        global failure
        if select.select([ours], [], [], 0)[0]:
            failure = "the lock was let go before the sleep"
            loop.quit()
            return False
        self.PrepareForSleep(True)
        GLib.timeout_add(3000, self.awake, ours)
        return False

    def awake(self, ours):
        global failure
        # The other end is closed: readable, with nothing to read.
        released = bool(select.select([ours], [], [], 0)[0])
        failure = "" if released else "the lock is still held 3 s after PrepareForSleep"
        self.PrepareForSleep(False)
        GLib.timeout_add(200, loop.quit)
        return False


bus = dbus.SystemBus()
name = dbus.service.BusName(NAME, bus, do_not_queue=True)
manager = Manager(bus, "/org/freedesktop/login1")
print("ready", flush=True)
GLib.timeout_add_seconds(60, loop.quit)
loop.run()
if failure:
    sys.exit(failure)
print("released", flush=True)
