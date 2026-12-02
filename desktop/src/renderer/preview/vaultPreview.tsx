// A vault slot on a stateful in-memory host, for the Playwright specs: setup,
// unlock (passphrase or recovery key), lock, and the secret store's put and
// delete all change what the next read answers. The fake never keeps a secret
// value; it records only its length, so a spec can tell a value was sent
// without the page ever holding one outside the form.

import { create } from "@bufbuild/protobuf";
import { timestampFromMs } from "@bufbuild/protobuf/wkt";
import { Code, ConnectError, createRouterTransport } from "@connectrpc/connect";
import { useEffect, useMemo } from "react";
import { ErrorDetailSchema } from "../../gen/fugue/host/v1/error_detail_pb";
import { SubscribeResponseSchema } from "../../gen/fugue/host/v1/event_pb";
import { HostService } from "../../gen/fugue/host/v1/host_pb";
import { HostStatusResponseSchema } from "../../gen/fugue/host/v1/status_pb";
import {
  DeleteSecretResponseSchema,
  ListSecretsResponseSchema,
  PutSecretResponseSchema,
  type SecretMeta,
  SecretMetaSchema,
  SecretScopeKind,
  SecretService,
} from "../../gen/fugue/secrets/v1/secrets_pb";
import {
  GetStatusResponseSchema,
  LockResponseSchema,
  SetupResponseSchema,
  UnlockResponseSchema,
  UnlockWithRecoveryResponseSchema,
  VaultService,
  VaultStatusSchema,
} from "../../gen/fugue/vault/v1/vault_pb";
import { ListWorkspacesResponseSchema, WorkspaceService, WorkspaceSummarySchema } from "../../gen/fugue/workspace/v1/workspace_pb";
import type { ThemeMode } from "../../kit";
import { createHostData, HostDataProvider } from "../data";
import { AppFrame } from "../frame/AppFrame";
import type { FrameData } from "../frame/frameData";
import { SAMPLE_SESSIONS, SAMPLE_WORKSPACES } from "../frame/sampleData";
import { HostConnectionManager } from "../rpc/hostConnection";

type VaultScene = "setup" | "locked" | "unlocked";

/** The passphrase and recovery key this fake host accepts. */
const PREVIEW_PASSPHRASE = "preview passphrase 1";
const PREVIEW_RECOVERY_KEY = "PREVIEW-RECOVERY-KEY-0000-1111-2222";

const NOW = Date.UTC(2026, 10, 30, 9, 30);

function sceneParam(): VaultScene {
  const param = new URLSearchParams(window.location.search).get("scene");
  return param === "setup" || param === "locked" ? param : "unlocked";
}

function themeParam(): ThemeMode {
  return new URLSearchParams(window.location.search).get("theme") === "dark" ? "dark" : "light";
}

function hostError(code: Code, publicCode: string): ConnectError {
  return new ConnectError("preview host refusal", code, undefined, [{ desc: ErrorDetailSchema, value: { code: publicCode } }]);
}

function seedSecrets(): SecretMeta[] {
  const meta = (secretId: string, scopeKind: SecretScopeKind, scopeId: string, name: string, description: string, at: number) =>
    create(SecretMetaSchema, { secretId, scopeKind, scopeId, name, description, createdAt: timestampFromMs(at), updatedAt: timestampFromMs(at) });
  return [
    meta("sec-g1", SecretScopeKind.GLOBAL, "", "OPENAI_API_KEY", "Shared model key", NOW - 86_400_000),
    meta("sec-g2", SecretScopeKind.GLOBAL, "", "GITHUB_TOKEN", "", NOW - 3_600_000),
    meta("sec-w1", SecretScopeKind.WORKSPACE, "ws-fugue", "STAGING_DB_URL", "Staging replica", NOW - 600_000),
    meta("sec-w2", SecretScopeKind.WORKSPACE, "ws-other", "OTHER_WORKSPACE_TOKEN", "Hidden from this slot", NOW),
  ];
}

export interface VaultPreviewRecord {
  readonly puts: { name: string; scopeKind: string; scopeId: string; valueLength: number }[];
  readonly deletes: string[];
}

