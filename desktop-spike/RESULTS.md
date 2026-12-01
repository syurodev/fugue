# Spike: Electron to host transport (throwaway, do not merge)

## 0. Status in one paragraph

Everything is built and type-checks: fakehost, both variants (A and B), the renderer
(React 19 + TanStack Virtual), the custom connect-es Transport, the bench orchestrator and the
S0-S5 scenarios. **Electron itself could not be launched on the measuring machine**, so every number
that needs a real Electron process (renderer long tasks, first-window paint, fps, input latency,
host-to-paint latency, Electron main event loop, `app.getAppMetrics()` RAM, S0 MessagePort) is
**"không đo được"** below. What was measured instead is the proxy half of both variants in plain Node
(24.16, the same V8 line Electron 45 embeds) against fakehost and against a real `fugue serve`.
Those numbers are real but they are not the gate numbers; the recommendation in section 4 is
therefore provisional until the Electron run in section 6 is done.

Why Electron did not start: Chromium aborts with `The SUID sandbox helper binary was found, but is
not configured correctly` (`node_modules/electron/dist/chrome-sandbox` is not root:4755) and the
user-namespace sandbox is unavailable (`kernel.apparmor_restrict_unprivileged_userns = 1`, no
root/sudo in this session). The only way past it from here is `--no-sandbox`, which contradicts the
brief (`sandbox: true`) and was deliberately not used. `bun run bench` reproduces the failure
(`electron exited with null; no result written`).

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

## 3. Measured numbers

### 3.1 Node-only harness (proxy halves, no Electron)

Raw files: `results/node-*.json`. "A" = connect-node proxy in a child process that forwards decoded
messages; "B" = raw relay in a child process with credit; "B-lead" = B with leading-edge flush.

**S1 snapshot** (subscribe to full snapshot received; consumer decode is a plain Node protobuf decode
and not a renderer number)

| Items | Snapshot bytes | A: received | B: received | decode (Node) |
| --- | --- | --- | --- | --- |
| 2,000 | 3,335,861 (3.2 MiB) | 107 ms | 74 ms | 16-19 ms |
| 10,000 | 16,820,940 (16.0 MiB) | 363 ms | 198 ms | 52-57 ms |

B moved 16.8 MiB through a 1 MiB credit window; proxy buffer peaked at 1.0 MiB. First-window paint and
long tasks: **không đo được**.

**S2 stream** (6 sessions x 3,000 chars/s, 12 s, 1,572 events, about 4.4 MB of stream bytes
for 18,000 chars/s of new text)

| | host to received p50 | p95 | max | proxy loop p99 raw / net | proxy CPU |
| --- | --- | --- | --- | --- | --- |
| A | 0.3 ms | 1.1 ms | 19.4 ms | 6.2 / 1.2 ms | 6.0 % |
| B (16 ms batching) | 15.8 ms | 17.2 ms | 20.2 ms | 5.8 / 0.8 ms | 2.3 % |
| B-lead (leading edge) | about 0 ms | 0.4 ms | 15.1 ms | 5.8 / 0.8 ms | 2.7 % |

