// Pure state for vendor accounts, quota windows, and CLI login progress
// (desktop-app §5.5, F9.10a/b). Every transition is a pure function driven by
// topic updates and RPC replies. The client only displays what the host
// reports — login and quota states are never guessed.

export const ACCOUNT_STATE_OK = "ok";
export const ACCOUNT_STATE_PAUSED = "paused";
export const ACCOUNT_STATE_NEEDS_LOGIN = "needs_login";
export const ACCOUNT_STATE_UNKNOWN = "unknown";

export const ACCOUNT_CLI_UNKNOWN = "unknown";
export const ACCOUNT_CLI_INSTALLED = "installed";
export const ACCOUNT_CLI_NOT_INSTALLED = "not_installed";

/** Reason code: extra accounts configured for a vendor that allows one account only were ignored. */
export const EXTRA_ACCOUNTS_UNSUPPORTED = "single_account_vendor";
export const CHECK_OUTCOME_OK = "ok";
export const CHECK_OUTCOME_NOT_INSTALLED = "not_installed";
export const CHECK_OUTCOME_FAILED = "failed";
export const CHECK_OUTCOME_TIMED_OUT = "timed_out";

export const ACCOUNT_LOGIN_UNKNOWN = "unknown";
export const ACCOUNT_LOGIN_LOGGED_IN = "logged_in";
export const ACCOUNT_LOGIN_LOGGED_OUT = "logged_out";

export const QUOTA_STATUS_ALLOWED = "allowed";
export const QUOTA_STATUS_ALLOWED_WARNING = "allowed_warning";
export const QUOTA_STATUS_REJECTED = "rejected";

export const LOGIN_STATE_STARTED = "started";
export const LOGIN_STATE_WAITING = "waiting";
export const LOGIN_STATE_SUCCEEDED = "succeeded";
export const LOGIN_STATE_FAILED = "failed";
export const LOGIN_STATE_CANCELLED = "cancelled";
export const LOGIN_STATE_TIMED_OUT = "timed_out";
export const LOGIN_STATE_NEEDS_TERMINAL = "needs_terminal";
export const LOGIN_STATE_UNSUPPORTED = "unsupported";

/** How old the newest login check may be before opening the pane checks again (desktop-app §5.5). */
export const ACCOUNT_STALE_AFTER_MS = 60_000;

export interface QuotaWindowVM {
  readonly name: string;
  /** Utilization fraction in [0, 1]. */
  readonly utilization: number;
  /** RFC 3339, empty when the vendor gave no usable reset time. */
  readonly resetsAt: string;
  /** "allowed", "allowed_warning", "rejected" or empty when unknown. */
  readonly status: string;
  /** The vendor's group for this window (agy: "Gemini Models"); "" for a vendor that does not group. Plain text. */
  readonly group: string;
  /** The vendor's short name for the window inside its group (agy: "5h", "7d"); "" when the name says it. Plain text. */
  readonly label: string;
}

/** One vendor's default account as last observed by the host (F9.10a). */
export interface AccountVM {
  readonly vendor: string;
  readonly state: string;
  /** RFC 3339, set only while state is "paused". */
  readonly pausedUntil: string;
  /** "unknown", "logged_in", or "logged_out". */
  readonly login: string;
  readonly quotaKnown: boolean;
  /** Host team quota gate fraction in (0, 1]; 0 means no gate applies. */
  readonly quotaGate: number;
  readonly windows: readonly QuotaWindowVM[];
  readonly updatedAt: string;
  /** "unknown", "installed", or "not_installed". */
  readonly cli: string;
  /** RFC 3339: when a check last learned login or missing CLI. */
  readonly checkedAt: string;
  readonly checkFailed: boolean;
  /** "ok", "not_installed", "failed", "timed_out", or empty before any check. */
  readonly checkOutcome: string;
  /** "single_account_vendor" when extra accounts configured for this vendor were ignored, else empty. */
  readonly extraAccountsIgnored: string;
}

/** One login progress snapshot or event from the `login` topic. */
export interface LoginProgressVM {
  readonly vendor: string;
  readonly loginId: string;
  readonly state: string;
  /** Relayed verbatim from CLI stdout/stderr: untrusted plain text. */
  readonly prompt: string;
}

/**
 * UI state for one vendor's active or recent login attempt.
 * Never holds pasted login code text (write-only secret).
 */
