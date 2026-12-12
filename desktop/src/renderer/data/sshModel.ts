// The model behind the SSH configurations screen (FUG-287): the form's draft and its validation, what switching
// the authentication does to it, where a passphrase or password may go, how an imported host fills the form, and
// how the steps of a test and its failure become what the user sees. Nothing here touches React or the host; the
// rules repeat the host's (internal/sshconn/validate.go) so a mistake is shown before the round trip, and the
// host stays the authority.

import type { SshAuthVM, SshConfigVM, SshImportCandidateVM, SshSaveModeVM, SshScopeVM, SshStepName, SshStepVM, SshTestResultVM } from "./sshTypes";

export const SSH_DEFAULT_PORT = 22;
export const SSH_NAME_MAX_RUNES = 100;
export const SSH_HOST_MAX_BYTES = 253;
export const SSH_USER_MAX_BYTES = 128;
export const SSH_KEY_PATH_MAX_BYTES = 4096;

export const AUTH_LABEL: Readonly<Record<SshAuthVM, string>> = { key_file: "Key file", agent: "ssh-agent", password: "Password" };
export const SAVE_MODE_LABEL: Readonly<Record<SshSaveModeVM, string>> = { forever: "Forever", until_restart: "Until restart", never: "Never" };
export const SCOPE_LABEL: Readonly<Record<SshScopeVM, string>> = { global: "Global", workspace: "Workspace" };

/** The form as the user is editing it. `port` is text, so a half-typed number is not lost. `secret` is write-only and never comes from the host. */
export interface SshDraft {
  /** Empty while the configuration is new. */
  readonly id: string;
  readonly name: string;
  readonly host: string;
  readonly port: string;
  readonly user: string;
  readonly auth: SshAuthVM;
  readonly keyPath: string;
  readonly saveMode: SshSaveModeVM;
  readonly proxyJumpId: string;
  readonly scope: SshScopeVM;
  readonly workspaceId: string;
  readonly secret: string;
  /** The saved configuration has a secret on file. */
  readonly hasSecret: boolean;
  /** Remove the stored secret on the next save. */
  readonly clearSecret: boolean;
  /** The authentication and save mode the saved configuration has: going back to them lifts a removal this form marked. */
  readonly originAuth: SshAuthVM;
  readonly originSaveMode: SshSaveModeVM;
  /** Why the secret is marked for removal when the user did not ask for it: the notice the form shows. */
  readonly clearReason: ClearReason;
}

/** A change that would otherwise carry the stored secret over to something it was not given for. */
export type ClearReason = "" | "auth" | "mode";

export function emptySshDraft(workspaceId: string): SshDraft {
  return {
    id: "",
    name: "",
    host: "",
    port: String(SSH_DEFAULT_PORT),
    user: "",
    auth: "key_file",
    keyPath: "",
    saveMode: "forever",
    proxyJumpId: "",
    scope: "global",
    workspaceId,
    secret: "",
    hasSecret: false,
    clearSecret: false,
    clearReason: "",
    originAuth: "key_file",
    originSaveMode: "forever",
  };
}

/** The draft of a saved configuration. The secret field starts empty: the host never sends one back. */
export function draftFromConfig(c: SshConfigVM): SshDraft {
  return {
    id: c.id,
    name: c.name,
    host: c.host,
    port: String(c.port === 0 ? SSH_DEFAULT_PORT : c.port),
    user: c.user,
    auth: c.auth,
    keyPath: c.keyPath,
    saveMode: c.saveMode,
    proxyJumpId: c.proxyJumpId,
    scope: c.scope,
    workspaceId: c.workspaceId,
    secret: "",
    hasSecret: c.hasSecret,
    clearSecret: false,
    clearReason: "",
    originAuth: c.auth,
    originSaveMode: c.saveMode,
  };
}

/** Matches the first hop of a candidate's ProxyJump (`[user@]host[:port]`, or an alias) to a saved configuration that has no jump of its own (SSH-06). */
export function matchProxyJump(proxyJump: string, configs: readonly SshConfigVM[]): string {
  const hop = proxyJump.split(",")[0]?.trim() ?? "";
  if (hop === "") return "";
  const bare = hop.replace(/^[^@]*@/, "").replace(/:\d+$/, "");
  const usable = configs.filter((c) => c.proxyJumpId === "");
  return (usable.find((c) => c.name === hop) ?? usable.find((c) => c.name === bare) ?? usable.find((c) => c.host === bare))?.id ?? "";
}

