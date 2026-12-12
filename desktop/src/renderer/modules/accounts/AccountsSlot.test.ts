import { createRouterTransport } from "@connectrpc/connect";
import { createElement } from "react";
import { renderToStaticMarkup } from "react-dom/server";
import { describe, expect, it } from "vitest";
import { type SlotChrome, TooltipProvider } from "../../../kit";
import {
  ACCOUNT_CLI_INSTALLED,
  ACCOUNT_CLI_NOT_INSTALLED,
  ACCOUNT_CLI_UNKNOWN,
  ACCOUNT_LOGIN_LOGGED_IN,
  ACCOUNT_LOGIN_LOGGED_OUT,
  ACCOUNT_LOGIN_UNKNOWN,
  ACCOUNT_STATE_NEEDS_LOGIN,
  ACCOUNT_STATE_OK,
  ACCOUNT_STATE_PAUSED,
  ACCOUNT_STATE_UNKNOWN,
  type AccountVM,
  CHECK_OUTCOME_FAILED,
  CHECK_OUTCOME_TIMED_OUT,
  createHostData,
  EXTRA_ACCOUNTS_UNSUPPORTED,
  type HostDataOptions,
  HostDataProvider,
  LOGIN_STATE_FAILED,
  LOGIN_STATE_STARTED,
  LOGIN_STATE_WAITING,
  type LoginEntryVM,
  QUOTA_STATUS_ALLOWED,
  QUOTA_STATUS_ALLOWED_WARNING,
  QUOTA_STATUS_REJECTED,
  type QuotaWindowVM,
} from "../../data";
import { SlotChromeProvider, type SlotPane } from "../../slot";
import { AccountCard } from "./AccountCard";
import { AccountLoginBlock } from "./AccountLoginBlock";
import { AccountQuotaRows } from "./AccountQuotaRows";
import { AccountsSlot } from "./AccountsSlot";
import {
  accountLoginChip,
  CHIP_CHECKING,
  CHIP_COULDNT_CHECK,
  CHIP_NEEDS_SIGN_IN,
  CHIP_NOT_INSTALLED,
  CHIP_SIGNED_IN,
  checkedLabel,
  emptyQuotaMessage,
  extraAccountsNote,
  formatAge,
  formatWindowRightText,
  formatWindowTooltip,
  groupWindows,
  LOGIN_FALLBACK_URL_LABEL,
  loginCodeGuidance,
  loginCodeSentLabel,
  loginLinkLabel,
  loginScopeNote,
  loginStatePresentation,
  QUOTA_ROW_FALLBACK_LABEL,
  quotaRowLabel,
  SIGN_IN_AGAIN_LABEL,
  shortWindowLabel,
  terminalLoginCommand,
  vendorAcceptsCode,
  vendorDisplayName,
  windowProgressTone,
} from "./accountsHelpers";

