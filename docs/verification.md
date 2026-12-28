# Verification Registry

Seeded registry of stage A verification IDs (spec item F3.6a, `verification §1–2, §5–6`).
The stage A prefixes of `verification §2` are seeded (`Q-81`, FUG-54); the other prefixes of
`verification §2` join when their stage-A parts are settled. Each row's status reflects only whether its named evidence already
exists on `main` (`V-05`).

## Seeded prefixes

| Prefix | Source | Count |
| --- | --- | --- |
| `VR-E` | `vendor-runtime §15` | 14 |
| `TR-E` | `transcript §9` | 9 |
| `DA-E` | `desktop-app §10` | 8 |
| `A-E` | `activation §5` | 10 |
| `A-S` | `activation §6` | 3 |
| `OR-E` | `orchestration §15` | 22 |
| `S-E` | `storage-security §10` | 13 |
| `I-E` | `interaction §11` | 11 |
| `HA-E` | `host-api §10` | 9 |
| `CL-E` | `cli §9` | 12 |
| `FE-E` | `file-editor §8` | 14 |
| `SSH-E` | `ssh §14` | 17 |
| `UIA-E` | `agent-ui §12` | 17 |
| `API-E` | `api-client §17` | 14 |
| `ARGO-E` | `argocd §15` | 24 |

## Not in stage A

| ID | Reason |
| --- | --- |
| `A-E04` | Gate C (`activation §5`: invariant checker SM-01 to SM-12 on the native kernel, moved to C in v0.17; the kernel has no production caller in stage A) |
| `A-E07` | Gate C (`activation §5`: sandbox smoke with the three presets, moved to C in v0.18; the per-session sandbox jail is stage C, FUG-26) |
| `A-E09` | Gate C (`activation §5`: OpenAI spike `model-adapter §11.7` and ChatGPT login with a real account, moved to C in v0.14) |
| `VR-E12` | Gate C (`vendor-runtime §15`: GLM through Claude Code via Z.ai) |
| `S-E02` | Gate C (`storage-security §10`: read-back after a driver error around COMMIT; the execution store `exec_*` has no production caller in stage A) |
| `S-E06` | Gate C (`storage-security §10`: execution store codec conflicts and receipts) |
| `S-E10` | Gate C (`storage-security §10`: active-time tranches of long runs, execution store only) |
| `S-E11` | Gate C (`storage-security §10`: metadata-only dedup cancel and `CloseRunWithoutPayload`, execution store only) |
| `S-E12` | Gate C (`storage-security §10`: `exec_context_decisions` context chain, execution store only) |
| `CL-E05` | Gate C (`cli §9`: teatest golden tests of the TUI; the client CLI/TUI is stage C) |
| `CL-E06` | Gate C (`cli §9`: TUI key table) |
| `CL-E07` | Gate C (`cli §9`: TUI scrollback and live area) |
| `CL-E08` | Gate C (`cli §9`: English UI strings in `internal/tui`) |
| `CL-E10` | Gate C (`cli §9`: `fugue run` with `--on-approval` and `--detach`) |
| `CL-E11` | Gate C (`cli §9`: password through hidden input or `--password-stdin`) |
| `CL-E12` | Gate C (`cli §9`: TUI display and exit code for every row of `cli §6`) |

## Registry

