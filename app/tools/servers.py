"""Pretend media servers for the provider: Plex (/plex), Jellyfin (/jf), Emby (/emby) and Stremio with two add-ons (/addon).
Codes are taken the second time the app asks. What the app tells them is kept in told.txt."""
import json, os, time, trakt

SRT = "\n\n".join(f"{i + 1}\n00:0{i // 6}:{i % 6}0,000 --> 00:0{i // 6}:{i % 6}9,900\nBeside the film, line {i + 1}" for i in range(60)) + "\n"
asked = {}


def twice(what): asked[what] = asked.get(what, 0) + 1; return asked[what] % 2 == 0
def film(i, n): return f"{n} Film {i}"


def plex(p, q, h):
    if h.get("X-Plex-Token") != "srv" and q.get("X-Plex-Token") != ["srv"]: return 401, None
    m = lambda i: {"ratingKey": f"m{i}", "type": "movie", "title": film(i, "Plex"), "year": 2000 + i, "audienceRating": 7.0 + i / 10, "addedAt": 1700000000 + i, "duration": 600000, "thumb": f"/t/{i}", "art": f"/a/{i}", "summary": f"What happens in {film(i, 'Plex')}.",
                   "Genre": [{"tag": "Drama"}], "Role": [{"tag": "Pat Lane"}], "Media": [{"height": 720, "Part": [{"key": f"/library/parts/{i}/film.mp4", "Stream": [{"streamType": 3, "key": f"/library/streams/{i}", "codec": "srt", "languageCode": "eng", "displayTitle": "English (SRT External)"}]}]}]}
    e = lambda i: {"ratingKey": f"e{i}", "type": "episode", "grandparentRatingKey": "s1", "title": f"Part {i}", "parentIndex": (i + 1) // 2, "index": (i + 1) % 2 + 1, "duration": 600000, "thumb": f"/t/{i + 20}", "Media": [{"Part": [{"key": f"/library/parts/{i}/film.mp4"}]}],
                   **({"Marker": [{"type": "intro", "startTimeOffset": 2000, "endTimeOffset": 300000}]} if i == 1 else {})}
    s = {"ratingKey": "s1", "title": "Plex Show", "year": 2015, "audienceRating": 8.1, "addedAt": 1700000100, "thumb": "/t/9", "art": "/a/9", "summary": "A show on Plex."}
    of = lambda l: (200, {"MediaContainer": {"totalSize": len(l), "Metadata": l}})
    if p == "/identity": return 200, {}
    if p == "/library/sections": return 200, {"MediaContainer": {"Directory": [{"key": "1", "type": "movie", "title": "Films"}, {"key": "2", "type": "movie", "title": "Adult"}, {"key": "3", "type": "show", "title": "Shows"}, {"key": "4", "type": "artist", "title": "Music"}]}}
    if p == "/library/sections/1/all": return of([m(i) for i in range(1, 6)])
    if p == "/library/sections/2/all": return of([m(9)])
    if p == "/library/sections/3/all": return of([s])
    if p == "/library/onDeck": return of([{**m(2), "viewOffset": 240000, "lastViewedAt": int(time.time()) - 60}])
    if p == "/library/metadata/s1": return of([s])
    if p == "/library/metadata/s1/allLeaves": return of([e(i) for i in range(1, 5)])
    if p.startswith("/library/metadata/m"): return of([m(int(p[19:]))])
    if p.startswith("/library/metadata/e"): return of([e(int(p[19:]))])
    if p.startswith("/library/parts/"): return "film", None
    if p.startswith("/library/streams/"): return "text", SRT
    if p.startswith("/photo/"): return "picture", int("".join(c for c in q["url"][0] if c.isdigit()))
    return (200, {}) if p.startswith("/:/") else (404, None)


def jellyfin(p, q, h, body, post, emby):
    n = "Emby" if emby else "Jelly"
    u = "/Users/uid"
    if p == "/System/Info/Public": return 200, {"ServerName": f"{n} House"}
    if p == "/QuickConnect/Enabled": return 200, True
    if p == "/QuickConnect/Initiate": return 200, {"Code": "482913", "Secret": "sec"}
    if p == "/QuickConnect/Connect": return 200, {"Authenticated": twice("jf")}
    if p == "/Users/AuthenticateWithQuickConnect": return 200, {"AccessToken": "tok", "User": {"Id": "uid"}}
    if p == "/Users/AuthenticateByName": return (200, {"AccessToken": "tok", "User": {"Id": "uid"}}) if body.get("Pw") == "good" else (401, None)
    if "/Images/" in p: return "picture", int("".join(c for c in p.split("/")[2] if c.isdigit()) or 7)
    if q.get("api_key") != ["tok"] and h.get("X-Emby-Token") != "tok" and 'Token="tok"' not in h.get("Authorization", ""): return 401, None
    m = lambda i: {"Id": f"m{i}", "Type": "Movie", "Name": film(i, n), "ProductionYear": 1990 + i, "CommunityRating": 6 + i / 10, "DateCreated": "2025-01-0%dT10:00:00Z" % i, "ImageTags": {"Primary": "x"}, "BackdropImageTags": ["b"], "Overview": f"About {film(i, n)}.", "Genres": ["Comedy"], "RunTimeTicks": 6000000000, "Height": 720}
    s = {"Id": "s1", "Name": f"{n} Show", "ProductionYear": 2012, "ImageTags": {"Primary": "x"}, "Overview": f"A show on {n}."}
    if p == u + "/Views": return 200, {"Items": [{"Id": "mv", "Name": f"{n} Films", "CollectionType": "movies"}, {"Id": "tv", "Name": f"{n} Shows", "CollectionType": "tvshows"}]}
    if p == u + "/Items/Resume": return 200, {"Items": []}
    if p == u + "/Items": l = [m(i) for i in range(1, 4)] if q["ParentId"] == ["mv"] else [s]; return 200, {"TotalRecordCount": len(l), "Items": [] if q.get("Limit") == ["0"] else l}
    if p == u + "/Items/s1": return 200, s
    if p == "/Shows/s1/Episodes": return 200, {"Items": [{"Id": f"e{i}", "Name": f"Hour {i}", "ParentIndexNumber": 1, "IndexNumber": i, "RunTimeTicks": 6000000000, "ImageTags": {"Primary": "x"}} for i in (1, 2)]}
    if p.startswith("/MediaSegments/"): return 200, {"Items": []}
    if p.startswith(u + "/Items/m"): return 200, m(int(p[-1]))
    if p.startswith(u + "/Items/e"): return 200, {"Id": p[-2:], "Chapters": []}
    if p.startswith("/Videos/"): return "film", None
    return (200, {}) if post or p.startswith(u + "/PlayedItems") else (404, None)


