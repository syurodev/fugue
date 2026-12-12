import { describe, expect, it } from "vitest";
import {
  ACCOUNT_CLI_INSTALLED,
  ACCOUNT_LOGIN_LOGGED_IN,
  ACCOUNT_STALE_AFTER_MS,
  ACCOUNT_STATE_NEEDS_LOGIN,
  ACCOUNT_STATE_OK,
  ACCOUNT_STATE_PAUSED,
  ACCOUNT_STATE_UNKNOWN,
  type AccountVM,
  accountsList,
  applyAccountsSnapshot,
  applyCancelLoginResult,
  applyLoginProgress,
  applyLoginSnapshot,
  applyQuotaAccountChanged,
  applyStartLoginResult,
  applySubmitLoginCodeResult,
  areAccountsStale,
  beginCancelLogin,
  beginCheckAccounts,
  beginStartLogin,
  beginSubmitLoginCode,
  dismissLogin,
  EMPTY_ACCOUNTS,
  finishCheckAccounts,
  isLoginActive,
  LOGIN_STATE_FAILED,
  LOGIN_STATE_STARTED,
  LOGIN_STATE_SUCCEEDED,
  LOGIN_STATE_UNSUPPORTED,
  LOGIN_STATE_WAITING,
  needsAttentionCount,
  newestCheckMs,
  normalizeAccountState,
  sanitizeQuotaGate,
} from "./accountsModel";

function makeAccount(overrides: Partial<AccountVM> = {}): AccountVM {
  return {
    vendor: "claude",
    state: ACCOUNT_STATE_OK,
    pausedUntil: "",
    login: ACCOUNT_LOGIN_LOGGED_IN,
    quotaKnown: true,
    quotaGate: 0.85,
    windows: [],
    updatedAt: "",
    cli: ACCOUNT_CLI_INSTALLED,
    checkedAt: "2026-12-02T10:00:00Z",
    checkFailed: false,
    checkOutcome: "ok",
    extraAccountsIgnored: "",
    ...overrides,
  };
}

