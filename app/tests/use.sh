#!/bin/bash
# Uses the app as a person would against a pretend provider: ./use.sh [SCRIPT…]. Pictures and logs stay in $OUT.
here=$(cd "$(dirname "$0")" && pwd); root=$here/../..
app=${APP:-$root/target/debug/imd-tv}; out=${OUT:-$(mktemp -d)}; bad=0
mkdir -p "$out"; cd "$out" || exit 2
if ! curl -s -o /dev/null http://127.0.0.1:8099/stats; then
  python3 "$here/../tools/provider.py" --folder "$out/provider" > provider.log & provider=$!
  trap 'kill $provider' EXIT
  until grep -q Ready provider.log; do sleep 0.5; kill -0 $provider || exit 2; done
fi
play() { # script, data folder
  timeout 300 "$app" --data "$2" --test-secrets --no-updates --web http://127.0.0.1:8099 --scores http://127.0.0.1:8099/scores --script "$1" > "$(basename "$1" .txt).out" 2>&1; local r=$?
  if [ $r = 0 ]; then echo "pass $(basename "$1")"; else echo "FAIL $(basename "$1") ($r)"; grep -A1 '^FAIL\|panicked' "$(basename "$1" .txt).out" | cut -c1-1200; bad=1; fi
}
if [ ! -d base ]; then play "$here/use/0-first.txt" base; [ $bad = 0 ] || { rm -rf base; echo "in $out"; exit 1; }; fi
for s in "${@:-$here/use/[1-9]*.txt}"; do for f in $s; do n=$(basename "$f" .txt); rm -rf "data-$n"; from=base; [ "$n" = 8-again ] && from=data-7-start; cp -r $from "data-$n"
  # The file this AppImage would be, which an update replaces.
  if [ "$n" = 40-update ]; then echo old > update.AppImage; APPIMAGE=$PWD/update.AppImage play "$f" "data-$n"; grep -q "the new version" update.AppImage && [ -x update.AppImage ] || { echo "FAIL 40-update: the file is the old one"; bad=1; }; else play "$f" "data-$n"; fi
done; done
echo "in $out"; exit $bad
