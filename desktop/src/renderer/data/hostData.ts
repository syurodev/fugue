// HostData: the data layer's one object. It owns the query client and the live
// store, wires the connection manager's topic updates into the store, and
// offers the reads and writes the hooks (and tests) call. It has no React in
// it; hooks.ts and HostDataProvider.tsx are the React side.

import { createClient, type Transport } from "@connectrpc/connect";
import { QueryClient } from "@tanstack/react-query";
import { InteractionService } from "../../gen/fugue/interaction/v1/interaction_pb";
import { TranscriptService } from "../../gen/fugue/transcript/v1/transcript_pb";
import { VendorService } from "../../gen/fugue/vendors/v1/vendors_pb";
import { WorkspaceService } from "../../gen/fugue/workspace/v1/workspace_pb";
import type { HostConnectionManager } from "../rpc/hostConnection";
import { type ComposerActions, createComposerActions } from "./composerActions";
import { createInteractionActions, type InteractionActions } from "./interactionActions";
import { createLiveStore, type LiveStore } from "./liveStore";
import { queryKeys } from "./queryKeys";
import { routeTopicUpdate, TOPIC_INTERACTION, transcriptDeltaTopic, transcriptTopic } from "./topicRouter";
import { createTranscriptLoader, type TranscriptLoader } from "./transcriptLoader";

export interface HostDataOptions {
  readonly transport: Transport;
  readonly manager: HostConnectionManager;
  readonly queryClient?: QueryClient;
  /** Called with an update that could not be decoded; the update is skipped. */
  readonly onDecodeError?: (topic: string, error: unknown) => void;
}

export interface HostData {
  readonly queryClient: QueryClient;
  readonly store: LiveStore;
  readonly interactions: InteractionActions;
  readonly transcripts: TranscriptLoader;
  readonly transport: Transport;
  readonly composer: ComposerActions;
  /** Starts feeding the store from the connection manager. Returns the stop function. */
  start(): () => void;
  /**
   * Subscribes to a session's transcript topics while at least one view holds
   * the watch. Returns the release function; the last release removes the
   * session's state, since nothing keeps it current any more.
   */
  watchTranscript(session: string): () => void;
}

export function createQueryClient(): QueryClient {
  return new QueryClient({
    defaultOptions: {
      // Unary reads fail fast: the connection manager owns reconnecting, and the
      // views show the error and let the user retry.
      queries: { retry: false, refetchOnWindowFocus: false },
      mutations: { retry: false },
    },
  });
}

export function createHostData({ transport, manager, queryClient = createQueryClient(), onDecodeError }: HostDataOptions): HostData {
  const store = createLiveStore();
  const refreshPending = () => void queryClient.invalidateQueries({ queryKey: queryKeys.pendingInteractions });
  const interactions = createInteractionActions({ client: createClient(InteractionService, transport), store, refresh: refreshPending });
  const transcripts = createTranscriptLoader({ client: createClient(TranscriptService, transport), store, queryClient });
  const composer = createComposerActions({ vendors: createClient(VendorService, transport), workspaces: createClient(WorkspaceService, transport) });
  const watches = new Map<string, number>();

  const hooks = {
    transcriptSnapshotApplied: (session: string) => void transcripts.loadNewest(session),
    interactionsResynced: refreshPending,
    decodeFailed: (topic: string, error: unknown) => onDecodeError?.(topic, error),
  };

  return {
    queryClient,
    store,
    interactions,
    transcripts,
    transport,
    composer,

    start() {
      manager.addTopic(TOPIC_INTERACTION);
      const stopUpdates = manager.onTopicUpdate((update) => routeTopicUpdate(update, store, hooks));
      const stopState = manager.onStateChange((state) => {
        if (state.state !== "connected" || state.incarnationId === store.getState().incarnationId) return;
        // A different host process: everything held belongs to the old one. The
        // topics resubscribe from fresh snapshots and the pages are read again.
        const first = store.getState().incarnationId === null;
        if (!first) manager.forgetCursors();
        store.getState().resetAll(state.incarnationId);
        if (!first) {
          queryClient.removeQueries({ queryKey: ["transcript"] });
          refreshPending();
        }
      });
      return () => {
        stopUpdates();
        stopState();
        manager.removeTopic(TOPIC_INTERACTION);
      };
    },

    watchTranscript(session) {
      const held = watches.get(session) ?? 0;
      watches.set(session, held + 1);
      if (held === 0) {
        manager.addTopic(transcriptTopic(session));
        manager.addTopic(transcriptDeltaTopic(session));
      }
      let released = false;
      return () => {
        if (released) return;
        released = true;
        const left = (watches.get(session) ?? 1) - 1;
        if (left > 0) {
          watches.set(session, left);
          return;
        }
        watches.delete(session);
        manager.removeTopic(transcriptTopic(session));
        manager.removeTopic(transcriptDeltaTopic(session));
        store.getState().transcriptReleased(session);
      };
    },
  };
}
