import { create, toBinary } from "@bufbuild/protobuf";
import { Code, ConnectError } from "@connectrpc/connect";
import { describe, expect, it } from "vitest";
import { ErrorDetailSchema } from "../../gen/fugue/host/v1/error_detail_pb";
import { connectError } from "../rpc/errorDetails";
import { NO_CAPABILITY_VM, type VendorProbeVM } from "./composerTypes";
import { classifyHostError, deriveWindowFailureBanners, FailureActionError } from "./failureModel";

function errorWithPublicCode(pubCode: string, rawMessage: string, retryAfterSeconds = 0n, connectCode = Code.FailedPrecondition): ConnectError {
  const detail = toBinary(ErrorDetailSchema, create(ErrorDetailSchema, { code: pubCode, retryAfterSeconds }));
  return connectError(rawMessage, connectCode, [{ type: ErrorDetailSchema.typeName, value: detail }]);
}

const PROBE_OK: VendorProbeVM = {
  vendor: "claude",
  outcome: "ok",
  login: "logged_in",
  version: "2.1.331",
  capability: NO_CAPABILITY_VM,
};

describe("classifyHostError (FUG-149)", () => {
  it("maps every public error code without leaking rawMessage", () => {
    const secretRaw = "INTERNAL_STACK_TRACE /secret/path/token=xyz123";
    const cases: readonly [string, string][] = [
      ["host.unavailable", "host.unavailable"],
      ["host.incompatible", "host.incompatible"],
      ["unsupported_version", "host.incompatible"],
      ["host.data_dir_in_use", "host.data_dir_in_use"],
      ["host.store_unsupported", "host.store_unsupported"],
      ["vault.locked", "vault.locked"],
      ["vendor.vault_locked", "vault.locked"],
      ["vendor.not_installed", "vendor.not_installed"],
      ["vendor.needs_login", "vendor.needs_login"],
      ["vendor.logged_out", "vendor.needs_login"],
      ["vendor.capacity", "vendor.capacity"],
      ["vendor.session_state", "vendor.session_state"],
      ["account.paused", "account.paused"],
      ["session.detached", "session.detached"],
      ["task.unknown", "task.unknown"],
      ["budget.exceeded", "budget.exceeded"],
      ["rate_limited", "rate_limited"],
      ["vault.rate_limited", "vault.rate_limited"],
    ];

    for (const [pubCode, expectedCode] of cases) {
      const classified = classifyHostError(errorWithPublicCode(pubCode, secretRaw, 15n));
      expect(classified.code).toBe(expectedCode);
      expect(classified.title).not.toContain(secretRaw);
      expect(classified.message).not.toContain(secretRaw);
      expect(classified.message).not.toContain("xyz123");
    }
  });

  it("preserves retryAfterSeconds on rate_limited and vault.rate_limited", () => {
    const rate = classifyHostError(errorWithPublicCode("rate_limited", "raw", 42n, Code.ResourceExhausted));
    expect(rate.code).toBe("rate_limited");
    expect(rate.retryAfterSeconds).toBe(42);
    expect(rate.message).toContain("42 seconds");

    const vaultRate = classifyHostError(errorWithPublicCode("vault.rate_limited", "raw", 1n, Code.ResourceExhausted));
    expect(vaultRate.code).toBe("vault.rate_limited");
    expect(vaultRate.retryAfterSeconds).toBe(1);
    expect(vaultRate.message).toContain("1 second");
  });

  it("maps Connect status codes when no public ErrorDetail is attached", () => {
    expect(classifyHostError(new ConnectError("raw secret", Code.Unavailable)).code).toBe("host.unavailable");
    expect(classifyHostError(new ConnectError("raw secret", Code.DeadlineExceeded)).code).toBe("host.unavailable");
    expect(classifyHostError(new ConnectError("raw secret", Code.ResourceExhausted)).code).toBe("rate_limited");
    expect(classifyHostError(new ConnectError("raw secret", Code.Unauthenticated)).code).toBe("vendor.needs_login");
    const fallback = classifyHostError(new Error("raw stack /etc/passwd"));
    expect(fallback.code).toBe("failed");
    expect(fallback.message).not.toContain("/etc/passwd");
  });

  it("passes through an existing FailureActionError unchanged", () => {
    const first = classifyHostError(errorWithPublicCode("vault.locked", "ignored"));
    expect(classifyHostError(new FailureActionError(first))).toBe(first);
  });
});