/**
 * A new draft filled from an imported host (ssh.mdx §6). Nothing is saved: the user reviews it and saves. A host with
 * an identity file is a key file configuration; one without leaves authentication to ssh-agent.
 */
export function draftFromCandidate(candidate: SshImportCandidateVM, configs: readonly SshConfigVM[], workspaceId: string): SshDraft {
  const base = emptySshDraft(workspaceId);
  return {
    ...base,
    name: candidate.alias,
    host: candidate.host,
    port: String(candidate.port === 0 ? SSH_DEFAULT_PORT : candidate.port),
    user: candidate.user,
    auth: candidate.keyPath === "" ? "agent" : "key_file",
    keyPath: candidate.keyPath,
    proxyJumpId: matchProxyJump(candidate.proxyJump, configs),
  };
}

/** Back at the saved authentication and save mode the stored secret still fits, so a removal the form marked is lifted. */
function settled(draft: SshDraft): SshDraft {
  if (draft.clearReason === "" || draft.auth !== draft.originAuth || draft.saveMode !== draft.originSaveMode) return draft;
  return { ...draft, clearSecret: false, clearReason: "" };
}

/**
 * Switching the authentication drops what the new kind has no use for: the key path and any typed secret. A stored
 * secret was given for the old kind, so it is marked for removal: left alone, a key's passphrase would become the SSH
 * password (and the other way round). The user can type a new one, which replaces it.
 */
export function withAuth(draft: SshDraft, auth: SshAuthVM): SshDraft {
  if (auth === draft.auth) return draft;
  const stale = draft.hasSecret;
  return settled({
    ...draft,
    auth,
    keyPath: auth === "key_file" ? draft.keyPath : "",
    secret: "",
    clearSecret: stale ? true : draft.clearSecret,
    clearReason: stale ? "auth" : draft.clearReason,
  });
}

/** Where a passphrase or password may go for this draft. */
export type SecretField =
  /** ssh-agent: no secret at all. */
  | "none"
  /** Save mode Never: nothing is kept; the host asks at each connection. */
  | "asked_each_time"
  | "write";

export function secretFieldOf(draft: Pick<SshDraft, "auth" | "saveMode">): SecretField {
  if (draft.auth === "agent") return "none";
  return draft.saveMode === "never" ? "asked_each_time" : "write";
}

/** The label of the secret field: a key's passphrase or an account's password. */
export const secretLabel = (auth: SshAuthVM): string => (auth === "password" ? "Password" : "Passphrase (optional)");

/**
 * A different save mode keeps the secret somewhere else, and the host never gives a stored one back, so a stored secret
 * cannot move by itself: it is marked for removal until the user types it again. Never keeps nothing, and drops a typed one.
 */
export function withSaveMode(draft: SshDraft, saveMode: SshSaveModeVM): SshDraft {
  if (saveMode === draft.saveMode) return draft;
  const stale = draft.hasSecret;
  return settled({
    ...draft,
    saveMode,
    secret: saveMode === "never" ? "" : draft.secret,
    clearSecret: stale ? true : draft.clearSecret,
    clearReason: stale && draft.clearReason !== "auth" ? "mode" : draft.clearReason,
  });
}

/** What the form says about a secret that will be removed on save, or null when there is nothing to say. */
export function secretNotice(draft: Pick<SshDraft, "clearSecret" | "clearReason" | "secret" | "saveMode" | "auth">): string | null {
  if (!draft.clearSecret || draft.clearReason === "") return null;
  if (draft.clearReason === "mode" && secretFieldOf(draft) === "write") return "Type the secret again, or it is removed when you save.";
  return "The stored secret is removed when you save.";
}

export interface SshDraftErrors {
  readonly name?: string;
  readonly host?: string;
  readonly port?: string;
  readonly user?: string;
  readonly keyPath?: string;
  readonly scope?: string;
}

