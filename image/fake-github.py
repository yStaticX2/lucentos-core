#!/usr/bin/env python3
"""Nachbau der GitHub-API für den Update-Test (privates Repo):

  Port 8000  /repos/x/y/releases/tags/test   Freigabe-JSON, nur mit richtigem Token
             /repos/x/y/releases/assets/N      → 302 auf Port 8001 (wie GitHub → S3)
  Port 8001  /dateien/NAME                     Datei; lehnt ab, wenn der Token mitkommt

  fake-github.py VERZEICHNIS TOKEN
"""
import http.server
import json
import os
import sys
import threading

DIR, TOKEN = sys.argv[1], sys.argv[2]
NAMES = ["lucentos-update.txt", "lucentos-update.efi", "lucentos-update.efi.sig"]
log = open(os.path.join(DIR, "fake-github.log"), "a", buffering=1)


class Api(http.server.BaseHTTPRequestHandler):
    def log_message(self, *a):
        pass

    def send(self, code, body=b"", headers=()):
        self.send_response(code)
        for k, v in headers:
            self.send_header(k, v)
        self.send_header("Content-Length", str(len(body)))
        self.end_headers()
        self.wfile.write(body)

    def do_GET(self):
        auth = self.headers.get("Authorization", "")
        log.write(f"api {self.path} auth={'ja' if auth else 'nein'} accept={self.headers.get('Accept')}\n")
        if auth != f"Bearer {TOKEN}":
            return self.send(404, b'{"message":"Not Found"}')
        if self.path == "/repos/x/y/releases/tags/test":
            host = self.headers.get("Host", "10.0.2.2:8000")
            assets = [{"url": f"http://{host}/repos/x/y/releases/assets/{i}", "id": i, "node_id": "x", "name": n,
                       "uploader": {"url": "http://example/users/u"}} for i, n in enumerate(NAMES)]
            body = json.dumps({"url": f"http://{host}/repos/x/y/releases/1", "tag_name": "test", "assets": assets}).encode()
            return self.send(200, body, [("Content-Type", "application/json")])
        if self.path.startswith("/repos/x/y/releases/assets/"):
            if self.headers.get("Accept") != "application/octet-stream":
                return self.send(415)
            name = NAMES[int(self.path.rsplit("/", 1)[1])]
            host = self.headers.get("Host", "10.0.2.2:8000").split(":")[0]
            return self.send(302, b"", [("Location", f"http://{host}:8001/dateien/{name}?signiert=1")])
        self.send(404)


class Files(Api):
    def do_GET(self):
        auth = self.headers.get("Authorization", "")
        log.write(f"dateien {self.path} auth={'ja' if auth else 'nein'}\n")
        if auth:
            return self.send(400, b"Token darf hier nicht ankommen")
        name = self.path.split("?")[0].rsplit("/", 1)[1]
        if name not in NAMES:
            return self.send(404)
        with open(os.path.join(DIR, name), "rb") as f:
            self.send(200, f.read())


for port, h in [(8001, Files), (8000, Api)]:
    srv = http.server.ThreadingHTTPServer(("127.0.0.1", port), h)
    threading.Thread(target=srv.serve_forever, daemon=True).start()
threading.Event().wait()
