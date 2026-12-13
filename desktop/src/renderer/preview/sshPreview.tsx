// An SSH configurations screen on a stateful in-memory host, for the Playwright specs (`?ssh-preview=1`, FUG-287).
// The fake host behaves like the real one where the screen depends on it: a failed step is a result of the stream,
// not an error; an unknown or changed host key stops the attempt before authentication; a revoked key can never be
// trusted; and a provided secret of a save mode Never configuration is consumed by the first attempt that follows,
// including one that fails before authentication. It records only lengths of secrets, never a value.
//
// Scenes: `empty`, `list` (the default), `picker` (the shared picker alone). A spec can hold a test in flight with
// `window.__sshPreview.hold = true` and let it go with `window.__sshPreview.release()`.

import { create, type MessageInitShape } from "@bufbuild/protobuf";
import { timestampFromMs } from "@bufbuild/protobuf/wkt";
import { Code, ConnectError, createRouterTransport } from "@connectrpc/connect";
import { useEffect, useMemo, useState } from "react";
import { ErrorDetailSchema } from "../../gen/fugue/host/v1/error_detail_pb";
import { SubscribeResponseSchema } from "../../gen/fugue/host/v1/event_pb";
import { HostService } from "../../gen/fugue/host/v1/host_pb";
import { HostStatusResponseSchema } from "../../gen/fugue/host/v1/status_pb";
import {
  DeleteResponseSchema,
  DuplicateResponseSchema,
  ImportCandidatesResponseSchema,
  ListResponseSchema,
  ProvideSecretResponseSchema,
  SaveResponseSchema,
  SshAuth,
  type SshConfig,
  SshConfigSchema,
  SshConfigService,
  SshConfigUserSchema,
  SshHop,
  SshImportCandidateSchema,
  SshImportIssueSchema,
  SshSaveMode,
  SshScopeKind,
  SshStep,
  SshStepStatus,
  SshTestResultSchema,
  SshTestStepSchema,
  TestResponseSchema,
  TrustHostKeyResponseSchema,
} from "../../gen/fugue/ssh/v1/ssh_pb";
import { MuteUISessionResponseSchema, UiActionsService } from "../../gen/fugue/uiactions/v1/uiactions_pb";
import { ListWorkspacesResponseSchema, WorkspaceService, WorkspaceSummarySchema } from "../../gen/fugue/workspace/v1/workspace_pb";
import { applyThemeMode, PanelCard, type ThemeMode, TooltipProvider } from "../../kit";
import { AgentAppFrame } from "../agentui/AgentAppFrame";
import { createHostData, HostDataProvider } from "../data";
import type { FrameData } from "../frame/frameData";
import { SAMPLE_SESSIONS, SAMPLE_WORKSPACES } from "../frame/sampleData";
import { SshConfigPicker } from "../modules/ssh";
import { HostConnectionManager } from "../rpc/hostConnection";
import { createUiFeed, type PreviewAgentRequest } from "./agentUiFeed";

type SshScene = "empty" | "list" | "picker" | "locked" | "agent";

const NOW = Date.UTC(2026, 11, 13, 9, 30);

export const FP_UNKNOWN = "SHA256:Qm3vT8nJ0b1xYk2uR7sLw9cEaPzD4fHgVtNoXiKyMe0";
export const FP_CHANGED_OLD = "SHA256:aA1bB2cC3dD4eE5fF6gG7hH8iI9jJ0kK1lL2mM3nN4o";
export const FP_CHANGED_NEW = "SHA256:zZ9yY8xX7wW6vV5uU4tT3sS2rR1qQ0pP9oO8nN7mM6l";
export const FP_REVOKED = "SHA256:rEvOkEd0000000000000000000000000000000000AA";
const FP_NEVER_A = "SHA256:neverAneverAneverAneverAneverAneverAneverA00";
const FP_NEVER_B = "SHA256:neverBneverBneverBneverBneverBneverBneverB00";
export const FP_JUMP = "SHA256:jUmPjUmPjUmPjUmPjUmPjUmPjUmPjUmPjUmPjUmP000";
const FP_INNER = "SHA256:iNnErInNeRiNnErInNeRiNnErInNeRiNnErInNeR000";
const FP_KNOWN = "SHA256:knownKnownKnownKnownKnownKnownKnownKnown0000";

