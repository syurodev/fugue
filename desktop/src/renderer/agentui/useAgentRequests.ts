// What a screen does with a request from an agent (agent-ui §5 to §7, FUG-303): it opens a saved item, writes a draft
// into the form (a fresh new one, or the saved item this session opened), or asks first. It never saves, tests, trusts
// or deletes: only the user does, through the form's own buttons. One hook serves every adopting module; a module
// passes its screen id and how to tell that a saved item exists.

import { useEffect, useEffectEvent, useState } from "react";
import { type AgentRequest, type AgentUiEntry, useAgentUiControls, useAgentUiEntry } from "../data";
import { decidePrefill, type PrefillTarget } from "./policy";

/** A draft the editor with this key applies as it mounts. */
export interface AgentApplication {
  readonly request: AgentRequest;
  /** The base key of the editor the draft is for. */
  readonly target: string;
}

export interface AgentAsk {
  readonly request: AgentRequest;
  readonly reason: "dirty" | "existing";
  readonly target: PrefillTarget;
  /** The form the question was asked about: the answer only applies to that form. */
  readonly baseKey: string;
  readonly currentId: string | undefined;
}

export interface AgentRequestParams {
  /** The screen id the host registered, such as `ssh.config`. */
  readonly screen: string;
  readonly workspaceId: string;
  /** The saved items have been read, so a request can name one. */
  readonly ready: boolean;
  /** Whether a saved item with this id is visible here. */
  readonly hasItem: (id: string) => boolean;
  /** The form the draft would land in. */
  readonly target: PrefillTarget;
  /** The saved item of that form, when it is one. */
  readonly currentId: string | undefined;
  /** The form holds changes the user has not saved. */
  readonly unsaved: boolean;
  /** The key of the editor now shown. */
  readonly baseKey: string;
  readonly openItem: (id: string) => void;
  /** Opens a clean new form and returns its key. */
  readonly freshNew: () => string;
}

export interface AgentRequestState {
  readonly entry: AgentUiEntry | undefined;
  readonly ask: AgentAsk | null;
  readonly application: AgentApplication | null;
  /** The user agrees to replace the form with the draft. */
  readonly replace: () => void;
  /** The user keeps the form: the draft is dropped and the session is muted. */
  readonly keep: () => void;
}

export function useAgentRequests(p: AgentRequestParams): AgentRequestState {
  const found = useAgentUiEntry(p.screen);
  const controls = useAgentUiControls();
  const entry = found && found.request.workspaceId === p.workspaceId ? found : undefined;
  const [ask, setAsk] = useState<AgentAsk | null>(null);
  const [applied, setApplied] = useState<AgentApplication | null>(null);
  // The draft belongs to one editor: once another is shown, it is not applied again.
  const application = applied && applied.target === p.baseKey ? applied : null;
  const { baseKey } = p;
  useEffect(() => {
    setApplied((a) => (a && a.target !== baseKey ? null : a));
    // The user went to another form: the question was about the one they left.
    setAsk((a) => (a && a.baseKey !== baseKey ? null : a));
  }, [baseKey]);

  const apply = (request: AgentRequest, target: PrefillTarget) => {
    setApplied({ request, target: target === "existing" ? p.baseKey : p.freshNew() });
  };

  const process = useEffectEvent((seen: AgentRequest) => {
    // Decide on the store as it is now: a second slot of the same screen, or an earlier pass, may have taken it already.
    const live = controls.current(seen.screen);
    if (!live || live.handled || live.request.requestId !== seen.requestId) return;
    const request = live.request;
    controls.handled(request.screen, request.requestId);
    // A request that ran out while no slot could show it is dropped, never applied late (agent-ui §6).
    if (request.expiresAtMs <= controls.now()) {
      controls.dismissBanner(request.screen, request.requestId);
      return;
    }
    if (request.kind === "open") {
      // An open never replaces a form the user is working in.
      if (request.itemId !== "" && p.hasItem(request.itemId) && !p.unsaved) {
        p.openItem(request.itemId);
        controls.rememberOpened(request.screen, request.itemId, request.sessionId);
      }
      return;
    }
    const openedBySession = p.currentId !== undefined && controls.openedBy(request.screen, p.currentId) === request.sessionId;
    if (decidePrefill({ target: p.target, dirty: p.unsaved, openedBySession }) === "apply") apply(request, p.target);
    else setAsk({ request, reason: p.unsaved ? "dirty" : "existing", target: p.target, baseKey: p.baseKey, currentId: p.currentId });
  });
  useEffect(() => {
    if (entry && !entry.handled && p.ready) process(entry.request);
  }, [entry, p.ready]);

  return {
    entry,
    ask,
    application,
    replace: () => {
      // Only for the form the question was about; if the user moved on, a stale button must change nothing.
      if (!ask || ask.baseKey !== p.baseKey) return;
      setAsk(null);
      apply(ask.request, ask.target);
    },
    keep: () => {
      if (!ask) return;
      setAsk(null);
      // The host mutes the session for ten minutes. A failed call only means the next draft is asked about again.
      void controls.mute(ask.request.sessionId, ask.request.screen).catch(() => undefined);
    },
  };
}
