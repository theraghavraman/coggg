#!/bin/bash
# Where the processor goes while a page is left open: the new build on a page
# for 60 s, then 10 s of samples of each of its processes, the busiest
# functions first.
URL=${DIAG_URL:-https://en.wikipedia.org/wiki/India}
for app in "CoGgg New" CoGgg; do
  prof=$(mktemp -d); exe="/Applications/$app.app/Contents/MacOS/coggg"
  "$exe" --profile "$prof" "$URL" > "$prof.out" 2>&1 & sleep 60
  # The page runs in processes of their own: the children of ours too.
  pids=$(pgrep -f "$prof")
  for _ in 1 2 3; do
    for p in $pids; do pids="$pids $(pgrep -P "$p")"; done
    pids=$(echo $pids | tr ' ' '\n' | sort -u | tr '\n' ' ')
  done
  echo "== $app: processes $(echo $pids | wc -w)"
  ps -o pid=,pcpu=,rss=,command= -p $(echo $pids | tr ' ' ',') | cut -c1-160
  # The two busiest are sampled.
  busy=$(ps -o pid=,pcpu= -p $(echo $pids | tr ' ' ',') | sort -k2 -rn | head -2 | awk '{print $1}')
  for p in $busy; do
    echo "== $app: sample of $p"
    sample "$p" 10 -mayDie -file "$prof.$p.txt" > /dev/null 2>&1
    # The heaviest stacks, by what the samples count.
    sed -n '/Call graph:/,/Total number in stack/p' "$prof.$p.txt" | head -150
    echo "-- sorted by top of stack"
    sed -n '/Sort by top of stack/,/Binary Images/p' "$prof.$p.txt" | head -40
  done
  tail -20 "$prof.out"
  pkill -f "$prof"; sleep 3; pkill -9 -f "$prof"; rm -rf "$prof"
  [ "$app" = CoGgg ] || true
done