export interface LoginEntryVM {
  readonly vendor: string;
  readonly loginId: string;
  readonly state: string;
  readonly prompt: string;
  readonly errorMessage: string;
  readonly codeError: string;
  /** DA-E18: reused across transient SubmitLoginCode retries until accepted or attempt changes/ends. */
  readonly pendingCodeCommandId: string;
  readonly starting: boolean;
  readonly cancelling: boolean;
  readonly submittingCode: boolean;
  readonly codeSent: boolean;
}

export interface AccountsState {
  readonly incarnation: string;
  readonly hasSnapshot: boolean;
  readonly order: readonly string[];
  readonly accounts: Readonly<Record<string, AccountVM>>;
  readonly logins: Readonly<Record<string, LoginEntryVM>>;
  /** True while a full Refresh (all vendors) CheckAccounts call is in flight. */
  readonly refreshing: boolean;
  /** Vendors with a single-vendor Retry CheckAccounts call in flight. */
  readonly checking: Readonly<Record<string, boolean>>;
  readonly listError: string | null;
}

export const EMPTY_ACCOUNTS: AccountsState = {
  incarnation: "",
  hasSnapshot: false,
  order: [],
  accounts: {},
  logins: {},
  refreshing: false,
  checking: {},
  listError: null,
};

export function normalizeAccountState(state: string): string {
  switch (state) {
    case ACCOUNT_STATE_OK:
    case ACCOUNT_STATE_PAUSED:
    case ACCOUNT_STATE_NEEDS_LOGIN:
      return state;
    default:
      return ACCOUNT_STATE_UNKNOWN;
  }
}

export function sanitizeQuotaGate(value: number): number {
  if (!Number.isFinite(value) || value <= 0) return 0;
  return Math.min(value, 1);
}

export function isRunningLoginState(state: string): boolean {
  return state === LOGIN_STATE_STARTED || state === LOGIN_STATE_WAITING;
}

export function isLoginActive(entry: LoginEntryVM | undefined): boolean {
  if (!entry) return false;
  return entry.starting || isRunningLoginState(entry.state);
}

/** Ordered list of accounts with states normalized. */
export function accountsList(state: AccountsState): AccountVM[] {
  const out: AccountVM[] = [];
  for (const vendor of state.order) {
    const acc = state.accounts[vendor];
    if (!acc) continue;
    out.push({ ...acc, state: normalizeAccountState(acc.state) });
  }
  return out;
}

/** Count of accounts that are paused or need sign-in. */
export function needsAttentionCount(state: AccountsState): number {
  let count = 0;
  for (const vendor of state.order) {
    const acc = state.accounts[vendor];
    if (!acc) continue;
    const norm = normalizeAccountState(acc.state);
    if (norm === ACCOUNT_STATE_PAUSED || norm === ACCOUNT_STATE_NEEDS_LOGIN) count++;
  }
  return count;
}

/** Millisecond epoch of the newest parseable `checkedAt`, or null when none exists. */
export function newestCheckMs(state: AccountsState): number | null {
  let newest: number | null = null;
  for (const vendor of state.order) {
    const checkedAt = state.accounts[vendor]?.checkedAt;
    if (!checkedAt) continue;
    const parsed = Date.parse(checkedAt);
    if (!Number.isNaN(parsed) && (newest === null || parsed > newest)) newest = parsed;
  }
  return newest;
}

/** Whether opening the pane should auto-check all vendors (> 60s old or never checked). */
export function areAccountsStale(state: AccountsState, nowMs: number, staleAfterMs = ACCOUNT_STALE_AFTER_MS): boolean {
  const newest = newestCheckMs(state);
  return newest === null || nowMs - newest > staleAfterMs;
}

function emptyLoginEntry(vendor: string): LoginEntryVM {
  return {
    vendor,
    loginId: "",
    state: "",
    prompt: "",
    errorMessage: "",
    codeError: "",
    pendingCodeCommandId: "",
    starting: false,
    cancelling: false,
    submittingCode: false,
    codeSent: false,
  };
}

function upsertLogin(state: AccountsState, entry: LoginEntryVM): AccountsState {
  return { ...state, logins: { ...state.logins, [entry.vendor]: entry } };
}

function normalizeAccount(acc: AccountVM): AccountVM {
  return {
    ...acc,
    quotaGate: sanitizeQuotaGate(acc.quotaGate),
    windows: acc.windows.map((w) => ({
      name: w.name,
      utilization: Number.isFinite(w.utilization) ? w.utilization : 0,
      resetsAt: w.resetsAt,
      status: w.status,
      group: w.group,
      label: w.label,
    })),
  };
}

