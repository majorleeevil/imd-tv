#!/usr/bin/env python3
"""Prints the licences of the Rust libraries in the app, for THIRD-PARTY.txt in each package. Each text comes once, with who it is for."""
import glob, json, os, subprocess, sys

cargo = lambda *a: subprocess.run(["cargo", *a], check=True, stdout=subprocess.PIPE, encoding="utf-8").stdout
used = {tuple(l.split()[:2]) for l in cargo("tree", "-p", "imd-tv", "-e", "normal", "--prefix", "none").splitlines() if l.strip()}
texts, bare = {}, []
for p in json.loads(cargo("metadata", "--format-version", "1"))["packages"]:
    if (p["name"], "v" + p["version"]) not in used or not p["source"]: continue
    who = f'{p["name"]} {p["version"]} ({p["license"] or "see its page"}) {p["repository"] or "https://crates.io/crates/" + p["name"]}'
    here = os.path.dirname(p["manifest_path"])
    files = [f for f in sorted(glob.glob(here + "/*") + glob.glob(here + "/LICENSES/*")) if os.path.isfile(f) and os.path.basename(f).upper().startswith(("LICEN", "COPYING", "NOTICE", "UNLICENSE", "COPYRIGHT")) or os.path.dirname(f).endswith("LICENSES")]
    if not files: bare.append(f'{who}\n    by {", ".join(p["authors"]) or "its contributors"}')
    for f in files: texts.setdefault(open(f, encoding="utf-8", errors="replace").read().strip(), set()).add(who)
assert len(texts) > 50, "too few licences found"
sys.stdout.reconfigure(encoding="utf-8")
print("The Rust libraries in IMD TV, and their licences.\n\nThese come without a text of their own; the licence is the one named:\n\n" + "\n".join(sorted(bare)))
for t, who in sorted(texts.items(), key=lambda x: sorted(x[1])): print("\n" + "=" * 100 + "\n" + "\n".join(sorted(who)) + "\n" + "-" * 100 + "\n" + t)
