import { readFileSync } from "node:fs";
import { fileURLToPath } from "node:url";
import { describe, expect, it } from "vitest";
import { asVaultFailure, type StoredSecretVM, VaultFailure } from "../../data";
import {
  canMutateSecrets,
  gateBanner,
  groupSecrets,
  LOCKED_BANNER,
  MAX_SECRET_VALUE_BYTES,
  resolveVaultWorkspaceId,
  secretNameError,
  secretValueError,
  setupError,
  vaultFailureMessage,
} from "./vaultHelpers";

const secret = (id: string, scopeKind: "global" | "workspace", scopeId: string, name: string): StoredSecretVM => ({
  secretId: id,
  scopeKind,
  scopeId,
  name,
  description: "",
  updatedAtMs: 0,
});

describe("vault helpers", () => {
  it("allows secret mutations only when the host said unlocked (fail closed)", () => {
    expect(canMutateSecrets("unlocked")).toBe(true);
    expect(canMutateSecrets("locked")).toBe(false);
    expect(canMutateSecrets("not_configured")).toBe(false);
    expect(canMutateSecrets("unknown")).toBe(false);
  });

  it("explains every phase that blocks changes, with the INV-09 wording for locked", () => {
    expect(gateBanner("locked")).toBe(LOCKED_BANNER);
    expect(LOCKED_BANNER).toBe("Vault is locked — unlock to add, update, or delete secrets");
    expect(gateBanner("not_configured")).toContain("not set up");
    expect(gateBanner("unknown")).toContain("unavailable");
    expect(gateBanner("unlocked")).toBeNull();
  });

  it("validates the setup passphrase: 8 characters and a matching confirmation", () => {
    expect(setupError("short", "short")).toMatch(/at least 8/);
    expect(setupError("long enough", "different")).toMatch(/do not match/);
    expect(setupError("long enough", "long enough")).toBeNull();
  });

  it("validates secret names and values, the value by bytes", () => {
    expect(secretNameError("  ")).not.toBeNull();
    expect(secretNameError("API_TOKEN")).toBeNull();
    expect(secretValueError("")).not.toBeNull();
    expect(secretValueError("x".repeat(MAX_SECRET_VALUE_BYTES))).toBeNull();
    expect(secretValueError("x".repeat(MAX_SECRET_VALUE_BYTES + 1))).toMatch(/64 KiB/);
    // Three bytes per character: over the cap in bytes though under it in characters.
    expect(secretValueError("€".repeat(MAX_SECRET_VALUE_BYTES / 2))).not.toBeNull();
  });

  it("words each failure without the host's free text", () => {
    expect(vaultFailureMessage(new VaultFailure("invalid_passphrase"))).toBe("Invalid passphrase or recovery key.");
    expect(vaultFailureMessage(new VaultFailure("rate_limited", 12))).toBe("Too many attempts. Wait 12s before retrying.");
    expect(vaultFailureMessage(new VaultFailure("rate_limited"))).toBe("Too many attempts. Wait before retrying.");
    expect(vaultFailureMessage(new VaultFailure("locked"))).toMatch(/locked/);
  });

  it("groups global secrets and the current workspace's, sorted, and hides other workspaces", () => {
    const all = [
      secret("1", "workspace", "ws-1", "B_DB"),
      secret("2", "global", "", "Z_KEY"),
      secret("3", "workspace", "ws-2", "OTHER"),
      secret("4", "global", "", "A_KEY"),
      secret("5", "workspace", "ws-1", "A_DB"),
    ];
    const groups = groupSecrets(all, "ws-1", "Core");
    expect(groups.map((g) => [g.id, g.title, g.secrets.map((s) => s.secretId)])).toEqual([
      ["global", "Global", ["4", "2"]],
      ["workspace", "Workspace · Core", ["5", "1"]],
    ]);
    expect(groupSecrets(all, "", "").map((g) => g.id)).toEqual(["global"]);
  });

  it("falls back to the first workspace when the vault pane has no workspaceId", () => {
    expect(resolveVaultWorkspaceId("ws-2", [{ id: "ws-1" }, { id: "ws-2" }])).toBe("ws-2");
    expect(resolveVaultWorkspaceId(undefined, [{ id: "ws-1" }, { id: "ws-2" }])).toBe("ws-1");
    expect(resolveVaultWorkspaceId("", [{ id: "ws-1" }])).toBe("ws-1");
    expect(resolveVaultWorkspaceId(undefined, undefined)).toBe("");
  });
});

describe("plaintext hygiene", () => {
  it("turns any foreign error into a typed failure, so an alert is never empty", () => {
    expect(asVaultFailure(new Error("boom")).kind).toBe("failed");
    expect(asVaultFailure(undefined).kind).toBe("failed");
    const typed = new VaultFailure("locked");
    expect(asVaultFailure(typed)).toBe(typed);
  });

  it("keeps passphrases, recovery keys and secret values out of TanStack's mutation cache", () => {
    const source = readFileSync(fileURLToPath(new URL("../../data/vaultHooks.ts", import.meta.url)), "utf8");
    // A mutation would keep its variables and result for the cache's gcTime.
    expect(source).not.toMatch(/\buseMutation\b\s*[(<]/);
  });
});