export const HOSTS = {
  ok: "bastion.example.internal",
  unknown: "unknown.example.internal",
  changed: "changed.example.internal",
  revoked: "revoked.example.internal",
  never: "never.example.internal",
  jump: "jumpbox.example.internal",
  inner: "inner.example.internal",
} as const;

export interface SshPreviewRecord {
  readonly saves: { name: string; id: string; auth: string; saveMode: string; scope: string; keyPath: string; secretLength: number; clearSecret: boolean }[];
  readonly provides: { id: string; secretLength: number }[];
  readonly trusts: { id: string; fingerprint: string }[];
  readonly deletes: { id: string; confirm: boolean }[];
  readonly duplicates: string[];
  /** Every call to the host's mute RPC (FUG-303): the one call an agent request can cause. */
  readonly mutes: { sessionId: string; screen: string }[];
  /** Every other write the screen could make; an agent request must leave all of them untouched. */
  tests: number;
}

export interface SshPreviewControl {
  hold: boolean;
  release: () => void;
  /** Unlocks the vault of the `locked` scene and has the lists read again. */
  unlock: () => void;
  /** Delivers a request on the workspace's ui topic, as the host's event stream would (FUG-303). */
  agent: (request: PreviewAgentRequest, workspaceId?: string) => void;
}

function sceneParam(): SshScene {
  const param = new URLSearchParams(window.location.search).get("scene");
  return param === "empty" || param === "picker" || param === "locked" || param === "agent" ? param : "list";
}

function themeParam(): ThemeMode {
  return new URLSearchParams(window.location.search).get("theme") === "dark" ? "dark" : "light";
}

function hostError(code: Code, publicCode: string): ConnectError {
  return new ConnectError("preview host refusal", code, undefined, [{ desc: ErrorDetailSchema, value: { code: publicCode } }]);
}

function seed(): SshConfig[] {
  const cfg = (c: MessageInitShape<typeof SshConfigSchema> & { id: string; name: string; host: string }): SshConfig =>
    create(SshConfigSchema, {
      port: 22,
      user: "deploy",
      auth: SshAuth.KEY_FILE,
      keyPath: "/home/dev/.ssh/id_ed25519",
      saveMode: SshSaveMode.FOREVER,
      scopeKind: SshScopeKind.GLOBAL,
      createdAt: timestampFromMs(NOW - 86_400_000),
      updatedAt: timestampFromMs(NOW - 3_600_000),
      ...c,
    });
  return [
    cfg({ id: "cfg-bastion", name: "Staging bastion", host: HOSTS.ok, hasSecret: true, trustedHostKeys: [FP_KNOWN] }),
    cfg({ id: "cfg-unknown", name: "Reporting replica", host: HOSTS.unknown, user: "reports", proxyJumpId: "cfg-bastion" }),
    cfg({ id: "cfg-changed", name: "Legacy gateway", host: HOSTS.changed, port: 2222, user: "ops", trustedHostKeys: [FP_CHANGED_OLD] }),
    cfg({ id: "cfg-revoked", name: "Retired host", host: HOSTS.revoked, user: "root" }),
    cfg({
      id: "cfg-never",
      name: "Vendor VPN host",
      host: HOSTS.never,
      user: "support",
      auth: SshAuth.PASSWORD,
      keyPath: "",
      saveMode: SshSaveMode.NEVER,
      trustedHostKeys: [FP_NEVER_A],
    }),
    // Reached through a bastion that asks for its password every time, as does the host behind it.
    cfg({ id: "cfg-jump", name: "Vendor bastion", host: HOSTS.jump, user: "jump", auth: SshAuth.PASSWORD, keyPath: "", saveMode: SshSaveMode.NEVER }),
    cfg({
      id: "cfg-inner",
      name: "Internal database host",
      host: HOSTS.inner,
      user: "dbadmin",
      auth: SshAuth.PASSWORD,
      keyPath: "",
      saveMode: SshSaveMode.NEVER,
      proxyJumpId: "cfg-jump",
      trustedHostKeys: [FP_INNER],
    }),
    cfg({ id: "cfg-ws", name: "Fugue CI runner", host: "ci.example.internal", user: "runner", scopeKind: SshScopeKind.WORKSPACE, workspaceId: "ws-fugue" }),
  ];
}