describe("agy sign-in block (FUG-129)", () => {
  const AGY_PROMPT =
    "Open this link in a browser to log in with Google:\n\n  https://accounts.google.com/o/oauth2/auth?state=x\n\nThen paste the authorization code, or the full URL of the page you land on, and press Enter:";

  function renderAgyLogin(prompt: string, extra: Partial<LoginEntryVM> = {}): string {
    return renderToStaticMarkup(
      createElement(
        TooltipProvider,
        null,
        createElement(AccountLoginBlock, {
          vendor: "agy",
          login: makeLogin({ prompt, ...extra }),
          onSubmitCode: async () => true,
          onDismiss: () => undefined,
          onOpenUrl: () => undefined,
        }),
      ),
    );
  }

  it("takes a pasted code like Claude and names Antigravity and the machine-wide sign-in", () => {
    expect(vendorAcceptsCode("agy")).toBe(true);
    expect(vendorAcceptsCode("codex")).toBe(false);
    expect(loginScopeNote("claude")).toBe("");
    expect(loginScopeNote("agy")).toContain("the whole computer, not one Fugue account");
    expect(terminalLoginCommand("agy")).toBe("agy acp --login");
    expect(loginLinkLabel("agy")).toBe("Open Google sign-in page");
    expect(loginLinkLabel("claude")).toBe(LOGIN_FALLBACK_URL_LABEL);
  });

  it("shows the masked code field, the scope note and one Google link button, and no Claude wording", () => {
    const html = renderAgyLogin(AGY_PROMPT, { codeSent: true });
    expect(html).toContain('type="password"');
    expect(html).toContain(loginCodeGuidance("agy"));
    expect(html).toContain(loginScopeNote("agy"));
    expect(html).toContain("Open Google sign-in page");
    expect(html).toContain('data-hostname="accounts.google.com"');
    expect(html).toContain("Code sent, waiting for Antigravity");
    expect(html).not.toContain("Claude");
  });

  it("offers no link button when the host withheld the link", () => {
    const html = renderAgyLogin("Fugue did not recognize the sign-in link agy printed. Cancel and try again.");
    expect(html).not.toContain("Open Google sign-in page");
  });

  it("words a failed agy login with the product name", () => {
    const failed = loginStatePresentation("agy", makeLogin({ state: LOGIN_STATE_FAILED }));
    expect(failed.summary).toBe("Antigravity did not accept the login.");
  });
});

describe("vendor display names (FUG-199)", () => {
  it("maps host vendor ids to product names and leaves an unknown id as sent", () => {
    expect(vendorDisplayName("claude")).toBe("Claude");
    expect(vendorDisplayName("codex")).toBe("Codex");
    expect(vendorDisplayName("agy")).toBe("Antigravity");
    expect(vendorDisplayName("other")).toBe("other");
  });

  it("titles the account card with the product name, keeping the id in data-vendor", () => {
    const html = renderToStaticMarkup(
      createElement(
        TooltipProvider,
        null,
        createElement(AccountCard, {
          account: makeAccount({ vendor: "agy", quotaKnown: false, windows: [] }),
          login: undefined,
          nowMs: 0,
          checking: false,
          checkingVendor: false,
          hasListError: false,
          onRetry: () => undefined,
          onStartLogin: () => undefined,
          onCancelLogin: () => undefined,
          onSubmitCode: async () => true,
          onDismissLogin: () => undefined,
          onOpenUrl: () => undefined,
        }),
      ),
    );
    expect(html).toContain("Antigravity");
    expect(html).toContain('data-vendor="agy"');
    expect(html).toContain("Quota usage isn&#x27;t reported by Antigravity.");
  });
});

const NOW_MS = Date.parse("2026-12-02T10:10:00Z");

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
    checkedAt: "2026-12-02T10:08:00Z",
    checkFailed: false,
    checkOutcome: "ok",
    extraAccountsIgnored: "",
    ...overrides,
  };
}

function makeLogin(overrides: Partial<LoginEntryVM> = {}): LoginEntryVM {
  return {
    vendor: "claude",
    loginId: "login-claude-1",
    state: LOGIN_STATE_WAITING,
    prompt: "",
    errorMessage: "",
    codeError: "",
    pendingCodeCommandId: "",
    starting: false,
    cancelling: false,
    submittingCode: false,
    codeSent: false,
    ...overrides,
  };
}

const NOOP_MANAGER = {
  addTopic: () => undefined,
  removeTopic: () => undefined,
  onTopicUpdate: () => () => undefined,
  onStateChange: () => () => undefined,
  forgetCursors: () => undefined,
} as unknown as HostDataOptions["manager"];

const CHROME: SlotChrome = {
  ariaLabel: "Accounts & Quota slot",
  testId: "slot-accounts",
  active: true,
  onActivate: () => undefined,
  icon: createElement("span"),
  title: "Accounts & Quota",
  actions: createElement("span", null, "actions"),
};

