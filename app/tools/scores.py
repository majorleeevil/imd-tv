"""Pretend answers from the scores services, from the core's samples: today's games are made to be on now, soon and over."""
import copy, json, os, time
from urllib.parse import parse_qs, urlparse

SAMPLES = os.path.join(os.path.dirname(os.path.abspath(__file__)), "../../core/samples/espn")
kept = {}


def sample(name):
    if name not in kept:
        with open(os.path.join(SAMPLES, name + ".json"), encoding="utf-8") as f: kept[name] = f.read()
    return json.loads(kept[name])


def stamp(t): return time.strftime("%Y-%m-%dT%H:%MZ", time.gmtime(t))
# Kept inside today: a test near midnight has the same games.
def today(t): n = time.localtime(); return min(max(t, time.mktime((n.tm_year, n.tm_mon, n.tm_mday, 0, 1, 0, 0, 0, -1))), time.mktime((n.tm_year, n.tm_mon, n.tm_mday, 23, 58, 0, 0, 0, -1)))


def board(day):
    """Championship games: 0 on now, 1 in four minutes, 2 later, the rest over. Other days: all to come."""
    b = sample("scoreboard-soccer-eng2-20261124")
    now, is_today = time.time(), day == time.strftime("%Y%m%d")
    for i, e in enumerate(b["events"]):
        c = e["competitions"][0]
        state, detail, at = ("in", "63'", now - 75 * 60) if i == 0 else ("pre", "", now + 240) if i == 1 else ("pre", "", now + 3 * 3600) if i == 2 else ("post", "FT", now - 6 * 3600 + i * 60)
        if not is_today: state, detail, at = "pre", "", time.mktime(time.strptime(day + " 15", "%Y%m%d %H")) + i * 900
        e["date"] = c["date"] = stamp(today(at) if is_today else at)
        kind = {"state": state, "shortDetail": detail}
        e["status"] = c["status"] = {"type": kind}
        for n, t in enumerate(c["competitors"]): t["score"] = "0" if state == "pre" else str((i + n * 2) % 4)
    return b


def names():
    """The teams of the game on now, for the guide."""
    c = board(time.strftime("%Y%m%d"))["events"][0]["competitions"][0]["competitors"]
    return sorted((t["team"]["displayName"] for t in c), key=lambda n: next(t["homeAway"] != "home" for t in c if t["team"]["displayName"] == n))


def answer(url, base):
    """The body for `url`, or none: refused."""
    u = urlparse(url); q = parse_qs(u.query); p = u.path; day = q.get("dates", [""])[0]
    out = None
    if p.endswith("/soccer/eng.2/scoreboard"): out = board(day) if len(day) == 8 else {"events": []}
    elif p.endswith("/scoreboard/header") or p.endswith("/scorepanel"): out = {}
    elif p.endswith("/racing/f1/scoreboard"):
        out = sample("scoreboard-f1-20261121")
        for i, c in enumerate(out["events"][0]["competitions"]): c["date"] = stamp(today(time.time() - (len(out["events"][0]["competitions"]) - 1 - i) * 3600))
    elif p.endswith("/scoreboard"): out = {"events": []}
    elif p.endswith("/summary"):
        out = sample("summary-soccer-eng2-post")
        on = next((e for e in board(time.strftime("%Y%m%d"))["events"] if e["id"] == q["event"][0]), None)
        if on:
            h = out["header"]; c = h["competitions"][0]; was = {t["homeAway"]: t["id"] for t in c["competitors"]}
            h["id"], c["date"], c["status"] = on["id"], on["date"], on["status"]
            text = json.dumps(out)
            # The sample's two teams become this game's, wherever their numbers are.
            for t in on["competitions"][0]["competitors"]: text = text.replace(f'"id": "{was[t["homeAway"]]}"', f'"id": "new-{t["team"]["id"]}"')
            out = json.loads(text.replace('"new-', '"'))
            for t in out["header"]["competitions"][0]["competitors"]:
                o = next(x for x in on["competitions"][0]["competitors"] if x["homeAway"] == t["homeAway"])
                t["team"], t["score"] = copy.deepcopy(o["team"]), o["score"]
    elif p.endswith("/standings"): out = sample("standings-f1" if "/racing/" in p else "standings-eng1")
    elif p.endswith("/teams"): out = sample("teams-eng1")
    elif "jolpi" in u.netloc: out = sample("jolpica-driverstandings")
    if out is None: return None
    # Its pictures are made here too: nothing is asked of the real service.
    text, n = json.dumps(out), 0
    parts = text.split("https://a.espncdn.com/")
    return "".join([parts[0]] + [f"{base}/img/logo/{sum(map(ord, x.split(chr(34))[0])) % 90}.png{x[len(x.split(chr(34))[0]):]}" for x in parts[1:]]).encode()
