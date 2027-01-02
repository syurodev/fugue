# Ports

Porting rules and provenance for packages copied from `syurodev/dev-kit`.

1. Copy only what is needed, one small package and one PR at a time.
2. Record the original path, DevKit commit SHA, and what was dropped or changed on this page.
3. Remove DevKit dependencies and identifiers, including Wails, `bridge`, `app`, `AppService`,
   `DEVKIT_*` variables and the DevKit name.
4. Run the same quality gates as for new code. Do not add a `nolint` to get a port through.
5. Before making changes, capture the original code's output in vector tests. These tests must
   pass after the port. Keep the original vectors.
6. Record changes in behavior or format in an ADR.
7. Ports of `crypto`, `vault` and `sandbox` need the user's approval.

Source repository state: `b3c8ff5df42e6fc58c1cd8077dddd278fc7dd84e` (`feat(harness): enforce
exact and metadata closure contracts (#419)`).

## `internal/crypto` (F1.1)

| | |
| --- | --- |
| Original | `internal/crypto` (`aead.go`, `envelope.go`, `kdf.go`, `keyring.go` and their tests) |
| dev-kit commit | `b3c8ff5df42e6fc58c1cd8077dddd278fc7dd84e` |
| Wire and storage format | Unchanged: envelope v2 JSON, canonical associated data `type NUL id NUL key`, XChaCha20-Poly1305, Argon2id with the same bounds and default cost, keyring v1 JSON |
| Vector tests | `vectors_test.go` and `testdata/keyring.json`: envelopes, derived keys and a whole keyring produced by the original code from a fixed random stream and a fixed key. `TestSealMatchesTheOriginalVector`, `TestSealOfEmptyPlaintextMatchesTheOriginalVector`, `TestDeriveKeyMatchesTheOriginalVectors`, `TestNewKeyringMatchesTheOriginalVector`, `TestTheOriginalKeyringStillUnlocks` |

Changed, without changing what is accepted or produced:

- Errors are `errcode` errors with stable codes instead of ad hoc strings. A wrong password, a
  wrong recovery key, a wrong AEAD key, a changed record identity and a tampered envelope are
  `permission_denied`; malformed envelopes, associated data or KDF parameters are
  `invalid_argument`; a failing random source is `internal`.
- Randomness is read from an `io.Reader` parameter of unexported twins (`sealV2`,
  `newKDFParams`, `newKeyring`, `changePassword`); the exported functions pass `crypto/rand`.
  The original read `crypto/rand` directly, so its output could not be fixed in a test.
- `SealV2` returns a zero `Envelope` with the error when the ciphertext would exceed
  `MaxCiphertextBytes`; the original returned the envelope next to the error.
- Redundant checks were merged: the repeated version and algorithm checks in `OpenWithAD`,
  `open` and `Validate` are one `Validate`, and the empty-salt check is covered by the salt
  length bound. The same inputs are accepted and rejected.
- `OpenWithAD` and `Envelope.Validate` take a pointer (`gocritic` `hugeParam`: an `Envelope` is 88 bytes); a nil envelope is rejected as `invalid_argument`.
- `AlgorithmAES256GCM` is not carried over: the original defined it only to reject it.
- DevKit wording ("sync wire limit") is removed from comments.

## `internal/crypto` to `core/crates/crypto` (FUG-601)

Port to Rust approved by the owner on 2026-12-24 (rule 7).

| | |
| --- | --- |
| Original | `internal/crypto` of this repository |
| Stored format | Unchanged, byte for byte: envelope v2 JSON with Go's string escapes, associated data `type NUL id NUL key`, XChaCha20-Poly1305, Argon2id with the same bounds and default cost, keyring v1 |
| Vector tests | `core/crates/crypto/testdata/parity.json`, recorded from `internal/crypto` with the original `internal/crypto/testdata/keyring.json` in it: `sealing_writes_the_bytes_go_writes`, `creating_and_rewrapping_a_keyring_writes_the_bytes_go_writes`, `the_original_keyring_unlocks_and_reproduces`, `derived_keys_match_go_across_the_parameters`, `stored_envelopes_are_refused_where_go_refuses_them`, `stored_keyrings_are_refused_where_go_refuses_them` |

Changed:

- Stored JSON is read more strictly than Go reads it (ADR 0006).
- Keys and plaintext are returned as `redact::Secret`; passwords are byte slices the caller owns.
  Randomness is the injected `ids::Random`.
- The `Bytes` and `string` twins of the Go API are one function each; `DefaultKDFParams` is not exported.
- Argon2id runs its lanes one after another, so a derivation takes longer than in Go.

## `internal/storage` to `core/crates/storage` (FUG-603)

| | |
| --- | --- |
| Original | `internal/storage` of this repository; `internal/storage/migrations/*.sql` stays the one source for both hosts |
| Stored format | Unchanged: `fugue.db`, `fugue.lock`, `schema_migrations`, `exec_host` |
| Vector tests | `core/crates/storage/src/tests` (schema, lock, newer schema, and what the Go host wrote) |

Changed:

- Opening is stricter than in Go (ADR 0008).
- A queued call runs and may commit after its caller is gone, where Go cancels it with the context; a
  dropped or timed out call has an unknown outcome (ADR 0008).
- One thread owns the connection and the data directory lock, so the lock outlives every running query.
- `CurrentHostIncarnation` is not carried over: only Go tests call it. `vault.SQLKeyringStore` belongs to the vault port.

## `internal/vendorstore` to `core/crates/vendorstore` (FUG-604)

| | |
| --- | --- |
| Original | `internal/vendorstore` of this repository, without the team tables (`team_*.go`, `teams.go`) |
| Stored format | Unchanged: the `vendor_*` tables, the event and item metadata JSON as Go writes it, sealed payloads and session keys |
| Vector tests | `core/crates/vendorstore/src/tests`: the rows the Go store wrote (`testdata/`, read back and added to), and the crash, vault-lock, purge and trigger cases |

Changed (behaviour changes are recorded in ADR 0009):

- Appends are group committed (FUG-563). `append_items` also gives back the row of each item event, read in the commit
  that wrote it, so that several changes of one session can be stored and published together (FUG-668).
- `unsettled_calls` and `waiting_messages` read only what was recorded after a given sequence; zero reads everything
  (FUG-668).
- Errors are `errcode` errors with the Go codes; `refusal_of` tells apart what Go tells apart with its sentinel errors.

## `internal/urlpolicy` to `core/crates/urlpolicy` (FUG-619)

| | |
| --- | --- |
| Original | `internal/urlpolicy` of this repository |
| Stored format | None |
| Vector tests | `core/crates/urlpolicy/testdata/parity.json`, recorded from `internal/urlpolicy`: `every_url_vector_matches_go_or_is_stricter_as_recorded`, `every_address_vector_matches_go` |

Changed: the Rust policy refuses some addresses the Go host accepts, never the reverse (ADR 0010). URL
reading is the part of Go's `net/url` the policy uses, ported with it.

## `internal/transcript` to `core/crates/transcript` (FUG-619)

| | |
| --- | --- |
| Original | `internal/transcript` of this repository |
| Stored format | None: the store is not part of this port |
| Vector tests | `core/crates/transcript/testdata/{rows,detail,text}.json`, recorded from `internal/transcript`: `rows_and_subagents_match_the_go_host`, `opened_details_match_the_go_host`, `text_readers_match_the_go_host`; `internal/transcript/testdata/format_duration.json`: `durations_match_the_shared_table` |

Changed:

- Differences in behaviour are in ADR 0010.
- A turn's footer is of the lead alone: it stands under the lead's last message, and a subagent's messages and calls,
  the decisions recorded after the lead's last message and the notices of a resume or of a vendor's exit count in none of
  its parts. The Go host takes the turn's last message and all of its items (FUG-665).
- A fold of rows that read, edit, create or delete files counts distinct files, and says "1 file" for one; the Go host
  counts rows, so an edit, which is a call and its change, counts twice. A model in angle brackets (`<synthetic>`) is not
  named in a turn's footer (FUG-660, ADR 0018).
- The footer of a turn the vendor started by itself names no duration: the turn is known from its first message on, not
  from when the model was asked, so the time would be short. The Go host names it (FUG-660, ADR 0018).
- A call marked unknown reads "No result for", never as done: it may have run. It offers nothing to answer, and a fold
  that holds it says how many have no result. The note the Claude adapter records when the CLI answers a late steer in a
  turn of its own draws nothing. The Go host labels the call as if it was done and shows the note (FUG-666).
- The delta publisher paces on `tokio::time` and runs as a task of the platform supervisor.
- The time zone of row labels is an injected `Zone`; without one, the labels are in UTC, as in Go.
- What the shared readers already know of other vendors and features stays, so they plug in later: the
  `team_proposal` and `task_link` item kinds, the `codex` and `agy` names and the `agy` worker chip.
  Nothing else of Codex, agy, Teams, database, API client, SSH, ArgoCD or the native harness is ported.

## `internal/shellrules` to `core/crates/shellrules` (FUG-624)

| | |
| --- | --- |
| Original | `internal/shellrules` of this repository |
| Stored format | None |
| Vector tests | `core/crates/shellrules/testdata/parity.json`, recorded from `internal/shellrules`: Rust is never looser and reads plain lines the same (`never_looser_than_go_and_identical_on_plain_lines`). `testdata/rust.json` records what the Rust rules decide, so that a change of a decision is seen |

Changed: the Rust rules ask about lines the Go host lets pass, never the reverse (ADR 0012).

## `internal/workspace` to `core/crates/workspace` (FUG-624)

| | |
| --- | --- |
| Original | `internal/workspace` of this repository |
| Stored format | Unchanged: the `workspaces` table, `fugue.toml`, the accepted copy, `WORKSPACE.md` |
| Vector tests | `core/crates/workspace/testdata/parity.json`, recorded from `internal/workspace`: path patterns, secrets in values, ignore rules, Quick open ranking, language names, line endings, which files are valid, and the bytes of a patched file |

Changed:

- Differences in behaviour are in ADR 0012.
- Calls are synchronous. Lifecycle calls reach the database through `Records`, one short step at a time; the file
  system work runs outside it.
- The file watcher and its timers stay with the host: `OpenFiles` and `FileIndex` keep the state.

Not ported: creating query files, the API collection files, resolving and classifying language server
locations, Windows.

## The workspace and app state parts of `internal/app` to `core/crates/hostd` (FUG-625)

`fugue.workspace.v1.WorkspaceService`, `fugue.appstate.v1.AppStateService` and the `workspaces`, `workspace_files` and
`appstate` topics, with `internal/appstate` for the saved windows and preferences. The tests are
`core/crates/hostd/src/services/workspace/tests`, `appstate/tests` and `tests/served/{workspace,appstate}_rpc.rs`.

Not served: `CreateWorkspaceFile` answers `unimplemented` (it makes the query files of the database module).
`ReadTurnBaseline` answers from the turn snapshots (FUG-622, below). A change of a workspace's policy
(`Setup::policy_changed`) ends the session grants of that workspace in the approvals (FUG-623). Only requests of Fugue's
own tools can hold a grant: here the memory write of a session (FUG-657, part 2).

Differences from the Go host:

- Only the app client may subscribe to the `appstate` topic. The Go host refuses other clients on every method of the
  service and still gives them every saved layout and the preferences on the topic.
- `ConfirmWorkspaceConfig` accepts the changes that an answer on the same connection showed for that hash. A
  confirmation of a policy change that was never sent is refused; the Go host works the changes out again while it confirms.
  What was shown is remembered for the connection, not for a window: the app has one connection, so a window can confirm
  what another of its windows was shown.
- A list in a policy diff is written with each item quoted.
- `fugue.toml` is written as the Go host writes it. When the roots cannot be replaced in place, the whole file is written
  anew, and its layout then differs.
- `ValidateConfig` gives one issue for every file that does not read. The Go host gives none when it knows no key and
  place. Of several unknown keys, this host names the first of its table in name order, the Go host the first in the file.
- A request over a size limit is refused with the same code and the words of the RPC layer.
- An effective configuration with `checks = []` reads `Checks` as null, and `missing_roots` of a workspace is `[]` where
  the Go host writes null after a root came back.
- The open files are also looked at every two seconds while one is open, so a lost notification costs a late event.
  That look compares size and time, as in Go: a write that keeps both is seen through its notification only.
  Notifications that are reported lost make every file be read again, at most once a second.
- Each workspace has a watcher of its own, used by the thread that looks at it, so a directory that hangs stops the
  events of its own workspace only. At most 16 have one at a time; the others are only looked at every two seconds.
- The file system work of a call runs on a blocking thread, never on the storage thread: one call at a time loads or
  changes a workspace, and four file calls of it run beside each other. When the files do not answer in 30 seconds (two
  minutes for a delete) the caller gets `deadline_exceeded`. A file call waits twice, up to 30 seconds to load its
  workspace and then up to 30 for the files, so it can take a minute before it is refused. The thread cannot be
  stopped, finishes when the file system answers, and publishes what it changed. A list waits 5 seconds and then gives
  that workspace as it was last read, or leaves it out if this host never read it; `SetOpenFiles` keeps those of its
  files that are watched already and leaves the others out. There are 32 such threads: that many stuck at once would
  hold up every workspace. The Go host waits with no bound.
- The lists of Quick open have no watcher of their own: they follow the watched directories and the saves of this host,
  and can otherwise be up to 30 seconds old. A search nobody waits for any more stops.
- What is Fugue's own in the runtime directory (`<runtime>/fugue`, the whole `fugue-<uid>` directory when
  `XDG_RUNTIME_DIR` is not set, and the directory of the host's socket) is not read, listed, searched or watched
  through any root. The rest of the runtime directory is as in Go: nothing writes it and no local file is shown from
  it.
- An edit of `fugue.toml` taken back by hand, or a rejection whose record was not saved, leaves later changes possible:
  the stored hash follows the file again. The Go host keeps the stale hash and refuses every change.
- A change whose record cannot be saved puts the accepted copy back. A process that dies between the two writes still
  leaves them apart, as the Go host does.
- A retried `PatchWorkspaceConfig` answers what the first attempt did, and runs nothing again, while the host keeps
  that result: it keeps the last 128, in memory. A first attempt whose caller got `deadline_exceeded` goes on, and a
  retry gets the change it stored. An attempt that stored nothing keeps no result, and its retry runs again. So does a
  retry after the result was dropped or after a restart, which can then be refused for its old hash. The Go host reads
  the file again, and can put the bytes of a later change beside the older hash.
- A change that is stored is announced even when the call then fails, at `WORKSPACE.md` or at reading the workspace
  back, and a retried patch answers with it. The Go host announces nothing then.
- `DeleteWorkspace` announces `deleted` when the record is gone, before the directories are removed.
- A file call takes the roots as they are when it starts; a root that is removed while it runs does not stop it, as in Go.

## `internal/imagehdr` and `internal/remoteimage` to `core/crates/imagehdr` and `core/crates/remoteimage` (FUG-620)

| | |
| --- | --- |
| Original | `internal/imagehdr` and `internal/remoteimage` of this repository |
| Stored format | None: the cache is in memory |
| Vector tests | `core/crates/imagehdr/testdata/vectors.json`, recorded from `internal/imagehdr`: `every_header_reads_as_the_go_host_reads_it`. The proxy has its own loopback tests in `core/crates/remoteimage` |

Changed:

- PNG, JPEG and GIF headers are read by hand where Go calls `image.DecodeConfig`.
- The proxy speaks HTTP/1.1 only; the Go host also speaks HTTP/2.
- A download that has started finishes into the cache when the caller that asked for it gives up.
- A turn-away because every fetch slot is taken is not remembered as a failure of the address.

## `internal/vault` (F1.2)

| | |
| --- | --- |
| Original | `internal/vault` (`service.go`, `record_codec.go`, `keyringstore.go`, `sqlkeyringstore.go` and their tests) |
| dev-kit commit | `b3c8ff5df42e6fc58c1cd8077dddd278fc7dd84e` |
| Stored format | Unchanged: the keyring JSON and the record envelope JSON |
| Vector tests | `testdata/keyring-cheap.json` and `testdata/record-golden.json` were produced by the original crypto code; `TestARecordSealedByTheOriginalCodeStillOpens`, `TestUnlockOpensTheKeyringsDataKey` |

The lock lifecycle (`Setup`, `Unlock`, `UnlockWithRecovery`, `Lock`), the Master Password length rule
(8 bytes), the record bounds (1,000,000 bytes of plaintext, 1,500,000 of envelope) and the record
binding follow the original. The observation API is not a copy: it is written from
`storage-security §8`.

Changed:

- Secrets cross the API as `redact.Secret`, and the store port takes a `context.Context`.
- The incarnation comes from the injected `ids.Generator`, not `crypto/rand`.
- Errors are `errcode` errors. `ErrLocked` is `failed_precondition`; a wrong password or recovery key is
  `permission_denied`; a store failure is `internal`.
- `Unlock` derives the key under the lifecycle mutex only, so sealing is not blocked during the slow
  derivation. `Lock` changes the state before it runs the guards and zeroes the key afterwards, so no
  operation succeeds once the guards run and the old `locking` flag is gone.
- Subscriptions keep their flags under the vault mutex instead of atomics, and the drain loop of
  `Resync` cannot block.

Not carried over:

- `FileKeyringStore`: the keyring lives in `vault_meta` (ADR 0001 §5). `SQLKeyringStore` follows in F1.3,
  when storage can create the table; `MemoryKeyringStore` serves tests and ephemeral runs.
- `VerifyMasterPassword`, `Status`, `IsLocked` and the exported `SealV2`/`OpenWithAD` methods: no
  roadmap item needs them. Credentials may need `VerifyMasterPassword` in F1.4.
- The check on the encoded envelope length after sealing: a 1,000,000-byte record always encodes
  below 1,500,000 bytes, so the branch was unreachable.

## `internal/vault` and `internal/sealing` to `core/crates/vault` (FUG-602)

Port to Rust approved by the owner on 2026-12-24 (rule 7).

| | |
| --- | --- |
| Original | `internal/vault`, `internal/sealing` and the unlock backoff of `internal/app/vault_service.go`, of this repository |
| Stored format | Unchanged: keyring v1 JSON and the record and payload envelope v2 JSON |
| Vector tests | `core/crates/vault/testdata/records.json` and `payloads.json`, recorded from `internal/vault` and `internal/sealing`: `the_original_record_and_the_records_go_writes_open_and_reproduce`, `stored_records_are_refused_where_go_refuses_them`, `setup_stores_the_keyring_go_writes`, `payloads_are_the_bytes_go_writes` |

Changed (behaviour changes are recorded in ADR 0007):

- The keyring store moves the stored bytes (`load`, `create`); the vault parses them. `SqlKeyringStore` keeps them in
  `vault_meta` through the storage crate (FUG-603), in the row and form Go reads (`core/crates/vault/tests/vault`: `lifecycle.rs`, `parity.rs`), and the in-memory store is test code. It never replaces a row,
  where Go's `Save` upserts, and reads at most 64 KiB.
- A subscription is a `tokio::sync::watch` channel: it keeps the latest snapshot, and a gap in revisions replaces
  Go's lagging flag and `Resync`.
- Passwords, keys and plaintext are `redact::Secret`, taken by value, in place of the `string` and byte-slice twins.
- `SealPayload` and `GenerateSessionKey` take the `ids::Random` port. Payload limits are unsigned.
- Error wrapping keeps the codes, except that a store's `permission_denied` is `internal`; message texts differ.

For the SQL store and the host:

- `Vault::new` calls `load` on the calling thread, which `SqlKeyringStore` blocks without the async runtime.
- A storage job calls `with_unlocked` around its commit. Never wait for storage inside `with_unlocked` or in a
  lock guard.
- Read `retry_after_seconds` from an error before wrapping it.
- Answer a setup or unlock from `snapshot()`, not from `Ok(())`.
- Call `Vault::shutdown` before closing the store.
- Never call the SQL store from inside a storage job: it would wait for the thread it runs on.
- Await `setup` in the request's own future and never spawn it, so a disconnect drops it and nothing is stored.
  Test a real disconnect during setup. `SqlKeyringStore` also refuses the insert (`canceled`) when the caller
  left while it waited for the storage thread; only one that leaves during the insert or before reading the
  result leaves a keyring behind.

## `internal/storage` (F1.3)

| | |
| --- | --- |
| Original | `internal/storage` (`sqlite.go`, `migrations.go`, `sqlite_test.go`, `migrations_contiguous_test.go`) and `internal/vault` (`sqlkeyringstore.go`, `sqlkeyringstore_test.go`) |
| dev-kit commit | `b3c8ff5df42e6fc58c1cd8077dddd278fc7dd84e` |
| Stored format | Single-connection SQLite database `fugue.db` (`journal_mode=DELETE`, `synchronous=FULL`, `foreign_keys=ON`, file mode `0600`), exclusive lock file `fugue.lock` (`0600`), `schema_migrations`, `exec_host` and `vault_meta` |
| Vector tests | Behavioral invariants from `sqlite_test.go`, `migrations_contiguous_test.go` and `sqlkeyringstore_test.go`: `TestOpenRestrictsPermissionsAndSetsDurabilityPragmas`, `TestSQLiteDoesNotCreateUnprotectedWALSidecars`, `TestOpenClosesDatabaseWhenRestrictingPermissionsFails`, `TestMigrateIsIdempotentAndContiguous`, `TestSQLKeyringStorePersistsAcrossReopen` |

The Rust port (`core/crates/storage`) keeps a write-ahead log with `synchronous=FULL` since FUG-564
(ADR 0019); the Go host keeps `DELETE` and sets it again when it opens the database. It also sets
`secure_delete=ON` on its connection, where the Go host sets it only for a purge.

Changed for `storage-security §2–3, §9` and ADR 0001:

- Database file is `fugue.db` (Q-03). `Open` sets `synchronous=FULL` explicitly and calls `VerifyPragmas` (`TestVerifyPragmasRejectsWrongJournalModeSynchronousAndForeignKeys`).
- All `CREATE TABLE` DDL lives under `internal/storage/migrations/*.sql` (embedded with `go:embed` and checked by `TestTableOwnership`), starting clean with `schema_migrations`, `exec_host` and `vault_meta`.
- `AcquireLock` / `DirLock` locks `<dataDir>/fugue.lock` (`flock(LOCK_EX|LOCK_NB)` on Unix, `LockFileEx` on Windows) after canonicalizing symlinks and rejecting network filesystems (`TestTwoProcessesCannotHoldTheDataDirectoryLock`, `TestPathAliasesAndSymlinksContendOnTheSameLock`, `TestCrashReleasesTheLockAndAdvancesHostIncarnation`, `TestNetworkFilesystemIsRejected`).
- `AcquireHostIncarnation` and `CurrentHostIncarnation` manage the singleton `exec_host` row while the data-directory lock is held (`TestAcquireHostIncarnationRequiresHeldLockAndMonotonicallyAdvances`).
- `vault.SQLKeyringStore` persists the keyring JSON in `vault_meta` (`TestSQLKeyringStorePersistsAcrossReopen`).

Not carried over:

- DevKit entity tables (`notes`, `vault_items`, `sync_*`, `agent_*`, `task_*`, `workspaces`, etc.) and the generic `KV` wrapper: each table in Fugue is owned by a single package per ADR 0001 §5.

## `internal/interaction` (F1.5)

| | |
| --- | --- |
| Original | `internal/interaction` (`hub.go`, `errors.go` and their tests) |
| dev-kit commit | `b3c8ff5df42e6fc58c1cd8077dddd278fc7dd84e` |
| Stored format | None: requests, session grants and receipts are held only in memory per incarnation (`tool-system §5.1`, D-16) |
| Vector tests | Behavioral invariants from `hub_test.go` and `scoped_approval_test.go`: `TestAnOldRequestCannotBeAnsweredAfterRestart`, `TestADuplicateAnswerIsRejected`, `TestAReceiptCanBeClaimedOnlyOnceAndMatchesItsBinding`, `TestSelectionRequestsAcceptOnlyOfferedOptionsAndNeverAuthorizeExecution`, `TestImportantRequestsAlwaysAskAndRefuseSessionGrants`, `TestVaultLockInvalidatesPendingRequestsGrantsAndReceipts`, `TestNilResponderAndHeadlessFailClosed` |

The fail-closed rules of `Hub` are preserved: a nil responder, headless mode or a locked vault
never approves a request; environment confirmation and `Important` requests always ask and never
offer or reuse a session grant; selections accept only an option that was offered; and vault lock
is checked inside the owner's critical section when claiming a receipt or answering a request.

Changed for `tool-system §5` and D-16:

- Worker goroutines no longer block in `wait`: `Ensure` creates or reads back a request keyed by
  `OperationID` in the current owner incarnation, and `Answer` resolves it at most once.
- Approvals issue a one-use `Receipt` bound to the session, workspace, invocation, attempt, check
  generation, tool, argument digest and target/environment revisions; `ClaimReceipt` and
  `ClaimSelection` consume it atomically.
- Time and identifiers come from the injected `clock.Clock` and `ids.Generator` ports, and errors
  use `errcode` codes.

Not carried over:

- DevKit-specific prompt helpers (`SelectAccount`, `SelectHarnessScope`,
  `SelectGroupRequestAnswer`, `ConfirmAgent`) and `db.query` multi-use scoped approvals: the full
  per-tool interaction surface is H-24 (F6.3).

## `internal/snapshot` (F1.7)

