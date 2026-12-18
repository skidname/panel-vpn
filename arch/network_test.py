"""Run in the disposable Arch build container, never on a developer's network."""
import json
import os
import select
import socket
import struct
import subprocess
import sys
import threading
import time

CORE = os.environ.get("TEST_CORE", "/usr/lib/panel-vpn/panel-core")
mode = sys.argv[1]
assert mode in ("local", "tun")
assert (os.getuid() == 0) == (mode == "tun")


def exact(sock, length):
    data = b""
    while len(data) < length:
        chunk = sock.recv(length - len(data))
        if not chunk:
            raise ConnectionError
        data += chunk
    return data


def mock(client):
    with client:
        client.settimeout(4)
        head = exact(client, 2)
        assert head[0] == 5
        exact(client, head[1])
        client.sendall(b"\x05\x00")
        header = exact(client, 4)
        kind = header[3]
        dest = exact(client, {1:4, 4:16}.get(kind) or exact(client, 1)[0])
        port = struct.unpack("!H", exact(client,2))[0]
        if dest != socket.inet_aton("192.0.2.42") or port != 12345:
            return  # Drop all external probes, no connection to the public Internet.
        client.sendall(b"\x05\x00\x00\x01" + bytes(6))
        assert exact(client, 5) == b"panel"
        client.sendall(b"hello")


def serve(server):
    while True:
        client, _ = server.accept()
        threading.Thread(target=mock, args=(client,), daemon=True).start()


server = socket.socket()
server.bind(("127.0.0.1", 0))
server.listen()
threading.Thread(target=serve, args=(server,), daemon=True).start()
base = {"only": False, "selected": [], "custom": [], "zapret": {
    "enabled": False, "discord": True, "youtube": True, "openai": True, "telegram": True}}
data = {"out":{"type":"socks","tag":"tunnel","server":"127.0.0.1","server_port":server.getsockname()[1]}, "routes":base}
access = dict(base["zapret"], enabled=True)
if mode == "local":
    for settings in [access, dict(access, discord=False), dict(access, youtube=False)]:
        subprocess.run([CORE,"check-access"], input=json.dumps({"access":settings})+"\n",text=True,check=True)
        paired = dict(data, routes=dict(base, zapret=settings, only=True, selected=["chrome"]))
        subprocess.run([CORE,"check"], input=json.dumps(paired)+"\n",text=True,check=True)
    for selected, only in [([],False),(["chrome","telegram"],True),(["youtube"],False)]:
        check = dict(data, routes=dict(base, selected=selected, only=only))
        subprocess.run([CORE,"check"],input=json.dumps(check)+"\n",text=True,check=True)
else:
    # No subscription, no profile and no VPN upstream at all.
    assert not os.path.exists("/sys/class/net/panel0")
    with subprocess.Popen([CORE,"access"],stdin=subprocess.PIPE,stdout=subprocess.PIPE,text=True) as p:
        try:
            p.stdin.write(json.dumps({"access":access})+"\n")
            p.stdin.flush()
            assert select.select([p.stdout],[],[],16)[0]
            info = json.loads(p.stdout.readline())
            assert info.get("ready") and info["access"] and info["port"] == 0
            assert os.path.exists("/sys/class/net/panel0")
        finally:
            p.stdin.close()
            p.wait(timeout=10)
            assert p.returncode==0
    assert not os.path.exists("/sys/class/net/panel0")
    print("Standalone TUN launch and cleanup OK",flush=True)
    data["routes"]["zapret"] = access
    data["routes"]["selected"] = ["telegram"]
    assert not os.path.exists("/sys/class/net/panel0")
with subprocess.Popen([CORE, mode], stdin=subprocess.PIPE, stdout=subprocess.PIPE, text=True) as p:
    try:
        p.stdin.write(json.dumps(data)+"\n")
        p.stdin.flush()
        assert select.select([p.stdout],[],[],16)[0]
        line = p.stdout.readline()
        assert json.loads(line).get("ready"), line
        assert json.loads(line)["access"] == (mode == "tun")
        if mode == "tun":
            assert os.path.exists("/sys/class/net/panel0")
        with socket.create_connection(("127.0.0.1",10808) if mode=="local" else ("192.0.2.42",12345),timeout=5) as conn:
            if mode=="local":
                conn.sendall(b"\x05\x01\x00")
                assert exact(conn,2)==b"\x05\x00"
                conn.sendall(b"\x05\x01\x00\x01"+socket.inet_aton("192.0.2.42")+struct.pack("!H",12345))
                assert exact(conn,10)[:2]==b"\x05\x00"
            conn.sendall(b"panel")
            assert exact(conn,5)==b"hello"
        print(mode,"round trip OK",flush=True)
    finally:
        p.stdin.close()
        p.wait(timeout=10)
        assert p.returncode==0
if mode == "tun":
    assert not os.path.exists("/sys/class/net/panel0")
    print("TUN cleanup OK")