export function SshPreview() {
  const theme = themeParam();
  const scene = sceneParam();

  const { hostData, manager } = useMemo(() => {
    let configs = scene === "empty" ? [] : seed();
    let sequence = 100;
    // Secrets provided for the next attempt, by the id of the configuration they are for.
    const provided = new Map<string, number>();
    let locked = scene === "locked";
    let refresh = () => {};
    let neverPresents = FP_NEVER_A;
    const record: SshPreviewRecord = { saves: [], provides: [], trusts: [], deletes: [], duplicates: [], mutes: [], tests: 0 };
    const uiFeed = createUiFeed();
    let gate: (() => void) | null = null;
    const control: SshPreviewControl = {
      hold: false,
      release: () => {
        gate?.();
        gate = null;
      },
      unlock: () => {
        locked = false;
        refresh();
      },
      agent: (request, workspaceId = "ws-fugue") => uiFeed.push(workspaceId, request),
    };
    const w = window as unknown as { __sshPreviewRecorded?: SshPreviewRecord; __sshPreview?: SshPreviewControl };
    w.__sshPreviewRecorded = record;
    w.__sshPreview = control;

    const find = (id: string) => configs.find((c) => c.id === id);
    const replace = (next: SshConfig) => {
      configs = configs.map((c) => (c.id === next.id ? next : c));
      return next;
    };

    const transport = createRouterTransport(({ service }) => {
      service(HostService, {
        hostStatus: () => create(HostStatusResponseSchema, { hostVersion: "preview-1", incarnationId: "inc-preview" }),
        async *subscribe(_req, ctx) {
          yield create(SubscribeResponseSchema, { kind: { case: "snapshot", value: { sequence: 1n, incarnationId: "inc-preview", state: new Uint8Array() } } });
          if (_req.topic.startsWith("ui:")) {
            yield* uiFeed.stream(_req.topic, ctx.signal);
            return;
          }
          await new Promise<void>((resolve) => {
            if (ctx.signal.aborted) resolve();
            else ctx.signal.addEventListener("abort", () => resolve(), { once: true });
          });
        },
      });
      service(UiActionsService, {
        muteUISession: (req) => {
          record.mutes.push({ sessionId: req.sessionId, screen: req.screen });
          return create(MuteUISessionResponseSchema, {});
        },
      });
      service(SshConfigService, {
        list: (req) => {
          const visible = configs.filter((c) => c.scopeKind === SshScopeKind.GLOBAL || c.workspaceId === req.workspaceId);
          // A locked vault withholds everything but id, name and scope.
          return create(ListResponseSchema, {
            configs: locked
              ? visible.map((c) => create(SshConfigSchema, { id: c.id, name: c.name, scopeKind: c.scopeKind, workspaceId: c.workspaceId }))
              : visible,
            detailsWithheld: locked,
          });
        },
        save: (req) => {
          // The host answers a locked vault with FailedPrecondition and no SSH code of its own.
          if (locked) throw new ConnectError("vault is locked", Code.FailedPrecondition);
          const input = req.config;
          if (!input) throw hostError(Code.InvalidArgument, "ssh.invalid_config");
          record.saves.push({
            name: input.name,
            id: input.id,
            auth: SshAuth[input.auth] ?? "",
            saveMode: SshSaveMode[input.saveMode] ?? "",
            scope: SshScopeKind[input.scopeKind] ?? "",
            keyPath: input.keyPath,
            secretLength: req.secret.byteLength,
            clearSecret: req.clearSecret,
          });
          if (configs.some((c) => c.name === input.name && c.id !== input.id && c.scopeKind === input.scopeKind))
            throw hostError(Code.AlreadyExists, "ssh.name_taken");
          const existing = find(input.id);
          const keeps = existing && !req.clearSecret;
          const next = create(SshConfigSchema, {
            ...input,
            id: existing ? existing.id : `cfg-${++sequence}`,
            trustedHostKeys: existing?.trustedHostKeys ?? [],
            hasSecret: input.saveMode !== SshSaveMode.NEVER && (req.secret.byteLength > 0 || Boolean(keeps && existing?.hasSecret)),
            createdAt: existing?.createdAt ?? timestampFromMs(NOW),
            updatedAt: timestampFromMs(NOW),
          });
          configs = existing ? configs.map((c) => (c.id === next.id ? next : c)) : [...configs, next];
          return create(SaveResponseSchema, { config: next });
        },
        delete: (req) => {
          record.deletes.push({ id: req.id, confirm: req.confirm });
          const users = configs.filter((c) => c.proxyJumpId === req.id);
          // The preview pretends two more configurations in other workspaces use the bastion.
          const hidden = req.id === "cfg-bastion" ? 2 : 0;
          if ((users.length > 0 || hidden > 0) && !req.confirm) {
            return create(DeleteResponseSchema, {
              deleted: false,
              users: users.map((u) => create(SshConfigUserSchema, { kind: "ssh_config", id: u.id, name: u.name })),
              hiddenUsers: hidden,
            });
          }
          configs = configs.filter((c) => c.id !== req.id);
          return create(DeleteResponseSchema, { deleted: true });
        },
        duplicate: (req) => {
          record.duplicates.push(req.id);
          const original = find(req.id);
          if (!original) throw hostError(Code.NotFound, "ssh.not_found");
          const copy = create(SshConfigSchema, {
            ...original,
            id: `cfg-${++sequence}`,
            name: `${original.name} (copy)`,
            hasSecret: false,
            trustedHostKeys: [],
          });
          configs = [...configs, copy];
          return create(DuplicateResponseSchema, { config: copy });
        },
        importCandidates: () =>
          create(ImportCandidatesResponseSchema, {
            candidates: [
              create(SshImportCandidateSchema, {
                alias: "prod-db",
                host: "10.0.4.12",
                port: 2200,
                user: "ops",
                keyPath: "~/.ssh/prod_ed25519",
                proxyJump: "ops@bastion.example.internal",
              }),
              create(SshImportCandidateSchema, {
                alias: "staging-web",
                host: "staging.example.internal",
                port: 22,
                user: "deploy",
                keyPath: "~/.ssh/id_ed25519",
              }),
              create(SshImportCandidateSchema, { alias: "github", host: "github.com", port: 22, user: "git" }),
            ],
            issues: [
              create(SshImportIssueSchema, { file: 0, line: 41, reason: "wildcard_host" }),
              create(SshImportIssueSchema, { file: 1, line: 7, reason: "include_outside_ssh_dir" }),
            ],
          }),
        async *test(req, ctx) {
          record.tests += 1;
          const target = find(req.id);
          if (!target) throw hostError(Code.NotFound, "ssh.not_found");
          // The host takes a provided secret by the id of the hop's configuration, as that hop starts, before its host key is checked.
          const taken = new Map<string, number | null>();
          const take = (id: string) => {
            taken.set(id, provided.get(id) ?? null);
            provided.delete(id);
          };
          const failStep = (s: SshStep, hop: SshHop, code: string, extra: { fingerprint?: string; knownFingerprints?: string[] } = {}) => {
            const failed = create(SshTestStepSchema, { step: s, hop, status: SshStepStatus.FAILED, errorCode: code, ...extra });
            return [
              create(TestResponseSchema, { event: { case: "step", value: failed } }),
              create(TestResponseSchema, { event: { case: "result", value: create(SshTestResultSchema, { ok: false, failed }) } }),
            ];
          };
          const stepAt = (s: SshStep, hop: SshHop, status: SshStepStatus) =>
            create(TestResponseSchema, { event: { case: "step", value: create(SshTestStepSchema, { step: s, hop, status }) } });
          const presentedBy = (c: SshConfig): string =>
            c.host === HOSTS.unknown
              ? FP_UNKNOWN
              : c.host === HOSTS.changed
                ? FP_CHANGED_NEW
                : c.host === HOSTS.revoked
                  ? FP_REVOKED
                  : c.host === HOSTS.never
                    ? neverPresents
                    : c.host === HOSTS.jump
                      ? FP_JUMP
                      : c.host === HOSTS.inner
                        ? FP_INNER
                        : FP_KNOWN;

          // One hop after its network steps: the handshake, the host key, and authentication.
          const hopSteps = function* (c: SshConfig, hop: SshHop): Generator<ReturnType<typeof stepAt>, ReturnType<typeof failStep> | null> {
            take(c.id);
            yield stepAt(SshStep.HANDSHAKE, hop, SshStepStatus.OK);
            yield stepAt(SshStep.HOST_KEY, hop, SshStepStatus.RUNNING);
            const presented = presentedBy(c);
            if (c.host === HOSTS.revoked) return failStep(SshStep.HOST_KEY, hop, "ssh.host_key_revoked", { fingerprint: presented });
            if (!c.trustedHostKeys.includes(presented)) {
              return c.trustedHostKeys.length > 0
                ? failStep(SshStep.HOST_KEY, hop, "ssh.host_key_changed", { fingerprint: presented, knownFingerprints: [...c.trustedHostKeys] })
                : failStep(SshStep.HOST_KEY, hop, "ssh.host_key_unknown", { fingerprint: presented });
            }
            yield stepAt(SshStep.HOST_KEY, hop, SshStepStatus.OK);
            yield stepAt(SshStep.AUTH, hop, SshStepStatus.RUNNING);
            if (c.saveMode === SshSaveMode.NEVER && taken.get(c.id) === null) {
              return failStep(SshStep.AUTH, hop, c.auth === SshAuth.PASSWORD ? "ssh.password_required" : "ssh.passphrase_required");
            }
            yield stepAt(SshStep.AUTH, hop, SshStepStatus.OK);
            return null;
          };

          const jump = target.proxyJumpId === "" ? undefined : find(target.proxyJumpId);
          const hops: { c: SshConfig; hop: SshHop; direct: boolean }[] = jump
            ? [
                { c: jump, hop: SshHop.JUMP, direct: true },
                { c: target, hop: SshHop.TARGET, direct: false },
              ]
            : [{ c: target, hop: SshHop.TARGET, direct: true }];

          yield stepAt(SshStep.DNS, hops[0]?.hop ?? SshHop.TARGET, SshStepStatus.RUNNING);
          yield stepAt(SshStep.DNS, hops[0]?.hop ?? SshHop.TARGET, SshStepStatus.OK);
          yield stepAt(SshStep.TCP, hops[0]?.hop ?? SshHop.TARGET, SshStepStatus.RUNNING);
          if (control.hold) {
            await new Promise<void>((resolve) => {
              gate = resolve;
              ctx.signal.addEventListener("abort", () => resolve(), { once: true });
            });
          }
          yield stepAt(SshStep.TCP, hops[0]?.hop ?? SshHop.TARGET, SshStepStatus.OK);
          for (const h of hops) {
            if (!h.direct) {
              yield stepAt(SshStep.JUMP, SshHop.TARGET, SshStepStatus.RUNNING);
              yield stepAt(SshStep.JUMP, SshHop.TARGET, SshStepStatus.OK);
            }
            // The first hop's name lookup and connection were sent above, with the hold in the middle.
            const run = hopSteps(h.c, h.hop);
            let next = run.next();
            while (!next.done) {
              yield next.value;
              next = run.next();
            }
            if (next.value) {
              yield* next.value;
              return;
            }
          }
          yield stepAt(SshStep.CHANNEL, SshHop.TARGET, SshStepStatus.RUNNING);
          yield stepAt(SshStep.CHANNEL, SshHop.TARGET, SshStepStatus.OK);
          yield create(TestResponseSchema, {
            event: {
              case: "result",
              value: create(SshTestResultSchema, { ok: true, warnings: target.id === "cfg-bastion" ? ["key_file_mode_wider_than_0600"] : [] }),
            },
          });
        },
        trustHostKey: (req) => {
          record.trusts.push({ id: req.id, fingerprint: req.fingerprint });
          const cfg = find(req.id);
          if (!cfg) throw hostError(Code.NotFound, "ssh.not_found");
          if (cfg.host === HOSTS.revoked) throw hostError(Code.FailedPrecondition, "ssh.host_key_revoked");
          const trusted = cfg.trustedHostKeys.includes(req.fingerprint) ? cfg.trustedHostKeys : [...cfg.trustedHostKeys, req.fingerprint];
          return create(TrustHostKeyResponseSchema, { config: replace(create(SshConfigSchema, { ...cfg, trustedHostKeys: trusted })) });
        },
        provideSecret: (req) => {
          record.provides.push({ id: req.id, secretLength: req.secret.byteLength });
          provided.set(req.id, req.secret.byteLength);
          // The vendor host rotates its key as the user answers the first prompt, so the attempt that consumes the secret fails before authentication.
          if (find(req.id)?.host === HOSTS.never && record.provides.length === 1) neverPresents = FP_NEVER_B;
          return create(ProvideSecretResponseSchema, {});
        },
      });
      service(WorkspaceService, {
        listWorkspaces: () =>
          create(ListWorkspacesResponseSchema, { workspaces: SAMPLE_WORKSPACES.map((x) => create(WorkspaceSummarySchema, { id: x.id, name: x.name })) }),
      });
    });

    const mgr = new HostConnectionManager({ transport });
    const data = createHostData({ transport, manager: mgr, agentUiClaim: async () => true });
    refresh = () => void data.queryClient.invalidateQueries({ queryKey: ["ssh"] });
    return { hostData: data, manager: mgr };
  }, [scene]);

  useEffect(() => {
    manager.start();
    return () => {
      void manager.stop();
    };
  }, [manager]);

  useEffect(() => applyThemeMode(theme), [theme]);

  // The file dialog of the real app, so the Choose file button shows: a fixed key path. A spec may install its own first.
  useEffect(() => {
    const g = globalThis as unknown as { fugue?: { pickKeyFile?: (start?: string) => Promise<string | null> } };
    if (!g.fugue?.pickKeyFile) g.fugue = { ...g.fugue, pickKeyFile: async () => "/home/dev/.ssh/id_ed25519" };
  }, []);

  const frameData = useMemo<FrameData>(() => {
    const pane = { kind: "ssh" as const, title: "SSH configurations", workspaceId: "ws-fugue" };
    // The agent scene starts with nothing but an empty slot: the screen is opened by a request, beside it.
    const start = scene === "agent" ? { kind: "empty" as const, title: "Empty slot" } : pane;
    return { workspaces: SAMPLE_WORKSPACES, sessions: SAMPLE_SESSIONS, initialPanes: [start], fillPanes: [pane] };
  }, [scene]);

  return (
    <HostDataProvider data={hostData}>
      {scene === "picker" ? <PickerScene /> : <AgentAppFrame initialTheme={theme} platformOverride="linux" initialPreset="1-up" data={frameData} />}
    </HostDataProvider>
  );
}

/** The shared picker alone, as the Database connection form will embed it. */
function PickerScene() {
  const [value, setValue] = useState("cfg-bastion");
  return (
    <TooltipProvider>
      <div className="flex min-h-screen items-start justify-center bg-app-bg p-xxl">
        <div className="w-[480px]">
          <PanelCard title="SSH" description="Reach the database through an SSH configuration.">
            <SshConfigPicker value={value} onChange={setValue} workspaceId="ws-fugue" />
          </PanelCard>
        </div>
      </div>
    </TooltipProvider>
  );
}
