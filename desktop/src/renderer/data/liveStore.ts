// The live store: one Zustand store holding everything the host pushes or the
// views read twice. Topic snapshots and events, page reads and answers all
// change it through the actions below, so every consumer sees one state. The
// state transitions themselves are the pure functions in interactionsModel.ts
// and transcriptModel.ts.

import { createStore, type StoreApi } from "zustand/vanilla";
import * as accounts from "./accountsModel";
import * as interactions from "./interactionsModel";
import * as transcripts from "./transcriptModel";
import type { PendingInteractionVM, TranscriptDeltaVM, TranscriptItemVM, TranscriptSnapshotVM, TranscriptStateVM } from "./types";

export interface LiveActions {
  /** A new host incarnation: drop everything; topic snapshots and page reads refill it. */
  resetAll(incarnationId: string): void;

  accountsSnapshot(incarnation: string, list: readonly accounts.AccountVM[]): void;
  accountsQuotaChanged(account: accounts.AccountVM): void;
  accountsLoginSnapshot(incarnation: string, logins: readonly accounts.LoginProgressVM[]): void;
  accountsLoginProgress(progress: accounts.LoginProgressVM): void;
  accountsDropped(): void;
  accountsBeginCheck(vendors?: readonly string[]): void;
  accountsFinishCheck(vendors: readonly string[] | undefined, result: { readonly accounts?: readonly accounts.AccountVM[]; readonly error?: string }): void;
  accountsListError(error: string | null): void;
  accountsBeginStartLogin(vendor: string): void;
  accountsFinishStartLogin(vendor: string, outcome: { readonly loginId?: string; readonly error?: accounts.LoginRpcFailure }): void;
  accountsBeginCancelLogin(vendor: string): void;
  accountsFinishCancelLogin(vendor: string, error?: accounts.LoginRpcFailure): void;
  accountsBeginSubmitLoginCode(vendor: string, freshCommandId: string): string;
  accountsFinishSubmitLoginCode(vendor: string, error?: accounts.LoginRpcFailure): void;
  accountsDismissLogin(vendor: string): void;

  interactionSnapshot(incarnation: string, sequence: number, requests: readonly PendingInteractionVM[]): void;
  interactionRequested(sequence: number, request: PendingInteractionVM): void;
  interactionResolved(sequence: number, requestId: string): void;
  /** The request is no longer pending (answered here, already answered, expired). */
  interactionRemoved(requestId: string): void;
  /** The `interaction` topic must resync; the state is stale until its snapshot arrives. */
  interactionDropped(): void;

  transcriptSnapshot(session: string, snapshot: TranscriptSnapshotVM): void;
  transcriptItem(session: string, sequence: number, item: TranscriptItemVM): void;
  transcriptState(session: string, sequence: number, event: TranscriptStateVM): void;
  transcriptDelta(session: string, sequence: number, delta: TranscriptDeltaVM): void;
  transcriptDropped(session: string): void;
  /** Nothing watches the session any more: its state goes, and so does any page read still in flight for it. */
  transcriptReleased(session: string): void;

  /**
   * Starts a page read when the state allows one and returns the generation to
   * finish it with, or null when it must not start: the newest page is read
   * once per generation, and never two older pages at once.
   */
  beginPage(session: string, scope: "newest" | "older"): { generation: number; before: number } | null;
  /** Applies a finished page read; a page of an older generation is discarded. */
  finishPage(session: string, generation: number, scope: "newest" | "older", page: { items: readonly TranscriptItemVM[]; hasMore: boolean }): void;
  failPage(session: string, generation: number, scope: "newest" | "older", message: string): void;
}

export interface LiveState extends LiveActions {
  readonly incarnationId: string | null;
  readonly accounts: accounts.AccountsState;
  readonly interactions: interactions.InteractionsState;
  readonly transcripts: Readonly<Record<string, transcripts.TranscriptSessionState>>;
}

export type LiveStore = StoreApi<LiveState>;

export const transcriptOf = (state: LiveState, session: string): transcripts.TranscriptSessionState =>
  state.transcripts[session] ?? transcripts.EMPTY_TRANSCRIPT;

