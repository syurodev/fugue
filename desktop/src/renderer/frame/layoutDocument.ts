// The window's layout as the document the host stores (desktop-app §5.3,
// host-api §5.2): versioned JSON that holds kinds and object ids only, never
// titles or content. The host checks the envelope (`schema_version`, size) and
// stores the rest verbatim, so a layout change never touches the Host API.
//
// Reading is forgiving: text that is not a layout of a version this app knows
// gives null, and the caller starts from its default. Writing never saves a
// draft session (§5.7): a draft slot is saved as an empty slot.

import { clampSidebarWidth, SIDEBAR_WIDTH_DEFAULT } from "../../kit/resizeModel";
import { type FileTab, MAX_FILE_TABS, type SlotKind, type SlotPane } from "../slot";
import { EMPTY_SIDEBAR_PREFS, type SidebarPrefs } from "./sessionListModel";
import { rowWeights, sanitizeWeight } from "./slotResizeModel";
import type { SlotColumn, SlotGridState } from "./types";

export const LAYOUT_SCHEMA_VERSION = 1;

const MAX_COLUMNS = 3;
const MAX_ROWS = 2;
const KINDS: ReadonlySet<string> = new Set<SlotKind>([
  "session",
  "inbox",
  "tasks",
  "workitems",
  "accounts",
  "vault",
  "ssh",
  "database",
  "api",
  "settings",
  "file",
  "empty",
]);

/** One tab of a File slot: where the file is and where the editor's caret and scroll were. Never the file's text (FE-07). */
interface FileDoc {
  readonly path: string;
  readonly line?: number;
  readonly line_end?: number;
  readonly caret?: number;
  readonly scroll?: number;
  /** What a `.sql` file runs against (FUG-293): ids and a schema name, never SQL or text. */
  readonly sql?: { readonly connection_id: string; readonly schema: string };
}

interface SlotDoc {
  readonly kind: SlotKind;
  readonly session_id?: string;
  readonly workspace_id?: string;
  readonly root_name?: string;
  readonly files?: readonly FileDoc[];
  readonly active_file?: string;
  /** The row's flex weight; absent for an equal row and in a layout saved before FUG-320. */
  readonly height_weight?: number;
}

interface ColumnDoc {
  readonly weight: number;
  readonly slots: readonly SlotDoc[];
}

export interface LayoutDocument {
  readonly schema_version: number;
  readonly columns: readonly ColumnDoc[];
  /** Index of the active slot in column-then-row order. */
  readonly active: number;
  /** Index of the slot filling the grid, or null. */
  readonly maximized: number | null;
  /** The sidebar's remembered folds; absent in a layout saved before FUG-216. */
  readonly sidebar?: { readonly fold_open: readonly string[]; readonly seen: readonly string[]; readonly collapsed?: readonly string[] };
  /** The sidebar's width in px; absent in a layout saved before FUG-320 (it opens at the default). */
  readonly sidebar_width?: number;
}

/** The titles a restored slot starts with; a session slot takes its real title from the session list. */
export const SLOT_KIND_TITLES: Readonly<Record<SlotKind, string>> = {
  session: "Session",
  inbox: "Approvals Inbox",
  tasks: "Teams",
  workitems: "Tasks",
  accounts: "Accounts & Quota",
  vault: "Vault & Secrets",
  ssh: "SSH configurations",
  database: "Database",
  api: "API client",
  settings: "Settings",
  memory: "Memory",
  subagents: "Subagents",
  file: "File",
  empty: "Empty slot",
};

const EMPTY_SUBTITLE = "Select a session or view";

function slotDoc(pane: SlotPane): SlotDoc {
  // Memory and Subagents slots belong to a workspace or session, which the layout document does not carry, so they come back as empty slots.
  if (pane.kind === "memory" || pane.kind === "subagents") return { kind: "empty" };
  if (pane.kind === "file") return fileSlotDoc(pane);
  if (pane.kind === "session" && pane.sessionId === undefined) return { kind: "empty" };
  if (pane.kind === "session") return { kind: "session", session_id: pane.sessionId, ...(pane.workspaceId ? { workspace_id: pane.workspaceId } : {}) };
  return { kind: pane.kind };
}

