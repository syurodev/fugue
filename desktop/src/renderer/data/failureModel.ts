// Failure UX view models and pure error classification (FUG-149, desktop-app §6,
// activation §3). Every RPC and stream error is mapped strictly from the host's
// typed public error code and Connect status code; rawMessage, stack traces and
// transport internals never cross into the DOM.

import { Code, ConnectError } from "@connectrpc/connect";
import { publicCodeOf, retryAfterSecondsOf } from "../rpc/errorDetails";
import type { HostConnectionState } from "../rpc/hostConnection";
import { VENDOR_LABELS, type VendorId, type VendorProbeVM } from "./composerTypes";
import { formatTimestamp, type TimestampFormat } from "./formatTimestamp";

export type FailureTone = "info" | "warning" | "danger";

export type FailureCode =
  | "host.unavailable"
  | "host.incompatible"
  | "host.data_dir_in_use"
  | "host.store_unsupported"
  | "vault.locked"
  | "vault.rate_limited"
  | "vendor.not_installed"
  | "vendor.needs_login"
  | "vendor.capacity"
  | "vendor.session_state"
  | "account.paused"
  | "session.detached"
  | "task.unknown"
  | "budget.exceeded"
  | "rate_limited"
  | "failed";

export type FailureActionKind = "retry" | "open_accounts" | "open_vault" | "resume_session" | "close_session";

export interface ClassifiedFailure {
  readonly code: FailureCode;
  readonly tone: FailureTone;
  readonly title: string;
  readonly message: string;
  readonly retryAfterSeconds: number;
  readonly action?: FailureActionKind;
  readonly actionLabel?: string;
}

/** A window-level failure banner derived from connection, probe, vault or account state. */
export interface WindowFailureBanner {
  readonly id: string;
  readonly kind: FailureTone;
  readonly title: string;
  readonly message: string;
  readonly action?: FailureActionKind;
  readonly actionLabel?: string;
  readonly dismissible: boolean;
  /** Pin key for dismissible banners so a changed underlying state re-shows it. */
  readonly pinKey?: string;
}

/** Explicit recovery choices for a task in the `unknown` state (activation §3, desktop-app §6). */
export type TaskRecoveryDecision = "continue" | "keep_diff" | "cancel";

/** Read model for a task that entered `unknown` after a host restart or result-gate refusal. */
export interface UnknownTaskVM {
  readonly teamId: string;
  readonly taskId: string;
  readonly role: string;
  readonly goal: string;
  readonly worktreeState: string;
  readonly diffText: string;
  readonly diffTruncated: boolean;
  readonly failureCode: string;
}

/** Read model for a paused vendor account; `resetsAt` is host-reported verbatim, never guessed. */
export interface PausedAccountVM {
  readonly vendor: VendorId;
  readonly accountName: string;
  /** Host-reported reset timestamp or duration, rendered verbatim when present. */
  readonly resetsAt: string;
}

/** Typed error wrapper thrown by failure UX actions; never carries raw host text. */
export class FailureActionError extends Error {
  readonly classified: ClassifiedFailure;
  constructor(classified: ClassifiedFailure) {
    super(classified.code);
    this.name = "FailureActionError";
    this.classified = classified;
  }
}

function formatRetryWait(seconds: number): string {
  if (seconds <= 0) return "Try again in a moment.";
  if (seconds === 1) return "Wait 1 second, then try again.";
  return `Wait ${seconds} seconds, then try again.`;
}

/**
 * Classifies any host/transport error into a safe, typed failure model.
 * Uses only the host's public error code, `retry_after_seconds`, and Connect
 * status code — never `rawMessage` or `error.message`.
 */
