import { Check, Circle, Plus, Trash2 } from "lucide-react";
import { useState } from "react";
import { Banner, cn, IconButton, Progress, Separator, TextField } from "../../../kit";
import { useWorkItemWrite, type WorkItemDetailVM, workItemFailureText } from "../../data";
import { SectionLabel } from "./SectionLabel";
import { type ChecklistProgress, planProgressLabel, planProgressOf, stepsAfterAdd, stepsAfterRemove, stepsAfterToggle } from "./workitemsModel";

export function ChecklistTab({ item }: { readonly item: WorkItemDetailVM }) {
  const write = useWorkItemWrite(
    (actions2, args: { itemId: string; revision: number; steps: readonly { stepId?: string; done?: boolean; content?: string }[] }) =>
      actions2.updateSteps(args.itemId, args.revision, args.steps),
  );
  const [draft, setDraft] = useState("");
  const addStep = () => {
    if (draft.trim() === "") return;
    void write.write({ itemId: item.itemId, revision: item.revision, steps: stepsAfterAdd(item.steps, draft.trim()) }).then(
      () => setDraft(""),
      () => undefined,
    );
  };
  const progress: ChecklistProgress = { done: item.steps.filter((step) => step.done).length, total: item.steps.length };
  return (
    <div className="flex flex-col gap-sm overflow-y-auto pb-lg">
      <SectionLabel count={`${progress.done}/${progress.total}`}>Your checklist</SectionLabel>
      {item.vaultLocked ? <Banner kind="warning" message="The vault is locked, so the checklist is hidden." /> : null}
      <ul className="flex flex-col px-md" data-testid="workitem-checklist">
        {item.steps.map((step) => (
          <li key={step.stepId} className="group flex h-[var(--row-dense-height)] items-center gap-sm text-small">
            <button
              type="button"
              aria-label={step.done ? `Mark ${step.content} not done` : `Mark ${step.content} done`}
              aria-pressed={step.done}
              onClick={() =>
                void write
                  .write({ itemId: item.itemId, revision: item.revision, steps: stepsAfterToggle(item.steps, step.stepId, !step.done) })
                  .catch(() => undefined)
              }
              className={cn("kit-focus-ring rounded-full", step.done ? "text-status-success" : "text-fg-subtle")}
            >
              {step.done ? (
                <Check className="size-[var(--icon-sm)]" strokeWidth={1.5} aria-hidden />
              ) : (
                <Circle className="size-[var(--icon-sm)]" strokeWidth={1.5} aria-hidden />
              )}
            </button>
            <span className={cn("min-w-0 flex-1 truncate", step.done && "text-fg-subtle line-through")}>{step.content}</span>
            <IconButton
              size="xs"
              variant="ghost"
              label={`Remove ${step.content}`}
              className="opacity-0 transition-opacity group-hover:opacity-100 focus-visible:opacity-100"
              onClick={() =>
                void write.write({ itemId: item.itemId, revision: item.revision, steps: stepsAfterRemove(item.steps, step.stepId) }).catch(() => undefined)
              }
              icon={<Trash2 className="size-[var(--icon-xs)]" strokeWidth={1.5} aria-hidden />}
            />
          </li>
        ))}
      </ul>
      <div className="px-md">
        <TextField
          ariaLabel="Add a checklist step"
          placeholder="Add a step and press Enter"
          value={draft}
          onValueChange={setDraft}
          onSubmit={addStep}
          icon={<Plus className="size-[var(--icon-sm)] text-icon-muted" strokeWidth={1.5} aria-hidden />}
        />
      </div>
      {write.error ? <Banner kind="danger" message={workItemFailureText(write.error) ?? "The change was refused."} /> : null}
      <Separator />
      <SectionLabel count={item.sessionPlans.length}>Agent todos</SectionLabel>
      {item.sessionPlans.length === 0 ? (
        <p className="px-md text-small text-fg-muted">No linked session has a plan yet.</p>
      ) : (
        <ul className="flex flex-col gap-sm px-md" data-testid="workitem-session-plans">
          {item.sessionPlans.map((plan) => {
            const planProgress = planProgressOf(plan.steps);
            return (
              <li key={plan.sessionId} className="flex flex-col gap-xxs rounded-md border border-border-subtle p-sm">
                <div className="flex items-center gap-sm text-caption text-fg-muted">
                  <span className="font-mono text-code-small">{plan.sessionId}</span>
                  <Progress value={planProgress.total === 0 ? 0 : planProgress.done / planProgress.total} size="sm" />
                  <span className="kit-tabular">{planProgressLabel(planProgress)}</span>
                </div>
                <ul className="flex flex-col">
                  {plan.steps.map((step) => (
                    <li key={`${plan.sessionId}:${step.text}`} className="flex items-center gap-sm text-small text-fg-muted">
                      <span className={cn("kit-tabular w-5 text-right text-caption", step.status === "completed" && "text-status-success")}>
                        {step.status === "completed" ? "✓" : "·"}
                      </span>
                      <span className="min-w-0 flex-1 truncate">{step.text}</span>
                    </li>
                  ))}
                </ul>
              </li>
            );
          })}
        </ul>
      )}
    </div>
  );
}