export function VaultPreview() {
  const theme = themeParam();
  const scene = sceneParam();

  const { hostData, manager } = useMemo(() => {
    let state = scene === "setup" ? "not_configured" : scene === "locked" ? "locked" : "unlocked";
    let revision = 1n;
    let secrets = seedSecrets();
    const record: VaultPreviewRecord = { puts: [], deletes: [] };
    (window as unknown as { __vaultPreviewRecorded?: VaultPreviewRecord }).__vaultPreviewRecorded = record;

    const status = () => create(VaultStatusSchema, { state, revision, incarnation: "inc-preview" });
    const move = (next: string) => {
      state = next;
      revision += 1n;
      return status();
    };

    const transport = createRouterTransport(({ service }) => {
      service(HostService, {
        hostStatus: () => create(HostStatusResponseSchema, { hostVersion: "preview-1", incarnationId: "inc-preview" }),
        async *subscribe(_req, ctx) {
          yield create(SubscribeResponseSchema, { kind: { case: "snapshot", value: { sequence: 1n, incarnationId: "inc-preview", state: new Uint8Array() } } });
          await new Promise<void>((resolve) => {
            if (ctx.signal.aborted) resolve();
            else ctx.signal.addEventListener("abort", () => resolve(), { once: true });
          });
        },
      });
      service(VaultService, {
        getStatus: () => create(GetStatusResponseSchema, { status: status() }),
        setup: (req) => {
          if (state !== "not_configured") throw hostError(Code.FailedPrecondition, "vault.already_configured");
          if (req.passphrase.byteLength < 8) throw hostError(Code.InvalidArgument, "request.invalid");
          return create(SetupResponseSchema, { status: move("unlocked"), recoveryKey: new TextEncoder().encode(PREVIEW_RECOVERY_KEY) });
        },
        unlock: (req) => {
          if (new TextDecoder().decode(req.passphrase) !== PREVIEW_PASSPHRASE) throw hostError(Code.PermissionDenied, "vault.invalid_passphrase");
          return create(UnlockResponseSchema, { status: move("unlocked") });
        },
        unlockWithRecovery: (req) => {
          if (new TextDecoder().decode(req.recoveryKey) !== PREVIEW_RECOVERY_KEY) throw hostError(Code.PermissionDenied, "vault.invalid_passphrase");
          return create(UnlockWithRecoveryResponseSchema, { status: move("unlocked") });
        },
        lock: () => create(LockResponseSchema, { status: move("locked") }),
      });
      service(SecretService, {
        // Metadata stays readable while the vault is locked (INV-09).
        listSecrets: () => create(ListSecretsResponseSchema, { secrets }),
        putSecret: (req) => {
          if (state !== "unlocked") throw hostError(Code.FailedPrecondition, "vault.locked");
          record.puts.push({ name: req.name, scopeKind: SecretScopeKind[req.scopeKind] ?? "", scopeId: req.scopeId, valueLength: req.value.byteLength });
          const existing = secrets.find((s) => s.name === req.name && s.scopeKind === req.scopeKind && s.scopeId === req.scopeId);
          const next = create(SecretMetaSchema, {
            secretId: existing?.secretId ?? `sec-${secrets.length + 1}`,
            scopeKind: req.scopeKind,
            scopeId: req.scopeId,
            name: req.name,
            description: existing ? existing.description : req.description,
            createdAt: existing?.createdAt ?? timestampFromMs(NOW),
            updatedAt: timestampFromMs(NOW),
          });
          secrets = [...secrets.filter((s) => s.secretId !== next.secretId), next];
          return create(PutSecretResponseSchema, { secret: next });
        },
        deleteSecret: (req) => {
          if (state !== "unlocked") throw hostError(Code.FailedPrecondition, "vault.locked");
          record.deletes.push(req.secretId);
          secrets = secrets.filter((s) => s.secretId !== req.secretId);
          return create(DeleteSecretResponseSchema, { deleted: true });
        },
      });
      service(WorkspaceService, {
        listWorkspaces: () =>
          create(ListWorkspacesResponseSchema, { workspaces: SAMPLE_WORKSPACES.map((w) => create(WorkspaceSummarySchema, { id: w.id, name: w.name })) }),
      });
    });

    const mgr = new HostConnectionManager({ transport });
    return { hostData: createHostData({ transport, manager: mgr }), manager: mgr };
  }, [scene]);

  useEffect(() => {
    manager.start();
    return () => {
      void manager.stop();
    };
  }, [manager]);

  const frameData = useMemo<FrameData>(() => {
    const pane = { kind: "vault" as const, title: "Vault & Secrets", workspaceId: "ws-fugue" };
    return { workspaces: SAMPLE_WORKSPACES, sessions: SAMPLE_SESSIONS, initialPanes: [pane], fillPanes: [pane] };
  }, []);

  return (
    <HostDataProvider data={hostData}>
      <AppFrame initialTheme={theme} platformOverride="linux" initialPreset="1-up" data={frameData} />
    </HostDataProvider>
  );
}
