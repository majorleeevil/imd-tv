#!/usr/bin/env python3
"""A pretend release 9.9.9 of this app, as GitHub tells of it: for provider.py, or by itself with real packages.

release.py FOLDER [PORT]   the files of FOLDER are the release's; the app's --web is http://127.0.0.1:PORT
"""
import hashlib, json, os, sys

NAMES = ("IMD-TV-Setup.exe", "IMD-TV-x86_64.AppImage", "IMD-TV-amd64.deb", "IMD-TV-x86_64.rpm", "IMD-TV-x86_64.pkg.tar.zst", "IMD-TV-macos-arm64.zip")
REPO = "majorleeevil/imd-tv/releases"


def data(name, folder):
    if not folder: return b"the new version" * 50_000
    p = os.path.join(folder, name)
    return open(p, "rb").read() if os.path.isfile(p) else None


def answer(path, folder=None):
    """The body for {host}/{path}, or None."""
    if path.split("?")[0] == "api.github.com/repos/" + REPO:
        files = [(n, d) for n in NAMES if (d := data(n, folder)) is not None]
        return json.dumps([{"tag_name": "v99.0.0", "body": "- The TV app", "assets": []}, {"tag_name": "desktop-v9.9.9", "body": "## New\n- Updates from inside the app\n- Smoother **scrolling**", "assets": [
            {"name": n, "browser_download_url": f"https://github.com/{REPO}/download/desktop-v9.9.9/{n}", "digest": "sha256:" + hashlib.sha256(d).hexdigest()} for n, d in files]}]).encode()
    start = "github.com/" + REPO + "/download/desktop-v9.9.9/"
    return data(path[len(start):], folder) if path.startswith(start) and path[len(start):] in NAMES else None


if __name__ == "__main__":
    from http.server import BaseHTTPRequestHandler, ThreadingHTTPServer

    class Web(BaseHTTPRequestHandler):
        def do_GET(self):
            body = answer(self.path.removeprefix("/web/"), sys.argv[1])
            self.send_response(200 if body else 404); self.send_header("Content-Length", str(len(body or b""))); self.end_headers(); self.wfile.write(body or b"")

    ThreadingHTTPServer(("127.0.0.1", int(sys.argv[2]) if len(sys.argv) > 2 else 8099), Web).serve_forever()
