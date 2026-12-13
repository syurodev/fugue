// The banner of a screen an agent opened (agent-ui UIA-09, UIA-20). The frame is fixed Fugue text; the only thing
// that comes from outside is the session label, which the host builds, and which is cut and made visible here
// before it is shown as plain text. The banner stays until the user dismisses it.

import { Bot } from "lucide-react";
import { useState } from "react";
import { Banner, Button } from "../../kit";
import { type AgentUiEntry, useAgentUiControls, visibleText } from "../data";

/** The host cuts the label at 40 runes; the desktop does not rely on it. */
export const SESSION_LABEL_MAX = 40;

export function AgentBanner({ entry }: { readonly entry: AgentUiEntry | undefined }) {
  const controls = useAgentUiControls();
  const [muting, setMuting] = useState(false);
  const [muteFailed, setMuteFailed] = useState(false);
  if (!entry?.bannerOpen) return null;
  const { screen, requestId, sessionId, sessionLabel } = entry.request;

  const mute = async () => {
    setMuting(true);
    setMuteFailed(false);
    try {
      await controls.mute(sessionId, screen);
      controls.dismissBanner(screen, requestId);
    } catch {
      setMuteFailed(true);
    } finally {
      setMuting(false);
    }
  };

  return (
    <div data-part="agent-banner" data-request={requestId} className="flex flex-col gap-xs">
      <Banner
        kind="info"
        title="An agent session opened this screen"
        message={
          <>
            <span data-part="agent-session-label" className="font-mono text-code-small">
              {visibleText(sessionLabel, SESSION_LABEL_MAX)}
            </span>
            <span> can fill in fields. Review them, then save yourself. Nothing is saved for you.</span>
          </>
        }
        actions={
          <>
            <Button size="xs" variant="ghost" busy={muting} onClick={() => void mute()}>
              Stop this session from opening screens
            </Button>
            <Button size="xs" variant="secondary" onClick={() => controls.dismissBanner(screen, requestId)}>
              Dismiss
            </Button>
          </>
        }
      />
      {muteFailed ? (
        <p role="alert" className="m-0 flex items-center gap-xs text-small text-status-danger">
          <Bot className="size-[var(--icon-sm)]" strokeWidth={1.5} aria-hidden />
          Could not stop this session. Try again.
        </p>
      ) : null}
    </div>
  );
}