const runeCount = (text: string): number => Array.from(text).length;
const byteCount = (text: string): number => new TextEncoder().encode(text).byteLength;
/** Control (Cc) and format (Cf) characters, which the host refuses in a key path (hasControlOrFormat). */
const HAS_CONTROL_OR_FORMAT = /[\p{Cc}\p{Cf}]/u;
const HOST_CHARS = /^[A-Za-z0-9._:-]+$/;
/** What Go's unicode.IsPrint accepts: letters, marks, numbers, punctuation, symbols, and the ASCII space. */
const PRINTABLE = /^[\p{L}\p{M}\p{N}\p{P}\p{S} ]$/u;

export function nameError(name: string): string | undefined {
  if (name === "") return "Enter a name.";
  if (runeCount(name) > SSH_NAME_MAX_RUNES) return `Use at most ${SSH_NAME_MAX_RUNES} characters.`;
  if (!Array.from(name).every((c) => PRINTABLE.test(c))) return "Use printable characters only.";
  if (name !== name.trim()) return "Remove the space at the start or end.";
  return undefined;
}

/** True when the text is an IPv6 address: the host allows a colon in a name for that and nothing else. */
function isIPv6(text: string): boolean {
  try {
    // The URL parser accepts a bracketed host only when it is a well-formed IPv6 address.
    return new URL(`http://[${text}]/`).hostname !== "";
  } catch {
    return false;
  }
}

export function hostError(host: string): string | undefined {
  if (host === "") return "Enter a host name or address.";
  if (byteCount(host) > SSH_HOST_MAX_BYTES) return `Use at most ${SSH_HOST_MAX_BYTES} characters.`;
  if (host.startsWith("-")) return "A host cannot start with a dash.";
  if (!HOST_CHARS.test(host)) return "Use letters, digits and . - _ : only.";
  if (host.includes(":") && !isIPv6(host)) return "A colon is only for an IPv6 address. Put the port in the Port field.";
  return undefined;
}

export function userError(user: string): string | undefined {
  if (user === "") return "Enter a user name.";
  if (byteCount(user) > SSH_USER_MAX_BYTES) return `Use at most ${SSH_USER_MAX_BYTES} bytes.`;
  if (user.startsWith("-")) return "A user cannot start with a dash.";
  if (/\s/u.test(user) || !Array.from(user).every((c) => PRINTABLE.test(c))) return "A user cannot contain spaces or control characters.";
  return undefined;
}

/** The port as a number, or null when the text is not a whole number from 1 to 65535. */
export function parsePort(text: string): number | null {
  if (!/^\d{1,5}$/.test(text.trim())) return null;
  const n = Number(text.trim());
  return n >= 1 && n <= 65535 ? n : null;
}

/** The host runs on this machine, so a Windows drive path only counts on Windows. */
const onWindows = (): boolean => typeof navigator !== "undefined" && /^Win/i.test(navigator.platform);

export function keyPathError(path: string, windows: boolean = onWindows()): string | undefined {
  if (path === "") return "Choose a private key file.";
  if (byteCount(path) > SSH_KEY_PATH_MAX_BYTES) return "The path is too long.";
  if (HAS_CONTROL_OR_FORMAT.test(path)) return "The path contains control or format characters.";
  const absolute = path.startsWith("~/") || path.startsWith("/") || (windows && /^[A-Za-z]:[\\/]/.test(path));
  if (!absolute) return "Use an absolute path, or one that starts with ~/.";
  return undefined;
}

export function validateSshDraft(draft: SshDraft): SshDraftErrors {
  const errors: { -readonly [K in keyof SshDraftErrors]: SshDraftErrors[K] } = {};
  const name = nameError(draft.name);
  if (name) errors.name = name;
  const host = hostError(draft.host);
  if (host) errors.host = host;
  if (parsePort(draft.port) === null) errors.port = "Use a port from 1 to 65535.";
  const user = userError(draft.user);
  if (user) errors.user = user;
  if (draft.auth === "key_file") {
    const key = keyPathError(draft.keyPath);
    if (key) errors.keyPath = key;
  }
  if (draft.scope === "workspace" && draft.workspaceId === "") errors.scope = "Open a workspace to save a workspace configuration.";
  return errors;
}

