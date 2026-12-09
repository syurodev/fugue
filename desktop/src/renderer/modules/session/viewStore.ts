// What the user chose to open or close, kept per row so it survives a row
// leaving the virtualized window and coming back. View state only: it is never
// written to the live store. A choice the user made always wins over the
// automatic one (a running group opens by itself, a finished one closes).

import { useCallback } from "react";
import { create } from "zustand";
import type { DraftAttachment } from "./composer/attachmentModel";
import { loadPersistedDrafts, savePersistedDrafts } from "./composer/draftStorage";
import type { QueuedPrompt } from "./composer/steerQueueModel";

interface ViewState {
  readonly open: Readonly<Record<string, boolean>>;
  readonly drafts: Readonly<Record<string, string>>;
  readonly draftAttachments: Readonly<Record<string, readonly DraftAttachment[]>>;
  readonly queuedPrompts: Readonly<Record<string, readonly QueuedPrompt[]>>;
  /** The row of an item a control outside the transcript asked to scroll to, per session; `nonce` makes a repeat request count. */
  readonly jumps: Readonly<Record<string, { readonly itemId: string; readonly nonce: number }>>;
  readonly jumpSeq: number;
  setOpen(key: string, open: boolean): void;
  requestJump(sessionId: string, itemId: string): void;
  consumeJump(sessionId: string, nonce: number): void;
  setDraft(key: string, text: string): void;
  setDraftAttachments(key: string, attachments: readonly DraftAttachment[]): void;
  setQueuedPrompts(key: string, items: readonly QueuedPrompt[]): void;
}

export const useViewStore = create<ViewState>()((set) => ({
  open: {},
  drafts: loadPersistedDrafts(),
  draftAttachments: {},
  queuedPrompts: {},
  jumps: {},
  jumpSeq: 0,
  setOpen: (key, open) => set((s) => ({ open: { ...s.open, [key]: open } })),
  requestJump: (sessionId, itemId) =>
    set((s) => {
      const nonce = s.jumpSeq + 1;
      return { jumpSeq: nonce, jumps: { ...s.jumps, [sessionId]: { itemId, nonce } } };
    }),
  consumeJump: (sessionId, nonce) =>
    set((s) => {
      if (s.jumps[sessionId]?.nonce !== nonce) return s;
      const { [sessionId]: _gone, ...rest } = s.jumps;
      return { jumps: rest };
    }),
  setDraft: (key, text) =>
    set((s) => {
      // An empty draft is no draft: nothing is kept for it.
      const { [key]: _gone, ...rest } = s.drafts;
      const drafts = text === "" ? rest : { ...rest, [key]: text };
      savePersistedDrafts(drafts);
      return { drafts };
    }),
  setDraftAttachments: (key, attachments) =>
    set((s) => {
      const { [key]: _gone, ...rest } = s.draftAttachments;
      return { draftAttachments: attachments.length === 0 ? rest : { ...rest, [key]: attachments } };
    }),
  setQueuedPrompts: (key, items) =>
    set((s) => {
      const { [key]: _gone, ...rest } = s.queuedPrompts;
      return { queuedPrompts: items.length === 0 ? rest : { ...rest, [key]: items } };
    }),
}));

const EMPTY_ATTACHMENTS: readonly DraftAttachment[] = [];
const EMPTY_QUEUE: readonly QueuedPrompt[] = [];

/** Queued follow-up prompts for one session while a turn is running. */
export function useQueuedPrompts(key: string): [readonly QueuedPrompt[], (items: readonly QueuedPrompt[]) => void] {
  const items = useViewStore((s) => s.queuedPrompts[key] ?? EMPTY_QUEUE);
  const setQueuedPrompts = useViewStore((s) => s.setQueuedPrompts);
  const update = useCallback((next: readonly QueuedPrompt[]) => setQueuedPrompts(key, next), [key, setQueuedPrompts]);
  return [items, update];
}

/** The unsent attachments of one session's composer, kept while the slot shows something else and comes back. */
export function useDraftAttachments(key?: string): [readonly DraftAttachment[], (attachments: readonly DraftAttachment[]) => void] {
  const attachments = useViewStore((s) => (key !== undefined ? (s.draftAttachments[key] ?? EMPTY_ATTACHMENTS) : EMPTY_ATTACHMENTS));
  const setDraftAttachments = useViewStore((s) => s.setDraftAttachments);
  const update = useCallback(
    (next: readonly DraftAttachment[]) => {
      if (key !== undefined) setDraftAttachments(key, next);
    },
    [key, setDraftAttachments],
  );
  return [attachments, update];
}

/** The unsent text of one session's composer, kept while the slot shows something else and comes back. */
export function useDraftText(key: string): [string, (text: string) => void] {
  const text = useViewStore((s) => s.drafts[key] ?? "");
  const setDraft = useViewStore((s) => s.setDraft);
  const update = useCallback((next: string) => setDraft(key, next), [key, setDraft]);
  return [text, update];
}

/** The user's choice for a row, or `automatic` while there is none, and the setter. */
export function useOpenState(key: string, automatic: boolean): [boolean, (open: boolean) => void] {
  const chosen = useViewStore((s) => s.open[key]);
  const setOpen = useViewStore((s) => s.setOpen);
  return [chosen ?? automatic, (open) => setOpen(key, open)];
}
