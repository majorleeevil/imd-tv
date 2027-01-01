#!/usr/bin/env python3
"""A pretend Xtream provider for trying the app: channels, a guide, films, series, catch-up and faults. Needs ffmpeg.

Server http://127.0.0.1:8099, username `user`, password `pass w0rd`. Everything else is made up.
Channels 901 to 905 are bad on purpose: missing, silent, cut off after 4 s, frozen after 4 s, refused.
"""
import argparse, base64, json, os, struct, subprocess, sys, tempfile, threading, time, zlib
from http.server import ThreadingHTTPServer
from urllib.parse import parse_qs, unquote, urlparse

import scores
import streams
import release, servers, tmdb

USER, PASS = "user", "pass w0rd"
FAULTS = {901: "missing", 902: "silent", 903: "cut", 904: "frozen", 905: "refused"}
CATS = ["UK: Entertainment", "UK: News", "UK: Sport", "UK: Films", "US: Entertainment", "DE: Unterhaltung", "Adults"]
NAMES = ["Morning Live", "The Long Walk Home", "News at Six", "Garden Rescue", "Quiz Night", "Late Film: The Harbour", "Weather", "World Tonight", "Football Focus", "Kitchen Table"]
args = None


def png(n, w, h):
    r, g, b = (n * 67) % 200 + 30, (n * 131) % 200 + 30, (n * 29) % 200 + 30
    rows = b"".join(b"\0" + bytes((r, g, b)) * w if (y // 12 + n) % 5 else b"\0" + b"\xff\xff\xff" * w for y in range(h))
    chunk = lambda t, d: struct.pack(">I", len(d)) + t + d + struct.pack(">I", zlib.crc32(t + d))
    return b"\x89PNG\r\n\x1a\n" + chunk(b"IHDR", struct.pack(">IIBBBBB", w, h, 8, 2, 0, 0, 0)) + chunk(b"IDAT", zlib.compress(rows)) + chunk(b"IEND", b"")


def base(): return f"http://127.0.0.1:{args.port}"
def ids(): return list(range(1, args.channels + 1)) + list(FAULTS)
def name(i): return "UK: Channel 7 SD" if i == 49 else f"UK: Bad {FAULTS[i]}" if i in FAULTS else ["UK: Channel {} HD", "UK: Channel {} FHD", "Channel {}"][i % 3].format(i)


def api(action, q):
    if not action:
        now = time.time()
        return {"user_info": {"auth": 1, "status": "Active", "max_connections": "1", "exp_date": None}, "server_info": {"timezone": "Europe/London", "timestamp_now": int(now), "time_now": time.strftime("%Y-%m-%d %H:%M:%S", time.localtime(now))}}
    cats = lambda l: [{"category_id": str(n + 1), "category_name": c, "parent_id": 0} for n, c in enumerate(l)]
    if action == "get_live_categories": return cats(CATS)
    if action == "get_live_streams":
        return [{"num": n + 1, "name": name(i), "stream_id": i, "stream_type": "live", "stream_icon": f"{base()}/img/logo/{i}.png", "epg_channel_id": f"ch{i}", "category_id": "1" if i in FAULTS else str(i % len(CATS) + 1),
                 "tv_archive": 1 if i % 2 else 0, "tv_archive_duration": 3 if i % 2 else 0} for n, i in enumerate(ids())]
    if action == "get_vod_categories": return cats(["Drama", "Comedy", "Adult films"])
    if action == "get_vod_streams":
        return [{"num": i, "name": f"Film {i}: The Harbour", "stream_id": i, "stream_icon": f"{base()}/img/poster/{i}.png", "rating": str(i % 10), "added": str(1_700_000_000 + i), "category_id": str(i % 3 + 1), "container_extension": "mp4", "year": str(1980 + i % 45)} for i in range(1, args.films + 1)]
    if action == "get_vod_info":
        return {"info": {"plot": "A boat comes back to a harbour that everyone thought was closed." + " Nobody on it will say where it has been, or who was at the wheel." * (12 if q["vod_id"][0] == "6" else 0), "genre": "Drama", "director": "A. Person", "cast": "One, Two, Three", "duration_secs": 600}, "movie_data": {"stream_id": int(q["vod_id"][0]), "name": f"Film {q['vod_id'][0]}", "container_extension": "mp4"}}
    if action == "get_series_categories": return cats(["Crime", "Children"])
    if action == "get_series":
        return [{"num": i, "name": f"Series {i}: Night Shift", "series_id": i, "cover": f"{base()}/img/poster/{i + 500}.png", "plot": "They work while others sleep.", "genre": "Crime", "rating": "7", "last_modified": "1700000000", "category_id": str(i % 2 + 1)} for i in range(1, args.films // 4 + 2)]
    if action == "get_series_info":
        i = int(q["series_id"][0])
        return {"info": {"name": f"Series {i}", "plot": "They work while others sleep.", "genre": "Crime"}, "episodes": {str(s): [{"id": str(i * 1000 + s * 100 + e), "episode_num": e, "title": f"Part {e}", "season": s, "container_extension": "mp4", "info": {"duration_secs": 600, "plot": f"What happened on night {e}."}} for e in range(1, 7)] for s in (1, 2)}}
    return []


# Channels encrypted with ClearKey: http://127.0.0.1:8099/keys/list.m3u
KID, KEY = "a1a2a3a4a5a6a7a8a9aaabacadaeafb0", "00112233445566778899aabbccddeeff"
KID2, KEY2 = "b1a2a3a4a5a6a7a8a9aaabacadaeafb0", "ff112233445566778899aabbccddeeff"
def b64(h): return base64.urlsafe_b64encode(bytes.fromhex(h)).decode().rstrip("=")
def dashed(h): return "-".join((h[:8], h[8:12], h[12:16], h[16:20], h[20:]))
LOCKED = {"Two Keys": ("clearkey", f"{KID}:{KEY},{KID2}:{KEY2}"), "Asked For": ("org.w3.clearkey", "BASE/keys/licence|X-Token=yes"), "No Keys": ("clearkey", ""), "Widevine": ("com.widevine.alpha", "https://licence.invalid/")}
def make_encrypted(folder):
    for n, src, codec, kid, key in (("v", "testsrc2=s=640x360:r=25", "libx264", KID, KEY), ("a", "sine=440", "aac", KID2, KEY2)):
        subprocess.run(["ffmpeg", "-nostdin", "-loglevel", "error", "-y", "-f", "lavfi", "-i", src, "-t", "120", "-c", codec, "-g", "50", "-encryption_scheme", "cenc-aes-ctr", "-encryption_key", key, "-encryption_kid", kid,
            "-movflags", "+frag_keyframe+empty_moov+default_base_moof+dash+global_sidx", os.path.join(folder, f"enc-{n}.mp4")], check=True)
def keys(what, headers, raw):
    if what == "list.m3u":
        l = "#EXTM3U\n"
        for i, (n, (t, k)) in enumerate(LOCKED.items()): l += f'#KODIPROP:inputstream.adaptive.license_type={t}\n#KODIPROP:inputstream.adaptive.license_key={k.replace("BASE", base())}\n#EXTINF:-1 group-title="Locked",{n}\n{base()}/keys/{i}.mpd\n'
        return l.encode(), "audio/x-mpegurl"
    if what == "licence":
        good = headers.get("X-Token") == "yes" and set(json.loads(raw)["kids"]) == {b64(KID), b64(KID2)}
        return (json.dumps({"keys": [{"kty": "oct", "kid": b64(i), "k": b64(k)} for i, k in ((KID, KEY), (KID2, KEY2))]}).encode(), "application/json") if good else None
    one = lambda t, i, kid, more: f'<AdaptationSet contentType="{t}" mimeType="{t}/mp4"><ContentProtection schemeIdUri="urn:mpeg:dash:mp4protection:2011" value="cenc" cenc:default_KID="{dashed(kid)}"/><Representation id="{i}" {more}><BaseURL>enc-{i}.mp4</BaseURL></Representation></AdaptationSet>'
    return ('<?xml version="1.0"?><MPD xmlns="urn:mpeg:dash:schema:mpd:2011" xmlns:cenc="urn:mpeg:cenc:2013" profiles="urn:mpeg:dash:profile:isoff-on-demand:2011" type="static" mediaPresentationDuration="PT120S" minBufferTime="PT2S"><Period>'
        + one("video", "v", KID, 'bandwidth="500000" codecs="avc1.64001e" width="640" height="360"') + one("audio", "a", KID2, 'bandwidth="64000" codecs="mp4a.40.2" audioSamplingRate="44100"') + "</Period></MPD>").encode(), "application/dash+xml"


def guide():
    out = ['<?xml version="1.0" encoding="UTF-8"?><tv>']
    out += [f'<channel id="ch{i}"><display-name>{name(i)}</display-name></channel>' for i in ids()]
    start = int(time.time()) // 3600 * 3600 - 24 * 3600
    stamp = lambda t: time.strftime("%Y%m%d%H%M%S +0000", time.gmtime(t))
    more = " A longer line about what happens in it, so that there is something to read." if args.channels < 5000 else ""
    for i in ids():
        t, n = start - (i % 3) * 600, i
        while t < start + args.days * 86400 + 86400:
            length = (30, 60, 45, 90)[n % 4] * 60
            rating = '<rating><value>18</value></rating>' if n % 40 == 0 else ""
            icon = f'<icon src="{base()}/img/poster/{n}.png"/>' if i % 3 == 0 else ""
            out.append(f'<programme start="{stamp(t)}" stop="{stamp(t + length)}" channel="ch{i}"><title>{NAMES[n % 10]}</title><desc>Number {n} on this channel.{more * (8 if i == 21 else 1)}</desc>{icon}{rating}</programme>')
            t, n = t + length, n + 1
    # Channel 5 has the game on now, on top of its own programme; 6 has it under another name.
    a, b = scores.names(); now = int(time.time())
    out.append(f'<programme start="{stamp(now - 5400)}" stop="{stamp(now + 5400)}" channel="ch5"><title>Live: {a} v {b}</title><desc>From the Championship.</desc></programme>')
    return "".join(out + ["</tv>"]).encode()


class Handler(streams.Handler):
    def handle(self):
        try: super().handle()
        except ConnectionError: pass

    def send(self, body, kind="application/json", code=200):
        self.send_response(code); self.send_header("Content-Type", kind); self.send_header("Content-Length", str(len(body))); self.end_headers(); self.wfile.write(body)

    def file(self, path, kind):
        """With ranges, so the player can move about in it."""
        size = os.path.getsize(path)
        a, b = 0, size - 1
        r = self.headers.get("Range")
        if r:
            x, _, y = r.removeprefix("bytes=").partition("-")
            a, b = int(x), int(y) if y else size - 1
        self.send_response(206 if r else 200); self.send_header("Content-Type", kind); self.send_header("Accept-Ranges", "bytes"); self.send_header("Content-Length", str(b - a + 1))
        if r: self.send_header("Content-Range", f"bytes {a}-{b}/{size}")
        self.end_headers()
        streams.opened(self.connection, self.path)
        try:
            with open(path, "rb") as f:
                f.seek(a); left = b - a + 1
                while left > 0 and (d := f.read(min(65536, left))): self.wfile.write(d); left -= len(d)
        except OSError: pass
        finally:
            with streams.lock: streams.clients.discard(self.connection)

    def do_POST(self): self.do_GET()
    def do_DELETE(self): self.do_GET()

    def do_GET(self):
        u = urlparse(self.path); q = parse_qs(u.query); p = [unquote(x) for x in u.path.split("/")[1:]]
        raw = self.rfile.read(int(self.headers.get("Content-Length") or 0))
        with open(os.path.join(self.server.folder, "asked.txt"), "a") as f: f.write(f"{time.strftime('%H:%M:%S')} {u.path}?{'&'.join(k for k in q)} {q.get('action', [''])[0]}\n")
        if p[0] in ("player_api.php", "xmltv.php"):
            if q.get("username") != [USER] or q.get("password") != [PASS]: return self.send(json.dumps({"user_info": {"auth": 0}}).encode())
            return self.send(json.dumps(api(q.get("action", [""])[0], q)).encode()) if p[0] == "player_api.php" else self.send(self.server.guide, "application/xml")
        if p[0] == "slow":  # http://127.0.0.1:8099/slow: the same, but every answer takes its time
            time.sleep(1); self.path = self.path.removeprefix("/slow"); return self.do_GET()
        if p[0] == "scores":  # the app's --scores: ?u= is what it would have asked
            body = scores.answer(q["u"][0], base())
            return self.send(body) if body else self.send(b"", code=404)
        r = servers.answer(self.command, unquote(u.path), q, self.headers, raw, base(), self.server.folder)
        if r:
            code, body = r
            if code == "film": return self.file(self.server.film, "video/mp4")
            if code == "text": return self.send(body.encode(), "text/plain")
            if code == "picture": return self.send(png(body, 200, 300), "image/png")
            return self.send(json.dumps(body).encode(), code=code)
        if p[0] == "keys":
            if p[1].endswith(".mp4"): return self.file(os.path.join(self.server.folder, p[1].split("/")[-1]), "video/mp4")
            r = keys(p[1], self.headers, raw)
            return self.send(*r) if r else self.send(b"", code=403)
        if p[0] == "online.srt": return self.send(servers.SRT.replace("Beside the film", "From the site").encode(), "text/plain")
        if p[0] == "web":  # the app's --web: every other address
            if (body := release.answer(u.path.removeprefix("/web/"))): return self.send(body, "application/octet-stream")
            code, body = tmdb.answer(unquote(u.path.removeprefix("/web/")), q)
            if isinstance(body, int): return self.send(png(body, 400, 120) if "logo" in u.path else png(body, 200, 200), "image/png")
            return self.send(json.dumps(body).encode(), code=code)
        if p[0] == "img":
            n = int(p[2].split(".")[0])
            return self.send(png(n, 96, 64) if p[1] == "logo" else png(n, 200, 300), "image/png")
        if p[0] in ("live", "movie", "series", "timeshift"):
            if p[1:3] != [USER, PASS]: return self.send(b"", code=403)
            n = int(p[-1].split(".")[0])
            if p[0] in ("movie", "series"): return self.file(self.server.film, "video/mp4")
            if p[0] == "timeshift": return self.file(self.server.film, "video/mp4")
            fault = FAULTS.get(n)
            if fault == "missing": return self.send_error(404)
            if fault == "refused": return self.send_error(403)
            if fault == "silent": self.path = "/dead"
            elif fault in ("cut", "frozen"): return self.bad(n, fault)
            else: self.path = f"/ch/{n}"
        return super().do_GET()

    def bad(self, n, fault):
        self.send_response(200); self.send_header("Content-Type", "video/mp2t"); self.end_headers()
        with open(os.path.join(self.server.folder, "1.ts"), "rb") as f:
            for _ in range(40):
                try: self.wfile.write(f.read(110_000))
                except OSError: return
                time.sleep(0.1)
        while fault == "frozen" and streams.alive(self.connection): time.sleep(0.2)


if __name__ == "__main__":
    a = argparse.ArgumentParser(description=__doc__, formatter_class=argparse.RawDescriptionHelpFormatter)
    a.add_argument("--port", type=int, default=8099); a.add_argument("--channels", type=int, default=60); a.add_argument("--films", type=int, default=80); a.add_argument("--days", type=int, default=2)
    a.add_argument("--folder", help="keep the clips and the list of what was asked for here")
    args = a.parse_args()
    with tempfile.TemporaryDirectory() as t:
        folder = args.folder or t
        os.makedirs(folder, exist_ok=True)
        if not os.path.exists(os.path.join(folder, "3.ts")): streams.make_clips(folder)
        if not os.path.exists(os.path.join(folder, "enc-a.mp4")): make_encrypted(folder)
        film = os.path.join(folder, "film.mp4")
        if not os.path.exists(film):
            subprocess.run(["ffmpeg", "-nostdin", "-loglevel", "error", "-y", "-f", "lavfi", "-i", "testsrc2=size=1280x720:rate=25", "-f", "lavfi", "-i", "sine=frequency=220", "-f", "lavfi", "-i", "sine=frequency=880",
                "-t", "600", "-map", "0", "-map", "1", "-map", "2", "-metadata:s:a:0", "language=eng", "-metadata:s:a:1", "language=fre", "-c:v", "libx264", "-preset", "ultrafast", "-pix_fmt", "yuv420p", "-c:a", "aac", "-movflags", "faststart", film], check=True)
        server = ThreadingHTTPServer(("127.0.0.1", args.port), Handler)
        server.daemon_threads = True
        server.folder, server.film, server.guide = folder, film, guide()
        print("Ready", flush=True)
        try: server.serve_forever()
        except KeyboardInterrupt: pass