| | |
| --- | --- |
| Original | `internal/checkpoint` (`snapshot.go`, `repo.go`, `restore.go`, `diff.go`, `maintenance.go`, `locate.go`, `activity.go` and their tests) and `internal/gitparse` (`gitparse.go`, `gitparse_test.go`) |
| dev-kit commit | `b3c8ff5df42e6fc58c1cd8077dddd278fc7dd84e` |
| Stored format | Shadow Git repository per project (`refs/fugue/cp/<id>/<slot>`, `fugue-project` marker, `info/attributes`); snapshot store maps random snapshot IDs to `BeforeTree`/`AfterTree` git tree hashes |
| Vector tests | Behavioral and git-output tests from `checkpoint_test.go`, `restore_test.go`, `maintenance_test.go`, `locate_test.go`, `activity_test.go` and `gitparse_test.go`: `TestDenyListBeatsGitignoreNegation`, `TestRestoreKeepsSymlinksAndExecutableBit`, `TestRestoreIsByteExactUnderProjectGitattributes`, `TestRestoreRefusesToWriteThroughASymlinkedDirectory`, `TestRestoreNeverTouchesASkippedPath`, `TestRestoreReportsAndCanOverrideAConflict`, `TestApplyRefusesAStalePlan`, `TestPlanRestoreNarrowsToTheGivenPaths`, `TestMaintainDropsOrphanRefsAndKeepsLiveTrees`, `TestPorcelainAndRawParsers` |

Changed for `tool-system §9`:

- Two separate quotas (`KindTurn`: 200 per session, 30 days; `KindTool`: 500 per session circular, 7 days) so tool snapshots never evict turn snapshots (`TestToolSnapshotQuotaNeverEvictsTurnSnapshots`), and the shared 1 GiB per-project cap prunes tool snapshots before turn snapshots (`TestSoftCapPrunesToolSnapshotsBeforeTurnSnapshots`).
- `CaptureTurn`, `CaptureToolBefore`, `CaptureToolAfter`, `PlanToolRestore` and `RestoreTool` issue random snapshot IDs via `ids.Generator` while keeping git tree hashes inside `Store`, and tool restore narrows `PlanRestore` to the files in that tool's own `before`/`after` diff (`TestRestoreToolTouchesOnlyTheToolsDiff`).
- `gitparse` is folded into `internal/snapshot` (ADR 0001 §2). Time, random IDs and test goroutines go through `clock.Clock`, `ids.Generator` and `supervise.Go`; `LocateWith` takes `*LocateOptions` instead of package-level globals.

## `internal/sandbox` (F1.6)

| | |
| --- | --- |
| Original | `internal/sandbox` (`policy.go`, `proc.go`, `seatbelt_profile.go`, `bwrap_args.go`, `backend_seatbelt.go`, `backend_bwrap.go`, `backend_landlock_linux.go`, `default_other.go` and their tests) |
| dev-kit commit | `b3c8ff5df42e6fc58c1cd8077dddd278fc7dd84e` |
| Stored format | Seatbelt SBPL profile text (`testdata/seatbelt-network-none.sbpl`, `testdata/seatbelt-network-host.sbpl`) and `bwrap` argv vector (`testdata/bwrap-args.json`) |
| Vector tests | Captured from the original `buildSeatbeltProfileForHost` and `buildBwrapArgsWith`: `TestSeatbeltProfileMatchesTheOriginalVectors`, `TestBwrapArgsMatchesTheOriginalVector`; behavioral and smoke tests: `TestSeatbeltProfileRulesAndValidation`, `TestBwrapArgsNestedBindsAndResolvConf`, `TestPolicyValidationAndDenyWriteRules`, `TestRunnerAndProcLifecycle`, `TestBwrapBackendUnitAndSmoke`, `TestRestrictSelfSkippedOrApplies`, `TestSeatbeltBackendUnitAndSmoke` |

The policy invariants, Seatbelt SBPL generator, `bwrap` argument builder, Landlock ruleset/path-beneath restrictions and `Runner`/`Proc` process lifecycle are preserved byte-for-byte on the golden vectors:

- Mandatory sensitive-path deny list (`~/.ssh`, `~/.aws`, `~/.gnupg`, `~/.kube`, `~/.config/gcloud`, `~/.docker`, `~/.netrc`, `~/.npmrc`, `~/.pypirc`), private-home default (`--tmpfs $HOME` on Linux, `HOME` omitted from Seatbelt RW grants on macOS), and `DenyWritePaths` read-only remounts (`--ro-bind` in `bwrap`, `(deny file-write* ...)` in Seatbelt) with ancestor directory pinning against rename bypass.
- `AllowUnixSockets` punches single-file holes inside denied or private directories; `SessionTempDir` (`/private/tmp/dk-*`) isolates per-session temp directories and probes Seatbelt `local unix-socket` support once per gate with a retry on timeout.

Changed for `tool-system §6` and ADR 0001:

- Errors use `errcode` (`ErrUnavailable` with `errcode.Unavailable`, `ErrInvalidPolicy` with `errcode.InvalidArgument`, `ErrLandlockSkipped` with `errcode.Unavailable`).
- `Policy` methods and helpers take `*Policy` to satisfy `gocritic` `hugeParam`, and package-level mutable validation caches are moved onto `SeatbeltBackend` (`unixProfileGate`) so there are no package-level mutable globals (`gochecknoglobals`).
- Subprocess test helpers dispatch through `TestMain` flags instead of `os.Getenv`, and concurrent wait tests use `supervise.Go`.

Not carried over:

- Per-session jail, process registry and environment snapshot: those belong to F6.4 (`internal/tools/jail`, awaiting H-25).

## `internal/credentials` (F1.4)

| | |
| --- | --- |
| Original | `internal/agenthub` (`accountpick.go`, `accounts.go`: `PickAccount`, the window helpers and `mergeWindowsReport`) and `internal/preferences` (`accountpolicy.go`: the strategies and the default threshold) |
| dev-kit commit | `b3c8ff5df42e6fc58c1cd8077dddd278fc7dd84e` |
| Stored format | Table `credential_accounts` (migration `0002_credential_accounts.sql`). The secret column holds a vault record sealed under `credentials.account.<provider>.<kind>` and the account ID; usage is JSON; times are Unix milliseconds |
| Vector tests | `testdata/pick-vectors.json`: 220 inputs and the decisions the original `PickAccount` returned for them (random but seeded: strategies, thresholds, model windows, flip hold, return margin, signed-out and cooling accounts). `TestPickAccountMatchesTheOriginalVectors` |

`PickAccount` keeps the thresholds, the three strategies, the 5-minute hold, the 10-point return
margin, the model windows and the `AllLimited` rule unchanged (model-adapter §7).

Changed for `model-adapter §7, §11` and ADR 0001:

- DevKit's `AccountRecord` held no credential and pointed at a vendor CLI's home. An `Account` has a `Provider` and a `Kind`
  (`api_key` or `chatgpt`), and its secret lives in the vault through `Book`. The built-in account (`HomeDir == ""`, `Current == ""`) does not exist.
- Failover happens among the API keys of the current account's provider (M-04). An account on a ChatGPT plan is never a target, and when it
  is the current account `PickAccount` stays (M-09, `TestAChatGPTPlanAccountNeverFailsOver`).
- `PickAccount` and the helpers take pointers (`gocritic` `hugeParam`). The policy is a local `Policy`; its validation and storage belong to
  the settings that will own it.
- `ReplaceUsage`, `UsageSource`, `UsageGeneration`, `Shared`, `NoReading` and the sign-in probes are not carried over: they served
  vendor-CLI subscriptions, and usage now comes from rate-limit headers.

New, written from `model-adapter §7, §11.2`: `Book` (accounts, sealed credentials, markers that only move later, usage merge), and
`RefreshChatGPT`, which runs the caller's refresh under a lock held per account so one refresh token is never spent twice, and never
changes an account's client ID.

Not carried over:

- Turning rate-limit headers into `LimitWindow`s (F4.2), the Sign in with ChatGPT login, validation and revocation (F4.3, F7) and the
  account policy settings: the adapters and the UI call `Book`.

## `internal/vendoradapter/codex` (`commands.go`, F9.7)

| | |
| --- | --- |
| Original | `internal/agenthub/codex_commands.go` and `codex_commands_test.go` |
| dev-kit commit | `b3c8ff5df42e6fc58c1cd8077dddd278fc7dd84e` |
| Wire and storage format | JSON-RPC 2.0 `app-server` calls (`thread/compact/start`, `review/start` with `target` and `delivery: "inline"`) |
| Vector tests | `commands_test.go`: `TestCodexSlashTableRunsTheMeasuredRPCs`, `TestFugueNamespaceNeverReachesCodex` |

Changed for `vendor-runtime §5.2, §9` and `VR-E10`:

- Only the commands measured working on `codex-cli 0.167.0` (`app-server`) are kept: `/compact` (`thread/compact/start`) and `/review` (`review/start` with `uncommittedChanges` or `custom` instructions).
- `/fugue:` inputs (with leading Unicode whitespace ignored) are rejected with `errcode.InvalidArgument` (`vendor.ErrFugueNamespace`) before any RPC reaches Codex.

Not carried over:

- TUI-only, interactive picker, and local client commands (`/init`, `/plan`, `/diff`, `/mention`, `/status`, `/model`, `/approvals`, `/permissions`, `/experimental`, `/skills`, `/fork`, `/rename`, `/new`, `/resume`, `/clear`, `/ps`, `/clean`, `/personality`, `/realtime`, `/settings`, `/apps`, `/logout`, `/quit`, `/exit`, `/feedback`, `/rollout`, `/debug-config`, `/statusline`, `/mcp`): per `vendor-runtime §9`, terminal and TUI commands that do not map to working `app-server` RPCs are omitted rather than synthesised into prompts.



## `internal/process` to `core/crates/process` (FUG-616)

| | |
| --- | --- |
| Original | `internal/process/*.go` in this repository (frozen Go core) |
| Wire and storage format | The reap record both hosts write and either may reap: pid, start token `<boot_id>:<starttime>` (Linux) or `<sec>.<usec>` (macOS), scope unit `fugue-vendor-<session>.scope`; stop proof status and reason strings |
| Vector tests | `core/crates/process/testdata/parity.json`, recorded from `internal/process`; `src/tests/parity.rs` reads it |

Scope: what Claude sessions use. Unix only.

Changed:

- One `ProcessHost` replaces `SystemdProbe` and the clock option. The API is async; `Process::stop` takes a `CancellationToken`.
  The crate logs nothing: it reports `Event` values that carry no argument, environment or output.
- A bare program name is looked up in the search path the host passes in. The environment of a child is always cleared first.
- A group is signalled by its number only while its leader is unreaped. The exit of a leader is seen without reaping it
  (`SIGCHLD` and `waitid` with `WNOWAIT`), and an uncontained leader stays unreaped while the table lists another process of its
  group, so what such a group forks later is still tracked and stopped; a read of the whole table lists again while a listed
  process is gone before it is read, and fails after 16 such rounds, so a child forked during the read is not missed; it is reaped once there is none, which is asked every
  second and by a stop. A contained leader is reaped at its exit, and a scope never looks at the group.
- Reap signals nothing until it read the table with the recorded leader in it, then kills the leader and each member, never the
  group; there it takes group members only while a tracked process is in the group. A group whose number another process now
  holds is not ours.
- A scope is the one cgroup that was verified, held open: once it is removed, or another directory has its name (the next run
  of the session), it is empty and nothing there is signalled.
- A recorded process with no scope unit that is gone is not confirmed gone: Go reports it as an identity mismatch, which its
  vendor layer forgives although a `setsid` child may live (FUG-589). It is `unknown leader_gone`, a new reason, with
  `ReapOutcome::leader_confirmed_gone` set, or `group_not_empty` while a group of the leader's number has members. Neither is a
  proof to store, and whether a session may resume on it is not decided here: that is for the service layer and the owner.
  It is proved `boot_changed` when a Linux token names an earlier boot, or a macOS start is earlier than that of pid 1.
- A stop that ends `interrupt_failed` or `context_canceled` saw the tree empty, so it confirms the tree gone; Go's
  `TreeConfirmedGone` says no. A vendor that exits during the protocol interrupt is no failed interrupt.
- A leader or a member is signalled only while its identity holds: the leader by the task that has not reaped it, a scope
  member after the kernel places it in the held scope under a pidfd.
- A tree is not gone while a read of the process table is not applied (FUG-589), and a tracked process that cannot be read
  counts as alive. A process being removed, with no thread and group `-1`, reads as exited. The periodic reread skips kernel
  threads, and macOS reads settled processes incrementally like Linux, asking for one pid at a time.
- On Linux the periodic reread is skipped while no process was created since the last read of every process: it could find
  nothing new. Stop and peer check still read the whole table each time.
- `systemd-run` gets the checked binary path, `--collect`, and `--expand-environment=no`. One without that option is asked
  whether it expands, and `$` is written `$$` if it does. Only a successful probe is remembered.
- The start token is read before anything can reap the child. A contained command that exits with 0 before its scope is seen
  starts uncontained; any other exit fails the spawn with the code. A spawn that does not reach its caller kills its scope.
- Spawns are one at a time, so that a child forked meanwhile cannot keep another's pipes (macOS).
- The protocol interrupt call is bounded. A write to stdin that fails or is abandoned closes stdin, so half a frame is never
  followed by another.

Not carried over: Windows.

## `internal/vendor` to `core/crates/vendor-contract` (FUG-617)

| | |
| --- | --- |
| Original | `internal/vendor/*.go` in this repository (frozen Go core) |
| Wire and storage format | The wire values of states, facts, effects, account states and composer actions; the layout of an extra account home under `<data dir>/vendor-homes/` |
| Vector tests | `internal/vendor/testdata/rust_vectors.json`, recorded from `internal/vendor`; `src/tests/parity.rs` reads it |

Scope: what Claude sessions use. The vendor boundary (`Adapter`, `Session`) is general, so the other vendors plug in later.
The crate is not named `vendor`: the structure rules skip directories of that name, as Go does.

Changed:

- The registry holds at most 256 accounts. Vendor text in an `Observation` has no `Debug` output.
- A command future that is dropped still stops its process tree. The output cap counts the newline of every line.
- Login output is relayed through a bounded channel; a line that does not fit while the reader is away is dropped.

Not carried over: the listing runner of the other vendors, the protocol frame logger.

## `internal/vendoradapter/claude` (protocol half) to `core/crates/claude` (FUG-617)

| | |
| --- | --- |
| Original | `internal/vendoradapter/claude/*.go`: the normalizer, the written frames, the control answers and the title rules |
| Wire and storage format | The stream-json lines read from and written to the Claude Code CLI; written lines are byte for byte those of Go (the interrupt of a stop aside, below) |
| Vector tests | The recorded sessions and goldens in `testdata/`, with `testdata/rust/vectors.json` as recorded from the Go adapter; `src/tests/{golden,parity}.rs` read them |

The process half (launch, settings, MCP wiring, permission round trips, resume) is FUG-618. Its seam is the `vendor` traits and
`Normalizer::{register_send, control_answer, take_control_answer, unacknowledged_answer, seed_subagents, close}`, plus
`Titler`, which decides and leaves the sending to the session.

Changed (the CLI's output is untrusted; each of these is stricter than Go or fixes it):

- A frame is refused past 8 MiB or 128 levels of nesting. Ids longer than 256 bytes are not used; labels are cut.
- Every table is bounded: tracked items (count and bytes), streamed text, running hooks, pending inputs, unsupported kinds
  (further kinds share one row), subagent links and nesting depth, unanswered requests (64).
- Field names are matched exactly; Go's decoder also takes another case.
- A lone UTF-16 surrogate in a string is replaced, not refused.
- What is held for later frames is also bounded in bytes. Hook output is cut at 64 KiB, a subagent's name at 256 bytes and its
  description at 4 KiB (Go keeps them whole). What waits for a turn (below), ended subagents kept for a resume
  (8 MiB) and control answer payloads (8 MiB) evict the oldest. A control answer payload over 4 MiB is routed but not kept, so
  `take_control_answer` returns nothing for it. The subagent runs own at most 4096 nested calls together, and only a tracked
  item gets a run or an owner. Pending sends and steers (256) evict the oldest.
- A list cut at its cap says so: a `too_many_blocks` notice for message blocks and tool results. A `commands_changed` frame
  reads at most 1024 names and 1024 terminal names.
- Cleartext fields of an observation (metadata, init, commands, quota names, request summary and questions, title, activity,
  errors) pass the redactor, and a value over its cap is masked before it is cut. Item content and live partial text do not:
  they are the protected payloads of the sealed store and the redacting transcript views (a part of one that this crate cuts is
  masked first). An AskUserQuestion option label the redactor changes gets a stand-in key that is no label of that question,
  translated back in the answer.
- A request's `detail` (a tool's input, a dialog) is relayed verbatim, as in Go and as `AGENTS.md` requires: a mask could hide
  part of the command the user approves. It has its own type, `RequestDetail`, which prints nothing; what the host may do
  with it is the host port's requirement (hold it in memory only, never store or log it).
- A request that reuses an id forgets what the earlier request left (suggestions, questions). Go keeps them, so an answer
  could carry another request's `updatedPermissions`.
- Every `control_request` with a usable id that becomes no card is answered with an error at once: a dialog, an unknown
  subtype (`elicitation`, `hook_callback`), a tool input over 256 KiB, a malformed body. Go relays a dialog as a question
  and leaves the others unanswered, and its limit is 32 KiB.
- A request id used again (while it waits, or after it was answered, withdrawn or refused) is shown to nobody and
  refused, and an answer to the first that is not written yet fails too: an answer names its request by the id alone. The
  normalizer decides this before it remembers anything of the second, and keeps a hash of every id asked under, up to
  65536 per CLI process; beyond that every new request is refused. `resolve` of a withdrawn request writes nothing and
  succeeds. Go relays the reuse as a new card, and its answer finds the request answered.
- `requires_user_interaction` makes a question only of an `AskUserQuestion` whose questions read; anything else is a
  confirmation with Allow and Deny (ADR 0015).
- `permission_suggestions` are read into a closed set: `addRules` that allow, `addDirectories`, `setMode` to
  `acceptEdits`; the destination is always the session, and what is sent is built from what was read. The option's text
  names every effect. No session grant is offered when anything else is in them (`null` and `[]` included), a rule is not
  one of those ADR 0015 lists, a path or directory is `/`, the home directory, above it, above the working directory or
  in `/proc`, `/dev` or `/sys`, a directory is not an existing canonical one, or the words do not fit 256 bytes. Go sends
  the vendor's list back with the destination forced and shows one fixed sentence.
- Does a plain allow of `ExitPlanMode` make the CLI grant the `allowedPrompts` of its input? Not verified: no test
  may run the real CLI, and reading the installed program does not show it. It is taken to do so, and the card shows
  them above the plan.
- A link of a notice is kept only as a plain `https` address with an ASCII host and no user info.
- A stored plan keeps its revision (Go records the update and keeps the old row).
- The announced command list is not edited afterwards; Go's `system/init` observation shares it and a later frame changes it.
- `Normalizer::control_answer` forgets the request. Refusing a second answer is the session's job (FUG-618).
- From the trial with the real CLI (FUG-660, ADR 0018): the `permissionMode` of a `system/status` is reported as that of
  `system/init` is; a blank status that names a mode is no request and changes no activity (one with a `compact_result` is
  still the end of a compaction); `[Request interrupted by user for tool use]` is the CLI's own echo too; and the answer to
  `initialize` gives the command list until the first `system/init`, with a synced skill under its qualified alias and the
  built-in terminal commands left out.
- A compaction is one notice (FUG-687, ADR 0018): the status that reports `compact_result` keeps the open row, the
  `compact_boundary` revises it, a failure says why ("Compaction stopped." for a Stop), and output does not forget it;
  a turn's result closes one left open. Go forgets it at that status and records a second row. The answer of no model
  that repeats a failure's reason is not stored. Any other command the CLI refuses (`local_command_outcome.kind`
  `failed`) is a warning notice with the code `local_command_failed`, not a reply of Claude. The vector and golden
  tests rewrite the affected Go steps.
- A denial whose note is empty or shows nothing sends "The user declined this request." The Go host sends the empty
  message, after which the API refuses every turn of the conversation (FUG-660, ADR 0018). The vector test rewrites that
  one line of the Go vectors and counts it.
- What the CLI says with no turn open is not lost (FUG-674). A notice (compaction, status, warning, banner, unsupported
  event), a finished hook or a quota figure waits in the normalizer (256 items and 4 MiB of text, the oldest pushed out; of
  a quota window only the newest figure), takes its later revisions there and stands at the start of the next turn, the
  vendor's or the user's. When the stream ends it goes to the last turn. A record with no place, and one not stored because
  the vault is locked, is logged by the host with its kind and the reason, never its text. While the vault is locked no
  notice waits: what waited is dropped, so is what arrives, with that line, and of the last compaction only its headline is
  remembered. The Go host drops a turnless record without a line and then refuses its later updates.
- An empty `result` with no turn open (a success with no model turn and no text, which CLI 2.1.358 sends when background
  subagents report before the turn ends) is nothing. Go makes it an unsupported event.