export function classifyHostError(error: unknown): ClassifiedFailure {
  if (error instanceof FailureActionError) return error.classified;
  const failure = ConnectError.from(error);
  const pub = publicCodeOf(failure);
  const retryAfter = retryAfterSecondsOf(failure);

  switch (pub) {
    case "host.unavailable":
      return {
        code: "host.unavailable",
        tone: "danger",
        title: "Connection to the Fugue core lost",
        message: "The host is not reachable right now. Fugue reconnects automatically when it returns.",
        retryAfterSeconds: retryAfter,
        action: "retry",
        actionLabel: "Retry",
      };
    case "host.incompatible":
    case "unsupported_version":
      return {
        code: "host.incompatible",
        tone: "danger",
        title: "Fugue app and host versions do not match",
        message: "Upgrade Fugue (the host or the app) so both speak a common Host API version.",
        retryAfterSeconds: 0,
      };
    case "host.data_dir_in_use":
      return {
        code: "host.data_dir_in_use",
        tone: "danger",
        title: "Execution store unavailable",
        message: "Another process holds the Fugue data directory. Close that process, then open Fugue again.",
        retryAfterSeconds: 0,
      };
    case "host.store_unsupported":
      return {
        code: "host.store_unsupported",
        tone: "danger",
        title: "Execution store unavailable",
        message: "This data directory was written by a newer Fugue version and was left untouched. Upgrade Fugue to open it.",
        retryAfterSeconds: 0,
      };
    case "vault.locked":
    case "vendor.vault_locked":
      return {
        code: "vault.locked",
        tone: "warning",
        title: "Vault is locked",
        message: "Unlock the vault with your Master Password to continue.",
        retryAfterSeconds: 0,
        action: "open_vault",
        actionLabel: "Unlock vault",
      };
    case "vault.rate_limited":
      return {
        code: "vault.rate_limited",
        tone: "warning",
        title: "Too many unlock attempts",
        message: formatRetryWait(retryAfter),
        retryAfterSeconds: retryAfter,
      };
    case "vendor.not_installed":
      return {
        code: "vendor.not_installed",
        tone: "danger",
        title: "Vendor CLI not installed",
        message: "Install the vendor CLI on this machine, then retry.",
        retryAfterSeconds: 0,
      };
    case "vendor.needs_login":
    case "vendor.logged_out":
      return {
        code: "vendor.needs_login",
        tone: "warning",
        title: "Vendor sign-in required",
        message: "Sign in through Accounts using the vendor CLI's own login flow, then try again.",
        retryAfterSeconds: 0,
        action: "open_accounts",
        actionLabel: "Sign in",
      };
    case "vendor.capacity":
      return {
        code: "vendor.capacity",
        tone: "warning",
        title: "Session limit reached",
        message: "The vendor has no free session capacity right now. Close an active session or try again shortly.",
        retryAfterSeconds: retryAfter,
        action: "retry",
        actionLabel: "Retry",
      };
    case "vendor.session_state":
      return {
        code: "vendor.session_state",
        tone: "warning",
        title: "Session cannot be resumed",
        message: "The host refused to resume this session. Start a new session, or restart the Fugue host if the previous process may still be running.",
        retryAfterSeconds: 0,
      };
    case "account.paused":
      return {
        code: "account.paused",
        tone: "warning",
        title: "Account paused",
        message: "This account is paused until its vendor quota resets. Wait for reset or switch accounts.",
        retryAfterSeconds: retryAfter,
        action: "open_accounts",
        actionLabel: "Open Accounts",
      };
    case "session.detached":
      return {
        code: "session.detached",
        tone: "warning",
        title: "Session detached",
        message: "The host restarted while this session was active. Resume it or close it.",
        retryAfterSeconds: 0,
        action: "resume_session",
        actionLabel: "Resume",
      };
    case "task.unknown":
      return {
        code: "task.unknown",
        tone: "warning",
        title: "Task state is unknown",
        message: "Inspect the worktree diff and choose Continue, Keep diff, or Cancel.",
        retryAfterSeconds: 0,
      };
    case "budget.exceeded":
      return {
        code: "budget.exceeded",
        tone: "warning",
        title: "Budget limit reached",
        message: "This run reached its configured budget limit. Extend the budget or end the run.",
        retryAfterSeconds: 0,
      };
    case "rate_limited":
      return {
        code: "rate_limited",
        tone: "warning",
        title: "Rate limit reached",
        message: formatRetryWait(retryAfter),
        retryAfterSeconds: retryAfter,
        action: "retry",
        actionLabel: "Retry",
      };
  }

  if (failure.code === Code.Unavailable || failure.code === Code.DeadlineExceeded) {
    return {
      code: "host.unavailable",
      tone: "danger",
      title: "Connection to the Fugue core lost",
      message: "The host did not respond in time. Fugue reconnects automatically when it returns.",
      retryAfterSeconds: retryAfter,
      action: "retry",
      actionLabel: "Retry",
    };
  }
  if (failure.code === Code.ResourceExhausted) {
    return {
      code: "rate_limited",
      tone: "warning",
      title: "Rate limit reached",
      message: formatRetryWait(retryAfter),
      retryAfterSeconds: retryAfter,
      action: "retry",
      actionLabel: "Retry",
    };
  }
  if (failure.code === Code.Unauthenticated) {
    return {
      code: "vendor.needs_login",
      tone: "warning",
      title: "Sign-in required",
      message: "Sign in through Accounts using the vendor CLI's own login flow.",
      retryAfterSeconds: 0,
      action: "open_accounts",
      actionLabel: "Sign in",
    };
  }
  return {
    code: "failed",
    tone: "danger",
    title: "Request refused",
    message: "The host refused this request. Check the connection and try again.",
    retryAfterSeconds: retryAfter,
    action: "retry",
    actionLabel: "Retry",
  };
}

export interface WindowFailureInput {
  readonly connection: HostConnectionState;
  readonly dataDir?: string;
  readonly probes: readonly VendorProbeVM[];
  readonly probeError?: ClassifiedFailure | null;
  readonly vaultLocked?: boolean;
  readonly waitingVaultSessions?: number;
  readonly pausedAccounts?: readonly PausedAccountVM[];
  readonly dismissedPinKeys?: ReadonlySet<string>;
  /** Clock, locale and zone for reset times; only the display changes, never the host value. */
  readonly timeFormat?: TimestampFormat;
}

/**
 * Derives window-level failure banners in priority order (desktop-app §6,
 * activation §3, parity with Gio `failureux.go`). Pure and deterministic.
 * Note (FUG-158): no tested-version range warning banner is emitted.
 */
