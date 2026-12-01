# Spike: Electron to host transport (throwaway, do not merge)

## 0. Status

Everything runs on Electron 45.4.1 (Chromium 156, Node 24.22.3) with `sandbox: true`,
`contextIsolation: true`, `nodeIntegration: false`; `--no-sandbox` was never used. All scenarios
S0-S5 ran for A and B (and B with leading-edge flush, "B-lead"), 3 repetitions each, medians below
(`results/electron-*-rN.json`, aggregated by `scripts/aggregate.py`). Earlier Node-only proxy
measurements are kept in section 3b. Window opened on the live Wayland session. Startup logged
`vaInitialize failed` and `'--ozone-platform=wayland' is not compatible with Vulkan`; Wayland was
not disabled, the GPU process stayed up (60 fps in every run), and the x11 / no-Vulkan workaround was
not measured because nothing in the numbers suggests the warning matters.

Electron-run bugs fixed on the way: wrong utility/preload/renderer paths (now resolved from
`app.getAppPath()` and launched as `electron .`), preload posted the port with target origin `"*"`
(now `app://app`), an idle-baseline window was added, S0 passed `undefined` instead of `[]` as the
transfer list.

## 1. Machine

| Item | Value |
| --- | --- |
| CPU | 12th Gen Intel Core i5-1235U, 12 threads (2P + 8E) |
| RAM | 30 GiB total; 18 GiB already in use by other work during the runs (noisy machine) |
| GPU | Intel Iris Xe (Alder Lake-UP3 GT2) |
| OS / kernel | Ubuntu 26.04.1, Linux 7.0.0-44 |
| Session | GNOME on Wayland (`XDG_SESSION_TYPE=wayland`), eDP-1 1920x1080@60, scale 1.25 |
| Runtimes | Node 24.16.0, Bun 1.4.5, Go 1.27.4, Electron 45.4.1 (pinned; see note) |

Electron 45.4.1 is the newest 45.x that satisfies `minimumReleaseAge` (7 days); 45.5.0 was published
6 days before the run and Bun refused it. Same reason for `@tanstack/react-virtual` 3.14.27.

## 2. What was built (all under `desktop-spike/`)

* `fakehost/` (own `go.mod`, `replace ../../`): real `fugue.host.v1` (Hello, Subscribe),
  `TranscriptService.TranscriptItem`, `WorkspaceService.ReadWorkspaceFile` on a unix socket, h2c.
  Hello is required per connection and only client kind `app` is accepted. Control is by topic query
  string (`transcript:s?items=10000&cps=3000&dur=15`, `flood?bytes=..`, `seq?total=..`) plus flags
  (`--crash-after N` SIGKILLs itself, `--incarnation`, defaults). Each delta carries its send time
  (`view.title = "ts:<ms>"`; the snapshot uses `session_state`). Go tests: Hello gating, exact cursor
  resume, blob size.
* Variant A: `src/main/proxyA.ts` (connect-node, h2c over the socket, decodes everything) +
  `ipcMain/ipcRenderer` in `src/main/index.ts` and `src/preload`.
* Variant B: `src/utility/proxy.ts` (raw `node:http2` over the socket, Hello done by the proxy,
  raw Connect bytes, 16 ms / 64 KiB batching, credit based pause/resume of the HTTP/2 stream),
  `MessageChannelMain` brokered by main, `src/renderer/worker.ts` (envelope reassembly, protobuf decode,
  transcript model, compact window of rows to the UI thread), `src/shared/portclient.ts` (the credit
  client, identical in the worker and in the Node harness).