Host to paint (p50/p95) and fps: **không đo được**. B stacks three frame-sized stages (utility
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
186 MiB. UI stall at 20 MB: **không đo được**. Reference cost, Node, same V8: `JSON.parse` of a 20 MB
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
flood: **không đo được**.

**S5 kill and resume** (fakehost SIGKILLs itself after 6,000 events and is restarted; 20,000 events)

| | received | duplicates | gaps | reconnect attempts | result |
| --- | --- | --- | --- | --- | --- |
| A | 20,000 | 0 | 0 | 2 | pass |
| B | 20,000 | 0 | 0 | 2 | pass |

First B run exposed a real bug found by this scenario: a connection killed mid-stream looked like a
clean end because the Connect end-stream envelope was never checked. `PortClient` now turns an EOF
without that envelope into `unavailable`.

### 3.2 Real `fugue serve` (correctness only)

`fugue serve` (repo `bin/fugue`) with a throwaway data dir, `bench/realhost-check.ts`:

* Both variants: Hello as kind `app` succeeded through the proxy; `Subscribe("host")` returned a
  snapshot (seq 1); `TranscriptPage` for an unknown session returned the host's typed `not_found`
  (B: code 5, A: `[not_found]`), which proves routing and the Hello gate.
* Both variants: `HostService/Shutdown` and, for B, `HostService/Hello` sent by the renderer were
  refused by the proxy (`not_allowlisted`) and never reached the host.
* Not exercised on the real host: S1-S4 (it has no large session to subscribe to here).

### 3.3 Not measured (needs a working Electron sandbox)

S0 (MessagePort microbench) entirely; S1 first-window paint and long tasks; S2 host-to-paint and fps;
S3 UI stall; S4 input latency; per-process RAM from `app.getAppMetrics()`; Electron main event loop
p99; CPU per Electron process; the RAM share of the transport layer; the idle RAM baseline. The code
for all of them exists (`src/renderer/scenarios.ts`, `src/main/index.ts`) but has never run, so treat it
as untested. Untested risks that the first Electron run may expose: `contextBridge` copying of
decoded messages in variant A (bigint support, deep-copy cost), whether `MessagePortMain` accepts an
ArrayBuffer transfer list (S0 records the answer), CSP and `app://` worker loading.

## 4. Gates and recommendation

"Partial" means the Node-only measurement is consistent with the gate but the gate itself is defined
on Electron and is not proven.

| Gate | A | B |
| --- | --- | --- |
| Main event loop p99 <= 10 ms, all scenarios | partial: proxy raw p99 14.9 ms in S1 (net 9.9), max 15-20 ms in S1/S3/S5 | partial: proxy raw p99 5.8-6.9 ms (net 0.8-1.9), max 10.4 ms; Electron main is off the data path by construction but not measured |
| S1 10,000 items: first window <= 500 ms, no long task > 100 ms | không đo được (full 16.8 MB decode lands on the UI thread) | không đo được (decode is off the UI thread by design) |
| S2 p95 host-to-paint <= 50 ms, 60 fps | không đo được (host-to-received p95 1.1 ms) | không đo được (host-to-received p95 17.2 ms trailing, 0.4 ms leading) |
| S3 no UI stall > 100 ms at 20 MB | không đo được | không đo được |
| S4 proxy buffer <= 16 MiB | fail by design: no flow control, RSS follows the flood (443 MiB proxy for 300 MB) | pass in Node: 1.06 MiB peak, flat RSS |
| S4 RAM stable, input latency <= 100 ms | RAM: fail (grows with flood); input latency: không đo được | RAM: pass in Node; input latency: không đo được |
| S5 order, no loss, no duplicate | pass (Node) | pass (Node) |
| Total app RAM within 1 GB, transport share | không đo được | không đo được |

**Recommendation: B (utilityProcess + MessageChannelMain + worker decode + credit), provisionally.**
The measured, Electron-independent reasons: the only variant whose buffering is bounded under a slow
consumer (S4), consistently lower proxy event-loop delay and CPU, and 2x faster large-message receive
(S1, S3). The unmeasured reasons it must still pass: the three stacked 16 ms stages must stay under the
50 ms host-to-paint gate (use the leading-edge flush, `FLUSH_MODE=leading`, if not), and the
worker-to-UI window push must not itself create long tasks. Do not treat B as validated until
section 6 is done.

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
# Electron: needs a working Chromium sandbox first, either
#   sudo chown root node_modules/electron/dist/chrome-sandbox && sudo chmod 4755 node_modules/electron/dist/chrome-sandbox
# or an AppArmor profile allowing user namespaces for this binary.
bun run bench -- --variant=B --scenario=S1            # also A, S0..S5
bun run bench -- --variant=B --scenario=S2 --p.dur=15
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
| Who holds the port / port leaks to another frame or window | Main creates a `MessageChannelMain` only on request from the top frame of the one window whose URL starts with `app://app/` (`trusted()`); the preload posts it once to its own window; the page moves it into the worker. Re-attach in the utility closes the previous port and cancels its streams, so a leaked or stale port is dead | implemented, not run |
| Page script grabbing the port from the window message | Only possible for code already running in the page; CSP `script-src 'self'`, `connect-src 'none'`, no inline script, `will-navigate` blocked, window open denied, permissions denied, no iframes (`frame-ancestors 'none'`) | implemented, not run |
| Renderer has Node or the socket | `sandbox: true`, `contextIsolation: true`, `nodeIntegration: false`; renderer never sees a path or fd; preload exposes fixed functions, not `ipcRenderer` | implemented, not run (Electron unavailable) |
| Resource exhaustion from the renderer | Max 64 concurrent streams, bounded request sizes, 64 MiB per envelope cap, credit window, HTTP/2 connection window 4 MiB | tested in Node |
| Untrusted socket (planted path) | Not done: the Go client's `DialTrusted` (private dir, owner, mode, peer uid) is not ported. To do before any real use | open |
| IPC trust in variant A | `ipcMain` handlers check `senderFrame` is the main frame at `app://app/` | implemented, not run |
| Bench hooks in production | `S0` attach in the utility is gated by `FUGUE_SPIKE_BENCH=1`; the `bench:*` and `s0:*` IPC channels must not ship | spike only |
| Secrets in logs | The proxy logs nothing and never parses payloads (B); allowlisted calls carry no secrets in the spike | by design |
