"""A fake org.freedesktop.secrets service for the bench, on the private session bus the bench starts.

The client keeps the Matrix access token and the key of its sqlite stores in the OS keyring (the
`keyring` crate, whose Linux store speaks the Secret Service protocol with the "dh-ietf1024-sha256-
aes128-cbc-pkcs7" session). Without a service the client logs "no secret store" and runs its Matrix
session on in-memory stores, so the sqlite store, its caches and the extra threads would never be
exercised by a bench. This is the smallest service the unmodified client accepts: one unlocked
collection ("default"), items in memory, no prompts. It never touches the owner's bus or keyring:
the bench passes it the address of the bus IT started.

    secrets.py <bus address>        prints "ready" on stdout once the name is owned; runs until killed

Gio (PyGObject) carries the bus; the one primitive Python lacks, AES-128-CBC, is `openssl enc`.
"""
from __future__ import annotations

import hashlib
import hmac
import os
import subprocess
import sys
import time

import gi

gi.require_version("Gio", "2.0")
from gi.repository import Gio, GLib  # noqa: E402

# The second Oakley group (RFC 2409), the one the Secret Service specification names.
DH_PRIME = int(
    "FFFFFFFFFFFFFFFFC90FDAA22168C234C4C6628B80DC1CD129024E088A67CC74020BBEA63B139B22514A08798E3404DD"
    "EF9519B3CD3A431B302B0A6DF25F14374FE1356D6D51C245E485B576625E7EC6F44C42E9A637ED6B0BFF5CB6F406B7ED"
    "EE386BFB5A899FA5AE9F24117C4B1FE649286651ECE65381FFFFFFFFFFFFFFFF", 16)
BUS_NAME = "org.freedesktop.secrets"
ROOT = "/org/freedesktop/secrets"
COLLECTION = f"{ROOT}/collection/default"

XML = """
<node>
 <interface name="org.freedesktop.Secret.Service">
  <method name="OpenSession"><arg direction="in" type="s" name="algorithm"/><arg direction="in" type="v" name="input"/>
   <arg direction="out" type="v" name="output"/><arg direction="out" type="o" name="result"/></method>
  <method name="CreateCollection"><arg direction="in" type="a{sv}" name="properties"/><arg direction="in" type="s" name="alias"/>
   <arg direction="out" type="o" name="collection"/><arg direction="out" type="o" name="prompt"/></method>
  <method name="SearchItems"><arg direction="in" type="a{ss}" name="attributes"/>
   <arg direction="out" type="ao" name="unlocked"/><arg direction="out" type="ao" name="locked"/></method>
  <method name="Unlock"><arg direction="in" type="ao" name="objects"/>
   <arg direction="out" type="ao" name="unlocked"/><arg direction="out" type="o" name="prompt"/></method>
  <method name="Lock"><arg direction="in" type="ao" name="objects"/>
   <arg direction="out" type="ao" name="locked"/><arg direction="out" type="o" name="prompt"/></method>
  <method name="GetSecrets"><arg direction="in" type="ao" name="items"/><arg direction="in" type="o" name="session"/>
   <arg direction="out" type="a{o(oayays)}" name="secrets"/></method>
  <method name="ReadAlias"><arg direction="in" type="s" name="name"/><arg direction="out" type="o" name="collection"/></method>
  <method name="SetAlias"><arg direction="in" type="s" name="name"/><arg direction="in" type="o" name="collection"/></method>
  <property name="Collections" type="ao" access="read"/>
 </interface>
</node>"""
COLLECTION_XML = """
<node>
 <interface name="org.freedesktop.Secret.Collection">
  <method name="Delete"><arg direction="out" type="o" name="prompt"/></method>
  <method name="SearchItems"><arg direction="in" type="a{ss}" name="attributes"/><arg direction="out" type="ao" name="results"/></method>
  <method name="CreateItem"><arg direction="in" type="a{sv}" name="properties"/><arg direction="in" type="(oayays)" name="secret"/>
   <arg direction="in" type="b" name="replace"/><arg direction="out" type="o" name="item"/><arg direction="out" type="o" name="prompt"/></method>
  <property name="Items" type="ao" access="read"/>
  <property name="Label" type="s" access="readwrite"/>
  <property name="Locked" type="b" access="read"/>
  <property name="Created" type="t" access="read"/>
  <property name="Modified" type="t" access="read"/>
 </interface>
</node>"""
ITEM_XML = """
<node>
 <interface name="org.freedesktop.Secret.Item">
  <method name="Delete"><arg direction="out" type="o" name="prompt"/></method>
  <method name="GetSecret"><arg direction="in" type="o" name="session"/><arg direction="out" type="(oayays)" name="secret"/></method>
  <method name="SetSecret"><arg direction="in" type="(oayays)" name="secret"/></method>
  <property name="Locked" type="b" access="read"/>
  <property name="Attributes" type="a{ss}" access="readwrite"/>
  <property name="Label" type="s" access="readwrite"/>
  <property name="Created" type="t" access="read"/>
  <property name="Modified" type="t" access="read"/>
 </interface>
</node>"""
SESSION_XML = """
<node><interface name="org.freedesktop.Secret.Session"><method name="Close"/></interface></node>"""


