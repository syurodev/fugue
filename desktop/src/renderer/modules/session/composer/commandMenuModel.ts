// The slash command menu's model: when it opens, which commands it lists in what order, and where the
// highlight goes. Pure: no React, no clock. Command names are the vendor's untrusted text, compared and
// shown as plain strings only.

import type { SessionCommandsVM } from "../../../data";

export type CommandGroupId = "vendor" | "fugue";

export interface CommandItem {
  /** A stable key of the row inside one menu. */
  readonly key: string;
  readonly group: CommandGroupId;
  /** The name without its slash. */
  readonly name: string;
  /** The vendor's one-line text about the command, plain text; empty for none (the `fugue:` group has none). */
  readonly description: string;
  readonly disabled: boolean;
  /** Why a disabled row cannot be picked; empty for an enabled row. */
  readonly reason: string;
}

export interface CommandMenuGroup {
  readonly id: CommandGroupId;
  readonly label: string;
  readonly items: readonly CommandItem[];
}

export type NavKey = "ArrowDown" | "ArrowUp" | "Home" | "End";

export const GROUP_LABELS: Readonly<Record<CommandGroupId, string>> = { vendor: "Commands", fugue: "Fugue" };

/** The `/word` under the caret: where it sits in the prompt and what has been typed of it. */
export interface SlashToken {
  /** Index of the `/`. */
  readonly start: number;
  /** Index just past the word (the next whitespace, or the end of the prompt). */
  readonly end: number;
  /** The text between the `/` and the caret. */
  readonly query: string;
  /** The `/` is the first character of the prompt, the only place a host command can run. */
  readonly atStart: boolean;
}

const WHITESPACE = /\s/u;

/**
 * The slash word at the caret, or undefined. The word is the run of non-space characters around the caret; it
 * counts when its first character is `/` at the start of the prompt or right after whitespace, and the caret
 * is past that `/`. A `/` inside a word (a path, a URL, a fraction) never counts, and neither does a word
 * with a second `/` before the caret: command names have none. A caret of undefined (a range is selected) counts nothing.
 */
export function slashToken(text: string, caret: number | undefined): SlashToken | undefined {
  if (caret === undefined || !Number.isInteger(caret) || caret < 1 || caret > text.length) return undefined;
  let start = caret;
  while (start > 0 && !WHITESPACE.test(text.charAt(start - 1))) start--;
  if (text.charAt(start) !== "/" || caret === start) return undefined;
  let end = caret;
  while (end < text.length && !WHITESPACE.test(text.charAt(end))) end++;
  const query = text.slice(start + 1, caret);
  if (query.includes("/")) return undefined;
  return { start, end, query, atStart: start === 0 };
}

/** The prompt and caret a picked command leaves behind. */
export interface PickedEdit {
  readonly text: string;
  readonly caret: number;
}

/**
 * Replaces only the caret word with `/<name> `, keeping the rest of the prompt as typed, and puts the caret
 * after that space. A space that already follows the word is reused, so picking never doubles it.
 */
export function pickedEdit(text: string, token: Pick<SlashToken, "start" | "end">, item: Pick<CommandItem, "name">): PickedEdit {
  const before = text.slice(0, token.start);
  const after = text.slice(token.end);
  const command = `/${item.name}`;
  const reuse = after.startsWith(" ");
  return { text: `${before}${command}${reuse ? "" : " "}${after}`, caret: before.length + command.length + 1 };
}

/** Names that start with the query first, then names that contain it; vendor order inside each tier. */
export function rankNames<T>(items: readonly T[], nameOf: (item: T) => string, query: string): T[] {
  const needle = query.toLowerCase();
  const starts: T[] = [];
  const contains: T[] = [];
  for (const item of items) {
    const name = nameOf(item).toLowerCase();
    if (name.startsWith(needle)) starts.push(item);
    else if (name.includes(needle)) contains.push(item);
  }
  return [...starts, ...contains];
}

export interface MenuOptions {
  /** A draft pane has no session, so the host's own commands cannot run there. */
  readonly draft: boolean;
  /** The slash word is not at the start of the prompt, where the host's own commands cannot run. Default false. */
  readonly midPrompt?: boolean;
}