export const hasErrors = (errors: SshDraftErrors): boolean => Object.keys(errors).length > 0;

/** True when the draft differs from the saved configuration in anything but the secret field. */
export function isDirty(draft: SshDraft, saved: SshConfigVM | undefined): boolean {
  if (!saved) return true;
  const base = draftFromConfig(saved);
  return (
    draft.secret !== "" ||
    draft.clearSecret ||
    draft.name !== base.name ||
    draft.host !== base.host ||
    draft.port !== base.port ||
    draft.user !== base.user ||
    draft.auth !== base.auth ||
    draft.keyPath !== base.keyPath ||
    draft.saveMode !== base.saveMode ||
    draft.proxyJumpId !== base.proxyJumpId
  );
}

/** The jump choices for a draft: every other configuration that has no jump of its own, since only one level is allowed (SSH-06). */
export function jumpChoices(configs: readonly SshConfigVM[], selfId: string): readonly SshConfigVM[] {
  return configs.filter((c) => c.id !== selfId && c.proxyJumpId === "");
}

/** The secret to send on save: only a mode that stores it and an auth that takes it; otherwise none. */
export function secretToSend(draft: SshDraft): string {
  return secretFieldOf(draft) === "write" ? draft.secret : "";
}

/** A short line naming a configuration in lists: `user@host:port`. */
export function endpointOf(c: Pick<SshConfigVM, "user" | "host" | "port">): string {
  const port = c.port === 0 || c.port === SSH_DEFAULT_PORT ? "" : `:${c.port}`;
  return `${c.user === "" ? "" : `${c.user}@`}${c.host}${port}`;
}

// ---- the test ----

/** A step is told apart by its hop too: a jump host has its own host key and authentication steps. */
export const stepKey = (s: Pick<SshStepVM, "step" | "hop">): string => `${s.hop}:${s.step}`;

/** The steps so far, in the order they first appeared, each at its latest status. */
export function applyStep(steps: readonly SshStepVM[], next: SshStepVM): readonly SshStepVM[] {
  const key = stepKey(next);
  const at = steps.findIndex((s) => stepKey(s) === key);
  if (at < 0) return [...steps, next];
  return steps.map((s, i) => (i === at ? next : s));
}

/** The steps the checklist shows once a result is in: the failed step is in it even when the stream dropped its event. */
export function settleSteps(steps: readonly SshStepVM[], result: SshTestResultVM): readonly SshStepVM[] {
  return result.failed ? applyStep(steps, result.failed) : steps;
}

export type TestOutcome =
  | { readonly kind: "passed"; readonly warnings: readonly string[] }
  | { readonly kind: "host_key_unknown"; readonly hop: SshStepVM["hop"]; readonly fingerprint: string }
  | { readonly kind: "host_key_changed"; readonly hop: SshStepVM["hop"]; readonly fingerprint: string; readonly known: readonly string[] }
  | { readonly kind: "host_key_revoked"; readonly hop: SshStepVM["hop"]; readonly fingerprint: string }
  | { readonly kind: "secret_required"; readonly secret: "passphrase" | "password"; readonly hop: SshStepVM["hop"] }
  | { readonly kind: "failed"; readonly step: SshStepName; readonly hop: SshStepVM["hop"]; readonly code: string };

/** What a finished test asks of the user. A host key problem outranks everything: it is never answered by retrying. */
export function outcomeOf(result: SshTestResultVM): TestOutcome {
  const f = result.failed;
  if (result.ok || !f) return { kind: "passed", warnings: result.warnings };
  switch (f.errorCode) {
    case "ssh.host_key_unknown":
      return { kind: "host_key_unknown", hop: f.hop, fingerprint: f.fingerprint };
    case "ssh.host_key_changed":
      return { kind: "host_key_changed", hop: f.hop, fingerprint: f.fingerprint, known: f.knownFingerprints };
    case "ssh.host_key_revoked":
      return { kind: "host_key_revoked", hop: f.hop, fingerprint: f.fingerprint };
    case "ssh.passphrase_required":
      return { kind: "secret_required", secret: "passphrase", hop: f.hop };
    case "ssh.password_required":
      return { kind: "secret_required", secret: "password", hop: f.hop };
    default:
      return { kind: "failed", step: f.step, hop: f.hop, code: f.errorCode };
  }
}