| ID | Source | Gate | Tier | Evidence | Status |
| --- | --- | --- | --- | --- | --- |
| `VR-E01` | `vendor-runtime §15` | `release` | `pr` | `TestVRE01ClaudeFixturesReplayToGoldenTranscript` | `Done` |
| `VR-E02` | `vendor-runtime §15` | `release` | `pr` | `TestVRE02CodexFixturesReplayToGoldenTranscript`, `TestCodexDecodersMatchThePinnedSchema` | `Done` |
| `VR-E03` | `vendor-runtime §15` | `release` | `pr` | `TestVRE03AgyFixturesReplayToGoldenTranscript`, `TestAgyHandshakeMatchesThePinnedCapabilities` | `Done` |
| `VR-E04` | `vendor-runtime §15` | `release` | `live` | Real-account approval relay for Claude, Codex, and agy (F9.6–F9.8) | `Not started` |
| `VR-E05` | `vendor-runtime §15` | `release` | `pr` | `TestStopOrderImmediateInterrupt`, `TestStopOrderEscalatesToSigint`, `TestStopOrderEscalatesToSigterm`, `TestStopOrderEscalatesToSigkill`, `TestStopKillsGroupMembersAfterLeaderExits`, `TestStopCleansAllDescendantsIncludingSetsidGrandchild`, `TestLinuxCgroupStopProofAndFallback`, `TestCodexStopKillsASetsidChildTree`, `TestAgyStopKillsTheProcessTree` | `Done` |
| `VR-E06` | `vendor-runtime §15` | `release` | `pr` | `TestVRE06HostCrashDuringTurnMarksDetachedAndUnknown`, `TestRecoveryDetachesSessionsAndMarksOpenTurnsUnknown`, `TestReapRefusesMismatchedStartTime` | `Done` |
| `VR-E07` | `vendor-runtime §15` | `release` | `pr` | `TestAgyShellCommandGoesThroughRequestPermissionAndRunsWhenAllowed`, `TestAgyPermissionRelaysVerbatimWithItsOptionsAndIsAnsweredOnce`, `TestFugueNeverAnswersAnAgyPermissionRequestInAnyMode`, `TestAgyRetriedPermissionReplaysTheSameResponse`, `TestAgyPermissionResponseMatchesTheACPSpecShape` | `Done` |
| `VR-E08` | `vendor-runtime §15` | `release` | `pr` | `TestUnknownEventsBecomeUnsupportedNoticesWithRawRef`, `TestAnyVersionProbesOkWithoutAWarning`, `TestVendorProbeLogsOneInfoAndNoVersionWarning`, `TestCodexUnknownNotificationsBecomeUnsupportedNoticesWithRawRef`, `TestAnyVersionProbesAndStartsWithoutAWarning`, `TestAgyUnknownUpdatesBecomeUnsupportedNoticesWithRawRef`, `TestAgyAnyVersionProbesAsReported`, `TestAccountsCheckMissingCLIIsNotInstalledForThatVendorOnly`, `TestProbeVendorsReportsEachVendorAndOneMissingCLIDoesNotFailTheRest` | `Done` |
| `VR-E09` | `vendor-runtime §15` | `release` | `pr` | `TestEnvFilterAllowlistAndForcedDumbTerm`, `TestNoVendorCredentialAccess`, `TestProbeEnvIsAllowlistedWithoutHostSecrets`, `TestSessionEnvIsAllowlistedWithoutHostSecrets`, `TestCodexProbeEnvIsAllowlistedWithoutHostSecrets`, `TestCodexSessionEnvIsAllowlistedWithoutHostSecrets`, `TestAgyProbeEnvIsAllowlistedWithoutHostSecrets`, `TestAgySessionEnvIsAllowlistedWithoutHostSecrets` | `Done` |
| `VR-E10` | `vendor-runtime §15` | `release` | `pr` | `TestSlashCommandListHidesTerminalCommandsInVendorOrder`, `TestCodexSlashTableRunsTheMeasuredRPCs`, `TestAgySlashListHidesTerminalCommands`, `TestListCommandsHidesTerminalCommandsAndListsTheFugueGroup`, `TestFugueCommandsNeverReachTheVendor`, `TestFugueNamespaceNeverReachesCodex`, `TestFugueNamespaceNeverReachesAgy` | `Done` |
| `VR-E11` | `vendor-runtime §15` | `release` | `pr` | `TestVRE11VaultLockInterruptsAndWaitsWithoutPlaintext`, `TestProtectedEventsAndVaultLock` | `Done` |
| `VR-E13` | `vendor-runtime §15` | `release` | `pr` | `TestFugueToolFromVendorSessionGoesThroughDecide`, `TestFugueToolFromCodexSessionGoesThroughDecide`, `TestFugueToolFromAgySessionGoesThroughDecide`, `TestProductionWiringHonoursTheEnvTagHardRule` | `Done` |
| `VR-E14` | `vendor-runtime §15` | `release` | `pr` | Per-turn git guard diff checks `GG-E01`–`GG-E05` (FUG-48, FUG-49, FUG-50): `GG-E01` `TestVRE14GGE01ShellChangeAppearsInTurnDiff`; `GG-E02` `TestVRE14GGE02UserGitUntouchedAndNoGitDirectoryWorks`; `GG-E03` `TestVRE14GGE03SnapshotTimeoutIsUnavailableAndTurnCompletes`, `TestVRE14GGE03SnapshotFailureIsUnavailableAndTurnCompletes` `TestVRE14TurnDiffsOutliveTheSessionTurnQuota`, `TestVRE14SnapshotRecordsAreReleasedAfterTurnsAndSession`, `TestVRE14TurnDuringWarmUpWaitsAndGetsACorrectStartSnapshot` (long sessions, bounded journal, warm-up) and the 100 thousand file timing spike in `internal/perf/turn_snapshot_test.go` (nightly `perf` tag, outside the registry check). `GG-E05` (FUG-50, end-of-turn secret scan) `TestVRE14GGE05PlantedSecretInAddedLinesRaisesMaskedNotice` (value absent from the database file, logs and metadata), `TestVRE14GGE05RemovedAndUnchangedSecretsDoNotTrigger`, `TestVRE14GGE05NoHitRaisesNoNotice`, `TestVRE14GGE05AboveTheScanCapScansTheHeadAndSaysIncomplete`, `TestVRE14GGE05ScanFailureKeepsHitsAndTheTurnCompletes`, `TestVRE14GGE05ShortValueShowsRuleOnly`, `TestVRE14GGE05NoticeMetadataAllowlistHoldsCountsOnly`. `GG-E04` (overlap) `TestVRE14GGE04OverlappingTurnsOnOneDirectoryAreBothOverlapped`, `TestVRE14GGE04TurnNestedInsideAnotherMarksBoth`, `TestVRE14GGE04SequentialTurnsAreNotOverlapped`, `TestVRE14GGE04DifferentDirectoriesAreNotOverlapped`, `TestVRE14GGE04SessionClosedMidTurnReleasesItsRegistryEntry`, `TestVRE14GGE04ConcurrentTurnsKeepTheRegistryRaceFree` | `Done` |
| `TR-E01` | `transcript §9` | `release` | `pr` | `TestVRE01ClaudeFixturesReplayToGoldenTranscript`, `TestVRE02CodexFixturesReplayToGoldenTranscript`, `TestVRE03AgyFixturesReplayToGoldenTranscript` | `Done` |
| `TR-E02` | `transcript §9` | `release` | `pr` | `TestUnsupportedEventBecomesNoticeWithRawRef`, `TestRepeatedUnsupportedEventUpdatesSingleNoticeWithCountAndLogsDebug`, `TestHookStartedAndResponseBecomeOneNoticeWithTheOutput`, `TestStatusNoticeAndActivityTransitions` (FUG-167: the known auxiliary events are adapted, not dropped) | `Done` |
| `TR-E03` | `transcript §9` | `release` | `pr` | `TestTranscriptReconnectAfterLostDeltaGetsOpenItemsAndFinalDurableState` | `Done` |
| `TR-E04` | `transcript §9` | `release` | `pr` | `TestTranscriptAndRawPayloadNeverAppearInVendorColumns`, `TestMetadataTypesHoldNoContentStrings` | `Done` |
| `TR-E05` | `transcript §9` | `release` | `pr` | `TestTranscriptPageIsStableAcrossPagesWithoutDuplicatesOrGaps` | `Done` |
| `TR-E06` | `transcript §9` | `release` | `pr` | `TestOversizedItemsShowTruncatedViewsAndKeepFullContent` | `Done` |
| `TR-E07` | `transcript §9` | `release` | `pr` | `TestStorageFitKeepsHeadAndTailWithinLimit`, `TestOversizedContentAndRawAreStoredHeadAndTailWithFlags` | `Done` |
| `TR-E08` | `transcript §9` | `release` | `pr` | `TestViewsRedactBeforeTruncating`, `TestSecretsAreMaskedInPageItemSnapshotAndDeltaAndStoredPayloadIsOriginal` | `Done` |
| `TR-E09` | `transcript §9` | `release` | `pr` | `TestStreamPartialStreamsThinkingAsReasoningUnderTheRecordedItemID`, `TestStreamPartialAccumulatesReasoningUnderTheRecordedItemID`, `TestStreamPartialAccumulatesThoughtsAsReasoning`, `TestSharedTranscriptVaultSuite`, `TestTranscriptDeltaTopicPayloadsMatchRPCViewMapping` | `Done` |
| `DA-E01` | `desktop-app §10` | `release` | `live` | Ubuntu performance thresholds live record (F10.4) | `Not started` |
| `DA-E02` | `desktop-app §10` | `release` | `live` | `quality/records/DA-E02/2026-12-04-linux.json` (Ubuntu Wayland and X11, Telex over IBus). The owner checked the macOS IME by hand on 2026-12-04 and decided no macOS record is needed (FUG-150) | `Done` |
| `DA-E03` | `desktop-app §10` | `release` | `pr` | `desktop/src/renderer/modules/session/markdown/markdown.test.ts`, `desktop/e2e/session-transcript.spec.ts` (`DA-E03` prose, lists, table, tabbed code block, link; light/dark 100%/125%). Status stays `In progress` until `TestVerificationEvidence` tracks Electron specs | `In progress` |
| `DA-E04` | `desktop-app §10` | `release` | `pr` | `desktop/src/renderer/rpc/hostConnection.test.ts` (`HostConnectionManager (DA-E04)`), `desktop/src/renderer/data/transcript.integration.test.ts` (reconnect cursor catch-up and `resync_required`). Status stays `In progress` until `TestVerificationEvidence` tracks Electron tests | `In progress` |
| `DA-E05` | `desktop-app §10` | `release` | `pr` | `desktop/src/renderer/data/failureModel.test.ts`, `desktop/src/renderer/data/failure.integration.test.ts`, `desktop/e2e/failure-ux.spec.ts` (host down/incompatible/data_dir_in_use/store_unsupported, vendor CLI missing/needs_login, detached session Resume/Close, unknown task Continue/Keep diff/Cancel, paused account verbatim reset, vault locked; light/dark 100%/125% shots). Status stays `In progress` until `TestVerificationEvidence` tracks Electron specs | `In progress` |
| `DA-E06` | `desktop-app §10` | `release` | `pr` | `TestCoreNeverImportsDesktop`, `desktop/src/shared/allowlist.test.ts` (every command passes the `hostlink` allowlist, desktop-shell ES-05) | `Done` |
| `DA-E07` | `desktop-app §10` | `release` | `pr` | `desktop/src/renderer/data/proposalModel.test.ts`, `desktop/src/renderer/data/teamTreeModel.test.ts` (`reuseView`), `desktop/src/renderer/data/team.integration.test.ts`, `desktop/e2e/team-proposal.spec.ts`, `desktop/e2e/team-board.spec.ts` (FUG-147). Status stays `In progress` until `TestVerificationEvidence` tracks Electron specs | `In progress` |
| `DA-E08` | `desktop-app §10` | `release` | `pr` | `desktop/src/main/hostLifecycle.test.ts` (`HostLifecycle autostart and readiness wait (DA-07, DA-E08)`), `desktop/src/main/background.test.ts` (`BackgroundController`), `desktop/src/main/closeGuard.test.ts` (`CloseGuard (DA-07, DA-E08)`), `TestServeExitsAfterLastLeaseIdleGrace` | `Done` |
| `A-E01` | `activation §5` | `release` | `pr` | Gates G-01 to G-06 closed with the stage A evidence of `activation §5` v0.17 (native-only parts moved to C). G-01: `DA-E06`, `HA-E06` (`Done`). G-02: `A-E03`, `A-E06`, `VR-E06`, `OR-E09` (`Done`). G-03: `TR-E04`, `TR-E08`, `VR-E11`, `S-E01`, `S-E03`, `S-E04`, `S-E05`, `S-E08`, `S-E09`, `S-E13` (`Done`, stage A parts); `S-E07` (`Done`). G-04: `VR-E01` to `VR-E03`, `VR-E09`, `VR-E13`, `OR-E10`, `OR-E11` (`Done`), `VR-E04` (`Not started`, live). G-05: `DA-E05`, `VR-E13`, `I-E01` to `I-E11` (`Done`); `VR-E04` (`Not started`, live). G-06: `HA-E05`, `A-E08` (`Done`). The row stays `In progress` until every listed item is `Done` | `In progress` |
| `A-E02` | `activation §5` | `release` | `pr` | Headless validation criteria (`decisions-and-validation`) met on stage A code (`activation §5` v0.16 and v0.17): real `fugue serve` with a fake vendor CLI replaying fixtures, deterministic clock and fault injection. Evidence families: `VR-E01` to `VR-E03`, `VR-E05`, `VR-E06`, `VR-E08`, `VR-E11` (`Done`); `TR-E01` to `TR-E03` (`Done`); `DA-E04`, `DA-E05`, `DA-E08` (`Done`); `A-E06` (`Done`); `OR-E02`, `OR-E07` to `OR-E09`, `S-E07` and `S-E08` (`Done`). `activation §5` names `S-E11`, but `storage-security §10` marks it stage C (execution store only), so it is not listed here. VC split (`decisions-and-validation` v0.14, FUG-39): stage A groups `VC-13`, `VC-19`, `VC-23`, `VC-25`, `VC-29` to `VC-31` and the stage A parts of `VC-05` to `VC-11`, `VC-14`, `VC-15`, `VC-17`, `VC-18`, `VC-22`, `VC-26`, `VC-28` rest on `VR-E05`, `VR-E06`, `VR-E11`, `VR-E13`, `S-E01`, `S-E07`, `S-E08`, `HA-E01`, `HA-E03`, `HA-E05`, `CL-E03`, `CL-E04`, `I-E01`, `I-E02`, `I-E04` to `I-E07`, `I-E09`, `OR-E07`, `OR-E09`, `OR-E16`, `A-E06` (`Done`) and `A-E05` (`Done`, FUG-63); `VC-01` to `VC-04`, `VC-12`, `VC-16`, `VC-20`, `VC-21`, `VC-24`, `VC-27`, `VC-32` are stage C. Headless runs over a real `fugue serve` with a fake vendor CLI, deterministic clock and injected faults include `TestCrashPointVendorTurnActiveRecovery`, `TestVRE06HostCrashDuringTurnMarksDetachedAndUnknown`, `TestFailureUXQuotaExhaustedMidTurnRecordsTheFailureOverARealHost` and `TestFailureUXUnknownTaskNoticeAndRecoveryDecisionsOverARealHost` | `Done` |
| `A-E03` | `activation §5` | `release` | `nightly` | `task release-check` runs `task probes` (`fuguegate probes`), which applies each patch and requires its declared tests to fail (combined probe set, `activation §5` v0.15): `quality/probes/01-vault-fail-open.patch`, `quality/probes/02-session-principal-escalation.patch`, `quality/probes/03-vendor-auto-approve-bypass.patch`, `quality/probes/04-decide-hard-rule-bypass.patch`, `quality/probes/05-team-write-scope-bypass.patch`, `quality/probes/06-workspace-path-traversal.patch`, `quality/probes/07-vendor-session-sequence-cas.patch`, `quality/probes/08-team-sequence-cas.patch`, `quality/probes/09-appstate-revision-cas.patch`, `quality/probes/10-stale-interaction-incarnation.patch`, `quality/probes/11-delegator-authority-bypass.patch`, `quality/probes/12-restart-requeues-unknown-tasks.patch`, `quality/probes/13-restart-leaves-open-turns.patch`, `quality/probes/14-retry-unknown-task.patch`, `quality/probes/15-close-without-stop-proof-recorded-proved.patch`, `quality/probes/16-unproved-stop-releases-peer-owner.patch`, `quality/probes/17-signal-result-claims-stop-proof.patch` | `Done` |
| `A-E05` | `activation §5` | `release` | `pr` | Stage A rows of `activation §3` (v0.18; the `Waiting(recovery_admission)`, `Interrupted(effect_unknown)`, `payload_unavailable`, run context selection and ChatGPT plan and login rows are stage C) over a real host with a fake vendor CLI. Host connection lost: `desktop/src/renderer/rpc/hostConnection.test.ts` (`HostConnectionManager (DA-E04)`), banner pending. Data directory held: `TestServeRefusesAHeldDataDirectoryTypedWithTheInUseExit`, `desktop/src/main/hostLifecycle.test.ts` (`data_dir_in_use`), banner pending. Unsupported schema or protocol: `TestServeRefusesANewerSchemaTypedWithTheUnsupportedExit`, `desktop/src/main/hostLifecycle.test.ts` (`store_unsupported`), `desktop/src/renderer/rpc/hostConnection.test.ts` (`incompatible` freeze), banners pending. Task unknown and result gate refusal (FUG-52): `TestFailureUXUnknownTaskNoticeAndRecoveryDecisionsOverARealHost` (real restart, delegator notice, resume, keep_diff, cancel), `TestFailureUXResultGateRefusalSurfacesOverARealHost`. Run budget (split): `TestFailureUXTeamBudgetRefusesAnOversizedProposalOverARealHost`, `TestFailureUXTeamDeadlineBudgetWaitsForADecisionOverARealHost`. Quota wait (split, team task queued by the gate): `TestFailureUXQuotaGateQueuesATeamTaskOverARealHost`. Worker wait (split, team task queued by the session cap): `TestFailureUXSessionCapQueuesATeamTaskOverARealHost`. Paused vendor account (the account read model names `resets_at`, a team task waits in queued and starts at the reset): `TestFailureUXPausedAccountHoldsAStartUntilItResetsOverARealHost`. Vendor quota exhausted mid-turn (turn failed with failure code `quota`, account paused, session usable again): `TestFailureUXQuotaExhaustedMidTurnRecordsTheFailureOverARealHost`. No client attached (`interaction` I-07: the request waits and nothing is approved or started): `TestFailureUXHeadlessHostNeverAutoApprovesOverARealHost`; the headless `unavailable` resolution is unit evidence (`TestOnlyHeadlessResolvesUnavailableWhileNilResponderWaits`, I-E10) because stage A `fugue serve` has no headless mode. Vendor sessions do not wait (`activation §3`): over the cap a start is refused `vendor.capacity` (`TestVendorCapacityRejectsThirdStart`, FUG-55), out of quota the turn fails `failed(quota)` (the mid-turn test above). Vault locked, CLI missing/logged out/version, session detached/turn unknown, hung worker without stop proof, and client-side failure UX banners: Gio evidence removed 2026-12-02; Electron evidence pending (FUG-145..149) | `In progress` |
| `A-E06` | `activation §5` | `release` | `pr` | Crash points in `cmd/fugue/crash_recovery_test.go`: `TestCrashPointVendorTurnActiveRecovery` (streaming vendor turn), `TestCrashPointInteractionCardPendingRecovery` (pending approval), `TestCrashPointTeamTaskCommittedRecovery` (unknown commit: the task-branch commit exists, the report event does not), `TestCrashPointTeamTaskRunningRecovery` (running task), `TestCrashPointTeamMergeAfterFFRecovery` (merge queue). The tests run on Linux in the PR `test` job and on macOS in the nightly `test-macos` and the tag build, not in PR runs unless platform-specific files change | `Done` |
| `A-E08` | `activation §5` | `release` | `nightly` | Stage A has no `Waiting(recovery_admission)` (native kernel, stage C); the equivalent is a vendor session `detached` with its open turn `unknown`, not replayed, and the transcript still readable. Upgrade drill: `TestUpgradeDrillSameBuildResumesRecovery` (kill mid-run, restart), and in the nightly `drill` job (`task drill`) the same kill with an old build from the merge-base (or the previous schema generation) resumed by the HEAD build. Downgrade drill: `TestDowngradeDrillRefusesNewerSchemaWithoutAppending` (synthetic newer schema: typed `failed_precondition`, no socket, host incarnation unchanged), `TestOpenStoreRefusesNewerSchemaWithoutWriting`, and in the nightly job the old build refusing the new data directory | `Done` |
| `A-E10` | `activation §5` | `release` | `release` | Release-gate evidence of vendor-runtime, transcript, orchestration and desktop-app all passing | `Not started` |
| `A-S01` | `activation §6` | `stable` | `live` | Recovery drill live records (>= 20 kills, >= 5 on macOS) | `Not started` |
| `A-S02` | `activation §6` | `stable` | `live` | Safety live record (0 SM violations, 0 double-dispatch, 0 unexplained `Interrupted`) | `Not started` |
| `A-S03` | `activation §6` | `stable` | `live` | Prompt-to-vendor-stdin latency live records (p50 <= 100 ms, p95 <= 300 ms) | `Not started` |
| `OR-E01` | `orchestration §15` | `release` | `live` | Linux swarm drill live record (8 agents: RAM, CPU, UI responsiveness; tune the `§7` defaults) | `Not started` |
| `OR-E02` | `orchestration §15` | `release` | `pr` | `TestTaskStartReturnsImmediatelyAndTheDelegatorIsWokenOnce`, `TestOneDigestForAGroupOfTasks`, `TestDigestWaitsThirtySecondsOrTheWholeDependencyGroup` | `Done` |
| `OR-E03` | `orchestration §15` | `release` | `pr` | `TestWrongOutputSchemaKeepsTheResultWithSchemaValidFalse`, `TestValidateOutputAgainstSchema` | `Done` |
| `OR-E04` | `orchestration §15` | `release` | `pr` | `TestWriteScopeBouncesOnceThenFails`, `TestWriteScopeEdgeCasesAndUnconfiguredGate` | `Done` |
| `OR-E05` | `orchestration §15` | `release` | `pr` | `TestMergeQueueSerializesAndRebasesTheSecondTask`, `TestRebaseConflictAbortsCleanlyAndListsFiles` | `Done` |
| `OR-E06` | `orchestration §15` | `release` | `pr` | `TestParallelWorktreesNoRefLockLeak`, `TestPerRepoMutexKeysOnCanonicalCommonDir`, `TestRefLockErrorRetriesThreeTimesWithBackoff`, `TestRefLockExhaustionReturnsTypedUnavailable` | `Done` |
| `OR-E07` | `orchestration §15` | `release` | `pr` | `TestQuotaGateBlocksTasksAboveEightyFivePercent`, `TestPausedAccountReopensAtResetsAtAndDispatchesQueuedTasks` | `Done` |
| `OR-E08` | `orchestration §15` | `release` | `pr` | `TestTaskTurnFailureQuotaAndAuthNotifiesDelegator`, `TestQuotaExhaustionReassignsTaskToAnotherAccountWithDiffAndSummary`, `TestQuotaExhaustionWithoutAnotherAccountFailsTaskAndNotifiesDelegator` | `Done` |
| `OR-E09` | `orchestration §15` | `release` | `pr` | `TestHostRestartLeavesRunningTasksUnknownAndNotifiesDelegator`, `TestHostStartRecoversRunningTeamTasksAsUnknown`, `TestRestartMarksRunningTasksUnknownAndNeverReruns`, `TestCrashPointTeamTaskRunningRecovery` | `Done` |
| `OR-E10` | `orchestration §15` | `release` | `pr` | `TestMemberCannotCallDelegationTools`, `TestMemberTokenCannotOpenALeadTool`, `TestTeamManagerCannotDelegateOutsideItsPart` | `Done` |
| `OR-E11` | `orchestration §15` | `release` | `pr` | `TestChecksRunThroughPolicyAndHeavySemaphore` | `Done` |
| `OR-E12` | `orchestration §15` | `stable` | `live` | Live record of a real team (Claude lead, Codex and agy managers and members) on a real repository through merge | `Not started` |
| `OR-E13` | `orchestration §15` | `release` | `pr` | `TestNoTaskStartsBeforeApproval`, `TestEditedModelIsTheTaskModel`, `TestApprovedPlanAndChangeListAreDeliveredToTheProposingSession`, `TestSoloKeepsTheSessionSolo` | `Done` |
| `OR-E14` | `orchestration §15` | `release` | `pr` | `TestMemberPermissionRequestReachesTheUserInboxWithoutAMailboxMessage`, `TestParentQuestionReachesOnlyTheDirectDelegator` | `Done` |
| `OR-E15` | `orchestration §15` | `release` | `pr` | `TestLeadLoadWithFakeVendorsStaysUnderTheWakeBound` | `Done` |
| `OR-E16` | `orchestration §15` | `release` | `pr` | `TestRetryRunsAFailedTaskAgainTwiceWithoutApproval`, `TestThirdRetryNeedsAmend`, `TestAmendNeedsTheUserForANewRoleOrMoreAgents` | `Done` |
| `OR-E17` | `orchestration §15` | `release` | `pr` | `TestLayeredIntegrationNeverTouchesTheTargetBranch`, `TestFinalReviewMergesTeamBranchOnlyAfterUserApproval` | `Done` |
| `OR-E18` | `orchestration §15` | `release` | `pr` | `TestDependentTaskStartsOnlyAfterItsDependenciesAreDone`, `TestDependentReceivesSummariesAndReadAccessToTheResults` | `Done` |
| `OR-E19` | `orchestration §15` | `release` | `pr` | `TestChannelProjectsTeamEventsIntoNumberedThreads`, `TestChannelRetryAttemptsShareOneThread`, `TestTeamReadScopesByRoleAndPagesBothWays`, `TestAgentsNeverReceiveTheChannelStream` | `Done` |
| `OR-E20` | `orchestration §15` | `release` | `pr` | `TestSiblingSendOnlyToSameDelegatorAndCapped` | `Done` |
| `OR-E21` | `orchestration §15` | `release` | `pr` | `TestCrossReviewBundlesWithOCRAndVerifiesPositions`, `TestCrossReviewFallsBackWithoutOCR`, `TestConformanceFixturesAndUnsupportedSchema` | `Done` |
| `OR-E22` | `orchestration §15` | `release` | `pr` | `TestReparentedTaskRebasesOntoTheTeamBranch`, `TestManagerCancelRecoversByReparentingLiveChildren` | `Done` |
| `S-E01` | `storage-security §10` | `release` | `pr` | `TestMidCommitFailureRollsBackPayloadEventAndProjection`, `TestAppendBatchCommitsContiguousSequencesAtomically`, `TestTeamStoreAppendIsContiguousAndProjectionIsAtomic`. Stage A part only (vendor store: event, payload, projection); the `exec_*` receipt and admission part is stage C. A fault between every write step (sequence, payload, event, projection, commit) and inside a batch: `TestStorageEvidenceSE01FaultBetweenEveryWriteStep`, `TestStorageEvidenceSE01BatchFaultLeavesNoEvent` | `Done` |
| `S-E03` | `storage-security §10` | `release` | `pr` | `TestOpenRestrictsPermissionsAndSetsDurabilityPragmas`, `TestVerifyPragmasRejectsWrongJournalModeSynchronousAndForeignKeys`, `TestSQLiteDoesNotCreateUnprotectedWALSidecars` | `Done` |
| `S-E04` | `storage-security §10` | `release` | `pr` | `TestTeamStoreAppendIsContiguousAndProjectionIsAtomic`, `TestPurgeRollbackPreservesPayloadAndPermanentPurgeRevokesIt`. Stage A part only (`vendor_*` tables); the `exec_*` part is stage C. Triggers and single-session purge: `TestStorageEvidenceSE04TriggersBlockMutationOutsidePurge`, `TestStorageEvidenceSE04PurgeRemovesExactlyOneSession` | `Done` |
| `S-E05` | `storage-security §10` | `release` | `pr` | `TestPurgeRollbackPreservesPayloadAndPermanentPurgeRevokesIt`, `TestCacheCopiesKeysAndShredsOnPurge`, `TestAmbiguousPurgeBarrierBlocksEveryWrite`. Stage A part only (`vendor_session_keys`); the `exec_session_keys` part is stage C. Database file and sidecar scan for the wrapped key after a purge: `TestStorageEvidenceSE05PurgedWrappedKeyAbsentFromDatabaseFiles` | `Done` |
| `S-E07` | `storage-security §10` | `release` | `pr` | `TestObserveReturnsTheSnapshotAndEveryLaterTransitionInOrder`, `TestASlowSubscriberIsMarkedLaggingAndResyncs`, `TestNothingSucceedsAfterLockReturnsWhileWorkIsInFlight`, `TestProtectedEventsAndVaultLock`, `TestOpenPayloadAndReadItemFailClosedWhenVaultLocked`, `TestHostRecoveryOfProtectedWorkWaitsForTheUnlock`, `TestHeadlessHostLockBetweenConsumeStepsFailsClosedWithoutPlaintext` | `Done` |
| `S-E08` | `storage-security §10` | `release` | `pr` | `TestTwoProcessesCannotHoldTheDataDirectoryLock`, `TestPathAliasesAndSymlinksContendOnTheSameLock`, `TestCrashReleasesTheLockAndAdvancesHostIncarnation`, `TestNetworkFilesystemIsRejected` | `Done` |
| `S-E09` | `storage-security §10` | `release` | `pr` | `TestPayloadAndSessionLimits`, `TestOversizedContentAndRawAreStoredHeadAndTailWithFlags`. Stage A part only (payload 1 MiB, session 1 GiB on the vendor store); the 64 MiB run limit is stage C. Typed failures (`invalid_argument` over 1 MiB, `failed_precondition` over the session budget): `TestStorageEvidenceSE09PayloadLimitFailsTyped`, `TestStorageEvidenceSE09SessionLimitFailsTyped` | `Done` |
| `S-E13` | `storage-security §10` | `release` | `pr` | `TestTableOwnership`. Stage A part only (vendor store tables and `exec_host` have an owner); the `exec_` prefix of the execution store is stage C | `Done` |
| `I-E01` | `interaction §11` | `release` | `pr` | `TestIE01DecideTableAllCombinations`. Stage A: Fugue MCP tools and `checks`; native tools are stage C | `Done` |
| `I-E02` | `interaction §11` | `release` | `pr` | `TestIE02HardRuleAtFullAndPlanModeRefusal`, `TestFugueToolFromVendorSessionGoesThroughDecide`, `TestProductionWiringHonoursTheEnvTagHardRule`. Stage A: Fugue MCP tools and `checks` (`VR-E13`); native tools are stage C | `Done` |
| `I-E03` | `interaction §11` | `release` | `pr` | `TestIE03GrantScopeKeyMatchingAndPolicyRevisionInvalidation`, `TestIE03NilTagPolicyNeverKeysTargetGrants`. Stage A: `grantScopeKey` of Fugue MCP tools; the native `grantScope` is stage C | `Done` |
| `I-E04` | `interaction §11` | `release` | `pr` | `TestIE04DefaultRuleGroups`, `TestIE04AntiBypass`, `TestIE04WorkspaceAllowOnlyExact`, `TestIE04UnparsableAsksInAuto`, `TestIE04TagConfirmationViaRegistry`, `TestChecksRunThroughPolicyAndHeavySemaphore`. Stage A: `checks` commands; the `shell` tool is stage C | `Done` |
| `I-E05` | `interaction §11` | `release` | `pr` | `TestAnOldRequestCannotBeAnsweredAfterRestart`, `TestCrashPointInteractionCardPendingRecovery`, `TestVRE06HostCrashDuringTurnMarksDetachedAndUnknown`. Stage A: a host restart drops requests, grants and unclaimed receipts (`§4.3`), vendor sessions follow `VR-E06`; `ToolCheckReset` is stage C | `Done` |
| `I-E06` | `interaction §11` | `release` | `pr` | `TestIE06VaultLockFailsClosedBetweenAnswerAndClaimOrDelivery`, `TestVRE11VaultLockInterruptsAndWaitsWithoutPlaintext`, `TestSessionToolConfirmationFailsClosedWhileVaultLocked` | `Done` |
| `I-E07` | `interaction §11` | `release` | `pr` | `TestIE07RequestSurvivesClientReconnectInSnapshot`, `TestIE07TwoClientsAnsweringAtOnceExactlyOneIsAccepted`, `TestIE07DuplicateCommandIDReturnsTheSameResult` | `Done` |
| `I-E08` | `interaction §11` | `release` | `pr` | `TestIE08AuditAndErrorsNeverContainRequestContent`, `TestIE08ResolvedEventAndErrorsContainNoContent` | `Done` |
| `I-E09` | `interaction §11` | `release` | `pr` | `TestInvalidEnumsAndPolicyConflicts`. Stage A: a stale policy revision is rejected (vendor session mode); an already `Ready` tool is stage C | `Done` |
| `I-E10` | `interaction §11` | `release` | `nightly` | `TestIE10DecideMutationProbes`. Stage A: `quality/probes/04-decide-hard-rule-bypass.patch` (step 1 of `§3.2`), `quality/probes/18-grant-scope-key-bypass.patch` (`grantScopeKey`), `quality/probes/19-nil-responder-treated-as-headless.patch` (`Responder = nil` treated as headless) | `Done` |
| `I-E11` | `interaction §11` | `release` | `pr` | `TestInteractionListPendingAndTopicCarryFull256KiBDetail`, `TestOversizedRequestContentFailsTyped` | `Done` |
| `HA-E01` | `host-api §10` | `release` | `pr` | `desktop/src/main/hostLifecycle.test.ts` (`HostLifecycle autostart and readiness wait (DA-07, DA-E08)`), `TestSecondServeOnTheSameDataDirectoryFailsTyped`, `TestHostFileFromCrashedHostIsReplacedOnStart`, `desktop/src/renderer/rpc/hostConnection.test.ts` (`HostConnectionManager (DA-E04)`) | `Done` |
| `HA-E02` | `host-api §10` | `release` | `pr` | `TestShortSocketPathStaysInTheDataDirectory`, `TestLongSocketPathFallsBackToTheRuntimeDirectory`, `TestSocketDirectoryAndSocketAreOwnerOnly`, `TestPeerCredentialMismatchIsRejected` | `Done` |
| `HA-E03` | `host-api §10` | `release` | `pr` | `desktop/src/renderer/rpc/hostConnection.test.ts` (`HostConnectionManager (DA-E04)`), `desktop/src/renderer/data/transcript.integration.test.ts` (cursor catch-up, new incarnation, `resync_required`), `TestEphemeralCursorCatchUpFromTheBuffer`, `TestDurableTooOldCursorGetsSnapshot`, `TestDurableSlowClientGetsResyncAndThePublisherNeverBlocks` | `Done` |
| `HA-E04` | `host-api §10` | `release` | `pr` | `TestVendorRetrySameCommandIDReturnsTheSameSession`, `TestIE07DuplicateCommandIDReturnsTheSameResult`, `TestStartSessionRetryAttachesToTheOperationOnARealHost` | `Done` |
| `HA-E05` | `host-api §10` | `release` | `pr` | `TestProtoGate`, `TestDialVersionMismatchIsTyped`, `TestVersionMismatchMessageNamesTheVersions`, `desktop/src/renderer/rpc/hostConnection.test.ts` (freezes on `incompatible` host refusal) | `Done` |
| `HA-E06` | `host-api §10` | `release` | `pr` | `TestNoProtoLeak`, `TestLeaks`, `TestAllowedImporters` | `Done` |
| `HA-E07` | `host-api §10` | `release` | `pr` | `TestAppStateRestoresEveryWindowWhileTheVaultIsLocked`, `TestAppStatePutRejectsAStaleRevision`, `TestAppStateRejectsInvalidOrOversizedDocuments`, `TestAppStateDeniesNonAppPrincipals`, `desktop/src/renderer/frame/layoutDocument.test.ts`, `desktop/src/renderer/data/windowLayout.test.ts`, `desktop/e2e/host-frame.spec.ts` (layout restore and unreadable/higher-schema fallback) | `Done` |
| `HA-E08` | `host-api §10` | `release` | `pr` | `TestChannelHostAPIPagesPostsAndLocksMetadataOnly`, `TestChannelHostAPIDeniesSessionPrincipal` | `Done` |
| `HA-E09` | `host-api §10` | `release` | `pr` | `TestReadWorkspaceFileConfinesToRegisteredRoots`, `TestWorkspaceFileClientMethodsOverRealSocket` | `Done` |
| `CL-E01` | `cli §9` | `release` | `pr` | `desktop/src/main/hostLifecycle.test.ts` (`HostLifecycle autostart and readiness wait (DA-07, DA-E08)`). Stage A, covered by `DA-E08`; status stays `In progress` until `TestVerificationEvidence` tracks Electron tests | `In progress` |
| `CL-E02` | `cli §9` | `release` | `pr` | `TestLeaseZeroArmsGraceShutdown`, `TestNewLeaseInsideGraceCancelsShutdown`, `TestServeExitsAfterLastLeaseIdleGrace`, `TestServeArgumentsSelectOnlyAppIdleGrace`. Stage A, covered by `DA-E08` | `Done` |
| `CL-E03` | `cli §9` | `release` | `pr` | `TestGracefulStopRunsTheF92StopOrderForEverySession`, `TestGracefulDrainCancelsPendingToolApproval`, `TestStartHostDrainsThroughStoreCloseLast`, `TestPausedAccountReopensAtResetsAtAndDispatchesQueuedTasks`, `desktop/src/main/closeGuard.test.ts` (`CloseGuard (DA-07, DA-E08)`), `TestTeamBudgetWaitSurvivesAHostRestart`. Stage A host part only (orderly shutdown, app close prompt per `DA-E08`, quota and budget waits across a restart); the last-TUI prompt is stage C | `Done` |
| `CL-E04` | `cli §9` | `release` | `pr` | `desktop/src/renderer/rpc/hostConnection.test.ts` (freezes on `incompatible` host refusal), `TestDialVersionMismatchIsTyped`. Stage A, covered by `HA-E05`; older-host restart advice: Gio evidence removed 2026-12-02; Electron evidence pending (FUG-145..149) | `In progress` |
| `CL-E09` | `cli §9` | `release` | `pr` | `TestServeExitCodeForSignals`, `TestSecondServeOnTheSameDataDirectoryFailsTyped`, `TestRunUntilStoppedCloseErrorExitsFailure`, `TestServeUsageRejectsUnknownSubcommand`. Stage A part only (`fugue serve` exit codes, `cli §5.2`); the other commands and `--json` are stage C | `Done` |
| `FE-E01` | `file-editor §8` | `release` | `pr` | `TestWriteFileRefusesPathsOutsideWritableRoots`, `TestReadFileReadOnlyReasons`, `TestWriteWorkspaceFileRefusalsUseThePublicCodes`, `TestReadLocalFileRefusesWithTypedCodes` | `Done` |
| `FE-E02` | `file-editor §8` | `release` | `pr` | `TestWriteFilePreservesModeEndingsBOMAndFinalNewline`, `TestMixedLineEndingsRoundTripLosslessly`, `TestWriteFileRefusesAStaleBaseVersion`, `TestWriteFileUnderOneLockLetsOneConcurrentSaveWin`, `TestReplaceAtomicallyLeavesTheOldFileAndNoTemporaryWhenItFails`, `TestWriteWorkspaceFileIsAppOnlyConditionalAndIdempotent`, `TestFileChangedCarriesTheCurrentVersionInTheErrorDetail`, `TestOnlyTheEditorCallsMayUseTheLargerRequestCap` | `Done` |
| `FE-E03` | `file-editor §8` | `release` | `pr` | `TestOpenFilesReportsChangesOfWatchedFilesOnly`, `TestOpenFilesReportsAnotherProcessWriteOnTheRealFileSystem`, `TestOpenFilesWatchesParentDirectoriesOnce`, `TestOpenFilesWatchesTheUnionAndDropsAClosedConnection`, `TestOpenFilesSafetyPollCatchesAMissedEvent`, `TestSetOpenFilesAndTheTopicAreAppOnly`, `TestWorkspaceFilesTopicReportsOpenFilesWithoutContent` | `Done` |
| `FE-E04` | `file-editor §8` | `release` | `pr` | Editor banner and Overwrite flow, Playwright with a fake host, light and dark goldens (renderer issue) | `Not started` |
| `FE-E05` | `file-editor §8` | `release` | `pr` | `TestGoToDefinitionThroughTheHost`, `TestApplyEditFromAServerChangesNoFileThroughTheHost`, `TestDefinitionFiltersWhatTheServerReturns`, `TestApplyEditAndOtherServerRequestsAreRefused`, `TestClassifyLocationAppliesTheBlockListAndTheTextRule` | `Done` |
| `FE-E06` | `file-editor §8` | `release` | `pr` | `TestNoServerRunsWithoutConsent`, `TestAServerStopsAfterTenIdleMinutes`, `TestAtMostFourServersRun`, `TestARestartBudgetThenFailed` | `Done` |
| `FE-E07` | `file-editor §8` | `release` | `live` | Vietnamese typing through IBus and macOS input methods in the editor (live check) | `Not started` |
| `FE-E08` | `file-editor §8` | `release` | `pr` | `TestWriteFileKeepsContentOutOfLogsAndErrors`, `TestWorkspaceFilesTopicReportsOpenFilesWithoutContent`, `TestNoContentOrServerTextInLogs` | `Done` |
| `FE-E09` | `file-editor §8` | `release` | `pr` | Tabs and CodeMirror mounting in the File slot, Playwright (renderer issue) | `Not started` |
| `FE-E10` | `file-editor §8` | `release` | `pr` | Viewing files outside the root read-only (renderer issue; host side `ReadLocalFile` is covered by HA-E09 and FUG-261) | `Not started` |
| `FE-E11` | `file-editor §8` | `release` | `pr` | Per-turn diff against the turn snapshot (renderer issue) | `Not started` |
| `FE-E12` | `file-editor §8` | `release` | `pr` | Host half: `TestOpenFilesCoalescesAndReportsOwnWrites` (one event per window, the host's own save reported with the returned version, a touch changes the stamp not the version); renderer half is the editor issue | `In progress` |
| `FE-E13` | `file-editor §8` | `release` | `pr` | Silent reload and the Updated by agent chip (renderer issue) | `Not started` |
| `FE-E14` | `file-editor §8` | `release` | `pr` | Opening with the default application (FUG-261 main-process checks) | `Not started` |
| `SSH-E01` | `ssh §14` | `release` | `pr` | `TestSSHE01RoundTripSurvivesRestart`, `TestSSHE01ScopeIsolation`, `TestSSHE01SaveModeForeverWritesSecretStore`, `TestSSHE01SaveModeUntilRestartKeepsSecretInRAMOnly`, `TestSSHE01SaveModeNeverDropsSecret`, `TestSSHE01SecretIsNeverReturned`, `TestSSHE01StoredRowHoldsNoPlaintext`, `TestSSHHostAPIRoundTripNeverReturnsSecret` | `Done` |
| `SSH-E02` | `ssh §14` | `release` | `pr` | `TestSSHE02SaveRefusesInvalidValues`, `TestSSHE02SaveAcceptsEdgeValues`, `TestSSHE02ProxyJumpRules`, `TestSSHE02ProxyJumpRespectsScope` | `Done` |
| `SSH-E03` | `ssh §14` | `release` | `pr` | `TestSSHE03DeleteInUseReturnsUsersAndNeedsConfirm`, `TestSSHE03DeleteUnusedNeedsNoConfirmAndRemovesSecret`, `TestSSHDeleteHidesUsersOfOtherWorkspaces`, `TestSSHDeleteCountsHiddenExternalUsers`, `TestDatabaseConnectionsAreUsersOfTheirSSHConfiguration` | `Done` |
| `SSH-E04` | `ssh §14` | `release` | `pr` | `TestSSHE04IgnoredDirectivesChangeNothing`, `TestSSHE04NothingRunsAndNothingIsWritten`, `TestSSHE04IncludeFollowsOnlyFilesUnderSSHDir`, `TestSSHE04IncludeLoopTerminates`, `TestSSHE04ParseRefusesOversizedFileAndLines`, `TestSSHE04HostileValuesAreRefusedByValidation`, `TestSSHE04RefusalsNeverEchoFileContent`, `TestSSHE04ImporterNeverImportsOSExec`, `FuzzParseSSHConfig` | `Done` |
| `SSH-E05` | `ssh §14` | `release` | `pr` | `TestSSHE05ForwardCarriesTrafficBothWays`, `TestSSHE05ForwardThroughOneJump` | `Done` |
| `SSH-E06` | `ssh §14` | `release` | `pr` | `TestSSHE06UnknownHostKeyThenTrust`, `TestSSHE06KnownHostsMatchPlainAndHashed`, `TestSSHE06ChangedHostKey`, `TestRevokedHostKeyCannotBeTrusted`, `TestSSHE06ChangedFromFugueTrustedKey`, `TestSSHE06CertificateHostKeyCannotBypassKnownHosts`, `TestSSHHostAPITrustAndProvideSecret` | `Done` |
| `SSH-E07` | `ssh §14` | `release` | `pr` | `TestSSHE07NoInsecureIgnoreHostKeyInProductionCode`, `TestSSHE07ScanFindsAnInsecureUse` | `Done` |
| `SSH-E08` | `ssh §14` | `release` | `pr` | `TestSSHE08CryptoVersionAndStrictKEX` | `Done` |
| `SSH-E09` | `ssh §14` | `release` | `pr` | `TestSSHE09NoAgentForwardingNoPty` | `Done` |
| `SSH-E10` | `ssh §14` | `release` | `pr` | `TestSSHE10KeyWithoutPassphrase`, `TestSSHE10KeyWithPassphrase`, `TestSSHE10WrongKey`, `TestSSHE10AgentThroughFakeSocket`, `TestSSHE10MissingKeyFile`, `TestSSHE10KeyFileConfinement`, `TestSSHE10WideKeyFileModeWarns`, `TestSSHE10KeyFileFIFODoesNotBlock` | `Done` |
| `SSH-E11` | `ssh §14` | `release` | `pr` | `TestSSHE11ListenerIsLoopback` | `Done` |
| `SSH-E12` | `ssh §14` | `release` | `pr` | `TestSSHE12IdleClosesTheClient`, `TestSSHE12VaultLockClosesEverything`, `TestSSHE12UntilRestartSecretLostOnLock`, `TestSSHE12VaultLockClearsUntilRestartSecrets` | `Done` |
| `SSH-E13` | `ssh §14` | `release` | `pr` | `TestSSHE13DropReconnectsOnce`, `TestSSHE13DropLoopReconnectsOnce`, `TestSSHE13FailedReconnectIsNotRetried`, `TestSSHE13KeepaliveMissesEndTheClient`, `TestSSHE13HandshakeTimeout`, `TestSSHE13ForwardLimit` | `Done` |
| `SSH-E14` | `ssh §14` | `release` | `pr` | `TestSSHE14StepsInOrder`, `TestSSHE14NamesTheFailingStep`, `TestSSHE14JumpSteps`, `TestSSHE14JumpRefused`, `TestSSHHostAPITestStreamsSteps` | `Done` |
| `SSH-E15` | `ssh §14` | `release` | `pr` | `TestSSHE15NothingSecretInLogsOrErrors`, `TestSSHE15LogsAndErrorsNeverCarryTheSecret`, `TestSSHConfigServiceStoresSecretThroughSecretService`. `fuguevet secretlog` runs in `task vet`; `goleak` runs in `TestMain` of `internal/sshconn` | `Done` |
| `SSH-E16` | `ssh §14` | `release` | `pr` | `desktop/e2e/fug287-ssh-screen.spec.ts` (golden screenshots, light and dark: empty, filled key-file form, import dialog, picker open; test in progress, passed, unknown host key, changed host key in red, revoked; delete with users; jump host trust; locked vault). Status stays `In progress` until `TestVerificationEvidence` tracks Electron specs | `In progress` |
| `SSH-E17` | `ssh §14` | `release` | `pr` | `TestGovulncheckGate` and `task mod` (PR job `mod`: `go tool govulncheck ./...`, whole module including `internal/sshconn`), `task arch`. The Electron dependency audit (`desktop.yml`, `task audit-desktop`) was removed with the frozen client (FUG-407); the Go module audit above remains | `Done` |
| `UIA-E01` | `agent-ui §12` | `release` | `pr` | `TestUIAE01ListScreensToolShowsRegisteredMetadataOnly`, `TestUIAE01RegistrationIsAllOrNone`, `TestUIAE01RegistrationRules`, `TestUIAE01RegistryListsOnlyRegisteredScreensAndFields` | `Done` |
| `UIA-E02` | `agent-ui §12` | `release` | `pr` | `TestUIAE02PrefillRechecksTheNamesOfARegisteredScreen`, `TestUIAE02PrefillRefusesSecretNamesAndValues`, `TestUIAE02RegistrationRefusesSecretLookingFields`, `desktop/src/renderer/modules/ssh/sshPrefill.test.ts` (the secret stays empty, no secret-word field) | `Done` |
| `UIA-E03` | `agent-ui §12` | `release` | `pr` | `TestUIAE03ToolRefusalsAreTypedAndNeverEchoValues`, `TestUIAE03UnknownScreenFieldAndLookalikeIDsAreRefused` | `Done` |
| `UIA-E04` | `agent-ui §12` | `release` | `pr` | `TestUIAE04ItemOfAnotherWorkspaceIsRefused`, `TestUIAE04MuteUISessionRefusesEveryoneButTheApp`, `TestUIAE04PrincipalIsCheckedBeforeTheBodyIsRead`, `TestUIAE04RequestsGoOnlyToTheSessionsWorkspace`, `TestUIAE04SSHItemsAreVisibleInTheSessionsWorkspaceOnly` | `Done` |
| `UIA-E05` | `agent-ui §12` | `release` | `pr` | `TestUIAE05SSHScreenRefusesHostileValues` | `Done` |
| `UIA-E06` | `agent-ui §12` | `release` | `pr` | `TestUIAE06NoPathFromTheRegistryToASave`, `TestUIAE06PrefillChangesNothingInTheStores` | `Done` |
| `UIA-E07` | `agent-ui §12` | `release` | `pr` | `TestUIAE07RateLimitPerSessionAndPerWorkspace`, `TestUIAE07SlidingWindowAndInvalidCallsCount` | `Done` |
| `UIA-E08` | `agent-ui §12` | `release` | `pr` | `TestUIAE08ControlBidiAndNonASCIIValuesAreRefused`, `TestUIAE08NFCCannotChangeAHostOrHideASecret`, `TestUIAE08NonASCIIScriptsAreAcceptedAndDeliveredAsNFC`, `desktop/e2e/fug303-agent-ui.spec.ts` (`a draft with bidi and invisible characters shows them as visible codes`), `desktop/src/renderer/data/sshText.test.ts` | `Done` |
| `UIA-E09` | `agent-ui §12` | `release` | `pr` | `TestUIAE09MuteDeclinesForTenMinutes`, `TestUIAE09MuteIsOnlyForARegisteredScreenOfAKnownSession`, `TestUIAE09MuteUISessionIsForTheAppOnly`, `desktop/src/renderer/modules/ssh/useSshAgentRequests.test.tsx` (the dirty-form question, Keep mine mutes), `desktop/e2e/fug303-agent-ui.spec.ts` (`a form with unsaved edits asks before it is replaced`), `desktop/src/renderer/frame/agentOpen.test.ts` (nothing moves the focus) | `Done` |
| `UIA-E10` | `agent-ui §12` | `release` | `pr` | `desktop/src/renderer/data/agentUi.integration.test.ts` (`receives a request on the workspace's ui topic, and calls no host method for it`, `no path from an agent request to a write`), `desktop/e2e/fug303-agent-ui.spec.ts` (`no request saves, tests, trusts or deletes anything`). Status stays `In progress` until `TestVerificationEvidence` tracks Electron tests | `In progress` |
| `UIA-E11` | `agent-ui §12` | `release` | `pr` | `TestUIAE11AuditHasFieldNamesOnly`, `TestUIAE11InvalidJSONCallsCountTowardTheRateLimit`, `TestUIAE11NoValueReachesTheLogsOrTheAudit` | `Done` |
| `UIA-E12` | `agent-ui §12` | `release` | `pr` | `TestUIAE12AgentToolReachesTheAppWindowOverTheUITopic`, `TestUIAE12DeliveredCountsOnlyWindowsThatTookTheEvent`, `TestUIAE12DeliveryAndNoWindow`, `TestUIAE12UITopicIsAppOnlyWithAnEmptySnapshot`, `TestUIAE12UITopicKeepsNothingForALateWindow`, `desktop/src/renderer/data/agentUiModel.test.ts` (expired, duplicate, unknown screen, malformed, claim), `desktop/src/main/agentUiFocus.test.ts` and `desktop/src/main/windowManager.test.ts` (only the most recently focused window handles a request) | `Done` |
| `UIA-E13` | `agent-ui §12` | `release` | `pr` | `desktop/e2e/fug303-agent-ui.spec.ts` (light and dark: the agent opens SSH with a draft, markers and banner; the dirty-form question; bidi shown visibly; no auto-save; goldens `agent-ssh-*`). Status stays `In progress` until `TestVerificationEvidence` tracks Electron specs | `In progress` |
| `UIA-E14` | `agent-ui §12` | `release` | `pr` | `TestUIAE14TimeComesFromTheClockAndNothingStartsAGoroutine`, `TestUIAE14ToolSetFollowsTheRoleAndTheDescriptorNeverAsks` | `Done` |
| `UIA-E15` | `agent-ui §12` | `release` | `pr` | `desktop/src/renderer/agentui/adapter.test.ts` and `desktop/src/renderer/modules/ssh/sshPrefill.test.ts` (`clear_secret` for an agent-changed endpoint, not with a typed secret, not for a non-endpoint or a user-edited field), `desktop/e2e/fug303-agent-ui.spec.ts` (the SSH edit diff; Save sends `clear_secret`). Status stays `In progress` until `TestVerificationEvidence` tracks Electron tests | `In progress` |
| `UIA-E16` | `agent-ui §12` | `release` | `pr` | `desktop/src/renderer/agentui/adapter.test.ts` (`decidePrefill`), `desktop/src/renderer/modules/ssh/useSshAgentRequests.test.tsx` (a saved item the session did not open asks first, the question is tied to its form), `desktop/e2e/fug303-agent-ui.spec.ts` (`a saved item the agent did not open asks first, and the question already shows what would change`; the fixed-frame banner with the host's label). Status stays `In progress` until `TestVerificationEvidence` tracks Electron specs | `In progress` |
| `UIA-E17` | `agent-ui §12` | `release` | `pr` | `TestUIAE17AFailedOpenForgetsThePreviousItem`, `TestUIAE17DraftSizeLimits`, `TestUIAE17DraftValidatorUsesTheSavedItem`, `TestUIAE17ItemIDRules`, `TestUIAE17KnownSecretValuesAreRefusedByTheRealRedactor`, `TestUIAE17LockedVaultRefusesAPrefillWithFieldsOnAnyScreen`, `TestUIAE17OpenedItemIsRemembered10MinutesIndependentlyOfTheMute`, `TestUIAE17RedactorWithoutTranscriptsFailsClosed`, `TestUIAE17SSHScreenRestrictions`, `TestUIAE17SSHScreenWaitsForTheVault`, `TestUIAE17TypeRules`, `TestUIAE17VaultLockedAnswersWithoutAnyPrompt` | `Done` |
| `API-E01` | `api-client §17` | `release` | `pr` | `TestAPIE01ResolverPriorityAndMissingVariable`, `TestAPIE01DynamicVariablesArePure` | `Done` |
| `API-E02` | `api-client §17` | `release` | `pr` | `TestAPIE02YAMLRoundTripAndFileRules`, `TestAPIE02OriginsValidation`, `TestAPIE02LimitsAndAliasBomb`, `TestAPIFileConfinementAndStamp`, `TestAPIActiveEnvironmentRoundTrip` | `Done` |
| `API-E03` | `api-client §17` | `release` | `pr` | `TestAPIE03NoSecretsInFiles` | `Done` |
| `API-E04` | `api-client §17` | `release` | `pr` | `TestAPIE04SecretViewsAndLockedVault`, `TestAPIE04NoRPCReturnsSecretValue` | `Done` |
| `API-E05` | `api-client §17` | `release` | `pr` | `TestAPIE05RedactorMasksSecrets`, `FuzzAPIE05VariableSubstitution` | `Done` |
| `API-E06` | `api-client §17` | `release` | `pr` | `TestAPIE06HTTPSendAndEventStream`, `TestAPIE06CancelStopsImmediatelyAndFreesConnection`, `TestAPIE06CookiesScopedAndCleared`, `TestOpenWorkspaceFileConfinement` | `Done` |
| `API-E07` | `api-client §17` | `release` | `pr` | `TestAPIE07CRLFAndNULRefusedAfterSubstitution` | `Done` |
| `API-E08` | `api-client §17` | `release` | `pr` | `TestAPIE08RedirectsAndDNSRebinding`, `TestAPIE08Round1RedirectsAndPinning` | `Done` |
| `API-E09` | `api-client §17` | `release` | `pr` | `TestAPIE09DecompressionBombAndLimits`, `TestAPIE09PreviewCapAndStreamToFile`, `TestAPIE09ServerBombsAndIdentityCap` | `Done` |
| `API-E10` | `api-client §17` | `release` | `pr` | `TestAPIE10TLSVerificationAndPhaseErrors`, `TestAPIE10AgentTLSStrictAndHTTP2` | `Done` |
| `API-E11` | `api-client §17` | `release` | `pr` | `TestAPIE11UserWarningsAndSecretBindingApproval`, `TestAPISecretBindingsApprovalAndScope`, `TestAPIE11SaveGrantsWarningTokensAndRoots` | `Done` |
| `API-E12` | `api-client §17` | `release` | `pr` | `TestAPIE12SealedHistoryNoSecretsAndLimits` | `Done` |
| `API-E13` | `api-client §17` | `release` | `pr` | UI: response rendered as text, raster images via blob after type detection, SVG as text, control/bidi characters visible; Playwright with fake host, light and dark goldens (FUG-352) | `Not started` |
| `API-E14` | `api-client §17` | `release` | `pr` | `TestAPIE14ParseCurlTableAndSecurity`, `TestAPIE14ExportCurlNoRealSecret`, `FuzzAPIE14ParseCurl` | `Done` |
| `ARGO-E01` | `argocd §15` | `release` | `pr` | `TestArgoE01ProbeTellsSSOFromLocalOnly`, `TestArgoE01ProbeRefusesBadAnswersAndAddresses` | `Done` |
| `ARGO-E02` | `argocd §15` | `release` | `pr` | `TestArgoE02LocalLoginThenApplications`, `TestArgoE02WrongPasswordNeedsALogin`, `TestArgoE02RelogsInOncePer401`, `TestArgoE02StopsAfterThreeFailedLogins`, `TestArgoE02NeverModeAsksTheUserNotThePrompt`, `TestArgoE02APITokenConnectsAndExpires`, `TestArgoExplicitConnectCountsFailuresAndWaits`, `TestArgoStatusClasses`, `TestArgoSecretNeverFollowsAProfileToAnotherEndpoint`, `TestArgoModeChangeFromRAMToStoreDropsTheRAMCopy`, `TestArgoModeChangeFromStoreToRAMKeepsTheStoredSecretUntilTold`, `TestArgoModeChangeToNeverNeedsClearSecret`, `TestArgoTwoProfilesOnOneBaseURLKeepSeparateSessions` | `Done` |
| `ARGO-E03` | `argocd §15` | `release` | `pr` | Electron login window with a fake IdP (FUG-368, `sso_browser`) | `Not started` |
| `ARGO-E04` | `argocd §15` | `release` | `pr` | Refresh in Go with a fake IdP (FUG-371, `sso_browser`; includes E04b, the manual run on a real ArgoCD v3 and Keycloak) | `Not started` |
| `ARGO-E05` | `argocd §15` | `release` | `pr` | `TestArgoE05SignOutClearsTokenSecretAndRedactor`, `TestArgoE05DeleteClearsEverythingIncludingTheStoredSecret`, `TestArgoE05VaultLockClearsTokensSecretsAndRedactor`, `TestArgoSignOutDuringALoginLeavesNothing`, `TestArgoDeleteDuringALoginLeavesNothing`, `TestArgoAnEndedSessionIgnoresALateResult`, `TestArgoE05LockCancelsRequestsInFlight`; the cookie jar part comes with `sso_browser` (FUG-368) | `In progress` |
| `ARGO-E06` | `argocd §15` | `release` | `pr` | `fields` of §6 locked by a fixture from a real server for both prefixes (Watcher issue) | `Not started` |
| `ARGO-E07` | `argocd §15` | `release` | `pr` | `Watcher` with a fake line-JSON server: merge, backoff, poll fallback, reconciliation (Watcher issue) | `Not started` |
| `ARGO-E08` | `argocd §15` | `release` | `pr` | `StreamPodLogs` and the Redactor corpus (phase 1c); the Redactor corpus itself is `TestArgoRedactorMasksKnownValuesAndPatterns` | `In progress` |
| `ARGO-E09` | `argocd §15` | `release` | `pr` | `TestArgoE09RedirectToAnotherOriginIsNotFollowedAndLeaksNothing`, `TestArgoE09RedirectInsideTheOriginIsFollowed`, `TestArgoE09HTTPSToHTTPIsRefused`, `TestArgoDefaultPortsAreOneOrigin`, `TestArgoEndpointCannotLeaveTheBaseURL`, `TestArgoE09TooManyRedirects`; the cookie-domain rule comes with the cookie jar (FUG-368) | `In progress` |
| `ARGO-E10` | `argocd §15` | `release` | `pr` | `argocd.oauthstate` expiry in the login window (FUG-368) | `Not started` |
| `ARGO-E11` | `argocd §15` | `release` | `pr` | `BeginSsoLogin` and `SubmitSsoSession` on the `app-control` kind (FUG-368) | `Not started` |
| `ARGO-E12` | `argocd §15` | `release` | `pr` | Split token cookies assembled by the host (FUG-368) | `Not started` |
| `ARGO-E13` | `argocd §15` | `release` | `pr` | Read model memory budget (Watcher issue) | `Not started` |
| `ARGO-E14` | `argocd §15` | `release` | `pr` | `TestArgoE14NothingSecretInLogsErrorsStateOrStore`, `TestArgoCDHostAPIRoundTripNeverReturnsSecret`, `TestArgoCDHostAPIDeniesNonAppAndSessionPrincipals`, `TestArgoRedactorMasksKnownValuesAndPatterns`, `TestArgoRedactorKindsAreAdditive`, `TestArgoRedactorKeepsThePasswordAndTheLiveTokenMasked`, `TestArgoStripSensitiveHeaders`. `fuguevet secretlog` runs in `task vet`; `goleak` runs in `TestMain` of `internal/argocd` | `Done` |
| `ARGO-E15` | `argocd §15` | `release` | `pr` | Desktop UI with Playwright and a fake host (phase 1a UI issue) | `Not started` |
| `ARGO-E16` | `argocd §15` | `release` | `pr` | Phase 3: user write actions ask for confirmation by label | `Not started` |
| `ARGO-E17` | `argocd §15` | `release` | `pr` | Phase 2: eight read tools return untrusted `data` blocks | `Not started` |
| `ARGO-E18` | `argocd §15` | `release` | `pr` | Phase 2: the screen registry does not let an agent fill `env_label`, `tls_insecure`, `agent_access` | `Not started` |
| `ARGO-E19` | `argocd §15` | `release` | `pr` | Phase 2: transcript cards | `Not started` |
| `ARGO-E20` | `argocd §15` | `release` | `pr` | Several servers: `TestArgoTwoProfilesOnOneBaseURLKeepSeparateSessions`, `TestArgoTwoProfilesMayShareABaseURL`, `TestArgoNameIsUniquePerScopeAndScopesAreIsolated`; sidebar grouping and the agent cross-profile query come with the UI and tool issues | `In progress` |
| `ARGO-E21` | `argocd §15` | `release` | `pr` | Phase 2: confirmation on `prod` and unknown labels for the read tools | `Not started` |
| `ARGO-E22` | `argocd §15` | `release` | `pr` | Phase 3: agent write tools behind approval cards | `Not started` |
| `ARGO-E23` | `argocd §15` | `release` | `pr` | Phase 3: prefilled Application form | `Not started` |
| `ARGO-E24` | `argocd §15` | `release` | `pr` | Cookies handed to the host: scope, `host_only`, `path`, `secure` (FUG-368) | `Not started` |

## F11.7b team UI evidence

- DA-E07 performance: Electron evidence in the FUG-147 section below.
- DA-E11 Chat/Team switch: Gio evidence removed 2026-12-02; Electron evidence pending (FUG-145..149).
- DA-E13 Channel: `TestUserPostRoutesByMentionAndThread` (host routing); Electron client evidence in the FUG-147 section below.

## FUG-67 login code relay evidence

- `VR-E15` (`vendor-runtime §15`): `TestStartLoginProcessRelaysStderrAndWritesCode`,
  `TestClaudeLoginCommandAcceptsCode`, `TestVRE15LoginCodeAcceptedLogsIn`,
  `TestVRE15LoginCodeMissingHashShowsStderrAndKeepsRunning`, `TestVRE15LoginCodeRejectedFailsLogin`.
- `HA-E13` (`host-api §10`): `TestHAE13SubmitLoginCodeAfterExitReturnsTypedError`,
  `TestHAE13SubmitLoginCodeByAnotherPrincipalRefused`, `TestHAE13SubmitLoginCodeRepeatedCommandIDWritesOnce`,
  `TestHAE13SubmitLoginCodeInvalidInputRefusedBeforeWrite`, `TestHAE13SubmitLoginCodeAbsentFromLogsErrorsAndEvents`,
  `TestSubmitLoginCodeValidationAndPrincipal`, `TestAccountsClientMethodsOverRealSocket`.
- `DA-E18` (`desktop-app §10`): covered on Electron by FUG-145 below (Gio evidence removed 2026-12-02).

## FUG-146 vault and secret store evidence (Electron)

- `DA-E17` (`desktop-app §10`, §5.6, `INV-09`): `desktop/src/renderer/data/vault.integration.test.ts` (setup, unlock,
  recovery unlock and lock over the fake host; typed failures from public codes; put and delete with command ids; plaintext
  bytes zeroed on success and failure; `vault` and `secrets` topics mark the reads stale),
  `desktop/src/renderer/modules/vault/SecretStore.test.ts` (metadata listed while locked under the locked banner with Add,
  Replace and Delete disabled; fail closed for `not_configured` and `unknown`; no reveal or copy control),
  `desktop/src/renderer/modules/vault/vaultHelpers.test.ts`, `desktop/src/shared/allowlist.test.ts` (every vault and secret
  method with the host's read cap), `desktop/e2e/vault-secrets.spec.ts` (setup with the once-only recovery key, locked and
  unlocked flows, add, replace and delete with the value cleared on send; light and dark at 100% and 125%).
  Status stays `In progress` until `TestVerificationEvidence` tracks Electron specs.

## FUG-148 workspace dialogs and settings evidence (Electron)

- `DA-E19` (`desktop-app §10`, §5.3.1): `desktop/src/renderer/modules/workspace/folderRows.test.ts` (default root name
  with a numeric suffix on a clash, duplicate path refused on its row whatever the trailing separator, the path of a removed
  root freed), `desktop/src/renderer/modules/workspace/changeChain.test.ts` (create, then one add per row in list order,
  each on the hash the step before returned; a failed step keeps the workspace and the roots added and the next run
  continues at the failing row only), `desktop/src/renderer/data/workspace.integration.test.ts` (hash chaining over the
  fake host, failures classified by public code with the code cut from the row message),
  `desktop/src/main/folderPicker.test.ts` (the folder picker returns the chosen directory, `null` on cancel and for any
  sender that is not the trusted `app://app` frame; the renderer passes no option), `desktop/src/shared/allowlist.test.ts`
  (every `WorkspaceService` write with the host's read cap; file reads stay off the list),
  `desktop/e2e/workspace-settings.spec.ts` (no field error on open, errors after the first submit, failed row on line 3 and
  press again to continue; light and dark at 100% and 125% for the empty, populated and failed New workspace dialog).
- `DA-E20` (`desktop-app §10`, §5.3.1): `desktop/src/renderer/modules/workspace/changeChain.test.ts` (Save sends rename,
  removes, edits, adds in that order and in list order within each group; a stale hash stops the chain),
  `desktop/src/renderer/data/tomlName.test.ts` (the rename edits the top-level `name` line only and is refused, not half
  applied, for a quoted, dotted, repeated or multi-line name), `desktop/src/renderer/data/workspace.integration.test.ts`
  (rename posts the patched config only when the read hash is still the expected one), `desktop/e2e/workspace-settings.spec.ts`
  (three roots filled in, inline remove confirmation with Keep focused, removed row with Undo, Save only when dirty,
  failed step on its own row, stale hash with Reload while a topic event leaves the dialog and its edits alone; light and
  dark at 100% and 125%).
- Settings screen (`desktop-app §5`): `desktop/src/renderer/data/preferencesModel.test.ts` (the preferences envelope the
  Gio app writes, a newer schema never overwritten), `desktop/src/renderer/data/workspace.integration.test.ts` (preferences
  read and saved under CAS, stale revision reported), `desktop/e2e/workspace-settings.spec.ts` (theme saved on the host and
  applied, raw config validated and saved, policy change waiting for Confirm).

## FUG-145 accounts and quota evidence (Electron)

- `DA-E14` (`desktop-app §10`, `desktop-shell §11` `ES-E07`): `desktop/src/kit/progress.test.ts`,
  `desktop/src/renderer/modules/accounts/AccountsSlot.test.ts`,
  `desktop/src/renderer/data/accounts.integration.test.ts`, and Playwright spec
  `desktop/e2e/accounts.spec.ts` (light/dark screenshots at 100% and 125%:
  `accounts-overview-*`, `accounts-checking-*`, verifying two-tier `Progress` secondary bound
  from host-supplied `quota_gate`, `"Limit"` in danger tone on `rejected`, and tooltip-only
  reset time + team gate notice).
- `DA-E18` (`desktop-app §10`, `desktop-shell §11` `ES-E07`): `desktop/src/shared/allowlist.test.ts`
  (`AccountService` byte caps matching `LoginCodeMaxBytes`),
  `desktop/src/renderer/data/accountsModel.test.ts` and
  `desktop/src/renderer/data/accounts.integration.test.ts` (`SubmitLoginCode` transient retry
  reusing `command_id` without storing secret code),
  `desktop/src/renderer/modules/accounts/loginUrls.test.ts` (strict public `https:` URL validation
  blocking loopback/private hosts and extracting hostnames),
  `desktop/src/renderer/modules/accounts/AccountsSlot.test.ts` (immediate masked input,
  untrusted CLI plain-text escaping, labelled fallback link with destination hostname,
  `"Code sent, waiting for Claude"`, `"Sign in again"`), and Playwright spec
  `desktop/e2e/accounts.spec.ts` (`accounts-login-code-*`, `accounts-login-failed-*`).
- `DA-E23` (`desktop-app §10`, `desktop-shell §11` `ES-E07`):
  `desktop/src/renderer/data/accountsModel.test.ts`,
  `desktop/src/renderer/data/accounts.integration.test.ts`,
  `desktop/src/renderer/modules/accounts/AccountsSlot.test.ts`, and Playwright spec
  `desktop/e2e/accounts.spec.ts` (`accounts-chips-*`, `accounts-checking-*`, verifying strict
  chip precedence, `checked <age>`, >60s auto-check on pane open, Refresh all vs per-vendor
  Retry, and empty quota text notes).
  Status stays `In progress` until `TestVerificationEvidence` tracks Electron specs.

## FUG-147 team proposal card and team board evidence (Electron)

- `DA-E07` (`desktop-app §10`, §5.1, §5.2): `desktop/src/renderer/data/proposalModel.test.ts` (edit document with
  plan-local ids, model and budget edits within the host's limits, add and remove, warnings for a new role, a model the
  vendor does not list and overlapping write scopes, the answer payload per decision),
  `desktop/src/renderer/data/team.integration.test.ts` (the `team:<id>` topic snapshot, append and resync merge, reconnect
  catch-up, paging, failures classified by public code, the DA-E07 `approve_edited` answer over the fake host),
  `desktop/src/renderer/data/teamTreeModel.test.ts` (an unchanged task keeps its object so a 12-agent update redraws only
  the card that changed), `desktop/src/shared/allowlist.test.ts` (every `TaskService` method with the host's read cap),
  `desktop/e2e/team-proposal.spec.ts` (original and edited card with the Edited marker and Approve with edits; light and
  dark at 100% and 125%).
- `DA-E13` (`desktop-app §10`, §5.2): `desktop/src/renderer/data/teamChannelModel.test.ts` (threads, unread, mentions,
  kind tags), `desktop/src/renderer/data/readCursors.test.ts` (read position kept per thread across a reopen),
  `desktop/src/renderer/modules/tasks/messageText.test.ts` (message text is drawn as text: no link, image or markup is built
  from it), `desktop/src/renderer/modules/tasks/diffFiles.test.ts`, `desktop/src/renderer/data/teamMetrics.test.ts` (token and
  cost formats, branch totals, the trace window and bars), `desktop/e2e/team-board.spec.ts` (the tree on the canvas, the
  Channel, Members, Events, Trace and Tokens & cost tabs, the agent sheet and Close; light and dark at 100% and 125%).
  Status stays `In progress` until `TestVerificationEvidence` tracks Electron specs.

## FUG-170 resume of a closed session evidence

- `VR-E18` (`vendor-runtime §15`, §10.1 v0.16): `TestResumeClosedSessionByCloseReason`, `TestResumeDetachedSession`,
  `TestResumeAfterProcessDiedMidTurnKeepsTheTurnUnknown`, `TestResumeRefusalsKeepTheSessionAndSpawnNothing`,
  `TestResumeRefusedWhenTheHostIsFull`, `TestServiceResumeRefusalsAreTypedWithAnActionableMessage`,
  `TestServiceResumeRefusesAMissingWorkingDirectory`, `TestServiceResumeStartFailureHidesVendorText`,
  `TestResumableAndResumeBlockFollowHandleCapabilityAndStopProof`,
  `TestListShowsCloseReasonAndResumableAndResumeContinuesTheSession`, `TestClosedSessionReopensOnlyThroughTheResumeEvent`,
  `TestProtoVendorSessionCarriesCloseReasonAndResumable`; desktop `stoppedSession.test.ts` and Playwright `failure-ux.spec.ts`
  (goldens `stopped-session-closed-*`).

## FUG-577 effort of a running session evidence

- `VR-E22` (`vendor-runtime §7.2`, v0.32), fake CLIs: `TestSetEffortRecordsOnlyTheLevelReadBack` (claude),
  `TestSetEffortReadsTheAnsweredValueAndAutoRestoresTheOpeningOne`, `TestSetEffortRefusals` (agy),
  `TestSetEffortSendsOnceAndRecordsIt`, `TestSetEffortRefusalsNeverReachTheVendor`,
  `TestSetEffortRefusesAVendorThatCannotSwitch`, `TestVendorControlsUnsupportedOnCodexAndAGY`. The Codex
  `next_turn` path is not implemented: Codex passes no effort yet and refuses.
- `VR-E23`: `TestSetEffortSendsOnceAndRecordsIt`, `TestResumeSendsTheRecordedModelAndEffort`,
  `TestResumeTaskSessionSendsItsRecordNotTheRole`, `TestModelSwitchIsRecordedAndResetsAnEffortTheModelLacks`,
  `TestSwitchingBackToTheDefaultModelSurvivesResume`, `TestAmendingARoleLeavesExistingSessionsAlone`,
  `TestEffortColumnMigrationBackfillsTheJournal`,
  `TestComposerStateOffersTheModelsEffortsAndSaysWhenTheyApply`; `buf breaking` through `task proto`. The
  real-CLI check on Claude and agy is pending.

## FUG-171 follow-up of a done team task evidence

- `OR-E23` (`orchestration §5.5, §6.6, §11` v0.6): resume `TestFollowUpResumesTheSameAgentInItsWorktreeOnANewBranch`,
  `TestFollowUpWaitsQueuedWhenItsAccountIsBlockedByTheQuotaGate`, `TestReuseTaskWorktreeBranchesFromTheParentInTheSameDirectory`;
  fresh agent `TestFollowUpDecidesFreshForEachMissingCondition`,
  `TestFollowUpStartsAFreshAgentWithTheOldResultWhenTheWorktreeIsDirty`,
  `TestReuseTaskWorktreeRefusesAMissingDirtyOrTakenWorktree`; refusals `TestFollowUpRefusals`,
  `TestFollowUpOfAFailedTaskPointsAtRetry`, `TestFollowUpTaskRefusals`; chain counting
  `TestFollowUpTaskCountsTheChainAndBindsOnlyTheAgent`, `TestFollowUpTaskRetryIsNotAFollowUp`,
  `TestFollowUpLimitRisesOnlyThroughAnApprovedAmend`, `TestUserFollowUpIsCountedNotLimitedAndDeduplicated`;
  user in `final_review` `TestUserFollowUpInFinalReviewBringsTheTeamBackWithOneDigest`,
  `TestFollowUpTaskInFinalReviewTakesRevisionAndTaskInOneBatch`; old token and task ID refused (in the resume test above);
  no tool for members `TestFollowUpToolIsOnlyForDelegators`; channel thread
  `TestFollowUpSharesTheChannelThreadOfTheTaskItContinues`; prune of the shared directory
  `TestPruneRemovesTheSharedDirectoryOfAResumedFollowUp`; Host API `TestChannelHostAPIMapsLocalErrors`,
  `TestTasksTeamClientMethodsOverRealSocket`.
- `DA-E26` (`desktop-app §5.2` v0.25): vitest `teamFollowUpModel.test.ts`, `teamTreeModel.test.ts`,
  `team.integration.test.ts`, `allowlist.test.ts`; Playwright `team-follow-up.spec.ts` (goldens `follow-up-popover-*`,
  `follow-up-card-*`).

## FUG-167 Claude hook, status and activity events evidence

- `TR-E01` (`transcript TR-06` v0.5, `vendor-runtime §5.1.1` v0.15): fixtures replay with no event dropped
  `TestVRE01ClaudeFixturesReplayToGoldenTranscript`; hook notice `TestHookStartedAndResponseBecomeOneNoticeWithTheOutput`,
  `TestHookLevelIsErrorForNonZeroExitOrFailedOutcome`, `TestStartupHooksAttachToTheFirstTurn`,
  `TestHookWithoutResponseBecomesUnknownWhenTheTurnEnds`, `TestFinishFlushesUnfinishedHooksAndClearsActivity`,
  `TestHookOutputNeverReachesTheDebugLog`; output cut and secrets masked
  `TestHookNoticeViewCutsLongOutputAndMasksSecretsLikeToolOutput`, `TestHookNoticeContentIsFittedAsOneStoredPayload`.
- `VR-E01` (`vendor-runtime §5.1.1`, `host-api` v0.28): activity transitions `TestStatusNoticeAndActivityTransitions`,
  `TestCompletedClearsEveryActivityOfTheTurn`, `TestUnknownLifecycleStateIsAnUnsupportedNotice`; throttle of four a
  second with the last update always sent `TestActivityBoardPublishesAtMostFourTimesASecondAndTheLastAlwaysGoesOut`,
  `TestActivityBoardThrottlesEachSessionOnItsOwn`, `TestActivityBoardSendsTheClearWhenTheTurnEndsInsideTheGap`,
  `TestEventHubPublishLiveKeepsTheCommittedSequenceAndSkipsCatchUp`; reset and nothing stored
  `TestVendorActivityLifecycleThroughTheActorIsLiveOnlyAndResetsOnTurnEnd`, `TestVendorActivityResetsWhenTheProcessExits`;
  Host API `TestProtoVendorSessionCarriesTheLiveActivity`.
- Desktop, no new evidence code (the design page has none for this): vitest `hookModel.test.ts`, `liveTurn.test.ts`,
  `sessionActivity.test.ts`, `topicRouter.test.ts`, `composerMappers.test.ts`; Go `TestPublishActivityPayloadHoldsOnlyTheIDAndTheShortValues`,
  `TestProtoTranscriptViewCarriesTheTypedHook`; Playwright
  `session-live-turn.spec.ts` (goldens `fug167-hooks-*`, `fug167-hook-output-*`, `fug167-live-queued-*`,
  `fug167-live-requesting-*`).

## FUG-156 local images in the transcript evidence

- `HA-E16` (`host-api §10`, §5.4 v0.26): `TestHAE16ReadLocalImageAllowsBothZones` (relative and absolute path in a root, host-owned file
  in the OS temp directory), `TestHAE16ReadLocalImageSniffsEveryFormat` (PNG, JPEG, GIF and the three WebP header forms, type from the
  bytes), `TestHAE16ReadLocalImageRefusesWithTypedCodes` (outside both zones, `..` relative and absolute, symlinks out of a root and out
  of the temp directory, Fugue runtime and data directories, SVG and text with an image name, over 10 MiB, over the side and megapixel
  caps, directory, missing, empty), `TestHAE16ReadLocalImageRefusesTempFilesOfAnotherUID`, `TestHAE16ReadLocalImageRefusesAFIFO`,
  `TestHAE16ReadLocalImageIsAppOnlyAndTyped` (app-only gate and public `image.*` codes).
- `DA-E12`/ES-04 renderer side: `desktop/src/renderer/data/localImage.test.ts` (blob URL revoked on dispose, none made after an early
  dispose, typed refusals, path handling), `desktop/src/renderer/modules/session/markdown/localImage.test.ts` and `markdown.test.ts`
  (refusal fallback shows alt text and a short path, paths reach the host as written), `desktop/src/shared/allowlist.test.ts`
  (`ReadLocalImage` at the workspace read cap), `desktop/src/main/appProtocol.test.ts` and `hardening.test.ts` (`blob:` only in
  `img-src`), `desktop/e2e/session-local-images.spec.ts` (golden shots, light and dark).

## FUG-177 Reasoning streams live evidence

- `TR-E09` (`transcript §5` v0.6, `host-api` v0.34): adapters Claude `TestStreamPartialAccumulatesTextUnderTheRecordedItemID`,
  `TestStreamPartialStreamsThinkingAsReasoningUnderTheRecordedItemID` (tool input never streams in the first), Codex
  `TestStreamPartialAccumulatesAgentMessageText`, `TestStreamPartialAccumulatesReasoningUnderTheRecordedItemID`, agy
  `TestStreamPartialAccumulatesAssistantText`, `TestStreamPartialAccumulatesThoughtsAsReasoning`; the delta carries the kind
  `TestActorStreamsAccumulatedPartialUnderTheRecordedItemID`, `TestDeltaCoalescerCapsAt30PerSecondAndKeepsLatest`; Host API
  `TestTranscriptDeltaTopicPayloadsMatchRPCViewMapping`; renderer vitest `transcriptModel.test.ts` (`provisional reasoning from
  the delta kind (FUG-177)`), `transcript.integration.test.ts`; Playwright `session-transcript.spec.ts` (`FUG-177`, goldens
  `reasoning-streaming-light-100`, `reasoning-streaming-dark-100`).
