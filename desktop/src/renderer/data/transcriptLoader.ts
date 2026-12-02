// Transcript page reads and item detail reads. Pages are keyset pages on
// `sequence` (before_sequence = the smallest page sequence held, never an
// offset). The reads go through the query client so identical in-flight reads
// share one request; their results go straight into the live store, so the
// query cache holds no second copy of a page.

import type { Client } from "@connectrpc/connect";
import type { QueryClient } from "@tanstack/react-query";
import type { TranscriptService } from "../../gen/fugue/transcript/v1/transcript_pb";
import { expandView } from "./detailView";
import type { LiveStore } from "./liveStore";
import { entryFromProto } from "./mappers";
import { queryKeys } from "./queryKeys";
import type { TranscriptDetailVM, TranscriptItemVM, TranscriptPageVM } from "./types";

/** The newest page's item count, the host's default. The host caps a page at 500. */
export const PAGE_LIMIT = 200;

/** Options for `useQuery` and `queryClient.fetchQuery`. */
export interface DetailQuery {
  readonly queryKey: readonly unknown[];
  readonly queryFn: (context: { signal: AbortSignal }) => Promise<TranscriptDetailVM>;
  readonly staleTime: number;
}

export interface TranscriptLoader {
  /** Reads the newest page unless it is loaded or loading. */
  loadNewest(session: string): Promise<void>;
  /** Reads the next older page unless there is none or one is loading. */
  loadOlder(session: string): Promise<void>;
  /**
   * The query that reads an item's full detail, cached by (session, item,
   * revision). Run it with `useQuery` (enabled on demand) or `queryClient.fetchQuery`.
   */
  detailQuery(session: string, item: TranscriptItemVM): DetailQuery;
}

interface Deps {
  readonly client: Client<typeof TranscriptService>;
  readonly store: LiveStore;
  readonly queryClient: QueryClient;
}

const messageOf = (error: unknown): string => (error instanceof Error ? error.message : String(error));

export function createTranscriptLoader({ client, store, queryClient }: Deps): TranscriptLoader {
  async function load(session: string, scope: "newest" | "older"): Promise<void> {
    const ticket = store.getState().beginPage(session, scope);
    if (!ticket) return;
    try {
      const page = await queryClient.fetchQuery<TranscriptPageVM>({
        queryKey: queryKeys.transcriptPage(session, ticket.before, PAGE_LIMIT, ticket.generation),
        queryFn: async ({ signal }) => {
          const res = await client.transcriptPage({ sessionId: session, beforeSequence: BigInt(ticket.before), limit: PAGE_LIMIT }, { signal });
          return { items: res.entries.map(entryFromProto), hasMore: res.hasMore };
        },
        gcTime: 0,
        staleTime: 0,
      });
      store.getState().finishPage(session, ticket.generation, scope, page);
    } catch (error) {
      store.getState().failPage(session, ticket.generation, scope, messageOf(error));
    }
  }

  return {
    loadNewest: (session) => load(session, "newest"),
    loadOlder: (session) => load(session, "older"),
    detailQuery: (session, item) => ({
      queryKey: queryKeys.transcriptDetail(session, item.id, item.revision),
      queryFn: async ({ signal }) => {
        const res = await client.transcriptItem({ sessionId: session, itemId: item.id }, { signal });
        const entry = res.item?.entry ? entryFromProto(res.item.entry) : item;
        const content = res.item && res.item.contentJson.byteLength > 0 ? (JSON.parse(new TextDecoder().decode(res.item.contentJson)) as unknown) : null;
        return { item: entry, content, view: expandView(entry.kind, content, entry.view) };
      },
      staleTime: Number.POSITIVE_INFINITY,
    }),
  };
}