/** Whether a trust button may be offered: a revoked key never is (ssh.mdx §5), and a key with no fingerprint cannot be named. */
export function canTrust(outcome: TestOutcome): boolean {
  return (outcome.kind === "host_key_unknown" || outcome.kind === "host_key_changed") && outcome.fingerprint !== "";
}

/** One secret the screen asks for before the next attempt. */
export interface SecretRequest {
  /** The configuration the host takes the secret for: it consumes it by the id of the hop's configuration. */
  readonly configId: string;
  readonly hop: SshStepVM["hop"];
  readonly kind: "passphrase" | "password";
  /** The one the host reported missing must be filled in; the other hop's may be empty (a key without a passphrase). */
  readonly required: boolean;
  /** "Jump host passphrase", "Password": what the field is called. */
  readonly label: string;
}

const secretKindOf = (c: Pick<SshConfigVM, "auth">): "passphrase" | "password" => (c.auth === "password" ? "password" : "passphrase");
const takesAskedSecret = (c: Pick<SshConfigVM, "auth" | "saveMode">): boolean => c.auth !== "agent" && c.saveMode === "never";

/** The configuration of the hop a step ran against: the jump configuration for the jump hop, else the tested one. */
export function hopConfig(config: SshConfigVM, hop: SshStepVM["hop"], configs: readonly SshConfigVM[]): SshConfigVM | undefined {
  return hop === "jump" ? configs.find((c) => c.id === config.proxyJumpId) : config;
}

/** The configuration a host key is trusted for: the jump hop's key belongs to the jump configuration. */
export function trustTargetId(config: SshConfigVM, hop: SshStepVM["hop"]): string {
  return hop === "jump" && config.proxyJumpId !== "" ? config.proxyJumpId : config.id;
}

/**
 * The secrets to ask for before the next attempt, or null when the screen cannot ask for them. A save mode Never secret
 * is consumed by the first attempt that uses it, even one that fails before authentication (for example on an unknown
 * host key), so it is asked again for every attempt that reports it missing; no earlier answer is remembered.
 *
 * The host takes it by the id of the failing hop's configuration, so that hop's save mode decides, not the target's. When
 * the other configuration of a jump chain also asks each time, both are collected at once: asking for one would only
 * fail on the other, and the first would be consumed by then.
 */
export function secretRequests(outcome: TestOutcome, config: SshConfigVM, configs: readonly SshConfigVM[]): readonly SecretRequest[] | null {
  if (outcome.kind !== "secret_required") return null;
  const failing = hopConfig(config, outcome.hop, configs);
  if (failing?.saveMode !== "never") return null;
  const jump = config.proxyJumpId === "" ? undefined : configs.find((c) => c.id === config.proxyJumpId);
  const chain: readonly { readonly c: SshConfigVM; readonly hop: SshStepVM["hop"] }[] = [
    { c: config, hop: "target" },
    ...(jump ? [{ c: jump, hop: "jump" as const }] : []),
  ];
  const ordered = [...chain.filter((e) => e.hop === outcome.hop), ...chain.filter((e) => e.hop !== outcome.hop)];
  return ordered
    .filter((e) => e.hop === outcome.hop || takesAskedSecret(e.c))
    .map((e) => {
      const kind = e.hop === outcome.hop ? outcome.secret : secretKindOf(e.c);
      const noun = kind === "password" ? "password" : "passphrase";
      return {
        configId: e.c.id,
        hop: e.hop,
        kind,
        // The reported hop is missing its secret. The other one is too, unless its key may have no passphrase: a password cannot be empty.
        required: e.hop === outcome.hop || e.c.auth === "password",
        label: e.hop === "jump" ? `Jump host ${noun}` : noun === "password" ? "Password" : "Key passphrase",
      };
    });
}

/** Whether the screen should ask for the passphrase or password before the next attempt. */
export const needsProvidedSecret = (outcome: TestOutcome, config: SshConfigVM, configs: readonly SshConfigVM[]): boolean =>
  secretRequests(outcome, config, configs) !== null;