/**
 * A File slot is saved with its session, its tabs (the paths as the transcript wrote them) and each tab's caret and scroll. A diff
 * is not saved: it is the transcript's, and the tab opens as a plain file again. A File slot with no session or no tab is empty.
 */
function fileSlotDoc(pane: SlotPane): SlotDoc {
  const tabs = (pane.files ?? []).slice(0, MAX_FILE_TABS);
  // A File slot with no session (a new `.sql` file opened from the Database tree) is kept when it knows its workspace.
  if ((pane.sessionId === undefined && !pane.workspaceId) || tabs.length === 0) return { kind: "empty" };
  const files: FileDoc[] = tabs.map((t) => ({
    path: t.path,
    ...(t.line ? { line: t.line } : {}),
    ...(t.lineEnd ? { line_end: t.lineEnd } : {}),
    ...(t.caret ? { caret: t.caret } : {}),
    ...(t.scrollTop ? { scroll: t.scrollTop } : {}),
    ...(t.sql ? { sql: { connection_id: t.sql.connectionId, schema: t.sql.schema } } : {}),
  }));
  return {
    kind: "file",
    ...(pane.sessionId === undefined ? {} : { session_id: pane.sessionId }),
    ...(pane.workspaceId ? { workspace_id: pane.workspaceId } : {}),
    ...(pane.rootName ? { root_name: pane.rootName } : {}),
    files,
    ...(pane.activeFile ? { active_file: pane.activeFile } : {}),
  };
}

/** The slots of a column; a row whose weight is not the default 1 carries it. */
function columnSlotDocs(col: SlotColumn): SlotDoc[] {
  // A single row has no height to split; a weight left on it from an earlier second row must not be saved.
  const heights = col.slots.length < 2 ? [] : rowWeights(col);
  return col.slots.map((pane, i) => {
    const height = heights[i] ?? 1;
    return { ...slotDoc(pane), ...(height === 1 ? {} : { height_weight: height }) };
  });
}

/** The layout of a grid as JSON text. Drafts are left out. */
export function encodeLayout(state: SlotGridState, sidebar: SidebarPrefs = EMPTY_SIDEBAR_PREFS, sidebarWidth: number = SIDEBAR_WIDTH_DEFAULT): string {
  const flat = state.columns.flatMap((c) => c.slots);
  const indexOf = (id: string | null): number | null => {
    if (id === null) return null;
    const i = flat.findIndex((p) => p.id === id);
    return i < 0 ? null : i;
  };
  const doc: LayoutDocument = {
    schema_version: LAYOUT_SCHEMA_VERSION,
    columns: state.columns.map((c) => ({ weight: c.widthWeight, slots: columnSlotDocs(c) })),
    active: indexOf(state.activeSlotId) ?? 0,
    maximized: indexOf(state.maximizedSlotId),
    sidebar_width: clampSidebarWidth(sidebarWidth),
    sidebar: { fold_open: sidebar.foldOpen, seen: sidebar.seen, collapsed: sidebar.collapsed },
  };
  return JSON.stringify(doc);
}

const strings = (v: unknown): string[] => (Array.isArray(v) ? v.filter((x): x is string => typeof x === "string" && x !== "") : []);

/** The sidebar's remembered folds in a layout text; empty when the text has none or is not a layout. */
export function decodeSidebarPrefs(text: string | null): SidebarPrefs {
  if (text === null || text === "") return EMPTY_SIDEBAR_PREFS;
  try {
    const doc: unknown = JSON.parse(text);
    if (!isRecord(doc) || !isRecord(doc.sidebar)) return EMPTY_SIDEBAR_PREFS;
    return { foldOpen: strings(doc.sidebar.fold_open), seen: strings(doc.sidebar.seen), collapsed: strings(doc.sidebar.collapsed) };
  } catch {
    return EMPTY_SIDEBAR_PREFS;
  }
}

