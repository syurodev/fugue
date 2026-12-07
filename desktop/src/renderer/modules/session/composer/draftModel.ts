// The draft composer's choices and the menus built from them, as pure
// functions: defaults from the workspace's latest session, the model menu's
// groups, the permission chip, and the send guard from the workspace's roots.
// Every name and id in the lists is the vendor's text: shown, never acted on.

import {
  type PermissionModeOptionVM,
  VENDOR_IDS,
  VENDOR_LABELS,
  type VendorCapabilityVM,
  type VendorId,
  type VendorModelsVM,
  type VendorProbeVM,
  type VendorSessionVM,
  type WorkspaceVM,
} from "../../../data";
import type { DraftSeed } from "../../../slot";

export interface DraftChoice {
  readonly vendor: VendorId;
  /** Empty is the vendor's default model. */
  readonly model: string;
  readonly effort: string;
  /** Empty is the vendor's default mode. */
  readonly permissionMode: string;
  readonly workspaceId: string;
  readonly rootName: string;
}

const newest = (a: VendorSessionVM, b: VendorSessionVM): number => (a.updatedAt < b.updatedAt ? 1 : a.updatedAt > b.updatedAt ? -1 : 0);

/** The choices a draft opened from another session starts with. A vendor the app does not know is dropped, and every value stays the vendor's text: shown, never acted on. */
export function seedOverrides(seed: DraftSeed | undefined): Partial<DraftChoice> {
  if (!seed) return {};
  const vendor = VENDOR_IDS.find((id) => id === seed.vendor);
  if (!vendor) return {};
  return { vendor, model: seed.model, effort: seed.effort, ...(seed.rootName === "" ? {} : { rootName: seed.rootName }) };
}

export function usableRoots(workspace: WorkspaceVM | undefined): readonly string[] {
  return workspace?.roots.filter((r) => !r.missing).map((r) => r.name) ?? [];
}

/** Vendor, model, effort and root of the workspace's latest session; Claude and the vendor defaults when it has none. */
export function defaultChoice(workspaceId: string, workspace: WorkspaceVM | undefined, sessions: readonly VendorSessionVM[]): DraftChoice {
  const latest = sessions
    .filter((s) => s.workspaceId === workspaceId && s.vendor !== undefined)
    .sort(newest)
    .at(0);
  const roots = usableRoots(workspace);
  const rootName = latest && roots.includes(latest.rootName) ? latest.rootName : (roots[0] ?? "");
  if (!latest?.vendor) return { vendor: "claude", model: "", effort: "", permissionMode: "", workspaceId, rootName };
  return { vendor: latest.vendor, model: latest.model, effort: latest.effort, permissionMode: "", workspaceId, rootName };
}

export interface DraftSendGuard {
  /** Send is blocked: the workspace has no usable root, or the draft's root is not one of them. */
  readonly blocked: boolean;
  /** The hint shown above the composer while blocked; null when the draft can send. */
  readonly hint: string | null;
}

const NO_ROOT_HINT = "This workspace has no source folder. Add one in Workspace settings before starting a session.";
const PICK_ROOT_HINT = "The selected source folder is not part of this workspace. Pick one of its folders in the Workspace chip before starting a session.";

/**
 * The guard on a draft's first send, from the workspace's roots: the host refuses such a start with
 * `workspace.root_invalid` / `workspace.root_missing`, so Send is disabled up front and the fix is
 * named instead. A workspace still loading (undefined) blocks nothing.
 */
export function draftSendGuard(workspace: WorkspaceVM | undefined, rootName: string): DraftSendGuard {
  if (!workspace) return { blocked: false, hint: null };
  const roots = usableRoots(workspace);
  if (roots.length === 0) return { blocked: true, hint: NO_ROOT_HINT };
  if (!roots.includes(rootName)) return { blocked: true, hint: PICK_ROOT_HINT };
  return { blocked: false, hint: null };
}

/** The current effort is set and the new model's levels do not include it. */
export function modelLacksEffort(effort: string, offered: readonly string[]): boolean {
  return effort !== "" && !offered.includes(effort);
}

/** The hint shown after a model change reset the effort to Auto, in the proposal card's wording. */
export function effortResetNote(effort: string, model: string): string {
  return `${effort} is not available for ${model || "the vendor default"}; effort reset to the default.`;
}

export interface ModelChipLabel {
  readonly model: string;
  readonly effort: string;
}

/** `<model> · <effort>`; a vendor without effort names only the model; an empty model reads `<Vendor> default`. */
export function modelChipLabel(vendor: VendorId, model: string, effort: string, hasEffort: boolean): ModelChipLabel {
  return { model: model === "" ? `${VENDOR_LABELS[vendor]} default` : model, effort: hasEffort ? effort : "" };
}

/** Up to five models of the vendor the workspace used most recently, newest first. */
export function recentModels(sessions: readonly VendorSessionVM[], vendor: VendorId, workspaceId: string): readonly string[] {
  const seen: string[] = [];
  for (const s of [...sessions].sort(newest)) {
    if (s.vendor !== vendor || s.workspaceId !== workspaceId || s.model === "" || seen.includes(s.model)) continue;
    seen.push(s.model);
    if (seen.length === 5) break;
  }
  return seen;
}

export interface MenuRow {
  readonly kind: "default" | "model";
  /** The model id, empty for Default. */
  readonly id: string;
  readonly label: string;
  /** The default model's name next to the Default row, when the vendor reports it. */
  readonly sub: string;
  readonly checked: boolean;
}

