// Pure rules of the settings screen: what the effective config looks like as
// rows, how a tier is named, and which workspace the screen starts on.

import type { ConfigIssueVM, EffectiveConfigVM } from "../../data";

const TIER_LABELS: Readonly<Record<number, string>> = { 1: "Default", 2: "Global", 3: "Workspace", 4: "Session" };

export function tierLabel(tier: number | undefined): string {
  return (tier !== undefined && TIER_LABELS[tier]) || "Unknown";
}

export interface EffectiveRow {
  readonly key: string;
  readonly value: string;
  readonly tier: number | undefined;
}

function isRecord(value: unknown): value is Record<string, unknown> {
  return typeof value === "object" && value !== null && !Array.isArray(value);
}

function flatten(prefix: string, value: unknown, out: { key: string; value: string }[]): void {
  if (isRecord(value)) {
    for (const [key, child] of Object.entries(value)) flatten(prefix === "" ? key : `${prefix}.${key}`, child, out);
    return;
  }
  out.push({ key: prefix, value: JSON.stringify(value) });
}

/** The merged config as dotted keys in key order, each with the tier it came from. */
export function effectiveRows(config: EffectiveConfigVM): readonly EffectiveRow[] {
  const flat: { key: string; value: string }[] = [];
  flatten("", config.values, flat);
  return flat
    .filter((row) => row.key !== "")
    .sort((a, b) => a.key.localeCompare(b.key))
    .map((row) => ({ ...row, tier: config.provenance[row.key] }));
}

/** `line:column key: message`, the way an editor annotates it. */
export function formatIssue(issue: ConfigIssueVM): string {
  const place = issue.line > 0 ? `${issue.line}:${issue.column}` : "";
  const head = [place, issue.key].filter((part) => part !== "").join(" ");
  return head === "" ? issue.message : `${head}: ${issue.message}`;
}

/** The workspace the screen opens on: the chosen one when it still exists, otherwise the first. */
export function resolveWorkspaceId(chosen: string | null, workspaces: readonly { readonly id: string }[]): string {
  if (chosen !== null && workspaces.some((w) => w.id === chosen)) return chosen;
  return workspaces[0]?.id ?? "";
}
