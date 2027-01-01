#!/bin/bash
# Runs each line of JOBS (a cjs command line) inside KIT, with a time limit.
# macOS has no `timeout` (that was the "exit 127" on every macOS line), and its
# `date` may not know %N, so both come from here: gtimeout if Homebrew's
# coreutils are there, otherwise perl's alarm; times from perl.
jobs=$(realpath "$2"); export CJS; cd "$1" || exit 1
if command -v timeout > /dev/null; then limit() { timeout "$@"; }
elif command -v gtimeout > /dev/null; then limit() { gtimeout "$@"; }
else limit() { local s=$1; shift; perl -e '$s = shift; $SIG{ALRM} = sub { kill "TERM", $pid; exit 124 };
  $pid = fork // die; if (!$pid) { exec @ARGV or exit 127 } alarm $s; waitpid $pid, 0;
  exit($? & 127 ? 128 + ($? & 127) : $? >> 8)' "$s" "$@"; }; fi
now() { perl -MTime::HiRes=time -e 'printf "%d\n", time * 1000'; }
[ -x "$CJS" ] || { echo "no cjs at $CJS"; exit 1; }
while read -r line; do
  [ -z "$line" ] || [ "${line:0:1}" = "#" ] && continue
  echo "== $line"; start=$(now)
  if [ "${line:0:1}" = "!" ]; then limit 600 bash -c "${line:1}" 2>&1 | tail -n 40; code=${PIPESTATUS[0]}
  else limit 300 $CJS $line > "${TMPDIR:-/tmp}/run-out.txt" 2>&1; code=$?
    grep -m1 -A3 "panicked" "${TMPDIR:-/tmp}/run-out.txt"; tail -n 40 "${TMPDIR:-/tmp}/run-out.txt"; fi
  echo "== exit $code after $(( $(now) - start )) ms"
done < "$jobs"
