import { type KeyboardEvent, type ReactNode, useCallback, useId, useState } from "react";
import type { PromptComposerProps } from "../../../../kit";
import type { SessionCommandsVM } from "../../../data";
import { CommandMenu } from "./CommandMenu";
import { buildMenu, firstEnabled, flatItems, menuKeyAction, moveActive, type NavKey, pickedEdit, type SlashToken } from "./commandMenuModel";

const NO_MENU = { note: "", groups: [], show: false };

export interface SlashMenuInput {
  readonly text: string;
  /** The slash word at the caret (`slashToken(text, caret)`); undefined opens no menu. */
  readonly token: SlashToken | undefined;
  /** Moves the caret after a pick (`usePromptCaret().place`). */
  readonly placeCaret: (at: number) => void;
  readonly setText: (text: string) => void;
  /** The command list for this pane; undefined shows no menu. */
  readonly commands: SessionCommandsVM | undefined;
  /** A draft pane: the host's own commands cannot run without a session. */
  readonly draft: boolean;
  /** The composer is read only. */
  readonly disabled?: boolean;
}

export interface SlashMenu {
  /** Whether the menu is showing, which is also when it takes the keys. */
  readonly open: boolean;
  readonly menuSlot: ReactNode;
  readonly onTextKeyDown: (event: KeyboardEvent<HTMLTextAreaElement>) => void;
  readonly onComposingChange: (composing: boolean) => void;
  readonly textAria: NonNullable<PromptComposerProps["textAria"]>;
}

/**
 * The slash menu of a composer: it opens for the `/word` at the caret (at the start of the prompt or after
 * whitespace), takes the arrows, Home, End, Enter, Tab and Escape while open, and only ever fills the prompt:
 * a pick replaces that word and keeps the rest. It takes no key and stays closed while an IME composes. A menu
 * closed with Escape stays closed until the text or the caret word changes.
 */
export function useSlashMenu({ text, token, placeCaret, setText, commands, draft, disabled = false }: SlashMenuInput): SlashMenu {
  const id = useId();
  const [composing, setComposing] = useState(false);
  const [dismissedAt, setDismissedAt] = useState<string | undefined>();
  const wordKey = token ? `${token.start}:${text}` : undefined;
  const [activeKey, setActiveKey] = useState<string | undefined>();

  // Escape holds only for the word and text it closed; any other text, or a caret in another word, forgets it (React's adjust-state-while-rendering pattern).
  if (dismissedAt !== undefined && dismissedAt !== wordKey) setDismissedAt(undefined);

  const { note, groups, show } = token === undefined || disabled ? NO_MENU : buildMenu(commands, token.query, { draft, midPrompt: !token.atStart });
  const items = flatItems(groups);
  const open = !composing && show && dismissedAt !== wordKey;
  const found = items.findIndex((item) => item.key === activeKey && !item.disabled);
  const active = found >= 0 ? found : firstEnabled(items);
  const optionId = useCallback((key: string) => `${id}-${key}`, [id]);

  const pick = (index: number) => {
    const item = items[index];
    if (!item || item.disabled || !token) return;
    const edit = pickedEdit(text, token, item);
    setText(edit.text);
    placeCaret(edit.caret);
  };

  const onTextKeyDown = (event: KeyboardEvent<HTMLTextAreaElement>) => {
    // keyCode 229 is how Telex and IBus report a key that belongs to the composition.
    const imeActive = composing || event.nativeEvent.isComposing || event.keyCode === 229;
    if (!open) return;
    const action = menuKeyAction(event.key, imeActive);
    // A menu with no row (a draft before any list) leaves every key but Escape to the prompt: `/command` typed by hand still sends.
    if (action !== "close" && items.length === 0) return;
    if (action === "move") {
      event.preventDefault();
      const next = items[moveActive(items, active, event.key as NavKey)];
      if (next) setActiveKey(next.key);
    } else if (action === "pick") {
      // Rows exist but none can be picked: Enter must not send half a command; Tab then keeps its normal job.
      if (active < 0 && event.key === "Tab") return;
      event.preventDefault();
      pick(active);
    } else if (action === "close") {
      event.preventDefault();
      setDismissedAt(wordKey);
    }
  };

  const menuSlot = open ? (
    <CommandMenu
      id={`${id}-list`}
      note={note}
      groups={groups}
      activeKey={items[active]?.key}
      optionId={optionId}
      onHover={setActiveKey}
      onPick={(key) => pick(items.findIndex((item) => item.key === key))}
    />
  ) : null;

  return {
    open,
    menuSlot,
    onTextKeyDown,
    onComposingChange: setComposing,
    textAria: open
      ? {
          role: "combobox",
          "aria-expanded": true,
          "aria-controls": `${id}-list`,
          "aria-activedescendant": items[active] ? optionId(items[active].key) : undefined,
          "aria-autocomplete": "list",
          "aria-haspopup": "listbox",
        }
      : {},
  };
}
