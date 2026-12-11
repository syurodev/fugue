import { Check, Circle } from "lucide-react";
import type { ReactNode } from "react";
import { Badge, Banner, cn, Trace, TraceDescription, TraceIcon, TraceLine, TraceTitle } from "../../../../../kit";
import { displayView, type TranscriptItemVM, useInterruptSession } from "../../../../data";
import { useOptionalSessionContext } from "../SessionContext";

type StepState = "done" | "running" | "pending";

const PREFIXES: readonly { readonly prefix: string; readonly state: StepState }[] = [
  { prefix: "[completed] ", state: "done" },
  { prefix: "[done] ", state: "done" },
  { prefix: "[in_progress] ", state: "running" },
  { prefix: "[pending] ", state: "pending" },
];

/** A plan step's state: the vendor's own prefix, else its place against the current step (1-based). */
export function parseStep(raw: string, index1: number, current: number): { state: StepState; label: string } {
  const label = raw.trim();
  for (const p of PREFIXES) if (label.startsWith(p.prefix)) return { state: p.state, label: label.slice(p.prefix.length) };
  if (current <= 0) return { state: "pending", label };
  return { state: index1 < current ? "done" : index1 === current ? "running" : "pending", label };
}

function stepsOf(item: TranscriptItemVM): string[] {
  const view = displayView(item);
  if (view.steps.length > 0) return [...view.steps];
  return view.text.trim() === "" ? [] : view.text.trim().split("\n");
}

/** The plan (Plan recipe): one trace line per step. A finished step has a check, the one in progress shimmers, the rest are faint. */
export function PlanRow({ item }: { readonly item: TranscriptItemVM }) {
  const seen = new Map<string, number>();
  const steps = stepsOf(item).map((raw, i) => {
    const step = parseStep(raw, i + 1, item.metadata.currentStep);
    // The same wording can repeat; its n-th occurrence keeps the key unique and stable.
    const nth = (seen.get(step.label) ?? 0) + 1;
    seen.set(step.label, nth);
    return { ...step, key: `${step.label}#${nth}` };
  });
  return (
    <section aria-label="Plan" data-part="plan" className="flex flex-col gap-xs">
      <h3 className="m-0 text-label text-fg">Plan</h3>
      <Trace>
        {steps.map((step) => (
          <TraceLine key={step.key} status={step.state === "running" ? "running" : step.state === "pending" ? "pending" : undefined} data-state={step.state}>
            <TraceIcon>
              {step.state === "done" ? (
                <Check className="text-status-success" />
              ) : (
                <Circle className={cn("size-2", step.state === "running" && "fill-current text-action")} />
              )}
            </TraceIcon>
            <TraceTitle className={cn(step.state === "running" && "font-medium")}>{step.label}</TraceTitle>
            <TraceDescription>{step.state === "done" ? "done" : step.state === "running" ? "in progress" : "pending"}</TraceDescription>
          </TraceLine>
        ))}
      </Trace>
    </section>
  );
}

const UNSUPPORTED_COUNT_RE = /^(.*)\s×(\d+)$/;

function formatNoticeMessage(item: TranscriptItemVM): ReactNode {
  const text = displayView(item).text;
  if (item.metadata.code !== "unsupported_event" || !text) {
    return text || item.metadata.code || "Notice";
  }
  const match = UNSUPPORTED_COUNT_RE.exec(text);
  const eventType = match ? match[1] : text;
  const count = match ? match[2] : null;
  return (
    <span data-part="unsupported-notice" className="inline-flex flex-wrap items-center gap-xs">
      <span>Unsupported event:</span>
      <code className="font-mono text-code-small">{eventType}</code>
      {count ? (
        <Badge variant="neutral" className="tabular-nums">
          {`×${count}`}
        </Badge>
      ) : null}
    </span>
  );
}

/** The host's notice that Claude did not take an answer (FUG-260): the turn may be stuck, so Stop sits right in the row. */
const ANSWER_UNACKNOWLEDGED = "answer_unacknowledged";

function StuckAnswerNotice({ item, sessionId }: { readonly item: TranscriptItemVM; readonly sessionId: string }) {
  const interrupt = useInterruptSession(sessionId);
  return <Banner kind="warning" message={displayView(item).text} actionLabel="Stop" onAction={() => interrupt.mutate()} />;
}

/** A notice from the host: its level sets the tone, its text is the message. */
export function NoticeRow({ item }: { readonly item: TranscriptItemVM }) {
  const session = useOptionalSessionContext();
  if (item.metadata.code === ANSWER_UNACKNOWLEDGED && session) return <StuckAnswerNotice item={item} sessionId={session.sessionId} />;
  const level = item.metadata.level;
  const kind = level === "error" ? "danger" : level === "warning" ? "warning" : "info";
  return <Banner kind={kind} message={formatNoticeMessage(item)} />;
}

/** Items this view has no card for yet (team proposal, task link): one quiet line naming the kind. */
export function QuietRow({ item }: { readonly item: TranscriptItemVM }) {
  const view = displayView(item);
  const text = view.title || view.text.split("\n")[0] || "";
  return (
    <TraceLine data-part="quiet-row">
      <TraceTitle className="text-small">
        <span className="text-fg-subtle">{item.kind.replaceAll("_", " ")}</span>
        {text ? ` · ${text}` : ""}
      </TraceTitle>
    </TraceLine>
  );
}
