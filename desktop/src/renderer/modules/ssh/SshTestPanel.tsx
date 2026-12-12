// The live checklist of a connection test and what a failed step asks of the user (FUG-287, ssh.mdx §5 and §8).
//
// - Unknown host key: the fingerprint and a Trust button.
// - Changed host key: a red warning with the old and the new fingerprints, "Trust new key" and Cancel. There is no
//   "don't ask again" anywhere.
// - Revoked host key: a hard error. It has no Trust button, because a revoked key can never be trusted.
// - A save mode Never secret that is missing: a write-only prompt, asked again for every attempt.
// Every string from the server renders through ServerText.

import { Check, Circle, CircleAlert, ShieldAlert, X } from "lucide-react";
import { useEffect, useRef, useState } from "react";
import { Banner, Button, cn, PanelCard, Spinner, TextField } from "../../../kit";
import {
  canTrust,
  type DiffRun,
  diffRuns,
  expectedSteps,
  failureText,
  hopLabel,
  isKnownFailureCode,
  type SecretRequest,
  type SshConfigVM,
  type SshStepVM,
  STEP_LABEL,
  secretRequests,
  sshFailureText,
  stepKey,
  type TestOutcome,
  visibleText,
  warningText,
} from "../../data";
import { ServerText } from "./ServerText";
import type { SshTestControls } from "./useSshTest";

const ICON = "size-[var(--icon-sm)] shrink-0";

function StepIcon({ status }: { readonly status: SshStepVM["status"] | "pending" }) {
  if (status === "running") return <Spinner size="sm" />;
  if (status === "ok") return <Check className={cn(ICON, "text-status-success")} strokeWidth={2} aria-hidden />;
  if (status === "failed") return <X className={cn(ICON, "text-status-danger")} strokeWidth={2} aria-hidden />;
  return <Circle className={cn(ICON, "text-fg-subtle")} strokeWidth={1.5} aria-hidden />;
}

const STATUS_WORD: Readonly<Record<SshStepVM["status"] | "pending", string>> = { pending: "Waiting", running: "Running", ok: "Passed", failed: "Failed" };

function Checklist({ steps, running, hasJump }: { readonly steps: readonly SshStepVM[]; readonly running: boolean; readonly hasJump: boolean }) {
  const seen = new Set(steps.map(stepKey));
  // While the test runs the checklist already lists the steps still to come, dimmed, so its length does not jump. They
  // follow the configuration: with a jump host the jump hop's steps come first and the target has no lookup of its own.
  const upcoming: SshStepVM[] = running
    ? expectedSteps(hasJump)
        .filter((e) => !seen.has(stepKey(e)))
        .map((e) => ({ ...e, status: "running", errorCode: "", fingerprint: "", knownFingerprints: [] }))
    : [];
  const rows: { readonly row: SshStepVM; readonly status: SshStepVM["status"] | "pending" }[] = [
    ...steps.map((row) => ({ row, status: row.status })),
    ...upcoming.map((row) => ({ row, status: "pending" as const })),
  ];
  return (
    <ol data-part="ssh-steps" aria-label="Connection test steps" className="m-0 flex list-none flex-col gap-xs p-0">
      {rows.map(({ row, status }) => (
        <li key={stepKey(row)} data-part="ssh-step" data-step={row.step} data-hop={row.hop} data-status={status} className="flex items-start gap-md">
          <span className="flex h-[var(--control-xs)] items-center">
            <StepIcon status={status} />
          </span>
          <span className={cn("min-w-0 flex-1 text-body", status === "pending" ? "text-fg-subtle" : "text-fg")}>
            {STEP_LABEL[row.step]}
            {hasJump && row.step !== "jump" ? <span className="text-fg-muted"> · {hopLabel(row.hop)}</span> : null}
            <span className="sr-only"> {STATUS_WORD[status]}</span>
          </span>
        </li>
      ))}
    </ol>
  );
}

/** The fingerprint's runs, marked where they differ from the one it is compared with. Sanitised first, so a hidden character is a visible marker in both. */
function Runs({ runs }: { readonly runs: readonly DiffRun[] }) {
  return (
    <>
      {runs.map((run) => (
        <span
          key={run.at}
          data-differs={run.differs ? "true" : undefined}
          className={run.differs ? "rounded-xs bg-danger-soft-hover font-semibold text-fg" : undefined}
        >
          {run.text}
        </span>
      ))}
    </>
  );
}

function Fingerprint({ label, value, against }: { readonly label: string; readonly value: string; readonly against?: string }) {
  const shown = value === "" ? "Not reported" : value;
  return (
    <div data-part="ssh-fingerprint" className="flex flex-col gap-xxs">
      <span className="text-caption font-medium text-fg-subtle">{label}</span>
      {against === undefined || value === "" ? (
        <ServerText text={shown} mono className="text-code" />
      ) : (
        <span className="min-w-0 break-all font-mono text-code" data-part="server-text">
          <Runs runs={diffRuns(visibleText(value), visibleText(against))} />
        </span>
      )}
    </div>
  );
}

