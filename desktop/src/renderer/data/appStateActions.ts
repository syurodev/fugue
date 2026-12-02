// The window layout reads and writes of fugue.appstate.v1. The host stores the
// layout document verbatim; this file only moves its bytes (as text) and the
// CAS revision.

import type { Client } from "@connectrpc/connect";
import type { AppStateService } from "../../gen/fugue/appstate/v1/appstate_pb";
import { publicCodeOf } from "../rpc/errorDetails";

export interface SavedWindowVM {
  readonly windowId: string;
  /** The CAS token the next PutWindow expects. */
  readonly revision: bigint;
  /** The layout document as the app wrote it (JSON text). */
  readonly layout: string;
  readonly updatedAtMs: number;
}

export interface AppStateActions {
  listWindows(): Promise<readonly SavedWindowVM[]>;
  /** Stores the layout under CAS (`expectedRevision` 0 creates the window) and resolves with the new revision. */
  putWindow(windowId: string, expectedRevision: bigint, layout: string): Promise<bigint>;
}

/** The host's public code for a PutWindow whose expected revision is not the stored one. */
export const REVISION_CONFLICT_CODE = "appstate.revision_conflict";

export function isRevisionConflict(error: unknown): boolean {
  return publicCodeOf(error) === REVISION_CONFLICT_CODE;
}

const encoder = new TextEncoder();
const decoder = new TextDecoder();

export function createAppStateActions(client: Client<typeof AppStateService>): AppStateActions {
  return {
    async listWindows() {
      const res = await client.listWindows({});
      return res.windows.map((w) => ({
        windowId: w.windowId,
        revision: w.revision,
        layout: decoder.decode(w.layout),
        updatedAtMs: w.updatedAt ? Number(w.updatedAt.seconds) * 1000 + Math.floor(w.updatedAt.nanos / 1e6) : 0,
      }));
    },
    async putWindow(windowId, expectedRevision, layout) {
      const res = await client.putWindow({ commandId: crypto.randomUUID(), windowId, expectedRevision, layout: encoder.encode(layout) });
      return res.revision;
    },
  };
}
