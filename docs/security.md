# Security notes

Accepted risks and trust boundaries of the running host. The design pages in base-doc decide
the model; this page records what the implementation relies on and what it does not cover.
An item here is a known limit, not a bug to fix without a design change.

## 1. Host API principals

| Principal | How it is established | What it may do |
| --- | --- | --- |
| `local` | A connection on the private socket whose peer UID is the host's user, after `Hello` | Every RPC: answer approvals, vendor sessions, workspaces, shutdown |
| `session` | A connection that calls `fugue.sessiontools.v1` `Attach` with a live session token | `ListTools` and `CallTool` of that session and role; every other RPC is denied typed |

- The UID check proves "the same OS user", not "the Fugue app". A process of the same user can
  already read the data directory, so this is the accepted model (`host-api §7`).
- A connection is one principal for its whole life. A session connection cannot say `Hello`,
  and a connection that said `Hello` cannot attach a token.

## 2. Session tokens

- 256 bits from the host's randomness port, one per spawned vendor session, bound to the
  session ID and role.
- The host keeps only the SHA-256 hash, in memory. The clear token exists in the environment of
  the vendor process (`FUGUE_SESSION_TOKEN`), which `fugue mcp-bridge` inherits. It is never
  in argv, a file, a log line, an error or an audit record.
- Revoked when the session's actor stops (close, process exit, failure), when the session is
  purged, when a spawn fails, and when the host stops. Revocation also ends every connection
  that attached with the token.
- The token is readable by any process of the same user that can read the vendor process's
  environment. It opens only Fugue's own tools of that session, and each call still passes the
  interaction policy (`vendor-runtime` VR-13), so this matches the `local` trust model above.

## 3. Vendor processes and the local principal (Q-41 A)

A vendor CLI runs as the host's user, so without a further rule it could connect to the
socket, say it is the desktop app and answer its own approval requests. The host therefore
records the peer PID when it accepts a connection (`SO_PEERCRED` on Linux, `LOCAL_PEERPID` on
macOS) and refuses `Hello` when that process belongs to a live vendor session:

- Linux with a systemd user scope: the PID is listed in the session scope's `cgroup.procs`.
- macOS, and Linux without a scope: the PID is in the session's descendant tracker, after a
  fresh scan of the process table that follows parent links and the leader's process group.

The check fails closed: an unknown peer PID, an unreadable scope or process table, and a PID
missing from the table all deny the local principal. The `session` principal is not affected.

**The descendant sweep.** Without a scope one loop, shared by every tracked tree of the host,
reads the process table every 100 ms. It runs only while a tree is tracked. A tree is tracked from
spawn until it is verified empty (leader reaped, process group empty, no tracked process alive) or
the host stops, not merely until the command or the session that spawned it ends (FUG-588). On
Linux the sweep lists `/proc` and reads only the processes it has not settled yet, and skips the
listing while the kernel's fork count in `/proc/stat` is unchanged; on macOS it is one
`kern.proc.all` call. Every two seconds the settled processes are read again, except for a table that
holds only trees the peer check never consults (language servers, tracked so that Stop reaches
their descendants). The peer check, stop and the empty check read the whole table themselves. A
record is dropped only when its process, asked again, is gone or its pid belongs to another. A
table that cannot be read denies the peer and keeps the tree.

