"""Minimaler Client für den Agent-Socket: fragt die übergebenen Methoden ab
und gibt die Antworten gekürzt aus. Aufruf: python3 client.py update_check firewall_status ..."""
import json
import socket
import struct
import sys

PARAMS = {"update_check": {"refresh_metadata": True}, "list_units": {"scope": {"kind": "system"}, "kinds": ["service"]}}


def call(i, method):
    s = socket.socket(socket.AF_UNIX)
    s.connect("/tmp/a.sock")
    req = {"method": method}
    if method in PARAMS:
        req["params"] = PARAMS[method]
    body = json.dumps({"id": i, "protocol_version": 1, "request": req}).encode()
    s.sendall(struct.pack(">I", len(body)) + body)
    head = b""
    while len(head) < 4:
        head += s.recv(4 - len(head))
    n = struct.unpack(">I", head)[0]
    data = b""
    while len(data) < n:
        data += s.recv(n - len(data))
    return json.loads(data)["outcome"]


for i, m in enumerate(sys.argv[1:] or ["host_info"], 1):
    o = call(i, m)
    print(f"{m}: {o['status']}: {json.dumps(o['body'], ensure_ascii=False)[:600]}")