export const FAILURE_TEXT: Readonly<Record<string, string>> = {
  "ssh.host_key_unknown": "The server's host key is not known yet.",
  "ssh.host_key_changed": "The server's host key changed.",
  "ssh.host_key_revoked": "The server's host key was revoked.",
  "ssh.key_file_not_found": "The key file was not found. Check the path.",
  "ssh.key_file_invalid": "The key file is not a regular key file under 64 KiB, or it could not be parsed.",
  "ssh.passphrase_required": "The key needs a passphrase.",
  "ssh.password_required": "This account needs a password.",
  "ssh.auth_failed": "The server did not accept the credentials.",
  "ssh.connect_failed": "Could not connect.",
  "ssh.forward_limit": "Too many forwards are open on this configuration.",
  "ssh.not_found": "This configuration no longer exists.",
  "ssh.import_invalid": "Fugue could not read ~/.ssh/config.",
  canceled: "The test was canceled.",
  deadline_exceeded: "The step timed out.",
  "vault.locked": "The vault is locked.",
};

/** The reason for a failed step, from its stable code only. */
export function failureText(code: string): string {
  return FAILURE_TEXT[code] ?? "The step failed.";
}

/** Whether the code has a sentence of its own: only a code that does not is worth showing raw. */
export const isKnownFailureCode = (code: string): boolean => code in FAILURE_TEXT;

export const WARNING_TEXT: Readonly<Record<string, string>> = {
  key_file_mode_wider_than_0600: "The key file can be read by other users. Restrict it with chmod 600.",
  host_key_algorithm_sha1_only: "The server only offers a SHA-1 host key (ssh-rsa), which is weak.",
};

export const warningText = (code: string): string | undefined => WARNING_TEXT[code];

/** The hop's label in a step row. */
export const hopLabel = (hop: SshStepVM["hop"]): string => (hop === "jump" ? "Jump host" : "Target");

export const STEP_LABEL: Readonly<Record<SshStepName, string>> = {
  dns: "Resolve the host name",
  tcp: "Open the connection",
  handshake: "SSH handshake",
  host_key: "Check the host key",
  auth: "Authenticate",
  jump: "Open a channel through the jump host",
  channel: "Open a session channel",
};

/** One row of the checklist that has not started yet. */
export interface ExpectedStep {
  readonly step: SshStepName;
  readonly hop: SshStepVM["hop"];
}

/**
 * The steps a test goes through, in order (internal/sshconn/connect.go). Without a jump the target has the six of one
 * hop. With one the jump host goes first, and the target is reached through a channel on it, so the target has no name
 * lookup or connection step of its own.
 */
export function expectedSteps(hasJump: boolean): readonly ExpectedStep[] {
  if (!hasJump) return (["dns", "tcp", "handshake", "host_key", "auth", "channel"] as const).map((step) => ({ step, hop: "target" }));
  return [
    ...(["dns", "tcp", "handshake", "host_key", "auth"] as const).map((step): ExpectedStep => ({ step, hop: "jump" })),
    ...(["jump", "handshake", "host_key", "auth", "channel"] as const).map((step): ExpectedStep => ({ step, hop: "target" })),
  ];
}

/** A run of a fingerprint, and whether it differs from the fingerprint it is compared with. */
export interface DiffRun {
  /** Where the run starts, in code points: its identity. */
  readonly at: number;
  readonly text: string;
  readonly differs: boolean;
}

/**
 * `value` in runs, marking the characters that differ from `other` at the same position (and any beyond its length). Two
 * SHA256 fingerprints have the same length, so a position by position comparison is what the eye does. Run it on text
 * that is already safe to show: it splits by code point and never changes a character.
 */
export function diffRuns(value: string, other: string): readonly DiffRun[] {
  const a = Array.from(value);
  const b = Array.from(other);
  const runs: { at: number; text: string; differs: boolean }[] = [];
  a.forEach((ch, i) => {
    const differs = ch !== b[i];
    const last = runs[runs.length - 1];
    if (last && last.differs === differs) last.text += ch;
    else runs.push({ at: i, text: ch, differs });
  });
  return runs;
}
