// The app preferences reads and writes of fugue.appstate.v1 (FUG-148): one
// document under compare-and-swap on a revision.

import type { Client } from "@connectrpc/connect";
import type { AppStateService } from "../../gen/fugue/appstate/v1/appstate_pb";
import { publicCodeOf } from "../rpc/errorDetails";
import { REVISION_CONFLICT_CODE } from "./appStateActions";
import { decodePreferences, encodePreferences, type PreferencesDocument, type PreferencesVM } from "./preferencesModel";
import { classifyWorkspaceError } from "./workspaceMappers";
import { WorkspaceFailure } from "./workspaceTypes";

const decoder = new TextDecoder();
const encoder = new TextEncoder();

export interface PreferencesActions {
  get(): Promise<PreferencesVM>;
  /** Stores `doc` when `expectedRevision` is the stored one; resolves with the new revision. A stale revision rejects as `config_changed`. */
  put(doc: PreferencesDocument, expectedRevision: bigint): Promise<bigint>;
}

export function createPreferencesActions(client: Client<typeof AppStateService>): PreferencesActions {
  return {
    async get() {
      const res = await client.getPreferences({});
      const { document, higherSchema } = decodePreferences(decoder.decode(res.preferences));
      return { ...document, revision: res.revision, higherSchema };
    },
    async put(doc, expectedRevision) {
      try {
        return (await client.putPreferences({ commandId: crypto.randomUUID(), expectedRevision, preferences: encoder.encode(encodePreferences(doc)) }))
          .revision;
      } catch (error) {
        if (publicCodeOf(error) === REVISION_CONFLICT_CODE)
          throw new WorkspaceFailure("config_changed", "The preferences changed elsewhere", REVISION_CONFLICT_CODE);
        throw classifyWorkspaceError(error);
      }
    },
  };
}