describe("accounts helpers (DA-E14, DA-E18, DA-E23)", () => {
  it("enforces strict chip precedence: Not installed > Needs sign-in > Paused > Checking… > Couldn't check > Signed in", () => {
    // Not installed beats needs_login + paused + check_failed; never offers Sign in.
    const notInstalled = accountLoginChip(
      makeAccount({ cli: ACCOUNT_CLI_NOT_INSTALLED, state: ACCOUNT_STATE_NEEDS_LOGIN, checkFailed: true }),
      NOW_MS,
      false,
      false,
    );
    expect(notInstalled.text).toBe(CHIP_NOT_INSTALLED);
    expect(notInstalled.signIn).toBe(false);
    expect(notInstalled.retry).toBe(false);
    expect(notInstalled.hint).toContain("not found on PATH");

    // Needs sign-in beats paused & check_failed; offers Sign in.
    const needsLogin = accountLoginChip(
      makeAccount({ state: ACCOUNT_STATE_NEEDS_LOGIN, pausedUntil: "2026-12-02T11:45:00Z", checkFailed: true }),
      NOW_MS,
      false,
      false,
    );
    expect(needsLogin.text).toBe(CHIP_NEEDS_SIGN_IN);
    expect(needsLogin.status).toBe("danger");
    expect(needsLogin.signIn).toBe(true);

    // Paused beats checking & check_failed.
    const paused = accountLoginChip(makeAccount({ state: ACCOUNT_STATE_PAUSED, pausedUntil: "2026-12-02T11:45:00Z", checkedAt: "" }), NOW_MS, true, false);
    expect(paused.text).toBe("Paused · 1h35m");
    expect(paused.status).toBe("warning");
    expect(paused.signIn).toBe(false);

    // Checking… holds before first check finishes while checking or without list error.
    const checking = accountLoginChip(
      makeAccount({ cli: ACCOUNT_CLI_UNKNOWN, state: ACCOUNT_STATE_UNKNOWN, checkedAt: "", checkFailed: false }),
      NOW_MS,
      true,
      false,
    );
    expect(checking.text).toBe(CHIP_CHECKING);
    expect(checking.busy).toBe(true);

    // Couldn't check for timed_out includes 10s reason and Last known state+age + Retry.
    const timedOut = accountLoginChip(
      makeAccount({
        vendor: "codex",
        state: ACCOUNT_STATE_UNKNOWN,
        login: ACCOUNT_LOGIN_LOGGED_IN,
        checkedAt: "2026-12-02T10:05:00Z",
        checkFailed: true,
        checkOutcome: CHECK_OUTCOME_TIMED_OUT,
      }),
      NOW_MS,
      false,
      false,
    );
    expect(timedOut.text).toBe(CHIP_COULDNT_CHECK);
    expect(timedOut.retry).toBe(true);
    expect(timedOut.signIn).toBe(false);
    expect(timedOut.hint).toBe("The codex CLI did not answer within 10s. Last known: signed in (5m ago).");

    // Generic failed check with unknown login.
    const failed = accountLoginChip(
      makeAccount({
        vendor: "agy",
        state: ACCOUNT_STATE_UNKNOWN,
        login: ACCOUNT_LOGIN_UNKNOWN,
        checkedAt: "",
        checkFailed: true,
        checkOutcome: CHECK_OUTCOME_FAILED,
      }),
      NOW_MS,
      false,
      false,
    );
    expect(failed.hint).toBe("Couldn't read agy's sign-in status. Last known: not known.");

    // Signed in.
    const signedIn = accountLoginChip(makeAccount(), NOW_MS, false, false);
    expect(signedIn.text).toBe(CHIP_SIGNED_IN);
    expect(signedIn.status).toBe("success");
    expect(signedIn.checkIcon).toBe(true);
  });

  it("formats checked <age>, short window labels, quota tones, tooltips with host quota_gate, and empty quota text", () => {
    expect(formatAge("2026-12-02T10:09:45Z", NOW_MS)).toBe("just now");
    expect(formatAge("2026-12-02T10:08:00Z", NOW_MS)).toBe("2m ago");
    expect(formatAge("2026-12-02T07:10:00Z", NOW_MS)).toBe("3h ago");
    expect(formatAge("2026-11-30T10:10:00Z", NOW_MS)).toBe("2d ago");
    expect(checkedLabel(makeAccount({ checkedAt: "2026-12-02T10:08:00Z" }), NOW_MS)).toBe("checked 2m ago");
    expect(checkedLabel(makeAccount({ checkFailed: true, checkedAt: "2026-12-02T10:08:00Z" }), NOW_MS)).toBe("");

    expect(shortWindowLabel("five_hour")).toBe("5h");
    expect(shortWindowLabel("seven_day")).toBe("7d");
    expect(shortWindowLabel("168h0m0s")).toBe("7d");
    expect(shortWindowLabel("30m")).toBe("30m");
    expect(shortWindowLabel("custom_vendor_window")).toBe("custom_vendor_window");

    expect(windowProgressTone(QUOTA_STATUS_ALLOWED)).toBe("default");
    expect(windowProgressTone(QUOTA_STATUS_ALLOWED_WARNING)).toBe("warning");
    expect(windowProgressTone(QUOTA_STATUS_REJECTED)).toBe("danger");

    expect(formatWindowRightText(0.42, QUOTA_STATUS_ALLOWED)).toEqual({ text: "42%", rejected: false });
    expect(formatWindowRightText(1.0, QUOTA_STATUS_REJECTED)).toEqual({ text: "Limit", rejected: true });

    // Tooltip derives team gate notice strictly from host-supplied quotaGate (never hardcoded 85%).
    const tipCustom = formatWindowTooltip("2026-12-02T12:25:00Z", 0.7, NOW_MS);
    expect(tipCustom).toContain("(in 2h15m)");
    expect(tipCustom).toContain("Teams stop at 70%");
    expect(tipCustom).not.toContain("85%");

    const tipNoGate = formatWindowTooltip("2026-12-02T12:25:00Z", 0, NOW_MS);
    expect(tipNoGate).not.toContain("Teams stop");

    expect(emptyQuotaMessage(makeAccount({ quotaKnown: true, windows: [] }))).toBe("No usage yet — appears after the first session");
    expect(emptyQuotaMessage(makeAccount({ vendor: "agy", quotaKnown: false, windows: [] }))).toBe("Quota usage isn't reported by Antigravity.");
    expect(emptyQuotaMessage(makeAccount({ vendor: "claude", quotaKnown: false, windows: [] }))).toBe("Quota usage isn't reported by Claude.");
    // agy has a quota signal, but not for every login: an empty list is no quota reported, never "no usage yet".
    expect(emptyQuotaMessage(makeAccount({ vendor: "agy", quotaKnown: true, windows: [] }))).toBe("No quota reported for this account.");
    // A signed-out agy account has no quota line at all, rather than "No quota reported".
    const signedOutAgy = makeAccount({ vendor: "agy", quotaKnown: true, windows: [], state: ACCOUNT_STATE_NEEDS_LOGIN, login: ACCOUNT_LOGIN_LOGGED_OUT });
    expect(emptyQuotaMessage(signedOutAgy)).toBe("");
    const html = renderToStaticMarkup(createElement(TooltipProvider, null, createElement(AccountQuotaRows, { account: signedOutAgy, nowMs: NOW_MS })));
    expect(html).not.toContain("No quota reported");
    expect(html).not.toContain("account-quota-note");
  });

  it("groups windows in the order the host sent them and labels a grouped row from the vendor's own text (FUG-128)", () => {
    const win = (name: string, group: string, label: string): QuotaWindowVM => ({ name, utilization: 0.5, resetsAt: "", status: "", group, label });
    expect(groupWindows([win("five_hour", "", ""), win("seven_day", "", "")]).map((g) => [g.title, g.windows.length])).toEqual([["", 2]]);
    expect(
      groupWindows([win("g1_b1", "Gemini Models", "7d"), win("g2_b1", "Claude and GPT models", "7d"), win("g1_b2", "Gemini Models", "5h")]).map((g) => [
        g.title,
        g.windows.map((w) => w.name),
      ]),
    ).toEqual([
      ["Gemini Models", ["g1_b1", "g1_b2"]],
      ["Claude and GPT models", ["g2_b1"]],
    ]);
    expect(quotaRowLabel(win("g1_b2", "Gemini Models", "5h"))).toBe("5h");
    expect(quotaRowLabel(win("g1_b3", "Gemini Models", ""))).toBe(QUOTA_ROW_FALLBACK_LABEL);
    expect(quotaRowLabel(win("five_hour", "", ""))).toBe("5h");
  });

  it("surfaces already_exists errorMessage while login stays in started state", () => {
    const pres = loginStatePresentation("claude", makeLogin({ state: LOGIN_STATE_STARTED, errorMessage: "A login is already running for claude." }));
    expect(pres.summary).toBe("A login is already running for claude.");
  });
});

