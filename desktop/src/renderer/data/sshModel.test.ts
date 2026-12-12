import { describe, expect, it } from "vitest";
import {
  applyStep,
  canTrust,
  draftFromCandidate,
  draftFromConfig,
  emptySshDraft,
  endpointOf,
  hasErrors,
  isDirty,
  jumpChoices,
  matchProxyJump,
  needsProvidedSecret,
  outcomeOf,
  parsePort,
  secretFieldOf,
  secretToSend,
  settleSteps,
  validateSshDraft,
  withAuth,
  withSaveMode,
} from "./sshModel";
import type { SshConfigVM, SshStepVM, SshTestResultVM } from "./sshTypes";

const config = (patch: Partial<SshConfigVM> = {}): SshConfigVM => ({
  id: "cfg-1",
  name: "Bastion",
  host: "bastion.example.internal",
  port: 22,
  user: "deploy",
  auth: "key_file",
  keyPath: "~/.ssh/id_ed25519",
  saveMode: "forever",
  proxyJumpId: "",
  trustedHostKeys: [],
  scope: "global",
  workspaceId: "",
  hasSecret: false,
  updatedAtMs: 0,
  ...patch,
});

const step = (patch: Partial<SshStepVM>): SshStepVM => ({
  step: "dns",
  hop: "target",
  status: "running",
  errorCode: "",
  fingerprint: "",
  knownFingerprints: [],
  ...patch,
});
const failed = (patch: Partial<SshStepVM>): SshTestResultVM => ({ ok: false, failed: step({ status: "failed", ...patch }), warnings: [] });

const valid = () => ({ ...emptySshDraft("ws-1"), name: "Bastion", host: "bastion.example.internal", user: "deploy", keyPath: "~/.ssh/id_ed25519" });

describe("validation (FUG-287, mirrors internal/sshconn/validate.go)", () => {
  it("accepts a filled key file draft", () => {
    expect(hasErrors(validateSshDraft(valid()))).toBe(false);
  });

  it("asks for the required fields on an empty draft", () => {
    const errors = validateSshDraft(emptySshDraft(""));
    expect(Object.keys(errors).sort()).toEqual(["host", "keyPath", "name", "user"]);
  });

  it.each(["has space", "-oProxyCommand=x", "a;b", "bad\nhost", "", "h\u0000"])("refuses the host %j", (host) => {
    expect(validateSshDraft({ ...valid(), host }).host).toBeDefined();
  });

  it("accepts IPv6 and dotted names", () => {
    expect(validateSshDraft({ ...valid(), host: "2001:db8::1" }).host).toBeUndefined();
    expect(validateSshDraft({ ...valid(), host: "db-1.example.internal" }).host).toBeUndefined();
  });

  it.each(["0", "65536", "-1", "22.5", "abc", "", "123456"])("refuses the port %j", (port) => {
    expect(validateSshDraft({ ...valid(), port }).port).toBeDefined();
    expect(parsePort(port)).toBeNull();
  });

  it("parses the port bounds", () => {
    expect(parsePort("1")).toBe(1);
    expect(parsePort(" 65535 ")).toBe(65535);
  });

  it("refuses a name over 100 characters, counted as characters, and one with edge spaces", () => {
    expect(validateSshDraft({ ...valid(), name: "é".repeat(100) }).name).toBeUndefined();
    expect(validateSshDraft({ ...valid(), name: "é".repeat(101) }).name).toBeDefined();
    expect(validateSshDraft({ ...valid(), name: " x" }).name).toBeDefined();
    expect(validateSshDraft({ ...valid(), name: "a\tb" }).name).toBeDefined();
  });

  it("refuses a user that starts with a dash or holds a space", () => {
    expect(validateSshDraft({ ...valid(), user: "-x" }).user).toBeDefined();
    expect(validateSshDraft({ ...valid(), user: "a b" }).user).toBeDefined();
  });

  it("wants an absolute key path or one under ~/, only for a key file", () => {
    expect(validateSshDraft({ ...valid(), keyPath: "id_rsa" }).keyPath).toBeDefined();
    expect(validateSshDraft({ ...valid(), keyPath: "/home/u/.ssh/id" }).keyPath).toBeUndefined();
    expect(validateSshDraft({ ...valid(), auth: "agent", keyPath: "" }).keyPath).toBeUndefined();
    expect(validateSshDraft({ ...valid(), auth: "password", keyPath: "" }).keyPath).toBeUndefined();
  });

  it("needs a workspace for a workspace scope", () => {
    expect(validateSshDraft({ ...valid(), scope: "workspace", workspaceId: "" }).scope).toBeDefined();
    expect(validateSshDraft({ ...valid(), scope: "workspace", workspaceId: "ws-1" }).scope).toBeUndefined();
  });
});