export function createLiveStore(): LiveStore {
  // Every reset takes a generation from this one counter, so a page read that
  // started for a session before it was released can never match the
  // generation of the same session watched again.
  let generations = 0;
  const nextGeneration = (): number => ++generations;
  return createStore<LiveState>()((set, get) => {
    const updateSession = (session: string, change: (s: transcripts.TranscriptSessionState) => transcripts.TranscriptSessionState): void => {
      const held = transcriptOf(get(), session);
      const next = change(held);
      if (next !== held) set((s) => ({ transcripts: { ...s.transcripts, [session]: next } }));
    };
    const updateAccounts = (change: (s: accounts.AccountsState) => accounts.AccountsState): void => {
      const held = get().accounts;
      const next = change(held);
      if (next !== held) set({ accounts: next });
    };
    const updateInteractions = (change: (s: interactions.InteractionsState) => interactions.InteractionsState): void => {
      const held = get().interactions;
      const next = change(held);
      if (next !== held) set({ interactions: next });
    };

    return {
      incarnationId: null,
      accounts: accounts.EMPTY_ACCOUNTS,
      interactions: interactions.EMPTY_INTERACTIONS,
      transcripts: {},

      resetAll(incarnationId) {
        set((s) => ({
          incarnationId,
          accounts: { ...accounts.EMPTY_ACCOUNTS, incarnation: incarnationId },
          interactions: interactions.EMPTY_INTERACTIONS,
          transcripts: Object.fromEntries(Object.entries(s.transcripts).map(([id, t]) => [id, transcripts.dropState(t, nextGeneration())])),
        }));
      },

      accountsSnapshot: (incarnation, list) => updateAccounts((s) => accounts.applyAccountsSnapshot(s, incarnation, list)),
      accountsQuotaChanged: (account) => updateAccounts((s) => accounts.applyQuotaAccountChanged(s, account)),
      accountsLoginSnapshot: (incarnation, logins) => updateAccounts((s) => accounts.applyLoginSnapshot(s, incarnation, logins)),
      accountsLoginProgress: (progress) => updateAccounts((s) => accounts.applyLoginProgress(s, progress)),
      accountsDropped: () => updateAccounts((s) => ({ ...accounts.EMPTY_ACCOUNTS, incarnation: s.incarnation })),
      accountsBeginCheck: (vendors) => updateAccounts((s) => accounts.beginCheckAccounts(s, vendors)),
      accountsFinishCheck: (vendors, result) => updateAccounts((s) => accounts.finishCheckAccounts(s, vendors, result)),
      accountsListError: (error) => updateAccounts((s) => accounts.setAccountsListError(s, error)),
      accountsBeginStartLogin: (vendor) => updateAccounts((s) => accounts.beginStartLogin(s, vendor)),
      accountsFinishStartLogin: (vendor, outcome) => updateAccounts((s) => accounts.applyStartLoginResult(s, vendor, outcome)),
      accountsBeginCancelLogin: (vendor) => updateAccounts((s) => accounts.beginCancelLogin(s, vendor)),
      accountsFinishCancelLogin: (vendor, error) => updateAccounts((s) => accounts.applyCancelLoginResult(s, vendor, error)),
      accountsBeginSubmitLoginCode(vendor, freshCommandId) {
        const { state, commandId } = accounts.beginSubmitLoginCode(get().accounts, vendor, freshCommandId);
        if (state !== get().accounts) set({ accounts: state });
        return commandId;
      },
      accountsFinishSubmitLoginCode: (vendor, error) => updateAccounts((s) => accounts.applySubmitLoginCodeResult(s, vendor, error)),
      accountsDismissLogin: (vendor) => updateAccounts((s) => accounts.dismissLogin(s, vendor)),

      interactionSnapshot: (incarnation, sequence, requests) => updateInteractions((s) => interactions.applySnapshot(s, incarnation, sequence, requests)),
      interactionRequested: (sequence, request) => updateInteractions((s) => interactions.applyRequested(s, sequence, request)),
      interactionResolved: (sequence, requestId) => updateInteractions((s) => interactions.applyResolved(s, sequence, requestId)),
      interactionRemoved: (requestId) => updateInteractions((s) => interactions.removeRequest(s, requestId)),
      interactionDropped: () => updateInteractions(() => interactions.EMPTY_INTERACTIONS),

      transcriptSnapshot: (session, snapshot) => updateSession(session, (s) => transcripts.applySnapshot(s, snapshot, nextGeneration())),
      transcriptItem: (session, sequence, item) => updateSession(session, (s) => transcripts.applyItemEvent(s, sequence, item)),
      transcriptState: (session, sequence, event) => updateSession(session, (s) => transcripts.applyStateEvent(s, sequence, event)),
      transcriptDelta: (session, sequence, delta) => updateSession(session, (s) => transcripts.applyDelta(s, sequence, delta)),
      transcriptDropped: (session) => updateSession(session, (s) => transcripts.dropState(s, nextGeneration())),
      transcriptReleased: (session) =>
        set((s) => {
          if (!(session in s.transcripts)) return s;
          const { [session]: _released, ...rest } = s.transcripts;
          return { transcripts: rest };
        }),

      beginPage(session, scope) {
        const known = session in get().transcripts;
        const held = known ? transcriptOf(get(), session) : { ...transcriptOf(get(), session), generation: nextGeneration() };
        if (scope === "newest") {
          if (held.newestLoaded || held.loadingNewest) return null;
          set((s) => ({ transcripts: { ...s.transcripts, [session]: { ...held, loadingNewest: true, error: null } } }));
          return { generation: held.generation, before: 0 };
        }
        if (!held.newestLoaded || !held.hasMore || held.loadingOlder || held.pageFloor === null) return null;
        set((s) => ({ transcripts: { ...s.transcripts, [session]: { ...held, loadingOlder: true, error: null } } }));
        return { generation: held.generation, before: held.pageFloor };
      },
      finishPage: (session, generation, scope, page) => updateSession(session, (s) => transcripts.applyPage(s, generation, scope, page)),
      failPage: (session, generation, scope, message) => updateSession(session, (s) => transcripts.applyPageFailure(s, generation, scope, message)),
    };
  });
}
