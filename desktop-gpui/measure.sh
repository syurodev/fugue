#!/bin/bash
# Reproduces the README numbers on the current session (run it on a real Wayland desktop).
# Keep the window visible and uncovered: the compositor stops frame callbacks for a hidden window.
# usage: measure.sh idle|stream|scroll [binary]
# The last output line is the final perf report: window and whole-run percentiles, then stalls (every gap
# over 1 s: count, total seconds, longest).
# idle:   10,000 items, no streaming: first paint, PSS, CPU over 30 s.
# stream: streaming with the item count held at 10,000: PSS at 15 s and after 5 minutes, frame intervals.
# scroll: automatic fast scroll, no streaming: frame intervals over 60 s.
set -euo pipefail
mode=${1:?idle|stream|scroll}
bin=${2:-${CARGO_TARGET_DIR:-target}/release/fugue-desktop-gpui}
log=$(mktemp)

pss_mib() { awk '/^Pss:/ {printf "%.1f", $2 / 1024}' "/proc/$1/smaps_rollup"; }
cpu_ticks() { awk '{print $14 + $15}' "/proc/$1/stat"; }

case $mode in
  idle) app_env=(FUGUE_STREAM=0); settle=15 ;;
  stream) app_env=(FUGUE_STREAM=1 FUGUE_STREAM_CAP=1); settle=15 ;;
  scroll) app_env=(FUGUE_STREAM=0 FUGUE_AUTOSCROLL=1); settle=5 ;;
  *) echo "unknown mode $mode" >&2; exit 2 ;;
esac

env "${app_env[@]}" FUGUE_PERF=1 "$bin" 2> "$log" &
pid=$!
trap 'kill "$pid" 2>/dev/null || true; rm -f "$log"' EXIT
sleep "$settle"
if ! kill -0 "$pid" 2>/dev/null; then
  echo "error: $bin exited during the ${settle}s settle time; stderr was:" >&2
  cat "$log" >&2
  exit 1
fi
echo "session: ${XDG_SESSION_TYPE:-unknown} (WAYLAND_DISPLAY=${WAYLAND_DISPLAY:-unset})"

case $mode in
  idle)
    echo "pss_mib=$(pss_mib "$pid")"
    t0=$(cpu_ticks "$pid"); sleep 30; t1=$(cpu_ticks "$pid")
    echo "cpu_percent_of_one_core=$(awk -v d=$((t1 - t0)) -v hz="$(getconf CLK_TCK)" 'BEGIN {printf "%.2f", d / hz / 30 * 100}')"
    ;;
  stream)
    echo "pss_start_mib=$(pss_mib "$pid")"
    t0=$(cpu_ticks "$pid"); sleep 300; t1=$(cpu_ticks "$pid")
    echo "cpu_percent_of_one_core=$(awk -v d=$((t1 - t0)) -v hz="$(getconf CLK_TCK)" 'BEGIN {printf "%.1f", d / hz / 300 * 100}')"
    echo "pss_end_mib=$(pss_mib "$pid")"
    ;;
  scroll)
    t0=$(cpu_ticks "$pid"); sleep 60; t1=$(cpu_ticks "$pid")
    echo "cpu_percent_of_one_core=$(awk -v d=$((t1 - t0)) -v hz="$(getconf CLK_TCK)" 'BEGIN {printf "%.1f", d / hz / 60 * 100}')"
    ;;
esac
grep -E "^perf (main_to_first_paint|window)" "$log" | sed -n '1p;$p'
