"""Pretend TMDB and IntroDB for provider.py's films and series; the key "good" is taken, any other refused. Everything is made up."""
import re

GENRES = [{"id": 28, "name": "Action"}, {"id": 35, "name": "Comedy"}, {"id": 27, "name": "Horror"}]
CAST = ["Ada Harbour", "Ben Quay", "Cleo Marsh", "Dev Lock", "Edie Pier", "Finn Buoy", "Gwen Tide"]


def title(kind, n):
    out = {"id": n, "genre_ids": [GENRES[n % 3]["id"]], "vote_average": 5 + n % 40 / 10, "vote_count": 500, "popularity": 1000 - n, "media_type": kind}
    return out | ({"title": f"Film {n}: The Harbour", "release_date": f"{1980 + n % 45}-03-01"} if kind == "movie" else {"name": f"Series {n}: Night Shift", "first_air_date": "2019-03-01"})


def people(): return [{"id": 100 + i, "name": n, "character": f"Role {i + 1}", "profile_path": f"/p{i}.png" if i < 3 else None} for i, n in enumerate(CAST)]


def answer(path, q):
    # The open-source logos: a few of one country's.
    if m := re.search(r"/git/trees/main:countries/([a-z-]+)", path): return 200, {"tree": [{"type": "blob", "path": n} for n in (("channel-7-uk.png", "channel-7-hd-uk.png", "channel-14-uk.png", "dave-uk.png") if m[1] == "united-kingdom" else ())]}
    if path.startswith("raw.githubusercontent.com/tv-logo/"): return 200, len(path)
    """The answer to /web/{host}/{path}: (code, body), or a number for a picture of that colour."""
    host, _, path = path.partition("/")
    if host == "image.tmdb.org": return 200, sum(map(ord, path))
    if host == "api.introdb.app": return 200, {"recap": {"start_ms": 0, "end_ms": 20_000}, "intro": {"start_ms": 25_000, "end_ms": 60_000}}
    if host == "api.opensubtitles.com": return 200, {"link": "http://127.0.0.1:8099/online.srt"} if path.endswith("download") else {"data": [{"attributes": {"files": [{"file_id": 1}]}}]}
    if host != "api.themoviedb.org": return 404, {}
    if q.get("api_key") != ["good"]: return 401, {"success": False}
    path = path.removeprefix("3/")
    results = lambda l: (200, {"results": l})
    if path == "configuration": return 200, {}
    if path == "search/person": return results([{"id": 100, "name": "Ada Harbour", "popularity": 5}])
    if m := re.fullmatch(r"search/(movie|tv)", path):
        n = re.search(r"(?:Film|Series) (\d+)", q["query"][0], re.I)
        return results([title(m[1], int(n[1]))] if n else [])
    if re.fullmatch(r"genre/\w+/list", path): return 200, {"genres": GENRES}
    if m := re.fullmatch(r"trending/(movie|tv)/week", path): return results([title(m[1], n) for n in (5, 4, 999, 3)] if q["page"] == ["1"] else [])
    if m := re.fullmatch(r"discover/(movie|tv)", path): return results([title(m[1], n) for n in range(1, 30) if str(title(m[1], n)["genre_ids"][0]) == q["with_genres"][0]] if q["page"] == ["1"] else [])
    if re.fullmatch(r"person/\d+/combined_credits", path): return 200, {"cast": [title("movie", 7), title("tv", 2), title("movie", 999), title("tv", 3) | {"genre_ids": [10767]}], "crew": [title("movie", 9) | {"job": "Director"}, title("movie", 12) | {"job": "Producer"}]}
    if m := re.fullmatch(r"tv/(\d+)/season/(\d+)", path): return 200, {"episodes": [{"episode_number": e, "overview": f"TMDB on episode {e}.", "still_path": f"/s{e}.png", "vote_average": 8.1, "vote_count": 50, "air_date": f"2022-02-{17 + e}"} for e in range(1, 7)]}
    if m := re.fullmatch(r"(movie|tv)/(\d+)/recommendations", path): return results([title(m[1], int(m[2]) + n) for n in (2, 4, 900)])
    if re.fullmatch(r"tv/\d+/external_ids", path): return 200, {"imdb_id": "tt0000001"}
    if m := re.fullmatch(r"(movie|tv)/(\d+)", path):
        crew = [{"id": 200, "name": "Hal Mooring", "job": "Director"}, {"id": 200, "name": "Hal Mooring", "job": "Producer"}, {"id": 201, "name": "Ivy Rope", "job": "Editor"}]
        return 200, title(m[1], int(m[2])) | {"overview": "What TMDB says of it.", "credits": {"cast": people(), "crew": crew}, "images": {"logos": [{"file_path": "/logo.png", "iso_639_1": "en"}]}, "translations": {"translations": []}}
    return 404, {}
