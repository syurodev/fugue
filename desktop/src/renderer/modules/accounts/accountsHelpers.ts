// Pure presentation helpers for the Accounts & Quota slot (desktop-app §5.5):
// login chip precedence (DA-E23), quota window labels and tooltips (DA-E14),
// and login state presentation (DA-E18). External URL validation lives in loginUrls.ts.

import { clampUnit, type ProgressTone, type StatusKind } from "../../../kit";
import {
  ACCOUNT_CLI_NOT_INSTALLED,
  ACCOUNT_LOGIN_LOGGED_IN,
  ACCOUNT_LOGIN_LOGGED_OUT,
  ACCOUNT_STATE_NEEDS_LOGIN,
  ACCOUNT_STATE_OK,
  ACCOUNT_STATE_PAUSED,
  type AccountVM,
  CHECK_OUTCOME_TIMED_OUT,
  EXTRA_ACCOUNTS_UNSUPPORTED,
  isLoginActive,
  LOGIN_STATE_CANCELLED,
  LOGIN_STATE_FAILED,
  LOGIN_STATE_NEEDS_TERMINAL,
  LOGIN_STATE_STARTED,
  LOGIN_STATE_SUCCEEDED,
  LOGIN_STATE_TIMED_OUT,
  LOGIN_STATE_UNSUPPORTED,
  LOGIN_STATE_WAITING,
  type LoginEntryVM,
  normalizeAccountState,
  QUOTA_STATUS_ALLOWED_WARNING,
  QUOTA_STATUS_REJECTED,
  type QuotaWindowVM,
} from "../../data";

export const CHIP_NOT_INSTALLED = "Not installed";
export const CHIP_NEEDS_SIGN_IN = "Needs sign-in";
export const CHIP_CHECKING = "Checking…";
export const CHIP_COULDNT_CHECK = "Couldn't check";
export const CHIP_SIGNED_IN = "Signed in";

export const LOGIN_FALLBACK_URL_LABEL = "Open sign-in page (shows a code to paste here)";
export const SIGN_IN_LABEL = "Sign in";
export const SIGN_IN_AGAIN_LABEL = "Sign in again";

const MINUTE_MS = 60_000;
const HOUR_MS = 60 * MINUTE_MS;
const DAY_MS = 24 * HOUR_MS;

export interface LoginChipSpec {
  readonly text: string;
  readonly variant: "neutral" | "status";
  readonly status?: StatusKind;
  readonly busy?: boolean;
  readonly checkIcon?: boolean;
  readonly retry: boolean;
  readonly signIn: boolean;
  /** Muted line under the card header replacing quota rows when CLI is missing or check failed. */
  readonly hint: string;
}

/**
 * Picks the card's single login status chip in strict precedence order (DA-E23):
 * Not installed > Needs sign-in > Paused · <remaining> > Checking… > Couldn't check > Signed in.
 */
export function accountLoginChip(acc: AccountVM, nowMs: number, checking: boolean, checkErr: boolean): LoginChipSpec {
  const state = normalizeAccountState(acc.state);
  if (acc.cli === ACCOUNT_CLI_NOT_INSTALLED) {
    return {
      text: CHIP_NOT_INSTALLED,
      variant: "neutral",
      retry: false,
      signIn: false,
      hint: `The ${acc.vendor} CLI was not found on PATH. Install it, then press Refresh.`,
    };
  }
  if (state === ACCOUNT_STATE_NEEDS_LOGIN) {
    return {
      text: CHIP_NEEDS_SIGN_IN,
      variant: "status",
      status: "danger",
      retry: false,
      signIn: true,
      hint: "",
    };
  }
  if (state === ACCOUNT_STATE_PAUSED) {
    return {
      text: formatPausedChip(acc.pausedUntil, nowMs),
      variant: "status",
      status: "warning",
      retry: false,
      signIn: false,
      hint: "",
    };
  }
  if (acc.checkedAt === "" && !acc.checkFailed && (checking || !checkErr)) {
    return {
      text: CHIP_CHECKING,
      variant: "neutral",
      busy: true,
      retry: false,
      signIn: false,
      hint: "",
    };
  }
  if (acc.checkFailed || acc.checkedAt === "" || state !== ACCOUNT_STATE_OK) {
    return {
      text: CHIP_COULDNT_CHECK,
      variant: "neutral",
      retry: true,
      signIn: false,
      hint: couldntCheckHint(acc, nowMs),
    };
  }
  return {
    text: CHIP_SIGNED_IN,
    variant: "status",
    status: "success",
    checkIcon: true,
    retry: false,
    signIn: false,
    hint: "",
  };
}

