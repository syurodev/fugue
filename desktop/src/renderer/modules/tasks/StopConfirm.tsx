import { type ReactElement, useState } from "react";
import { Banner, Button, Popover } from "../../../kit";
import { useStopTask } from "../../data";
import { failureText } from "./teamText";

export interface StopConfirmProps {
  readonly teamId: string;
  readonly taskId: string;
  readonly taskName: string;
  readonly expectedRevision: number;
  readonly trigger: ReactElement;
  /** Runs after the host confirms the stop (or the user backs out). */
  readonly onDone: () => void;
}

/**
 * The two-step stop (FUG-28): the Stop button only opens this confirm box,
 * and "Stop agent" inside it fires the RPC. The copy carries the promise the
 * static caption used to: stopping keeps the agent's worktree and diff.
 */
export function StopConfirmPopover({ teamId, taskId, taskName, expectedRevision, trigger, onDone }: StopConfirmProps) {
  const [open, setOpen] = useState(false);
  return (
    <Popover open={open} onOpenChange={setOpen} trigger={trigger} side="bottom" align="start" className="w-[300px]">
      <StopConfirmForm
        teamId={teamId}
        taskId={taskId}
        taskName={taskName}
        expectedRevision={expectedRevision}
        onDone={() => {
          setOpen(false);
          onDone();
        }}
      />
    </Popover>
  );
}

interface StopConfirmFormProps {
  readonly teamId: string;
  readonly taskId: string;
  readonly taskName: string;
  readonly expectedRevision: number;
  readonly onDone: () => void;
}

function StopConfirmForm({ teamId, taskId, taskName, expectedRevision, onDone }: StopConfirmFormProps) {
  const stop = useStopTask();
  const [error, setError] = useState("");
  const confirm = async () => {
    setError("");
    const result = await stop.run({ teamId, taskId, expectedRevision });
    if (result.ok) onDone();
    else setError(failureText(result.error));
  };
  return (
    <form
      className="flex flex-col gap-md"
      data-part="stop-confirm"
      onSubmit={(event) => {
        event.preventDefault();
        void confirm();
      }}
    >
      <span className="text-label text-fg">{`Stop ${taskName}?`}</span>
      <p className="m-0 text-small text-fg-muted" data-part="stop-confirm-note">
        The agent stops now. Its worktree and diff are kept, so nothing is lost.
      </p>
      {error ? <Banner kind="danger" message={error} /> : null}
      <span className="flex justify-end gap-xs">
        <Button type="button" size="sm" variant="bordered" onClick={onDone}>
          Cancel
        </Button>
        <Button type="submit" size="sm" variant="danger" busy={stop.isPending}>
          Stop agent
        </Button>
      </span>
    </form>
  );
}
