// The SSH configuration form's prefill adapter (agent-ui §3.3, UIA-14, FUG-303). It maps the host's `ssh.config`
// fields onto the form's draft. The password and the passphrase are not here: the form leaves them empty and the
// user types them (UIA-05). Endpoint fields (host, port, user, auth, key path, jump host) are the ones that decide
// where a stored secret would be sent.

import { type AgentChange, agentChanges, applyDraft, clearsStoredSecret, type PrefillAdapter, type PrefillField } from "../../agentui";
import {
  AUTH_LABEL,
  draftFromConfig,
  jumpChoices,
  parsePort,
  type SshAuthVM,
  type SshConfigVM,
  type SshDraft,
  type SshSaveModeVM,
  withAuth,
  withSaveMode,
} from "../../data";

/** What the adapter needs besides the form: the saved configurations a jump host is named from. */
export interface SshPrefillContext {
  readonly configs: readonly SshConfigVM[];
}

type Field = PrefillField<SshDraft, SshPrefillContext>;

const AUTH_WIRE: Readonly<Record<string, SshAuthVM>> = { KEY_FILE: "key_file", AGENT: "agent", PASSWORD: "password" };
/** The agent may only choose a mode that keeps the secret less (UIA-16): never forever. */
const SAVE_MODE_WIRE: Readonly<Record<string, SshSaveModeVM>> = { NEVER: "never", UNTIL_RESTART: "until_restart" };
const SAVE_MODE_TEXT: Readonly<Record<SshSaveModeVM, string>> = { never: "Never", until_restart: "Until restart", forever: "Forever" };

const text = (name: string, label: string, key: "name" | "host" | "user", endpoint: boolean): Field => ({
  name,
  label,
  endpoint,
  read: (form) => form[key],
  write: (form, value) => ({ ...form, [key]: value }),
});

export const SSH_FIELDS: readonly Field[] = [
  text("name", "Name", "name", false),
  text("host", "Host", "host", true),
  {
    name: "port",
    label: "Port",
    endpoint: true,
    read: (form) => form.port,
    write: (form, value) => (parsePort(value) === null ? null : { ...form, port: value.trim() }),
  },
  text("user", "User", "user", true),
  {
    name: "auth",
    label: "Authentication",
    endpoint: true,
    read: (form) => AUTH_LABEL[form.auth],
    // withAuth also marks a stored secret for removal, as when the user switches the authentication by hand.
    write: (form, value) => {
      const auth = AUTH_WIRE[value];
      return auth === undefined ? null : withAuth(form, auth);
    },
  },
  {
    name: "key_path",
    label: "Private key file",
    endpoint: true,
    read: (form) => form.keyPath,
    write: (form, value) => (form.auth === "key_file" ? { ...form, keyPath: value } : null),
  },
  {
    name: "save_mode",
    label: "Remember the secret",
    read: (form) => SAVE_MODE_TEXT[form.saveMode],
    write: (form, value) => {
      const mode = SAVE_MODE_WIRE[value];
      return mode === undefined ? null : withSaveMode(form, mode);
    },
  },
  {
    name: "proxy_jump",
    label: "ProxyJump",
    endpoint: true,
    // Two configurations can share a name: the jump host is the same only when it is the same item.
    identity: (form) => form.proxyJumpId,
    read: (form, ctx) => (form.proxyJumpId === "" ? "None" : (ctx.configs.find((c) => c.id === form.proxyJumpId)?.name ?? "Unavailable configuration")),
    // The host sends the jump configuration's name; only a saved one that may be a jump (one level, SSH-06) fits.
    write: (form, value, ctx) => {
      const jump = jumpChoices(ctx.configs, form.id).find((c) => c.name === value);
      return jump ? { ...form, proxyJumpId: jump.id } : null;
    },
  },
  {
    name: "scope",
    label: "Scope",
    // A saved configuration's scope cannot change, and the agent may only choose the workspace (UIA-16).
    read: (form) => (form.scope === "workspace" ? "Workspace" : "Global"),
    write: (form, value) => (value === "Workspace" && form.id === "" && form.workspaceId !== "" ? { ...form, scope: "workspace" } : null),
  },
];

export const sshPrefillAdapter: PrefillAdapter<SshDraft, SshPrefillContext> = { screen: "ssh.config", fields: SSH_FIELDS };

/** What a draft would change in a saved configuration, for the question asked before it is applied (UIA-15). Nothing is applied. */
export function previewSshDraft(
  saved: SshConfigVM,
  draft: Readonly<Record<string, string>>,
  configs: readonly SshConfigVM[],
): { readonly changes: readonly AgentChange[]; readonly clearsSecret: boolean } {
  const context = { configs };
  const base = draftFromConfig(saved);
  const { form, filled } = applyDraft(sshPrefillAdapter, base, draft, context);
  const changes = agentChanges(sshPrefillAdapter, filled, base, form, context);
  return { changes, clearsSecret: clearsStoredSecret(changes, saved.hasSecret, false) };
}
