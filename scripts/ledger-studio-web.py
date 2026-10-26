#!/usr/bin/env python3
"""Serve the built SPA and its real, secret-free E2E runtime configuration.

Loopback only. Application API traffic goes directly to the separately running
core; this server does not intercept or fabricate any application API response.
"""
import argparse
import functools
import json
from http.server import SimpleHTTPRequestHandler, ThreadingHTTPServer
from pathlib import Path
from urllib.parse import urlsplit

parser = argparse.ArgumentParser(description=__doc__)
parser.add_argument("--directory", type=Path, default=Path("apps/web/dist"))
parser.add_argument("--port", type=int, default=3000)
parser.add_argument("--api-url", default="http://127.0.0.1:8000")
parser.add_argument("--auth-issuer-url", default="")
parser.add_argument("--auth-client-id", default="synthetic-ledger-web")
parser.add_argument("--auth-audience", default="ledger-studio-test")
args = parser.parse_args()
origin = urlsplit(args.api_url)
if origin.scheme != "http" or origin.hostname not in ("127.0.0.1", "localhost", "::1"):
    parser.error("the synthetic core must use an HTTP loopback origin")
if origin.username or origin.password or origin.query or origin.fragment or origin.path not in ("", "/"):
    parser.error("supply a bare loopback API origin")
if args.auth_issuer_url:
    issuer = urlsplit(args.auth_issuer_url)
    if (issuer.scheme != "http" or issuer.hostname not in ("127.0.0.1", "localhost", "::1")
            or issuer.username or issuer.password or issuer.query or issuer.fragment
            or issuer.path not in ("", "/")):
        parser.error("the synthetic issuer must use a bare HTTP loopback origin")
directory = args.directory.resolve()
if not (directory / "index.html").is_file():
    parser.error("build the SPA before starting this server")
runtime = json.dumps({
    "apiBaseUrl": args.api_url.rstrip("/"), "local": False, "desktop": False,
    "authIssuerUrl": args.auth_issuer_url.rstrip("/"),
    "authClientId": args.auth_client_id if args.auth_issuer_url else "",
    "authAudience": args.auth_audience if args.auth_issuer_url else "",
}).encode()


class Handler(SimpleHTTPRequestHandler):
    def log_message(self, *_args):
        pass

    def config(self, body=True):
        self.send_response(200)
        self.send_header("Content-Type", "application/json")
        self.send_header("Cache-Control", "no-store")
        self.send_header("Content-Length", str(len(runtime)))
        self.end_headers()
        if body:
            self.wfile.write(runtime)

    def do_GET(self):
        if urlsplit(self.path).path == "/runtime-config.json":
            self.config()
            return
        if "text/html" in self.headers.get("Accept", "") and not Path(self.translate_path(self.path)).is_file():
            self.path = "/index.html"
        super().do_GET()

    def do_HEAD(self):
        if urlsplit(self.path).path == "/runtime-config.json":
            self.config(body=False)
        else:
            super().do_HEAD()


print("Built LedgerMind SPA on loopback port " + str(args.port), flush=True)
ThreadingHTTPServer(("127.0.0.1", args.port), functools.partial(Handler, directory=str(directory))).serve_forever()