// The host's owner field is a spec item ID, which means nothing to a user, so it never reaches the screen.
const REASON_DRAFT = "Needs a running session";
const REASON_NOT_READY = "Not available yet";
const REASON_MID_PROMPT = "Only at the start of the prompt";

/** The first line of a draft menu that shows a remembered list. */
export const NOTE_FROM_LAST_SESSION = "from last session";
/** The only line of a draft menu before any list was seen. */
export const NOTE_NO_LIST = "Commands load after the first send";

export interface CommandMenu {
  /** A line above the groups that is not a row and cannot be picked; empty for none. */
  readonly note: string;
  readonly groups: readonly CommandMenuGroup[];
  /** Whether the menu is showing at all: rows to list, or a draft's note about the missing list. */
  readonly show: boolean;
}

/**
 * The menu for the typed text: the vendor's group, then the `fugue:` group; empty groups are left out. A draft
 * names where its list came from, or says that none has loaded yet; a session without a list shows nothing.
 */
export function buildMenu(commands: SessionCommandsVM | undefined, query: string, options: MenuOptions): CommandMenu {
  if (!commands) return { note: options.draft ? NOTE_NO_LIST : "", groups: [], show: options.draft };
  const groups = buildGroups(commands, query, options);
  return { note: options.draft ? NOTE_FROM_LAST_SESSION : "", groups, show: groups.length > 0 };
}

function buildGroups(commands: SessionCommandsVM, query: string, { draft, midPrompt = false }: MenuOptions): CommandMenuGroup[] {
  const vendor: CommandItem[] = rankNames(commands.vendor, (c) => c.name, query).map((c) => ({
    key: `vendor:${c.name}`,
    group: "vendor",
    name: c.name,
    description: c.description,
    disabled: false,
    reason: "",
  }));
  const fugue: CommandItem[] = rankNames(commands.fugue, (c) => c.name, query).map((c) => {
    const disabled = draft || midPrompt || !c.available;
    const reason = draft ? REASON_DRAFT : midPrompt ? REASON_MID_PROMPT : REASON_NOT_READY;
    return { key: `fugue:${c.name}`, group: "fugue", name: c.name, description: "", disabled, reason: disabled ? reason : "" };
  });
  const groups: CommandMenuGroup[] = [
    { id: "vendor", label: GROUP_LABELS.vendor, items: vendor },
    { id: "fugue", label: GROUP_LABELS.fugue, items: fugue },
  ];
  return groups.filter((g) => g.items.length > 0);
}

export function flatItems(groups: readonly CommandMenuGroup[]): CommandItem[] {
  return groups.flatMap((g) => g.items);
}

/**
 * The next highlighted row for an arrow, Home or End key, over the rows in menu order. Disabled rows are
 * skipped; the arrows wrap. Returns -1 when no row can be picked.
 */
export function moveActive(items: readonly Pick<CommandItem, "disabled">[], active: number, key: NavKey): number {
  const enabled = items.flatMap((item, index) => (item.disabled ? [] : [index]));
  if (enabled.length === 0) return -1;
  const first = enabled[0] ?? -1;
  const last = enabled[enabled.length - 1] ?? -1;
  if (key === "Home") return first;
  if (key === "End") return last;
  const at = enabled.indexOf(active);
  if (at === -1) return key === "ArrowDown" ? first : last;
  const step = key === "ArrowDown" ? 1 : -1;
  return enabled[(at + step + enabled.length) % enabled.length] ?? -1;
}

/** The first row that can be picked, or -1. */
export function firstEnabled(items: readonly Pick<CommandItem, "disabled">[]): number {
  return items.findIndex((item) => !item.disabled);
}

/** A key the open menu takes, given an IME state: nothing is taken while a composition runs. */
export function menuKeyAction(key: string, composing: boolean): "move" | "pick" | "close" | undefined {
  if (composing) return undefined;
  switch (key) {
    case "ArrowDown":
    case "ArrowUp":
    case "Home":
    case "End":
      return "move";
    case "Enter":
    case "Tab":
      return "pick";
    case "Escape":
      return "close";
    default:
      return undefined;
  }
}