* Renderer: `src/renderer/transport.ts` is a custom connect-es `Transport` over an `RpcLink`; scenario
  code uses `createClient(HostService, transport)` etc. from `buf generate` + `protoc-gen-es` output in
  `src/gen` (`scripts/gen.sh`, own `buf.gen.yaml`; the repo's `buf.gen.yaml` is untouched).
* Bench: `bench/run.ts` (Electron), `bench/node-harness.ts` + `bench/proxy-child.ts` (Node only),
  `bench/realhost-check.ts` (real `fugue serve`). Results as JSON in `results/`.
* Tests: `bun test src` (envelope reassembly at every split, allowlist) and `go test` in `fakehost`.

### Assumptions (nobody could be asked)

1. Synthetic item size: about 1.7 KB average (long tail up to about 8 KB, as the host truncates views).
   A real session may differ; sizes scale linearly.
2. Deltas follow the proto comment (each delta is the complete latest text of the item), emitted every
   50 ms per session. One topic per session carries both items and deltas (the real host uses
   `transcript:` and `transcript-delta:`); the byte volume is the same.
3. Event loop numbers use `monitorEventLoopDelay({resolution: 5})`, whose floor is the 5 ms timer
   resolution. Columns show raw p99 and net (raw - 5 ms).
4. In the Node harness the "renderer" is one Node process and the hop proxy-to-consumer is Node IPC
   with structured-clone serialization. It models copy and copy-count, not Chromium's Mojo IPC.
5. Latency uses `Date.now()` (integer ms) against a Go microsecond stamp, so values near 0 are
   within +-1 ms.
6. Variant A has no flow control towards the renderer by design ("simple"). Its buffering is therefore
   reported through RSS, not a queue counter.
7. The proxy checks the socket is a path the user gives; it does not repeat the Go client's
   `DialTrusted` owner/mode/SO_PEERCRED validation (see section 5). The host still does the real uid check.

## 3. Electron results (median of 3)

Main-process loop delay is `monitorEventLoopDelay({resolution: 5})`: the floor is 5 ms, so 6.0 means
about 1 ms of real delay. RAM is `app.getAppMetrics()` workingSet summed over all Electron processes;
"idle" is the app with the window loaded and no load, 2.5 s before each scenario.

**Idle baseline and the transport's share of RAM**

| | Total idle | Browser (main) | Renderer (Tab) | Utility | GPU |
| --- | --- | --- | --- | --- | --- |
| A | 586 MiB | 238 | 104 | 82 (Chromium network service) | 163 |
| B | 706 MiB | 238 | 111 | 195 (network service + our utility process) | 163 |

B's idle cost is about +120 MiB (the extra utility process, +113) and about +7 MiB in the renderer
for the worker. Under load, B's utility grows at most about 70 MiB (S3, 20 MB messages); A's
Browser grows 40-100 MiB and A's renderer 80-340 MiB (S4 300 MB: 446 MiB peak).

**S0 MessagePort / IPC microbench** (MB/s; synthetic bursts, not an app workload)

| Path | 1 KiB | 64 KiB | 1 MiB | 8 MiB |
| --- | --- | --- | --- | --- |
| A: ipc invoke echo, round trip | 13 | 194 | 226 | 250 |
| A: webContents.send main to renderer | 189 | 1,204 | 1,948 | 1,773 |
| B: utility to worker (MessageChannelMain), copy | 154 | 785 | 885 | 946 |
| B: utility to worker, ArrayBuffer transfer | unsupported | unsupported | unsupported | unsupported |
| B: worker to UI thread, copy | 291 | 1,353 | 1,810 | 2,063 |
| B: worker to UI thread, transfer | 267 | 8,449 | 80,000 | 116,364 |

`MessagePortMain.postMessage` rejects an ArrayBuffer in the transfer list ("Port at index 0 is not a
valid port"; with an empty list it is a copy), so the utility to renderer hop always copies, at about 0.9
GB/s. The transfer only pays on the in-renderer worker to UI hop. During A's 8 MiB bursts the Electron
main loop p99 was 20.5 ms (max 102 ms), the only case where main left the gate; B main stayed at 6.0.

**S1 snapshot** (subscribe to first window painted; long tasks on the UI thread)

| Items | Bytes | A first window | B first window | B-lead | Long task > 50 ms (A/B) |
| --- | --- | --- | --- | --- | --- |
| 2,000 | 3.2 MiB | 136 ms | 129 ms | 128 ms | none / none |
| 10,000 | 16.0 MiB | 422 ms | 267 ms | 250 ms | none / none |

fps 59-61 in all runs. Main loop p99 5.9-6.0 (max 19 ms A, 6 ms B).

**S2 stream** (6 sessions x 3,000 chars/s, 15 s, about 1,960 deltas)

| | host to received p50 / p95 | host to paint p50 / p95 / max | fps | frames > 33 ms | long task | input p95 |
| --- | --- | --- | --- | --- | --- | --- |
| A | 1.3 / 1.9 ms | 21.3 / 24.5 / 27.2 ms | 60.1 | 0 | none | 15.8 ms |
| B (16 ms trailing) | 16.9 / 17.9 ms | 49.8 / **52.9** / 67.8 ms | 60.1 | 0 | none | 15.7 ms |
| B-lead (leading edge) | 0.6 / 1.1 ms | 29.5 / 46.6 / 50.3 ms | 60.1 | 0 | none | 15.8 ms |

As predicted, B's stacked 16 ms stages (utility flush, worker window push, rAF) push p95 over the 50
ms gate; leading-edge flush brings it back under, with 3.4 ms of headroom.

**S3 large blobs** (median of 5 per run; long tasks none in any run)

| Payload | A | B | B-lead | Max input latency during load (A / B) |
| --- | --- | --- | --- | --- |
| content_json 1 MB | 29 ms | 15 ms | 18 ms | 16.3 / 13.5 ms |
| content_json 5 MB | 113 ms | 67 ms | 68 ms | 19.6 / 14.4 ms |
| content_json 20 MB | 421 ms | 244 ms | 242 ms | 31.4 / 16.5 ms |
| file 1 MiB | 27 ms | 15 ms | 15 ms | 16.3 / 12.9 ms |

Main loop max during S3: A 34.8 ms (p99 6.3), B 6.2 ms. Reference: `JSON.parse` of the 20 MB blob on the
renderer main thread would cost about 30 ms; the scenario does not parse it.

**S4 flood** (consumer deliberately slow: 4 MiB/s for 50 MB, 8 MiB/s for 300 MB; 3 reps each)

| Run | Input latency p50 / p95 / max | Long task | Proxy buffer (B, peak) | Renderer (Tab) peak | Total WS peak / end |
| --- | --- | --- | --- | --- | --- |
| A 50 MB | 9.9 / 18.2 / 23.4 ms | none | not accounted | 186 MiB | 686 / 664 MiB |
| B 50 MB | 10.1 / 18.5 / 22.9 ms | none | 1.06 MiB | 237 MiB | 858 / 795 MiB |
| A 300 MB | 9.2 / 17.0 / 20.2 ms | none | not accounted | **446 MiB** | **987** / 707 MiB |
| B 300 MB | 9.4 / 17.4 / 20.7 ms | none | 1.06 MiB | 250 MiB | 874 / 768 MiB |

In B, RAM is flat (renderer 250 MiB, utility 253 MiB) however long the flood runs. In A, renderer
RAM follows the flood (186 MiB at 50 MB, 446 MiB at 300 MB); main stayed near 276-296 MiB and the
UI stayed responsive because the main thread was not blocked, but the growth is unbounded and 300 MB
already brings the total to 987 MiB.

**S5 kill and resume**: A and B, all 3 reps: 20,000/20,000, 0 duplicates, 0 gaps, 2 reconnect
attempts (one while the host was still down).

**Main loop p99 (Electron main), every scenario**: A 5.9-6.4 ms except S0 (20.5); B 5.9-6.4 ms. Max
spikes: A 19 ms (S1), 35 ms (S3), 10 ms (S4); B at most 8.4 ms. Utility loop p99 5.6-6.8 ms.

**CPU** (average per process, percent of one core, over each run): A Browser 0.7-5 % (S5 reconnect 4.7),
renderer 0.6-1.2 %; B Browser 0.2-0.3 %, utility 0.3-1 %, renderer 0.9-2.4 %. Idle is about 0.2 % everywhere.

## 3b. Node-only harness (kept for reference)

### 3b.1 Node-only harness (proxy halves, no Electron)

Raw files: `results/node-*.json`. "A" = connect-node proxy in a child process that forwards decoded
messages; "B" = raw relay in a child process with credit; "B-lead" = B with leading-edge flush.

**S1 snapshot** (subscribe to full snapshot received; consumer decode is a plain Node protobuf decode
and not a renderer number)

| Items | Snapshot bytes | A: received | B: received | decode (Node) |
| --- | --- | --- | --- | --- |
| 2,000 | 3,335,861 (3.2 MiB) | 107 ms | 74 ms | 16-19 ms |
| 10,000 | 16,820,940 (16.0 MiB) | 363 ms | 198 ms | 52-57 ms |

B moved 16.8 MiB through a 1 MiB credit window; proxy buffer peaked at 1.0 MiB. First-window paint and
long tasks: (Electron: see section 3).

**S2 stream** (6 sessions x 3,000 chars/s, 12 s, 1,572 events, about 4.4 MB of stream bytes
for 18,000 chars/s of new text)

| | host to received p50 | p95 | max | proxy loop p99 raw / net | proxy CPU |
| --- | --- | --- | --- | --- | --- |
| A | 0.3 ms | 1.1 ms | 19.4 ms | 6.2 / 1.2 ms | 6.0 % |
| B (16 ms batching) | 15.8 ms | 17.2 ms | 20.2 ms | 5.8 / 0.8 ms | 2.3 % |
| B-lead (leading edge) | about 0 ms | 0.4 ms | 15.1 ms | 5.8 / 0.8 ms | 2.7 % |

Host to paint (p50/p95) and fps: (Electron: see section 3). B stacks three frame-sized stages (utility
flush 16 ms, worker window push 16 ms, rAF up to 16.7 ms); with trailing batching that is a
worst case near the 50 ms gate before decode time, which is why B-lead exists. It must be measured in
Electron.

**S3 large blobs** (median of 5; receive-complete time at the consumer)

| Payload | A | B | Proxy loop p99 raw A / B (whole S3 run) |
| --- | --- | --- | --- |
| content_json 1 MB | 35 ms | 16 ms | 7.98 / 6.89 ms |
| content_json 5 MB | 137 ms | 60 ms | |
| content_json 20 MB | 405 ms (max 467) | 201 ms (max 211) | max loop delay 19.7 / 10.4 ms |
| file 1 MiB | 24 ms | 10 ms | |

RSS during S3: A proxy 82 to 164 MiB, consumer 69 to 244 MiB; B proxy 88 to 165 MiB, consumer 91 to
186 MiB. UI stall at 20 MB: (Electron: see section 3). Reference cost, Node, same V8: `JSON.parse` of a 20 MB
string takes 45 ms (+8 ms UTF-8 decode); 5 MB takes 12 ms. Not a renderer number.

**S4 flood** (consumer deliberately slow at 4 MiB/s for 50 MB, and 8 MiB/s for 300 MB)

| Run | Bytes buffered at proxy (peak) | Proxy RSS start/max/end | Consumer RSS start/max/end |
| --- | --- | --- | --- |
| B 50 MB | 1.06 MiB (accounted) | 67 / 111 / 109 MiB | 63 / 90 / 90 MiB |
| A 50 MB | not accounted | 98 / 158 / 158 MiB | 74 / 113 / 113 MiB |
| B 300 MB | 1.06 MiB (accounted) | 69 / 164 / 163 MiB (flat after 6 s) | 66 / 129 / 128 MiB |
| A 300 MB | not accounted | 100 / 443 / 443 MiB | 75 / 344 / 344 MiB |

A reads the whole flood ahead of the consumer (RSS grows with the flood, roughly 2x its size across
the two processes); B stays flat because the HTTP/2 stream is paused. UI input latency during the
flood: (Electron: see section 3).

**S5 kill and resume** (fakehost SIGKILLs itself after 6,000 events and is restarted; 20,000 events)

| | received | duplicates | gaps | reconnect attempts | result |
| --- | --- | --- | --- | --- | --- |
| A | 20,000 | 0 | 0 | 2 | pass |
| B | 20,000 | 0 | 0 | 2 | pass |

First B run exposed a real bug found by this scenario: a connection killed mid-stream looked like a
clean end because the Connect end-stream envelope was never checked. `PortClient` now turns an EOF
without that envelope into `unavailable`.

### 3b.2 Real `fugue serve` (correctness only)

`fugue serve` (repo `bin/fugue`) with a throwaway data dir, `bench/realhost-check.ts`:

* Both variants: Hello as kind `app` succeeded through the proxy; `Subscribe("host")` returned a
  snapshot (seq 1); `TranscriptPage` for an unknown session returned the host's typed `not_found`
  (B: code 5, A: `[not_found]`), which proves routing and the Hello gate.
* Both variants: `HostService/Shutdown` and, for B, `HostService/Hello` sent by the renderer were
  refused by the proxy (`not_allowlisted`) and never reached the host.
* Not exercised on the real host: S1-S4 (it has no large session to subscribe to here).

## 4. Gates and recommendation

| Gate | A | B (16 ms trailing) | B-lead |
| --- | --- | --- | --- |
| Main loop p99 <= 10 ms, every scenario | pass in S1-S5 (5.9-6.4); **fail in S0** (20.5, synthetic 8 MiB bursts) | pass (5.9-6.4) | pass |
| S1 10,000 items: first window <= 500 ms, no long task > 100 ms | pass: 422 ms, none | pass: 267 ms, none | pass: 250 ms, none |
| S2 p95 host to paint <= 50 ms, 60 fps | pass: 24.5 ms, 60.1 fps | **fail: 52.9 ms**; 60.1 fps | pass: 46.6 ms (thin margin); 60.1 fps |
| S3 no UI stall > 100 ms at 20 MB | pass: no long task, input max 31 ms (main loop max 35 ms) | pass: no long task, input max 17 ms | pass |
| S4 proxy buffer <= 16 MiB | not accounted; renderer holds the read-ahead (446 MiB at 300 MB) | pass: 1.06 MiB | pass |
| S4 RAM stable, input <= 100 ms | RAM **grows with the flood**; input p95 17 ms (pass) | RAM flat; input p95 17.4 ms (pass) | same as B |
| S5 order, no loss, no duplicate | pass | pass | pass |
| Total RAM within 1 GB at full load | pass but thin: peak 987 MiB (S4 300 MB), idle 586 | pass but thin: peak 974 MiB (S3); idle 706 | peak 976 MiB |
| RAM caused by the transport layer | no extra process; renderer and main buffers grow with the flood | +120 MiB idle (utility process), up to +70 MiB under load | same |

**Recommendation: B with leading-edge flush (B-lead), by a small margin, and only for the stated
risk.** The Electron numbers do not show A failing on the daily-loop loads (S1, S2, S3, S5): it is
in fact faster to paint (24.5 vs 46.6 ms p95) and 120 MiB lighter at idle. B-lead is chosen because the
worry is the host pushing too much: A has no bound on buffering (renderer RAM 186 to 446 MiB as the flood
goes from 50 to 300 MB, and it reached 987 MiB), its Electron main lost the 10 ms gate under bursts
of 8 MiB messages and spiked to 35 ms on a 20 MB blob, and large messages arrive 1.7x slower
(421 vs 244 ms). B-lead keeps the renderer, utility and main flat and takes main off the data path.
Costs to accept: +120 MiB idle, and p95 host to paint with only 3.4 ms of headroom. Trailing 16 ms
batching is rejected (fails S2). The alternative is A plus host changes 1-3 in section 5 (tail snapshot,
delta coalescing, SendMaxBytes) plus a renderer ack in A's IPC; that would bound A's buffering at lower
RAM and is a legitimate choice if +120 MiB matters more than a hard bound.

Not measured: Vulkan/x11 workaround; runs longer than 40 s; a multi-GB flood; real-host S1-S4
(the real host has no large session here); packaged (non-dev) Electron; other display scales.

## 5. Host changes needed (proposals only, nothing in `internal/`, `pkg/`, `proto/` was touched)

| # | Change | Evidence |
| --- | --- | --- |
| 1 | Paginate the transcript snapshot: send a tail window (for example the last 200 items) and load older items with the existing `TranscriptPage(before_sequence)` | Snapshot size is linear: 2,000 items = 3.2 MiB, 10,000 = 16.0 MiB in a single message, which is also bigger than any sane credit window, so one message occupies the whole pipe and cannot be paced (B had to credit partial envelopes to avoid a stall). A 200-item tail window is 10x to 50x smaller |
| 2 | Coalesce or send increments for deltas at the host | 6 sessions x 3,000 chars/s of new text (about 18 KB/s) cost about 365 KB/s on the wire because each delta carries the full text so far: roughly 20x amplification, and the number grows with item length |
| 3 | `connect.WithSendMaxBytes` on `Subscribe` and a per-message cap | Today only `WithReadMaxBytes` is set. A 20 MB unary response grew the proxy RSS about 80 MiB and the consumer about 175 MiB (S3); a single message also defeats credit based pacing |
| 4 | Move the non-transcript JSON topics to proto | The proxy cannot bound or validate an opaque `payload`, and every consumer needs `JSON.parse` on the hot path. Not measured on this machine beyond the reference parse cost (20 MB = 45 ms in Node); treat as a design argument, not a proven number |
| 5 | Lazy `content_json`: keep it out of lists, fetch on demand, ideally ranged | S3: 20 MB takes 201 ms (B) to 405 ms (A) to arrive and about 45 ms to parse; 1 MB takes 16 to 35 ms. The UI should never need the whole blob to render a row |
| 6 | Confirm a stalled `stream.Send` cannot hold a core lock; evict slow subscribers with `resync_required` as host-api section 6 already says | B deliberately lets HTTP/2 flow control hold the host (S4: 50 and 300 MB held at about 1 MiB buffered). That is only safe if the real handler goroutine blocking in `Send` never blocks a transaction. Not checkable against fakehost |

## 6. How to rerun

```
cd desktop-spike
bun install
bun run scripts/gen.sh                       # only if protos change
(cd fakehost && go build -o ../bin-fakehost .)
# Electron needs a working Chromium sandbox: chrome-sandbox must be root:root 4755, or an AppArmor profile; never --no-sandbox. e.g.
#   sudo chown root node_modules/electron/dist/chrome-sandbox && sudo chmod 4755 node_modules/electron/dist/chrome-sandbox
# or an AppArmor profile allowing user namespaces for this binary.
bun run bench -- --variant=B --scenario=S1            # also A, S0..S5
bun run bench -- --variant=B --scenario=S2 --p.dur=15
FLUSH_MODE=leading bun run bench -- --variant=B --scenario=S2
./scripts/matrix.sh && python3 scripts/aggregate.py     # 3 reps of everything
# Node-only (works everywhere):
bun run bench:node -- --variant=B --scenario=S4 --mb=300 --rate=8
FLUSH_MODE=leading bun run bench:node -- --variant=B --scenario=S2
bun test src && (cd fakehost && go test -race -shuffle=on -count=1 ./...)
```

Electron results are written to `results/electron-<variant>-<scenario>.json`, Node results to
`results/node-*.json`. The main process adds event loop delay (p50/p99/max), per-process working set
and CPU from `app.getAppMetrics()`; the utility reports its own loop delay and buffered bytes.

## 7. Proxy security

| Risk | Handling | Status |
| --- | --- | --- |
| Renderer calls an arbitrary service or method (vault, shutdown, heavy slot) | Allowlist of 5 procedures with kind (unary or stream) and request size limit, enforced in the proxy (utility for B, main for A), never in the renderer. `Hello`, `Shutdown`, `AcquireHeavySlot` are not listed | tested (`allowlist.test.ts`; real host check refused Shutdown and Hello) |
| Renderer sends Hello with another client kind | Proxy sends Hello itself with a fixed kind `app`; renderer Hello is refused | tested on real host |
| Authorization in the client | Not done: the host still decides (AGENTS.md); the allowlist only narrows the surface | by design |
| Who holds the port / port leaks to another frame or window | Main creates a `MessageChannelMain` only on request from the top frame of the one window whose URL starts with `app://app/` (`trusted()`); the preload posts it once to its own window; the page moves it into the worker. Re-attach in the utility closes the previous port and cancels its streams, so a leaked or stale port is dead | implemented; ran under Electron (port flow worked in B S0-S5) |
| Page script grabbing the port from the window message | The preload posts with the exact origin `app://app`, not `*`. Only possible for code already running in the page; CSP `script-src 'self'`, `connect-src 'none'`, no inline script, `will-navigate` blocked, window open denied, permissions denied, no iframes (`frame-ancestors 'none'`) | implemented; ran under Electron (port flow worked in B S0-S5) |
| Renderer has Node or the socket | `sandbox: true`, `contextIsolation: true`, `nodeIntegration: false`; renderer never sees a path or fd; preload exposes fixed functions, not `ipcRenderer` | implemented; ran with those settings in every Electron run |
| Resource exhaustion from the renderer | Max 64 concurrent streams, bounded request sizes, 64 MiB per envelope cap, credit window, HTTP/2 connection window 4 MiB | tested in Node |
| Untrusted socket (planted path) | Not done: the Go client's `DialTrusted` (private dir, owner, mode, peer uid) is not ported. To do before any real use | open |
| IPC trust in variant A | `ipcMain` handlers check `senderFrame` is the main frame at `app://app/` | implemented; ran under Electron (port flow worked in B S0-S5) |
| Bench hooks in production | `S0` attach in the utility is gated by `FUGUE_SPIKE_BENCH=1`; the `bench:*` and `s0:*` IPC channels must not ship | spike only |
| Secrets in logs | The proxy logs nothing and never parses payloads (B); allowlisted calls carry no secrets in the spike | by design |
