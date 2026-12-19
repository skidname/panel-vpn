"""Verify the installed launcher uses only the chosen profile's local HTTP proxy."""
import os
import runpy
import socket
import subprocess
import threading
from unittest.mock import patch

trace = runpy.run_path("/usr/bin/panel-vpn")["exit_country"]
assert trace(0) == trace("10808") == trace(65536) == b""
with socket.socket() as proxy:
    proxy.bind(("127.0.0.1",0))
    proxy.listen()
    proxy.settimeout(8)
    requests=[]
    def inspect():
        with proxy.accept()[0] as client:
            client.settimeout(3)
            requests.append(client.recv(2048).splitlines()[0])
            client.sendall(b"HTTP/1.1 403 Forbidden\r\nConnection: close\r\n\r\n")
    task=threading.Thread(target=inspect)
    task.start()
    os.environ["NO_PROXY"]="*"
    assert trace(proxy.getsockname()[1])==b""
    task.join()
    assert requests == [b"CONNECT www.cloudflare.com:443 HTTP/1.1"], requests
with patch("subprocess.run") as run:
    run.return_value=subprocess.CompletedProcess([],0,b"ip=192.0.2.1\nloc=DE\n")
    assert trace(10808)==b"loc=DE"
    run.return_value=subprocess.CompletedProcess([],60,b"loc=NL\n")
    assert trace(10808)==b""
print("Exit trace uses explicit proxy and keeps only country OK")

# Same-URL redirect with a secure session cookie, like a subscription host.
from http.server import BaseHTTPRequestHandler, ThreadingHTTPServer
import json
import ssl
import tempfile
import sys
import base64


class Subscription(BaseHTTPRequestHandler):
    def log_message(self, *_):
        pass

    def do_GET(self):
        body=b""
        print("Fixture received",self.path, "has cookie:", "Cookie" in self.headers,flush=True)
        if self.path.startswith("/desktop") and self.headers.get("Cookie") == "session=fixture":
            self.send_response(200)
            self.send_header("Content-Type","text/html; charset=utf-8")
            body=base64.b64encode("\n".join(
                f"vless://00000000-0000-4000-8000-{i:012d}@192.0.2.{i}:443?type=tcp&security=tls#Test-{i:02d}"
                for i in range(1,24)).encode())
        elif self.path == "/downgrade":
            self.send_response(307)
            self.send_header("Location","http://127.0.0.1:1/")
        elif self.headers.get("Cookie") != "session=fixture":
            self.send_response(307)
            self.send_header("Location",self.path)
            self.send_header("Set-Cookie","session=fixture; Secure; HttpOnly; Path=/")
        else:
            self.send_response(200)
            body=b"vless://test@192.0.2.1:443"
        self.send_header("Content-Length", str(len(body)))
        self.end_headers()
        self.wfile.write(body)


with tempfile.TemporaryDirectory() as d:
    key, cert = d+"/key", d+"/cert"
    subprocess.run(["openssl","req","-newkey","ec","-pkeyopt","ec_paramgen_curve:prime256v1",
                    "-nodes","-x509","-subj","/CN=localhost","-addext","subjectAltName=IP:127.0.0.1",
                    "-days","1","-keyout",key,"-out",cert],check=True)
    ctx=ssl.SSLContext(ssl.PROTOCOL_TLS_SERVER)
    ctx.load_cert_chain(cert,key)
    with ThreadingHTTPServer(("127.0.0.1",0),Subscription) as httpd:
        httpd.socket=ctx.wrap_socket(httpd.socket,server_side=True)
        threading.Thread(target=httpd.serve_forever,daemon=True).start()
        for path in ["subscription","downgrade"]:
            url=f"https://127.0.0.1:{httpd.server_port}/{path}"
            p=subprocess.run(["/usr/lib/panel-vpn/panel-core","fetch"],capture_output=True,
                             text=True,input=json.dumps({"url":url})+"\n",timeout=10,
                             env=dict(os.environ,CURL_CA_BUNDLE=cert))
            if path=="subscription":
                if p.returncode:
                    subprocess.run(["/usr/bin/curl","-q","--cacert",cert,"--location","--cookie","/dev/null",
                                    "--proto","=https","--max-redirs","4","--max-time","5",url])
                assert p.returncode==0 and json.loads(p.stdout).startswith("vless://"),(p.returncode,p.stdout,p.stderr)
            else:
                assert p.returncode!=0
        if "--desktop" in sys.argv:
            link=f"https://127.0.0.1:{httpd.server_port}/desktop/0123456789abcdef"
            subprocess.run(["bash","arch/gui_test.sh"],check=True,
                           env=dict(os.environ,CURL_CA_BUNDLE=cert,PANEL_TEST_URL=link))
        httpd.shutdown()
print("HTTPS subscription cookie redirect and downgrade rejection OK")
