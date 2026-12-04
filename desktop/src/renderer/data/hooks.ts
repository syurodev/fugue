// The hooks views build on. Each one is a thin read of the live store (or a
// query on the shared query client); the logic is in HostData and the models.

import { type UseMutationResult, useMutation, useQuery } from "@tanstack/react-query";
import { useEffect } from "react";
import { useStore } from "zustand";
import { useHostData } from "./HostDataProvider";
import { transcriptOf } from "./liveStore";
import { queryKeys } from "./queryKeys";
import type {
  AnswerInteractionError,
  AnswerInteractionInput,
  AnswerInteractionResult,
  PendingInteractionVM,
  TranscriptDetailVM,
  TranscriptItemVM,
  TranscriptLoadError,
} from "./types";

export interface PendingInteractions {
  /** Pending requests in arrival order, for every session or only `sessionId`. */
  readonly items: readonly PendingInteractionVM[];
  /** The first read of the pending requests has not finished. */
  readonly isLoading: boolean;
  readonly error: Error | null;
  readonly refetch: () => void;
}

/**
 * The pending approvals, selections and questions: ListPending seeds the
 * shared state, live `interaction` events keep it current. Every caller reads
 * the same state, so an answer given anywhere disappears everywhere.
 */
export function usePendingInteractions(filter: { readonly sessionId?: string } = {}): PendingInteractions {
  const data = useHostData();
  const query = useQuery({
    queryKey: queryKeys.pendingInteractions,
    queryFn: async () => {
      await data.interactions.listPending();
      return true;
    },
    // The topic keeps the state current; a resync invalidates this read.
    staleTime: Number.POSITIVE_INFINITY,
  });
  const all = useStore(data.store, (s) => s.interactions.items);
  const hasSnapshot = useStore(data.store, (s) => s.interactions.hasSnapshot);
  const items = filter.sessionId === undefined ? all : all.filter((r) => r.sessionId === filter.sessionId);
  return { items, isLoading: query.isPending && !hasSnapshot, error: query.error, refetch: () => void query.refetch() };
}

/** Answers a pending request. The error is an `AnswerInteractionError` (already answered, expired, ...). */
export function useAnswerInteraction(): UseMutationResult<AnswerInteractionResult, AnswerInteractionError, AnswerInteractionInput> {
  const data = useHostData();
  return useMutation<AnswerInteractionResult, AnswerInteractionError, AnswerInteractionInput>({
    mutationFn: (input) => data.interactions.answer(input),
  });
}

export interface UseTranscriptResult {
  /** Paged history and live items in one list, sorted by sequence. */
  readonly items: readonly TranscriptItemVM[];
  /** Older items remain on the host. */
  readonly hasOlder: boolean;
  readonly isLoadingOlder: boolean;
  /** Reads the next older page; does nothing while one is loading or when there is none. */
  readonly loadOlder: () => void;
  /** The newest page has not arrived yet. */
  readonly isLoading: boolean;
  /** The last failed read; cleared by the next attempt. */
  readonly error: TranscriptLoadError | null;
  /** Retries the newest page after it failed. */
  readonly reload: () => void;
  readonly sessionState: string;
  readonly contentLocked: boolean;
  /** Ids of items that arrived through a live event (not a page or snapshot) since the last reset. */
  readonly liveIds: readonly string[];
}

/** One session's transcript. Mounting it subscribes to the session's topics; unmounting the last view of the session drops its state. */
export function useTranscript(sessionId: string): UseTranscriptResult {
  const data = useHostData();
  useEffect(() => data.watchTranscript(sessionId), [data, sessionId]);
  const state = useStore(data.store, (s) => transcriptOf(s, sessionId));
  return {
    items: state.items,
    hasOlder: state.newestLoaded && state.hasMore,
    isLoadingOlder: state.loadingOlder,
    loadOlder: () => void data.transcripts.loadOlder(sessionId),
    isLoading: !state.newestLoaded && state.error === null,
    error: state.error,
    reload: () => void data.transcripts.loadNewest(sessionId),
    sessionState: state.sessionState,
    contentLocked: state.contentLocked,
    liveIds: state.liveIds,
  };
}

/** An item's full detail (untruncated text), read when `enabled` and cached by (session, item, revision). */
export function useTranscriptItemDetail(
  sessionId: string,
  item: TranscriptItemVM,
  enabled: boolean,
): { detail: TranscriptDetailVM | undefined; isLoading: boolean; error: Error | null } {
  const data = useHostData();
  const query = useQuery({ ...data.transcripts.detailQuery(sessionId, item), enabled: enabled && !item.provisional });
  return { detail: query.data, isLoading: query.isFetching, error: query.error };
}
