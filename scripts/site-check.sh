#!/usr/bin/env bash
# Screenshot every site in docs/sites.txt with Cognet and write a report.
#
#   scripts/site-check.sh [COGNET_BINARY] [OUT_DIR]
#
# Defaults: ./target/release/cognet and ./site-check. Open OUT_DIR/report.html
# in any browser to look through the results. Each page gets 60 seconds;
# pages that need JavaScript will look empty or partial, which is expected.
set -u
BIN="${1:-./target/release/cognet}"
OUT="${2:-./site-check}"
LIST="$(dirname "$0")/../docs/sites.txt"
if [ ! -x "$BIN" ]; then
  echo "Build first: cargo build --release   (or pass the path to cognet)" >&2
  exit 1
fi
# macOS has no `timeout` unless coreutils is installed (as gtimeout).
if command -v timeout >/dev/null; then T="timeout 60"
elif command -v gtimeout >/dev/null; then T="gtimeout 60"
else T=""; fi
mkdir -p "$OUT"
REPORT="$OUT/report.html"
{
  echo '<!DOCTYPE html><meta charset="utf-8"><title>Cognet site check</title>'
  echo '<style>body{font-family:sans-serif;margin:20px} .site{display:inline-block;width:420px;margin:0 16px 24px 0;vertical-align:top}'
  echo 'img{width:400px;border:1px solid #ccc} .bad{color:#b91c1c} .ok{color:#15803d} code{font-size:12px}</style>'
  echo "<h1>Cognet site check</h1><p>$("$BIN" --version 2>/dev/null) · $(date)</p>"
} > "$REPORT"
n=0
while IFS= read -r url; do
  case "$url" in ''|'#'*) continue ;; esac
  n=$((n + 1))
  name=$(printf '%02d-%s' "$n" "$(echo "$url" | sed -E 's#^https?://##; s#[^A-Za-z0-9]+#-#g; s#-+$##' | cut -c1-60)")
  start=$(date +%s)
  log=$($T "$BIN" --screenshot "$OUT/$name.png" --size 1280x900 "$url" 2>&1)
  code=$?
  secs=$(( $(date +%s) - start ))
  if [ $code -ne 0 ] || echo "$log" | grep -q "Could not load"; then
    status="<span class=bad>problem</span>"
    echo "✗ $url (${secs}s)"
  else
    status="<span class=ok>loaded</span>"
    echo "✓ $url (${secs}s)"
  fi
  detail=$(echo "$log" | grep -v '^history:' | head -3 | sed 's/&/\&amp;/g; s/</\&lt;/g')
  {
    echo "<div class=site><p><a href=\"$url\">$url</a><br>$status in ${secs}s</p>"
    [ -f "$OUT/$name.png" ] && echo "<a href=\"$name.png\"><img src=\"$name.png\" loading=lazy></a>"
    echo "<p><code>$detail</code></p></div>"
  } >> "$REPORT"
done < "$LIST"
echo "Report: $REPORT"
