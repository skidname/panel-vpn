"""Verify the production route table with real TLS ClientHello bytes on loopback.
Only the device, privileged port and upstream are replaced for makepkg check().
"""
import json
import select
import socket
import ssl
import subprocess
import sys
import time

HOST = "127.0.0.1"


def listener():
    sock = socket.socket()
    sock.bind((HOST, 0))
    sock.listen()
    sock.settimeout(4)
    return sock


def client_hello(domain):
    outgoing = ssl.MemoryBIO()
    connection = ssl.create_default_context().wrap_bio(
        ssl.MemoryBIO(), outgoing, server_hostname=domain)
    try:
        connection.do_handshake()
    except ssl.SSLWantReadError:
        pass
    hello = outgoing.read()
    assert hello[0] == 22 and len(hello) == int.from_bytes(hello[3:5], "big") + 5
    return hello


def check(domain, expected, proxy, target, tunnel):
    hello = client_hello(domain)
    with socket.create_connection(proxy, timeout=4) as client:
        addr = f"{HOST}:{target.getsockname()[1]}"
        client.sendall(f"CONNECT {addr} HTTP/1.1\r\nHost: {addr}\r\n\r\n".encode())
        reply = client.makefile("rb")
        assert b" 200 " in reply.readline()
        while reply.readline() not in (b"", b"\r\n"):
            pass
        client.sendall(hello)
        ready, _, _ = select.select([target, tunnel], [], [], 5)
        assert ready == [tunnel if expected == "vpn" else target], (domain, expected, ready)
        with ready[0].accept()[0] as peer:
            peer.settimeout(4)
            if expected == "vpn":
                assert peer.recv(1) == b"\x05"
                return
            stream = peer.makefile("rb")
            records = []
            while sum(map(len, records)) < len(hello) - 5:
                header = stream.read(5)
                assert len(header) == 5 and header[0] == 22, header
                records.append(stream.read(int.from_bytes(header[3:], "big")))
            assert b"".join(records) == hello[5:]
            assert (len(records) > 1) == (expected == "split"), (domain, expected, len(records))


def use_test_port(rules, port):
    for rule in rules:
        if rule.get("port") == 443:
            rule["port"] = port
        elif isinstance(rule.get("port"), list):
            rule["port"] = [port if n == 443 else n for n in rule["port"]]
        use_test_port(rule.get("rules", []), port)


def test(cfg, cases):
    with listener() as target, listener() as tunnel:
        with listener() as sock:
            proxy = sock.getsockname()
        cfg["inbounds"] = [{"type": "mixed", "listen": HOST, "listen_port": proxy[1], "tag": "in"}]
        for out in cfg["outbounds"]:
            if out["tag"] == "tunnel":
                out["server_port"] = tunnel.getsockname()[1]
        cfg.pop("experimental")
        cfg.pop("dns", None)
        route = cfg["route"]
        route.pop("default_domain_resolver", None)
        route.pop("auto_detect_interface")
        route["rules"] = [r for r in route["rules"] if r["action"] not in ("bypass", "hijack-dns")]
        use_test_port(route["rules"], target.getsockname()[1])
        with subprocess.Popen(["/usr/bin/sing-box", "run", "-c", "stdin"],
                              stdin=subprocess.PIPE, text=True) as p:
            try:
                json.dump(cfg, p.stdin)
                p.stdin.close()
                for _ in range(120):
                    assert p.poll() is None
                    try:
                        socket.create_connection(proxy, timeout=1).close()
                        break
                    except ConnectionRefusedError:
                        time.sleep(.025)
                for domain, expected in cases.items():
                    check(domain, expected, proxy, target, tunnel)
            finally:
                p.terminate()
                p.wait(timeout=5)


standalone, paired = json.load(sys.stdin)
test(standalone, {"www.youtube.com": "split", "discord.com": "split",
                  "notyoutube.com": "direct", "example.org": "direct"})
test(paired, {"discord.com": "split", "youtube.com": "vpn",
              "chatgpt.com": "vpn", "telegram.org": "vpn", "example.org": "vpn"})
