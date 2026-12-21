#!/usr/bin/env bash
# usage: run.sh <label> <command...>: runs the probe's main module with <command> in every mode,
# then prints what each mode recorded. Fails when a Worker cannot call into the library while the
# main thread is blocked in its loop, or when the loop does not end.
set -u
here=$(cd "$(dirname "$0")" && pwd)
label=$1
shift
work="${RUNNER_TEMP:-/tmp}/probe-$label"
rm -rf "$work"
mkdir -p "$work"
clang -dynamiclib -O1 -o "$work/probe.dylib" "$here/probe.c" -framework CoreFoundation || exit 1
failed=0

for stdio in ${PROBE_STDIO_VARIANTS:-relay}; do
for mode in quit natural exit3 throw sigterm sigint; do
  out="$work/$stdio-$mode.out"
  err="$work/$stdio-$mode.err"
  results="$work/$stdio-$mode.results"
  : > "$out"
  : > "$err"
  : > "$results"
  PROBE_STDIO=$stdio PROBE_MODE=$mode PROBE_LIB="$work/probe.dylib" PROBE_OUT="$out" PROBE_ERR="$err" PROBE_RESULTS="$results" "$@" > "$out" 2> "$err" &
  pid=$!
  ( sleep 20; kill -9 "$pid" 2> /dev/null && echo "watchdog: killed after 20 s" >> "$results" ) &
  watchdog=$!
  if [[ $mode == sig* ]]; then
    for _ in $(seq 1 300); do
      grep -q "^worker: ready" "$results" && break
      sleep 0.1
    done
    signal=$(echo "${mode#sig}" | tr '[:lower:]' '[:upper:]')
    kill -s "$signal" "$pid"
  fi
  wait "$pid"
  code=$?
  kill "$watchdog" 2> /dev/null
  wait "$watchdog" 2> /dev/null
  echo "::group::$label $stdio $mode: exit $code"
  cat "$results"
  echo "-- stdout"
  cat "$out"
  echo "-- stderr"
  cat "$err"
  echo "::endgroup::"
  summary="$label $stdio $mode exit=$code"
  grep -q "^worker: .*main-thread=0" "$results" || { summary+=" NO-WORKER-FFI"; failed=1; }
  grep -q "^worker: main jobs ran=3/3" "$results" || { summary+=" NO-MAIN-JOBS"; failed=1; }
  grep -q "^worker: net ok" "$results" || { summary+=" NO-NET"; failed=1; }
  grep -q "^watchdog" "$results" && { summary+=" HUNG"; failed=1; }
  summary+=" | $(grep -o 'stdout live=[a-z]* stderr live=[a-z]*' "$results" | head -n 1)"
  summary+=" | $(grep -o 'loop ended reason=[a-zA-Z-]*' "$results" | head -n 1)"
  echo "$summary" | tee -a "$work/summary.txt"
done
done

echo "::group::$label summary"
cat "$work/summary.txt"
echo "::endgroup::"
exit $failed
