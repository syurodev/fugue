// End-to-end integration of the accounts data layer over the real transport
// path: generated Connect AccountService client -> worker transport -> hostlink
// (with allowlist enforcement) -> FakeHost on a unix socket.

import { create } from "@bufbuild/protobuf";
import { Code, ConnectError } from "@connectrpc/connect";
import { describe, expect, it } from "vitest";
import {
  AccountCheckSchema,
  AccountSchema,
  CancelLoginResponseSchema,
  CheckAccountsResponseSchema,
  ListAccountsResponseSchema,
  QuotaWindowSchema,
  StartLoginResponseSchema,
  SubmitLoginCodeResponseSchema,
} from "../../gen/fugue/accounts/v1/accounts_pb";
import { Vendor } from "../../gen/fugue/vendors/v1/vendors_pb";
import { until } from "../../testing/harness";
import { accountsList } from "./accountsModel";
import { jsonBytes } from "./testing/dataFixtures";
import { eventMessage, snapshotMessage, startDataLayer } from "./testing/dataHarness";

describe("accounts integration (allowlist + hostlink + quota & login topics)", () => {
  it("subscribes to quota and login topics, applies snapshots and live events, and catches up across host restart", async () => {
    const layer = await startDataLayer(
      {
        accounts: {
          listAccounts: () =>
            create(ListAccountsResponseSchema, {
              accounts: [
                create(AccountSchema, {
                  vendor: Vendor.CLAUDE,
                  state: "ok",
                  login: "logged_in",
                  cli: "installed",
                  checkedAt: "2026-12-02T10:00:00Z",
                  quotaKnown: true,
                  quotaGate: 0.75,
                  windows: [create(QuotaWindowSchema, { name: "five_hour", utilization: 0.42, resetsAt: "2026-12-02T12:00:00Z", status: "allowed" })],
                }),
              ],
            }),
        },
      },
      (req) => {
        if (req.topic === "quota") {
          return [
            snapshotMessage(
              1,
              layer.incarnation,
              jsonBytes({
                accounts: [
                  {
                    vendor: "claude",
                    state: "ok",
                    login: "logged_in",
                    cli: "installed",
                    checked_at: "2026-12-02T10:00:00Z",
                    quota_known: true,
                    quota_gate: 0.75,
                    windows: [{ name: "five_hour", utilization: 0.42, resets_at: "2026-12-02T12:00:00Z", status: "allowed" }],
                  },
                ],
              }),
            ),
          ];
        }
        if (req.topic === "login") {
          return [snapshotMessage(1, layer.incarnation, jsonBytes({ logins: [] }))];
        }
        return [];
      },
    );

    await layer.connected();
    await until(() => layer.data.store.getState().accounts.hasSnapshot);
    expect(accountsList(layer.data.store.getState().accounts)).toMatchObject([
      { vendor: "claude", state: "ok", quotaGate: 0.75, windows: [{ name: "five_hour", utilization: 0.42 }] },
    ]);

    // Incremental quota update on `quota` topic.
    layer.feeds.push(
      "quota",
      eventMessage(
        2,
        "quota.account_changed",
        jsonBytes({
          vendor: "codex",
          state: "paused",
          paused_until: "2026-12-02T11:35:00Z",
          login: "logged_in",
          cli: "installed",
          checked_at: "2026-12-02T10:01:00Z",
          quota_known: true,
          quota_gate: 0.85,
          windows: [{ name: "five_hour", utilization: 1.0, status: "rejected" }],
        }),
      ),
    );
    await until(() => Boolean(layer.data.store.getState().accounts.accounts.codex));
    expect(layer.data.store.getState().accounts.accounts.codex).toMatchObject({ state: "paused", quotaGate: 0.85 });

    // Host restarts with a new incarnation -> store resets and reloads from new snapshot.
    layer.incarnation = "inc-B";
    await layer.restartHost();
    await until(() => layer.data.store.getState().incarnationId === "inc-B" && layer.data.store.getState().accounts.hasSnapshot);
    expect(accountsList(layer.data.store.getState().accounts).map((a) => a.vendor)).toEqual(["claude"]);
  });

  it("sends CheckAccounts with empty vendors for Refresh and single vendor for per-vendor Retry", async () => {
    const seenChecks: Vendor[][] = [];
    const layer = await startDataLayer({
      accounts: {
        checkAccounts: (req) => {
          seenChecks.push([...req.vendors]);
          return create(CheckAccountsResponseSchema, {
            checks: [create(AccountCheckSchema, { vendor: Vendor.CODEX, outcome: "ok" })],
            accounts: [
              create(AccountSchema, { vendor: Vendor.CLAUDE, state: "ok", login: "logged_in", cli: "installed", checkedAt: "2026-12-02T10:05:00Z" }),
              create(AccountSchema, { vendor: Vendor.CODEX, state: "ok", login: "logged_in", cli: "installed", checkedAt: "2026-12-02T10:05:00Z" }),
            ],
          });
        },
      },
    });

    await layer.connected();
    await layer.data.accounts.checkAccounts();
    await layer.data.accounts.checkAccounts(["codex"]);

    expect(seenChecks).toEqual([[], [Vendor.CODEX]]);
    expect(layer.data.store.getState().accounts.accounts.codex?.state).toBe("ok");
  });

  it("DA-E18: StartLogin, CancelLogin, and SubmitLoginCode retry reuses command_id without storing secret in store", async () => {
    let cmdSeq = 0;
    let failFirstSubmit = true;
    const submitCalls: Array<{ commandId: string; loginId: string; codeLen: number }> = [];
    const cancelled: Vendor[] = [];

    const layer = await startDataLayer(
      {
        accounts: {
          startLogin: () => create(StartLoginResponseSchema, { loginId: "login-claude-42" }),
          cancelLogin: (req) => {
            cancelled.push(req.vendor);
            return create(CancelLoginResponseSchema, {});
          },
          submitLoginCode: (req) => {
            submitCalls.push({ commandId: req.commandId, loginId: req.loginId, codeLen: req.code.length });
            if (failFirstSubmit) {
              failFirstSubmit = false;
              throw new ConnectError("transient host error", Code.Unavailable);
            }
            return create(SubmitLoginCodeResponseSchema, {});
          },
        },
      },
      undefined,
      { newLoginCodeCommandId: () => `cmd-test-${++cmdSeq}` },
    );

    await layer.connected();
    await layer.data.accounts.startLogin("claude");
    expect(layer.data.store.getState().accounts.logins.claude?.loginId).toBe("login-claude-42");

    // Live login topic prompt arrives.
    layer.feeds.push(
      "login",
      eventMessage(
        2,
        "login.progress",
        jsonBytes({
          vendor: "claude",
          login_id: "login-claude-42",
          state: "waiting",
          prompt: "https://claude.ai/oauth/authorize?code=true",
        }),
      ),
    );
    await until(() => layer.data.store.getState().accounts.logins.claude?.state === "waiting");

    const secretCode = "oauth-secret-code#state-999";
    // First attempt fails transiently — safe fixed message is shown, never raw host/transport text.
    const ok1 = await layer.data.accounts.submitLoginCode("claude", "login-claude-42", secretCode);
    expect(ok1).toBe(false);
    expect(layer.data.store.getState().accounts.logins.claude?.codeError).toBe("Host is unavailable. Check the connection and try again.");
    expect(layer.data.store.getState().accounts.logins.claude?.codeError).not.toContain("transient host error");
    // Retry must reuse the exact same command_id.
    const ok2 = await layer.data.accounts.submitLoginCode("claude", "login-claude-42", secretCode);
    expect(ok2).toBe(true);
    // A later submit after acceptance gets a new command_id.
    const ok3 = await layer.data.accounts.submitLoginCode("claude", "login-claude-42", "second-code#state");
    expect(ok3).toBe(true);

    expect(submitCalls.map((c) => c.commandId)).toEqual(["cmd-test-1", "cmd-test-1", "cmd-test-2"]);
    expect(submitCalls[0]?.loginId).toBe("login-claude-42");

    // Secret code must never appear in store state.
    expect(JSON.stringify(layer.data.store.getState())).not.toContain(secretCode);
    expect(layer.data.store.getState().accounts.logins.claude?.codeSent).toBe(true);

    await layer.data.accounts.cancelLogin("claude");
    expect(cancelled).toEqual([Vendor.CLAUDE]);
  });
});