export interface MenuGroup {
  readonly vendor: VendorId;
  readonly title: string;
  /** Shown dimmed with this reason and nothing selectable in it, or null. */
  readonly reason: string | null;
  readonly rows: readonly MenuRow[];
  /** The rows past the eighth, in the "More models" submenu. */
  readonly more: readonly MenuRow[];
  readonly loading: boolean;
}

export const MENU_GROUP_ROWS = 8;

const REASONS: Readonly<Record<string, string>> = {
  logged_out: "Signed out",
  listing_unsupported: "Model list not supported",
  timeout: "Timed out",
  failed: "Could not list models",
};

/** A reason that leaves the vendor usable: its Default row still selects. */
const USABLE_REASONS: ReadonlySet<string> = new Set(["listing_unsupported", "timeout", "failed"]);

export interface VendorMenuInput {
  readonly vendor: VendorId;
  readonly probe: VendorProbeVM | undefined;
  readonly models: VendorModelsVM | undefined;
  readonly loading: boolean;
}

/** The one dimmed line for a vendor whose CLI is missing; the group title already names the vendor. */
const NOT_INSTALLED = "Not installed";

function probeReason(probe: VendorProbeVM | undefined): string | null {
  if (!probe) return null;
  if (probe.outcome === "not_installed") return NOT_INSTALLED;
  if (probe.login === "logged_out") return REASONS.logged_out ?? null;
  return null;
}

function modelsReason(unavailable: string): string {
  if (unavailable === "not_installed") return NOT_INSTALLED;
  return REASONS[unavailable] ?? "Could not list models";
}

/** The id a vendor gives its own "use the default model" entry; selecting it sends no model. */
const DEFAULT_ALIAS_ID = "default";

/** The model menu's groups for a search text, filtered across every vendor without regard to case. */
export function buildModelMenu(inputs: readonly VendorMenuInput[], choice: DraftChoice, query: string): MenuGroup[] {
  const q = query.trim().toLowerCase();
  return inputs.map((input) => {
    const reason = probeReason(input.probe) ?? (input.models?.unavailableReason ? modelsReason(input.models.unavailableReason) : null);
    // Not installed or signed out leaves nothing to pick; other reasons leave the vendor usable.
    const blocked = reason !== null && !USABLE_REASONS.has(input.models?.unavailableReason ?? "");
    const current = (id: string) => choice.vendor === input.vendor && choice.model === id;
    const listed = input.models?.models ?? [];
    // Claude lists its own alias `default` ("Default (recommended)"); the Default row stands for it, so it is no model row
    // and names no model. Codex marks a real model as default: that one stays pickable and is the Default row's note.
    const isAlias = (m: { id: string; isDefault: boolean }) => m.isDefault && m.id === DEFAULT_ALIAS_ID;
    const defaultModel = listed.find((m) => m.isDefault && !isAlias(m));
    const rows: MenuRow[] = [];
    if (!blocked && q === "") rows.push({ kind: "default", id: "", label: "Default", sub: defaultModel?.label ?? "", checked: current("") });
    if (!blocked) {
      for (const m of listed) {
        if (q === "" && isAlias(m)) continue;
        if (q !== "" && !m.id.toLowerCase().includes(q) && !m.label.toLowerCase().includes(q)) continue;
        rows.push({ kind: "model", id: m.id, label: m.label || m.id, sub: "", checked: current(m.id) });
      }
    }
    return {
      vendor: input.vendor,
      title: VENDOR_LABELS[input.vendor],
      reason,
      rows: rows.slice(0, MENU_GROUP_ROWS),
      more: rows.slice(MENU_GROUP_ROWS),
      loading: input.loading || input.models?.refreshing === true,
    };
  });
}

export const MENU_VENDORS: readonly VendorId[] = VENDOR_IDS;

/** The modes a vendor lets the user pick, by the vendor's own names: its options, cut to those the session offers when it lists them. */
export function permissionOptions(capability: VendorCapabilityVM, available: readonly string[]): readonly PermissionModeOptionVM[] {
  if (available.length === 0) return capability.permissionModeOptions;
  return capability.permissionModeOptions.filter((o) => available.includes(o.id));
}

export interface PermissionChipState {
  readonly label: string;
  readonly autoApproves: boolean;
  /** A requested mode the vendor has not confirmed: shown faint with an ellipsis. */
  readonly pending: boolean;
  /** Set after start where the vendor cannot switch mid-session, or when nothing can be chosen. */
  readonly readOnly: boolean;
  readonly tooltip: string;
}

export const AUTO_APPROVES_TOOLTIP = "Auto-approves actions; the vendor decides what still asks.";
export const READ_ONLY_MODE_TOOLTIP = "Fixed for this session — this vendor cannot change mode mid-session";

/** What the permission chip shows. `effective` is the mode the vendor reports in effect (live) or the draft's choice. */
export function permissionChip(capability: VendorCapabilityVM, effective: string, pendingMode: string, started: boolean): PermissionChipState {
  const find = (id: string) => capability.permissionModeOptions.find((o) => o.id === id);
  const shown = pendingMode !== "" ? pendingMode : effective;
  const option = find(shown);
  const label = shown === "" ? "Vendor default" : (option?.label ?? shown);
  const autoApproves = (option?.autoApproves ?? false) && shown !== "";
  const readOnly = started && capability.permissionModeSwitch === "none";
  return {
    label: pendingMode !== "" ? `${label}…` : label,
    autoApproves,
    pending: pendingMode !== "",
    readOnly,
    tooltip: readOnly ? READ_ONLY_MODE_TOOLTIP : autoApproves ? AUTO_APPROVES_TOOLTIP : "Permission mode",
  };
}
