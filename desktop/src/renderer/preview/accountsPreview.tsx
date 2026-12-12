import { create } from "@bufbuild/protobuf";
import { Code, ConnectError, createRouterTransport } from "@connectrpc/connect";
import { useEffect, useMemo } from "react";
import {
  type Account,
  AccountCheckSchema,
  AccountSchema,
  AccountService,
  CancelLoginResponseSchema,
  CheckAccountsResponseSchema,
  ListAccountsResponseSchema,
  QuotaWindowSchema,
  StartLoginResponseSchema,
  SubmitLoginCodeResponseSchema,
} from "../../gen/fugue/accounts/v1/accounts_pb";
import { SubscribeResponseSchema } from "../../gen/fugue/host/v1/event_pb";
import { HostService } from "../../gen/fugue/host/v1/host_pb";
import { HostStatusResponseSchema } from "../../gen/fugue/host/v1/status_pb";
import { Vendor } from "../../gen/fugue/vendors/v1/vendors_pb";
import type { ThemeMode } from "../../kit";
import { createHostData, HostDataProvider } from "../data";
import { AppFrame } from "../frame/AppFrame";
import type { FrameData } from "../frame/frameData";
import { SAMPLE_SESSIONS, SAMPLE_WORKSPACES } from "../frame/sampleData";
import { HostConnectionManager } from "../rpc/hostConnection";

type AccountsScene =
  | "overview"
  | "chips"
  | "checking"
  | "login-code"
  | "login-failed"
  | "stale"
  | "agy-quota"
  | "agy-no-quota"
  | "agy-login"
  | "agy-single-account";

function parseThemeParam(): ThemeMode {
  const param = new URLSearchParams(window.location.search).get("theme");
  return param === "dark" ? "dark" : "light";
}

function parseSceneParam(): AccountsScene {
  const param = new URLSearchParams(window.location.search).get("scene");
  if (
    param === "overview" ||
    param === "chips" ||
    param === "checking" ||
    param === "login-code" ||
    param === "login-failed" ||
    param === "stale" ||
    param === "agy-quota" ||
    param === "agy-no-quota" ||
    param === "agy-login" ||
    param === "agy-single-account"
  ) {
    return param;
  }
  return "overview";
}

function parseFailOnceParam(): boolean {
  return new URLSearchParams(window.location.search).get("failOnce") === "1";
}

function vendorName(v: Vendor): string {
  if (v === Vendor.CLAUDE) return "claude";
  if (v === Vendor.CODEX) return "codex";
  if (v === Vendor.AGY) return "agy";
  return "";
}

function accountToWireJson(a: Account) {
  return {
    vendor: vendorName(a.vendor),
    state: a.state,
    paused_until: a.pausedUntil,
    login: a.login,
    quota_known: a.quotaKnown,
    quota_gate: a.quotaGate,
    windows: a.windows.map((w) => ({
      name: w.name,
      utilization: w.utilization,
      resets_at: w.resetsAt,
      status: w.status,
      group: w.group,
      label: w.label,
    })),
    updated_at: a.updatedAt,
    cli: a.cli,
    checked_at: a.checkedAt,
    check_failed: a.checkFailed,
    check_outcome: a.checkOutcome,
    extra_accounts_ignored: a.extraAccountsIgnored,
  };
}

function isoOffset(nowMs: number, deltaMs: number): string {
  return new Date(nowMs + deltaMs).toISOString();
}

