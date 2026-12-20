#!/bin/bash
# ES-E01 full-load measurement (desktop-shell section 7, FUG-432). Run it on the owner's real Wayland desktop with the
# window visible and uncovered: the compositor stops frame callbacks for a hidden window.
# usage: measure_full.sh [binary] [host-binary]
#
# Full load (demo state, `FUGUE_DEMO=1 FUGUE_LOAD=full`): 2 windows, each a full 3x2 grid (3 Session slots, Inbox,
# Accounts, Vault), 6 sessions, one 10,000-item transcript streaming, one large diff open. The terminal is not
# ported yet (phase 3): it is reported as "not applicable yet", not as zero.
#
# Keep both windows at least partly visible (the second opens below and to the right of the first): a fully covered window gets no frame callbacks.
#
# Output: machine configuration, then PSS (client, host, total) at the start and after 5 minutes of streaming,
# the perf report of that run, idle CPU of the same state with streaming off, and the first-paint time.
#
# The demo client opens no host link, so the host is measured as a reference process: a real `fugue serve` in a scratch
# data directory with nothing followed (the host at rest). Descendants of the client, if any, count as host too.
#
# MEASURE_ONLY_DISPLAY=:NN refuses to run on any other X display, and when WAYLAND_DISPLAY is set (used for the
# Xvfb proxy runs so the owner's screen is never touched).
set -euo pipefail
here=$(cd "$(dirname "$0")" && pwd)
bin=${1:-${CARGO_TARGET_DIR:-$here/target}/release/fugue-desktop-gpui}
host_bin=${2:-$here/../bin/fugue}
stream_secs=${MEASURE_STREAM_SECS:-300}
idle_secs=${MEASURE_IDLE_SECS:-30}
settle=20

if [ -n "${MEASURE_ONLY_DISPLAY:-}" ]; then
  if [ "${DISPLAY:-}" != "$MEASURE_ONLY_DISPLAY" ] || [ -n "${WAYLAND_DISPLAY:-}" ]; then
    echo "error: refusing to run: DISPLAY=${DISPLAY:-unset} WAYLAND_DISPLAY=${WAYLAND_DISPLAY:-unset}, only $MEASURE_ONLY_DISPLAY is allowed" >&2
    exit 3
  fi
fi
[ -x "$bin" ] || { echo "error: no client binary at $bin" >&2; exit 2; }
[ -x "$host_bin" ] || { echo "error: no host binary at $host_bin (task build)" >&2; exit 2; }

scratch=$(mktemp -d)
log=$(mktemp)
pids=()
host=""
app=""
# Stops what this script started. The host is waited for (bounded) so it unlinks its socket in XDG_RUNTIME_DIR before
# the scratch directory goes.
cleanup() {
  local p
  for p in "${pids[@]}"; do kill "$p" 2>/dev/null || true; done
  for p in "${pids[@]}"; do
    for _ in 1 2 3 4 5 6 7 8 9 10; do kill -0 "$p" 2>/dev/null || break; sleep 0.5; done
  done
  rm -rf "$scratch" "$log"
}
trap cleanup EXIT
# Forgets a pid that was killed and waited, so a reused pid is never signalled by the cleanup.
forget() {
  local p keep=()
  for p in "${pids[@]}"; do [ "$p" = "$1" ] || keep+=("$p"); done
  pids=("${keep[@]}")
}
# A measurement that cannot be trusted stops the script with a visible reason.
die() { echo "error: $*" >&2; exit 1; }
alive() { # alive <pid> <name>
  kill -0 "$1" 2>/dev/null && return 0
  echo "error: $2 is not running; its log was:" >&2
  if [ "$2" = host ]; then cat "$scratch/host.log" >&2; else cat "$log" >&2; fi
  exit 1
}

pss_mib() { awk '/^Pss:/ {s += $2} END {printf "%.1f", s / 1024}' "/proc/$1/smaps_rollup" 2>/dev/null || echo 0; }
cpu_ticks() { awk '{print $14 + $15}' "/proc/$1/stat"; }
# The pid and every descendant of it.
tree_pids() {
  local p=$1 c
  echo "$p"
  for c in $(pgrep -P "$p" 2>/dev/null || true); do tree_pids "$c"; done
}
tree_pss() {
  local p total=0
  for p in $(tree_pids "$1"); do total=$(awk -v a="$total" -v b="$(pss_mib "$p")" 'BEGIN {printf "%.1f", a + b}'); done
  echo "$total"
}
sum() { awk -v a="$1" -v b="$2" 'BEGIN {printf "%.1f", a + b}'; }

