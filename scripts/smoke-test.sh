#!/usr/bin/env bash
# Smoke-test a packaged CoGgg binary (2.0.1). Everything runs against
# bundled pages and servers on 127.0.0.1; nothing goes to the internet.
#
#   scripts/smoke-test.sh PATH/TO/coggg [EXPECTED_VERSION]
#
# Uses a throwaway HOME and profile folder, so no real browser profile (of
# CoGgg or any other browser) is read or changed. Needs python3. On Linux
# with xvfb-run installed it also checks that the window opens.
set -u
BIN="$1"
WANT="${2:-$(sed -n 's/^version = "\(.*\)"/\1/p' "$(dirname "$0")/../Cargo.toml" | head -1)}"
WORK="$(mktemp -d)"
export HOME="$WORK/home"
mkdir -p "$HOME" "$WORK/profile" "$WORK/downloads" "$WORK/www"
fail=0
pass() { echo "PASS  $1"; }
bad() { echo "FAIL  $1"; fail=1; }
cleanup() { [ -n "${SRV:-}" ] && kill "$SRV" 2>/dev/null; rm -rf "$WORK"; }
trap cleanup EXIT

# 1. Version.
if "$BIN" --version | grep -qx "coggg $WANT"; then pass "version is $WANT"; else bad "version: $("$BIN" --version)"; fi

# 2. Visible text selection: select-all copies visible text only, and a
#    drag selects a line of the page.
out=$("$BIN" --screenshot "$WORK/select.png" --size 1280x900 --select-all coggg://demo/select.html)
if echo "$out" | grep -q "Visible start, then visible end." && ! echo "$out" | grep -Eq "screen reader label|never shown"; then
  pass "select-all copies visible text only"; else bad "select-all"; fi
out=$("$BIN" --screenshot "$WORK/drag.png" --size 1280x900 --drag 20,140,700,140 coggg://demo/select.html)
if echo "$out" | grep -q "^selection ([1-9]"; then pass "drag selects page text"; else bad "drag selection"; fi
out=$("$BIN" --find lantern --find-next --screenshot "$WORK/find.png" coggg://demo/find.html)
if echo "$out" | grep -q 'find: "lantern" 2 of 8'; then pass "find in page"; else bad "find"; fi
for held in Ctrl Command; do
  out=$("$BIN" --key "$held+F" --type lantern --key "$held+G" --screenshot "$WORK/keys.png" coggg://demo/find.html)
  if echo "$out" | grep -q 'find: "lantern" 2 of 8'; then pass "$held+F and $held+G find in page"; else bad "$held shortcuts"; fi
done
out=$("$BIN" --address coggg://demo/select.html --key Option+Left --eval location.href --screenshot "$WORK/keys.png" coggg://demo/find.html)
if echo "$out" | grep -q '^eval: coggg://demo/find.html$'; then pass "Option+Left goes back"; else bad "Option+Left"; fi

# 3. JavaScript: a click handler changes the page; with --no-js nothing runs.
out=$("$BIN" --screenshot "$WORK/js.png" --eval 'document.getElementById("plus").click(); document.getElementById("plus").click(); document.getElementById("count").textContent' coggg://demo/script.html)
if echo "$out" | grep -q '^eval: 2$'; then pass "JavaScript click handlers run"; else bad "JavaScript: $(echo "$out" | grep eval)"; fi
# The demo removes its "scripts are off" note from a script; --eval is a
# test tool that runs even with --no-js, so check the page itself.
out=$("$BIN" --no-js --screenshot "$WORK/nojs.png" --select-all coggg://demo/script.html)
on=$("$BIN" --screenshot "$WORK/js-on.png" --select-all coggg://demo/script.html)
if echo "$out" | grep -q "scripts are off" && ! echo "$on" | grep -q "scripts are off"; then
  pass "--no-js keeps page scripts off"; else bad "--no-js"; fi

# 4. Local servers: a file to download and a stand-in for GitHub Releases.
printf 'CoGgg smoke test download\n' > "$WORK/www/sample.zip"
printf '{"html_url":"https://example.invalid/r","tag_name":"v99.0.0"}' > "$WORK/www/newer.json"
printf '{"html_url":"https://example.invalid/r","tag_name":"v%s"}' "$WANT" > "$WORK/www/same.json"
PORT=$(python3 -c 'import socket; s=socket.socket(); s.bind(("127.0.0.1",0)); print(s.getsockname()[1])')
(cd "$WORK/www" && exec python3 -I -m http.server "$PORT" --bind 127.0.0.1 >/dev/null 2>&1) &
SRV=$!
for _ in $(seq 50); do python3 -c "import urllib.request; urllib.request.urlopen('http://127.0.0.1:$PORT/same.json')" 2>/dev/null && break; sleep 0.1; done

"$BIN" --download-dir "$WORK/downloads" --screenshot "$WORK/dl.png" "http://127.0.0.1:$PORT/sample.zip" > "$WORK/dl.txt"
if cmp -s "$WORK/www/sample.zip" "$WORK/downloads/sample.zip"; then pass "download saved to a temporary folder"; else bad "download: $(ls "$WORK/downloads")"; fi

out=$(COGGG_UPDATE_URL="http://127.0.0.1:$PORT/newer.json" "$BIN" --dump-tree "coggg://update?check=1")
if echo "$out" | grep -q "CoGgg 99.0.0 is available"; then pass "update page reports a newer release"; else bad "update (newer)"; fi
out=$(COGGG_UPDATE_URL="http://127.0.0.1:$PORT/same.json" "$BIN" --dump-tree "coggg://update?check=1")
if echo "$out" | grep -qi "newest"; then pass "update page reports up to date"; else bad "update (same)"; fi
out=$(COGGG_UPDATE_URL="http://127.0.0.1:$PORT/newer.json" "$BIN" --dump-tree "coggg://update")
if echo "$out" | grep -q "Check now"; then pass "update page asks nothing until Check now"; else bad "update page"; fi

# 5. Headless rendering of the 2.0.1 fixtures, if this is a source tree.
FIX="$(dirname "$0")/../fixtures/rendering/repo-page.html"
if [ -f "$FIX" ]; then
  out=$("$BIN" --dump-tree "file://$(cd "$(dirname "$FIX")" && pwd)/repo-page.html" 2>&1)
  if [ -n "$out" ]; then pass "repository fixture loads"; else bad "fixture"; fi
fi

# 6. The window opens (Linux, virtual display).
if [ "$(uname)" = Linux ] && command -v xvfb-run >/dev/null; then
  xvfb-run -a timeout 8 "$BIN" --profile "$WORK/profile" coggg://demo/select.html >/dev/null 2>&1
  code=$?
  if [ "$code" -eq 124 ]; then pass "window opened and stayed open under Xvfb"; else bad "window exited with code $code"; fi
fi

[ "$fail" -eq 0 ] && echo "all smoke tests passed" || echo "some smoke tests FAILED"
exit "$fail"
