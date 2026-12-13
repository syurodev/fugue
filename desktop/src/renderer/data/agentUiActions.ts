// The one host call of "the agent drives the app" that the desktop makes (FUG-303): muting a session after the user
// declined its draft. Opening a screen and filling a form are local; nothing here saves, tests, trusts or deletes.

import { create } from "@bufbuild/protobuf";
import type { Client } from "@connectrpc/connect";
import { MuteUISessionRequestSchema, type UiActionsService } from "../../gen/fugue/uiactions/v1/uiactions_pb";

export interface AgentUiCalls {
  /** Silences one screen for one agent session; the host keeps the mute for ten minutes. */
  mute(sessionId: string, screen: string): Promise<void>;
}

export function createAgentUiActions(client: Client<typeof UiActionsService>): AgentUiCalls {
  return {
    async mute(sessionId, screen) {
      await client.muteUISession(create(MuteUISessionRequestSchema, { sessionId, screen }));
    },
  };
}
