// Controlled preview scene for Failure UX (FUG-149, DA-E05).
// Only reachable outside `app://` via previewGate.ts.

import { createRouterTransport } from "@connectrpc/connect";
import { useEffect, useMemo, useState } from "react";
import { TaskService } from "../../gen/fugue/tasks/v1/tasks_pb";
import { VendorService } from "../../gen/fugue/vendors/v1/vendors_pb";
import { applyThemeMode, type ThemeMode } from "../../kit";
import {
  createHostData,
  deriveWindowFailureBanners,
  type FailureActionKind,
  HostDataProvider,
  NO_CAPABILITY_VM,
  type PausedAccountVM,
  type UnknownTaskVM,
  type VendorProbeVM,
} from "../data";
import { FailureBannerStack } from "../modules/failure";
import { StoppedSessionBanner } from "../modules/session/StoppedSessionBanner";
import { UnknownTaskRecoveryCard } from "../modules/tasks/UnknownTaskRecoveryCard";
import { HostConnectionManager, type HostConnectionState } from "../rpc/hostConnection";

const SAMPLE_UNKNOWN_TASK: UnknownTaskVM = {
  teamId: "team-1",
  taskId: "task-42",
  role: "implementer",
  goal: "Apply database migration 0019",
  worktreeState: "dirty",
  diffText: "diff --git a/internal/store/0019.sql b/internal/store/0019.sql\n+ALTER TABLE sessions ADD COLUMN detached_at TEXT;",
  diffTruncated: false,
  failureCode: "commit_unknown",
};

const SAMPLE_DETACHED = { sessionId: "sess-detached-1", state: "detached", closeReason: "", resumable: true, resumeBlock: "" } as const;
const SAMPLE_CLOSED = { sessionId: "sess-closed-1", state: "closed", closeReason: "vendor_exit", resumable: true, resumeBlock: "" } as const;
const SAMPLE_CLOSED_BLOCKED = { sessionId: "sess-closed-2", state: "closed", closeReason: "user_request", resumable: false, resumeBlock: "no_handle" } as const;

const SAMPLE_PAUSED_ACCOUNT: PausedAccountVM = {
  vendor: "claude",
  accountName: "work-sub",
  resetsAt: "2026-12-03T04:00:00Z",
};

const PROBE_MISSING: VendorProbeVM = {
  vendor: "claude",
  outcome: "not_installed",
  login: "unknown",
  version: "",
  capability: NO_CAPABILITY_VM,
};

const PROBE_LOGGED_OUT: VendorProbeVM = {
  vendor: "codex",
  outcome: "ok",
  login: "logged_out",
  version: "0.42.0",
  capability: NO_CAPABILITY_VM,
};

export function FailurePreview() {
  const params = new URLSearchParams(window.location.search);
  const theme: ThemeMode = params.get("theme") === "dark" ? "dark" : "light";
  const scenario = params.get("scenario") ?? "all";
  const scale = Number(params.get("scale") ?? "100");

  useEffect(() => {
    applyThemeMode(theme);
    if (scale === 125) {
      document.documentElement.style.fontSize = "125%";
    }
    return () => {
      document.documentElement.style.fontSize = "";
    };
  }, [theme, scale]);

  const [lastAction, setLastAction] = useState<string>("");
  const [dismissed, setDismissed] = useState<ReadonlySet<string>>(() => new Set());
  const [detachedResolved, setDetachedResolved] = useState<string>("");
  const [taskResolved, setTaskResolved] = useState<string>("");

  const hostData = useMemo(() => {
    const transport = createRouterTransport(({ service }) => {
      service(VendorService, {
        resumeSession(req) {
          setDetachedResolved(`resumed:${req.sessionId}`);
          return {};
        },
        closeSession(req) {
          setDetachedResolved(`closed:${req.sessionId}`);
          return {};
        },
      });
      service(TaskService, {
        recoverTask(req) {
          setTaskResolved(`${req.decision}:${req.taskId}`);
          return {};
        },
      });
    });
    const manager = new HostConnectionManager({ transport });
    return createHostData({ transport, manager });
  }, []);

  const connection: HostConnectionState =
    scenario === "host-down" || scenario === "all"
      ? { state: "disconnected", reason: "connection closed" }
      : scenario === "incompatible"
        ? { state: "incompatible", reason: "host speaks v2" }
        : scenario === "data-dir-in-use"
          ? { state: "disconnected", reason: "data_dir_in_use" }
          : scenario === "store-unsupported"
            ? { state: "disconnected", reason: "store_unsupported" }
            : { state: "connected", hostVersion: "0.1.0", incarnationId: "inc-preview" };

  const probes: readonly VendorProbeVM[] =
    scenario === "vendor-missing"
      ? [PROBE_MISSING]
      : scenario === "vendor-login"
        ? [PROBE_LOGGED_OUT]
        : scenario === "all"
          ? [PROBE_MISSING, PROBE_LOGGED_OUT]
          : [];

  const banners = deriveWindowFailureBanners({
    connection,
    dataDir: "/home/user/.local/share/fugue",
    probes,
    vaultLocked: scenario === "all" || scenario === "paused-vault",
    waitingVaultSessions: scenario === "all" || scenario === "paused-vault" ? 2 : 0,
    pausedAccounts: scenario === "all" || scenario === "paused-vault" ? [SAMPLE_PAUSED_ACCOUNT] : [],
    dismissedPinKeys: dismissed,
    // A fixed clock and zone keep the golden shots deterministic.
    timeFormat: { locale: "en-US", timeZone: "UTC", nowMs: Date.parse("2026-12-01T01:00:00Z") },
  });

  const handleAction = (action: FailureActionKind) => {
    setLastAction(action);
  };

  const handleDismiss = (pinKey: string) => {
    setDismissed((prev) => new Set([...prev, pinKey]));
  };

  return (
    <HostDataProvider data={hostData}>
      <div data-testid="failure-preview-root" className="min-h-screen w-full bg-app-bg p-lg text-fg">
        <div className="mx-auto flex max-w-3xl flex-col gap-md">
          <FailureBannerStack banners={banners} onAction={handleAction} onDismiss={handleDismiss} />

          {scenario === "all" || scenario === "detached" ? (
            <StoppedSessionBanner session={SAMPLE_DETACHED} onNewSession={() => setDetachedResolved("new-session:sess-detached-1")} />
          ) : null}
          {scenario === "closed" ? (
            <StoppedSessionBanner session={SAMPLE_CLOSED} onNewSession={() => setDetachedResolved("new-session:sess-closed-1")} />
          ) : null}
          {scenario === "closed-no-resume" ? (
            <StoppedSessionBanner session={SAMPLE_CLOSED_BLOCKED} onNewSession={() => setDetachedResolved("new-session:sess-closed-2")} />
          ) : null}

          {scenario === "all" || scenario === "unknown-task" ? <UnknownTaskRecoveryCard task={SAMPLE_UNKNOWN_TASK} /> : null}

          {lastAction ? (
            <div data-testid="failure-last-action" className="text-small text-fg-muted">
              action:{lastAction}
            </div>
          ) : null}
          {detachedResolved ? (
            <div data-testid="detached-resolved" className="text-small text-fg-muted">
              {detachedResolved}
            </div>
          ) : null}
          {taskResolved ? (
            <div data-testid="task-resolved" className="text-small text-fg-muted">
              {taskResolved}
            </div>
          ) : null}
        </div>
      </div>
    </HostDataProvider>
  );
}
