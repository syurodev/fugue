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
  EXPECTED_STEPS,
  failureText,
  hopLabel,
  needsProvidedSecret,
  type SshConfigVM,
  type SshStepVM,
  STEP_LABEL,
  sshFailureText,
  stepKey,
  type TestOutcome,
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

function Checklist({ steps, running }: { readonly steps: readonly SshStepVM[]; readonly running: boolean }) {
  const seen = new Set(steps.map(stepKey));
  // While the test runs the checklist already lists the steps still to come, dimmed, so its length does not jump.
  const upcoming: SshStepVM[] = running
    ? EXPECTED_STEPS.filter((step) => !seen.has(`target:${step}`)).map((step) => ({
        step,
        hop: "target",
        status: "running",
        errorCode: "",
        fingerprint: "",
        knownFingerprints: [],
      }))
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
          <div className="flex min-w-0 flex-1 flex-col">
            <span className={cn("text-body", status === "pending" ? "text-fg-subtle" : "text-fg")}>
              {STEP_LABEL[row.step]}
              {row.hop === "jump" ? <span className="text-fg-muted"> · {hopLabel(row.hop)}</span> : null}
              <span className="sr-only"> {STATUS_WORD[status]}</span>
            </span>
            {status === "failed" && row.errorCode !== "" ? (
              <span className="text-small text-status-danger">
                {failureText(row.errorCode)} <ServerText text={row.errorCode} mono className="text-fg-muted" />
              </span>
            ) : null}
          </div>
        </li>
      ))}
    </ol>
  );
}

function Fingerprint({ label, value }: { readonly label: string; readonly value: string }) {
  return (
    <div data-part="ssh-fingerprint" className="flex flex-col gap-xxs">
      <span className="text-caption font-medium text-fg-subtle">{label}</span>
      <ServerText text={value === "" ? "Not reported" : value} mono />
    </div>
  );
}

function SecretPrompt({
  kind,
  busy,
  onProvide,
  onCancel,
}: {
  readonly kind: "passphrase" | "password";
  readonly busy: boolean;
  readonly onProvide: (secret: string) => void;
  readonly onCancel: () => void;
}) {
  const [value, setValue] = useState("");
  const submit = () => {
    if (value === "" || busy) return;
    const sent = value;
    // Cleared as it is sent: the prompt is asked again by the next attempt, and nothing is kept.
    setValue("");
    onProvide(sent);
  };
  const label = kind === "password" ? "Password" : "Key passphrase";
  return (
    <div data-part="ssh-secret-prompt" className="flex flex-col gap-md rounded-lg bg-surface-raised p-md">
      <TextField
        label={label}
        variant="secret"
        noReveal
        value={value}
        onValueChange={setValue}
        onSubmit={submit}
        helper="Used for this attempt only. Fugue does not keep it."
        disabled={busy}
      />
      <div className="flex items-center gap-sm">
        <Button variant="primary" size="sm" busy={busy} disabled={value === ""} onClick={submit}>
          Connect
        </Button>
        <Button variant="ghost" size="sm" disabled={busy} onClick={onCancel}>
          Cancel
        </Button>
      </div>
    </div>
  );
}

/** Brings what the user must answer into view: the card sits below a long form and would otherwise wait off-screen. */
function useRevealed() {
  const ref = useRef<HTMLDivElement>(null);
  useEffect(() => {
    ref.current?.scrollIntoView({ block: "nearest" });
  }, []);
  return ref;
}

function OutcomeCard({ outcome, config, controls }: { readonly outcome: TestOutcome; readonly config: SshConfigVM; readonly controls: SshTestControls }) {
  const reveal = useRevealed();
  return (
    <div ref={reveal} data-part="ssh-outcome-anchor">
      <OutcomeBody outcome={outcome} config={config} controls={controls} />
    </div>
  );
}

function OutcomeBody({ outcome, config, controls }: { readonly outcome: TestOutcome; readonly config: SshConfigVM; readonly controls: SshTestControls }) {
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
                <Fingerprint key={fp} label={outcome.known.length > 1 ? `Old fingerprint ${i + 1}` : "Old fingerprint"} value={fp} />
              ))
            )}
            <Fingerprint label="New fingerprint" value={outcome.fingerprint} />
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
    case "secret_required":
      return needsProvidedSecret(outcome, config.saveMode) ? (
        <SecretPrompt kind={outcome.secret} busy={busy} onProvide={controls.provide} onCancel={controls.dismiss} />
      ) : (
        <Banner kind="warning" message={`This configuration needs a ${outcome.secret}. Enter it in the form and save, then test again.`} />
      );
    case "failed":
      return (
        <Banner
          kind="danger"
          message={
            <span>
              {failureText(outcome.code)} <ServerText text={outcome.code} mono />
            </span>
          }
        />
      );
  }
}

export interface SshTestPanelProps {
  readonly config: SshConfigVM | undefined;
  /** The form has changes that are not saved: the test runs against the saved configuration. */
  readonly dirty: boolean;
  readonly disabled: boolean;
  readonly controls: SshTestControls;
}

export function SshTestPanel({ config, dirty, disabled, controls }: SshTestPanelProps) {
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
        {state.steps.length > 0 || running ? <Checklist steps={state.steps} running={running} /> : null}
        {state.failure ? (
          <p role="alert" className="m-0 text-small text-status-danger">
            {sshFailureText(state.failure)}
          </p>
        ) : null}
        {state.outcome && config ? <OutcomeCard outcome={state.outcome} config={config} controls={controls} /> : null}
      </div>
    </PanelCard>
  );
}
