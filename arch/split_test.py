"""Exercise split routes through a real external Reality peer, not loopback."""
import http.client
import json
import os
import select
import shutil
import socket
import struct
import sys
import tempfile
import subprocess
import time
import urllib.parse

peer = os.environ["PANEL_CI_PEER"]
core = "/usr/lib/panel-vpn/panel-core"
assert os.geteuid() == 0 and not os.path.exists("/sys/class/net/panel0")
for _ in range(40):
    try:
        conn = http.client.HTTPConnection(peer, 8080, timeout=2)
        conn.request("GET", "/profile")
        profile = json.load(conn.getresponse())
        conn.close()
        break
    except OSError:
        time.sleep(1)
else:
    raise RuntimeError("no test peer")
assert profile["server"] == peer and profile["type"] == "vless"


def get(host):
    return subprocess.check_output(["curl", "-q", "--noproxy", "*", "-fsS", "--max-time", "7",
                                    "--resolve", f"{host}:8080:192.0.2.42", f"http://{host}:8080/"])


# Simulate a native app reaching the numeric voice endpoint supplied by its
# gateway. No DNS, Host or SNI hint is available on these packets.
def voice(selected):
    program = """
import socket, struct, sys
dst = ("192.0.2.42", 50123)
for connected in (False, True):
    with socket.socket(socket.AF_INET, socket.SOCK_DGRAM) as sock:
        sock.settimeout(4)
        sock.bind(("0.0.0.0", 0))
        if connected:
            sock.connect(dst)
        for packet in [struct.pack("!HHI", 1, 70, 42) + bytes(66), b"media" * 60]:
            if connected:
                sock.send(packet)
            else:
                sock.sendto(packet, dst)
            data, addr = sock.recvfrom(2048)
            assert addr == dst and data.endswith(packet), (addr, len(data))
            print(data[:-len(packet)].decode(), flush=True)
"""
    with tempfile.TemporaryDirectory() as d:
        for name, via in [("discord", selected), ("Discord", selected), ("discord-ptb", selected),
                          ("vesktop", selected), ("other-game", False)]:
            exe = shutil.copy2(sys.executable, os.path.join(d, name))
            paths = subprocess.check_output([exe, "-c", program], text=True, timeout=18).splitlines()
            print("UDP voice", name, paths, flush=True)
            assert paths == ["tunnel" if via else "direct"] * 4, (name, via, paths)


def voice_dns():
    # The primary stays silent. The only possible successful answer is
    # from our secondary DoH endpoint through the VLESS tunnel.
    question = b"\x03weu\x07discord\x05media\0\0\1\0\1"
    with socket.socket(socket.AF_INET, socket.SOCK_DGRAM) as sock:
        sock.settimeout(5)
        start = time.monotonic()
        sock.sendto(struct.pack("!6H", 42, 256, 1, 0, 0, 0) + question, ("192.0.2.53", 53))
        answer, addr = sock.recvfrom(1024)
        assert addr == ("192.0.2.53", 53) and answer[:2] == b"\0*"
        assert answer[3] & 15 == 0 and socket.inet_aton("192.0.2.42") in answer, answer
        elapsed = time.monotonic() - start
        # The primary is allowed 1500 ms. Fail on accidental parallel queries
        # or on waiting for the silent TCP server to close the connection.
        assert 1.35 < elapsed < 5, elapsed
        print("Discord DoH fallback after timeout OK", round(elapsed, 2), flush=True)


def test(only, app, access, xray=False):
    rules = {"only":only, "selected":["openai","telegram","discord","youtube","grok",
                                     "gemini","claude","copilot"], "custom":[],
             "zapret":{"enabled":access,"discord":True,"youtube":True,"openai":True,"telegram":True}}
    if only and not access:
        rules.update(selected=["chrome", "firefox", "discord", "telegram", "openai",
                               "claude", "gemini", "youtube", "x"])
        rules["zapret"].update(discord=False, youtube=False)
    # The desktop serializes its selected IDs from a BTreeSet.
    rules["selected"].sort()
    if app:
        rules.update(selected=["/usr/bin/curl"], custom=["/usr/bin/curl"])
    data = {"out":profile,"routes":rules,"locate":True,"xray":xray}
    with subprocess.Popen([core,"tun"], stdin=subprocess.PIPE, stdout=subprocess.PIPE,
                          text=True) as p:
        try:
            p.stdin.write(json.dumps(data)+"\n")
            p.stdin.flush()
            assert select.select([p.stdout],[],[],16)[0]
            info = json.loads(p.stdout.readline())
            assert info.get("ready"), info.get("error")
            # The private test peer deliberately rejects external destinations.
            # A failed Google probe must not prevent route evaluation.
            conn = http.client.HTTPConnection("127.0.0.1",info["ctrl"],timeout=8)
            url = urllib.parse.quote("https://www.gstatic.com/generate_204",safe="")
            conn.request("GET",f"/proxies/tunnel/delay?timeout=5000&url={url}",
                         headers={"Authorization":"Bearer "+info["token"]})
            r=conn.getresponse()
            assert r.status in (503,504), r.status
            conn.close()
            for host, selected in [("chatgpt.com",True), ("www.youtube.com",not access),
                                   ("example.org",app)]:
                expected = b"tunnel" if selected == only else b"direct"
                actual = get(host)
                assert actual == expected, (host, only, app, access, actual, expected)
            if only and not access:
                voice(not app)
            if only and not app:
                # A browser can finish TCP connect well before writing Host/SNI.
                with socket.create_connection(("192.0.2.42",8080), timeout=5) as conn:
                    time.sleep(.25)
                    conn.sendall(b"GET / HTTP/1.0\r\nHost: chatgpt.com\r\n\r\n")
                    response=http.client.HTTPResponse(conn)
                    response.begin()
                    assert response.read()==b"tunnel", "late hostname used default direct route"
            if only and not app and not access:
                voice_dns()
            print(f"Reality split OK only={only} app={app} access={access} xray={xray}",flush=True)
        finally:
            p.stdin.close()
            p.wait(timeout=10)
    assert not os.path.exists("/sys/class/net/panel0")


# sing-box intentionally leaves the attached Ethernet subnet alone. Use a
# TEST-NET destination on the other side of a gateway, in this CI namespace only.
assert os.path.exists("/.dockerenv")
old = subprocess.check_output(["ip","-4","route","show","default"], text=True).strip().split()
assert old[:2] == ["default","via"]
conn = http.client.HTTPConnection(peer, 8080, timeout=3)
conn.request("GET", "/dns-cert")
cert = conn.getresponse().read()
conn.close()
assert cert.startswith(b"-----BEGIN CERTIFICATE-----")
# Disposable Docker network only. No certificates are shipped in the package.
leaf = "/etc/ssl/certs/panel-test-leaf.pem"
with open(leaf, "xb") as f:
    f.write(cert)
try:
    subprocess.run(["ip","route","replace","default","via",peer],check=True)
    assert get("chatgpt.com") == b"direct"
    test(True,False,False)
    test(False,False,False)
    test(True,False,True)
    test(True,True,False)
    test(True,False,False,True)
finally:
    os.unlink(leaf)
    subprocess.run(["ip","route","replace",*old],check=True)