describe("authentication switching", () => {
  it("drops the key path and a typed secret when leaving key file", () => {
    const next = withAuth({ ...valid(), secret: "hunter2" }, "agent");
    expect(next.auth).toBe("agent");
    expect(next.keyPath).toBe("");
    expect(next.secret).toBe("");
  });

  it("keeps the key path while the auth stays a key file", () => {
    expect(withAuth(valid(), "key_file")).toEqual(valid());
  });

  it("takes no secret at all for ssh-agent", () => {
    expect(secretFieldOf({ auth: "agent", saveMode: "forever" })).toBe("none");
    expect(secretToSend({ ...valid(), auth: "agent", secret: "x" })).toBe("");
  });

  it("asks each time for save mode Never, and sends no secret", () => {
    expect(secretFieldOf({ auth: "password", saveMode: "never" })).toBe("asked_each_time");
    expect(secretToSend({ ...valid(), auth: "password", saveMode: "never", secret: "x" })).toBe("");
  });

  it("sends a typed secret for a mode that keeps it", () => {
    expect(secretToSend({ ...valid(), auth: "password", saveMode: "forever", secret: "pw" })).toBe("pw");
    expect(secretToSend({ ...valid(), auth: "key_file", saveMode: "until_restart", secret: "pp" })).toBe("pp");
  });
});

describe("save modes", () => {
  it("drops a typed secret when the mode becomes Never", () => {
    expect(withSaveMode({ ...valid(), secret: "pw" }, "never").secret).toBe("");
  });

  it("keeps it for the other modes", () => {
    expect(withSaveMode({ ...valid(), secret: "pw" }, "until_restart").secret).toBe("pw");
  });
});

describe("drafts", () => {
  it("never carries a secret from a saved configuration", () => {
    expect(draftFromConfig(config({ hasSecret: true })).secret).toBe("");
    expect(draftFromConfig(config({ hasSecret: true })).hasSecret).toBe(true);
  });

  it("is dirty for a new draft, a changed field or a typed secret, and clean otherwise", () => {
    const saved = config();
    expect(isDirty(draftFromConfig(saved), undefined)).toBe(true);
    expect(isDirty(draftFromConfig(saved), saved)).toBe(false);
    expect(isDirty({ ...draftFromConfig(saved), host: "other" }, saved)).toBe(true);
    expect(isDirty({ ...draftFromConfig(saved), secret: "x" }, saved)).toBe(true);
    expect(isDirty({ ...draftFromConfig(saved), clearSecret: true }, saved)).toBe(true);
  });

  it("offers as jumps only other configurations that have no jump themselves (SSH-06)", () => {
    const all = [config({ id: "a" }), config({ id: "b", proxyJumpId: "a" }), config({ id: "c" })];
    expect(jumpChoices(all, "c").map((c) => c.id)).toEqual(["a"]);
  });

  it("names an endpoint, leaving the default port out", () => {
    expect(endpointOf(config())).toBe("deploy@bastion.example.internal");
    expect(endpointOf(config({ port: 2222 }))).toBe("deploy@bastion.example.internal:2222");
  });
});

describe("import fills a draft, saving nothing", () => {
  const candidate = { alias: "prod-db", host: "10.0.0.5", port: 2200, user: "ops", keyPath: "~/.ssh/prod", proxyJump: "ops@bastion:22" };

  it("fills the fields and makes it a key file configuration", () => {
    const draft = draftFromCandidate(candidate, [], "ws-1");
    expect(draft).toMatchObject({ id: "", name: "prod-db", host: "10.0.0.5", port: "2200", user: "ops", auth: "key_file", keyPath: "~/.ssh/prod" });
  });

  it("leaves authentication to ssh-agent when the host has no identity file", () => {
    expect(draftFromCandidate({ ...candidate, keyPath: "" }, [], "").auth).toBe("agent");
  });

  it("matches the jump to a saved configuration by name or host, but never to one with its own jump", () => {
    const configs = [config({ id: "j1", name: "bastion" }), config({ id: "j2", name: "other", host: "gw.example", proxyJumpId: "j1" })];
    expect(matchProxyJump("ops@bastion:22", configs)).toBe("j1");
    expect(matchProxyJump("gw.example", configs)).toBe("");
    expect(matchProxyJump("", configs)).toBe("");
    expect(matchProxyJump("nobody", configs)).toBe("");
  });

  it("takes only the first hop of a jump chain", () => {
    expect(matchProxyJump("bastion,second", [config({ id: "j1", name: "bastion" })])).toBe("j1");
  });
});

