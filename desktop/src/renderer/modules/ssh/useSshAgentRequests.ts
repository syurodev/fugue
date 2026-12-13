// What the SSH screen does with a request from an agent (agent-ui §5 to §7, FUG-303). It opens a saved item, writes a
// draft into the form (a fresh new one, or the saved item this session opened), or asks first. It never saves, tests,
// trusts or deletes: only the user does, through the form's own buttons.

import { useEffect, useEffectEvent, useState } from "react";
import { decidePrefill, type PrefillTarget } from "../../agentui";
import { type AgentRequest, type AgentUiEntry, type SshConfigVM, useAgentUiControls, useAgentUiEntry } from "../../data";

export const SSH_SCREEN = "ssh.config";

/** A draft the editor with this key applies as it mounts. */
export interface SshAgentApplication {
  readonly request: AgentRequest;
  /** The base key of the editor the draft is for. */
  readonly target: string;
}

export interface SshAgentAsk {
  readonly request: AgentRequest;
  readonly reason: "dirty" | "existing";
  readonly target: PrefillTarget;
}

export interface SshAgentParams {
  readonly workspaceId: string;
  /** The saved configurations have been read, so a request can name one. */
  readonly ready: boolean;
  readonly configs: readonly SshConfigVM[];
  /** The form the draft would land in. */
  readonly target: PrefillTarget;
  /** The saved configuration of that form, when it is one. */
  readonly currentId: string | undefined;
  /** The form holds changes the user has not saved. */
  readonly unsaved: boolean;
  /** The key of the editor now shown. */
  readonly baseKey: string;
  readonly openItem: (id: string) => void;
  /** Opens a clean new form and returns its key. */
  readonly freshNew: () => string;
}

export interface SshAgentState {
  readonly entry: AgentUiEntry | undefined;
  readonly ask: SshAgentAsk | null;
  readonly application: SshAgentApplication | null;
  /** The user agrees to replace the form with the draft. */
  readonly replace: () => void;
  /** The user keeps the form: the draft is dropped and the session is muted. */
  readonly keep: () => void;
}

export function useSshAgentRequests(p: SshAgentParams): SshAgentState {
  const found = useAgentUiEntry(SSH_SCREEN);
  const controls = useAgentUiControls();
  const entry = found && found.request.workspaceId === p.workspaceId ? found : undefined;
  const [ask, setAsk] = useState<SshAgentAsk | null>(null);
  const [applied, setApplied] = useState<SshAgentApplication | null>(null);
  // The draft belongs to one editor: once another is shown, it is not applied again.
  const application = applied && applied.target === p.baseKey ? applied : null;
  const { baseKey } = p;
  useEffect(() => {
    setApplied((a) => (a && a.target !== baseKey ? null : a));
  }, [baseKey]);

  const apply = (request: AgentRequest, target: PrefillTarget) => {
    setApplied({ request, target: target === "existing" ? p.baseKey : p.freshNew() });
  };

  const process = useEffectEvent((request: AgentRequest) => {
    controls.handled(request.screen, request.requestId);
    if (request.kind === "open") {
      // An open never replaces a form the user is working in.
      const item = request.itemId === "" ? undefined : p.configs.find((c) => c.id === request.itemId);
      if (item && !p.unsaved) {
        p.openItem(item.id);
        controls.rememberOpened(request.screen, item.id, request.sessionId);
      }
      return;
    }
    const openedBySession = p.currentId !== undefined && controls.openedBy(request.screen, p.currentId) === request.sessionId;
    if (decidePrefill({ target: p.target, dirty: p.unsaved, openedBySession }) === "apply") apply(request, p.target);
    else setAsk({ request, reason: p.unsaved ? "dirty" : "existing", target: p.target });
  });
  useEffect(() => {
    if (entry && !entry.handled && p.ready) process(entry.request);
  }, [entry, p.ready]);

  return {
    entry,
    ask,
    application,
    replace: () => {
      if (!ask) return;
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