export function couldntCheckHint(acc: AccountVM, nowMs: number): string {
  const last = `Last known: ${lastKnownLogin(acc, nowMs)}.`;
  if (acc.checkOutcome === CHECK_OUTCOME_TIMED_OUT) {
    return `The ${acc.vendor} CLI did not answer within 10s. ${last}`;
  }
  return `Couldn't read ${acc.vendor}'s sign-in status. ${last}`;
}

export function lastKnownLogin(acc: AccountVM, nowMs: number): string {
  let what: string;
  if (acc.login === ACCOUNT_LOGIN_LOGGED_IN) {
    what = "signed in";
  } else if (acc.login === ACCOUNT_LOGIN_LOGGED_OUT) {
    what = "signed out";
  } else {
    return "not known";
  }
  const age = formatAge(acc.checkedAt, nowMs);
  return age ? `${what} (${age})` : what;
}

/** Muted `checked <age>` header text, or empty when no check time or last check failed. */
export function checkedLabel(acc: AccountVM, nowMs: number): string {
  if (acc.checkFailed) return "";
  const age = formatAge(acc.checkedAt, nowMs);
  return age ? `checked ${age}` : "";
}

/** Words how long ago an RFC 3339 timestamp was: "just now", "2m ago", "3h ago", "2d ago". */
export function formatAge(rfc3339: string, nowMs: number): string {
  if (!rfc3339) return "";
  const parsed = Date.parse(rfc3339);
  if (Number.isNaN(parsed)) return "";
  const diff = nowMs - parsed;
  if (diff < MINUTE_MS) return "just now";
  if (diff < HOUR_MS) return `${Math.floor(diff / MINUTE_MS)}m ago`;
  if (diff < DAY_MS) return `${Math.floor(diff / HOUR_MS)}h ago`;
  return `${Math.floor(diff / DAY_MS)}d ago`;
}

export function formatShortDuration(durationMs: number): string {
  const roundedMins = Math.round(durationMs / MINUTE_MS);
  if (roundedMins < 1) return "<1m";
  const hours = Math.floor(roundedMins / 60);
  const mins = roundedMins % 60;
  if (hours >= 24) {
    const days = Math.floor(hours / 24);
    const remHours = hours % 24;
    return `${days}d${remHours}h`;
  }
  if (hours > 0) return `${hours}h${mins}m`;
  return `${mins}m`;
}

function formatLocalHHMM(epochMs: number): string {
  const d = new Date(epochMs);
  const hh = String(d.getHours()).padStart(2, "0");
  const mm = String(d.getMinutes()).padStart(2, "0");
  return `${hh}:${mm}`;
}

export function formatPausedChip(pausedUntil: string, nowMs: number): string {
  if (!pausedUntil) return "Paused";
  const parsed = Date.parse(pausedUntil);
  if (Number.isNaN(parsed)) return "Paused";
  if (nowMs > 0) {
    const remaining = parsed - nowMs;
    if (remaining > 0) return `Paused · ${formatShortDuration(remaining)}`;
  }
  return `Paused · ${formatLocalHHMM(parsed)}`;
}

const GO_DURATION_RE = /^(?:(\d+)h)?(?:(\d+)m)?(?:(\d+)s)?$/;

function parseGoDurationMs(name: string): number | null {
  if (!name) return null;
  const m = GO_DURATION_RE.exec(name);
  if (!m || (!m[1] && !m[2] && !m[3])) return null;
  const hours = m[1] ? Number(m[1]) : 0;
  const mins = m[2] ? Number(m[2]) : 0;
  const secs = m[3] ? Number(m[3]) : 0;
  return hours * HOUR_MS + mins * MINUTE_MS + secs * 1000;
}

export function shortWindowLabel(name: string): string {
  if (name === "five_hour") return "5h";
  if (name === "seven_day") return "7d";
  const ms = parseGoDurationMs(name);
  if (ms === null || ms < MINUTE_MS) return name;
  if (ms >= DAY_MS) {
    if (ms % DAY_MS === 0) return `${ms / DAY_MS}d`;
    return formatShortDuration(ms);
  }
  if (ms >= HOUR_MS && ms % HOUR_MS === 0) return `${ms / HOUR_MS}h`;
  if (ms < HOUR_MS && ms % MINUTE_MS === 0) return `${ms / MINUTE_MS}m`;
  return formatShortDuration(ms);
}