function SecretPrompt({
  requests,
  busy,
  onProvide,
  onCancel,
}: {
  readonly requests: readonly SecretRequest[];
  readonly busy: boolean;
  readonly onProvide: (secrets: readonly { readonly configId: string; readonly secret: string }[]) => void;
  readonly onCancel: () => void;
}) {
  const [values, setValues] = useState<Readonly<Record<string, string>>>({});
  const ready = requests.every((r) => !r.required || (values[r.configId] ?? "") !== "");
  const submit = () => {
    if (!ready || busy) return;
    const sent = requests.map((r) => ({ configId: r.configId, secret: values[r.configId] ?? "" }));
    // Cleared as they are sent: the prompt is asked again by the next attempt, and nothing is kept.
    setValues({});
    onProvide(sent);
  };
  return (
    <div data-part="ssh-secret-prompt" className="flex flex-col gap-md rounded-lg bg-surface-raised p-md">
      {requests.map((r) => (
        <TextField
          key={r.configId}
          label={r.label}
          variant="secret"
          noReveal
          value={values[r.configId] ?? ""}
          onValueChange={(next) => setValues((held) => ({ ...held, [r.configId]: next }))}
          onSubmit={submit}
          helper={r.required ? "Used for this attempt only. Fugue does not keep it." : "Needed for this attempt too. Leave empty if there is none."}
          disabled={busy}
        />
      ))}
      <div className="flex items-center gap-sm">
        <Button variant="primary" size="sm" busy={busy} disabled={!ready} onClick={submit}>
          Connect
        </Button>
        <Button variant="ghost" size="sm" disabled={busy} onClick={onCancel}>
          Cancel
        </Button>
      </div>
    </div>
  );
}

/**
 * Brings what the user must answer into view: the card sits below a long form and would otherwise wait off-screen. Only the
 * nearest scrolling ancestor moves (the form's own), never the whole slot: `scrollIntoView` would scroll every ancestor and
 * push the list beside the form out of view.
 */
function useRevealed() {
  const ref = useRef<HTMLDivElement>(null);
  useEffect(() => {
    const el = ref.current;
    let scroller = el?.parentElement ?? null;
    while (scroller && scroller.scrollHeight <= scroller.clientHeight) scroller = scroller.parentElement;
    if (!el || !scroller) return;
    const over = el.getBoundingClientRect().bottom - scroller.getBoundingClientRect().bottom;
    if (over > 0) scroller.scrollTop += over + 16;
  }, []);
  return ref;
}

function OutcomeCard({
  outcome,
  config,
  configs,
  controls,
}: {
  readonly outcome: TestOutcome;
  readonly config: SshConfigVM;
  readonly configs: readonly SshConfigVM[];
  readonly controls: SshTestControls;
}) {
  const reveal = useRevealed();
  return (
    <div ref={reveal} data-part="ssh-outcome-anchor">
      <OutcomeBody outcome={outcome} config={config} configs={configs} controls={controls} />
    </div>
  );
}