describe("accountsModel", () => {
  it("normalizes account states and sanitizes quota gates", () => {
    expect(normalizeAccountState("ok")).toBe(ACCOUNT_STATE_OK);
    expect(normalizeAccountState("paused")).toBe(ACCOUNT_STATE_PAUSED);
    expect(normalizeAccountState("needs_login")).toBe(ACCOUNT_STATE_NEEDS_LOGIN);
    expect(normalizeAccountState("weird")).toBe(ACCOUNT_STATE_UNKNOWN);

    expect(sanitizeQuotaGate(Number.NaN)).toBe(0);
    expect(sanitizeQuotaGate(-0.2)).toBe(0);
    expect(sanitizeQuotaGate(0)).toBe(0);
    expect(sanitizeQuotaGate(0.7)).toBe(0.7);
    expect(sanitizeQuotaGate(1.5)).toBe(1);
  });

  it("reconciles snapshots, incremental quota updates, staleness (>60s), and incarnation resets", () => {
    const now = Date.parse("2026-12-02T10:02:00Z");
    expect(areAccountsStale(EMPTY_ACCOUNTS, now)).toBe(true);

    let state = applyAccountsSnapshot(EMPTY_ACCOUNTS, "inc-1", [
      makeAccount({ vendor: "claude", checkedAt: "2026-12-02T10:01:30Z", quotaGate: 0.72 }),
      makeAccount({ vendor: "codex", state: ACCOUNT_STATE_PAUSED, checkedAt: "2026-12-02T10:00:00Z" }),
      makeAccount({ vendor: "agy", state: ACCOUNT_STATE_NEEDS_LOGIN, checkedAt: "2026-12-02T09:58:00Z" }),
    ]);

    expect(state.hasSnapshot).toBe(true);
    expect(accountsList(state).map((a) => a.vendor)).toEqual(["claude", "codex", "agy"]);
    expect(state.accounts.claude?.quotaGate).toBe(0.72);
    expect(needsAttentionCount(state)).toBe(2);
    expect(newestCheckMs(state)).toBe(Date.parse("2026-12-02T10:01:30Z"));
    expect(areAccountsStale(state, now)).toBe(false);
    expect(areAccountsStale(state, Date.parse("2026-12-02T10:02:31Z"), ACCOUNT_STALE_AFTER_MS)).toBe(true);

    // Incremental update preserves order and updates the vendor.
    state = applyQuotaAccountChanged(state, makeAccount({ vendor: "codex", state: ACCOUNT_STATE_OK }));
    expect(needsAttentionCount(state)).toBe(1);

    // Start a login, then switch host incarnation -> logins are cleared.
    state = beginStartLogin(state, "agy");
    expect(isLoginActive(state.logins.agy)).toBe(true);
    state = applyAccountsSnapshot(state, "inc-2", [makeAccount({ vendor: "claude" })]);
    expect(state.incarnation).toBe("inc-2");
    expect(state.logins).toEqual({});
    expect(accountsList(state).map((a) => a.vendor)).toEqual(["claude"]);
  });

  it("tracks check-all (Refresh) and per-vendor (Retry) in-flight states independently", () => {
    let state = applyAccountsSnapshot(EMPTY_ACCOUNTS, "inc-1", [makeAccount({ vendor: "claude" }), makeAccount({ vendor: "codex" })]);
    state = beginCheckAccounts(state);
    expect(state.refreshing).toBe(true);
    state = finishCheckAccounts(state, undefined, { accounts: [makeAccount({ vendor: "claude" }), makeAccount({ vendor: "codex" })] });
    expect(state.refreshing).toBe(false);

    state = beginCheckAccounts(state, ["codex"]);
    expect(state.refreshing).toBe(false);
    expect(state.checking.codex).toBe(true);
    expect(state.checking.claude).toBeUndefined();

    state = finishCheckAccounts(state, ["codex"], { error: "timed out" });
    expect(state.checking.codex).toBeUndefined();
    expect(state.listError).toBe("timed out");
  });

  it("DA-E18: reuses command_id across transient SubmitLoginCode retries and clears on accept, definite error, or login change/end", () => {
    let state = beginStartLogin(EMPTY_ACCOUNTS, "claude");
    state = applyStartLoginResult(state, "claude", { loginId: "login-claude-1" });

    // First submit assigns cmd-1.
    const first = beginSubmitLoginCode(state, "claude", "cmd-1");
    state = first.state;
    expect(first.commandId).toBe("cmd-1");
    expect(state.logins.claude?.submittingCode).toBe(true);

    // Transient failure (empty code / unavailable / deadline_exceeded) keeps cmd-1.
    state = applySubmitLoginCodeResult(state, "claude", { code: "unavailable", message: "host busy" });
    expect(state.logins.claude?.codeSent).toBe(false);
    expect(state.logins.claude?.codeError).toBe("host busy");

    const retry1 = beginSubmitLoginCode(state, "claude", "cmd-2");
    state = retry1.state;
    expect(retry1.commandId).toBe("cmd-1");

    state = applySubmitLoginCodeResult(state, "claude", { code: "deadline_exceeded", message: "timeout" });
    const retry2 = beginSubmitLoginCode(state, "claude", "cmd-3");
    state = retry2.state;
    expect(retry2.commandId).toBe("cmd-1");

    // Definite validation rejection clears pending command_id so corrected code gets a fresh id.
    state = applySubmitLoginCodeResult(state, "claude", { code: "invalid_argument", message: "must be ASCII" });
    const afterInvalid = beginSubmitLoginCode(state, "claude", "cmd-4");
    state = afterInvalid.state;
    expect(afterInvalid.commandId).toBe("cmd-4");

    // Accepted submit sets codeSent and clears pending command_id.
    state = applySubmitLoginCodeResult(state, "claude");
    expect(state.logins.claude?.codeSent).toBe(true);
    expect(state.logins.claude?.codeError).toBe("");
    expect(state.logins.claude?.pendingCodeCommandId).toBe("");

    // Progress event for same loginId keeps codeSent while still running.
    state = applyLoginProgress(state, { vendor: "claude", loginId: "login-claude-1", state: LOGIN_STATE_WAITING, prompt: "still running" });
    expect(state.logins.claude?.codeSent).toBe(true);

    // Another submit during same login gets a fresh id; if it fails transiently and loginId changes, pending id is cleared.
    const retryBeforeChange = beginSubmitLoginCode(state, "claude", "cmd-5");
    state = applySubmitLoginCodeResult(retryBeforeChange.state, "claude", { code: "unavailable", message: "err" });
    expect(state.logins.claude?.pendingCodeCommandId).toBe("cmd-5");

    state = applyLoginProgress(state, { vendor: "claude", loginId: "login-claude-2", state: LOGIN_STATE_STARTED, prompt: "" });
    expect(state.logins.claude?.pendingCodeCommandId).toBe("");
    expect(state.logins.claude?.codeSent).toBe(false);

    // Login ending also clears pending state.
    const beforeEnd = beginSubmitLoginCode(state, "claude", "cmd-6");
    state = applySubmitLoginCodeResult(beforeEnd.state, "claude", { code: "unavailable", message: "err" });
    state = applyLoginProgress(state, { vendor: "claude", loginId: "login-claude-2", state: LOGIN_STATE_FAILED, prompt: "bad code" });
    expect(state.logins.claude?.pendingCodeCommandId).toBe("");
    expect(isLoginActive(state.logins.claude)).toBe(false);
  });

  it("handles unsupported login, already_exists, cancel not_found, snapshot cleanup, and dismiss", () => {
    let state = beginStartLogin(EMPTY_ACCOUNTS, "agy");
    state = applyStartLoginResult(state, "agy", { error: { code: "failed_precondition", message: "no login command" } });
    expect(state.logins.agy?.state).toBe(LOGIN_STATE_UNSUPPORTED);
    state = dismissLogin(state, "agy");
    expect(state.logins.agy).toBeUndefined();

    state = beginStartLogin(state, "codex");
    state = applyStartLoginResult(state, "codex", { loginId: "login-codex-1" });
    state = beginCancelLogin(state, "codex");
    expect(state.logins.codex?.cancelling).toBe(true);
    state = applyCancelLoginResult(state, "codex", { code: "not_found", message: "already stopped" });
    expect(state.logins.codex).toBeUndefined();

    // Snapshot drops running entries that disappeared from the host, but keeps finished ones.
    state = applyLoginSnapshot(state, "inc-1", [
      { vendor: "claude", loginId: "l1", state: LOGIN_STATE_WAITING, prompt: "wait" },
      { vendor: "codex", loginId: "l2", state: LOGIN_STATE_SUCCEEDED, prompt: "" },
    ]);
    state = applyLoginSnapshot(state, "inc-1", []);
    expect(state.logins.claude).toBeUndefined();
    expect(state.logins.codex?.state).toBe(LOGIN_STATE_SUCCEEDED);
  });
});