export const QUOTA_ROW_FALLBACK_LABEL = "Limit";

/** The row label of a window: the vendor's own short label inside a group, else the label derived from the window name. */
export function quotaRowLabel(win: QuotaWindowVM): string {
  if (win.group === "") return shortWindowLabel(win.name);
  return win.label || QUOTA_ROW_FALLBACK_LABEL;
}

export interface QuotaWindowGroup {
  /** The vendor's group title; "" for windows of a vendor that does not group. */
  readonly title: string;
  readonly windows: readonly QuotaWindowVM[];
}

/** Splits windows into their groups in the order the host sent them; one untitled group when none is grouped. */
export function groupWindows(windows: readonly QuotaWindowVM[]): readonly QuotaWindowGroup[] {
  const groups: Array<{ title: string; windows: QuotaWindowVM[] }> = [];
  for (const win of windows) {
    const existing = groups.find((g) => g.title === win.group);
    if (existing) existing.windows.push(win);
    else groups.push({ title: win.group, windows: [win] });
  }
  return groups;
}

export function windowProgressTone(status: string): ProgressTone {
  if (status === QUOTA_STATUS_REJECTED) return "danger";
  if (status === QUOTA_STATUS_ALLOWED_WARNING) return "warning";
  return "default";
}

export function formatWindowRightText(utilization: number, status: string): { readonly text: string; readonly rejected: boolean } {
  if (status === QUOTA_STATUS_REJECTED) return { text: "Limit", rejected: true };
  return { text: `${Math.round(clampUnit(utilization) * 100)}%`, rejected: false };
}

export function formatWindowReset(resetsAt: string, nowMs: number): string {
  if (!resetsAt) return "Reset unknown";
  const parsed = Date.parse(resetsAt);
  if (Number.isNaN(parsed)) return "Reset unknown";
  const localStr = formatLocalHHMM(parsed);
  if (nowMs <= 0) return `Resets ${localStr}`;
  const remaining = parsed - nowMs;
  if (remaining > 0) return `Resets ${localStr} (in ${formatShortDuration(remaining)})`;
  return `Reset passed (${localStr})`;
}

export function formatWindowTooltip(resetsAt: string, quotaGate: number, nowMs: number): string {
  const resetPart = formatWindowReset(resetsAt, nowMs);
  const gate = clampUnit(quotaGate);
  if (gate > 0) {
    return `${resetPart} · Teams stop at ${Math.round(gate * 100)}%`;
  }
  return resetPart;
}

/** The muted note of an account with no quota windows; "" when there is nothing honest to say (the card shows no quota line). */
export function emptyQuotaMessage(account: AccountVM): string {
  // A signed-out Antigravity account has no quota to report yet: it appears with the next check after sign-in.
  if (account.vendor === "agy" && account.quotaKnown && normalizeAccountState(account.state) === ACCOUNT_STATE_NEEDS_LOGIN) return "";
  if (!account.quotaKnown) return `Quota usage isn't reported by ${vendorDisplayName(account.vendor)}.`;
  // Antigravity states its quota when the host checks the account, and not for an API-key login:
  // an empty list is not "no usage yet", it is an account with no quota to show.
  if (account.vendor === "agy") return "No quota reported for this account.";
  return "No usage yet — appears after the first session";
}

/** Why extra accounts configured for this vendor are not used, or empty when none were ignored. */
export function extraAccountsNote(account: AccountVM): string {
  if (account.extraAccountsIgnored !== EXTRA_ACCOUNTS_UNSUPPORTED) return "";
  const name = vendorDisplayName(account.vendor);
  return `${name} keeps one sign-in for this machine, so Fugue uses the account ${name} is signed in to and ignores extra accounts in your config.`;
}

// Vendors whose CLI login takes a pasted code on stdin (the host's AcceptsCode): claude and agy.
export function vendorAcceptsCode(vendor: string): boolean {
  return vendor === "claude" || vendor === "agy";
}

// Product names for the vendor ids the host reports; an id not listed here shows as sent.
const VENDOR_DISPLAY_NAMES: Readonly<Record<string, string>> = { claude: "Claude", codex: "Codex", agy: "Antigravity" };

export function vendorDisplayName(vendor: string): string {
  return VENDOR_DISPLAY_NAMES[vendor] ?? vendor;
}

export function loginCodeGuidance(vendor: string): string {
  if (vendor === "agy") {
    return "Open the Google sign-in link, sign in, then paste the code, or the full address of the page you land on, here.";
  }
  return `Finish in the browser window ${vendorDisplayName(vendor)} opened; if the page shows a code, paste it here.`;
}