function buildSceneData(
  scene: AccountsScene,
  nowMs: number,
): {
  accounts: Account[];
  logins: Array<{ vendor: string; login_id: string; state: string; prompt: string }>;
} {
  const freshCheck = isoOffset(nowMs, -15_000);
  const twoMinAgo = isoOffset(nowMs, -2 * 60_000);
  const fiveMinAgo = isoOffset(nowMs, -5 * 60_000);
  const resets2h15m = isoOffset(nowMs, (2 * 60 + 15) * 60_000);
  const resets3d4h = isoOffset(nowMs, (3 * 24 + 4) * 60 * 60_000);
  const paused1h35m = isoOffset(nowMs, (60 + 35) * 60_000);

  switch (scene) {
    case "overview":
      return {
        accounts: [
          create(AccountSchema, {
            vendor: Vendor.CLAUDE,
            state: "ok",
            login: "logged_in",
            cli: "installed",
            checkedAt: freshCheck,
            quotaKnown: true,
            quotaGate: 0.85,
            windows: [
              create(QuotaWindowSchema, { name: "five_hour", utilization: 0.42, resetsAt: resets2h15m, status: "allowed" }),
              create(QuotaWindowSchema, { name: "seven_day", utilization: 0.78, resetsAt: resets3d4h, status: "allowed_warning" }),
            ],
          }),
          create(AccountSchema, {
            vendor: Vendor.CODEX,
            state: "paused",
            pausedUntil: paused1h35m,
            login: "logged_in",
            cli: "installed",
            checkedAt: freshCheck,
            quotaKnown: true,
            quotaGate: 0.85,
            windows: [create(QuotaWindowSchema, { name: "five_hour", utilization: 1.0, resetsAt: paused1h35m, status: "rejected" })],
          }),
          create(AccountSchema, {
            vendor: Vendor.AGY,
            state: "ok",
            login: "logged_in",
            cli: "installed",
            checkedAt: freshCheck,
            quotaKnown: false,
            quotaGate: 0,
            windows: [],
          }),
        ],
        logins: [],
      };

    case "chips":
      return {
        accounts: [
          create(AccountSchema, {
            vendor: Vendor.CLAUDE,
            state: "unknown",
            login: "unknown",
            cli: "not_installed",
            checkedAt: freshCheck,
            checkOutcome: "not_installed",
            quotaKnown: true,
            windows: [],
          }),
          create(AccountSchema, {
            vendor: Vendor.CODEX,
            state: "unknown",
            login: "logged_in",
            cli: "installed",
            checkedAt: fiveMinAgo,
            checkFailed: true,
            checkOutcome: "timed_out",
            quotaKnown: true,
            windows: [],
          }),
          create(AccountSchema, {
            vendor: Vendor.AGY,
            state: "needs_login",
            login: "logged_out",
            cli: "installed",
            checkedAt: freshCheck,
            quotaKnown: true,
            windows: [],
          }),
        ],
        logins: [],
      };

    case "checking":
      return {
        accounts: [
          create(AccountSchema, {
            vendor: Vendor.CLAUDE,
            state: "unknown",
            login: "unknown",
            cli: "unknown",
            checkedAt: "",
            checkFailed: false,
            quotaKnown: true,
            windows: [],
          }),
          create(AccountSchema, {
            vendor: Vendor.CODEX,
            state: "ok",
            login: "logged_in",
            cli: "installed",
            checkedAt: freshCheck,
            quotaKnown: true,
            quotaGate: 0.7,
            windows: [
              create(QuotaWindowSchema, { name: "five_hour", utilization: 0.35, resetsAt: resets2h15m, status: "allowed" }),
              create(QuotaWindowSchema, { name: "seven_day", utilization: 0.88, resetsAt: resets3d4h, status: "allowed" }),
            ],
          }),
          create(AccountSchema, {
            vendor: Vendor.AGY,
            state: "ok",
            login: "logged_in",
            cli: "installed",
            checkedAt: freshCheck,
            quotaKnown: false,
            windows: [],
          }),
        ],
        logins: [],
      };

    case "login-code":
      return {
        accounts: [
          create(AccountSchema, {
            vendor: Vendor.CLAUDE,
            state: "needs_login",
            login: "logged_out",
            cli: "installed",
            checkedAt: freshCheck,
            quotaKnown: true,
            windows: [],
          }),
          create(AccountSchema, {
            vendor: Vendor.CODEX,
            state: "ok",
            login: "logged_in",
            cli: "installed",
            checkedAt: freshCheck,
            quotaKnown: true,
            quotaGate: 0.85,
            windows: [create(QuotaWindowSchema, { name: "five_hour", utilization: 0.25, resetsAt: resets2h15m, status: "allowed" })],
          }),
        ],
        logins: [
          {
            vendor: "claude",
            login_id: "login-claude-1",
            state: "waiting",
            prompt:
              "Opening browser to sign in…\nIf the browser didn't open, visit:\nhttps://claude.ai/oauth/authorize?code=true\nUnsafe ignored: https://127.0.0.1:8443/steal javascript:alert(1) <img src=x onerror=alert(1)>",
          },
        ],
      };

    case "login-failed":
      return {
        accounts: [
          create(AccountSchema, {
            vendor: Vendor.CLAUDE,
            state: "needs_login",
            login: "logged_out",
            cli: "installed",
            checkedAt: freshCheck,
            quotaKnown: true,
            windows: [],
          }),
        ],
        logins: [
          {
            vendor: "claude",
            login_id: "login-claude-fail",
            state: "failed",
            prompt: "Couldn't log in: That code wasn't accepted.",
          },
        ],
      };

    case "agy-quota":
      // agy's two quota groups, each with its weekly and 5-hour bucket, beside a
      // Codex card so the rows can be compared: same components, same gate.
      return {
        accounts: [
          create(AccountSchema, {
            vendor: Vendor.AGY,
            state: "ok",
            login: "logged_in",
            cli: "installed",
            checkedAt: freshCheck,
            quotaKnown: true,
            quotaGate: 0.85,
            windows: [
              create(QuotaWindowSchema, { name: "g1_b1", group: "Gemini Models", label: "7d", utilization: 0.38, resetsAt: resets3d4h, status: "allowed" }),
              create(QuotaWindowSchema, { name: "g1_b2", group: "Gemini Models", label: "5h", utilization: 0.72, resetsAt: resets2h15m, status: "allowed" }),
              create(QuotaWindowSchema, {
                name: "g2_b1",
                group: "Claude and GPT models",
                label: "7d",
                utilization: 0.1,
                resetsAt: resets3d4h,
                status: "allowed",
              }),
              create(QuotaWindowSchema, {
                name: "g2_b2",
                group: "Claude and GPT models",
                label: "5h",
                utilization: 0.9,
                resetsAt: resets2h15m,
                status: "allowed_warning",
              }),
            ],
          }),
          create(AccountSchema, {
            vendor: Vendor.CODEX,
            state: "ok",
            login: "logged_in",
            cli: "installed",
            checkedAt: freshCheck,
            quotaKnown: true,
            quotaGate: 0.85,
            windows: [create(QuotaWindowSchema, { name: "five_hour", utilization: 0.25, resetsAt: resets2h15m, status: "allowed" })],
          }),
        ],
        logins: [],
      };

    case "agy-no-quota":
      return {
        accounts: [
          create(AccountSchema, {
            vendor: Vendor.AGY,
            state: "ok",
            login: "logged_in",
            cli: "installed",
            checkedAt: freshCheck,
            quotaKnown: true,
            quotaGate: 0.85,
            windows: [],
          }),
        ],
        logins: [],
      };

    case "agy-login":
      // What the host relays while `agy acp --login` waits: agy's own lines, with the one
      // allowlisted Google link. A signed-in Codex card sits beside it for comparison.
      return {
        accounts: [
          create(AccountSchema, {
            vendor: Vendor.AGY,
            state: "needs_login",
            login: "logged_out",
            cli: "installed",
            checkedAt: freshCheck,
            quotaKnown: true,
            windows: [],
          }),
          create(AccountSchema, {
            vendor: Vendor.CODEX,
            state: "ok",
            login: "logged_in",
            cli: "installed",
            checkedAt: freshCheck,
            quotaKnown: true,
            quotaGate: 0.85,
            windows: [create(QuotaWindowSchema, { name: "five_hour", utilization: 0.25, resetsAt: resets2h15m, status: "allowed" })],
          }),
        ],
        logins: [
          {
            vendor: "agy",
            login_id: "login-agy-1",
            state: "waiting",
            prompt:
              "Open this link in a browser to log in with Google:\n\n  https://accounts.google.com/o/oauth2/auth?access_type=offline&client_id=preview&redirect_uri=https%3A%2F%2Fantigravity.google%2Foauth-callback&response_type=code&state=preview\n\nThen paste the authorization code, or the full URL of the page you land on, and press Enter:",
          },
        ],
      };

    case "agy-single-account":
      // Extra agy accounts are configured and ignored, beside a Claude card that is not affected.
      return {
        accounts: [
          create(AccountSchema, {
            vendor: Vendor.CLAUDE,
            state: "ok",
            login: "logged_in",
            cli: "installed",
            checkedAt: freshCheck,
            quotaKnown: true,
            quotaGate: 0.85,
            windows: [create(QuotaWindowSchema, { name: "five_hour", utilization: 0.42, resetsAt: resets2h15m, status: "allowed" })],
          }),
          create(AccountSchema, {
            vendor: Vendor.AGY,
            state: "ok",
            login: "logged_in",
            cli: "installed",
            checkedAt: freshCheck,
            quotaKnown: true,
            quotaGate: 0.85,
            windows: [],
            extraAccountsIgnored: "single_account_vendor",
          }),
        ],
        logins: [],
      };

    case "stale":
      return {
        accounts: [
          create(AccountSchema, {
            vendor: Vendor.CLAUDE,
            state: "ok",
            login: "logged_in",
            cli: "installed",
            checkedAt: twoMinAgo,
            quotaKnown: true,
            quotaGate: 0.85,
            windows: [create(QuotaWindowSchema, { name: "five_hour", utilization: 0.2, resetsAt: resets2h15m, status: "allowed" })],
          }),
          create(AccountSchema, {
            vendor: Vendor.CODEX,
            state: "unknown",
            login: "logged_in",
            cli: "installed",
            checkedAt: fiveMinAgo,
            checkFailed: true,
            checkOutcome: "timed_out",
            quotaKnown: true,
            windows: [],
          }),
        ],
        logins: [],
      };
  }
}