export function deriveWindowFailureBanners(input: WindowFailureInput): readonly WindowFailureBanner[] {
  const banners: WindowFailureBanner[] = [];
  const { connection, dataDir, probes, probeError, vaultLocked, waitingVaultSessions = 0, pausedAccounts = [], dismissedPinKeys, timeFormat } = input;

  // 1. Host connection / startup refusal states.
  if (connection.state === "incompatible") {
    banners.push({
      id: "host-incompatible",
      kind: "danger",
      title: "Fugue app and host versions do not match",
      message: "Upgrade Fugue (the host or the app) so both speak a common Host API version.",
      dismissible: false,
    });
    return banners;
  }
  if (connection.state === "disconnected") {
    if (connection.reason === "data_dir_in_use") {
      banners.push({
        id: "host-data-dir-in-use",
        kind: "danger",
        title: "Execution store unavailable",
        message: dataDir
          ? `Another process holds the Fugue data directory ${dataDir}. Close that process, then open Fugue again.`
          : "Another process holds the Fugue data directory. Close that process, then open Fugue again.",
        dismissible: false,
      });
      return banners;
    }
    if (connection.reason === "store_unsupported") {
      banners.push({
        id: "host-store-unsupported",
        kind: "danger",
        title: "Execution store unavailable",
        message: dataDir
          ? `The data directory ${dataDir} was written by a newer Fugue version and was left untouched. Upgrade Fugue, then open it again.`
          : "This data directory was written by a newer Fugue version and was left untouched. Upgrade Fugue, then open it again.",
        dismissible: false,
      });
      return banners;
    }
    banners.push({
      id: "host-disconnected",
      kind: "danger",
      title: "Connection to the Fugue core lost",
      message: dataDir
        ? `Fugue reconnects automatically and replays missed events. Data directory: ${dataDir}`
        : "Fugue reconnects automatically and replays missed events.",
      action: "retry",
      actionLabel: "Retry",
      dismissible: false,
    });
  } else if (connection.state === "reconnecting") {
    banners.push({
      id: "host-reconnecting",
      kind: "warning",
      title: "Reconnecting to the Fugue core",
      message: `Connection interrupted. Reconnecting (attempt ${connection.attempt}) and catching up…`,
      dismissible: false,
    });
  }

  // 2. Vault locked banner (activation §3).
  if (vaultLocked) {
    const waitingText =
      waitingVaultSessions > 0 ? ` ${waitingVaultSessions} ${waitingVaultSessions === 1 ? "session is" : "sessions are"} waiting for unlock.` : "";
    banners.push({
      id: "vault-locked",
      kind: "warning",
      title: "Vault is locked",
      message: `Protected payloads and new runs are blocked until you unlock the vault.${waitingText}`,
      action: "open_vault",
      actionLabel: "Unlock vault",
      dismissible: false,
    });
  }

  // 3. Vendor CLI probe failures (not installed / probe error) and needs login.
  if (probeError) {
    banners.push({
      id: "vendor-probe-error",
      kind: "danger",
      title: "Vendor CLI unavailable",
      message: `${probeError.message} Install or upgrade the vendor CLI, then retry.`,
      action: "retry",
      actionLabel: "Retry",
      dismissible: false,
    });
  } else {
    const missing = probes.filter((p) => p.outcome === "not_installed");
    if (missing.length > 0 && missing.length === probes.length) {
      const names = missing.map((p) => VENDOR_LABELS[p.vendor]).join(", ");
      banners.push({
        id: "vendor-not-installed",
        kind: "danger",
        title: "Vendor CLI not installed",
        message: `${names} CLI is not installed on this machine. Install the CLI and refresh to start sessions.`,
        action: "open_accounts",
        actionLabel: "Open Accounts",
        dismissible: false,
      });
    }
    const loggedOut = probes.find((p) => p.outcome === "ok" && p.login === "logged_out");
    if (loggedOut) {
      const pinKey = `vendor-login:${loggedOut.vendor}`;
      if (!dismissedPinKeys?.has(pinKey)) {
        banners.push({
          id: "vendor-needs-login",
          kind: "warning",
          title: `${VENDOR_LABELS[loggedOut.vendor]} is not signed in`,
          message: "Sessions need a signed-in vendor CLI. Sign in from Accounts using the CLI's own login flow.",
          action: "open_accounts",
          actionLabel: "Sign in",
          dismissible: true,
          pinKey,
        });
      }
    }
  }

  // 4. Paused accounts (host-reported reset time verbatim, never guessed).
  for (const acc of pausedAccounts) {
    const resetClause = acc.resetsAt ? ` Resets: ${formatTimestamp(acc.resetsAt, timeFormat)}.` : " No reset time was reported by the vendor.";
    banners.push({
      id: `account-paused-${acc.vendor}-${acc.accountName}`,
      kind: "warning",
      title: `${VENDOR_LABELS[acc.vendor]} account paused`,
      message: `Account ${acc.accountName} is paused.${resetClause} Wait for reset or switch accounts.`,
      action: "open_accounts",
      actionLabel: "Open Accounts",
      dismissible: false,
    });
  }

  return banners;
}
