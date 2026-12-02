// Pure rules of the vault screens: validation, the words of each failure, and
// the grouping of the secret list. No plaintext is kept or formatted here.

import type { StoredSecretVM, VaultFailure, VaultPhase } from "../../data";

export const MIN_PASSPHRASE_LENGTH = 8;
/** interaction §9: the largest secret value is 64 KiB. */
export const MAX_SECRET_VALUE_BYTES = 64 * 1024;

export const LOCKED_BANNER = "Vault is locked — unlock to add, update, or delete secrets";
export const NOT_CONFIGURED_BANNER = "Vault is not set up — create it to add, update, or delete secrets";
export const UNKNOWN_BANNER = "Vault status is unavailable — secrets cannot be changed until it is known";

/** Secret mutations are allowed only when the host said `unlocked`; every other phase fails closed. */
export function canMutateSecrets(phase: VaultPhase): boolean {
  return phase === "unlocked";
}

export function gateBanner(phase: VaultPhase): string | null {
  if (phase === "locked") return LOCKED_BANNER;
  if (phase === "not_configured") return NOT_CONFIGURED_BANNER;
  if (phase === "unknown") return UNKNOWN_BANNER;
  return null;
}

export function setupError(passphrase: string, confirm: string): string | null {
  if (passphrase.length < MIN_PASSPHRASE_LENGTH) return `Use at least ${MIN_PASSPHRASE_LENGTH} characters.`;
  if (passphrase !== confirm) return "The passphrases do not match.";
  return null;
}

export function vaultFailureMessage(failure: VaultFailure): string {
  switch (failure.kind) {
    case "invalid_passphrase":
      return "Invalid passphrase or recovery key.";
    case "rate_limited":
      return failure.retryAfterSeconds > 0
        ? `Too many attempts. Wait ${failure.retryAfterSeconds}s before retrying.`
        : "Too many attempts. Wait before retrying.";
    case "not_configured":
      return "Vault is not configured yet.";
    case "already_configured":
      return "Vault is already configured.";
    case "locked":
      return "Vault is locked. Unlock it and try again.";
    case "unavailable":
      return "The host is not reachable. Try again.";
    case "busy":
      return "A request is already running.";
    case "failed":
      return "The host refused the request.";
  }
}

export function secretNameError(name: string): string | null {
  return name.trim() === "" ? "Enter a name." : null;
}

const encoder = new TextEncoder();

export function secretValueError(value: string): string | null {
  if (value === "") return "Enter a value.";
  if (encoder.encode(value).byteLength > MAX_SECRET_VALUE_BYTES) return "The value is larger than 64 KiB.";
  return null;
}

export interface SecretGroup {
  readonly id: "global" | "workspace";
  readonly title: string;
  readonly secrets: readonly StoredSecretVM[];
}

const byName = (a: StoredSecretVM, b: StoredSecretVM) => a.name.localeCompare(b.name);

/** Global secrets, then the current workspace's. Another workspace's secrets are not shown. */
export function groupSecrets(secrets: readonly StoredSecretVM[], workspaceId: string, workspaceName: string): readonly SecretGroup[] {
  const groups: SecretGroup[] = [{ id: "global", title: "Global", secrets: secrets.filter((s) => s.scopeKind === "global").sort(byName) }];
  if (workspaceId !== "") {
    const own = secrets.filter((s) => s.scopeKind === "workspace" && s.scopeId === workspaceId).sort(byName);
    groups.push({ id: "workspace", title: workspaceName === "" ? "Current workspace" : `Workspace · ${workspaceName}`, secrets: own });
  }
  return groups;
}

export function resolveVaultWorkspaceId(paneWorkspaceId: string | undefined, workspaces: readonly { readonly id: string }[] | undefined): string {
  return paneWorkspaceId || workspaces?.[0]?.id || "";
}

export function formatUpdated(ms: number): string {
  if (ms <= 0) return "—";
  return new Date(ms).toLocaleString(undefined, { dateStyle: "medium", timeStyle: "short" });
}