def hkdf16(ikm: bytes) -> bytes:
    """HKDF-SHA256, no salt, empty info, 16 bytes: the AES key of a session."""
    prk = hmac.new(b"\0" * 32, ikm, hashlib.sha256).digest()
    return hmac.new(prk, b"\x01", hashlib.sha256).digest()[:16]


def aes_cbc(data: bytes, key: bytes, iv: bytes, decrypt: bool) -> bytes:
    cmd = ["openssl", "enc", "-aes-128-cbc", "-K", key.hex(), "-iv", iv.hex()] + (["-d"] if decrypt else [])
    return subprocess.run(cmd, input=data, capture_output=True, check=True).stdout


class Item:
    def __init__(self, path: str, label: str, attributes: dict[str, str], secret: bytes, content_type: str):
        self.path, self.label, self.attributes = path, label, attributes
        self.secret, self.content_type = secret, content_type
        self.created = self.modified = int(time.time())


class Service:
    def __init__(self, conn: Gio.DBusConnection):
        self.conn = conn
        self.items: dict[str, Item] = {}
        self.sessions: dict[str, bytes | None] = {}
        self.next_id = 0
        self.label = "Default"
        self.created = int(time.time())
        self.node = {n: Gio.DBusNodeInfo.new_for_xml(x).interfaces[0]
                     for n, x in (("service", XML), ("collection", COLLECTION_XML), ("item", ITEM_XML), ("session", SESSION_XML))}

    def register(self) -> None:
        self.conn.register_object(ROOT, self.node["service"], self.on_call, self.on_get, None)
        self.conn.register_object(COLLECTION, self.node["collection"], self.on_call, self.on_get, self.on_set)

    def fresh(self) -> int:
        self.next_id += 1
        return self.next_id

    # --- encryption
    def pack(self, session: str, secret: bytes, content_type: str) -> GLib.Variant:
        key = self.sessions.get(session)
        if key is None:
            return GLib.Variant("(oayays)", (session, b"", secret, content_type))
        iv = os.urandom(16)
        return GLib.Variant("(oayays)", (session, iv, aes_cbc(secret, key, iv, False), content_type))

    def unpack(self, secret) -> tuple[bytes, str]:
        session, params, value, content_type = secret
        key = self.sessions.get(session)
        return (bytes(value) if key is None else aes_cbc(bytes(value), key, bytes(params), True)), content_type

    # --- objects
    def find(self, attrs: dict[str, str]) -> list[str]:
        return [p for p, i in self.items.items() if all(i.attributes.get(k) == v for k, v in attrs.items())]

    def on_get(self, conn, sender, path, iface, name):  # noqa: ANN001
        if path == ROOT:
            return GLib.Variant("ao", [COLLECTION])
        if path == COLLECTION:
            return {"Items": GLib.Variant("ao", list(self.items)), "Label": GLib.Variant("s", self.label),
                    "Locked": GLib.Variant("b", False), "Created": GLib.Variant("t", self.created),
                    "Modified": GLib.Variant("t", self.created)}[name]
        i = self.items[path]
        return {"Locked": GLib.Variant("b", False), "Attributes": GLib.Variant("a{ss}", i.attributes),
                "Label": GLib.Variant("s", i.label), "Created": GLib.Variant("t", i.created),
                "Modified": GLib.Variant("t", i.modified)}[name]

    def on_set(self, conn, sender, path, iface, name, value):  # noqa: ANN001
        if path == COLLECTION:
            self.label = value.get_string()
            return True
        i = self.items[path]
        if name == "Label":
            i.label = value.get_string()
        elif name == "Attributes":
            i.attributes = dict(value.unpack())
        return True

    def add_item(self, label: str, attrs: dict[str, str], secret: bytes, content_type: str, replace: bool) -> str:
        if replace:
            for p in self.find(attrs):
                if self.items[p].attributes == attrs:
                    i = self.items[p]
                    i.label, i.secret, i.content_type, i.modified = label, secret, content_type, int(time.time())
                    return p
        path = f"{COLLECTION}/{self.fresh()}"
        self.items[path] = Item(path, label, attrs, secret, content_type)
        self.conn.register_object(path, self.node["item"], self.on_call, self.on_get, self.on_set)
        return path

    def on_call(self, conn, sender, path, iface, method, params, inv):  # noqa: ANN001
        try:
            inv.return_value(self.call(path, iface, method, params, inv))
        except Exception as e:  # noqa: BLE001
            print(f"secrets: {iface}.{method} failed: {e!r}", file=sys.stderr, flush=True)
            inv.return_dbus_error("org.freedesktop.DBus.Error.Failed", str(e))

    def call(self, path: str, iface: str, method: str, params: GLib.Variant, inv):  # noqa: ANN001
        a = params.unpack()
        if iface.endswith("Service"):
            if method == "OpenSession":
                algorithm, inp = a
                sid = f"{ROOT}/session/s{self.fresh()}"
                if algorithm == "plain":
                    self.sessions[sid] = None
                    out = GLib.Variant("v", GLib.Variant("s", ""))
                else:
                    priv = int.from_bytes(os.urandom(128), "big")
                    shared = pow(int.from_bytes(bytes(inp), "big"), priv, DH_PRIME).to_bytes(128, "big")
                    self.sessions[sid] = hkdf16(shared)
                    out = GLib.Variant("v", GLib.Variant("ay", pow(2, priv, DH_PRIME).to_bytes(128, "big")))
                self.conn.register_object(sid, self.node["session"], self.on_call, None, None)
                return GLib.Variant("(vo)", (out.get_variant(), sid))
            if method == "SearchItems":
                return GLib.Variant("(aoao)", (self.find(a[0]), []))
            if method in ("Unlock", "Lock"):
                return GLib.Variant("(aoo)", (list(a[0]) if method == "Unlock" else [], "/"))
            if method == "ReadAlias":
                return GLib.Variant("(o)", (COLLECTION if a[0] == "default" else "/",))
            if method == "SetAlias":
                return None
            if method == "CreateCollection":
                return GLib.Variant("(oo)", (COLLECTION, "/"))
            if method == "GetSecrets":
                session = a[1]
                return GLib.Variant("(a{o(oayays)})", ({p: self.pack(session, self.items[p].secret, self.items[p].content_type).unpack()
                                                        for p in a[0] if p in self.items},))
        if iface.endswith("Collection"):
            if method == "SearchItems":
                return GLib.Variant("(ao)", (self.find(a[0]),))
            if method == "CreateItem":
                props, secret, replace = a
                label = props.get("org.freedesktop.Secret.Item.Label", "")
                attrs = dict(props.get("org.freedesktop.Secret.Item.Attributes", {}))
                value, ctype = self.unpack(secret)
                return GLib.Variant("(oo)", (self.add_item(label, attrs, value, ctype, replace), "/"))
            if method == "Delete":
                return GLib.Variant("(o)", ("/",))
        if iface.endswith("Item"):
            i = self.items[path]
            if method == "GetSecret":
                return GLib.Variant("((oayays))", (self.pack(a[0], i.secret, i.content_type).unpack(),))
            if method == "SetSecret":
                i.secret, i.content_type = self.unpack(a[0])
                i.modified = int(time.time())
                return None
            if method == "Delete":
                del self.items[path]
                return GLib.Variant("(o)", ("/",))
        if iface.endswith("Session"):
            self.sessions.pop(path, None)
            return None
        raise ValueError(f"unhandled {iface}.{method}")


def main() -> int:
    if len(sys.argv) != 2:
        print(__doc__, file=sys.stderr)
        return 2
    conn = Gio.DBusConnection.new_for_address_sync(
        sys.argv[1], Gio.DBusConnectionFlags.AUTHENTICATION_CLIENT | Gio.DBusConnectionFlags.MESSAGE_BUS_CONNECTION, None, None)
    svc = Service(conn)
    svc.register()
    Gio.bus_own_name_on_connection(conn, BUS_NAME, Gio.BusNameOwnerFlags.NONE,
                                   lambda *_: print("ready", flush=True), lambda *_: sys.exit(1))
    GLib.MainLoop().run()
    return 0


if __name__ == "__main__":
    raise SystemExit(main())