- A synthetic `user` message is a compaction summary only after a `compact_boundary` whose summary has not come yet, up to
  the end of its turn. The CLI writes other synthetic messages too: a real session had one ahead of each turn the CLI began
  itself, ten in two hours. One that is no summary, no peer frame (below) and holds only text is not shown; the host logs
  its origin kind and field names, once until a turn ends, never what it says. Go takes every one for a summary ("Context
  compacted") and keeps the compaction past its turn; the first Rust port did the same, which gave the warnings `vendor item
  update skipped` of kind notice. The vector and golden tests drop the Go row of frame `u3` and of the hand-written session
  `session3-reconstructed`, which have a summary with no boundary.
- What another agent sends to the session is a notice of its own, never a user message, a summary or a send's echo
  (FUG-677): a `user` frame with `origin.kind` `peer`, which CLI 2.1.358 writes in auto mode for a `SendMessage` to the
  lead (code `agent_message`, text `origin.body`) and for a subagent's `SubagentHandback` report (code
  `subagent_report`). The hand-back frame was recorded from the CLI: `origin.body` and the message's content wrap the
  report in the CLI's words to Claude and indent it, `origin.handbackReportText` and the notification's
  `handback_report.text` hold it bare, `origin.handbackToolUseId` is `handback_report.toolUseId`. The row's text is the
  notification's report when the run holds the mark of that call, else `handbackReportText`, else `body` with exactly the
  recorded framing and indentation taken off, else `body` as it came. The `SendMessage` form is from an earlier
  recording. The notice keeps the sender's words for itself (`sender`) and, when `senderTaskId` is a run of the session,
  its item id (metadata `resumes`). Text is at most 64 KiB, all of it masked before it is cut, without control or format
  characters. The row carries no text; it is read with the item's detail when the row is opened. While the vault is
  locked nothing of it is kept: the row has code `subagent_report_lost` or `agent_message_lost` and says so. In default
  mode no such frame comes. Go has no such row.
- The result of a subagent is `handback_report.text` of its `task_notification` when there is one, else `summary`, which
  in auto mode only says that the report was delivered. A notification with `handback` `send` and a report marks the run
  (metadata `report_sent`, the call). The run's row then says `report sent as a message`, does not open to the text a
  second time, and a press opens the run. It goes by that mark alone, never by comparing texts. A run without the mark
  (older rows, other modes) opens as before. The run's own Transcript view keeps it as its
  final report.
- Before the first send of a CLI process, output opens a vendor turn once the CLI has streamed a `message_start`: a turn it
  began by itself after a resume. Output never streamed stays startup output. Go drops everything before the first send.

## `internal/secrets` and `internal/secretstore` to `core/` (FUG-640)

| | |
| --- | --- |
| Original | `internal/secrets`, `internal/secretstore` and `internal/app/{secret_service,secret_topic,transcript_redactor}.go` in this repository (frozen Go core) |
| Crates | `secrets` (the detector), `secretstore` (the store, its service and the redactor) |
| Wire and storage format | Tables `secret_records` and `secret_events`, their record bindings, the `secrets` topic payloads and the error codes and messages |
| Vector tests | `core/crates/secrets/testdata/vectors.json`, recorded from `internal/secrets`; what the Go host stored is read by the `go_written` tests of `core/crates/secretstore` |

Changed: ADR 0011.

Not carried over:

- `Options.AllowKeys`, `AllowPaths` and `FindIn` of the detector, and `Finding.Key`: no production code uses them.
- `ListOwnedSecrets`, which only tests call. The services of SSH, database and ArgoCD secrets use `put_owned`, `open` and `delete_owned` when they are ported.

## `internal/vendoradapter/claude` (process half) to `core/crates/claude` (FUG-618)

| | |
| --- | --- |
| Original | `start.go`, `session.go`, `reader.go`, `control.go`, `control_frames.go`, `mcp.go`, `bridge.go`, `mode.go`, `effort.go`, `tasks.go`, `probe.go`, `models.go`, `login.go` and the session half of `title.go` and `inbound.go` |
| Stored format | None. No configuration file of the user or the project is written |
| Vector tests | `internal/vendoradapter/claude/testdata/rust/launch.json`, recorded from the Go adapter: `argv_and_environment_match_the_go_host`; the written frames are covered by the protocol vectors (FUG-617). Session behaviour: `core/crates/claude/src/tests/session*.rs` against `testdata/fake-claude.sh` |

Changed:

- A start is refused when the working directory is not absolute, where Go would run in the host's.
- Only a request that was relayed and is still pending (at most 64) can be answered. Go writes an
  answer for any id it has not answered yet.
- A rejected initialize request fails without the CLI's error text, which Go puts in the error.
- The write of an interrupt is inside its 10 second budget.
- A stop writes the protocol interrupt, with `cancel_queued`, waits up to 1.5 seconds for its answer and only then closes
  stdin, after which the stop order runs; the CLI does not heed the end of its input while a tool runs. The 1.5 seconds come
  out of the 10 of the order's interrupt step. A session still in its handshake has only its stdin closed. The Go host closes
  stdin first, so its interrupt is never written (FUG-660, ADR 0018).
- The mode a session reports follows the CLI's output in its order: an answer the user gave or a switch's caller does not
  write over a later report, also when the switch's answer names no mode. The host stores the mode of a session before
  it records the session's end, so that a report still on its way is not lost (FUG-660).
- A spawn that fails to start is retried once after 200 ms.
- A caller that stops waiting does not cut a line, a stop or a start short: they run on their own tasks.
- The session logs nothing, and the protocol trace (`FrameTap`) is not wired.
- The queue carries the appended part of a live text and the reading side puts it together.
- The vendor contract's `Session` hands out its observations through `take_events`, and dropping them stops the session,
  because a request of the CLI travels only there.
- `Adapter::start` takes the callback that Go passes as `StartSpec.OnSpawned`; the `PeerOwner` it receives also gives the
  process identity and `tree_empty`.
- Each queued interrupt has its own request id. Go uses one id per turn, so of two calls at once only one gets the answer.
- A stream that starts again under an item id is sent from its start.
- A resume session id must be a canonical lowercase UUID, as in Go.
- Go calls `Stop` on an oversized frame without reading stdout to the end; this reads it while the tree stops, so that the
  pipe is not reported as held.

No request of the CLI is answered by the adapter itself, so no command rule is consulted here: every
permission is asked. The rules of `internal/shellrules` belong to Fugue's own tools.

## The transcript part of `internal/app` to `core/crates/hostd` (FUG-620)

`fugue.transcript.v1.TranscriptService` and the `transcript:<session>` and `transcript-delta:<session>` topics. Differences from
the Go host:

- Every string that the row projection, the subagent extraction and an opened detail return is masked again before it leaves
  the host (ADR 0010). A text that this changes loses its byte ranges: the terminal spans and the file references.
- The protected values are masked from the first read after an unlock: a read waits until the redactor over the secret store
  has read them, and fails when the store cannot be read; a text streamed before that is `[withheld]`. A row that does not
  open leaves the other values masked. The Go host serves with the token patterns alone until its rebuild is done, or when it
  fails.
- The values are read again after each change of a secret, before the change is answered (FUG-626, ADR 0013).
- The vault is looked at again when a queued event is sent: a delta queued before a lock is dropped, and an item event goes
  out without its view. A lock also empties the catch-up ring of every delta topic.
- The same holds for a change of a protected value (FUG-621): a live view masked before it is in no snapshot or row until
  its item grows again, a queued or retained delta masked before it is dropped, and a queued item event goes out without its
  view.
- A resume of a durable topic that is more than 4000 events behind gets a snapshot, not the events.
- A forced shutdown waits up to 500 ms for replies already written before it cuts their connections.
- Who may read is decided by the connection lease. A process the host can tell is inside a vendor's tree is refused at
  `Hello` (FUG-621, whose section says what it cannot tell).
- A read takes a fixed number of store calls, whatever its length (FUG-688): a page and the rows take one for the session
  and the items and one for the payloads, and one more for each further 4 MiB or 1024 payloads. The Go host reads item by
  item. The session, the window and what of the streaming and waiting items is stored are read together, so a rows
  answer is of one moment of the store.
- The bytes of a message's image (`ReadMessageAttachment`) are read the same way: one call for the session and the item,
  one for the message and one for each 4 MiB of pieces.
- A refused read leaves one line in the host log: the operation, the error code and the session's id.

## Accounts, secrets and login of `internal/app` to `core/` (FUG-626)

| | |
| --- | --- |
| Original | `internal/app/{secret_service,secret_topic,vault_service,transcript_redactor,accounts_service,login_service,login_code,vendor_check}.go` in this repository (frozen Go core) |
| Where | `core/crates/hostd/src/services/{secrets,vault,accounts}`; the crate `login` (the login service) |
| Wire and storage format | `fugue.accounts.v1`, `fugue.secrets.v1` and `VaultService.{Setup,UnlockWithRecovery}`; the `secrets`, `quota` and `login` topic payloads |
| Vector tests | `core/crates/secretstore/src/tests`, and `core/crates/hostd/src/tests/served/{secrets_rpc,accounts_rpc,vault_rpc,edges}.rs` |

Changed: ADR 0013.

- `internal/credentials` (the accounts book and the choice of the next account) is not ported yet: it serves Team task
  routing and the model-adapter runtime, which the Rust core does not have. A port of it is parked on the branch
  `park/credentials-crate`.
- A put answers `updated_at` as stored, in whole milliseconds. The Go host answers it as its clock read it, finer than
  what a list then shows.
- A subscriber of the `secrets` topic that comes back with cursor 0 after the journal lost its first changes is sent the
  snapshot. Go catches it up without them.
- Who may call is decided by the connection lease. As the Go host does, the Rust host refuses, at `Hello`, a peer it can
  tell is inside the process tree of a vendor: of a session, and also of a login, a check or a probe (FUG-621).

Not carried over, with the vendors and features that need them: the Codex and agy accounts and their logins, the quota
command of a vendor that has one (agy), the choice of `account_picker.go` (which account a team task runs on) and
resuming team tasks when a quota reopens. Extra accounts of Claude are used by the sessions that were created on them
(FUG-621); they are not checked or logged in through `AccountService`, as on the Go host.

## The vendor session part of `internal/app` to `core/crates/hostd` (FUG-621)

`fugue.vendors.v1.VendorService` `ProbeVendors`, `StartSession`, `ResumeSession`, `Send`, `Steer`, `QueuePrompt`,
`CancelQueuedPrompts`, `Interrupt`, `CloseSession`, `ListSessions`, `SetSessionMode`, `SetSessionModel`, `SetSessionEffort`,
`GetContextUsage`, the five MCP methods of a session, `StopSessionTask`, `BackgroundSessionTask`, `CancelSessionQueued`,
`SendWaitingNow`, `ListSessionTree`, `ListVendorModels` and `ListCommands`; `ComposerService` `GetDraftComposer`, `GetComposerState`, `GetCommandMenu` and `CheckAttachments`; the
`vendor-sessions` topic, the live transcript writer, recovery at start and the close of live sessions at stop. Every other method
answers `unimplemented`. The directory of a session, and the roots a draft offers, are asked of the workspace service.

| | |
| --- | --- |
| Original | `internal/app/vendor_{service,sessions,runtime,session_actor,session_lifecycle,session_controls,session_observations,session_input,controls,mode,effort,models,queue_service}.go`, `vendor_pacer.go`, `session_topic.go`, `composer_{service,effort,seen}.go` and `session_tree{,_build,_rows}.go`, with `internal/hostapi/{composer_handler,vendor_tree_handler}.go` |
| Vector tests | `core/crates/hostd/src/tests/vendor`: the runtime with a scripted vendor, its live controls, steer and queue calls, a child of the vendor refused as a client, the account each session runs under and the model and command lists; the composer and the session tree in `tests/vendor` and `tests/vendor_tree.rs`; the real process in `tests/black_box` |

The session tree differs on purpose (FUG-685, FUG-690 and FUG-692, the owner's wishes: a session is found by where it
is, not by what it last did, and ready or closed is one thing to a user who resumes it either way). Within a workspace
there is one list, open and closed sessions together, ordered by their creation time, newest first, then by session id,
so closing, resuming, activity, a status or a rename never moves one. There is no closed fold. A `ready`, `detached` or
quietly closed session is idle: its `status_line` is only the age of its last activity, and `detached` is not said. A
close that wants a look says `failed`. The host lists the newest 10 sessions, never less
than down to `shown_floor`, which marks how far they reached and which a client sends back, so a newer session pushes
none of them out. `shown_rows` is one "Show more": that many of the hidden sessions past the floor join them, not
counting those listed below anyway. After them in `open` (`rows_above` says where) come the older ones that are not idle,
that failed (`vendor_exit`, `actor_failure`; a session that only cannot resume does not count) within the last 7 days by
the host's clock, or that are pinned; a client pins what it has listed there, so it stays. `remaining` counts every
session not listed. A filter lists every match, and matches what a row says: an idle one by no state word.
`new_session_blocked` says why no session can start in the workspace, in the words of the draft, by what the host last
read of the workspace: the tree reads no file of it, and says nothing for one not read yet. While that says blocked, a
tree read starts a read of the workspace behind it (one at a time per workspace, 3 seconds apart at least), and a
`vendor_session.tree_changed` event of the `vendor-sessions` topic tells the clients when the answer moved, so a
folder that is back frees the button at the next tree read. `closed_expanded`,
`closed_pages` and `seen_session_ids` are ignored. Go orders by the newest activity and folds closed sessions. A host
that still folds (the Go host, an older `fugue-hostd`) is not supported by the desktop's list, which shows only its open
sessions. No branch rows are sent either: every session stands directly under its workspace (Go groups them by branch
and worktree). `SessionRow.branch` and `worktree_path` still say where a session runs, the filter still matches the
branch, and the branch node kind and its fields stay in the contract for the Go host. The titles of a list are read in
one store call per 512 sessions. `core/crates/hostd/src/tests/vendor_tree.rs` proves the tree, closed sessions
included.

The Rust host alone also orders and filters that list (FUG-693). `sort` is by creation (unset), last activity
(`updated_at`) or name (no case, no accents, runs of digits by value; the first 64 bytes of the folded title, then
creation; a title the host may not release sorts as what stands in its place). `active_within_days` (by the host's
clock) or `active_since_unix_ms` (the client's start of day) lists and counts only what was active since, besides what
is at work or pinned; a text filter ignores it. Each order has its own floor, so a client that changes order or filter
sends none. `start_session_id` and `start_at_work` name the session to open on whatever the view is: the newest
created one at work, else the newest. All is one sort of the rows already read: no store query per row. No team is run
by this host, so there are no leads to sort. The Go host ignores these fields.

`updated_at` is a session's last activity, so what no person and no vendor did leaves it, unlike the Go host, which
moves it with every write (FUG-693): the host's start (the sessions it detaches, what it marks unknown of what a gone
process ran, a proof that a process is gone), its stop for a session with no turn open, the vault's lock and unlock, and
an event written only to make clients read the session again (a new command list, Send now offered or withdrawn). A turn
that the stop cuts off dates its session. The approval policy's own write (`update_policy`, which the host does not call)
still moves it.

Pull requests of a session (FUG-685) are served by the Rust host alone: `fugue.pulls.v1.SessionPullService`, a package
of its own so that the frozen Go host does not register it, and `SessionRow.pull_count` and `pull_state`, which the Go
host leaves empty. A session's requests are those it created, of two kinds:

- One its own call created. A tool call that succeeded, whose command holds the words `gh pr create` and whose output
  has the address of a request on github.com, of any repository, on a line of its own, makes a candidate (the last four
  of a call). The script is not interpreted. The candidate is a link only when GitHub says the request was opened while
  the whole call ran (the stored times of its transcript item), or within two minutes before its start or after its end;
  else it is forgotten. A host clock that is off by more than two minutes from GitHub's therefore loses links. Who
  opened it is not asked. Until decided it is neither counted nor shown. It waits while `gh` is missing, signed out or
  failing and while the vault is locked, and is not asked again for 30 seconds after a failure. A number the repository
  does not have is forgotten at once; a repository `gh` cannot resolve (also one the account signed in cannot read) is
  forgotten only after five tries and more than seven days after its call, and until then is asked about last. A session
  keeps at most 32. A candidate is asked about as its call is stored and when its session's card is opened; after an
  unlock or a start, those of at most 10 sessions, the longest not asked about first, one `gh` at a time.
- For a session with a linked worktree of its own on a branch that is not the default one, a request of the signed-in
  `gh` user whose head is that branch, in the same repository, opened after the session and before any later session of
  the same worktree and branch, and not linked by another session's own call. This is asked only when the session's card
  is opened.
- A lock: no new read starts, nothing is answered or written under a later epoch than the one a read or write was
  accepted in, and no title is kept. A `gh` whose turn came just before the lock may still be starting, since the
  launcher has no check before its fork; what it says is discarded.

Calls stored before are looked through once. Not detected: one created through another tool or another spelling of the
command (`gh -R o/r pr create`), one whose address the command did not print on a line of its own, and one the branch
rule would give a session without a worktree. A request that anyone opens within the window by other means, and whose
address the call printed, is taken for the call's.

The Rust host also writes three tables the Go host has by migration and leaves empty, `vendor_session_pulls`,
`vendor_session_pull_candidates` and `vendor_session_pull_scans`. The mark of a session looked through has a wall-clock
time and appears at an unlock or at the end of the host.

It also writes `vendor_pull_accounts` (FUG-725): which signed-in account sees the requests of an owner, or of the
repository a root stands in. A login is kept and never a token; it is read once an unlock and checked before use.

Not served yet: the idle detach. The Go host detaches idle team sessions only (`teams.idle_detach_seconds`, roles `team_manager` and `member`); a lone
session stays ready. The Rust host detaches none: that belongs to the port of Teams.

A session records the branch and the linked worktree of its directory once, as it starts, and a resume keeps them, as in Go
(`core/crates/workspace/src/checkout.rs`). Differences:

- The `.git` files are read; git is not run. So they are recorded on a machine without git, and for a repository that git
  would refuse for its owner (`safe.directory`).
- A repository with no commit yet records its branch. Go records nothing, as `git rev-parse` fails there.
- A repository that keeps its refs in tables (reftable) records no branch, as its `HEAD` file says
  `refs/heads/.invalid`; a linked worktree of one records its path and an empty branch. Go records the branch.
- A directory that is no work tree can record a branch where Go records nothing: the top folder of a layout of a bare
  repository and its worktrees, a bare repository inside another repository, and a directory inside `.git`.
- A branch name over 255 bytes, one that starts with a dot, or one that holds a control, format or line separator character
  (a joiner apart) is not recorded, and neither is such a worktree path. Go records what git prints.
- A repository that cannot be read gives nothing, never the branch of a repository around it. The start waits at most two
  seconds, and never fails for it.
- On the way out the branch and the worktree path are masked like other text, and both are empty while the vault is locked.
  Go answers them as stored.

`ProbeVendors` and `ListVendorModels` know Claude only. `ListSessions` has no team fields. Approvals and questions are served since FUG-623 part 2,
described further down.

The prompt queue is not ported: it holds prompts only for a vendor that cannot steer, and every served vendor steers. So
`QueuePrompt` answers `vendor.unsupported` and `CancelQueuedPrompts` answers that nothing was queued, as the Go host does for such
a session. A vendor without steering needs the queue first.

How the Rust host writes (FUG-668). The rows, their sequences and the order they are published in are those of one write
after another:

- When the session actor reads an observation, the items and updates that already wait behind it are stored in the same
  commit, and published after it. Nothing is waited for. A commit takes no further observation once it holds 32 changes
  or 1 MiB of content, and the actor reads at most 64 observations ahead. An observation that asks for anything else (a
  request, a turn's end, a report about the account, the session or an agent) ends the group and is handled alone, after
  it, and so does an item of a vendor turn that is not open yet, and live text of an item the group does not hold, so
  that no text shows before what was said earlier.
- A commit the store refuses (a row it already has or does not allow, an item never stored, the payload limit, a vault
  that locked meanwhile) is written again one change at a time, each handled as alone: those before the one at fault are
  stored, it fails as it would have, and what is written after a lock has no content. A commit that fails for the
  database (a full disk, an I/O error, a busy file) stores none of its changes, is not tried again, and the actor fails
  as for one write.
- A settle reads the session's own tool calls and waiting messages from where the last settle of this actor left them:
  a resume reads all, so what an earlier run left is found, and the close of that run reads only what the run recorded.
  Subagents and the calls under them are read whole, as a resumed session may bring one back.

Differences from the Go host:

- A steer goes only into the turn that was running when the call arrived, and none after the user asked to stop that turn. The
  Go host steers into whatever runs when its turn comes, stopped or not.
- A steered message is stored as a row, as a sent one is; the Go host stores none. It stands where the CLI says it took it,
  is `awaiting_vendor` and drawn last until then, is `not_delivered` when the CLI cancels or refuses it, and
  `delivery_unknown` when its process ended, or cannot be confirmed gone, before the CLI said what became of it
  (FUG-660, FUG-666, ADR 0018).
- An answer or thought that still streams when its session ends (a close, an exit of the CLI, output that cannot be read,
  a stop of the host) is stored as a message of its own with the status `cut_off`, drawn with "Cut off"; the Go host drops
  that text and reads the stored one as an ordinary message. A closing session reads of the CLI only what completes a
  block already open, so the `aborted` frame the CLI answers the close with is stored once. The text held of an unfinished
  answer is dropped when the vault locks: the open blocks, the live text still queued and an answer settled and not yet
  read, also when the actor sees only afterwards, by the revision, that the vault locked and opened again. Nothing is stored of
  one while the vault is locked, not even the mark. A subagent's open block is kept while its run is still known (a
  background run after the lead's turn); of a run that ended with the turn no frame or block that starts after it is
  kept. No recorded fixture of the CLI has stream events of a subagent, so that part is not tried against the real CLI.
  Lost still: the open block of a host that dies without stopping (a crash, a kill, a power loss) and of a session whose actor fails (a journal that cannot be written, a vendor that does not answer
  a delivery). Nothing is written while a block streams: the journal keeps the sealed content of every revision, so a
  flush every 5 s of a 30 KB answer that takes 100 s would keep about 300 KB for good and cost 20 synchronous commits
  (FUG-667).
- A request of a subagent the session knows and that still runs is asked of the user with or without a turn, and is bound
  to that run, not to a turn. One of a run that ended is refused, and one of a run the CLI never announced is asked
  in the lead's running turn only (FUG-665, ADR 0018). The Go host refuses every request of a vendor while no turn is active.
- Every request the relay refuses writes one log line that says why, with nothing of the request.
- A turn that the stop of the host cuts off ends `unknown`, also when the stop of the vendor's process was proved, so the
  banner says that it may not have finished. The close of the Go host records `interrupted` for a proved stop (FUG-666).
- A tool call still pending or running when its process is gone (close, exit, failure, stop of the host, at the start of
  the host after a crash, and at the resume for what an earlier run left) is marked unknown, as runs of subagents and their
  calls are. The start of the host settles only sessions whose old process tree it confirmed gone, never one in doubt. A
  resume refused after its vendor started (a close asked meanwhile, or the host stopping) has no actor and settles nothing
  itself: a call the store still shows as running there is settled by the next resume. The Go host leaves the calls
  running (FUG-660, ADR 0018).
- A detached or closed session has no process, so its rows and subagents show as unknown what the store still keeps
  running for a process whose stop is not proved. The store is not written. The Go host shows it running (FUG-665).
- As in the Go host, a session stays `ready` while a turn the vendor started by itself runs.
- A user message keeps what it was sent with, and its row names it (FUG-683, ADR 0018). The stored text is the user's own,
  without the text files inlined for the vendor, which the Go host stores with it; so a work item named only inside an
  attached text file is not linked from the message. The vendor gets the same bytes as before, and the command digest is
  unchanged. `ReadMessageAttachment` is served by the Rust host alone: the Go host answers `unimplemented`. Unlike the other
  transcript reads, it admits the app client only.
- A steer is claimed like a send, so its command id is delivered at most once also after a restart. The claim is released when
  the vendor adapter says nothing was written.
- A permission mode, model or effort change is sent beside the session actor, after the vault was asked, and recorded only once
  the vendor confirmed it. The changes of one session wait in three lines: the mode; the model and the effort; the MCP
  servers. Those of one line are sent one after another, in the order their calls arrived, and no line waits for another, so
  nothing keeps a stricter mode from the vendor. A call gives up its place a second before its caller would stop waiting:
  nothing is sent, the answer is `vendor.session_state` with the user message "The session was busy, so nothing was sent to
  the vendor. Try again.", and the same `command_id` may be sent again. `StopSessionTask` and `BackgroundSessionTask` do not
  wait in a line.
  The GPUI client shows that user message, as it does for a `vendor.session_state` refusal of a send, steer, queued
  prompt, resume, close or change of mode, model or effort that has one (FUG-666), not yet for the first send inside a
  start; a `deadline_exceeded` keeps its own words, "It may still apply".
- `CancelSessionQueued` does not wait for the actor, as an interrupt does not. During a send it stops the turn the vendor is
  taking the message for, or keeps back a message the vendor does not have yet. No steer goes into the turn it stops,
  also after a cancel that failed once the interrupt may have been written.
- `SendWaitingNow` ("Send now" on a message that waits) is served by the Rust host only; the Go host answers
  `unimplemented`. Only the app client may ask. It does not wait for the actor and is no stop: it marks no turn and cancels nothing. It asks Claude
  with `interrupt` and `send_now`, naming the message by the uuid it was steered under, and only a process whose own
  `system/init` listed `interrupt_send_now_v1`, because another one reads the request as a plain interrupt. A turn
  Claude aborts for the message does not end: it goes on until the reply to the waiting messages, and can be stopped as
  any other (ADR 0018). A Stop or a vault lock wins, also one that comes while the request waits to be written: the
  press then fails with `vendor.turn_not_active` and nothing is written. `GetComposerState` names the control
  (`send_now_label`, `send_now_tooltip`) only while a turn runs and the process offers it.
- A Stop or a vault lock also cancels the messages that wait in Claude (Rust host; `cancel_queued`, only for a process
  that lists `interrupt_cancel_queued_v1`), so none is answered after it (ADR 0018). The Go host leaves them with the
  CLI. A message the host had not written yet is refused and its claim released, so the client keeps its text.
  A message that was sent while a turn of the CLI's own ran and that a Stop or a lock cancels there ends its turn
  `interrupted` and reads "Not delivered"; its text does not go back to the composer. A Stop while a message is still
  being prepared stops both: the message is held back and the CLI's own turn is interrupted.
- A command id is delivered at most once, also after a restart (FUG-612). Before the vendor sees a message the store holds a
  claim for its command: sealed payload rows of the session, named by the digest of the command id, so the schema does not
  change, the Go host passes over them and purging the session removes them. A retry of a delivered command answers as the first
  did. A claim without the delivered mark (a crash or a vendor failure after the claim) answers `vendor.delivery_unknown`:
  nothing is sent again. A message held back after its claim, by a vault lock or a stop, releases the claim with one more row
  (payloads are never deleted), so the command can be sent again after a restart. The digest of a command covers the
  attachments, and for a resume the permission mode: another digest under the same id is refused.
- `Send` waits at most 25 seconds for a delivery. Past that it answers `deadline_exceeded` while the delivery goes on, as the
  Go host does, and the client repeats the call with the same `command_id` to get the outcome, or `deadline_exceeded` again
  while it still runs. Nothing more is promised. The 25 seconds include the start snapshot, which is cut off at 10 and whose
  duration is logged (FUG-611). A delivery the vendor has not answered after two minutes stops the session.
- An interrupt does not wait for the actor (FUG-613): a stop asked for while a message is being handed over keeps it back, or
  reaches the vendor as soon as the turn has a name.
- A turn the CLI begins by itself (a background task reported, another agent wrote) is open from its `message_start`, and
  Stop, Esc and a vault lock reach it with the protocol interrupt, its bound and its escalation. The session's state stays
  `ready`, because only a ready session takes a message: `ComposerSession.own_turn` and the sidebar's running mark say that
  it runs. A lock during it puts the session in `waiting` for the vault, and `own_turn` is then not set. A Stop the
  adapter cannot take yet (a message is being written to the CLI) is forgotten, and can be pressed again. It ends as
  `interrupted`, with no failure notice for the CLI's `error_during_execution`. A message sent during
  it is Fugue's turn, and Stop is then that turn's: with `cancel_queued` it takes both. A turn the vault is already locked
  for is stopped as it begins. From the CLI's notification of the task to its `message_start` nothing is offered. A CLI
  that cannot cancel may take the waiting message after the interrupt, and then meets the escalation. The vendor turns an
  interrupted turn of Fugue's had absorbed are closed with it. The Go host offers no Stop for a turn of the CLI's own.
- A session whose old process leader is confirmed gone, but not its tree, can be resumed by the user alone, and the transcript
  gets a warning that a background command may still be working. An automatic resume and an unconfirmed leader are refused.
  After a killed host this is every session whose vendor has no scope (macOS, or no systemd), which the Go host resumes on
  the next message (FUG-589). So the composer of such a session offers no Send (`send_resumes` false), and it, the banner
  and the refusal say to press Resume (FUG-666). A leader not confirmed gone keeps the sentence about restarting the host.
- The live text of a delta is let go before the next frame is read, and the coalescer copies only what was appended.
- The notice of a vendor that ended with an error is recorded also when no turn was running.
- A close records `VendorProcessExited` and then `VendorSessionClosed`, and ends an open turn as interrupted when the tree is
  proved gone, as unknown otherwise. The Go host has two paths that record it differently.
- A turn of the vendor's own is taken in every state of a live session. The Go host ends a session that waits for the vault
  when the vendor opens one.
- A vault unlocked while the interrupted turn is still ending leaves the session ready. The Go host leaves it waiting.
- After a session failed, a tree confirmed gone counts as proved, as at a close and an exit. The Go host asks for the stricter
  proof there, which a host without scopes never has.
- A later proof that the processes of a closed session are gone leaves `updated_at`, the time its row says it closed,
  which also dates how long a failure holds the session list (FUG-690). The Go host sets it to the time of the proof.
- A vault lock leaves a detached session as it is. The Go host ends it, and with it the vendor that did not stop.
- A vault locked while a session starts leaves the session waiting for the vault. The Go host ends it.
- Without a systemd scope, a process left in the group of a vendor that a restarted host could not confirm gone is refused
  at `Hello` while that group has members. A process that left the group is not known to the restarted host (FUG-655,
  below).
- A close and an exit end the turns the vendor opened on its own. The Go host leaves them open until its next start.
- A session title is masked again on the way out, so that a value protected after it was stored does not appear. The Go host
  answers it as stored.
- The composer and the tree know the sessions this host runs: a Claude session, no team and no
  queued prompt. A draft is of the machine's own login. `GetDraftComposer` shows Codex and Antigravity as not served by this host yet, and offers no
  permission mode for them, and `CheckAttachments` answers `vendor.unsupported` for them.
- A command's name and description and a model's name are masked on the way out, wherever a model is named: the model menu,
  the recent models, a session in a list, the topic and the tree, and the note of an effort reset. While the vault is locked or
  the protected values cannot be read, no command is listed and no model is named. The Go host answers them as it holds them.
  One model goes out as it came in: the `choice` of a `GetDraftComposer` request is sent back with it, so that the desktop
  does not start the session with another model after the vault is unlocked. The effort levels offered are those of the model
  as recorded, also when it may not be named.
- A command whose name holds a control or format character is not listed.
- A command list the vendor changes (`system/commands_changed`) is remembered for drafts and told of as it arrives. The Go
  host's live menu has it at once, but its draft menu and its event wait for the next `system/init`.
- A first report of no commands is remembered, and replaces the list an earlier session left. The Go host does not remember it.
- Sessions of one vendor, workspace and root share the list a draft shows, and the latest report stands there, also one that
  says what its session said before. The Go host leaves the other session's list there.
- The note of an effort reset is sent also when the new model has no effort, with no menu and no chip. The Go host leaves the
  note out with the menu.
- Choosing the default effort again drops that note and appends a state event, so that every reader drops it. The Go host
  drops the note and appends nothing, the level being the same.
- A composer read waits for the vendor until 4 seconds after it began, for its check and, in a draft, its model listing. Past
  that the draft says the group is loading, and the other reads answer as after a failed check; both go on for a later read.
- The tree's count of waiting requests and its `interaction_sequence` are of one moment. The Go host reads the sequence
  first, so its count can hold a request the sequence does not include yet.
- Once the vendor took a message, a failure to record it answers `vendor.delivery_unknown`, as does a command whose session
  ended in the middle of its delivery. The Go host answers with the error it got.

Accounts. A session keeps the account it was created on: `StartSession` creates it on the machine's own login, as on the Go
host, and a stored session of an extra account (a team task of the Go host) is resumed on that account or not at all. The vendor
of an extra account is given its home under `<data>/vendor-homes/claude/<id>` as `CLAUDE_CONFIG_DIR`, the vendor of the
machine's own login none. Fugue reads, copies and writes no credential: the sign-in is the CLI's own, kept in that home, and
only `auth status` is asked about it. The home links `settings.json`, `settings.local.json`, `plugins`, `skills`, `commands`
and `CLAUDE.md` of `~/.claude`, as on the Go host, so an `env` or `apiKeyHelper` in those settings applies to every account.
`HOME` is passed on, so the profiles in `~/.config/anthropic` are shared by all accounts. On macOS the CLI's documentation
says that its Keychain entry is keyed to `CLAUDE_CONFIG_DIR`, and that it falls back to `.credentials.json` in that folder.
A start runs no `--version` or `auth status` of its own; the Go host runs both when the configured binary is not an absolute
path.

- The account is checked in the service at every start, resume and resume by a message, under the session's slot and right
  before the vendor is started, and the vault is asked again after it. An extra account must be opted into and named in the
  host configuration, its home must pass the checks below, and `auth status` must answer that it is signed in with its own
  sign-in. A login of the machine's own account under way holds no account back, as the homes are apart. Each refusal is
  `vendor.session_state` with a user message, starts nothing and claims no command. The Go host checks no sign-in, and runs
  a session of an account it has not registered on the machine's own login.
- The machine's own login is never refused and nothing is asked before it starts, as on the Go host: a CLI that is not signed
  in says so itself. A 401 marks the account as needing a login, and a turn that runs to its end clears that.
- Own sign-in, as assumed of the real CLI and not verified against it: `auth status` answers `authMethod: "claude.ai"`, with
  `apiProvider` `firstParty` or none, no `apiKeySource`, and `storedClaudeAiLogin` not `false`. So an `apiKeyHelper`, or a key
  or token in `env`, of the settings does not pass for the account's sign-in; neither does a CLI that does not say how it is
  signed in, nor a sign-in with an API key, a long-lived token or another provider. The CLI's documentation says that with
  `-p` a key that is present wins over the sign-in; what `auth status` prints then is not verified.
- `auth status` of an extra account is asked in the directory of the session, so that a key or a helper in the settings of
  the project shows too. Behind it, a session of an extra account whose `system/init` names an `apiKeySource` other than
  `none` is ended, with a notice and the turn failed. This cannot be before the first message: the CLI sends `system/init`
  only with a turn, after it was given the message, so the request of that turn may already have been made.
- A home must be a directory of the data directory's owner, with no link on the way, and is closed to mode 0700. It is made,
  checked and closed through directory handles that follow no link; one its owner cannot read is refused. Its
  `.credentials.json` must not be a link or have a second name.
- Once the CLI has answered, the configuration and the home are looked at again before the vendor is started. A status
  command that errs or runs out of time is recorded on the account as a failed check, and the last known sign-in is kept.
- Extra accounts that differ only in letter case would share one home on a file system that ignores case, so neither is used,
  on every platform. `validate_config` refuses a global file that names such ids. The load of a stored file does not, so
  that the host starts, and each use of them is refused with a message. The Go host accepts them.
- A running session of an extra account that left the configuration takes no message and no steer; it can be interrupted and
  closed. The Go host goes on with it. A login or a new sign-in leaves running sessions as they are, on both.
- The host configuration is read at each use of an extra account, so one that is added or removed counts without a restart. A
  removed account stays in `ListAccounts` until the restart. At the start of the host the homes are made under one time limit
  for all of them; one that fails is logged once, with its entry, and tried again at its next use.

The lists:

- `ListVendorModels` is refused with `vendor.vault_locked` while the vault is locked, so no vendor process is started then;
  the names are masked. The Go host answers. A caller waits at most 45 seconds for a first listing and gets `canceled`, the
  listing goes on; the Go host waits as long as the caller does.
- An extra account is listed on only with its own sign-in, as above: `logged_out` when the CLI would run on a key, `failed`
  when its status command tells nothing. The log line of a listing names no account; the Go host's does.
- `ListCommands` masks names and descriptions and lists no vendor command while the vault is locked.
- The command list a draft shows is remembered from sessions of the machine's own login only. The Go host remembers it from any
  account, though what a vendor offers can differ by account.

At a stop of the host the vendors are stopped as the drain starts, also one still in its handshake: the stop order runs, which
interrupts a vendor past its handshake and closes its stdin, and what is left after 5 seconds is killed. A second stop signal or the stop deadline kills every process tree the
host spawned and can still tell, probes and adopted orphans (FUG-655, below) included, and ends the host at once, recording nothing: the next start's recovery does that. A host that
is itself killed (`SIGKILL`, a crash) runs neither; the next start reaps the processes of the stored sessions, and a vendor that
was still starting has no record to reap it by.

A stop that finds a change of a workspace still running after 5 seconds closes the transcripts and the vault, leaves the
store open and ends the process with the data directory locked, so the next host starts only when that change can write
no more. A file save that still runs is not waited for.

Without a systemd scope a tree is known from the process table, as the leader's group and the descendants a read saw
while their parent lived. A child that leaves the group and whose parent ends before a read, as in
`( setsid sh -c '...' & )`, is linked to the vendor by nothing in that table. The Go host does not know it: `Hello` accepts
it, no stop or forced exit kills it, and a stop may report the tree gone while it runs. `fugue-hostd` on Linux keeps it
known (FUG-655):

- The host is a child subreaper (`PR_SET_CHILD_SUBREAPER`), so an orphan is handed to it and stays its descendant while it
  runs. A host that cannot make itself one does not start. `Hello` refuses every descendant of the host, whatever its
  environment, its group or its session: the host starts no client of its own. The desktop app that starts the host, and
  the user's terminals, are not descendants. A program that a vendor or a login starts is one, a terminal or the app too,
  as it is a member of the scope where one is made.
- The host reaps what it adopted when the system says that a child ended, so no timer is added. It never takes the status
  of a child of its own: every spawn goes through `fugue_platform::children` (clippy refuses any other), which lists the
  child by pid and start time before the reaper judges again, and forgets it only once it is confirmed gone. Spawns run
  side by side; the reaper waits its turn while one is under way.
- A session's vendor without a scope carries `FUGUE_SPAWN_ID` in its environment. An adopted process with the mark of a
  tree, still in the host's cgroup, is that tree's: a stop signals it and waits for it. One that moves to a cgroup of its
  own is left from then on. The mark is not membership: it lets nothing into `Attach`, as another session could copy it.
  A process that hands itself on while its mark is read is looked for again; a tree where it never holds still is not
  reported gone. One that does so over and over is not where a read of the whole table finds it: after its other steps a
  stop also kills the host's own children with the tree's mark, again and again until none is seen for 20 ms, for at most
  half a second, and reports survivors if one with that mark was still seen in the last 20 ms. A scope that was asked for
  and not confirmed in time is looked for at every read of the table while the leader runs, and killed at the stop; one
  that the leader ended before being seen in is not found, and what only it holds is neither killed nor reported.
- The host's own commands (a login, a status or version check, a model listing, `gh`, `git`) carry another mark,
  `FUGUE_OWN_ID`, and no tree's. What they detach is not stopped with the command, unless a read saw it while it was
  still in the command's process group or below a process of the command: then it ends with the command, as under the Go
  host.
- A host that exits, cleanly or forced, kills every process it adopted that is still in its cgroup, and what that leaves
  to it, before it gives up the data directory. It spares what carries the mark of its own commands and no tree's: a
  browser a login opened that was not running, a credential cache daemon, `git gc --auto`. A process with both marks is
  killed. One that lost both (`env -i`, a program that clears its environment) is killed too. So is one whose environment
  the system refuses to the host, a process that made itself undumpable as `ssh-agent` does: a vendor's program can do
  the same, and would else outlive the host. It signals nothing that is not its child, and its last read of them
  is the first one half a second after it began (the time inside one read is not counted); a kill that could not finish
  is logged.
- A process that is starting a program has no environment for a moment, which is not an environment without a mark
  (FUG-680). A mark is only taken as missing from an environment read whole, against the length the process table gives,
  of a program that is loaded: for a moment the environment being loaded is as long as one that holds nothing. Only the
  first 4 MiB are read, and count as the whole.
  A process that does not tell is asked again for the first 100 ms of a kill, one window for the whole kill, and a "no"
  it gave stands. After that, and at once for one first seen then, a host exit kills it, and a session stop, which
  kills by a mark only what has been seen to carry it, leaves it. The same holds where the cgroup of a child cannot be
  read, unless its environment spares it.
- At a normal close of a session, a program the vendor left running (`nohup`, a development server) is now stopped also
  when it was detached twice, as a scope stops it. One that was moved to a cgroup of its own, as a desktop does with what
  it launches, is left running, as it would leave a scope; it is still refused at `Hello`. One that cleared its
  environment and whose parent ended before a read saw it belongs to no session: it runs until the host exits.
- With a scope nothing changes in what a stop reaches: the cgroup decides. The host also reaps the orphans of a scoped
  vendor, and refuses them as descendants.

Limits:

- A vendor's command that drops `FUGUE_SPAWN_ID` and sets `FUGUE_OWN_ID` to the host's pid and start time, neither a
  secret, is spared at a host exit and runs on after it, where the next host takes it for a client. While this host
  lives it is refused.
- A host that ends by `SIGKILL` or a crash hands its orphans to the next subreaper above it, or to init. The next host
  cannot tell them from a client, except those in the group of a recorded vendor. That is the Go host's limit too.
- What a vendor has another service start (`systemd-run --user`, D-Bus activation, `at`, cron) does not descend from the
  host, with a scope or without one.
- macOS has no such setting, and `kqueue` cannot follow the forks of a tree there. On macOS the limit of the Go host
  stands: the double-forked child is accepted at `Hello`, survives a stop and a forced exit.
- A child accepted at `Hello` is a client like any other: it can also set the permission mode of a session, its own
  vendor's included, to `auto`.

### What the GPUI desktop calls, from start to a working session (work list of FUG-629)

Every Host API call and topic `desktop-gpui` uses (the descriptors of `fugue-hostlink`), against `fugue-hostd`. "Served" means
the method is registered by `fugue-hostd` and tested in `core/crates/hostd`. The desktop's launcher has started `fugue-hostd` and found it by `host.json`
and the socket, both written as the Go host writes them; no run of the app's window against it was made.

| Step | Calls and topics | `fugue-hostd` |
| --- | --- | --- |
| Start the host | runs `fugue serve --app-idle-grace`, the binary beside its own (`bin/fugue` in a cargo run) | served: the same command line, idle stop and detaching. The desktop starts `fugue-hostd` unless `SYNX_FUGUE_HOST_IMPL=go` (FUG-694) |
| Connect | `HostService.Hello`, `HostStatus`, `Subscribe` | served |
| Vault | `VaultService.GetStatus`, `Setup`, `Unlock`, `UnlockWithRecovery`, `Lock`; topic `vault`; `SecretService.ListSecrets`, `PutSecret`, `DeleteSecret` | served |
| Window | `AppStateService.ListWindows`, `PutWindow`, `GetPreferences`, `PutPreferences` | served |
| Accounts | `AccountService.ListAccounts`, `CheckAccounts`, `StartLogin`, `CancelLogin`, `SubmitLoginCode`; topics `quota`, `login` | served |
| Workspaces | `WorkspaceService.ListWorkspaces`, `GetWorkspace`, `GetEffectiveConfig`, `ValidateConfig`, `UpdateWorkspaceConfig`, `ConfirmWorkspaceConfig`, `RejectWorkspaceConfig`, `ListWorkspaceDir`, `FindWorkspaceFiles`, `ReadLocalImage`; topic `workspaces` | served |
| Session list | `VendorService.ListSessionTree`; topics `vendor-sessions`, `interaction` | served |
| Composer | `ComposerService.GetDraftComposer`, `GetComposerState`, `GetCommandMenu`, `CheckAttachments` | served |
| Session | `VendorService.StartSession`, `ResumeSession`, `Send`, `Steer`, `QueuePrompt`, `CancelQueuedPrompts`, `Interrupt`, `CloseSession`, `SetSessionMode`, `SetSessionModel`, `SetSessionEffort`, `CancelSessionQueued`, `SendWaitingNow`, `StopSessionTask`, `BackgroundSessionTask`, `GetContextUsage`, the five MCP methods | served (`QueuePrompt` answers `vendor.unsupported`; a vendor that steers never asks for it) |
| Approve | `InteractionService.ListPending`, `Answer`; topic `interaction` | served |
| Transcript | `TranscriptService.TranscriptRows`, `TranscriptItem`, `TranscriptItemDetail`, `TranscriptSubagents`, `TranscriptSubagentRows`, `ReadRemoteImage`, `ReadMessageAttachment`; topics `transcript:<id>`, `transcript-delta:<id>` | served |

Before FUG-621 part 3 five of these answered `unimplemented`, and the desktop took it so: `ListSessionTree` left each
workspace without sessions, marked stale (fails); `GetDraftComposer` left a new session with no agent and a model menu that
says "Loading models..." with no end (waits for ever); `GetComposerState` showed "Could not read this session's composer. It
will retry." and Enter did nothing (fails); `GetCommandMenu` closed the slash menu (hides); `CheckAttachments` dropped the
files with a message (fails).

The allowlist also names `ReadLocalFile`, `ReadWorkspaceFile`, `WriteWorkspaceFile`, `SetOpenFiles`, `ReadTurnBaseline`, and
methods of the task, work item, memory, UI action and language services; nothing in `desktop-gpui` calls them yet
(`ListWorkItems` and `GetWorkItem` are served, see FUG-628).

## `internal/interaction`, approval cards and `internal/uiactions` to `core/` (FUG-623)

| | |
| --- | --- |
| Original | `internal/interaction`, `internal/uiactions` and `internal/app/{approval_card*,interaction_views}.go` of this repository |
| Where | The crates `interaction`, `approvalcard` and `uiactions` |
| Stored format | None: requests, grants and receipts live in memory |
| Vector tests | `interaction/testdata/answers.json` (code, message and outcome of answers sent through the Go service) and `decide.json`, `approvalcard/testdata/parity.json` (whole cards, command and path risk, the escaped and right-to-left ranges and letter scripts over all of Unicode) and `uiactions/testdata/parity.json`, all recorded from the Go host |

Changed: ADR 0015.

- The libraries have no screen registered: the Go host's `secrets.list` comes with the service that hosts it.
- Team proposals and task questions, Codex and agy relays are not ported.

### The host of the approvals (part 2)

`fugue.interaction.v1.InteractionService` `ListPending` and `Answer`, the `interaction` topic, the relay of Claude's
permission requests, questions and plan answers, the expiry timer, the replay cache of command ids and the saving of secret
answers.

| | |
| --- | --- |
| Original | `internal/app/{interaction,interaction_answer,interaction_dedup,interaction_expiry,interaction_topic,session_claude_relay}.go` and `internal/hostapi/interaction_handler.go` |
| Where | `core/crates/hostd/src/services/interaction`, and `services/vendor/decided.rs` for the session's side |
| Vector tests | `core/crates/hostd/src/tests/vendor/approvals.rs` and `tests/served/approvals_rpc.rs`; the rest is in `core/crates/hostd/src/tests` |

Not served: `UiActionsService` and the `ui:<workspace>` topic. Only the session tool service of an agent requests a UI
action, and it is not ported; its ticket brings both. A stop of a turn ends the vendor requests of the turn. The check of a
memory write names no turn, as in the Go host: its card goes when the vendor cancels the call.

Differences from the Go host:

- Only the desktop app (`CLIENT_KIND_APP`) lists, answers and follows the topic. The Go host also lets the TUI, the CLI and
  the app's background process. The kind is what the client says at `Hello`; a process of a vendor's tree is refused there.
- A vendor request the host ended (stop, lock, withdrawal) is forgotten: a late answer is told "not found", where the Go
  host says it was already answered. A request the vendor asks again is shown to the user again; no earlier decision is
  replayed.
- A command id stands for the whole answer, secret values included: the same id with anything else changed is refused.
  Its digest starts with a random value of the process, and a vault lock forgets the answered commands.
- What the user types for a secret question, as a value or as text, is masked in the transcripts before the answer is taken,
  so that the vendor cannot echo it in between.
- A secret value that is not valid UTF-8 is refused: it could not reach the vendor as it is.
- A decision is delivered only after it is recorded, and only if no stop, cancel of queued messages, close, vault lock or
  end of its turn came meanwhile. This is asked under the session's write lock (`Session::resolve` takes the check), and
  a lock undone since the decision was taken counts. A decision that cannot be written closes the session.
- A vendor request id open in two turns ends the first and refuses the second.
- `CancelSessionQueued` ends the open requests of the turn at once, as a stop does; the vendor is told the request failed.
  The Go host leaves them answerable until the turn ends. After a cancel the vendor refused, the turn can ask again.
- A log line about an approval names its method, and the tool only when it is one of the CLI's own, from a list, or the
  request is a question; the Go host's Claude relay writes no such line (FUG-660, ADR 0018).
- As in the Go host, a mode, model or effort change and a steer leave an open request as it is: an allow still allows the
  one call that was shown, and `allow_session` grants what the card named when the request was asked.
- A Claude request has no deadline, so nothing of a vendor's expires; the timer serves the requests that have one.
- `allow_session` grants only what the Claude adapter could read whole and name on the card (ADR 0015, "A grant for the
  session"); the journal records those words. An answer that may set the permission mode waits its turn behind the mode
  changes, and the mode the vendor then has is recorded.
- The rules and directories of a session grant live in the CLI's process: neither a change of policy nor a vault lock
  ends them, and no request of the CLI that takes them back is used here. A mode change ends the `acceptEdits` grant;
  for the rest the user closes the session and resumes it, which starts a new process.

## The agent UI layer: `internal/uiactions` and `internal/app/uiactions_*.go` reworked (FUG-727)

`core/crates/uiactions` is no longer the port above: a module implements `UiModule`, and the rules are at the head of its
`lib.rs`. `testdata/parity.json` still holds what Go made of names and values. What differs from the Go host:

- A target is named keys, not an item id. The host refuses `target_not_visible` (Go: `item_not_visible`), has
  `invalid_target`, `unknown_view`, `user_only_field` and `unknown_module`, and no longer guesses from the screen opened
  last.
- The app watches `UiActionsService.Watch` and gets typed fields; the Go host does not serve it. A window that cannot
  draw a screen is answered `not_supported`. An event with a draft says `on_click`.
- A mute and "opened by this session" are per screen and target.
- A field name that looks like a secret's is allowed for a stored secret's name alone.
- `ssh.config` takes no scope or save mode the Go screen refused, and its rules are those of a save.
- `database.connection` takes no `auth`, `schema_filter`, `save_mode` or `scope`, which the Go screen did: the field list
  of the design does not. `warn_before_prod_writes` and `sensitive_columns` are answered `user_only_field`. A draft
  leaves SSL off only for `127.0.0.1`, `::1` or `localhost` (Go: every loopback address), also when it names no mode and
  the save's default would be off; a certificate or key path is refused while SSL is off, as a save would drop it.
- The screen tools go to a session the user opened (role `assistant`). The Rust host has no lead session yet.
- Arguments over the size limit of a tool are refused before they are read, and are not counted against the rate
  limit: nothing was parsed, and the RPC limit bounds them.
- A registration that breaks a rule stops the host. The Go host left the module out. Every host test starts the
  host with the real registrations, so such a module does not reach a release.

## `internal/snapshot` and the turn diff of `internal/app` to `core/crates/snapshot` (FUG-622)

The originals are `internal/snapshot` and, in `internal/app`, `vendor_turn_diff.go`, `vendor_turn_scan.go`,
`vendor_turn_overlap.go` and `turn_baseline.go`. The vectors were recorded from the Go host:
`testdata/parity.json` (trees, skips, changes and added lines of the same steps on a work tree) and
`testdata/turns.json` (the `turn_diff` item, masking, the secret notice, baselines, overlap). The shadow
repository layout, the limits, the deny list and the git commands that make and compare trees are the Go
host's.

Stricter than the Go host, or different:

- No command on a shadow repository reads the system or global git configuration. Of the user's
  configuration only the names of the global ignore and attributes files are asked for, included files
  followed. The shadow configuration is written whole and
  its repository is made without a template.
- A git command that is dropped or over its time is killed with its process group.
- A tracked directory replaced by a link, a tracked file replaced by a FIFO and an unreadable file each
  make every Go snapshot of that directory fail. Here the link is recorded and what was below it leaves
  the tree, the FIFO's file leaves the tree, and the unreadable file keeps its last content and is named
  as skipped.
- A tracked file that is now reached through a link leaves the tree, also when its content is the same.
- The lock a killed `git fast-import` leaves on `refs/fugue/import-tmp` is cleared; the Go host keeps it,
  and every later large snapshot fails.
- Protected directories (the host's data directory and the shadow repositories) are never read, also
  when a project holds them, and a project inside one is refused.
- A file that crosses the size cap, or cannot be read, between the two snapshots of a turn is not
  reported as added or deleted; the item is partial.
- A file or link that both snapshots of a turn left out, for the same reason, with the same device,
  inode, size, `mtime` and `ctime`, does not make the turn partial or its secret scan incomplete
  (FUG-675). The Go host counts everything the end snapshot left out. It still counts when the start
  has no record of it, when it was changed less than 2 s before the start snapshot began (the coarsest
  step of file times allowed for) or its `ctime` is one the clock had not reached (a future `mtime`
  alone says nothing: a program can set it), when the clock of the host went back during the turn, and
  always for a directory: a repository inside that is not recorded
  as a directory of its own, or a directory that cannot be opened, has no cheap identity, since its
  own times do not change when a file below it does. Such a turn says `partial` every time, which is
  what can be said of it: what changed there is not known. A file the start left out as too large,
  unreadable or for a name git refuses, or a repository inside that it did not record, that is no
  longer there at the end (deleted, or moved away) counts too; one
  an ignore rule or the deny list keeps out does not. A write through a memory map that was open
  before the turn is not seen when the system does not move the file times for it (on `tmpfs` it
  may never), and a file system whose clock is not the host's (a network mount) is outside what the
  2 s cover.
- What that costs: one `lstat` per left-out path, off the async threads and under the turn cap, and
  no read. A start keeps about 70 bytes beside each left-out path while its turn is open, and the end
  builds a map of them. Their number is not held to the file ceiling of a directory (200,000) itself:
  files recorded before that a rule now covers come on top of the new ones the ceiling lets through.
- A turn takes a list of directories, worked on several at a time under one cap. Paths carry the
  directory's label when it has one. A directory that cannot be recorded makes the item partial.
- Maintenance keeps no records: it keeps the refs of the snapshots the process holds, drops the others,
  repacks and prunes what changed, and removes a shadow repository that was idle for the retention, or
  whose project is gone and that was not used for seven days. One over its size ceiling once packed is kept and reported. The Go host never
  calls its `Maintain`.
- What is ignored or hidden, what `partial` means and how damage is mended differ as
  [ADR 0014](adr/0014-core-turn-snapshots-stricter.md) says.
- git is found in the standard directories when `PATH` has none. The Go host looks there too, but its probe
  keeps the failed `PATH` lookup, so it takes no snapshot then.

As in the Go host, a file that git ignores is in no snapshot, so a turn's diff does not name it.

A file that is gone is not refused by `ReadTurnBaseline` as the Go host refuses it (`workspace.file_not_found`): it
answers with what is kept, `none` when nothing is, or an error of containment as any path. A turn whose snapshots saw
the file deleted drops the copy an earlier turn kept of it; a file removed between turns, or in a turn without
snapshots, still answers with that copy (FUG-660, ADR 0018).

As in the Go host, a snapshot does not see into a directory that is a git repository of its own. The
host records such a repository by passing it as one more directory, which `nested_repositories` finds.

Not ported: restore, the tool and safety snapshots, the snapshot record store, the activity log and the
porcelain reader, which only the native harness uses.

Hosted in `fugue-hostd` (`services/snapshots`, behind the session runtime's `TurnSnapshots` port). What the host
has to do, and does:

The case of a turn that changes files is `core/crates/hostd/tests/black_box/snapshots.rs` with the
snapshot tests of `services/snapshots`.

| Need | Where |
| --- | --- |
| git, one engine over `<data>/snapshots` | Located once at start. Without a usable git the host runs and every turn says `unavailable` |
| What is never read | The data directory, the socket and runtime directories, the places of credentials that `services/snapshots/credentials.rs` lists or a variable such as `GNUPGHOME` names, and in the snapshot of the home directory, or of one above it, every dot entry at the top of the home; a repository inside is a directory of its own, recorded by its own rules |
| Directories of a turn | The session's root as the workspace service validated it, and the repositories inside it from `nested_repositories` (2 s of the turn's 8 s; late means the root alone, and the item says `partial`) |
| A session attaches (start, resume) | `warm` in the background; a turn that starts meanwhile waits 2 s for a directory that is being primed, then leaves it out |
| Before a turn's input, and a vendor's own turn | `begin`, within the runtime's 10 s; the search and the engine share 8 s, so a slow directory is left out and the rest is recorded. A stop or a close ends the wait |
| A delivery that fails | `discard` |
| The turn exists | `track` |
| The turn ends | `end`, then the `turn_diff` item and the `possible_secret` notice, before the end is appended. While the host stops none is taken and the item says `unavailable`; the turns that end with their session share one cap |
| The session ends | The priming is stopped, without waiting for it as the Go host does, and `release_session` drops what it held, baselines included |
| `ReadTurnBaseline` | App only; the path is confined to the root like a read, also for a file that is gone, then looked up in memory by session. Unlike the Go host it answers only a session of the asking workspace, and `locked` with no text while the vault is locked |
| Changed-line marks | `ReadLocalFile` with `marks` (FUG-496, not in the Go host): the text sent, compared with the baseline of the session named, or else of the latest-started turn, in both cases of a session of the asking workspace. No old text while the vault is locked. A turn drops its session's baselines of every file it changed, all of them when it could not record a directory, and those below a repository it did not record. Another session keeps its own of those for a tab of it, but is no longer picked when none is named |
| Clean-up | `maintain` a minute after start and every 24 h; counts and the keys of oversized shadows are logged |
| Host stop | The sessions end their turns, then the priming and the clean-up are stopped |

`ReadTurnBaseline` is the only Host API call of the Go host for snapshots, and the only one the desktop app
allows. The changes of a turn reach clients as the `turn_diff` item of the transcript. Neither host has a call
that reverts a turn, and there is no snapshot topic or event, so none is served here.

When no baseline could be taken the turn starts all the same, its `turn_diff` item says `unavailable`, and its
files answer `none`. A scan that did not cover everything and found nothing is written to the host log with the
session and turn: no item has a field for it, in either host. The line carries counts by reason, no path and no
name (`too_large`, `unchanged_too_large`, `scan_time_cap` and so on); a turn that left out only untouched paths
logs one too.

A host that dies between a snapshot and its item records nothing for that turn, as in the Go host. The refs it
left are dropped by the next clean-up.


## `internal/workspacememory` and the memory part of `internal/app` to `core/crates/memory` (FUG-627)

The originals are `internal/workspacememory` and, in `internal/app`, `memory_api.go`, `memory_service.go`,
`memory_views.go`, `memory_import.go`, `memory_envelope.go`, `memory_tools.go` and the memory part of
`session_tools.go`; in `internal/hostapi`, `memory_handler.go` and `memory_proto.go`. `fugue-memory` holds
the rules and the stored form, `core/crates/hostd/src/services/memory` who may call what and the `memory`
topic. The tables and both full-text indexes are the Go host's, with no schema change: each host reads what
the other wrote.

The vectors (`testdata/unicode.json`, `language.json`, `export.json`, `decode.json`, `store.json`: the
character classes search folds by, the language check, the bytes of the exchange file and what is read
back, and a run of writes with its rows, history, searches, session blocks, export and import) and
`testdata/render.json` (what a model reads and how the tools are declared) were recorded from the Go
host. The calls over the socket are tested in `core/crates/hostd/src/tests/served/memory_*.rs`.

**Search scores differ after an entry was changed.** The Go host's SQLite driver (3.53.3) keeps a removed
row of a `contentless_delete` index in the statistics bm25 reads; the SQLite bundled with the core (3.54.1)
does not. On a database whose entries were changed, the two hosts give other scores, and two results that
are close can change places. Rebuilding the index gives both the same scores, which is how the vectors and
the contract compare them.

Stricter than the Go host, or different: [ADR 0016](adr/0016-core-workspace-memory-stricter.md). Go
behaviour that is wrong and is not copied:

- The successor of an invalidated entry, the root and path of an anchor, and an id are not scanned for
  secrets, though they are stored, shown and exported.
- A reason, a successor, an anchor list, an anchor path and a search query have no limit.
- A search costs a pass over the workspace for every word of the query, repeated ones too, on the one
  database connection, with no time limit.
- A preview keeps the content of rejected entries, and what the kept previews hold has no bound in bytes.
  Any number of previews is built at once, and an expired one is held until the next preview or apply.
- After an entry it refuses, the importer looks for the next marker inside the refused body
  (`recoverAfterFailedBlock`). An agent can store an entry that the export writes with metadata the importer
  refuses (33 anchors, say) and whose body quotes a whole block: the preview offers the quoted block as a new
  entry, preselected, with `author: user` and `verified: true`.
- The name of the workspace is written into an export without a scan.
- A NUL in a query that reaches the trigram index is an FTS5 error.
- An entry id of another workspace passes an import preview and fails the apply as a taken label, because
  the id is the key of the whole table.
- A file with many metadata fences that never end is read in quadratic time.
- A keyword, or a text of an anchor, that holds a line break and starts with a space or a line feed is
  exported as a block the importer refuses, or reads as another text (`"  a\n# x"` comes back as `"a"`).

**The agent's memory tools** are served by the host since FUG-657 part 2, described below.

## The session principal of `internal/app` and `internal/hostapi` to `core/crates/hostd` (FUG-657, part 1)

`fugue.sessiontools.v1.SessionToolService` `Attach`, `ListTools`, `CallTool` and `GetInstructions`; the session
token of a start and of a resume; and the `session_token`, `bridge_binary` and `bridge_socket` of the start.
The tools served are those of part 2, below, and none is pre-approved. `AcquireHeavySlot` came with FUG-669, described
after part 2.

| | |
| --- | --- |
| Original | `internal/app/session_tokens.go`, the attach, list, instructions and call gates of `session_tools.go`, the token part of `vendor_service.go` and `vendor_sessions_start.go`, the session phase of `internal/hostapi/server.go` and `session_handler.go` |
| Where | `core/crates/hostd/src/services/sessiontools`, the session phase in `state.rs`, the peer check in `services/vendor/owners.rs`, a close during a resume in `services/vendor/closing.rs`, the end of a connection in `core/crates/rpc` |
| Stored format | None: only the SHA-256 of a live token is held, in memory |
| Tests | The unit tests of `services/sessiontools` and `services/vendor/owners.rs`, `tests/vendor/session_tools.rs`, `tests/vendor/session_end.rs`, `tests/served/session_tools.rs` and `tests/served/principal.rs` (every routed RPC refuses a session). `tests/black_box` runs the real `fugue-mcp-bridge` and the scripted vendor against `fugue-hostd` |

Differences from the Go host:

- `Attach` also checks who asks. The peer's process id has to belong to the tree of the very session the token names,
  the one being spawned included. An unknown process id, a tree that cannot be read, another session's tree and the
  tree an ended session left are refused, in the words of a wrong token. The Go host takes the token alone, from any
  process of the user. The process id is the one the kernel gave when the connection was accepted.
- A token belongs to one run of a session, and nothing brings it back. There is no pending state and no commit as
  in the Go host: the token works from its mint, and a start that succeeds passes it on to the running session.
  Until that install only the listing and the preamble answer: `CallTool` is refused (`failed_precondition`) for a
  run that is not the installed, live one of its session. Every tool goes behind `SessionTools::tool_caller`.
- A token ends before the host begins to stop its vendor (a close, a delivery past its limit, a failed actor, a
  vendor that exited by itself), when its start fails, and when the host stops, after which none works.
- A close that comes while a resume is under way, from the request for it (by itself or for a message) until its
  session runs, is honoured, with and without the bridge: a vendor not started yet is not started, a started one is
  stopped, the session stays closed and the resume is refused. A message counts from before its delivery claim is
  read.
- A resume that was refused and left its stop unproved changes no row, so the subscribers of `vendor-sessions` are
  told by a live event the Go host does not have, `vendor_session.resume_changed` (`session_id`, `resumable`,
  `resume_block`). It is not journaled and never enters catch-up; the list carries the same values.
- The connections a token attached are closed when it ends; an answer being written has one second. One run holds at
  most 8 of them, and a further `Attach` is refused. The Go host does neither.
- A locked vault refuses all four calls. The Go host does not ask the vault here. The token is kept: an unlock makes
  it work again.
- The bridge is the program `fugue-mcp-bridge` beside the running host, by absolute path and never through `PATH`;
  the Go host names itself. Without it a session starts with no token and no Fugue tools, and the host warns once, at
  its start. Whatever packages `fugue-hostd` has to put the bridge beside it.
- The token is 64 hexadecimal characters; the Go host's is 43 of base64. Neither is read by anyone but its host.

Limits:

- What the vendor writes is not searched for the token, as in the Go host: a tool that prints its environment puts it
  into the transcript. It then opens nothing to a process outside the session's tree, and nothing once the session ended.
- The host wipes its own copy of a token, not the bytes of the request that carried it, nor the environment of the
  vendor process. The copy of that environment the host made for the spawn is dropped once the process runs, not wiped.
- A bridge that left its session's tree, as described for `( setsid ... & )` above, is refused. The mark of FUG-655 does
  not make it a member.
- The cap is for each run. Many running sessions together are bounded only by the host's cap on connections.
- While a vendor's own start fails, the adapter stops it before the host hears of the failure: the token works until
  then, for the listing and the preamble alone.
- A resume refused that way whose vendor cannot be confirmed stopped is remembered in memory alone: the close left the
  row with a proved stop, which never turns `unknown` again. While the host runs, no further resume starts (with only
  the leader confirmed gone, the user's Resume goes on, with the warning). **A restart of the host forgets it**: the
  session resumes, and that process is no longer refused as a client. So the refusal asks the user to make sure the
  process has ended before the restart.

## The memory tools of a session to `core/crates/hostd` (FUG-657, part 2)

`ListTools` answers `fugue_memory_get`, `fugue_memory_overview`, `fugue_memory_search` and `fugue_memory_write`,
whatever the approval mode; `CallTool` runs them over `fugue_memory::AgentTools`; `GetInstructions` answers the
preamble and the overview of the session's workspace within 10 KiB, unverified text inside its nonce envelope.
The workspace, the role and the approval mode come from the session's stored record, never from an argument. A call
goes behind `SessionTools::tool_caller`, asked again right before the tool runs. No failure is answered without
words. The bridge asks for the instructions while the vendor still starts, before the record exists: then the
workspace the token was minted for stands in, as in the Go host. The Rust `fugue-mcp-bridge` marks the three reads
`readOnlyHint` and the write `destructiveHint`, by name: the protocol of the host carries no annotations.

A write is decided by `fugue_interaction::decide`: `plan` refuses it, `ask` (and a mode that is empty or unknown)
asks, `auto` and `full` run it.

**Today no real session of `fugue-hostd` opens the card.** Nothing in production sets the `approval_mode` of a
session, so each has the default `auto` (in the Go host too, team tasks apart, which are not ported). For `ask` or
`plan` to reach a session, the workspace's `policy.approval_mode` would have to be applied to the session at its
start; neither host does that. It is left as it is, to be decided.

Asking opens one native confirm card, which only a client can answer. The approval is a one-use receipt bound to
the digest of the arguments. After the card the record, the mode and the protected values are looked at again. On
the database thread, in the transaction of the write and right before its commit, the token, the run, the vault and
the mode are asked once more (`Memory::committing_with`), and the store writes only over the revision the card
showed. After a card it also asks that the revision of the workspace's policy is the one the card was shown under,
so a change of a policy key after "Allow once" stops the write; a change of another setting, such as the name, does
not. A committed write is answered with success in words of the host alone, whatever happens after it.

A write that is allowed and then refused after all (the policy, the mode, the vault or the entry changed meanwhile)
leaves a card that closed as allowed. **The host adds no notice of its own**: the user learns that nothing was
written from the call's tool row in the transcript, which the vendor's result marks as failed and which holds the
words of the refusal.

**What a session reads.** `get`, `overview`, `search` and the instructions mask each field as it is read, before
anything cuts or escapes it (`Memory::masking_with`), and the finished text is masked once more. A search masks
every entry it looks at first and runs in a database of its own, filled with the masked entries of the session's
workspace alone (`search/corpus.rs`). What it finds, how many, in which order and whether approximately say nothing
of a protected value, **and nothing of another workspace**. The host's own index, which the app searches, takes
the weight of a word from the entries of every workspace: a session that reads the order there learns, one write and
one search at a time, which words the others hold, without any card. The Go host answers a session from that index,
so it has this defect and its order can differ. An entry is not found by a label that holds a protected value, and
looking it up takes what any lookup takes. Whether a label is protected is asked before the lookup and again after
it, not tied to a generation of the protected values: the memory crate is handed the mask alone, and the masker's
generation also moves when the same values are read again. The overview masks its entries before it fits them into
its budget, so which of them fit does not tell how long a protected value is. A read whose vault locked on the way is
not released. **The Go host shows
the stored text**: its tools mask none of these answers, so a session reads a protected value an entry holds.

Filling such an index takes long, so it is kept, and a search brings it up to date where entries changed, were added
or left (`search/shelf.rs`): in one transaction, the stale rows out and the new ones in. FTS5 keeps its statistics
through that, so an updated index ranks exactly as a new one does (tested). It is made anew when more than half of
what it holds is stale, or as much was taken out of it as it is to hold. Every search still reads and masks all
entries of the workspace. One search of a workspace runs at a time, so one fills its index; another waits for it
within the time of a search. An index is not kept after a failure other than that time, nor by a search that was let
in before a lock.

Kept are at most four indexes, of 80 MiB of database pages together, the last used one staying whatever its size;
all go when the vault locks, and one not used for 10 minutes goes too. An index of 2,000 entries of 1 KiB takes
14 MB of real memory, about what its pages are, so the four stay under 100 MiB; a workspace of 2,000 entries of
8 KiB takes the limit by itself. Filling is bounded by the time of a search
(2 s): a workspace too large for that answers `deadline_exceeded` until later searches have filled the rest. Of the
entries no longer valid, a session's search looks at the 1,000 last written of the kind asked for (the Go host and
the app: all) and says so in its answer when there are more; they are read 200 at a time so that the database thread
stays free. The rows of a workspace are sorted outside SQLite, which writes a large sort to a temporary file.

| | |
| --- | --- |
| Original | `internal/app/{session_tools,memory_tools,memory_envelope}.go` |
| Where | `core/crates/hostd/src/services/sessiontools/{memory,confirm,shown,run}.rs`, `services/interaction/native.rs`, `core/crates/memory/src/{guarded,refusals,masked}.rs` and `search/{session,corpus,shelf}.rs` |
| Tests | `tests/vendor/session_{memory,confirm,checks,limits,reads}.rs`, the memory crate's `tests/masked.rs` and `tests/black_box` (the real bridge) |

**What a grant for the session covers**: every memory write (add, update and invalidate, any content, of verified
entries too) of this run of the session in its workspace, until the run ends, the vault locks, the host stops or a
policy key of the workspace changes. The revision of the policy is part of the grant, asked at its lookup and again
at the commit: "Allow for this session" on a card that was put up as the policy changed grants nothing under the new
one. A resumed session asks again. It covers no read (none asks) and no other tool. The card says so; "Allow once"
is its primary button.

**How a wait ends**, always with the card closed and nothing written:

| End | What the call answers |
| --- | --- |
| The request is dropped, or its connection closes | nothing |
| The token ends (session closed, vendor exited, run stopped, host stopping) | `permission_denied` |
| The vault locks | `failed_precondition` |
| The user denies | the result `the user did not allow this call`, with the user's words if they gave any (masked, at most 1 KiB) |
| The host stops its approvals, or a policy key of the workspace changes | the result `the approval was withdrawn before the user answered` |
| 30 minutes pass | the result `the approval expired before the user answered` |

A change of the configuration that touches no policy key leaves the card, and its answer holds.

A session has at most one card of Fugue's open (the host: 64 requests); a second write that asks is refused with
`failed_precondition`, as in the Go host.

**Limits of a run**: two calls (the instructions count as one) work at once and 16 more wait; the next is refused with
`unavailable`. A place is held until the database job ends, also when its caller has gone; a call that waits for its
card holds none, and one the user allowed waits for a place without counting against the 16. After three denials in a
row no memory write is asked about or run until the user's next message.

**The protected values.** A write holding a value the vault protects is refused, in every mode, before any card and
again after it. The store's own checks (arguments, label, limits, entry and revision) come first, except that a
label which is taken and holds one is answered as the protected value it is. Each such refusal
counts as a write against the hourly limit of the session, three close the memory writes of the run, and the closing
is logged without values. The check is the masking of every text of the arguments, and of each once more without its
invisible characters. **It does not catch** a value split over several fields or writes, written in another case,
encoded (base64, hex and the like), or changed in any other way.

Differences from the Go host:

- The card shows the whole write as JSON in its `detail`; for an update also what it removes and what the entry
  becomes (unverified, valid), for an invalidation too (unverified, invalid or superseded), and for an update or
  invalidation the entry it changes (`current`: kind, label, summary, body, keywords, anchors, verified, validity,
  masked). The Go host's card shows none of it: only "Write workspace memory entry". `fugue-interaction` therefore
  accepts a `detail` on a native confirm, which the Go owner refuses. Arguments the store ignores for the operation
  are left out of it.
- The description of `fugue_memory_write` also says that an update replaces the whole entry (it does in both hosts).
- The label of the session grant is "Add, change and invalidate workspace memory entries in this session, verified
  ones included"; Go's is "Write workspace memory entries in this session".
- A write the store would refuse is refused before any card; the Go host asks first and fails afterwards.
- A card expires after 30 minutes and ends when a policy key of the workspace changes; the Go host's waits for ever
  and stays. A write allowed on a card is refused when the policy changed since the card was shown.
- Reads mask every field and search the masked text, as above. The weights of a search's words come from the session's
  workspace alone, so its order can differ from the Go host's, whose index weighs over every workspace and so tells a
  session what the others hold.
- A grant belongs to one run of a session; the Go host's to the session.
- The arguments of a call are at most 32 KiB (so that a card always shows all of them), and have to be a JSON object.
  The Go host takes any message up to 512 KiB.
- The refusal of protected values, and every limit of a run above.
- A locked vault refuses the calls, also after a wait (part 1).

Left of the Go host's session tools: 26 tools, namely `fugue_ui_list_screens`,
`fugue_ui_open`, `fugue_ui_prefill`, `fugue_db_connections`, `fugue_db_schema`, `fugue_db_query`,
`fugue_db_explain`, `fugue_db_execute`, `fugue_team_propose`, `fugue_team_amend`, `fugue_team_note`,
`fugue_team_brief`, `fugue_team_read`, `fugue_task_start`, `fugue_task_send`, `fugue_task_cancel`,
`fugue_task_status`, `fugue_task_result`, `fugue_task_done`, `fugue_task_ask`, `fugue_task_answer`,
`fugue_task_retry`, `fugue_task_followup`, `fugue_task_accept`, `fugue_task_reject` and `fugue_task_recover`.

## The heavy-command slots of `internal/app` to `core/crates/hostd` (FUG-669)

`AcquireHeavySlot` of `fugue.host.v1.HostService` and of `fugue.sessiontools.v1.SessionToolService`, which
`fugue exclusive` calls from a terminal and from inside a session. Both wait for the same slots.

| | |
| --- | --- |
| Original | `heavySemaphore` in `internal/app/scheduler.go`, `internal/hostapi/heavy.go` and the two handlers that call it |
| Where | `core/crates/hostd/src/services/heavy.rs`, the session's call in `services/sessiontools/heavy.rs` |
| Stored format | None |
| Tests | `tests/heavy.rs`, `tests/vendor/session_heavy.rs`. The heavy slots have no shipped client today: `fugue exclusive` is not ported |

As in the Go host: `host.heavy_commands` slots, else one per four processors. A slot is taken back after
`host.heavy_slot_max_hold_seconds` (an hour; 0 for no limit). Both are read at every grant, and a new caller has the
first waiter read them again, so that a raised number of slots reaches those who wait. A slot goes back when its
stream ends: the client leaves, the host stops, and for a session also when its token is revoked, which a close of the
session does first. A session waits and holds without any of the places its tool calls run in.

Differences from the Go host:

- The hold limit is enforced. The Go host is configured with it and never starts its timer: it makes the semaphore
  while its task starter is still unset.
- Unset, the number of slots follows a cgroup CPU quota (`available_parallelism`); Go's `NumCPU` does not, so a host
  under a quota has fewer slots than the Go host there.
- A run of a session may hold 16 attached connections (8 before): one per heavy command and as many for its bridges.
- Waiters are served in the order they came; the Go host wakes all and any of them takes the slot.
- A run of a session may have 8 heavy commands waiting or holding at once; the Go host has no bound, so a session could
  queue up before the user without end.
- A session's wait asks for the vault again when its turn comes: one locked meanwhile gets no slot, as for every call
  of a session. The Go host asks at the start of the call only.
- A slot is given back at its limit whether or not the client reads its stream.

Neither host counts a session's waiting or holding call as a client, so neither keeps an idle host running; a
terminal's `fugue exclusive` is a client on both.

## `internal/workitems` to `core/crates/workitems` (FUG-628, part 1)

The originals are the store and the rules of `internal/workitems`: types, keys and key detection, branch
names, errors, sealing, the change journal, the store and the reading of a tracker's tool output.
`fugue-workitems` uses the Go host's tables with no schema change and seals under the same record types,
record ids and key id `v1`: each host reads what the other wrote. The calls authorize nothing, as in Go.

The vectors were recorded from `internal/workitems`: `testdata/go_text.json` (what it made of names,
hosts, addresses, texts and tool outputs) and `testdata/go_store.json` (a run of calls with every answer,
the rows with their plaintext, and the reads unlocked and locked). The Rust tests make the same calls and
read Go's rows. What the Rust store writes is recorded in `testdata/rust_store.json`, which
`UPDATE_RUST_VECTORS=1` rewrites.

Stricter than the Go host, or different (ADR 0017). Each follows from the text being untrusted, a caller
that goes away, or a lock under way:

- A write of sealed content, and an answer that carries it, happen only while the vault has not been locked
  since the call began. Go can commit after a lock that fell between sealing and the commit.
- The roots are checked with no transaction open, and the revision is checked again in the writing one. Go
  holds its mutex over the check; here the check must not hold the database thread.
- Identifiers and texts that Go takes at any length are bounded: a workspace, item or step id to 256 bytes,
  a link target to 8 KiB, 256 roots of 512 bytes, a Jira site to 253 bytes and a list cursor to 768.
- A snapshot holds a title of 4 KiB, a status name of 256 bytes, an assignee of 1 KiB and 32 extra fields
  of 4 KiB with names of 256 bytes. `upsert_snapshot` refuses one past a bound. The parser refuses an
  issue whose title or status name is past it and leaves out an assignee or field that is.
- The parser reads at most 1 MiB and 128 levels of nesting. It matches field names exactly, where Go also
  matches another case, and refuses half a surrogate pair, which Go replaces.
- Of two Jira fields with one display name the one with the larger id is read; Go picks either.
- One text gives at most 1024 detected keys.
- `read_git_branch`, which is in `fugue-workspace` (`checkout.rs`) since FUG-621, opens `HEAD` and a `.git`
  file only as small regular files, without following a link and without blocking. A repository that is there
  but cannot be read, a `.git` link that leads nowhere among them, gives no branch; Go goes on to the
  repository around it and reports that one's branch. A name over 255 bytes, one that starts with a dot and
  one with a control, format or line separator character (a joiner apart) are dropped too; Go gives them.
- A browse address whose host is not UTF-8 after decoding is refused.
- A step id named twice, or one of another item, is `invalid_argument`; Go fails with `internal`.
- An empty note clears the note: the column is stored empty, which both hosts read as an empty note. Go
  refuses the write, because the vault seals no empty record.
- A stored enum word this build does not know fails the read; Go passes it on.

Go behaviour that is wrong and is not copied: the empty note, the two step id cases, the field chosen by
map order, the unbounded input above, a `HEAD` that is a pipe (the call never returns) and the outer
repository's branch.

Not in this crate: the pull request types, their reader and the `gh` runner, which the host has (part 3). Not
ported: `ValidateLocalKey` and `ValidateItemKey`, which only team code calls; `SetBoardKeyPrefix`,
which nothing calls; the unpaged `ListWorkItems`.

### The host of the work items (part 2)

`fugue.workitems.v1.WorkItemService` and the durable `workitems` topic.

| | |
| --- | --- |
| Original | `internal/app/workitems_{service,link,roots,plans,topic}.go` and `internal/hostapi/workitems_{handler,proto}.go` |
| Where | `core/crates/hostd/src/services/workitems`, with `services/workspace/items.rs` and `services/transcript/plan.rs` for what it reads of the two other services |
| Vector tests | `core/crates/hostd/src/tests/served/workitems_*.rs` |

Every client of this machine (app, app in the background, TUI, CLI) may call, as the local principals of the Go host do.

Served: `ListWorkItems`, `GetWorkItem`, `CreateLocalWorkItem`, `LinkWorkItem` (by id, local or Jira key, or browse URL),
`DismissLink`, `SetWorkItemRoots`, `UpdateSteps`, `UpdateNote`, `SetLocalStatus`, `ArchiveWorkItem`, `RestoreWorkItem`.
`GetWorkItem` shows the latest plan of each linked session from the stored transcript.

Not served: team links and proposals, and the calls of the task services. What fills an item from outside is part 3.

Differences from the Go host:

- A creation that started runs to its end when its caller goes away, so that a retry is answered with its item. In the Go
  host the request's cancellation can end it.
- `GetWorkItem` puts its plans under one state of the vault and one set of masked values: when either changes while
  they are read, the item and the plans are read again, three times at most, and then the answer carries no plan.
  The Go host masks each plan with what it has at that moment.
- A subscriber of the `workitems` topic that comes back with cursor 0 after the journal lost its first changes is sent
  the snapshot. Go catches it up without them.
- A root list past the store's bounds (256 names of 512 bytes, part 1) is refused before anything is added to the
  workspace.

Go behaviour that is wrong and is kept: `LinkWorkItem` makes the Jira item before it checks the link's target, so a refused
target leaves the item; `SetWorkItemRoots` leaves the roots it added to the workspace when a later step fails.

### Pull requests and the session observer (part 3)

`RefreshWorkItems`, the pull requests of `ListWorkItems` and `GetWorkItem`, and what the host links by itself.

| | |
| --- | --- |
| Original | `internal/workitems/{pr_types,pr_reader,gh_runner}.go`, `internal/app/workitems_{pr,pr_match,observer}.go` |
| Where | `core/crates/hostd/src/services/workitems`: `gh`, `pr`, `refresh`, `matching`, `observer`, `link_rules`, `shown`. The transcript service tells `observer` of each committed item |
| Vector tests | `core/crates/hostd/src/services/workitems/{tests,pr}` |

No source needs a Jira credential: a snapshot comes only from a session's tool result, and pull requests use the
login of `gh` itself. Nothing in either host produces the `oauth` source.

`gh` is the one on the host's `PATH` when it starts, as an absolute path. It gets `GHEnvAllowlist` of the host's
environment, `PATH` without its relative entries, `HOME`, `GH_CONFIG_DIR` and `XDG_CONFIG_HOME` only when they are
absolute, and settings that turn off prompts, pager, colour, update checks and telemetry, with `LC_ALL=C`. It runs
one at a time, in the root's directory, with at most 1 MiB of output, in a process group that is killed with it.
Nothing it prints is logged or answered. As in Go, nothing runs on a timer: an item is read at most once a minute,
the sign-in asked once in five and a linked branch once in ten, and the journal hears only of a change. Signing out
of `gh`, or in again, is a change of every item that shows a request. News the journal could not take is told at the
item's next refresh.

**What a session can cause** through the observer. All it says is untrusted: a tool result can be made up, by an
MCP server a repository brings under a configured tool name among others.

- From its prompts and the branch of its root at a prompt: links from itself to items (`linked`), links of items to
  that branch, and Jira items of known projects on the one configured site, or of browse addresses on configured
  sites.
- From what the agent writes, its commands and other tools' output: `suggested` links to items that exist. No item.
- From a configured tracker tool that `succeeded`: the key its input names is linked (`mcp_read`), made if need be,
  and the snapshot of that key (title, status, its group, assignee, fields) is replaced, which every workspace that
  shows the item reads.
- At most 64 items are linked to one session, and apart from them 16 are suggested, counting every link it has,
  dismissed and manual ones too. A Jira item is made only together with a link, so a session makes at most 64.
- It cannot write the snapshot of an item it is not linked to, undo a dismissal, make an item from a mention, link
  an item of a site its workspace does not configure by naming a key, or act while the vault is locked.

An item the host makes by itself is written in one transaction with its links, which is committed only if the vault
has not been locked since the reading of the text began. A snapshot is written only by a transaction that finds the
session still linked, under the same condition on the vault.

A pull request title or branch is written by whoever opens the request. It links the request to at most 8 items,
and one refresh makes at most 32 Jira items; later refreshes link what is left. Every item whose key, linked branch
or checked out branch a request names shows it, however many there are, unless the user dismissed that request from
the item.

Differences from the Go host, each because the text is untrusted, a resource has no bound or Go is wrong:

- The caps above; Go has none. 16 distinct keys of one text are acted on and 256 KiB of it searched.
- A key names no Jira item of a site the workspace does not configure; Go takes the only item with the key, on any
  site, so a read on one client's site can write another's item. A browse address keeps its site up to the snapshot.
- The key a tracker tool's input names must be of a known project, as a key in a text is.
- A tracker tool is read only when its call `succeeded`; Go also links the input of a running, failed or denied
  call and reads the output of any.
- A snapshot's fetch time is that of the tool result. Go stores the zero time: its observer sees the item before
  the store stamps it.
- A snapshot needs the key named by the tool's input; Go takes whatever key the output has when the input names
  none. It is written only to an item the session is linked to.
- A link that is there is written again only to confirm a suggestion, so its last time is not moved by a later
  mention. The frozen Electron app sorts by that time; nothing in `desktop-gpui` does.
- The observer's queue holds 2048 items and 8 MiB (Go: 256 items): a busy session hands over up to 32 items at once
  (FUG-668), and what does not fit is never looked at again. An item with no text that could hold a key is not queued, except a
  prompt. At the end of the host what waits is worked for at most the close deadline.
- A root that is missing or refused by the workspace is not read by either part.
- A request whose address is not `https://<host>/<owner>/<repo>/pull/<its number>` is left out; Go keeps it with no
  repository. Title, state, review decision and head branch are bounded and checked.
- A request the user dismissed from an item is not shown by it; Go shows it again.
- A request with a key that could not be linked (no such item yet, the refresh's budget, an error, a locked vault) is
  looked at again by the next refresh that reads its repository, also from a list or branch that is still held; Go
  remembers it as linked. One with a key that names nothing, in a workspace with no one site to make it on, is looked
  at again after 10 minutes. A request that needed nothing more is looked at again when the keys it names or the
  configured sites change.
- A caller waits 10 s for `gh`, but the `gh` goes on for up to 60 s and nothing starts beside it: `gh` may be
  refreshing its login, which an interruption can lose. A closing host gives it the close deadline before it is
  killed. Go kills it at 10 s.
- An answer over 1 MiB is asked again for 30 and then 10 requests of a repository (10 and then 3 of a branch); Go
  fails. A repository keeps to the limit that fitted, and the next larger one is tried after 10 more listings.
- One refresh starts no `gh` after 60 s, a retry for fewer requests and a call that waited for its turn included, and
  takes the repositories tried longest ago first. A repository that could not be listed is left alone for 30 s. Ids
  that name no item are told of in one log line.
- The sign-in is judged by the active accounts of `GH_HOST`, or of any host when it is not set, as
  `gh auth status --active --json=hosts` tells them, so one bad account does not read as signed out. Signed out only
  when GitHub refused every credential asked about (HTTP 401, or a refresh token it rejected) or there is none; an
  account `gh` could not check, offline or past its time, concludes nothing and what was read stays. A `gh` without
  that output is judged by how `gh auth status` ends, as in Go.
- Titles of requests, and the title, status name, assignee and fields of a snapshot, are masked for protected values
  and stripped of control and direction characters in every answer and in the topic. A request whose repository or
  address holds a protected value is not shown while the vault is unlocked (a locked host has no values to look for,
  and shows the address with no title, as Go does). The stored rows are as Go's.
- An answer made of content read before the vault was locked says `vault_locked` and holds no title, snapshot, step,
  note, plan or title of a request, also when the vault was unlocked again meanwhile. One look at the vault covers all
  items of a page.
- An `item_id` of `RefreshWorkItems` over 256 bytes is refused.
- One refresh runs at most 32 `--head` queries; a query that was skipped or failed keeps what the item showed for
  that branch, where Go drops it. An item holds at most 100 requests.
- A `gh` ended by a signal is a failure; Go reads it from `gh auth status` as signed in.

## The Rust core on macOS: open files and what else differs (FUG-659)

The Go runtime raises the soft limit of open files to the hard one when a program starts, and starts every child with the
limit the program itself was started with. macOS gives 256, so `fugue-hostd` does both (`fugue_platform::nofile`), on
Linux too, as Go does. A limit that cannot be raised is logged and not fatal.

- On macOS the soft limit goes to at most 10240 (`OPEN_MAX`). Go reads `kern.maxfilesperproc`, which takes `unsafe`.
- A child's limit can only be set between `fork` and `exec`, which takes `unsafe` as well. A host that raised its limit
  therefore starts every child (vendors, their checks, git) through itself: `fugue-hostd __fugue-child <limit> <program>
  <name> <args>` lowers the limit and becomes the program, with the same process id. Every child is made by
  `nofile::command`; `internal/arch` refuses `Command::new` anywhere else in `core/crates`, outside tests.
  - A program that cannot be executed no longer fails the spawn: the child says so on stderr, with the number of
    the error, and exits with 127 (`nofile::EXIT_NOT_STARTED`). Whoever reads an exit code takes that for a start
    that failed. A vendor command, a model listing and the start of a session return the error of a failed
    start (`Process::start_failure`, by the launcher's line, so a program's own 127 stays its answer). A login
    that only the launcher finds unable to start has begun by then: its relayed output carries the line, and it
    fails with 127. git exits with 127 for
    nothing of its own, so the snapshot takes the code alone; a check of a shadow repository then found nothing
    and the repository is kept.
  - `exec` of the standard library is `execvp`, which gives a file the kernel refuses to `/bin/sh`; on macOS
    `posix_spawnp`, a direct spawn, does the same. The launcher therefore refuses such a file first, and a name
    without a slash (`nofile::check_image`). The process host asks the same of a vendor's program before any
    spawn, and the snapshot of git: in a systemd scope `systemd-run` starts the program and would answer in its
    place, and a direct spawn on macOS would run the file. Such a start fails there, a login's call included.
    The file is read, then started: one that is replaced in between gets the system's treatment.
    - Linux: a `#!` script, its interpreters followed, or an ELF of this machine with its program headers. So a
      format that only `binfmt_misc` knows does not run as a child, an ELF of another architecture that it would
      emulate among them.
    - macOS (FUG-663, the answers of XNU tried on an Apple Silicon Mac): a Mach-O executable of 32 or 64 bit in
      either byte order; a universal binary (32 bit table, big-endian, at most 25 parts) whose parts for arm64
      and x86_64 are executables; or a `#!` script whose line ends, with a newline or a `#`, within 512 bytes
      and whose interpreter is such a binary. A script as interpreter, a line without an end, a library, an
      object file and the 64 bit universal table are refused, as the kernel refuses them. Stricter than the
      kernel only for a universal binary with a broken part that it would not pick.
  - Linux runs `/proc/self/exe`. macOS has no name for the running image, so it runs the file the host was started from:
    after an update that is the new one, and once the file is gone children start directly, under the raised limit.
- `crates/workspace` opens the directories above a root only to pass through them: `O_PATH` on Linux, `O_SEARCH` on macOS,
  so a root below a directory that can be searched and not listed works on both.
- A file system that folds case (macOS by default) makes `.GIT` the same directory as `.git`: git lists nothing in it, so
  a snapshot's count of names git refuses is one lower there. The test asks the file system and expects that count.
  The walk for nested repositories asks it too: there a `.GIT` is a repository's `.git`, elsewhere it is a
  directory that git reads like any other, and so does the walk.

## Starting, stopping and backing out of the host: `cmd/fugue` to `core/crates/hostd` (FUG-629)

The originals are `cmd/fugue` (`main.go`, `serve.go`, `detach_unix.go`), the leases and the idle grace of
`internal/app/host.go`, and the lock of `internal/storage`. The command line, the idle stop, the session of its own, one host per data directory and the copy of
the Go data before the first write are tested in `core/crates/hostd/tests/black_box`.

- `serve` and `serve --app-idle-grace` are the command lines of the Go host; anything else exits 2 with the
  usage. `restore-backup [<name>]` and `--version` are `fugue-hostd`'s own.
- A held data directory exits 8 and a newer schema 9, the codes the desktop reads. A Go host started while
  `fugue-hostd` serves leaves earlier, with 1, because it takes the socket before the lock. Started at the same
  moment, `fugue-hostd` may hold the lock while the Go host holds the socket, so it tries the socket again for
  about a second and serves. The Go host removes the socket path once more after it closed the socket, so
  `fugue-hostd` takes the socket as won only once the process that held it is gone. A Go host that had closed
  its socket already may still remove the path after `fugue-hostd` bound it at its first try, so right before
  `host.json` is written `fugue-hostd` looks whether the path is still its own file, and binds again when not.
- The default data directory is the Go host's and the desktop's, Go's `os.UserConfigDir` with `Fugue` below:
  on macOS under `HOME` whatever `XDG_CONFIG_HOME` says. `SYNX_FUGUE_DATA_DIR` set and empty is refused, as by
  both. A value of it, of `HOME` or of `XDG_CONFIG_HOME` that is not UTF-8 is refused where the host reads it
  and is not taken as unset; the Go host takes such a path as it is.
- `host.json` is removed as the drain starts, before the socket, as by the Go host: a client that finds neither
  takes the host as stopped on purpose. The data directory lock is held until the process is gone.
- The log goes to stderr, as the Go host's does; the line format differs. A line, or the rest of one, that stderr does
  not take at once is dropped, so that neither a request nor an exit waits for a reader.
- Before the first write to a database another host wrote last, `fugue-storage` copies it and the accepted
  workspace configurations to `<data>/backups`, checks the copy and refuses to start without it. The Go host
  has nothing like it. It says so on stderr before and after, needs room for the copy, and the desktop waits up
  to ten minutes for a Rust host that still runs.
- `restore-backup` keeps the database it replaces and never removes a kept one. The old database keeps the name
  `fugue.db` until the copy takes it in one rename, so a killed restore leaves neither host without a database.
  Only `fugue-hostd` undoes or finishes such a restore: killed right after the rename, a Go host finds the copy
  beside the newer accepted configurations until `restore-backup <name>` is run again. One into a directory without
  a database that was killed before that rename is not taken up again, and the next start says so in one line. A start that
  cannot read the database or the copy to tell whether such a restore still has to put configurations back fails
  and keeps the record; `restore-backup` gives it up and restores. A file SQLite cannot read
  is replaced when no journal or log with something in it lies beside it. A restore is refused while another program reads or
  writes the database. Both hosts apply the same migrations, so the Go host also opens what `fugue-hostd`
  wrote without a restore. A schema change of one of them ends that.
- Both hosts take turn snapshots in the same shadow repositories under `<data>/snapshots`
  (`core/crates/hostd/tests/black_box/snapshots.rs`: the snapshots across a restore). The copy before the first write and `restore-backup` leave them alone: nothing the
  database holds points into them. After a switch back the Go host finds them as `fugue-hostd` left them and
  works in them as they are, except that the clean-up of `fugue-hostd` (the Go host has none) may have run:
  it drops the refs of turns other than its own process's, packs, and removes a repository unused for 30 days or
  whose project is gone, which the Go host makes anew on the next turn there. Neither host reads a turn's
  snapshots from before its own start.
- The idle stop of `fugue-hostd` waits, after the grace and for at most five minutes more, for the end snapshot
  of a turn that is over and for a clean-up of the snapshots that is under way: a stop would cut either. A
  client that joins meanwhile keeps the host; a connection a session attached (the bridge) is no client. A signal
  or `Shutdown` does not wait, and a turn that is still running when the host stops gets no end snapshot, as
  before (ADR 0014).
- A forced exit (a second stop signal, or a stop past its deadline) closes nothing, so `fugue-hostd` first asks
  the git commands of its snapshots, which have process groups of their own, to end. It sends `SIGTERM`, on which
  git removes its lock files, and after one second kills what is still there: a git that ran on would remove, by
  name, the lock file the next host's git had taken. What a command leaves in its group is killed with it, also
  once the command itself ended. After `SIGKILL` or a crash of the host they run to their end.
- After `kill -9` of the host the next one reaps what the stored sessions left (the vendor session part, above).
  On Linux, for a session that ran in a user scope, this was tried live: the session heals and takes a send.
- The desktop starts `fugue-hostd` by default since FUG-694; `SYNX_FUGUE_HOST_IMPL=go` starts the Go host
  ([desktop-gpui/README.md](../desktop-gpui/README.md)).

What the desktop finds missing on `fugue-hostd` once it has started it:

- New sessions run on the machine's own login of Claude, as on the Go host; a stored session of an extra account goes
  on on that account (Accounts, above). A session of any other vendor answers `vendor.unsupported`.
- `QueuePrompt` answers `vendor.unsupported`; the client only asks for it for a vendor that cannot steer.

## `internal/database/classify` to `core/crates/sqlclassify` (FUG-672, part 1)

`fugue-sqlclassify` is the statement classifier, the agent path's name denylist and the redaction the query
history uses. It has no crate dependency of the workspace. The Go package stays the reference:
`core/crates/sqlclassify/testdata/parity.json`, recorded from `internal/database/classify`, holds what
Go says about every string of the classifier and agent policy tests, one text for every entry of the
denylist, the shared split table and seeded random lines. The Rust tests must read each the same in
both dialects (offsets, kind, verb, warning, session scope, denied name, redacted text) or stricter: a
different kind or name only for the texts listed in the parity test (and MySQL texts with a `[`), and a
redaction that keeps no piece the Go one hides.

Stricter than the Go host, or different:

- A text with a NUL byte has no proven statement: every one is `unknown`. Go flags a NUL in MySQL comments
  and outside quotes only, so `SELECT 1; -- <NUL> ...` reads as one read statement there.
- The redaction also withholds a statement the tokenizer cannot prove (an open quote or comment, an
  executable comment) when its text holds `password=`, a URL with credentials or a scanner hit, not only when
  it mentions `PASSWORD` or `IDENTIFIED`, and any executable comment with a quote. Go keeps such a statement,
  and its literals, as typed. When some statement is unproven and any way of reading the text finds a password
  or a literal to hide, the whole text is withheld.
- A statement in which a password word stands anywhere (a name, a literal, a dollar body or a comment) loses
  every literal in the history, which Go hides only where it recognises the value. It is withheld whole when a
  word stands inside a literal, or where a bare word, a quoted name or a number may be the password itself.
- Every comment is replaced in the history: what one says cannot be judged. Go keeps them.
- No more than 1000 statements of a text are read one by one, the most a run takes: what follows is one
  statement of which nothing is proven, the denylist answers `UNSCANNED` for the text and the history
  withholds it.
- The input is a `&str`; invalid UTF-8 cannot be given.
- The denylist reads a text in every way the server could be set to read its quotes, and a name one of them
  sees is enough. Go takes the default only: under `ANSI_QUOTES` it takes `"load_file"(...)` and
  `"mysql"."user"` for strings.
- Two readings must agree on where every word, string and quoted name begins and ends, else nothing is
  proven. Go compares words and parentheses.
- PostgreSQL: a string that follows an `E'...'` string after a line break keeps its backslash escapes. Go
  reads it as a plain string, which hides what comes after it. Go's reading is kept beside it: a name it sees is
  denied, and where the two differ nothing is proven.
- PostgreSQL: the parenthesis of a call is looked for behind a `UESCAPE` clause, whose literal may also be
  `E'!'` or dollar-quoted; a name whose escape character cannot be told is denied.
- MySQL: `\N` is NULL and ends there, as MariaDB and MySQL 5.7 read it. Go reads `\NINTO` as one word, so
  `SELECT \NINTO OUTFILE '...'` is a read there; here both readings are kept, so it is `unknown`.
- `EXPLAIN` of anything with `INTO`, a locking clause or a changing word is a write, in parentheses too.
  Go reads `EXPLAIN ANALYZE (SELECT ... FOR UPDATE)` and `EXPLAIN FORMAT=JSON INTO @v DELETE ...` as reads.
- MySQL: a `[` outside quotes proves nothing, since `sql_mode=MSSQL` quotes names with it.
- MySQL: a name whose characters that are not ASCII could stand for those of a denied one, with one ASCII
  letter of it at its place, is denied, since a server may match function names by collation (`ſléép`).
- PostgreSQL: `information_schema.user_mapping_options` is denied as `pg_user_mappings` is, and `SHOW U&"..."`
  of a secret setting as `SHOW` of it.

## `internal/database` to `core/crates/database` and `internal/environments` to `core/crates/environments` (FUG-672, part 1)

`fugue-database` is the connection records and their rules, the passwords by save mode, the reading of
connection URLs and the query history; `fugue-environments` is the environment tags and their policy
revisions. `fugue-hostd` serves `ListConnections`, `GetConnection`, `SaveConnection`, `DeleteConnection`,
`DuplicateConnection`, `ParseConnectionURL`, `ProvidePassword`, `ListHistory` and `ClearHistory` to the app
client, and applies the history retention at its start, at each unlock and once a day. Rows, record types,
sealed bodies and the names of new secrets are the Go host's: the Rust tests read the rows that Go sealed
and hold what Go made of each URL and draft, both as recorded in `core/crates/database/testdata`.

Not there yet:

- The other methods of the service answer `unimplemented` (schema, sessions, queries, export, agent
  tools). `TestConnection` and `ListDatabases` are served for PostgreSQL and MySQL/MariaDB (direct
  and through an SSH tunnel). Extra pools for other databases and the 30 s name cache (DB-22) are
  not yet implemented.
- `Database::record` writes a history entry; nothing calls it until queries run here.
- `Database::config_users` names the connections that use a configuration; the SSH service reads the rows
  itself.

Part 2a (`TestConnection` for PostgreSQL, direct and SSH-tunnelled):

- Our own PostgreSQL v3 connection loop (`core/crates/database/src/pg/`) over `postgres-protocol` 0.6.13:
  no `tokio-postgres` or `sqlx`. Only `SSLRequest`, TLS upgrade, `StartupMessage` (protocol 3.0, fixed
  `user`, optional `database`, `application_name=fugue`, `client_encoding=UTF8`; ignores `PG*` env vars),
  `SCRAM-SHA-256-PLUS` (RFC 5929 `tls-server-end-point` when offered over TLS) / `SCRAM-SHA-256` / `MD5`
  authentication, simple queries (`SELECT 1`, `SHOW server_version`), `ErrorResponse`, and `Terminate`.
- Cleartext, GSS, SSPI, Kerberos, SCM and unknown auth requests are refused without sending password bytes.
  With a password, `AuthenticationOk` without an exchange is refused; without a password, only
  `AuthenticationOk` is accepted. SCRAM's server signature is verified before success. `ReadyForQuery` is
  accepted only after `AuthenticationOk`, with or without a password.
- `postgres-protocol` refuses SCRAM iteration counts above 100,000 (the Go host's pgx has no cap) and
  keeps an internal copy of the password that is not zeroized.
- Every backend message length is bounded to 1 MiB before body allocation.
- `SSLRequest` never falls back to plaintext when SSL is not disabled; any bytes buffered after the
  server's `S` before the TLS handshake end the connection immediately with `database.tls_failed`.
- Unlike Go (which probes TCP first and dials again inside pgx), `TestConnection` opens a single TCP
  connection (direct or to the SSH forward's loopback port), reuses it for SSL/startup/queries, and emits
  `SSL OK` separately (including when SSL is disabled).
- TLS (`core/crates/database/src/tls/`) uses `rustls` with `aws-lc-rs`, TLS 1.2 minimum, and
  `WebPkiServerVerifier` over either the CA file or the system trust store loaded fresh per test on a
  blocking thread (`rustls-native-certs`, no trust-store cache). If no system root certificate loads,
  verification fails closed with `database.tls_failed`; partial load errors with at least one loaded
  certificate continue. `require` without a CA file skips chain/name checks while still verifying TLS
  handshake signatures; `require` with a CA file behaves like `verify-ca`; `verify-ca` accepts only
  `NotValidForName` and `NotValidForNameContext` from `WebPkiServerVerifier`; `verify-full` checks chain
  and the real database host name even through an SSH tunnel (never `127.0.0.1`).
- TLS differences from Go / libpq:
  - No revocation check (CRL/OCSP).
  - No AIA fetching of intermediate certificates.
  - `SSL_CERT_FILE` / `SSL_CERT_DIR` replace the system trust store (via `rustls-native-certs`).
  - Observed `rustls-webpki` 0.103.17 edge cases (tested in `certs.rs`): a leaf with no SAN (CN only) is
    refused under `verify-full` and accepted under `verify-ca`; an IP host with a DNS-only SAN (no IP SAN)
    is refused under `verify-full`; a self-signed leaf with matching IP SAN loaded as the CA file
    (`openssl req -x509` style) is accepted under `verify-full`.
  - Password-protected client private keys (`core/crates/database/src/tls/key.rs`, FUG-731) accept
    encrypted PKCS#8 (`ENCRYPTED PRIVATE KEY`), legacy `Proc-Type: 4,ENCRYPTED` PEM (AES-128/192/256-CBC
    for RSA and EC keys; other ciphers such as DES/3DES are refused with `database.file_invalid`), and
    OpenSSH private keys. Preceding non-private-key PEM blocks (such as `EC PARAMETERS` or `CERTIFICATE`)
    are skipped, and the first supported private key block wins. Decryption runs on a blocking thread via
    `russh` (PKCS#8 and OpenSSH) and `aws-lc-rs` with `md-5` (`zeroize`) `EVP_BytesToKey` (legacy PEM);
    decrypted key DER stays in `Zeroizing` storage until dropped, certificate/key matching is verified
    via `CertifiedKey::keys_match`, and errors use fixed messages with `database.file_invalid` (never
    key or password bytes). Encrypted PKCS#8 using PBKDF2-HMAC-SHA1 (such as macOS
    `/usr/bin/openssl pkcs8 -topk8 -v2 aes-256-cbc`) or 3DES is not supported and is refused with
    `database.file_invalid`.
- A vault lock cancels running tests immediately, releases any open tunnel forward, and answers
  `failed_precondition` (`"vault is locked"`).
- Stored secrets for `TestConnection` follow Go's `testSecrets` precedence: request secret, then matching
  pending URL password (peeked without consuming), then stored secret only when `same_endpoint` holds
  (a lower SSL mode does not).

Part 2b (`TestConnection` for MySQL/MariaDB, direct and SSH-tunnelled):

- Our own MySQL/MariaDB connection loop (`core/crates/database/src/mysql/`) over `mysql_common` 0.38.2
  (`default-features = false`, `features = ["client_ed25519"]`, plus `flate2` 1.1.11 `rust_backend`
  because `mysql_common` leaves `flate2` without a default backend); no `mysql`, `mysql_async` or `sqlx`.
  Character set is fixed to `utf8mb4` (`utf8mb4_general_ci`). Shares tunnel, TCP, `DbStream`, `WireErr`
  and TLS configuration building (`tls::build_config_blocking`) with PostgreSQL.
- Never announces `LOCAL_FILES`, `MULTI_STATEMENTS`, `MULTI_RESULTS`, `PS_MULTI_RESULTS`, `COMPRESS` or
  `ZSTD_COMPRESSION_ALGORITHM`. A `LOCAL INFILE` request (`0xFB`) ends the connection immediately; no file
  is opened and nothing is sent for it.
- Allowed plugins: `mysql_native_password`, `caching_sha2_password`, `sha256_password`, `client_ed25519`.
  Any other plugin (`mysql_clear_password`, `mysql_old_password`, `dialog`, `parsec`, unknown) is refused
  without sending a password byte. At most one `AuthSwitchRequest` (`0xFE`) is accepted, only as the
  server's first reply after the handshake response; a switch to `client_ed25519` without a 32-byte nonce,
  a second switch, a 1-byte old-auth-switch, or any out-of-order `AuthMoreData` (`0x01`) is refused.
- Cleartext passwords are sent only inside TLS. Without TLS, `caching_sha2_password` full authentication
  (`0x04`) and `sha256_password` request the server's RSA public key only on a direct connection (no SSH
  tunnel) to a loopback host; everywhere else they fail with `database.auth_failed` and
  `"this server's authentication needs SSL mode require or stronger"`.
- Server RSA public keys (`core/crates/database/src/mysql/rsa.rs`) are capped at 4 KiB PEM, parsed and
  encrypted on `spawn_blocking` (so any panic inside `mysql_common` becomes `database.auth_failed`), and
  checked for a 2048–8192 bit modulus, an exponent of at most 32 bits, and a plaintext length of at most
  `modulus_bytes - 42` before calling `encrypt_block`.
- With `ssl_mode = require` and no CA file, `caching_sha2_password` full authentication still sends the
  password inside the unverified TLS channel, matching Go and the MySQL client.
- When SSL is not disabled, a server greeting without `CLIENT_SSL` fails `Ssl` with `database.tls_failed`
  and nothing more is sent (no username or auth data before the TLS handshake completes).
- Our own packet reader bounds payloads to 1 MiB (checked before allocation), refuses split packets
  (`0xFFFFFF`), and verifies every sequence id. With `CLIENT_DEPRECATE_EOF`, any `0xFE` packet terminates
  the result rows (including packets of 9 bytes or more).
- Server error mapping: while connecting, `1049` → `Database` step with `database.db_not_found` (after
  `Auth OK`), `1044`, `1045`, `1130` → `Auth` step with `database.auth_failed` (`1130` may replace the
  greeting), others → `database.unreachable`. During `Query`, errors always report `Query` (never a step
  that already answered OK); the same rule applies to PostgreSQL `28xxx` / `3D000`.
- Differences from the Go host (including 2a leftovers fixed here):
  - An authentication timeout reports `Auth`, where Go reports `TCP`.
  - A failure reading the server greeting belongs to `Ssl` (when SSL is enabled) or `Auth` (when SSL is
    disabled), never to a step that already answered OK.
  - A key password supplied with an unencrypted client key is ignored (Go fails). Stored key passwords
    follow the same precedence and `same_endpoint` guard as database passwords in `TestConnection`,
    pools, sessions and agent tools; `agent_test` peeks `Slot::KeyPassword` without consuming a
    one-time `SaveMode::Never` secret.
  - `TestConnection` reads a `ProvidePassword` secret without consuming it or extending its expiry, so a
    connect after a test still finds it (Go consumes it).

Part 2c (connection pools and `ListDatabases`, PostgreSQL and MySQL/MariaDB):

- One connection pool per connection (`core/crates/database/src/pool/`), owned by a single actor task,
  opened on first use, at most 4 live connections per pool, with a `Lease` guard that sessions and
  queries (part 3) will hold. Shares one connect path (`core/crates/database/src/connect.rs`: tunnel,
  TCP, TLS, authentication) with `TestConnection`.
- Every call (`acquire`, `list_databases`) checks that the vault is unlocked and that the caller's
  workspace sees the connection, not only the call that opens the pool.
- The vault lock guard only signals (zero I/O): it advances a lock generation, cancels the epoch token,
  clears passwords held by pools, and posts a non-blocking `Lock` message. A connection opened under an
  earlier unlock is never handed out, even if lock then unlock happened before the pool actor ran.
- Every path that changes or removes a connection record (`save`, `delete`, `detach` of a moved
  endpoint) closes its open or opening pool. `open_pool` reads secrets through `Database::secret` and
  re-checks the record (`updated_at`, endpoint, `save_mode`, `database`, `password_ref`) under the
  write lock after connecting, so a save racing an open neither leaks the new secret nor publishes a
  stale pool.
- Each pooled connection owns its own `TunnelForward`, opened in the connection's own workspace scope
  (never the caller's). A forward's address is never dialled twice; `forward` retries up to 3 attempts
  with exponential backoff only on `ssh.connect_failed` and `unavailable` (matching Go `connect.go`).
- A connection returns to the pool only when the protocol is ready for the next command; cancelled,
  timed-out, failed, or row-capped calls drop it.
- Passwords held by an open pool stay visible to `held_secrets` (covering the gap after
  `take_provided` removes a `NEVER` password from `Memory`) and are zeroized when the pool closes or
  the vault locks.
- Bounds: at most 4 live connections per pool; waiting for a slot and the listing once the pool is
  open are each bounded by `CONNECT_TIMEOUT` (15 s), while opening the pool has its own per-step
  bounds, matching Go; at most 10,000 rows read (at the cap, the connection is dropped instead of
  drained); names at most 256 bytes; 1 MiB message and packet limits stay.
- An unleased pool closes after 10 minutes on the injected `Clock`; a leased pool never closes for
  idle (DB-E28). `Database::close` stops the actor, closes every pool, and waits for all pool tasks.
- Differences from the Go host:
  - `ListDatabases` drops any name that cleaning (control, format/bidi, or U+FFFD characters), UTF-8
    decoding, or cutting at 256 bytes would change, because the client cannot connect to an altered
    name; Go returns the cleaned or cut name.
  - Because `ListDatabases` is a catalog read, a reused connection that fails for any reason (except
    the outer timeout — including server errors such as PostgreSQL `57P01` or MySQL `4031`) is
    dropped and retried once on a fresh connection; a failure on a fresh connection (including the
    one `open_pool` just dialed) is returned directly with the module code and a fixed sentence (no
    server text).
  - A connection with `user_password` auth and no password available fails with
    `database.password_required`.

Part 3a (PostgreSQL query sessions: `OpenSession`, `CloseSession`, `RunQuery`, `CancelQuery`):

- Each session is one dedicated PostgreSQL connection outside the pool's 4-connection semaphore,
  opened from the pool's captured record and password with its own `TunnelForward`, holding a pool
  `Lease` for its entire life. The socket is owned exclusively by the session's actor task
  (`core/crates/database/src/session/`), so a dropped request future cannot leave the protocol
  half-read.
- Startup captures `BackendKeyData`, `ParameterStatus` (`client_encoding`,
  `standard_conforming_strings`), and `ReadyForQuery` status. User SQL is split and classified by
  `fugue-sqlclassify` and executed one statement at a time with the extended protocol (`Parse`,
  `Bind` with text result format, `Describe(Portal)`, `Execute`, `Flush`), sending exactly one `Sync`
  once the replies show whether COPY began (`RowDescription`, `CommandComplete`,
  `EmptyQueryResponse`, `CopyOutResponse`, or an early `ErrorResponse` sends `Sync`; `NoData` waits
  for the next non-notice reply; `CopyInResponse` / `CopyBothResponse` sends `CopyFail` then
  `Sync`). Simple `Query` is never used for user SQL.
- First page only (`page_rows` 0 means 500, at most 5,000); remaining rows are drained and `cut` is
  set (`TODO(FUG-672)` marks the part 3b cursor seam on `PgRowReader`). History records one entry per
  statement that ran through `Database::record`.
- Served to the app client only. MySQL connections and `OpenSession` with a `database` other than
  the connection's own answer `unimplemented`.
- Bounds enforced: 16 sessions per connection (counted while opening), 1 MiB SQL and 1,000
  statements, 64 KiB cell text cut at a UTF-8 char boundary with `truncated` and `length`, 64-byte
  binary hex preview, 16 MiB page, 20 notices of 1 KiB, and `< 24 MiB` total `RunQuery` response.
- `DataRow` and `CopyData` are streamed in 8 KiB chunks without the 1 MiB frame cap so a 16 MiB
  cell neither fails nor is buffered whole; every other backend message keeps the 1 MiB cap.
- `CancelRequest` goes on its own connection with the session's TLS mode and its own
  `TunnelForward`; the session waits (bounded by `CANCEL_TIMEOUT` = 5 s) for the server to close
  that connection before accepting another statement, and drops the session if the statement does not
  end within 30 s of the cancel. If the cancel connection never reaches EOF (timeout or error), the
  session is closed so a late cancel cannot hit the next statement (any open transaction is lost).
- Prod warning (`database.warning_required`) returns `ErrorDetail.warning_reasons` in fixed order
  (`write`, `ddl`, `unknown`, `no_where`, `untrusted`) before anything runs, and re-checks session
  trust before each statement inside the run.
- Differences from the Go host:
  - The socket is owned by a dedicated session actor task, so dropping a caller future sends
    `CancelRequest` without risking a half-read stream.
  - `DataRow` and `CopyData` stream in 8 KiB chunks rather than buffering whole messages inside the
    Go host's 256 MiB `pgMaxMessageBytes` limit.
  - Notices scrub the connection password and cut on a UTF-8 char boundary at 1 KiB without
    splitting the password marker (Go scrubs notices with `nil` password and byte-slices at 1 KiB).
  - `timetz` (1266) and `_timetz` (1270) are included in the built-in pgx type-name table.
  - Refused `COPY FROM STDIN` / `COPY BOTH` sends `Flush` after `Execute` (never batching `Sync`
    with `Execute`, because an early error such as copying into a view or raising `BEFORE STATEMENT`
    trigger answers the batched `Sync` and ignores `CopyFail`, desyncing the next statement), then
    sends `CopyFail` followed by a single `Sync`, and reports `database.query_failed` instead of
    `canceled` even when PostgreSQL replies with SQLSTATE `57014`.
  - One `RunQuery` response is capped strictly under 24 MiB (trimming trailing rows first, then
    dropping columns and notices on later/over-budget statements with `cut = true`, keeping every
    statement's outcome).
  - Limitation over SSH: on vault lock, SSH may close the underlying tunnel before the session's
    `CancelRequest` can open a new `TunnelForward` over it.

Part 3b (PostgreSQL result paging, full cells, and transactions: `FetchPage`, `FetchCell`,
`TransactionState`, `Commit`, `Rollback`):

- A portal cursor is kept only for the **last** statement of a run when it returns rows, is
  classified `Read`, and is not mutating (after `distrust()`), and more rows exist (`has_more =
  true`, `cut = false`). It runs `Parse`, `Bind`, `Describe('P', "")`, `Flush`, then fetches batches
  with `Execute(n) + Flush` (no `Sync`), draining each batch completely to `PortalSuspended` or
  `CommandComplete` so no unread rows remain on the socket (avoiding the SSH forward's 20 s reader
  stall timeout). Closing a cursor sends `Close('P', "") + Sync` and reads to `ReadyForQuery` (no
  `CancelRequest`, no drain), committing implicit autocommit transactions while preserving `BEGIN`
  (`'T'`).
- Held-row bound: each `Execute(n)` batch sizes `n` adaptively from the rows already seen: it
  starts at 16 (`CURSOR_BATCH_INITIAL`), doubles each batch up to 512 (`CURSOR_BATCH_MAX_ROWS`), and
  clamps to both `need` (`page_rows - fetched + 1`) and `remaining_page_bytes / max(avg_row_bytes, 16)`.
  At most 512 rows can arrive in one batch (if row width jumps mid-result, a single batch can hold
  up to `512 × row_size` before stopping; the server is never allowed to send more rows than `n` —
  an over-send is treated as a protocol error and closes the session). Once one row does not fit on
  the current page, that row and every subsequent row are held in order for the next page.
  The first row of a page is kept even above 16 MiB up to the 24 MiB response budget; a row larger
  than the response budget ends the result with `cut = true, has_more = false`.
- Cursor close and errors: `close_portal` runs under a 5 s bound (`CURSOR_CLOSE_TIMEOUT`). A close
  that runs ahead of `RunQuery`, `Commit`, `Rollback` or an idle expiry drops the socket only on
  that bound, `Close`, or lease cancellation. A `CancelQuery` during it never drops the socket or
  sends a `CancelRequest`, so an open transaction survives: ahead of a `RunQuery` it answers `true`
  and that run sends no statement (its first result is `canceled`), otherwise it answers `false`. While an
  **idle-expiry** close is in flight nothing is running for the user, so `RunQuery`, `FetchPage`,
  `Commit` and `Rollback` are not refused as busy: they are held and handled after the close, in
  arrival order (`FetchPage` then answers `database.cursor_expired`). A `CancelQuery` then answers
  `true` only if it cancels a held `RunQuery`. `Close` and lease cancellation end the wait at once
  and held commands answer `database.session_not_found`.
  `pg::terminate_conn` likewise caps its write at 2 s (`TERMINATE_TIMEOUT`). `read_cursor_page` inspects `reader.error`
  **after** `close_portal` finishes so implicit-commit errors (such as deferred foreign-key
  violations) are surfaced as `database.query_failed`. When `close_cursor` runs ahead of `Commit` or
  `Rollback`, a close error fails that RPC with `database.query_failed` (no server text). When
  `close_cursor` runs for a new `RunQuery` or an idle cursor expiry, no RPC owns the old cursor, so
  after reaching `ReadyForQuery` the implicit-commit error text is dropped (a dead socket still
  closes the session).
- Notices and cancellation during paging: notices collected so far are returned on **every** page
  (counted against the 24 MiB response budget, dropping excess notices with `cut = true`). If a
  `CancelQuery` or close arrives between batches while rows may still remain (held or portal not
  exhausted), the result carries `canceled` instead of looking complete.
- Differences from the Go host:
  - Mutating statements (including `DELETE ... RETURNING`), `Unknown` statements, and non-last
    statements do **not** keep a cursor: they run to `ReadyForQuery` immediately so changes are
    committed before the reply arrives. (Go keeps a cursor on `DELETE ... RETURNING`, which leaves
    the change uncommitted until `Sync`.)
  - An admitted `RunQuery` closes any open cursor **before** its trust and `warning_required` check
    so a `ParameterStatus` change from the cursor's statement (e.g., `set_config`) is observed at
    `ReadyForQuery`; therefore a run refused with `database.warning_required` has already closed
    the previous cursor. Runs refused as busy, too large, or empty keep the cursor.
  - A `FetchPage` whose caller drops inside a user transaction (`tx_status != 'I'`) sends **no**
    `CancelRequest`: it consumes no held row if it left before the page began, otherwise stops at
    the next batch boundary and holds what was read for the next `FetchPage`, keeping the cursor
    open. A row already dropped as too large stays recorded, so the later page still ends with `cut =
    true`. A `CancelQuery` or close still cancels. In autocommit it cancels like `RunQuery`.
    Limitation: there is no acknowledgement of a reply, so a caller that drops after the last check,
    just before the reply is sent, loses that page inside a transaction.
- Idle cursors close after 5 minutes on the injected clock (never while fetching, and closing an
  idle cursor does not extend the 30-minute session idle deadline). `FetchPage` extends session
  idle, restarts the cursor's 5 minutes when it keeps the cursor (also when it pauses), and writes
  no history entry. Suspended cursors are not "running": `CancelQuery` returns
  `false`. Unknown, closed, or replaced `query_id` returns `database.cursor_expired`.
- `FetchCell` keeps every truncated cell of the latest run with incremental byte reservation
  (never allocating from declared server lengths): 16 MiB per cell, 64 MiB per session (FIFO
  eviction enforced via a non-reentrant `SessionQuota` over the 256 MiB service budget, including
  in-flight cells staged during the current page so newer rows evict older rows and one session
  never exceeds 64 MiB), 256 MiB across all sessions. Undelivered/dropped/cut rows automatically
  return their reserved budget via `Drop`. Cleared on an admitted `RunQuery` and when the session
  ends (including vault lock). Answers while a statement runs. `data` holds raw bytes (`bytea`
  decoded), `length` the full length, and `truncated` when `data` is shorter.
- `TransactionState` reads an atomic snapshot of the last `ReadyForQuery` status (`open` for `T` or
  `E`, `failed` for `E`) and answers immediately with `running = true` while a statement runs.
  `Commit` and `Rollback` close any open cursor first, run via the extended protocol without
  caller-drop cancellation, never retry, report `database.unreachable` (closing the session) on lost
  connection, and report `database.query_failed` with no server text on server error. `COMMIT` of a
  failed transaction rolls back without error and returns `open = false`. Closing the session,
  30-minute idle, vault lock, save, or delete drops the connection without `Sync` so the server
  rolls back any open transaction.

Table browse and row count (`BrowseTable`, `CountRows`, FUG-731):

- Served to the app client only for PostgreSQL on the connection's own database; MySQL and other
  databases answer `unimplemented`.
- `BrowseTable` resolves the session and describes the table via `describe_table` (applying the
  schema filter), quotes every identifier from the catalog, refuses an untrusted session
  (`client_encoding != 'UTF8'` or `standard_conforming_strings != 'on'`) with
  `database.invalid_filter`, validates that the trimmed filter (at most 64 KiB, else
  `database.sql_too_large`) and the built SQL (`SELECT * FROM "s"."t" WHERE (<filter>\n) ORDER BY
  "col" [DESC] LIMIT 50001`) are each a single statement (`Read` for the built SQL), and executes
  through the session's `RunQuery` path (cursor, `FetchPage`, `FetchCell`, `page_rows`, history,
  prod warning gate, busy refusal, and `CancelQuery`), returning `no_backslash_escapes = false`.
- `CountRows` enforces the same session, table, filter, and trust rules (reading trust on the
  counting connection), opens a dedicated connection outside both the session socket and the pool's
  4 slots, caps concurrent counts at 4 per connection (`database.session_busy`), writes no history
  entry, ignores `CancelQuery`, and sends `CancelRequest` on caller drop, session close, vault lock,
  save, or delete. Server refusals and cancels land in `CountRowsResponse.error`; lookup, lock, and
  connect failures return RPC errors.
- Differences from the Go host:
  - For `fk_jump`, the Rust host binds the foreign-key values as extended-protocol parameters in
    text format with parameter types left to the server (binary values as `\x` hex, per
    `database.mdx` DB-15), while `applied_filter` and the history entry hold the condition rendered
    as quoted literals with `'` doubled. The Go host inlines the values directly into the SQL text.
  - `CountRows` runs `SELECT COUNT(*)` inside `BEGIN READ ONLY`, so a filter that calls a writing
    function cannot write. The Go host runs `SELECT COUNT(*)` without `BEGIN READ ONLY`.

Result export (`RegisterExportGrant`, `ExportResult`, FUG-731):

- Served to the app client only for PostgreSQL on the connection's own database; MySQL and other
  databases answer `unimplemented`. Grant ownership is taken from `CallContext::conn_id()`, never
  from a request field.
- Differences from the Go host:
  - The export statement always runs read-only so re-running it cannot write a second time: an idle
    session wraps it in `BEGIN READ ONLY`, `SET LOCAL bytea_output = 'hex'`, and `ROLLBACK`, and an
    active user transaction wraps it in `SAVEPOINT fugue_export`, `SET TRANSACTION READ ONLY`,
    `SET LOCAL bytea_output = 'hex'`, and then `ROLLBACK TO SAVEPOINT fugue_export` and `RELEASE
    SAVEPOINT fugue_export`, leaving the outer transaction and settings intact and usable on
    success, error, or cancel. The Go host runs the export statement without a read-only wrapper.
  - A single `DataRow` frame larger than 64 MiB is drained and refused with
    `database.export_too_large` so memory stays bounded.
  - JSON uses standard `serde_json` string escaping without Go's HTML escaping (`<`, `>`, `&`).
  - SQL `INSERT` leaves a numeric cell unquoted only when it is a plain decimal number (`is_decimal`),
    and quotes `NaN`, `Infinity`, `-Infinity`, and any other non-decimal text.

Part 4a (PostgreSQL schema introspection: `ListSchemas`, `ListObjects`, `DescribeTable`, `RefreshSchema`):

- Served to the app client only via caller-agnostic methods on `Database` (`list_schemas`,
  `list_objects`, `describe_table`, `refresh_schema`). MySQL connections and requests naming a
  database other than the connection's own answer `unimplemented`.
- Every catalog read runs inside a single `BEGIN READ ONLY` transaction with `SET LOCAL search_path
  = pg_catalog`, `lock_timeout = '5s'`, and `statement_timeout = '30s'` (DBA-15, DBA-16), sent in
  one constant simple query so setup takes one round trip. Every caller or server value is bound
  through the extended protocol (`core/crates/database/src/pg/params.rs`). `SAVEPOINT`, query, and
  `RELEASE SAVEPOINT` are pipelined in one write so a successful `DescribeTable` completes in 8
  round trips on a single pooled connection and transaction; on SQLSTATE `42501`, the savepoint is
  rolled back and released so partial reads continue.
- A pooled connection returns to the pool only when the server is idle (`tx_status == 'I'`). On a
  server-side refusal (such as `NotFound` or a timeout rolled back cleanly), the healthy connection
  is rolled back and returned instead of dropped; only I/O or protocol errors drop it (with one
  retry on a reused connection).
- Foreign key queries skip child constraints whose `conparentid` belongs to the same `conrelid` so
  keys to or from partitioned tables appear once; the incoming query also skips constraints whose
  `conparentid` belongs to the same `confrelid` so partition clones do not flood `referenced_by`,
  while the outgoing query keeps them so a partition of a referencing table still shows its own key
  (DBA-17).
- PostgreSQL 18 virtual generated columns (`attgenerated = 'v'`) report `generated = "virtual"`
  with `has_default = false`.
- Bounds: 2,000 schemas, 20,000 objects, 2,000 columns, 256 indexes or keys (per kind/direction),
  64 key columns, 1 KiB names, 4 KiB comments/defaults/definitions, and an 8 MiB response byte cap
  (`truncated` warning). Cache per `(connection, database, schema)`: 512 entries, 64 MiB total,
  8 MiB per item, 1,024 tables per entry; invalidated by `RefreshSchema`, `Save`, `Delete`, vault
  lock, new pool generation, and changed record revision, with per-connection epoch checks so
  in-flight reads started before an invalidation never store.
- Differences from the Go host:
  - Overloaded functions and procedures are deduplicated per `(name, kind)` (`SELECT DISTINCT`
    with `ORDER BY 1, 2`, plus cleaner deduplication).
  - Responses are bounded at 8 MiB in estimated wire bytes (`truncated` warning) in addition to
    item count caps.
  - `ListSchemas` always populates `database_name` from `current_database()` for PostgreSQL (Go
    skipped it when the connection saved a database name).
  - Key, index, and foreign-key column lists exceeding 64 columns emit a `truncated` warning (SQL
    reads `MAX_KEY_COLUMNS + 1`).
  - `DescribeTable` executes all steps in one pooled connection and one `READ ONLY` transaction
    with pipelined savepoints.
  - Catalog reads pin `search_path = pg_catalog`, apply `lock_timeout = '5s'` and
    `statement_timeout = '30s'`, and deduplicate partitioned-table foreign keys.
  - Server error text, passwords, DSNs, and host names are omitted from errors, logs, and `Debug`.

Part 4b (PostgreSQL `TableDdl`, `CompletionSnapshot`, result column sources, and cache drop after DDL):

- `TableDdl` (app client only, not cached) reads tables, views, and materialized views in one
  hardened `READ ONLY` transaction with one running 256 KiB DDL budget across all definition reads
  (never the 4 KiB comment cap). Partitioned tables, partitions, inherited tables, and foreign
  tables return empty `ddl` with `ddl_unsupported`. Every identifier written by Fugue is quoted
  from exact server bytes; any permission denial, truncation, skipped or invalid name, or total
  above 256 KiB returns empty `ddl` with its warnings. `has_hidden_characters` is set when
  non-whitespace control or bidi characters appear, kept verbatim in `ddl`.
- `CompletionSnapshot` (app client only) accepts at most 64 requested schemas (or all shown and
  usable schemas when empty), reporting hidden requested schemas as `not_visible`. All uncached
  schemas are read in one `READ ONLY` transaction using bound `text[]` parameters (at most 8 round
  trips even when `list_schemas` is cold). Enforces 20,000 columns and 2 MiB (including schema
  headers) with `truncated`, omits unread schemas rather than emitting them empty, lists
  zero-column tables, reports `skipped_name` without partial tables, and never caches any schema
  from a batch that a cap cut.
- Result column sources (`nullable`, `source_schema`, `source_table`, `source_column`) are filled
  for both `RunQuery` and `FetchPage` from `RowDescription` OIDs via a pooled hardened `READ ONLY`
  lookup (3 s budget, never on the user's session), filtering by bound `(table_oid, attnum)` pairs.
  The host `ResultColumn` also carries `source_relkind`, `source_ancestors` (recursive `pg_inherits`
  for partitions and inheritance), and `source_lookup_failed` (set for any sourced column that the
  lookup failed to resolve, including tables created in the session's uncommitted transaction).
  No lookup runs when no column has a table OID. `CancelQuery`, `Close`, and caller cancellation
  stay live during the lookup.
- Any finished statement classified `DDL`, or `Unknown` and mutating, drops the connection's whole
  catalog cache regardless of outcome (including canceled). If that happened inside a transaction
  (`tx_status != 'I'`), the cache is dropped again when the transaction ends via `Commit`,
  `Rollback`, a typed `COMMIT` / `ROLLBACK` (including `AND CHAIN`), or session teardown.
- Differences from the Go host:
  - `TableDdl` writes view options (`security_invoker`, `security_barrier`, and other view
    `reloptions`), `WITH [LOCAL|CASCADED] CHECK OPTION`, `UNLOGGED`, non-default column `COLLATE`,
    identity sequence options, owned/serial sequences (`CREATE SEQUENCE` before the table and
    `ALTER SEQUENCE ... OWNED BY` after it), and `ENABLE` / `FORCE ROW LEVEL SECURITY`. Policies,
    triggers, grants, ownership, comments, and storage options are not written.
  - `TableDdl` takes all table constraints (`p`, `u`, `c`, `x`, `f`) from `pg_get_constraintdef` so
    `DEFERRABLE`, `MATCH`, and `NOT VALID` survive verbatim (Go reconstructs PK, unique, and FK
    manually and omits those clauses).
  - Stored and PostgreSQL 18 virtual generated columns keep their expressions, and `NOT NULL` is
    preserved on generated columns.
  - `CompletionSnapshot` batches all uncached schemas in one transaction with bound `text[]`
    parameters (<= 8 round trips) and never caches schemas from a truncated batch.
  - `ResultColumn` exposes `source_lookup_failed` so a failed or timed-out source lookup is
    distinguished from a column with no table source. Outer-join column nullability stays as the
    source column's nullability.
  - A transaction that ran DDL drops the catalog cache a second time on commit, rollback, chained
    commit/rollback, or session teardown so reads performed before commit cannot leave pre-DDL
    state cached.

Agent database read tools (FUG-731, part A):

- `fugue_db_connections`, `fugue_db_query`, and `fugue_db_explain` (PostgreSQL only; MySQL answers
  `"MySQL is not supported yet for agent database tools"`). The tool layer (`hostd::services::database::agent`)
  carries no MCP types and no vendor names; the `sessiontools` group (`db_tools.rs`) is only an
  adapter, and `mcp-bridge` marks all three names read-only. Every role receives the pre-approved
  group.
- Differences from the Go host:
  - The group is pre-approved because the read tools change nothing (`ToolGroup` doc updated).
  - Preparation (`prepare`) is separated from execution (`execute`) without side effects beyond
    read-only lookups (DBA-02).
  - The agent column-source lookup resolves both ancestors and bounded descendants (256 each) via
    `pg_inherits` on a pooled hardened `READ ONLY` connection while the agent's transaction stays
    open, failing closed on lookup errors, timeouts, missing rows, or lineage overflow.
  - Each cell is masked (host secret mask, `fugue-secrets`, credential-hash shapes) before being
    cut to 4 KiB so a secret spanning the cell boundary is never shown in part.
  - Rows are read through an extended-protocol portal in bounded batches (at most 50 rows) so the
    server stops producing past the 200-row / 32 KiB caps instead of draining the rest.
  - The rate limiter (30 calls/min across all `fugue_db_*` tools, including refused and malformed
    calls) is keyed by `team_id` when present, else `session_id`, with bounded memory (sweeps at
    1,024 keys, hard cap 4,096 keys).
  - The agent role check runs in its own short `BEGIN READ ONLY; SET LOCAL search_path = pg_catalog`
    transaction so the agent statement's `search_path` is untouched (DBA-15), checking both
    `current_user` and `session_user` for direct superuser, superuser role membership, and the
    four privileged server roles.
  - When a connection has sensitive patterns, the host runs `EXPLAIN (VERBOSE, FORMAT JSON)` in a
    savepoint inside the same `READ ONLY` transaction before executing a query (never returned,
    read without the 64 KiB cell cap up to 2 MiB and 256 scanned relations). `Foreign Scan` is
    checked against the patterns like other scans; if a node reads a relation the walker cannot
    name (such as a pushed-down foreign join or `Custom Scan`) and any pattern is set, every column
    is redacted. If any scanned relation or its inheritance/partition family (including ancestors
    of descendants) holds a sensitive column, values are shown only when the plan reads that
    single relation family through allow-listed operators; joins, duplicate scans, subplans,
    unknown nodes, failed/unparseable plans, or malformed stored patterns redact every column.
    Each refusal cause (malformed pattern, plan over 2 MiB, more than 256 relations, lineage over
    256) adds a fixed note without echoing the pattern. This does not cover a server function
    that reads sensitive data internally. A materialized view copied from a sensitive table has no
    inheritance link to the base table, so sensitive-column patterns must also name the copy.
  - `Save` trims each dot-separated part of sensitive-column pattern entries and drops entries
    that become blank; the agent path treats any pattern without three non-empty parts with no
    surrounding spaces as matching every column.
  - The whole serialized JSON response (including columns, types, notices, and envelope) is
    bounded to 32 KiB; when the row or byte cap stops reading, the host drops the single-use
    connection and sends `CancelRequest` instead of draining.
  - A vault lock or session end cancels the active call (across acquire, role check, `BEGIN`, and
    execution) with `CancelRequest` and withholds anything read before it.
  - `TODO(FUG-731)`: write tools, approval cards for write tools, the shared result store, and the
    remaining DBA-01 descriptor metadata fields (`version`, `output_schema`, `risk`, `confirm`,
    `group`, `result_limit_bytes`, `timeout_secs`) are in follow-up PRs.

Agent database read tools (FUG-731, part B):

- Adds `fugue_db_schema`, `fugue_db_test`, and `fugue_db_history` (PostgreSQL only; MySQL answers
  `"MySQL is not supported yet for agent database tools"`). All six `fugue_db_*` tools share the
  30 calls/min rate limiter, strict argument validation, untrusted-data envelope, 32 KiB cap, and
  read-only annotations in `mcp-bridge`.
- Part A leftovers fixed alongside part B:
  - `WorkTable Scan` and `Table Function Scan` now count as disallowed operators (redacting only
    when a sensitive relation is also read) rather than unnameable scans; `Custom Scan` and
    `Named Tuplestore Scan` remain unnameable. Every plan-verdict path that redacts everything
    emits a fixed note.
  - Plan-relation and column-source lookup transactions attempt `SET LOCAL jit = off` inside a
    savepoint, rolling back cleanly when a server lacks the setting.
  - `stmt_sent` is recorded only after the plan check finishes and the statement itself is sent.
  - Saving a connection mid-query answers that the connection changed rather than saying the vault
    locked or the session ended.
  - `shrink_single_row` computes per-cell JSON budgets in a single pass instead of repeatedly
    re-encoding while halving.
- `fugue_db_schema`: reuses `list_schemas`, `list_objects`, `describe_table`, `table_ddl`, and
  `refresh_schema` (DBA-15/16) with no `database` argument. Runs the DBA-09 role check on a fresh
  dedicated connection before returning anything, including cache hits. SQL-redacts defaults, index
  definitions, and DDL and applies the agent text mask before any cut. Truncated results explain
  how to narrow them (`filter`, `table`, or `ddl: false`).
- `fugue_db_test`: accepts `connection_id` only and tests the saved record as stored. Never
  prompts (missing credentials fail closed), returns only `ok`, steps (`name`, `status`,
  `error_code`, `tunnel_error_code`), masked `server_version`, and optional `role_note` (never
  `server_message`, host, port, user, SSH data, or certificate text), and runs the DBA-09 role
  check after connecting.
- `fugue_db_history`:
  - History entries now store an optional `session_id` inside the sealed body (legacy entries load
    with empty `session_id` and count as not own). `scope: "own"` (default) filters by `session_id`
    while paging and runs without asking.
  - `scope: "all"` asks every time in every approval mode (including Full and Plan) through
    `Approvals::confirm` (`Later`, holding no run place), offering `AllowedOnce` and `Denied`
    only (never a grant). Control and bidi characters are escaped on the card; Global connections
    note that statements may come from any workspace. One pending card per run; three consecutive
    denials close further prompts until the user sends a message. Approvals are random single-use
    host-held tickets bound to the session, exact arguments, and connection state (never exposed to
    the model). After approval, session liveness, vault state, and connection identity are checked
    again before reading.
  - Literal-replacement rule: on any connection with sensitive-column patterns, every string
    literal, number literal, and comment in history entries belonging to another session is
    replaced (`fugue_sqlclassify::redact_literals`) before masking and before the 4 KiB cut; any
    statement that cannot be tokenized cleanly (or contains a NUL byte or MySQL executable
    comment) is withheld whole.
- `TODO(FUG-731)`: DBA-10 team rate-limit budget for a lead session opened before its team existed
  still falls back to `session_id` because `core/crates/` has no live team-membership lookup yet.

Stricter than the Go host, or different:

- A save checks its SSH configuration synchronously inside its SQLite write transaction(s) (prepare, detach
  and final commit), so an unconfirmed SSH delete landing between the initial check and commit causes the
  save to fail rather than committing an uncounted reference.
- The names of a URL's TLS parameters are compared by ASCII letters only. Go also folds the long s and the
  Kelvin sign, and turns SSL off for such a spelling; the port does not read it, and refuses it where it still
  holds a TLS word.
- A URL whose host, database, user or file path does not decode to UTF-8 is refused; a password may be any bytes.
- Times are kept and answered in whole milliseconds, also by the save that made them.
- A password held in memory counts as expired when the clock went back.
- A write that has started finishes when its caller goes away, so that a stored password and its record do
  not part.
- A save that changes the engine, host, port, user, authentication, SSH configuration, CA, certificate or key
  file, or lowers the SSL mode, drops the stored, kept and provided passwords that are not given anew. Go
  keeps them, so that the next connection sends them to the new endpoint. The password of a parsed URL is not
  given without the CA file the URL named, if it named one; one chosen at the save for a URL that named none
  keeps it. Go compares no CA file. A CA file chosen at the save replaces the system's store for `verify-ca`
  and `verify-full`: the user picks that file.
- Such a save takes the password off the record and deletes it before it stores the new one, and a save that
  fails deletes what it had written: no failure leaves a password beside another endpoint. A deletion that
  fails is only logged, and a vault that locks during a save stops the deletions: the secret then stays, sealed
  and named by no record, until a sweep.
- A change commits only under the unlock it was accepted in: a save, delete, duplicate, history clear or
  history entry that a lock overtakes is refused with "vault is locked", also when the vault is unlocked again
  by then. The Go host commits what had waited.
- A new value for a stored secret is written under the other of two names (`database.<id>.password` and
  `database.<id>.password.2`, the same for `keypass`), the record takes it at its commit and the one before is
  deleted after. So a save that fails leaves the old value; the Go host writes over it first. When the Go host
  saves a connection whose record names the second one, it writes the first and leaves the second unused until
  the sweep. A scope that holds 512 secrets of connections refuses a new value until one is cleared.
- A save drops what was provided for the next attempt only when the save commits or the record moves; a
  refused one leaves it. A provided password waits for a save under way.
- Of two saves with the same pending id, one gets the password.
- A password held in memory only (`UNTIL_RESTART`, provided or of a parsed URL) is given to the mask of
  transcripts and other shown text, which keeps it until the vault locks. The Go host masks only the stored ones.
  The mask keeps 256 one-time values, these and typed secret answers, and drops the oldest. A value given again
  takes no second place and becomes the newest; the Go host adds it again. What the module still holds is given
  again before every later value, so that others do not push it out; beyond 192 held at once, and while the
  vault is locked, they can. It is given again only under the unlock it was copied in; a lock that lands just
  then can still leave that one value in the mask until the lock after it.
- A list of the history that the vault locked during is refused.
- At each unlock the secrets of this module that no connection names are removed, at most 1,000 at a time;
  those under the name of a record that does not open stay.
- A record that does not open is listed by its name, id and scope and can be deleted; a history entry that
  does not open is left out of the list. Go fails the list for either.
- A search of the history reads it in pages of 200.
- A provided or parsed password is dropped when its time is up, not at the next call.
- These URLs are refused; Go takes them, some with a weaker mode or another host than they say:
  - an `@` behind the authority, outside the `user` and `password` parameters;
  - a parameter whose name holds `ssl`, `tls`, `cert`, `verify`, `trust`, `unauthorized` or `encrypt` and is
    not one of those read: `sslmode`, `ssl-mode`, `useSSL`, `ssl`, `tls`, `requireSSL` and
    `verifyServerCertificate` in any ASCII case, and the files `sslrootcert`, `sslCA`, `ssl-ca`, `sslcert`,
    `sslCert`, `ssl-cert`, `sslkey`, `sslKey` and `ssl-key` as written (so `sslaccept`, `ssl_mode`,
    `trustServerCertificate`, `ssl_min_protocol_version` and `sslnegotiation` are refused, though Go reads such
    a URL);
  - such a word in a fragment, or in a pair left out for a `;` or a bad escape, percent escapes decoded;
  - a value that is neither a flag nor a mode word, modes that differ, or a flag that says no beside a flag
    that says yes or a mode other than `disable` (so `sslmode=require&ssl=false` is refused).
- `ssl` takes a flag or a mode word, `sslmode=no-verify` is `require`, spaces around a value are dropped, and
  `requireSSL=false` turns nothing off.
- In a MySQL URL `tls` is read as go-sql-driver documents it: `true` checks the certificate and the host name,
  so it is `verify-full` whatever other mode is said beside it; `skip-verify` and `preferred` are `require`, or
  the stricter mode said beside them (`tls=skip-verify&sslmode=verify-full` is `verify-full`). Beside
  `sslmode=disable` all three are refused, as every flag that says yes is. The name of a registered TLS config
  is refused. Go ignores `tls`. In any other URL `tls=true` is `require`.
- In a `jdbc:postgresql:` URL `ssl`, `ssl=` and `ssl=true` without an `sslmode` are `verify-full`, as pgjdbc
  documents them; Go reads `require`. `ssl=false` there is `disable`, as in Go: the text says no TLS, although
  pgjdbc takes it for not set.
- MySQL's `ssl-ca`, `ssl-cert` and `ssl-key` name the CA, certificate and key files. Go takes such a URL and
  drops the paths. Values that name two different files for one of the three are refused, under one spelling or
  several; Go reads the first of its own.
- Any other parameter whose name holds none of the words above is ignored, as in Go. `channel_binding` is one:
  it is not enforced, `require` included.
- A CA file named without a mode does not turn TLS on. On a loopback host a save that keeps the default mode
  has no TLS and drops the path, as in Go; one that also takes the password of the URL is then refused.
- A secret is given only for the endpoint the caller's record names: the record is read again under the
  lock of the writes, and one that moved refuses.
- An update checks the whole request before it changes the record or a secret. The password of a parsed URL is
  taken before that, after the lengths of the request's secrets are checked: a save that is refused later has
  used it up.
- After a real failure past the drop of the old secrets (disk, vault lock) the record has already moved,
  without a password. Where it had no stored secret, a failure before the write commits leaves the old
  endpoint and what was held in memory for it intact.
- A closed service takes no write and no new secret.
- A damaged record is listed with `prod_like` true. The contract has no field that marks it as damaged.
- The expiry timer counts monotonic time, which stands still while the machine sleeps, so a secret nobody
  asks for may be held longer by as much. Every access compares the wall clock: none is given out late.
- Each PostgreSQL user session belongs to the host connection that called `OpenSession` (FUG-313). When that
  connection closes, the host drops its export grants, cancels any `OpenSession` still in flight, stops
  cancellable running statements (including autocommit writes), counts and exports immediately, and orphans
  the session for 30 seconds (`SESSION_ORPHAN_GRACE`). A per-orphan timer closes the session when the grace
  ends even if nobody calls again, including when it is busy with `Rollback` or an in-transaction `FetchPage`.
  A commit in progress (`Commit`, including closing its cursor, or a trusted `COMMIT`/`END` in `RunQuery`, with
  statements after it skipped) is not canceled by disconnect or the 30-second grace: it stays reclaimable
  while running, closes at once on completion if unreclaimed past 30 seconds, and is capped at 30 minutes
  (`SESSION_IDLE_TIMEOUT`) after disconnect (its outcome is then unknown; nothing is replayed). During the
  grace period (or while an orphaned commit runs) a leased app connection with the same session id and
  workspace reclaims it; calls from another connection while the owner is connected do not change ownership.
  When closed, the session terminates as `CloseSession` does so the server rolls back, and later calls get
  `database.session_not_found`. `CancelQuery`, `CloseSession`, vault lock and host close still cancel a commit.
  The Go host never closed these sessions.


## `internal/sshconn` and the SSH part of `internal/app` to `core/crates/hostd` (FUG-671)

The configurations: `List`, `Get`, `Save`, `Delete`, `Duplicate`, `ImportCandidates`, `ProvideSecret` and the
`ssh` topic, over the same rows, sealed records and secrets (`hostd/src/services/ssh/tests`). It lives in
`hostd/src/services/ssh`, not in a crate of its own; Database uses it through the host.

`Test`, `TrustHostKey` and the forwards of Database are part 2: the client is `russh` 0.66.2 in `ssh/client`
(connect, host key, authentication, jump, keepalive; `session` and `direct-tcpip` channels only), the forwards in
`ssh/tunnel`. Host key algorithms are offered in the order of the Go host, so that a server with several keys shows
both hosts the same one and a key trusted by one host holds on the other. Only `TrustHostKey` passes an unknown or
changed host key, for that one key.

Differences:

- A change commits only under the unlock it started in: a lock during `Save`, `Delete` or `Duplicate` refuses it
  with "vault is locked". The Go host commits what it had sealed before the lock.
- A change runs to its end when its caller goes away, so that it cannot stop between the secret store and the row,
  or before the redactor has learnt a new secret. The Go host cancels it with the request.
- `Delete` reads the database connections that use a configuration in its own transaction, from their unsealed
  columns, including connections that reach through a configuration whose jump is the deleted one. The Go host
  asks its Database service first. It also drops a provided secret, which the Go host keeps for the rest of
  its two minutes.
- `Save` of an existing configuration whose `host`, `port`, `user` or `proxy_jump_id` changes while database
  connections reach their server through it (directly or via a configuration whose jump is this one) saves
  nothing unless `confirm` is true, returning `confirmation_required`, the visible affected connections in
  `users` and a count of those in other workspaces in `hidden_users`. The check runs inside the commit
  transaction as well, so a connection saved meanwhile cannot slip past. A confirmed save leaves database
  passwords untouched. The Go host does not ask.
- The importer reads inside `~/.ssh` as Go's `os.Root` does. An included directory with more than 16,384 entries
  counts as a spent glob budget (`include_match_limit`); the Go host reads all of them. A keyword is lowercased as
  ASCII only, and a `HOME` that is not UTF-8 is "the home directory is unknown".
- `ImportCandidates` answers at most 4,096 hosts (the rest are left out, said once as `too_many_hosts`) and 4,096
  issues. The limits of the files do not bound either, and the Go host has no other bound.
- One level of an `Include` pattern matches at most 16,384 paths, as many as the directory budget; more is
  `include_match_limit` while the pattern expands. The Go host collects them all first.
- The importer says what it leaves out: `match_skipped` for a `Match` line, `proxy_command_skipped` for a
  `ProxyCommand` other than `none`, and `proxy_jump_hops_skipped` where only the first hop of a `ProxyJump` is
  taken. The Go host says nothing.
- A saved secret does not follow a change. Without a new secret in the same `Save`, the stored and the held one are
  dropped when the authentication method changes; for a password also when the host, port, user or jump changes;
  for a key file also when its path changes (a passphrase goes to no server, so a new address keeps it). The
  answer says `has_secret=false`. The Go host keeps them.
- A `Delete` that clears the jump of a password configuration drops its stored and held secret in the same change,
  and publishes `config_saved` for it after `config_deleted`.
- All `Include` patterns of one import look at no more than 262,144 directory entries; past that each is
  `include_match_limit`.
- Every `Save` drops a provided secret of the configuration.
- A `Save` that brings a secret writes a record of its own and drops the one before after the commit, so that a
  failed save leaves the old pair. The first record is `ssh.<id>`, a later one `ssh.<id>.<12 characters>`.
- A record can stay unused, sealed and owned by the SSH service: when the host stops between its write and the
  commit, or between the commit and the deletion of the one it replaces; when a deletion fails, as it does after a
  lock (which also refuses a commit that was on its way); and when the Go host saves again, which writes `ssh.<id>`.
  A later save of the same configuration with a secret writes over a record that a failed commit left; a new
  configuration gets a new id, so its record stays.
- The `ssh` event of a change is published by the change, so it is not lost when the caller goes away.

What the library does not do as `golang.org/x/crypto/ssh` does (approved with it):

- Of the old encrypted PEM key formats it opens only RSA with AES-128-CBC. The others are refused as
  `ssh.key_file_invalid` with a message that names `ssh-keygen -p`; a `Test` result carries only the code.
- No DSA host or user keys.
- The host key is checked at the first key exchange of a connection, not at a later one.
- A forwarded connection whose local reader takes nothing holds up every other connection of the same client once
  the 32 messages of its channel are full. After 20 seconds that connection alone is closed. The Go host lets only
  the unread one wait.
- A channel that the server opens toward the client is accepted by the library unless refused: each kind is
  refused here (a session, a forwarded port or socket, the agent, X11), as the Go client does.
- TODO(FUG-671): move to 0.67.x once it has been out some weeks; it checks the host key again on a re-key.

Other differences of the client and the forwards:

- A forwarded channel that the server never answers counts against the 256 connections of its configuration
  until the client ends. The Go host stops counting it after the 15 seconds of the open.
- At most 4 addresses of a host name are tried, within the one 15 second deadline, and at most 64 identities of
  an ssh-agent.
- At most 4 `Test` calls run at once in the host; another is refused with `unavailable` and "too many ssh tests are
  running". The Go host has no bound, so no code of it names this limit.
- A secret held in memory (provided, or kept until a restart) is taken only for what it was given for: the
  authentication method, and for a password the host, port, user and jump, for a passphrase the key file. A `Delete`
  and a `Save` that changes what a client is made from end the `Test` calls that use the configuration.
- A write of which the server takes nothing for 90 seconds ends the connection; keepalives do not run while it
  waits. A waiting write is offered to the socket every 5 seconds, so that a server which reads slowly but steadily
  counts as taking it. Keepalives still apply, and a server that reports its window rarely can still be ended.
  Through a jump, what counts for the target's connection is a window update of the jump's server.
- An accept that fails is tried again after 100 ms; the forward and its connections stay.
- A `@cert-authority` line of `known_hosts` is no host key: no certificate is offered. The Go host compares a
  server's plain key with it.
- When `known_hosts` has only key types that the server does not have, the server's key is still asked for and is
  reported as changed. The Go host fails the handshake.
- Two warnings the Go host does not have: `host_key_differs_from_known_hosts` (a key trusted here passed where
  `known_hosts` has another) and `user_key_signature_sha1` (the server accepted an RSA user key with an `ssh-rsa`
  signature, because it did not say that it takes SHA-2; a key it refused is not said).
- A forward is a port on 127.0.0.1, as on the Go host: every user of the machine can connect to it while it is
  open, not only processes of the user. What is behind it asks for its own credentials.

## The host log of `fugue-hostd` (FUG-561)

As the Go host, `fugue-hostd` writes each line to stderr as it comes, at the same levels. Unlike it,
it bounds the file:

- When its stderr is `<data_dir>/logs/host-<n>.log`, the host starts `host-<n+1>.log` (the next free
  number, 0600, no link followed, in a directory that is its own with mode 0700) before a file would
  pass 20 MiB less 64 KiB, and points stdout and stderr at it, so a panic line goes to the current
  file. Nothing the host starts inherits its stderr. With stderr on anything else (a terminal, a
  pipe, another file) there is no rotation.
- A panic line is written past the logger. It counts at the next line the host logs: a host that
  only panicked, and logged nothing, would pass the 64 KiB kept free.
- A host holds a `flock` on the file it writes to. The host and the launcher remove the oldest logs
  down to five and pass over a held one, so two hosts never write in one file or remove the other's.
  An old host that starts a file while it drains takes the highest number. A host of an earlier
  build holds no lock. A file an earlier build left over 20 MiB stays until it is the oldest.
- A full disk loses lines. When a file is full and no other can be made (the directory was
  replaced, or its mode changed), lines are dropped until one can; a panic line still reaches the
  full file. A removed file or directory is made again.