A process counts as live while any of its threads runs. Linux shows the main thread's state, so a
process whose main thread alone exited reads as a zombie and is kept by its thread count. XNU
makes a process a zombie only when its last thread exits, so macOS needs no such rule (read from
XNU's behaviour, not tested on a Mac).

**Residual risk.** Where membership comes from the process table (macOS, and Linux without a
systemd user scope), a vendor descendant that leaves the session's process group and loses
its parent (for example a double fork with `setsid`) between two sweeps (100 ms) is
re-parented to the init process before the host has seen it under a tracked parent. The host
no longer recognizes it as a vendor process and it can become a local principal. The window is
longer when a sweep itself is delayed (a loaded or suspended machine). Linux with a
scope has no such gap. Closing it on macOS needs kernel-level containment and is out of
stage A.

The Rust host (`fugue-hostd`) on Linux adopts such orphans (FUG-655, `docs/ports.md`): while
it runs, none of its descendants is accepted as a local principal, so the gap above is left
for what outlives it, a host that was killed or a command that forged the mark of the host's
own commands. Its macOS build has the gap.

Related limits of the same mechanism:

- The check runs at `Hello`. A local client that was accepted keeps its principal.
- A process that stays in a tree (a daemon a tool started) keeps the sweep running for the
  host's lifetime.
- Ended or failed sessions stay retained in the peer check until their stop proof proves the
  tree empty or a later check observes no live members (when stop failed or proof is unknown
  without a verifiable empty tree, they stay retained for the host's lifetime).
- A continuous stream of spawns can make the local peer check wait up to the 5 s cap and deny
  (fail closed); affected local clients retry `Hello`.

## 4. Vault unlock backoff and recovery key display

- **Unlock backoff.** After three free failed unlock attempts (`Unlock` or `UnlockWithRecovery`),
  the host imposes an exponential backoff (`2 s` doubling up to a `60 s` cap) computed against its
  injected `clock.Clock`. The failure count and deadline live in memory (`VaultService`) and reset
  when the host restarts; Argon2id key derivation remains the primary brute-force slowdown layer.
  Concurrent unlock attempts do not bypass backoff or queue behind Argon2: `attemptMu.TryLock()`
  holds the sequence across `checkBackoff → KDF → record/reset`, immediately rejecting overlapping
  attempts with `vault.rate_limited`.
- **UI recovery key copy.** The desktop app keeps the one-time recovery key as a `Uint8Array` and
  zeroes it when the screen is dismissed or replaced (`replaceRecoveryKey`). The text shown on
  screen cannot be zeroed: `RecoveryKeyPanel` decodes the bytes into a JavaScript string and
  renders it as a DOM text node, and both stay in the renderer until garbage collection.

## 5. Remote images in the transcript (FUG-549)

A message can show an image from an https address. The GPUI client has no HTTP stack; it asks the host
(`TranscriptService.ReadRemoteImage`), so one policy covers every client. The address is data from a
message, never a claim to trust: the host fetches it only if it classifies as a remote, allowed image
(`internal/urlpolicy`) and a message of that session's stored transcript shows it that way. A locked vault
refuses the read. `internal/remoteimage` then fetches with these limits:

- https only, to a public host (reserved, documentation, benchmarking, Teredo and local-use ranges are
  refused as well). The address is checked again on the final IP address of every connection,
  after DNS, through a dial `Control` hook (loopback, private, link-local, CGNAT, multicast, unspecified,
  IPv4-mapped IPv6 and NAT64 of those, and `0.0.0.0/8`). A name that resolves to a private address is
  refused, whatever it looked like.
- Every redirect is checked again, as an address and at the dial, and at most 3 are followed. No proxy from
  the environment, no cookies, no credentials, and no `Referer` or `Origin` on a redirect hop; one fixed `User-Agent` with
  nothing of the user.
- 10 seconds in total, a 10 MiB body, 4 fetches at once in the host, and 60 network fetches per session per
  minute (a cached image costs none), one fetch shared by callers that ask for the same address, and a
  failed address remembered for a minute. A fetch that finds no free slot within 2 seconds is turned away.
- The type comes from the bytes: PNG, JPEG, GIF or WebP only, never SVG and never `Content-Type`. The size
  (16384 px per side, 50 megapixels) is read from the header; the pixels are never decoded.
- A byte-bounded in-memory cache (64 images or 32 MiB, 10 minutes) serves a repeated read. Nothing is
  written to disk, and no address or image bytes reach a log or an error message.

The host checks each read against the images the session's messages show: the rows projection records
the remote, allowed addresses it annotates (at most 512 per session, dropped when the session closes), and
only a miss scans the newest 2000 stored messages. A miss is remembered for a minute.

Remote images are click-to-load. The client never fetches a remote image until the user clicks it; the host
words the click (`load_label` names the host only, `load_tooltip` says the image is fetched from that host
and that it learns the IP address and the time). Accepted residual risk: an address chosen by the agent or by
a document can tell its host that this user opened the image, from which IP address and when, and it can
carry data in its path or query. The click, the host-only label, the public-host and https rules and the
absence of cookies, referrers and credentials limit this; they do not remove it.
