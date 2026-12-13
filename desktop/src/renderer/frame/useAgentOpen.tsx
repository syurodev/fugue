// Opens the slot of a screen an agent asked for (agent-ui §7, FUG-303). It never moves the user: the active slot and
// the keyboard focus stay where they are. When the grid has no room that takes nothing over, a chip offers "Open" or
// "Dismiss" instead of replacing a slot.

import { type Dispatch, type ReactNode, useEffect, useEffectEvent, useState } from "react";
import { Banner, Button } from "../../kit";
import type { NewPaneInput } from "../slot";
import { openAgentScreen, openAgentScreenFromChip, type SlotGridAction } from "./slotGridModel";
import type { SlotGridState } from "./types";

/** One request to show a screen: the frame sees the pane and a label, never the draft. */
export interface AgentOpenRequest {
  readonly pane: NewPaneInput;
  readonly screen: string;
  readonly requestId: string;
  /** Counts the requests; each new number opens again. */
  readonly nonce: number;
}

export function useAgentOpen(
  request: AgentOpenRequest | undefined,
  state: SlotGridState,
  dispatch: Dispatch<SlotGridAction>,
  /** The user turned the request down: it must not fill a form later, when a screen is opened by hand. */
  onDismiss?: (screen: string, requestId: string) => void,
): ReactNode {
  const [chip, setChip] = useState<AgentOpenRequest | null>(null);
  const [noRoom, setNoRoom] = useState(false);
  const run = useEffectEvent((pane: NewPaneInput) => {
    if (openAgentScreen(state, pane).outcome === "blocked") {
      setNoRoom(false);
      setChip(request ?? null);
    } else dispatch({ type: "open_agent", pane });
  });
  useEffect(() => {
    if (request) run(request.pane);
  }, [request]);

  if (!chip) return null;
  return (
    <Banner
      kind="info"
      message={noRoom ? `There is no free slot for ${chip.pane.title}. Close one, then try again.` : `An agent session wants to open ${chip.pane.title}.`}
      actions={
        <>
          <Button
            size="xs"
            variant="secondary"
            onClick={() => {
              // Never over the slot the user is in: the chip's Open restores, opens beside, or takes a spare slot.
              if (openAgentScreenFromChip(state, chip.pane).outcome === "blocked") {
                setNoRoom(true);
                return;
              }
              dispatch({ type: "open_agent", pane: chip.pane, restoreAndReuse: true });
              setChip(null);
            }}
          >
            Open
          </Button>
          <Button
            size="xs"
            variant="ghost"
            onClick={() => {
              onDismiss?.(chip.screen, chip.requestId);
              setChip(null);
            }}
          >
            Dismiss
          </Button>
        </>
      }
    />
  );
}
