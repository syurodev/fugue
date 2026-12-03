import { ChevronRight } from "lucide-react";
import { type ReactElement, useState } from "react";
import { Banner, Button, Collapsible, CollapsibleContent, CollapsibleTrigger, Popover, Textarea } from "../../../kit";
import { counterText, FINAL_REVIEW_NOTICE, followUpDraft, scopeToText, type TaskNodeVM, useFollowUpTask } from "../../data";
import { failureText } from "./teamText";

export interface FollowUpPopoverProps {
  readonly teamId: string;
  readonly teamState: string;
  readonly node: TaskNodeVM;
  readonly open: boolean;
  readonly onOpenChange: (open: boolean) => void;
  readonly trigger: ReactElement;
}

/** The small box that follows up a done task: a message, the write scope folded away, and one Send that stays busy until the host answers. */
export function FollowUpPopover({ teamId, teamState, node, open, onOpenChange, trigger }: FollowUpPopoverProps) {
  return (
    <Popover open={open} onOpenChange={onOpenChange} trigger={trigger} side="bottom" align="start" className="w-[340px]">
      <FollowUpForm teamId={teamId} teamState={teamState} node={node} onDone={() => onOpenChange(false)} />
    </Popover>
  );
}

interface FollowUpFormProps {
  readonly teamId: string;
  readonly teamState: string;
  readonly node: TaskNodeVM;
  readonly onDone: () => void;
}

function FollowUpForm({ teamId, teamState, node, onDone }: FollowUpFormProps) {
  const followUp = useFollowUpTask();
  const [message, setMessage] = useState("");
  const [scopeText, setScopeText] = useState(() => scopeToText(node.writeScope));
  const [error, setError] = useState("");
  const draft = followUpDraft(message, scopeText);
  const submit = async () => {
    if (!draft.submittable) return;
    setError("");
    const result = await followUp.run({ teamId, taskId: node.taskId, message, writeScope: draft.scope });
    if (result.ok) onDone();
    else setError(failureText(result.error));
  };
  const name = node.name || node.catalogRole || node.taskId;
  return (
    <form
      className="flex flex-col gap-md"
      data-part="follow-up-popover"
      onSubmit={(event) => {
        event.preventDefault();
        void submit();
      }}
    >
      <span className="text-label text-fg">{`Follow up ${name}`}</span>
      {teamState === "final_review" ? (
        <p className="m-0 text-small text-fg-muted" data-part="follow-up-notice">
          {FINAL_REVIEW_NOTICE}
        </p>
      ) : null}
      <div className="flex flex-col gap-xs">
        <Textarea
          aria-label="Follow-up message"
          placeholder="What should the agent do next?"
          value={message}
          rows={4}
          disabled={followUp.isPending}
          aria-invalid={draft.problem === "too_large" || undefined}
          onChange={(event) => setMessage(event.target.value)}
        />
        <span className={`self-end text-caption ${draft.problem === "too_large" ? "text-status-danger" : "text-fg-subtle"}`} data-part="follow-up-counter">
          {counterText(draft.bytes)}
        </span>
      </div>
      <Collapsible>
        <CollapsibleTrigger className="group flex cursor-pointer items-center gap-xs text-small text-fg-muted hover:text-fg">
          <ChevronRight className="size-3 transition-transform group-data-[panel-open]:rotate-90" aria-hidden />
          Write scope
        </CollapsibleTrigger>
        <CollapsibleContent>
          <div className="flex flex-col gap-xs pt-xs">
            <Textarea
              aria-label="Write scope, one path per line"
              placeholder="One path per line"
              value={scopeText}
              rows={3}
              disabled={followUp.isPending}
              onChange={(event) => setScopeText(event.target.value)}
            />
          </div>
        </CollapsibleContent>
      </Collapsible>
      {error ? <Banner kind="danger" message={error} /> : null}
      <Button type="submit" variant="primary" size="sm" busy={followUp.isPending} disabled={!draft.submittable}>
        Follow up
      </Button>
    </form>
  );
}
