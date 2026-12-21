#!/usr/bin/env bash
# usage: scripts/macos-window-smoke.sh <label> <exit code> <command...>
# Starts <command>, waits up to 90 s for an on-screen window owned by its process or one it
# started (scripts/macos-window-of.swift), saves a screenshot, then asks it to quit with SIGTERM:
# it must exit with <exit code> within 30 s and leave no window. Output in work/<label>.log; on a
# failure, the stacks of its processes still running follow it.
set -u
label=$1
expected=$2
shift 2
here=$(cd "$(dirname "$0")" && pwd)
mkdir -p work
windows="$PWD/work/macos-window-of"
[ -x "$windows" ] || swiftc -O -o "$windows" "$here/macos-window-of.swift" || exit 1

tree() {
  echo "$1"
  for child in $(pgrep -P "$1"); do tree "$child"; done
}
fail() {
  echo "::error::$label: $1"
  # Where each process still running waits: every thread's stack.
  for process in $(tree "$pid"); do
    sample "$process" 1 -file "work/$label-$process.sample.txt" > /dev/null 2>&1 && cat "work/$label-$process.sample.txt"
  done
  kill -9 $(tree "$pid") 2> /dev/null
  cat "work/$label.log"
  exit 1
}
# A process a signal ended leaves a crash report, which ReportCrash writes within seconds.
crash_report() {
  for _ in $(seq 1 20); do
    report=$(find "$HOME/Library/Logs/DiagnosticReports" -name '*.ips' -newer "work/$label.started" 2> /dev/null | head -n 1)
    [ -n "$report" ] && { cat "$report"; return; }
    sleep 1
  done
  echo "$label: no crash report"
}

touch "work/$label.started"
"$@" > "work/$label.log" 2>&1 &
pid=$!
shown=""
for _ in $(seq 1 900); do
  if ! kill -0 "$pid" 2> /dev/null; then
    wait "$pid"
    code=$?
    [ "$code" -gt 128 ] && crash_report
    fail "exited with $code before it showed a window"
  fi
  if shown=$("$windows" $(tree "$pid")); then break; fi
  sleep 0.1
done
[ -n "$shown" ] || fail "showed no on-screen window within 90 s"
echo "$label: $shown"
screencapture -x "work/$label.png" || true
processes=$(tree "$pid")
kill -TERM "$pid"
for _ in $(seq 1 300); do
  kill -0 "$pid" 2> /dev/null || break
  sleep 0.1
done
kill -0 "$pid" 2> /dev/null && fail "still running 30 s after SIGTERM"
wait "$pid"
code=$?
cat "work/$label.log"
if [ "$code" != "$expected" ]; then
  [ "$code" -gt 128 ] && [ "$code" != 143 ] && crash_report
  echo "::error::$label: exited with $code after SIGTERM, not $expected"
  exit 1
fi
if left=$("$windows" $processes); then
  echo "::error::$label: a window is still on screen: $left"
  exit 1
fi
echo "$label: window shown, then quit with $code"