function makePreviewFrameData(): FrameData {
  const accountsPane = { kind: "accounts" as const, title: "Accounts & Quota" };
  return {
    workspaces: SAMPLE_WORKSPACES,
    sessions: SAMPLE_SESSIONS,
    initialPanes: [accountsPane],
    fillPanes: [accountsPane],
  };
}

export function AccountsPreview() {
  const theme = parseThemeParam();
  const scene = parseSceneParam();
  const failOnceInitial = parseFailOnceParam();

  const { hostData, manager } = useMemo(() => {
    const nowMs = Date.now();
    const initial = buildSceneData(scene, nowMs);
    let accounts = initial.accounts;
    const logins = initial.logins;
    let failOnce = failOnceInitial;
    let cmdSeq = 0;

    // Never record secret login codes — only metadata (commandId, loginId) and check vendors.
    const recorded = {
      checkCalls: [] as string[][],
      submitCalls: [] as Array<{ commandId: string; loginId: string }>,
      cancelCalls: [] as string[],
      startCalls: [] as string[],
    };
    (window as unknown as { __accountsPreview?: typeof recorded }).__accountsPreview = recorded;

    const transport = createRouterTransport(({ service }) => {
      service(HostService, {
        hostStatus: () => create(HostStatusResponseSchema, { hostVersion: "preview-1", incarnationId: "inc-preview" }),
        async *subscribe(req, ctx) {
          if (req.topic === "quota") {
            yield create(SubscribeResponseSchema, {
              kind: {
                case: "snapshot",
                value: {
                  sequence: 1n,
                  incarnationId: "inc-preview",
                  state: new TextEncoder().encode(JSON.stringify({ accounts: accounts.map(accountToWireJson) })),
                },
              },
            });
          } else if (req.topic === "login") {
            yield create(SubscribeResponseSchema, {
              kind: {
                case: "snapshot",
                value: {
                  sequence: 1n,
                  incarnationId: "inc-preview",
                  state: new TextEncoder().encode(JSON.stringify({ logins })),
                },
              },
            });
          } else {
            yield create(SubscribeResponseSchema, {
              kind: {
                case: "snapshot",
                value: { sequence: 1n, incarnationId: "inc-preview", state: new Uint8Array() },
              },
            });
          }
          await new Promise<void>((resolve) => {
            if (ctx.signal.aborted) {
              resolve();
              return;
            }
            ctx.signal.addEventListener("abort", () => resolve(), { once: true });
          });
        },
      });

      service(AccountService, {
        listAccounts: () => create(ListAccountsResponseSchema, { accounts }),
        checkAccounts: (req) => {
          const requested = req.vendors.map(vendorName);
          recorded.checkCalls.push(requested);
          const nowIso = new Date().toISOString();
          accounts = accounts.map((acc) => {
            const name = vendorName(acc.vendor);
            if (requested.length > 0 && !requested.includes(name)) return acc;
            if (acc.cli === "not_installed") return acc;
            return create(AccountSchema, {
              ...acc,
              state: acc.state === "needs_login" ? "needs_login" : "ok",
              login: acc.state === "needs_login" ? "logged_out" : "logged_in",
              checkedAt: nowIso,
              checkFailed: false,
              checkOutcome: "ok",
            });
          });
          return create(CheckAccountsResponseSchema, {
            checks: accounts.map((acc) => create(AccountCheckSchema, { vendor: acc.vendor, outcome: acc.checkOutcome || "ok" })),
            accounts,
          });
        },
        startLogin: (req) => {
          const name = vendorName(req.vendor);
          recorded.startCalls.push(name);
          return create(StartLoginResponseSchema, { loginId: `login-${name}-started` });
        },
        cancelLogin: (req) => {
          recorded.cancelCalls.push(vendorName(req.vendor));
          return create(CancelLoginResponseSchema, {});
        },
        submitLoginCode: (req) => {
          recorded.submitCalls.push({ commandId: req.commandId, loginId: req.loginId });
          if (failOnce) {
            failOnce = false;
            throw new ConnectError("Host temporarily unavailable", Code.Unavailable);
          }
          return create(SubmitLoginCodeResponseSchema, {});
        },
      });
    });

    const mgr = new HostConnectionManager({ transport });
    const data = createHostData({
      transport,
      manager: mgr,
      newLoginCodeCommandId: () => `cmd-preview-${++cmdSeq}`,
    });
    return { hostData: data, manager: mgr };
  }, [scene, failOnceInitial]);

  useEffect(() => {
    manager.start();
    return () => {
      void manager.stop();
    };
  }, [manager]);

  const frameData = useMemo(() => makePreviewFrameData(), []);

  return (
    <HostDataProvider data={hostData}>
      <AppFrame initialTheme={theme} platformOverride="linux" initialPreset="1-up" data={frameData} />
    </HostDataProvider>
  );
}
