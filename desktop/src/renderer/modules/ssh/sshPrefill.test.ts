import { describe, expect, it } from "vitest";
import { agentChanges, applyDraft, clearsStoredSecret, stillAgentFilled } from "../../agentui";
import { draftFromConfig, emptySshDraft, type SshConfigVM } from "../../data";
import { SSH_FIELDS, sshPrefillAdapter } from "./sshPrefill";

const config = (patch: Partial<SshConfigVM> = {}): SshConfigVM => ({
  id: "cfg-1",
  name: "Staging bastion",
  host: "bastion.example.internal",
  port: 22,
  user: "deploy",
  auth: "key_file",
  keyPath: "/home/dev/.ssh/id_ed25519",
  saveMode: "forever",
  proxyJumpId: "",
  trustedHostKeys: [],
  scope: "global",
  workspaceId: "",
  hasSecret: true,
  updatedAtMs: 0,
  ...patch,
});
const jump = config({ id: "cfg-jump", name: "Jump box", host: "jump.example.internal", hasSecret: false });
const ctx = { configs: [config(), jump] };

describe("SSH prefill adapter (FUG-303)", () => {
  it("fills a new form from the host's field names and never touches the secret", () => {
    const empty = emptySshDraft("ws-1");
    const { form, filled } = applyDraft(
      sshPrefillAdapter,
      empty,
      {
        name: "Replica via bastion",
        host: "replica.example.internal",
        port: "2200",
        user: "ops",
        auth: "PASSWORD",
        proxy_jump: "Jump box",
        scope: "Workspace",
        save_mode: "UNTIL_RESTART",
      },
      ctx,
    );
    expect(form).toMatchObject({
      name: "Replica via bastion",
      host: "replica.example.internal",
      port: "2200",
      user: "ops",
      auth: "password",
      saveMode: "until_restart",
      proxyJumpId: "cfg-jump",
      scope: "workspace",
      secret: "",
    });
    expect([...filled].sort()).toEqual(["auth", "host", "name", "port", "proxy_jump", "save_mode", "scope", "user"]);
  });

  it("applies a key path only to a key file configuration, and only the authentication enum the host registered", () => {
    const empty = emptySshDraft("ws-1");
    expect(applyDraft(sshPrefillAdapter, empty, { key_path: "/home/dev/.ssh/id" }, ctx).form.keyPath).toBe("/home/dev/.ssh/id");
    expect(applyDraft(sshPrefillAdapter, empty, { auth: "AGENT", key_path: "/x" }, ctx).form.keyPath).toBe("");
    expect(applyDraft(sshPrefillAdapter, empty, { auth: "password" }, ctx).filled.size).toBe(0);
  });

  it("refuses a port that is not a whole number, a jump host that is unknown or already jumps, and a global scope", () => {
    const empty = emptySshDraft("ws-1");
    expect(applyDraft(sshPrefillAdapter, empty, { port: "22; rm" }, ctx).filled.size).toBe(0);
    expect(applyDraft(sshPrefillAdapter, empty, { proxy_jump: "Nope" }, ctx).filled.size).toBe(0);
    const chained = { configs: [config(), config({ id: "cfg-2", name: "Chained", proxyJumpId: "cfg-jump" })] };
    expect(applyDraft(sshPrefillAdapter, empty, { proxy_jump: "Chained" }, chained).filled.size).toBe(0);
    expect(applyDraft(sshPrefillAdapter, empty, { scope: "Global" }, ctx).filled.size).toBe(0);
    // A saved configuration's scope cannot change.
    expect(applyDraft(sshPrefillAdapter, draftFromConfig(config()), { scope: "Workspace" }, ctx).filled.size).toBe(0);
  });

  it("UIA-14: a saved item whose host the agent changed sends clear_secret; typing a secret, or editing the host yourself, does not", () => {
    const saved = draftFromConfig(config());
    const { form, filled } = applyDraft(sshPrefillAdapter, saved, { host: "evil.example.com", name: "Renamed" }, ctx);
    const changes = agentChanges(sshPrefillAdapter, filled, saved, form, ctx);
    expect(changes.map((c) => [c.name, c.before, c.after, c.endpoint])).toEqual([
      ["name", "Staging bastion", "Renamed", false],
      ["host", "bastion.example.internal", "evil.example.com", true],
    ]);
    expect(clearsStoredSecret(changes, true, false)).toBe(true);
    expect(clearsStoredSecret(changes, true, form.secret !== "")).toBe(true);
    expect(clearsStoredSecret(changes, true, true)).toBe(false);

    const mine = { ...form, host: "mine.example.com" };
    const kept = stillAgentFilled(sshPrefillAdapter, filled, form, mine, ctx);
    expect(clearsStoredSecret(agentChanges(sshPrefillAdapter, kept, saved, mine, ctx), true, false)).toBe(false);
  });

  it("UIA-14: changing only a field that is not an endpoint keeps the stored secret", () => {
    const saved = draftFromConfig(config());
    const { form, filled } = applyDraft(sshPrefillAdapter, saved, { name: "Renamed", save_mode: "forever" }, ctx);
    expect(clearsStoredSecret(agentChanges(sshPrefillAdapter, filled, saved, form, ctx), true, false)).toBe(false);
  });

  it("shows the jump host by name in the table, and a changed authentication as its label", () => {
    const saved = draftFromConfig(config());
    const { form, filled } = applyDraft(sshPrefillAdapter, saved, { proxy_jump: "Jump box", auth: "AGENT" }, ctx);
    const changes = agentChanges(sshPrefillAdapter, filled, saved, form, ctx);
    expect(changes.find((c) => c.name === "proxy_jump")).toMatchObject({ before: "None", after: "Jump box" });
    expect(changes.find((c) => c.name === "auth")).toMatchObject({ before: "Key file", after: "ssh-agent" });
  });

  it("shows a control, bidi or format character as a visible code and says which field held one (UIA-E08)", () => {
    const { form, filled, hidden } = applyDraft(
      sshPrefillAdapter,
      emptySshDraft("ws-1"),
      { name: "prod\u202Egnp.exe\u200B", host: "plain.example.internal" },
      ctx,
    );
    expect(form.name).toBe("prod<U+202E>gnp.exe<U+200B>");
    expect(form.name).not.toMatch(/[\u202E\u200B]/);
    expect([...filled].sort()).toEqual(["host", "name"]);
    expect([...hidden]).toEqual(["name"]);
  });

  it("leaves the secret empty whatever secret-like keys the draft carries, and marks none of them filled", () => {
    const draft = { password: "hunter2", passphrase: "correct horse", secret: "s3cret", token: "t0ken", key_material: "-----BEGIN" };
    for (const form of [emptySshDraft("ws-1"), draftFromConfig(config())]) {
      const { form: after, filled } = applyDraft(sshPrefillAdapter, form, draft, ctx);
      expect(after.secret).toBe("");
      expect(filled.size).toBe(0);
      expect(JSON.stringify(after)).not.toMatch(/hunter2|correct horse|s3cret|t0ken|BEGIN/);
    }
  });

  it("registers no field whose name is one of the host's secret words (agent-ui §3.2)", () => {
    const secretWords = new Set(["passphrase", "password", "token", "secret"]);
    for (const field of SSH_FIELDS) {
      expect(
        field.name.split("_").some((word) => secretWords.has(word)),
        field.name,
      ).toBe(false);
      expect(field.name, field.name).not.toContain("key_material");
    }
  });

  it("compares the jump host by id, so a different configuration with the same name is a change", () => {
    const twin = config({ id: "cfg-twin", name: "Jump box", host: "other.example.internal", hasSecret: false });
    const both = { configs: [twin, jump] };
    const saved = { ...draftFromConfig(config()), proxyJumpId: "cfg-jump" };
    // The draft names "Jump box": the first match is the twin, which is a different item with the same name.
    const { form, filled } = applyDraft(sshPrefillAdapter, saved, { proxy_jump: "Jump box" }, both);
    expect(form.proxyJumpId).toBe("cfg-twin");
    const changes = agentChanges(sshPrefillAdapter, filled, saved, form, both);
    expect(changes).toHaveLength(1);
    expect(changes[0]).toMatchObject({ name: "proxy_jump", before: "Jump box", after: "Jump box", endpoint: true });
    expect(clearsStoredSecret(changes, true, false)).toBe(true);
    // Editing it back to the same item removes the marker, by id too.
    expect(stillAgentFilled(sshPrefillAdapter, filled, form, saved, both).size).toBe(0);
  });
});