/** The sidebar's width in a layout text; the default when the text has none, is not a layout or holds a width that is not a number. */
export function decodeSidebarWidth(text: string | null): number {
  if (text === null || text === "") return SIDEBAR_WIDTH_DEFAULT;
  try {
    const doc: unknown = JSON.parse(text);
    return isRecord(doc) ? clampSidebarWidth(doc.sidebar_width) : SIDEBAR_WIDTH_DEFAULT;
  } catch {
    return SIDEBAR_WIDTH_DEFAULT;
  }
}

const isRecord = (v: unknown): v is Record<string, unknown> => typeof v === "object" && v !== null && !Array.isArray(v);

function readSlot(raw: unknown, sessionIds: ReadonlySet<string> | null): SlotDoc | null {
  if (!isRecord(raw) || typeof raw.kind !== "string" || !KINDS.has(raw.kind)) return null;
  const kind = raw.kind as SlotKind;
  if (kind !== "session" && kind !== "file") return { kind };
  const id = raw.session_id;
  const workspace = typeof raw.workspace_id === "string" && raw.workspace_id !== "" ? { workspace_id: raw.workspace_id } : {};
  // A File slot with no session but a workspace is a new `.sql` file's (FUG-293); every other slot needs its session.
  if (kind === "file" && id === undefined && workspace.workspace_id !== undefined) {
    const files = readFiles(raw.files);
    if (files.length === 0) return { kind: "empty" };
    const rootName = typeof raw.root_name === "string" && raw.root_name.length <= 256 ? { root_name: raw.root_name } : {};
    return { kind, ...workspace, ...rootName, files, ...(typeof raw.active_file === "string" ? { active_file: raw.active_file } : {}) };
  }
  // A session that is gone is dropped; the slot stays as an empty one. With no session list to check against, the id is kept.
  if (typeof id !== "string" || id === "" || (sessionIds !== null && !sessionIds.has(id))) return { kind: "empty" };
  if (kind === "session") return { kind, session_id: id, ...workspace };
  const files = readFiles(raw.files);
  if (files.length === 0) return { kind: "empty" };
  return { kind, session_id: id, ...workspace, files, ...(typeof raw.active_file === "string" ? { active_file: raw.active_file } : {}) };
}

const count = (v: unknown): number | undefined => (typeof v === "number" && Number.isFinite(v) && v > 0 ? Math.floor(v) : undefined);

/** The choice of a `.sql` tab: two strings of a sane length, or nothing. */
function readSqlChoice(raw: unknown): { readonly connection_id: string; readonly schema: string } | undefined {
  if (!isRecord(raw) || typeof raw.connection_id !== "string" || raw.connection_id === "" || raw.connection_id.length > 256) return undefined;
  const schema = typeof raw.schema === "string" && raw.schema.length <= 512 ? raw.schema : "";
  return { connection_id: raw.connection_id, schema };
}

function readFiles(raw: unknown): FileDoc[] {
  if (!Array.isArray(raw)) return [];
  const out: FileDoc[] = [];
  for (const entry of raw.slice(0, MAX_FILE_TABS)) {
    if (!isRecord(entry) || typeof entry.path !== "string" || entry.path === "" || entry.path.length > 4096) continue;
    const line = count(entry.line);
    const lineEnd = count(entry.line_end);
    const caret = count(entry.caret);
    const scroll = count(entry.scroll);
    const sql = readSqlChoice(entry.sql);
    out.push({
      path: entry.path,
      ...(line ? { line } : {}),
      ...(lineEnd ? { line_end: lineEnd } : {}),
      ...(caret ? { caret } : {}),
      ...(scroll ? { scroll } : {}),
      ...(sql ? { sql } : {}),
    });
  }
  return out;
}