function resetIfIncarnationChanged(state: AccountsState, incarnation: string): AccountsState {
  if (!incarnation || incarnation === state.incarnation) return state;
  return {
    ...EMPTY_ACCOUNTS,
    incarnation,
  };
}

/** Reconciles the state with a ListAccounts RPC or `quota` topic snapshot. */
export function applyAccountsSnapshot(state: AccountsState, incarnation: string, accounts: readonly AccountVM[]): AccountsState {
  const base = resetIfIncarnationChanged(state, incarnation);
  const order: string[] = [];
  const byVendor: Record<string, AccountVM> = {};
  for (const raw of accounts) {
    if (!raw.vendor) continue;
    const acc = normalizeAccount(raw);
    if (!(acc.vendor in byVendor)) order.push(acc.vendor);
    byVendor[acc.vendor] = acc;
  }
  return {
    ...base,
    hasSnapshot: true,
    order,
    accounts: byVendor,
    listError: null,
  };
}

/** Folds one `quota.account_changed` topic event into the state. */
export function applyQuotaAccountChanged(state: AccountsState, raw: AccountVM): AccountsState {
  if (!raw.vendor) return state;
  const acc = normalizeAccount(raw);
  const known = acc.vendor in state.accounts;
  return {
    ...state,
    hasSnapshot: true,
    order: known ? state.order : [...state.order, acc.vendor],
    accounts: { ...state.accounts, [acc.vendor]: acc },
  };
}

export function mergeLoginEntry(prev: LoginEntryVM | undefined, progress: LoginProgressVM): LoginEntryVM {
  const running = isRunningLoginState(progress.state);
  const keepCode = Boolean(prev && running && (prev.loginId === "" || prev.loginId === progress.loginId));
  return {
    vendor: progress.vendor,
    loginId: progress.loginId,
    state: progress.state,
    prompt: progress.prompt,
    errorMessage: "",
    codeError: keepCode && prev ? prev.codeError : "",
    pendingCodeCommandId: keepCode && prev ? prev.pendingCodeCommandId : "",
    starting: false,
    cancelling: Boolean(keepCode && prev?.cancelling),
    submittingCode: Boolean(keepCode && prev?.submittingCode),
    codeSent: Boolean(keepCode && prev?.codeSent),
  };
}

/** Reconciles running logins with a `login` topic snapshot. */
export function applyLoginSnapshot(state: AccountsState, incarnation: string, logins: readonly LoginProgressVM[]): AccountsState {
  const base = resetIfIncarnationChanged(state, incarnation);
  const running = new Map<string, LoginProgressVM>();
  for (const item of logins) {
    if (item.vendor) running.set(item.vendor, item);
  }
  const nextLogins: Record<string, LoginEntryVM> = {};
  for (const [vendor, existing] of Object.entries(base.logins)) {
    if (!running.has(vendor) && !existing.starting && isRunningLoginState(existing.state)) {
      continue;
    }
    nextLogins[vendor] = existing;
  }
  for (const [vendor, progress] of running) {
    nextLogins[vendor] = mergeLoginEntry(nextLogins[vendor], progress);
  }
  return { ...base, logins: nextLogins };
}

/** Folds one `login.progress` topic event into the state. */
export function applyLoginProgress(state: AccountsState, progress: LoginProgressVM): AccountsState {
  if (!progress.vendor) return state;
  return upsertLogin(state, mergeLoginEntry(state.logins[progress.vendor], progress));
}

export function beginCheckAccounts(state: AccountsState, vendors?: readonly string[]): AccountsState {
  if (!vendors || vendors.length === 0) {
    if (state.refreshing) return state;
    return { ...state, refreshing: true };
  }
  let changed = false;
  const nextChecking = { ...state.checking };
  for (const v of vendors) {
    if (!v || nextChecking[v]) continue;
    nextChecking[v] = true;
    changed = true;
  }
  return changed ? { ...state, checking: nextChecking } : state;
}

export function finishCheckAccounts(
  state: AccountsState,
  vendors: readonly string[] | undefined,
  result: { readonly accounts?: readonly AccountVM[]; readonly error?: string },
): AccountsState {
  let next = state;
  if (!vendors || vendors.length === 0) {
    next = { ...next, refreshing: false };
  } else {
    const nextChecking = { ...next.checking };
    for (const v of vendors) delete nextChecking[v];
    next = { ...next, checking: nextChecking };
  }
  if (result.error) {
    return { ...next, listError: result.error };
  }
  if (result.accounts) {
    return applyAccountsSnapshot(next, "", result.accounts);
  }
  return { ...next, listError: null };
}