def stremio(p, q, body, base):
    metas = {"id": "cine", "name": "Titles", "types": ["movie", "series"], "idPrefixes": ["tt"], "resources": ["catalog", "meta"], "catalogs": [{"type": "movie", "id": "top", "name": "Popular"}, {"type": "series", "id": "top", "name": "Popular"}]}
    links = {"id": "links", "name": "Links", "types": ["movie", "series"], "resources": ["stream"], "catalogs": []}
    item = lambda i: {"id": f"tt{i}", "type": "movie", "name": film(i, "Stremio"), "releaseInfo": "2020", "imdbRating": "7.1", "poster": f"{base}/img/poster/{i}.png", "description": f"About {film(i, 'Stremio')}."}
    show = {"id": "tt50", "type": "series", "name": "Stremio Show", "releaseInfo": "2018", "poster": f"{base}/img/poster/50.png", "videos": [{"id": f"tt50:1:{i}", "name": f"Piece {i}", "season": 1, "episode": i} for i in (1, 2)]}
    if p == "link.stremio.com/api/v2/create": return 200, {"result": {"code": "GQ7X", "link": "https://link.stremio.com/?code=GQ7X"}}
    if p == "link.stremio.com/api/v2/read": return 200, {"result": {"authKey": "KEY"}} if twice("stremio") else {"error": {"message": "Invalid or expired token"}}
    if p == "api.strem.io/api/login": return 200, {"result": {"authKey": "KEY"}} if body.get("password") == "good" else {"error": {"code": 3, "message": "Wrong passphrase"}}
    if p == "api.strem.io/api/addonCollectionGet": return 200, {"result": {"addons": [{"transportUrl": f"{base}/addon/cine/manifest.json", "manifest": metas}, {"transportUrl": f"{base}/addon/links/manifest.json", "manifest": links}]}}
    if p.startswith("api.strem.io/api/datastore"): return 200, {"result": []}
    if p == "/cine/manifest.json" or p.startswith("v3-cinemeta"): return 200, metas
    if p == "/links/manifest.json": return 200, links
    if p == "/cine/catalog/movie/top.json": return 200, {"metas": [item(i) for i in range(1, 5)]}
    if p == "/cine/catalog/series/top.json": return 200, {"metas": [show]}
    if p == "/cine/meta/series/tt50.json": return 200, {"meta": show}
    if p.startswith("/cine/meta/movie/tt"): return 200, {"meta": item(int(p[19:-5]))}
    if p == "/links/stream/movie/tt2.json": return 200, {"streams": [{"name": "1080p", "infoHash": "abc"}]}
    if p.startswith("/links/stream/"): return 200, {"streams": [{"infoHash": "abc"}, {"name": "HD", "title": "First copy\n1 GB", "url": f"{base}/addon/film.mp4"}, {"name": "4K", "title": "Second copy", "url": f"{base}/addon/film.mp4?copy=2"}]}
    if p == "/film.mp4": return "film", None
    return 404, None


def answer(method, path, q, h, raw, base, folder):
    """None: not one of these. Else (code, what to send as JSON), ("film", _), ("text", words) or ("picture", colour)."""
    try: body = json.loads(raw or b"{}")
    except ValueError: body = {}
    host, _, rest = path.removeprefix("/web/").partition("/")
    if path.startswith("/web/plex.tv/"):
        if rest == "api/v2/pins": return 200, {"id": 7, "code": "KX4P", "authToken": None}
        if rest == "api/v2/pins/7": return 200, {"id": 7, "code": "KX4P", "authToken": "acc" if twice("plex") else None}
        if rest == "api/v2/resources": return 200, [{"name": n, "clientIdentifier": c, "provides": "server", "accessToken": "srv", "connections": [{"uri": u, "local": True, "protocol": "http"}]} for n, c, u in (("Living Room Plex", "home", base + "/plex"), ("Far Away", "far", "http://127.0.0.1:9"))]
        return 404, None
    if path.startswith("/plex/"): r = plex(path[5:], q, h)
    elif path.startswith("/jf/"): r = jellyfin(path[3:], q, h, body, method == "POST", False)
    elif path.startswith("/emby/"): r = jellyfin(path[5:], q, h, body, method == "POST", True)
    elif path.startswith("/addon/"): r = stremio(path[6:], q, body, base)
    elif path.startswith("/web/") and host.endswith("trakt.tv"): r = trakt.answer(path[5:], q)
    elif path.startswith("/web/") and "strem" in host: r = stremio(path[5:], q, body, base)
    else: return None
    if method != "GET" and "Auth" not in path or "/:/" in path and "photo" not in path:
        with open(os.path.join(folder, "told.txt"), "a") as f: f.write(f"{method} {path} {json.dumps(q)} {raw.decode(errors='replace')}\n")
    return r