describe("the step checklist", () => {
  it("keeps the order steps first appeared in and updates one in place", () => {
    let steps: readonly SshStepVM[] = [];
    steps = applyStep(steps, step({ step: "dns" }));
    steps = applyStep(steps, step({ step: "tcp" }));
    steps = applyStep(steps, step({ step: "dns", status: "ok" }));
    expect(steps.map((s) => `${s.step}:${s.status}`)).toEqual(["dns:ok", "tcp:running"]);
  });

  it("tells a jump host's step from the target's", () => {
    let steps: readonly SshStepVM[] = [];
    steps = applyStep(steps, step({ step: "host_key", hop: "jump", status: "ok" }));
    steps = applyStep(steps, step({ step: "host_key", hop: "target", status: "running" }));
    expect(steps).toHaveLength(2);
  });

  it("puts the failed step of the result in the list even when its event was lost", () => {
    const result = failed({ step: "auth", errorCode: "ssh.auth_failed" });
    expect(settleSteps([step({ step: "dns", status: "ok" })], result).map((s) => s.step)).toEqual(["dns", "auth"]);
  });
});

describe("what a finished test asks (ssh.mdx §5)", () => {
  it("passes with its warnings", () => {
    expect(outcomeOf({ ok: true, failed: null, warnings: ["key_file_mode_wider_than_0600"] })).toEqual({
      kind: "passed",
      warnings: ["key_file_mode_wider_than_0600"],
    });
  });

  it("offers Trust for an unknown host key, with the fingerprint", () => {
    const o = outcomeOf(failed({ step: "host_key", errorCode: "ssh.host_key_unknown", fingerprint: "SHA256:new" }));
    expect(o).toEqual({ kind: "host_key_unknown", hop: "target", fingerprint: "SHA256:new" });
    expect(canTrust(o)).toBe(true);
  });

  it("carries the old and new fingerprints of a changed key, and offers Trust new key", () => {
    const o = outcomeOf(failed({ step: "host_key", errorCode: "ssh.host_key_changed", fingerprint: "SHA256:new", knownFingerprints: ["SHA256:old"] }));
    expect(o).toEqual({ kind: "host_key_changed", hop: "target", fingerprint: "SHA256:new", known: ["SHA256:old"] });
    expect(canTrust(o)).toBe(true);
  });

  it("never offers Trust for a revoked key", () => {
    const o = outcomeOf(failed({ step: "host_key", errorCode: "ssh.host_key_revoked", fingerprint: "SHA256:bad" }));
    expect(o.kind).toBe("host_key_revoked");
    expect(canTrust(o)).toBe(false);
  });

  it("offers no Trust for a key the host reported without a fingerprint", () => {
    expect(canTrust(outcomeOf(failed({ errorCode: "ssh.host_key_unknown", fingerprint: "" })))).toBe(false);
  });

  it("reports which hop a host key problem is on", () => {
    expect(outcomeOf(failed({ errorCode: "ssh.host_key_unknown", fingerprint: "SHA256:j", hop: "jump" }))).toMatchObject({ hop: "jump" });
  });

  it("asks for the passphrase or the password", () => {
    expect(outcomeOf(failed({ step: "auth", errorCode: "ssh.passphrase_required" }))).toMatchObject({ kind: "secret_required", secret: "passphrase" });
    expect(outcomeOf(failed({ step: "auth", errorCode: "ssh.password_required" }))).toMatchObject({ kind: "secret_required", secret: "password" });
  });

  it("prompts for a secret only for save mode Never: the host consumes it on each attempt, so it is asked again", () => {
    const o = outcomeOf(failed({ step: "auth", errorCode: "ssh.passphrase_required" }));
    expect(needsProvidedSecret(o, "never")).toBe(true);
    expect(needsProvidedSecret(o, "forever")).toBe(false);
    expect(needsProvidedSecret(o, "until_restart")).toBe(false);
    // The same outcome after a second attempt asks again: nothing is remembered between attempts.
    expect(needsProvidedSecret(outcomeOf(failed({ step: "auth", errorCode: "ssh.passphrase_required" })), "never")).toBe(true);
  });

  it("keeps any other failure as a step and a code", () => {
    expect(outcomeOf(failed({ step: "tcp", errorCode: "ssh.connect_failed" }))).toEqual({
      kind: "failed",
      step: "tcp",
      hop: "target",
      code: "ssh.connect_failed",
    });
  });
});
