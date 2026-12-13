// "Replace with the agent's draft?" (agent-ui UIA-09, UIA-15, UIA-19). It sits inside the slot and is not modal: a
// dialog would take the keyboard from whatever the user is typing in. The question is Fugue's own text; the session
// label is the host's, shown as visible text.

import type { ReactNode } from "react";
import { Banner, Button } from "../../kit";
import { visibleText } from "../data";
import { SESSION_LABEL_MAX } from "./AgentBanner";

export interface AgentReplaceCardProps {
  readonly sessionLabel: string;
  /** Why it asks: the form has unsaved edits, or it is a saved item the agent did not open itself. */
  readonly reason: "dirty" | "existing";
  readonly onReplace: () => void;
  /** The user keeps what is there; the draft is dropped and the session is muted for ten minutes. */
  readonly onKeep: () => void;
  readonly busy?: boolean;
  /** What the draft would change, shown before the user agrees (UIA-15). */
  readonly preview?: ReactNode;
}

export function AgentReplaceCard({ sessionLabel, reason, onReplace, onKeep, busy = false, preview }: AgentReplaceCardProps) {
  return (
    <div data-part="agent-replace" className="flex flex-col gap-sm">
      <Banner
        kind="warning"
        title="Replace with the agent's draft?"
        message={
          <>
            <span className="font-mono text-code-small">{visibleText(sessionLabel, SESSION_LABEL_MAX)}</span>
            <span>
              {reason === "dirty"
                ? " has a draft for this form. Replacing it throws away your unsaved changes."
                : " has a draft for this saved item. Replacing it shows what would change before you save."}
            </span>
          </>
        }
        actions={
          <>
            <Button size="xs" variant="ghost" busy={busy} onClick={onKeep}>
              Keep mine
            </Button>
            <Button size="xs" variant="danger" onClick={onReplace}>
              Replace
            </Button>
          </>
        }
      />
      {preview}
    </div>
  );
}