/**
 * The grid a layout text describes, or null when the text is not a layout
 * this app can read (not JSON, another schema version, wrong shape).
 * `sessionIds` is the set of sessions that exist; null when it is unknown.
 */
export function decodeLayout(text: string | null, sessionIds: ReadonlySet<string> | null): SlotGridState | null {
  if (text === null || text === "") return null;
  let doc: unknown;
  try {
    doc = JSON.parse(text);
  } catch {
    return null;
  }
  if (!isRecord(doc) || doc.schema_version !== LAYOUT_SCHEMA_VERSION || !Array.isArray(doc.columns)) return null;
  if (doc.columns.length < 1 || doc.columns.length > MAX_COLUMNS) return null;

  let seq = 1;
  const columns = [];
  for (const [colIndex, rawColumn] of doc.columns.entries()) {
    if (!isRecord(rawColumn) || !Array.isArray(rawColumn.slots) || rawColumn.slots.length < 1 || rawColumn.slots.length > MAX_ROWS) return null;
    const weight = sanitizeWeight(rawColumn.weight);
    const slots: SlotPane[] = [];
    const heights: number[] = [];
    for (const rawSlot of rawColumn.slots) {
      heights.push(sanitizeWeight(isRecord(rawSlot) ? rawSlot.height_weight : undefined));
      const slot = readSlot(rawSlot, sessionIds);
      if (!slot) return null;
      const id = `slot-${seq++}`;
      slots.push(
        slot.kind === "session" && slot.session_id !== undefined
          ? {
              id,
              kind: "session",
              title: SLOT_KIND_TITLES.session,
              sessionId: slot.session_id,
              ...(slot.workspace_id ? { workspaceId: slot.workspace_id } : {}),
            }
          : slot.kind === "file" && (slot.session_id !== undefined || slot.workspace_id !== undefined) && slot.files !== undefined
            ? {
                id,
                kind: "file",
                title: SLOT_KIND_TITLES.file,
                ...(slot.session_id !== undefined ? { sessionId: slot.session_id } : {}),
                ...(slot.workspace_id ? { workspaceId: slot.workspace_id } : {}),
                ...(slot.root_name ? { rootName: slot.root_name } : {}),
                files: slot.files.map(
                  (f): FileTab => ({
                    path: f.path,
                    ...(f.line ? { line: f.line } : {}),
                    ...(f.line_end ? { lineEnd: f.line_end } : {}),
                    ...(f.caret ? { caret: f.caret } : {}),
                    ...(f.scroll ? { scrollTop: f.scroll } : {}),
                    ...(f.sql ? { sql: { connectionId: f.sql.connection_id, schema: f.sql.schema } } : {}),
                  }),
                ),
                activeFile: slot.files.find((f) => f.path === slot.active_file)?.path ?? slot.files.at(-1)?.path,
              }
            : slot.kind === "empty"
              ? { id, kind: "empty", title: SLOT_KIND_TITLES.empty, subtitle: EMPTY_SUBTITLE }
              : { id, kind: slot.kind, title: SLOT_KIND_TITLES[slot.kind] },
      );
    }
    // Rows that were never resized stay without weights, so a layout without the field and one with all 1s read the same.
    columns.push({
      id: `col-${colIndex}`,
      widthWeight: weight,
      slots,
      ...(slots.length === 2 && heights.some((h) => h !== 1) ? { heightWeights: heights } : {}),
    });
  }

  const flat = columns.flatMap((c) => c.slots);
  const at = (value: unknown): string | null => (typeof value === "number" && Number.isInteger(value) ? (flat[value]?.id ?? null) : null);
  const first = flat[0];
  if (!first) return null;
  return { columns, activeSlotId: at(doc.active) ?? first.id, maximizedSlotId: at(doc.maximized), nextIdSeq: seq };
}
