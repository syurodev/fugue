import { createElement } from "react";
import { renderToStaticMarkup } from "react-dom/server";
import { describe, expect, it } from "vitest";
import type { StoredSecretVM, VaultPhase } from "../../data";
import { SecretStore } from "./SecretStore";
import { canMutateSecrets, LOCKED_BANNER } from "./vaultHelpers";

const secrets: StoredSecretVM[] = [
  { secretId: "g1", scopeKind: "global", scopeId: "", name: "OPENAI_API_KEY", description: "Shared key", updatedAtMs: Date.UTC(2026, 10, 1, 12, 0) },
  { secretId: "w1", scopeKind: "workspace", scopeId: "ws-1", name: "STAGING_DB", description: "", updatedAtMs: 0 },
  { secretId: "w2", scopeKind: "workspace", scopeId: "ws-2", name: "OTHER_WORKSPACE_DB", description: "", updatedAtMs: 0 },
];

function render(phase: VaultPhase): string {
  return renderToStaticMarkup(createElement(SecretStore, { phase, secrets, workspaceId: "ws-1", workspaceName: "Core", mutable: canMutateSecrets(phase) }));
}

/** The attributes and text of every button, so a test can say which ones are disabled. */
function buttons(html: string): { text: string; disabled: boolean }[] {
  return [...html.matchAll(/<button([^>]*)>(.*?)<\/button>/gs)].map((m) => ({
    text: (m[2] ?? "").replace(/<[^>]*>/g, "").trim(),
    disabled: /\sdisabled(=|\s|>)/.test(m[1] ?? "") || /data-disabled/.test(m[1] ?? ""),
  }));
}

describe("secret store (DA-E17, INV-09)", () => {
  it("lists the metadata of global and current-workspace secrets while the vault is locked, under the banner, with every mutation disabled", () => {
    const html = render("locked");
    expect(html).toContain(LOCKED_BANNER);
    for (const name of ["OPENAI_API_KEY", "STAGING_DB", "Shared key", "Workspace · Core"]) expect(html).toContain(name);
    expect(html).not.toContain("OTHER_WORKSPACE_DB");
    const mutating = buttons(html).filter((b) => ["Add secret", "Replace", "Delete"].includes(b.text));
    expect(mutating).toHaveLength(1 + 2 * 2);
    expect(mutating.every((b) => b.disabled)).toBe(true);
  });

  it.each(["not_configured", "unknown"] as const)("fails closed when the vault is %s", (phase) => {
    const html = render(phase);
    expect(html).toContain('role="'); // the banner is announced
    expect(
      buttons(html)
        .filter((b) => ["Add secret", "Replace", "Delete"].includes(b.text))
        .every((b) => b.disabled),
    ).toBe(true);
  });

  it("enables add, replace and delete when unlocked, with no banner", () => {
    const html = render("unlocked");
    expect(html).not.toContain(LOCKED_BANNER);
    const mutating = buttons(html).filter((b) => ["Add secret", "Replace", "Delete"].includes(b.text));
    expect(mutating).toHaveLength(5);
    expect(mutating.some((b) => b.disabled)).toBe(false);
  });

  it("is write-only: no row can reveal or copy a value", () => {
    const html = render("unlocked");
    expect(html).not.toMatch(/reveal|show value|copy/i);
    expect(html).toContain('data-part="secret-row"');
    expect(html).toContain("Global");
    expect(html).toContain("Workspace");
    expect(html).toContain("Updated");
  });
});
