#!/usr/bin/env python3
"""A test client for the file chooser portal, printing the answer as one JSON line {"code": N, "uris": [...], ...}.

  portal-client.py impl METHOD HANDLE [OPT=VALUE...]   call the backend (org.freedesktop.impl.portal.desktop.minice)
                                                       directly, like xdg-desktop-portal does
  portal-client.py portal METHOD [OPT=VALUE...]        call xdg-desktop-portal (org.freedesktop.portal.Desktop) and
                                                       wait for its Response signal: the whole round trip
  portal-client.py close HANDLE                        Request.Close on the backend

METHOD: OpenFile | SaveFile | SaveFiles. Options: folder=PATH (current_folder), file=PATH (current_file),
name=NAME (current_name), files=a,b (SaveFiles), multiple=1, directory=1, label=TEXT (accept_label),
filter=NAME:GLOB[,GLOB] (repeatable; the first is current_filter), choice=ID:LABEL:opt1/opt2:INITIAL (repeatable;
no options = a check box), parent=wayland:HANDLE, app=APP_ID (impl only), title=TEXT. The bus is $DBUS_SESSION_BUS_ADDRESS.
"""
import json
import sys

import dbus
import dbus.mainloop.glib
from gi.repository import GLib

IMPL = "org.freedesktop.impl.portal.desktop.minice"
OBJ = "/org/freedesktop/portal/desktop"
APP_ID = "org.minice.PortalTest"
TITLE = None


def ay(s):
    return dbus.ByteArray(s.encode() + b"\0")


def options(args):
    global APP_ID, TITLE
    o, filters, choices, parent = {}, [], [], ""
    for a in args:
        k, _, v = a.partition("=")
        if k == "folder":
            o["current_folder"] = ay(v)
        elif k == "file":
            o["current_file"] = ay(v)
        elif k == "name":
            o["current_name"] = v
        elif k == "files":
            o["files"] = dbus.Array([ay(n) for n in v.split(",")], signature="ay")
        elif k in ("multiple", "directory", "modal"):
            o[k] = dbus.Boolean(v == "1")
        elif k == "label":
            o["accept_label"] = v
        elif k == "filter":
            name, _, globs = v.partition(":")
            filters.append(dbus.Struct((name, dbus.Array([dbus.Struct((dbus.UInt32(0), g)) for g in globs.split(",")], signature="(us)"))))
        elif k == "choice":
            cid, label, opts, initial = v.split(":")
            pairs = [dbus.Struct((x, x.upper())) for x in opts.split("/") if x]
            choices.append(dbus.Struct((cid, label, dbus.Array(pairs, signature="(ss)"), initial)))
        elif k == "parent":
            parent = v
        elif k == "app":
            APP_ID = v
        elif k == "title":
            TITLE = v
        else:
            sys.exit(f"unknown option {k}")
    if filters:
        o["filters"] = dbus.Array(filters, signature="(sa(us))")
        o["current_filter"] = filters[0]
    if choices:
        o["choices"] = dbus.Array(choices, signature="(ssa(ss)s)")
    return dbus.Dictionary(o, signature="sv"), parent


def plain(v):
    if isinstance(v, (dbus.Array, list)):
        return [plain(x) for x in v]
    if isinstance(v, (dbus.Struct, tuple)):
        return [plain(x) for x in v]
    if isinstance(v, (dbus.Dictionary, dict)):
        return {str(k): plain(x) for k, x in v.items()}
    if isinstance(v, (dbus.Boolean, bool)):
        return bool(v)
    if isinstance(v, (dbus.UInt32, dbus.Int32, int)):
        return int(v)
    return str(v)


def answer(code, results):
    out = {"code": int(code)}
    out.update(plain(results))
    print(json.dumps(out), flush=True)


def main():
    dbus.mainloop.glib.DBusGMainLoop(set_as_default=True)
    bus = dbus.SessionBus()
    mode = sys.argv[1]
    if mode == "close":
        dbus.Interface(bus.get_object(IMPL, sys.argv[2]), "org.freedesktop.impl.portal.Request").Close()
        return
    method = sys.argv[2]
    if mode == "impl":
        handle = sys.argv[3]
        o, parent = options(sys.argv[4:])
        fc = dbus.Interface(bus.get_object(IMPL, OBJ), "org.freedesktop.impl.portal.FileChooser")
        code, results = getattr(fc, method)(dbus.ObjectPath(handle), APP_ID, parent, TITLE if TITLE is not None else "Portal test " + method, o, timeout=600)
        answer(code, results)
    elif mode == "portal":
        o, parent = options(sys.argv[3:])
        token = "minicetest"
        o["handle_token"] = token
        sender = bus.get_unique_name()[1:].replace(".", "_")
        path = f"/org/freedesktop/portal/desktop/request/{sender}/{token}"
        loop = GLib.MainLoop()

        def on_response(code, results):
            answer(code, results)
            loop.quit()

        bus.add_signal_receiver(on_response, "Response", "org.freedesktop.portal.Request", "org.freedesktop.portal.Desktop", path)
        fc = dbus.Interface(bus.get_object("org.freedesktop.portal.Desktop", OBJ), "org.freedesktop.portal.FileChooser")
        got = getattr(fc, method)(parent, TITLE if TITLE is not None else "Round trip " + method, o)
        assert str(got) == path, (got, path)
        GLib.timeout_add_seconds(120, loop.quit)
        loop.run()
    else:
        sys.exit(__doc__)


if __name__ == "__main__":
    main()
