#!/usr/bin/env python3
"""Makes app/lang/<code>.txt, this app's texts in 1.5's languages, from 1.5's own translations.

words.py /path/to/imd-tv-1.5
Each line is the English text, a tab and the translation; {1}, {2}… stand for what is filled in. Texts of this app that 1.5
doesn't have come from tools/own/<code>.txt, written the same way; what is in neither stays in English, and -v lists it (with
some that is never shown).
"""
import collections, glob, os, re, sys, xml.etree.ElementTree as ET

here = os.path.dirname(os.path.dirname(os.path.abspath(__file__)))
res = os.path.join(sys.argv[1], "app/src/main/res/")


def plain(s):
    s = re.sub(r"\\(u[0-9a-fA-F]{4}|.)", lambda m: {"n": "\n"}.get(m[1], chr(int(m[1][1:], 16)) if len(m[1]) == 5 else m[1]), re.sub(r"\s*\n\s*", " ", s)).strip()
    if len(s) > 1 and s[0] == s[-1] == '"': s = s[1:-1]
    n = iter(range(1, 20))
    return re.sub(r"%(?:(\d)\$)?,?[sd]", lambda m: "{%s}" % (m[1] or next(n)), s).replace("%%", "%")


def read(folder):
    out = {}
    for f in sorted(glob.glob(res + folder + "/strings*.xml")):
        for e in ET.parse(f).getroot():
            if e.tag == "string": out[e.attrib["name"]] = plain("".join(e.itertext()))
            if e.tag == "plurals":
                q = {i.attrib["quantity"]: plain("".join(i.itertext())) for i in e}
                out[e.attrib["name"]] = q.get("many", q.get("other"))
                if "one" in q: out[e.attrib["name"] + " one"] = q["one"]
    return out


def key(s): return re.sub(r"\{\d\}", "{}", s.lower().replace("’", "'").rstrip("."))


source = ""
for f in glob.glob(here + "/src/*.rs") + glob.glob(here + "/../core/src/**/*.rs", recursive=True) + glob.glob(here + "/ui/*.slint"):
    if not f.endswith(("script.rs", "selftest.rs", "tests.rs")): source += open(f).read().split("#[cfg(test)]\nmod")[0]
texts = {m.replace("\\n", "\n").replace('\\"', '"') for m in re.findall(r'"((?:[^"\\]|\\.)*)"', source)}
used = {key(re.sub(r"\{[a-z_0-9.:]*\}", "{}", t)) for t in texts}
en = read("values")
wanted = {k for k, v in en.items() if v and (key(v) in used or "{" in v and len(re.sub(r"\{\d\}|\W", "", v)) >= 4)}
for d in sorted(glob.glob(res + "values-*")):
    code, theirs, lines = os.path.basename(d)[7:], read(os.path.basename(d)), {}
    for k in sorted(wanted):
        t = theirs.get(k) or theirs.get(k.removesuffix(" one"))
        if t and t != en[k]: lines.setdefault(en[k], t)
    for l in open(f"{here}/tools/own/{code}.txt"):
        a, b = (x.replace("\\n", "\n") for x in l.rstrip("\n").split("\t"))
        lines.setdefault(a, b)
    with open(f"{here}/lang/{code}.txt", "w") as f:
        for a, b in sorted(lines.items()): f.write(a.replace("\n", "\\n") + "\t" + b.replace("\n", "\\n") + "\n")
    print(code, len(lines))
have = {key(v) for v in en.values() if v} | {key(a) for a in lines}
if "-v" in sys.argv:
    for t in sorted(texts):
        if len(t) > 2 and t[0].isupper() and re.search("[a-z]", t) and not re.search(r"SELECT|UPDATE |INSERT|DELETE |[_/]|\.(svg|slint)$", t) and key(re.sub(r"\{[a-z_0-9.:]*\}", "{}", t)) not in have: print("   ", t)
