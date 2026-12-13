// The live checklist of a connection test and what it ended with (FUG-291, database.mdx §5): the SSH tunnel, the server, SSL,
// sign-in, the database and a `SELECT 1`. A passed test shows the server version; a failed step says which step and what to do. Every
// string from the server renders through ServerText.

import { Check, Circle, CircleAlert, X } from "lucide-react";
import { Banner, Button, cn, PanelCard, ServerText, Spinner } from "../../../kit";
import { type DbStepName, type DbStepVM, dbFailureText } from "../../data";
import { useEngines } from "./engines";
import type { DbDraft } from "./model/databaseModel";
import { ADVICE_TEXT, adviceOf, DB_STEP_LABEL, expectedDbSteps, failedStepText } from "./model/databaseTest";
import type { DbTestControls } from "./useDbTest";

const ICON = "size-[var(--icon-sm)] shrink-0";
type RowStatus = DbStepVM["status"] | "pending" | "running";
const STATUS_WORD: Readonly<Record<RowStatus, string>> = { pending: "Waiting", running: "Running", ok: "Passed", failed: "Failed" };

function StepIcon({ status }: { readonly status: RowStatus }) {
  if (status === "running") return <Spinner size="sm" />;
  if (status === "ok") return <Check className={cn(ICON, "text-status-success")} strokeWidth={2} aria-hidden />;
  if (status === "failed") return <X className={cn(ICON, "text-status-danger")} strokeWidth={2} aria-hidden />;
  return <Circle className={cn(ICON, "text-fg-subtle")} strokeWidth={1.5} aria-hidden />;
}

function Checklist({ steps, expected, running }: { readonly steps: readonly DbStepVM[]; readonly expected: readonly DbStepName[]; readonly running: boolean }) {
  const seen = new Map(steps.map((s) => [s.step, s]));
  // While it runs the checklist lists the steps still to come, so its length does not jump. The first one not reported is the one running.
  const firstOpen = expected.find((s) => !seen.has(s));
  const rows: { readonly step: DbStepName; readonly status: RowStatus }[] = expected.flatMap(
    (step): { readonly step: DbStepName; readonly status: RowStatus }[] => {
      const got = seen.get(step);
      if (got) return [{ step, status: got.status }];
      return running ? [{ step, status: step === firstOpen ? "running" : "pending" }] : [];
    },
  );
  return (
    <ol data-part="db-steps" aria-label="Connection test steps" className="m-0 flex list-none flex-col gap-xs p-0">
      {rows.map(({ step, status }) => (
        <li key={step} data-part="db-step" data-step={step} data-status={status} className="flex items-start gap-md">
          <span className="flex h-[var(--control-xs)] items-center">
            <StepIcon status={status} />
          </span>
          <span className={cn("min-w-0 flex-1 text-body", status === "pending" ? "text-fg-subtle" : "text-fg")}>
            {DB_STEP_LABEL[step]}
            <span className="sr-only"> {STATUS_WORD[status]}</span>
          </span>
        </li>
      ))}
    </ol>
  );
}

function FailedStep({ step, message }: { readonly step: DbStepVM; readonly message: string }) {
  const advice = adviceOf(step);
  return (
    <div
      role="alert"
      data-part="db-failed"
      data-step={step.step}
      data-code={step.errorCode}
      className="flex flex-col gap-sm rounded-lg bg-tone-danger-bg p-md text-tone-danger-fg"
    >
      <div className="flex items-start gap-md">
        <CircleAlert className="size-[var(--icon-md)] shrink-0" strokeWidth={1.5} aria-hidden />
        <div className="flex min-w-0 flex-col gap-xs">
          <span className="text-label">{DB_STEP_LABEL[step.step]} failed</span>
          <span className="text-small">{failedStepText(step)}</span>
          {advice.kind !== "none" ? (
            <span data-part="db-advice" className="text-small">
              {ADVICE_TEXT[advice.kind]}
            </span>
          ) : null}
          {step.tunnelErrorCode !== "" ? (
            <span className="text-caption">
              SSH: <ServerText text={step.tunnelErrorCode} mono />
            </span>
          ) : null}
        </div>
      </div>
      {message !== "" ? (
        // The server's own words: untrusted, shown as text only, with the hidden characters made visible.
        <div data-part="db-server-message" className="rounded-md bg-surface-raised p-sm text-fg">
          <ServerText text={message} mono className="whitespace-pre-wrap" max={2048} />
        </div>
      ) : null}
    </div>
  );
}

export interface DbTestPanelProps {
  readonly draft: DbDraft;
  readonly disabled: boolean;
  /** Why the test cannot run yet (a field is wrong), or null. */
  readonly blockedReason: string | null;
  readonly controls: DbTestControls;
  readonly onRun: () => void;
}

export function DbTestPanel({ draft, disabled, blockedReason, controls, onRun }: DbTestPanelProps) {
  const engines = useEngines();
  const { state } = controls;
  const running = state.phase === "running";
  const result = state.result;
  const failed = result?.failed ?? null;
  return (
    <PanelCard
      title="Connection test"
      description="Checks each step from the SSH tunnel to a SELECT 1. It tests what the form shows now; nothing is saved."
      actions={
        <Button size="sm" variant="bordered" busy={running} disabled={disabled || blockedReason !== null} onClick={onRun}>
          {state.phase === "idle" ? "Test connection" : "Test again"}
        </Button>
      }
    >
      <div data-part="db-test" data-phase={state.phase} className="flex flex-col gap-md">
        {blockedReason ? <p className="m-0 text-small text-fg-muted">{blockedReason}</p> : null}
        {state.steps.length > 0 || running ? (
          <Checklist steps={state.steps} expected={expectedDbSteps(draft, engines.get(draft.engine))} running={running} />
        ) : null}
        {state.failure ? (
          <p role="alert" className="m-0 text-small text-status-danger">
            {dbFailureText(state.failure)}
          </p>
        ) : null}
        {result?.ok ? (
          <Banner
            kind="info"
            message={
              <span data-part="db-version">
                Connected. Server version: <ServerText text={result.serverVersion === "" ? "not reported" : result.serverVersion} mono />
              </span>
            }
          />
        ) : null}
        {result && !result.ok && failed ? <FailedStep step={failed} message={result.serverMessage} /> : null}
      </div>
    </PanelCard>
  );
}
