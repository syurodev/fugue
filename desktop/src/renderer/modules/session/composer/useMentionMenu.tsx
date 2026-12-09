import { type KeyboardEvent, type ReactNode, useCallback, useId, useMemo, useState } from "react";
import type { PromptComposerProps } from "../../../../kit";
import { useWorkspaceDir } from "../../../data";
import { menuKeyAction, type NavKey } from "./commandMenuModel";
import { MentionMenu } from "./MentionMenu";
import { type MentionToken, pickedMentionEdit, rankMentionEntries, splitMentionQuery } from "./mentionMenuModel";

export interface MentionMenuInput {
  readonly text: string;
  readonly token: MentionToken | undefined;
  readonly placeCaret: (at: number) => void;
  readonly setText: (text: string) => void;
  readonly workspaceId: string;
  readonly rootName: string;
  readonly disabled?: boolean;
}

export interface MentionMenuResult {
  readonly open: boolean;
  readonly menuSlot: ReactNode;
  readonly onTextKeyDown: (event: KeyboardEvent<HTMLTextAreaElement>) => void;
  readonly onComposingChange: (composing: boolean) => void;
  readonly textAria: NonNullable<PromptComposerProps["textAria"]>;
}

/**
 * `@` mention file & folder picker hook: opens when a `@query` word is under the caret,
 * queries `ListWorkspaceDir` for the active directory prefix, fuzzy-ranks entries, and handles
 * keyboard navigation while keeping focus and IME composition in the textarea.
 */
export function useMentionMenu({ text, token, placeCaret, setText, workspaceId, rootName, disabled = false }: MentionMenuInput): MentionMenuResult {
  const id = useId();
  const [composing, setComposing] = useState(false);
  const [dismissedAt, setDismissedAt] = useState<string | undefined>();
  const [activeKey, setActiveKey] = useState<string | undefined>();
  const wordKey = token ? `${token.start}:${text}` : undefined;

  if (dismissedAt !== undefined && dismissedAt !== wordKey) {
    setDismissedAt(undefined);
  }

  const { dirPath, needle } = token ? splitMentionQuery(token.query) : { dirPath: "", needle: "" };
  const canQuery = token !== undefined && !disabled && !composing && dismissedAt !== wordKey && workspaceId !== "" && rootName !== "";
  const dirRead = useWorkspaceDir(workspaceId, rootName, dirPath, canQuery);

  const items = useMemo(() => (canQuery && dirRead.data ? rankMentionEntries(dirRead.data, dirPath, needle) : []), [canQuery, dirRead.data, dirPath, needle]);

  const open = canQuery;
  const found = items.findIndex((item) => item.key === activeKey);
  const active = found >= 0 ? found : items.length > 0 ? 0 : -1;
  const optionId = useCallback((key: string) => `${id}-${key}`, [id]);

  const pick = (index: number) => {
    const item = items[index];
    if (!item || !token) return;
    const edit = pickedMentionEdit(text, token, item);
    setText(edit.text);
    placeCaret(edit.caret);
  };

  const onTextKeyDown = (event: KeyboardEvent<HTMLTextAreaElement>) => {
    const imeActive = composing || event.nativeEvent.isComposing || event.keyCode === 229;
    if (!open) return;
    const action = menuKeyAction(event.key, imeActive);
    if (action !== "close" && items.length === 0) return;
    if (action === "move") {
      event.preventDefault();
      if (items.length === 0) return;
      const key = event.key as NavKey;
      let nextIdx = active;
      if (key === "ArrowDown") nextIdx = (active + 1) % items.length;
      else if (key === "ArrowUp") nextIdx = (active - 1 + items.length) % items.length;
      else if (key === "Home") nextIdx = 0;
      else if (key === "End") nextIdx = items.length - 1;
      const next = items[nextIdx];
      if (next) setActiveKey(next.key);
    } else if (action === "pick") {
      if (active < 0 && event.key === "Tab") return;
      event.preventDefault();
      pick(active);
    } else if (action === "close") {
      event.preventDefault();
      setDismissedAt(wordKey);
    }
  };

  const menuSlot = open ? (
    <MentionMenu
      id={`${id}-list`}
      dirPath={dirPath}
      items={items}
      loading={dirRead.isLoading}
      error={Boolean(dirRead.error)}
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