machine() {
  echo "== machine configuration"
  echo "cpu=$(awk -F: '/model name/ {gsub(/^ +/, "", $2); print $2; exit}' /proc/cpuinfo) ($(nproc) threads)"
  echo "ram=$(awk '/MemTotal/ {printf "%.1f GiB", $2 / 1048576}' /proc/meminfo)"
  echo "kernel=$(uname -r)"
  echo "xdg_session_type=${XDG_SESSION_TYPE:-unset} wayland_display=${WAYLAND_DISPLAY:-unset} display=${DISPLAY:-unset}"
  echo "scale=$(gsettings get org.gnome.desktop.interface text-scaling-factor 2>/dev/null || echo unreadable) (text scaling factor; GDK_SCALE=${GDK_SCALE:-unset})"
  echo "vulkan_icd=${VK_ICD_FILENAMES:-default loader}"
  if command -v vulkaninfo >/dev/null 2>&1; then
    echo "vulkan_device=$(vulkaninfo --summary 2>/dev/null | awk -F= '/deviceName/ {gsub(/^ +/, "", $2); print $2; exit}')"
  else
    echo "vulkan_device=vulkaninfo not installed (the app does not print its renderer)"
  fi
}

# Starts the client in the full-load state; $1 = FUGUE_STREAM value. Sets $app.
start_client() {
  : > "$log"
  # The switches this script sets are the only FUGUE_* the client sees; the data directory of a real host is never passed.
  env -u FUGUE_AUTOSCROLL -u FUGUE_THEME -u FUGUE_SHOTS_DIR -u SYNX_FUGUE_DATA_DIR \
    FUGUE_DEMO=1 FUGUE_LOAD=full FUGUE_STREAM="$1" FUGUE_STREAM_CAP=1 FUGUE_PERF=1 "$bin" 2> "$log" &
  app=$!
  pids+=("$app")
  sleep "$settle"
  alive "$app" client
}

machine
echo "== full load: 2 windows, 2 x (3 Session + Inbox + Accounts + Vault) = 6 sessions, 1 x 10,000-item transcript streaming, 1 large diff (2,000 lines), terminal: not applicable yet (phase 3)"

# A host binary older than the Go sources is probably stale: the host share would not be the current build's.
if [ -n "$(find "$here/.." -name '*.go' -newer "$host_bin" -not -path '*/desktop/*' -print -quit 2>/dev/null)" ]; then
  echo "warning: $host_bin is older than the newest .go file: rebuild it with go build -o bin/fugue ./cmd/fugue" >&2
fi

# The host at rest, in a scratch data directory (never the real one).
env -i HOME="$scratch" PATH="$PATH" XDG_RUNTIME_DIR="${XDG_RUNTIME_DIR:-}" SYNX_FUGUE_DATA_DIR="$scratch/data" "$host_bin" serve > "$scratch/host.log" 2>&1 &
host=$!
pids+=("$host")

start_client 1
# PSS of the descendants of the client (none in the demo; a started host would be one).
helpers() { awk -v t="$(tree_pss "$app")" -v c="$(pss_mib "$app")" 'BEGIN {printf "%.1f", t - c}'; }
# Both processes must be alive when their numbers are read: a dead pid would read as 0 MiB and understate the total.
report() {
  local client host_pss
  alive "$app" client
  alive "$host" host
  client=$(pss_mib "$app")
  host_pss=$(sum "$(tree_pss "$host")" "$(helpers)")
  echo "pss_$1: client=$client MiB host=$host_pss MiB total=$(sum "$client" "$host_pss") MiB (budget 1024)"
}
# The first-paint line and the last frame report of every window, from the perf log.
perf_lines() {
  local lines
  lines=$( { grep -E "^perf main_to_first_paint_ms" "$log" || true; for w in 0 1; do grep -E "^perf window .* win=$w\$" "$log" | tail -n 1 || true; done; } )
  [ -n "$lines" ] || die "no perf lines in the client log: the run is not valid"
  echo "$lines"
  [ "$(echo "$lines" | grep -c '^perf window')" -ge 2 ] || die "perf report missing for a window: the run is not valid"
}
echo "== streaming run"
report start
t0=$(cpu_ticks "$app"); sleep "$stream_secs"; alive "$app" client; t1=$(cpu_ticks "$app")
report "after_${stream_secs}s"
echo "cpu_streaming_percent_of_one_core=$(awk -v d=$((t1 - t0)) -v hz="$(getconf CLK_TCK)" -v s="$stream_secs" 'BEGIN {printf "%.1f", d / hz / s * 100}')"
echo "== perf (first paint of each window; last report of each window: win=0 main, win=1 second)"
perf_lines
kill "$app" 2>/dev/null || true
wait "$app" 2>/dev/null || true
forget "$app"

# Streaming off, same state: the idle cost.
start_client 0
echo "== idle run (streaming off, same state)"
report idle
t0=$(cpu_ticks "$app"); sleep "$idle_secs"; alive "$app" client; t1=$(cpu_ticks "$app")
echo "cpu_idle_percent_of_one_core=$(awk -v d=$((t1 - t0)) -v hz="$(getconf CLK_TCK)" -v s="$idle_secs" 'BEGIN {printf "%.2f", d / hz / s * 100}')  budget 1"
grep -E "^perf main_to_first_paint_ms" "$log" || die "no first-paint line in the idle run"
kill "$app" 2>/dev/null || true
wait "$app" 2>/dev/null || true
forget "$app"
