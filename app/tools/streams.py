#!/usr/bin/env python3
"""Endless 1080p50 test channels, and how many connections are open. Needs ffmpeg.

/ch/<n>  live MPEG-TS     /dead   accepts, never answers
/stats   JSON counts      /reset  forgets the highest and the total
"""
import argparse, json, os, select, socket, subprocess, tempfile, threading, time
from http.server import BaseHTTPRequestHandler, ThreadingHTTPServer

lock = threading.Lock()
clients = set()
seen = {"max_open": 0, "total": 0, "together": []}


def alive(s):
    """A player that has left is noticed at once, not at the next write: that would look like two connections."""
    try:
        return not select.select([s], [], [], 0)[0] or s.recv(1, socket.MSG_PEEK) != b""
    except (OSError, ValueError):
        return False


def open_now():
    return sum(alive(s) for s in clients)


def opened(connection, path):
    """Counts a stream, and keeps the address of one opened while another was open."""
    with lock:
        clients.add(connection)
        seen["total"] += 1
        n = open_now()
        seen["max_open"] = max(seen["max_open"], n)
        if n > 1:
            seen["together"].append(time.strftime("%H:%M:%S ") + path)


def make_clips(folder):
    """Four clips, each with its own colours, made at the same time."""
    jobs = [subprocess.Popen(["ffmpeg", "-nostdin", "-loglevel", "error", "-y",
        "-f", "lavfi", "-i", f"testsrc2=size=1920x1080:rate=50,hue=h={90 * n}", "-f", "lavfi", "-i", f"sine=frequency={300 + 150 * n}",
        "-t", "20", "-c:v", "libx264", "-preset", "veryfast", "-pix_fmt", "yuv420p", "-b:v", "8M", "-g", "50", "-c:a", "aac",
        "-f", "mpegts", os.path.join(folder, f"{n}.ts")]) for n in range(4)]
    if any(j.wait() for j in jobs):
        raise SystemExit("ffmpeg could not make the test clips")


class Handler(BaseHTTPRequestHandler):
    def log_message(self, *a):
        pass

    def reply(self, body):
        self.send_response(200)
        self.send_header("Content-Length", str(len(body)))
        self.end_headers()
        self.wfile.write(body)

    def do_GET(self):
        if self.path == "/stats":
            with lock:
                body = {"open": open_now(), **seen}
            return self.reply(json.dumps(body).encode())
        if self.path == "/reset":
            with lock:
                seen.update(max_open=open_now(), total=0, together=[])
            return self.reply(b"ok")
        if self.path == "/dead":
            while alive(self.connection):
                time.sleep(0.2)
            return
        if not self.path.startswith("/ch/") or not self.path[4:].isdigit():
            return self.send_error(404)
        opened(self.connection, self.path)
        clip = os.path.join(self.server.folder, f"{int(self.path[4:]) % 4}.ts")
        source = subprocess.Popen(["ffmpeg", "-nostdin", "-loglevel", "quiet", "-re", "-stream_loop", "-1", "-i", clip,
                                   "-c", "copy", "-f", "mpegts", "-"], stdout=subprocess.PIPE)
        try:
            self.send_response(200)
            self.send_header("Content-Type", "video/mp2t")
            self.end_headers()
            while data := source.stdout.read1(65536):
                self.wfile.write(data)
        except OSError:
            pass  # the player left
        finally:
            source.kill()
            source.wait()
            with lock:
                clients.discard(self.connection)


if __name__ == "__main__":
    args = argparse.ArgumentParser(description=__doc__, formatter_class=argparse.RawDescriptionHelpFormatter)
    args.add_argument("--host", default="127.0.0.1", help="0.0.0.0 to let other computers on the network play them")
    args.add_argument("--port", type=int, default=8099)
    args = args.parse_args()
    with tempfile.TemporaryDirectory() as folder:
        make_clips(folder)
        server = ThreadingHTTPServer((args.host, args.port), Handler)
        server.daemon_threads = True
        server.folder = folder
        print(f"Ready on port {args.port}", flush=True)
        try:
            server.serve_forever()
        except KeyboardInterrupt:
            pass