describe("accounts component markup & security (DA-E14, DA-E18, DA-E23)", () => {
  it("renders signed-in card with host quota_gate, never raw CLI login text, and keeps reset time out of inline card body", () => {
    const html = renderToStaticMarkup(
      createElement(
        TooltipProvider,
        null,
        createElement(AccountCard, {
          account: makeAccount({
            vendor: "claude",
            quotaGate: 0.72,
            windows: [
              { name: "five_hour", utilization: 0.42, resetsAt: "2026-12-02T12:25:00Z", status: QUOTA_STATUS_ALLOWED, group: "", label: "" },
              { name: "seven_day", utilization: 1.0, resetsAt: "2026-12-05T10:10:00Z", status: QUOTA_STATUS_REJECTED, group: "", label: "" },
            ],
          }),
          login: undefined,
          nowMs: NOW_MS,
          checking: false,
          checkingVendor: false,
          hasListError: false,
          onRetry: () => undefined,
          onStartLogin: () => undefined,
          onCancelLogin: () => undefined,
          onSubmitCode: async () => true,
          onDismissLogin: () => undefined,
          onOpenUrl: () => undefined,
        }),
      ),
    );

    expect(html).toContain(">Claude<");
    expect(html).toContain(CHIP_SIGNED_IN);
    expect(html).toContain("checked 2m ago");
    expect(html).not.toContain("CLI login:");
    expect(html).toContain(">5h<");
    expect(html).toContain(">42%<");
    expect(html).toContain(">7d<");
    expect(html).toContain(">Limit<");
    expect(html).toContain('data-secondary="0.7200"');
    // Reset time and team gate notice belong in the tooltip only, never inline in the card.
    expect(html).not.toContain("Teams stop at");
    expect(html).not.toContain("Resets ");
  });

  it("renders agy's two groups, each with its 5h and 7d row, with the same quota rows as the other vendors (FUG-128)", () => {
    const win = (name: string, group: string, label: string, utilization: number, status = QUOTA_STATUS_ALLOWED): QuotaWindowVM => ({
      name,
      utilization,
      resetsAt: "2026-12-02T12:25:00Z",
      status,
      group,
      label,
    });
    const html = renderToStaticMarkup(
      createElement(
        TooltipProvider,
        null,
        createElement(AccountCard, {
          account: makeAccount({
            vendor: "agy",
            windows: [
              win("g1_b1", "Gemini Models", "7d", 0.38),
              win("g1_b2", "Gemini Models", "5h", 0.72),
              win("g2_b1", "Claude and GPT models", "7d", 0.1),
              win("g2_b2", "Claude and GPT models", "5h", 1, QUOTA_STATUS_REJECTED),
            ],
          }),
          login: undefined,
          nowMs: NOW_MS,
          checking: false,
          checkingVendor: false,
          hasListError: false,
          onRetry: () => undefined,
          onStartLogin: () => undefined,
          onCancelLogin: () => undefined,
          onSubmitCode: async () => true,
          onDismissLogin: () => undefined,
          onOpenUrl: () => undefined,
        }),
      ),
    );
    expect(html).toContain(">Antigravity<");
    expect(html).toContain('data-group="Gemini Models"');
    expect(html).toContain('data-group="Claude and GPT models"');
    expect(html.match(/data-part="quota-window-row"/g)).toHaveLength(4);
    expect(html.match(/>5h</g)).toHaveLength(2);
    expect(html.match(/>7d</g)).toHaveLength(2);
    expect(html).toContain(">72%<");
    expect(html).toContain(">Limit<");
    expect(html).toContain('aria-label="Antigravity Gemini Models 5h quota"');
    expect(html).not.toContain(">g1_b1<");
  });

  it("says why extra accounts configured for agy are ignored, and only then (FUG-130)", () => {
    const render = (account: AccountVM) =>
      renderToStaticMarkup(
        createElement(
          TooltipProvider,
          null,
          createElement(AccountCard, {
            account,
            login: undefined,
            nowMs: NOW_MS,
            checking: false,
            checkingVendor: false,
            hasListError: false,
            onRetry: () => undefined,
            onStartLogin: () => undefined,
            onCancelLogin: () => undefined,
            onSubmitCode: async () => true,
            onDismissLogin: () => undefined,
            onOpenUrl: () => undefined,
          }),
        ),
      );
    const note =
      "Antigravity keeps one sign-in for this machine, so Fugue uses the account Antigravity is signed in to and ignores extra accounts in your config.";
    expect(extraAccountsNote(makeAccount({ vendor: "agy", extraAccountsIgnored: EXTRA_ACCOUNTS_UNSUPPORTED }))).toBe(note);
    expect(extraAccountsNote(makeAccount({ vendor: "agy" }))).toBe("");
    expect(extraAccountsNote(makeAccount({ vendor: "agy", extraAccountsIgnored: "something_else" }))).toBe("");
    const ignored = render(makeAccount({ vendor: "agy", extraAccountsIgnored: EXTRA_ACCOUNTS_UNSUPPORTED }));
    expect(ignored).toContain('data-part="account-extra-accounts-note"');
    expect(ignored).toContain(note);
    expect(render(makeAccount({ vendor: "claude" }))).not.toContain("account-extra-accounts-note");
  });

  it("escapes a hostile group or label and never renders it as markup (FUG-128)", () => {
    const html = renderToStaticMarkup(
      createElement(
        TooltipProvider,
        null,
        createElement(AccountCard, {
          account: makeAccount({
            vendor: "agy",
            windows: [{ name: "g1_b1", utilization: 0.2, resetsAt: "", status: "", group: "<img src=x onerror=alert(1)>", label: "<b>5h</b>" }],
          }),
          login: undefined,
          nowMs: NOW_MS,
          checking: false,
          checkingVendor: false,
          hasListError: false,
          onRetry: () => undefined,
          onStartLogin: () => undefined,
          onCancelLogin: () => undefined,
          onSubmitCode: async () => true,
          onDismissLogin: () => undefined,
          onOpenUrl: () => undefined,
        }),
      ),
    );
    expect(html).not.toContain("<img src=x");
    expect(html).not.toContain("<b>5h</b>");
    expect(html).toContain("&lt;img src=x onerror=alert(1)&gt;");
  });

  it("renders login block immediately for Claude with masked secret input, labelled fallback buttons with hostnames, XSS escaping, and Code sent / Sign in again states", () => {
    const runningHtml = renderToStaticMarkup(
      createElement(
        TooltipProvider,
        null,
        createElement(AccountLoginBlock, {
          vendor: "claude",
          login: makeLogin({
            prompt:
              "Open https://claude.ai/oauth/authorize?code=true\nLoopback ignored: https://127.0.0.1:8443/steal\n<img src=x onerror=alert(1)>\njavascript:alert(2)",
            codeSent: true,
          }),
          onSubmitCode: async () => true,
          onDismiss: () => undefined,
          onOpenUrl: () => undefined,
        }),
      ),
    );

    expect(runningHtml).toContain(loginCodeGuidance("claude"));
    expect(runningHtml).toContain('type="password"');
    expect(runningHtml).not.toContain("Reveal secret");
    expect(runningHtml).toContain(">Submit<");
    expect(runningHtml).toContain(loginCodeSentLabel("claude"));
    expect(runningHtml).toContain(LOGIN_FALLBACK_URL_LABEL);
    expect(runningHtml).toContain('data-hostname="claude.ai"');
    // Untrusted HTML in CLI output must be escaped, never injected.
    expect(runningHtml).not.toContain("<img src=x");
    expect(runningHtml).toContain("&lt;img src=x onerror=alert(1)&gt;");
    // Only one public https button (loopback and javascript: links must not produce buttons).
    expect(runningHtml.match(new RegExp(LOGIN_FALLBACK_URL_LABEL.replace(/[()]/g, "\\$&"), "g"))).toHaveLength(1);
    expect(runningHtml).not.toContain('data-hostname="127.0.0.1"');

    // Multiple public URLs visibly distinguish their destination hostnames without raw URLs.
    const multiUrlHtml = renderToStaticMarkup(
      createElement(
        TooltipProvider,
        null,
        createElement(AccountLoginBlock, {
          vendor: "claude",
          login: makeLogin({
            prompt: "Primary https://claude.ai/oauth/authorize?code=1\nBackup https://console.anthropic.com/login",
          }),
          onSubmitCode: async () => true,
          onDismiss: () => undefined,
          onOpenUrl: () => undefined,
        }),
      ),
    );
    expect(multiUrlHtml).toContain(`${LOGIN_FALLBACK_URL_LABEL} · claude.ai`);
    expect(multiUrlHtml).toContain(`${LOGIN_FALLBACK_URL_LABEL} · console.anthropic.com`);

    const failedCardHtml = renderToStaticMarkup(
      createElement(
        TooltipProvider,
        null,
        createElement(AccountCard, {
          account: makeAccount({ state: ACCOUNT_STATE_NEEDS_LOGIN, login: ACCOUNT_LOGIN_LOGGED_OUT }),
          login: makeLogin({ state: LOGIN_STATE_FAILED, prompt: "bad code" }),
          nowMs: NOW_MS,
          checking: false,
          checkingVendor: false,
          hasListError: false,
          onRetry: () => undefined,
          onStartLogin: () => undefined,
          onCancelLogin: () => undefined,
          onSubmitCode: async () => true,
          onDismissLogin: () => undefined,
          onOpenUrl: () => undefined,
        }),
      ),
    );
    expect(failedCardHtml).toContain(SIGN_IN_AGAIN_LABEL);
    expect(failedCardHtml).toContain("Claude did not accept the login.");
  });

  it("wires AccountsSlot into SlotContainer with Refresh header action", () => {
    const data = createHostData({ transport: createRouterTransport(() => {}), manager: NOOP_MANAGER });
    const pane: SlotPane = { id: "s-acc", kind: "accounts", title: "Accounts & Quota" };
    const html = renderToStaticMarkup(
      createElement(
        HostDataProvider,
        { data },
        createElement(TooltipProvider, null, createElement(SlotChromeProvider, { chrome: CHROME }, createElement(AccountsSlot, { pane }))),
      ),
    );
    expect(html).toContain('data-part="slot-container"');
    expect(html).toContain('aria-label="Refresh accounts"');
  });
});
