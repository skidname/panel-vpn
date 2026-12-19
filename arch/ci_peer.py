"""Disposable VLESS/Reality fixture on a separate Docker network interface.
No published ports or real profiles. Only local HTTP and UDP echo services are reachable.
"""
import json
from http.server import BaseHTTPRequestHandler, ThreadingHTTPServer
import secrets
import socket
import ssl
import subprocess
import threading
import time
import uuid

ip = socket.gethostbyname(socket.gethostname())
user = str(uuid.uuid4())
sid = secrets.token_hex(4)
pair = subprocess.check_output(["sing-box","generate","reality-keypair"], text=True)
private, public = [line.split(":")[-1].strip() for line in pair.splitlines() if ":" in line]
name = "handshake.test"
subprocess.run(["openssl", "req", "-x509", "-nodes", "-newkey", "ec",
                "-pkeyopt", "ec_paramgen_curve:prime256v1", "-subj", "/CN="+name,
                "-addext", "subjectAltName=DNS:"+name, "-keyout", "/tmp/key.pem",
                "-out", "/tmp/cert.pem", "-days", "1"], check=True)
ctx = ssl.SSLContext(ssl.PROTOCOL_TLS_SERVER)
ctx.load_cert_chain("/tmp/cert.pem", "/tmp/key.pem")
ctx.set_alpn_protocols(["h2", "http/1.1"])

profile = {"type":"vless", "tag":"tunnel", "server":ip, "server_port":9443,
           "uuid":user, "flow":"xtls-rprx-vision", "tls":{
               "enabled":True, "server_name":name, "utls":{"enabled":True,"fingerprint":"chrome"},
               "reality":{"enabled":True,"public_key":public,"short_id":sid}}}
config = {"inbounds":[{"type":"vless","listen":ip,"listen_port":9443,
           "users":[{"uuid":user,"flow":profile["flow"]}],
           "tls":{"enabled":True,"server_name":name,"reality":{"enabled":True,
           "handshake":{"server":"127.0.0.1","server_port":8443},
           "private_key":private,"short_id":[sid]}}}],
           "outbounds":[{"type":"direct","tag":"echo"}],
           "route":{"rules":[{"network":"tcp","port":8080,"action":"route","outbound":"echo",
                                "override_address":"127.0.0.1","override_port":8081},
                              {"network":"udp","port":50123,"action":"route","outbound":"echo",
                               "override_address":"127.0.0.1","override_port":50124},
                              {"action":"reject"}]}}


def udp_echo(sock, label):
    while True:
        packet, addr = sock.recvfrom(2048)
        sock.sendto(label + packet, addr)


for host, port, label in [("192.0.2.42", 50123, b"direct"), ("127.0.0.1", 50124, b"tunnel")]:
    udp = socket.socket(socket.AF_INET, socket.SOCK_DGRAM)
    udp.bind((host, port))
    threading.Thread(target=udp_echo, args=(udp, label), daemon=True).start()


class Echo(BaseHTTPRequestHandler):
    def log_message(self, *_):
        pass

    def do_GET(self):
        time.sleep(.02)
        body = b"tunnel" if self.server.server_port == 8081 else b"direct"
        if self.path == "/profile" and body == b"direct":
            body = json.dumps(profile).encode()
        self.send_response(200)
        self.send_header("Content-Length", str(len(body)))
        self.end_headers()
        if self.command != "HEAD":
            self.wfile.write(body)

    do_HEAD = do_GET


for port in (8081,8443):
    listener = ThreadingHTTPServer(("127.0.0.1",port), Echo)
    if port == 8443:
        listener.socket = ctx.wrap_socket(listener.socket, server_side=True)
    threading.Thread(target=listener.serve_forever, daemon=True).start()
with subprocess.Popen(["sing-box","run","-c","stdin"], stdin=subprocess.PIPE, text=True) as peer:
    json.dump(config, peer.stdin)
    peer.stdin.close()
    time.sleep(.4)
    assert peer.poll() is None
    ThreadingHTTPServer(("0.0.0.0",8080), Echo).serve_forever()
