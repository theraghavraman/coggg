#!/bin/bash
# Runs each line of bench/shell/jobs.txt (a cjs command line) with a time limit.
cd "$1"
while read -r line; do
  [ -z "$line" ] || [ "${line:0:1}" = "#" ] && continue
  echo "== $line"; start=$(date +%s.%N)
  timeout 300 $CJS $line 2>&1 | tail -n 40; code=${PIPESTATUS[0]}
  echo "== exit $code after $(echo "$(date +%s.%N) - $start" | bc) s"
done < "$2"