describe("deriveWindowFailureBanners (FUG-149)", () => {
  it("returns no banners when connected, unlocked, and vendor CLI is healthy", () => {
    const banners = deriveWindowFailureBanners({
      connection: { state: "connected", hostVersion: "0.1.0", incarnationId: "inc-1" },
      probes: [PROBE_OK],
    });
    expect(banners).toEqual([]);
  });

  it("shows startup refusal banners exclusively for incompatible, data_dir_in_use, and store_unsupported", () => {
    const incompat = deriveWindowFailureBanners({
      connection: { state: "incompatible", reason: "host speaks v2" },
      probes: [],
    });
    expect(incompat.map((b) => b.id)).toEqual(["host-incompatible"]);

    const inUse = deriveWindowFailureBanners({
      connection: { state: "disconnected", reason: "data_dir_in_use" },
      dataDir: "/tmp/fugue-data",
      probes: [],
    });
    expect(inUse.map((b) => b.id)).toEqual(["host-data-dir-in-use"]);
    expect(inUse[0]?.message).toContain("/tmp/fugue-data");

    const unsupported = deriveWindowFailureBanners({
      connection: { state: "disconnected", reason: "store_unsupported" },
      dataDir: "/tmp/fugue-data",
      probes: [],
    });
    expect(unsupported.map((b) => b.id)).toEqual(["host-store-unsupported"]);
    expect(unsupported[0]?.message).toContain("newer Fugue");
  });

  it("shows vendor CLI not installed and needs login banners without tested-version range warning (FUG-158)", () => {
    const notInstalled = deriveWindowFailureBanners({
      connection: { state: "connected", hostVersion: "0.1.0", incarnationId: "inc-1" },
      probes: [{ ...PROBE_OK, vendor: "claude", outcome: "not_installed" }],
    });
    expect(notInstalled.map((b) => b.id)).toEqual(["vendor-not-installed"]);
    expect(notInstalled[0]?.message).toContain("Claude");

    const needsLogin = deriveWindowFailureBanners({
      connection: { state: "connected", hostVersion: "0.1.0", incarnationId: "inc-1" },
      probes: [{ ...PROBE_OK, vendor: "codex", login: "logged_out" }],
    });
    expect(needsLogin.map((b) => b.id)).toEqual(["vendor-needs-login"]);
    expect(needsLogin[0]?.actionLabel).toBe("Sign in");
    expect(needsLogin[0]?.dismissible).toBe(true);

    // Dismissing the pinned login banner hides it for that vendor only.
    const dismissed = deriveWindowFailureBanners({
      connection: { state: "connected", hostVersion: "0.1.0", incarnationId: "inc-1" },
      probes: [{ ...PROBE_OK, vendor: "codex", login: "logged_out" }],
      dismissedPinKeys: new Set(["vendor-login:codex"]),
    });
    expect(dismissed).toEqual([]);
  });

  it("shows vault locked banner with waiting session count and paused account with verbatim reset time", () => {
    const banners = deriveWindowFailureBanners({
      connection: { state: "connected", hostVersion: "0.1.0", incarnationId: "inc-1" },
      probes: [PROBE_OK],
      vaultLocked: true,
      waitingVaultSessions: 2,
      pausedAccounts: [{ vendor: "claude", accountName: "work", resetsAt: "2026-12-03T04:00:00Z" }],
      timeFormat: { locale: "en-US", timeZone: "UTC", nowMs: Date.parse("2026-12-01T01:00:00Z") },
    });
    expect(banners.map((b) => b.id)).toEqual(["vault-locked", "account-paused-claude-work"]);
    expect(banners[0]?.message).toContain("2 sessions are waiting");
    expect(banners[1]?.message).toContain("Resets: Dec 3, 2026, 4:00 AM (in 2d 3h).");
    expect(banners[1]?.message).not.toContain("2026-12-03T04:00:00Z");
  });
});
