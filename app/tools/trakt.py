"""Pretend Trakt for provider.py: the code is taken the second time the app asks. What it is told goes to told.txt."""
import re

codes = [0]


def answer(path, q):
    """The answer to /web/{host}/{path}: (code, what to send as JSON)."""
    path = path.partition("/")[2]
    if path == "oauth/device/code": return 200, {"device_code": "d", "user_code": "WXYZ2345", "verification_url": "https://auth.trakt.tv/activate", "expires_in": 600, "interval": 1}
    if path == "oauth/device/token":
        codes[0] += 1
        return (200, {"access_token": "traktaccess", "refresh_token": "traktrefresh", "expires_in": 604800}) if codes[0] % 2 == 0 else (400, {})
    if path == "users/settings": return 200, {"user": {"username": "sam"}}
    if path == "sync/history/movies": return 200, [{"watched_at": "2025-12-20T20:00:00.000Z", "movie": {"title": "Film 6: The Harbour", "year": 1986}}]
    if path == "sync/history/episodes": return 200, [{"watched_at": "2025-12-20T20:00:00.000Z", "episode": {"season": 1, "number": 1}, "show": {"title": "Series 2: Night Shift", "year": 2019}}]
    if path.startswith("sync/watchlist/movies"): return 200, [{"movie": {"title": n, "year": y}} for n, y in (("Film 9: The Harbour", 1989), ("Not Here", 2001), ("Film 12: The Harbour", 1992))]
    if path.startswith("sync/watchlist/shows"): return 200, [{"show": {"title": "Series 3: Night Shift", "year": 2019}}]
    if m := re.fullmatch(r"search/(movie|show)/exact", path):
        n = re.search(r"\d+", q["query"][0])
        return 200, [{m[1]: {"title": q["query"][0], "year": 1980 + int(n[0]) % 45 if m[1] == "movie" else 2019, "ids": {"trakt": 7000 + int(n[0])}}}] if n else []
    return 200, {}