function OutcomeBody({
  outcome,
  config,
  configs,
  controls,
}: {
  readonly outcome: TestOutcome;
  readonly config: SshConfigVM;
  readonly configs: readonly SshConfigVM[];
  readonly controls: SshTestControls;
}) {
  const { busy } = controls.state;
  switch (outcome.kind) {
    case "passed":
      return (
        <div data-part="ssh-outcome" data-outcome="passed" className="flex flex-col gap-sm">
          <div role="status" className="flex items-center gap-md rounded-lg bg-tone-success-bg p-md text-tone-success-fg">
            <Check className="size-[var(--icon-md)] shrink-0" strokeWidth={1.75} aria-hidden />
            <span className="text-body">The connection works. Every step passed.</span>
          </div>
          {outcome.warnings.map((code) => (
            <Banner key={code} kind="warning" message={warningText(code) ?? <ServerText text={code} mono />} />
          ))}
        </div>
      );
    case "host_key_unknown":
      return (
        <div data-part="ssh-outcome" data-outcome="host_key_unknown" className="flex flex-col gap-md rounded-lg bg-tone-warning-bg p-md text-tone-warning-fg">
          <div className="flex items-start gap-md">
            <ShieldAlert className="size-[var(--icon-md)] shrink-0" strokeWidth={1.5} aria-hidden />
            <div className="flex min-w-0 flex-col gap-xs">
              <span className="text-label">New host key{outcome.hop === "jump" ? " (jump host)" : ""}</span>
              <span className="text-small">Fugue has not seen this server before. Trust it only if this fingerprint matches the one you expect.</span>
            </div>
          </div>
          <Fingerprint label="Fingerprint" value={outcome.fingerprint} />
          <div className="flex items-center gap-sm">
            <Button variant="primary" size="sm" busy={busy} disabled={!canTrust(outcome)} onClick={controls.trust}>
              Trust
            </Button>
            <Button variant="ghost" size="sm" disabled={busy} onClick={controls.dismiss}>
              Cancel
            </Button>
          </div>
        </div>
      );
    case "host_key_changed":
      return (
        <div
          role="alert"
          data-part="ssh-outcome"
          data-outcome="host_key_changed"
          className="flex flex-col gap-md rounded-lg border border-status-danger bg-tone-danger-bg p-md text-tone-danger-fg"
        >
          <div className="flex items-start gap-md">
            <ShieldAlert className="size-[var(--icon-md)] shrink-0" strokeWidth={1.5} aria-hidden />
            <div className="flex min-w-0 flex-col gap-xs">
              <span className="text-label">The host key changed{outcome.hop === "jump" ? " (jump host)" : ""}</span>
              <span className="text-small">
                This server presented a different key than before. That can mean someone is intercepting the connection. Trust the new key only if you know why
                it changed.
              </span>
            </div>
          </div>
          <div className="flex flex-col gap-sm">
            {outcome.known.length === 0 ? (
              <Fingerprint label="Old fingerprint" value="" />
            ) : (
              outcome.known.map((fp, i) => (
                <Fingerprint
                  key={fp}
                  label={outcome.known.length > 1 ? `Old fingerprint ${i + 1}` : "Old fingerprint"}
                  value={fp}
                  against={outcome.fingerprint}
                />
              ))
            )}
            <Fingerprint label="New fingerprint" value={outcome.fingerprint} against={outcome.known[0] ?? ""} />
          </div>
          <div className="flex items-center gap-sm">
            <Button variant="danger" size="sm" busy={busy} disabled={!canTrust(outcome)} onClick={controls.trust}>
              Trust new key
            </Button>
            <Button variant="secondary" size="sm" disabled={busy} onClick={controls.dismiss}>
              Cancel
            </Button>
          </div>
        </div>
      );
    case "host_key_revoked":
      return (
        <div
          role="alert"
          data-part="ssh-outcome"
          data-outcome="host_key_revoked"
          className="flex flex-col gap-md rounded-lg border border-status-danger bg-tone-danger-bg p-md text-tone-danger-fg"
        >
          <div className="flex items-start gap-md">
            <CircleAlert className="size-[var(--icon-md)] shrink-0" strokeWidth={1.5} aria-hidden />
            <div className="flex min-w-0 flex-col gap-xs">
              <span className="text-label">The host key was revoked{outcome.hop === "jump" ? " (jump host)" : ""}</span>
              <span className="text-small">
                A revoked key can never be trusted. Fugue will not connect to this server with it. Contact whoever runs the server.
              </span>
            </div>
          </div>
          <Fingerprint label="Revoked fingerprint" value={outcome.fingerprint} />
        </div>
      );
    case "secret_required": {
      const requests = secretRequests(outcome, config, configs);
      if (requests) return <SecretPrompt requests={requests} busy={busy} onProvide={controls.provide} onCancel={controls.dismiss} />;
      return (
        <Banner
          kind="warning"
          message={
            outcome.hop === "jump"
              ? `The jump host configuration needs a ${outcome.secret}. Open it, enter the ${outcome.secret} and save, then test again.`
              : `This configuration needs a ${outcome.secret}. Enter it in the form and save, then test again.`
          }
        />
      );
    }
    case "failed":
      return (
        <Banner
          kind="danger"
          message={
            <span>
              {failureText(outcome.code)}
              {isKnownFailureCode(outcome.code) ? null : (
                <>
                  {" "}
                  <ServerText text={outcome.code} mono />
                </>
              )}
            </span>
          }
        />
      );
  }
}

export interface SshTestPanelProps {
  readonly config: SshConfigVM | undefined;
  /** Every configuration the user can see: the jump host's is looked up here. */
  readonly configs: readonly SshConfigVM[];
  /** The form has changes that are not saved: the test runs against the saved configuration. */
  readonly dirty: boolean;
  readonly disabled: boolean;
  readonly controls: SshTestControls;
}

export function SshTestPanel({ config, configs, dirty, disabled, controls }: SshTestPanelProps) {
  const { state } = controls;
  const running = state.phase === "running";
  const hint = !config ? "Save the configuration to test it." : dirty ? "Save your changes first: the test uses the saved configuration." : null;
  return (
    <PanelCard
      title="Connection test"
      description="Checks each step from the name lookup to a session channel."
      actions={
        <Button size="sm" variant="bordered" busy={running} disabled={disabled || !config || dirty || state.busy} onClick={controls.run}>
          {state.phase === "idle" ? "Test connection" : "Test again"}
        </Button>
      }
    >
      <div data-part="ssh-test" data-phase={state.phase} className="flex flex-col gap-md">
        {hint ? <p className="m-0 text-small text-fg-muted">{hint}</p> : null}
        {state.steps.length > 0 || running ? <Checklist steps={state.steps} running={running} hasJump={Boolean(config?.proxyJumpId)} /> : null}
        {state.failure ? (
          <p role="alert" className="m-0 text-small text-status-danger">
            {sshFailureText(state.failure)}
          </p>
        ) : null}
        {state.outcome && config ? <OutcomeCard outcome={state.outcome} config={config} configs={configs} controls={controls} /> : null}
      </div>
    </PanelCard>
  );
}
