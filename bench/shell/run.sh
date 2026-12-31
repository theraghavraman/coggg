#!/bin/bash
# Runs each line of JOBS (a cjs command line) inside KIT, with a time limit.
jobs=$(realpath "$2"); export CJS; cd "$1" || exit 1
while read -r line; do
  [ -z "$line" ] || [ "${line:0:1}" = "#" ] && continue
  echo "== $line"; start=$(date +%s%N)
  if [ "${line:0:1}" = "!" ]; then timeout 600 bash -c "${line:1}" 2>&1 | tail -n 40; code=${PIPESTATUS[0]}
  else timeout 300 $CJS $line 2>&1 | tail -n 40; code=${PIPESTATUS[0]}; fi
  echo "== exit $code after $(( ($(date +%s%N) - start) / 1000000 )) ms"
done < "$jobs"