/**
 * Antigravity keeps its sign-in in the operating system's keyring, so a sign-in here is the whole computer's
 * Antigravity sign-in, not one kept apart per Fugue account (FUG-130). Empty for the other vendors.
 */
export function loginScopeNote(vendor: string): string {
  if (vendor === "agy") return "Antigravity keeps its sign-in in your system keyring: this signs in the whole computer, not one Fugue account.";
  return "";
}

/** Label of the explicit-click sign-in link button. */
export function loginLinkLabel(vendor: string): string {
  if (vendor === "agy") return "Open Google sign-in page";
  return vendorAcceptsCode(vendor) ? LOGIN_FALLBACK_URL_LABEL : "Open sign-in page";
}

export function loginCodeSentLabel(vendor: string): string {
  return `Code sent, waiting for ${vendorDisplayName(vendor)}`;
}

export function signInButtonLabel(login: LoginEntryVM | undefined): string {
  if (login && login.state === LOGIN_STATE_FAILED) return SIGN_IN_AGAIN_LABEL;
  return SIGN_IN_LABEL;
}

/** Whether the login block should be shown inside a vendor's card (DA-E18). */
export function shouldShowLoginSection(login: LoginEntryVM | undefined): boolean {
  if (!login) return false;
  return (
    isLoginActive(login) ||
    login.state === LOGIN_STATE_FAILED ||
    login.state === LOGIN_STATE_NEEDS_TERMINAL ||
    login.state === LOGIN_STATE_TIMED_OUT ||
    login.state === LOGIN_STATE_UNSUPPORTED
  );
}

export interface LoginStatePresentation {
  readonly badgeText: string;
  readonly badgeVariant: "neutral" | "status";
  readonly badgeStatus?: StatusKind;
  readonly summary: string;
}

export function loginStatePresentation(vendor: string, login: LoginEntryVM): LoginStatePresentation {
  switch (login.state) {
    case LOGIN_STATE_STARTED:
    case LOGIN_STATE_WAITING:
      return {
        badgeText: "Login running",
        badgeVariant: "status",
        badgeStatus: "info",
        summary: login.errorMessage || runningLoginHint(vendor),
      };
    case LOGIN_STATE_SUCCEEDED:
      return {
        badgeText: "Login succeeded",
        badgeVariant: "status",
        badgeStatus: "success",
        summary: "Account login verified.",
      };
    case LOGIN_STATE_CANCELLED:
      return {
        badgeText: "Cancelled",
        badgeVariant: "neutral",
        summary: "Login cancelled.",
      };
    case LOGIN_STATE_TIMED_OUT:
      return {
        badgeText: "Timed out",
        badgeVariant: "status",
        badgeStatus: "warning",
        summary: "Login timed out after 15 minutes. Start a new login to try again.",
      };
    case LOGIN_STATE_NEEDS_TERMINAL:
      return {
        badgeText: "Needs terminal",
        badgeVariant: "status",
        badgeStatus: "warning",
        summary: "Browser callback did not finish within the 15-minute timeout. Run the command below in a terminal.",
      };
    case LOGIN_STATE_UNSUPPORTED:
      return {
        badgeText: "Unsupported",
        badgeVariant: "status",
        badgeStatus: "warning",
        summary: login.errorMessage || `${vendor} has no login command; sign in from the ${vendor} app.`,
      };
    case LOGIN_STATE_FAILED:
      return {
        badgeText: "Failed",
        badgeVariant: "status",
        badgeStatus: "danger",
        summary: login.errorMessage || (vendorAcceptsCode(vendor) ? `${vendorDisplayName(vendor)} did not accept the login.` : "CLI login failed."),
      };
    default:
      return {
        badgeText: "unknown",
        badgeVariant: "neutral",
        summary: "Login state unknown.",
      };
  }
}

function runningLoginHint(vendor: string): string {
  if (vendor === "codex") return "Codex device flow (--device-auth, 15m timeout). One login per vendor.";
  if (vendor === "claude") return "Claude browser login (15m timeout). One login per vendor.";
  if (vendor === "agy") return "Antigravity Google sign-in (15m timeout). One login per vendor.";
  return "CLI login in progress (15m timeout). One login per vendor.";
}

export function terminalLoginCommand(vendor: string): string {
  if (vendor === "claude") return "claude auth login";
  if (vendor === "agy") return "agy acp --login";
  return `${vendor} login`;
}