export function setAccountsListError(state: AccountsState, error: string | null): AccountsState {
  if (state.listError === error) return state;
  return { ...state, listError: error };
}

export function beginStartLogin(state: AccountsState, vendor: string): AccountsState {
  if (!vendor || isLoginActive(state.logins[vendor])) return state;
  return upsertLogin(state, {
    ...emptyLoginEntry(vendor),
    state: LOGIN_STATE_STARTED,
    starting: true,
  });
}

export interface LoginRpcFailure {
  readonly code: string;
  readonly message: string;
}

export function applyStartLoginResult(
  state: AccountsState,
  vendor: string,
  outcome: { readonly loginId?: string; readonly error?: LoginRpcFailure },
): AccountsState {
  if (!vendor) return state;
  const cur = state.logins[vendor] ?? emptyLoginEntry(vendor);
  if (outcome.error) {
    if (outcome.error.code === "failed_precondition" || outcome.error.code === "login.unsupported") {
      return upsertLogin(state, {
        ...cur,
        starting: false,
        state: LOGIN_STATE_UNSUPPORTED,
        errorMessage: `${vendor} has no login command; sign in from the ${vendor} app.`,
        prompt: "",
      });
    }
    if (outcome.error.code === "already_exists") {
      return upsertLogin(state, {
        ...cur,
        starting: false,
        errorMessage: `A login is already running for ${vendor}.`,
      });
    }
    return upsertLogin(state, {
      ...cur,
      starting: false,
      state: LOGIN_STATE_FAILED,
      errorMessage: outcome.error.message,
    });
  }
  return upsertLogin(state, {
    ...cur,
    starting: false,
    errorMessage: "",
    loginId: cur.loginId || outcome.loginId || "",
    state: cur.state || LOGIN_STATE_STARTED,
  });
}

export function beginCancelLogin(state: AccountsState, vendor: string): AccountsState {
  const cur = state.logins[vendor];
  if (!cur) return state;
  return upsertLogin(state, { ...cur, cancelling: true });
}

export function applyCancelLoginResult(state: AccountsState, vendor: string, error?: LoginRpcFailure): AccountsState {
  const cur = state.logins[vendor];
  if (!cur) return state;
  if (error) {
    if (error.code === "not_found" && isRunningLoginState(cur.state)) {
      const { [vendor]: _removed, ...rest } = state.logins;
      return { ...state, logins: rest };
    }
    return upsertLogin(state, { ...cur, cancelling: false, errorMessage: error.message });
  }
  return upsertLogin(state, { ...cur, cancelling: false });
}

/**
 * Marks a SubmitLoginCode attempt in flight and returns the command_id to send.
 * Reuses any pending command_id on retry until accepted or the attempt changes/ends (DA-E18).
 */
export function beginSubmitLoginCode(
  state: AccountsState,
  vendor: string,
  freshCommandId: string,
): { readonly state: AccountsState; readonly commandId: string } {
  const cur = state.logins[vendor];
  if (!cur) return { state, commandId: freshCommandId };
  const commandId = cur.pendingCodeCommandId || freshCommandId;
  return {
    state: upsertLogin(state, {
      ...cur,
      pendingCodeCommandId: commandId,
      submittingCode: true,
      codeError: "",
    }),
    commandId,
  };
}

export function isTransientCodeSubmitError(code: string): boolean {
  return code === "" || code === "unavailable" || code === "deadline_exceeded";
}

export function applySubmitLoginCodeResult(state: AccountsState, vendor: string, error?: LoginRpcFailure): AccountsState {
  const cur = state.logins[vendor];
  if (!cur) return state;
  if (error) {
    return upsertLogin(state, {
      ...cur,
      submittingCode: false,
      codeError: error.message,
      pendingCodeCommandId: isTransientCodeSubmitError(error.code) ? cur.pendingCodeCommandId : "",
    });
  }
  return upsertLogin(state, {
    ...cur,
    submittingCode: false,
    codeSent: true,
    codeError: "",
    pendingCodeCommandId: "",
  });
}

export function dismissLogin(state: AccountsState, vendor: string): AccountsState {
  const cur = state.logins[vendor];
  if (!cur || isLoginActive(cur)) return state;
  const { [vendor]: _removed, ...rest } = state.logins;
  return { ...state, logins: rest };
}
