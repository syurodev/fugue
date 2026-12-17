// The two questions a send can stop to ask (FUG-352). Both start with Cancel focused, so a key press right after the dialog opens cannot
// answer yes, and neither shows a value: a secret is its variable and the name of the secret it points at.

import { Lock } from "lucide-react";
import { Badge, Dialog, ServerText } from "../../../../kit";
import type { ApiWarnPromptVM } from "../../../data";
import type { ApprovalRequest } from "./useSendFlow";

const WARNING_TEXT: Readonly<Record<string, string>> = {
  prod_write: "This changes data in a production environment.",
  insecure_tls: "The TLS certificate of the server will not be checked.",
  metadata_address: "This address belongs to a cloud metadata service.",
};

function Row({ label, children }: { readonly label: string; readonly children: React.ReactNode }) {
  return (
    <div className="flex flex-col gap-xxs">
      <dt className="text-caption text-fg-muted">{label}</dt>
      <dd className="m-0 min-w-0 text-body text-fg">{children}</dd>
    </div>
  );
}

export function WarnDialog({
  prompt,
  onConfirm,
  onCancel,
}: {
  readonly prompt: ApiWarnPromptVM;
  readonly onConfirm: () => void;
  readonly onCancel: () => void;
}) {
  return (
    <Dialog
      open
      cancelFirst
      variant="confirm"
      title="Send this request?"
      description="The host asks you to confirm before it sends anything."
      primaryLabel="Send"
      onPrimary={onConfirm}
      onCancel={onCancel}
      onOpenChange={(open) => {
        if (!open) onCancel();
      }}
    >
      <dl data-part="api-warn" className="m-0 flex flex-col gap-md pb-sm">
        <Row label="Method">
          <ServerText text={prompt.method} mono />
        </Row>
        <Row label="URL">
          <ServerText text={prompt.displayUrl} mono />
        </Row>
        <Row label="Environment">
          <span className="inline-flex items-center gap-sm">
            <ServerText text={prompt.envName} />
            {prompt.envLabel === "" ? null : (
              <Badge code variant="neutral">
                <ServerText text={prompt.envLabel} />
              </Badge>
            )}
          </span>
        </Row>
        <Row label="Why you are asked">
          <ul className="m-0 flex list-none flex-col gap-xs p-0">
            {prompt.warnings.map((w) => (
              <li key={w.code}>{WARNING_TEXT[w.code] ?? "The host asks you to confirm this send."}</li>
            ))}
          </ul>
        </Row>
      </dl>
    </Dialog>
  );
}

export function ApprovalDialog({
  request,
  busy,
  onApprove,
  onCancel,
}: {
  readonly request: ApprovalRequest;
  readonly busy: boolean;
  readonly onApprove: () => void;
  readonly onCancel: () => void;
}) {
  return (
    <Dialog
      open
      cancelFirst
      busy={busy}
      variant="confirm"
      title="Approve this secret for this environment?"
      description="This request would open a secret that was not approved here before."
      primaryLabel="Approve"
      primaryDisabled={!request.hostsKnown}
      primaryVariant="primary"
      onPrimary={onApprove}
      onCancel={onCancel}
      onOpenChange={(open) => {
        if (!open) onCancel();
      }}
    >
      <div data-part="api-approval" className="flex flex-col gap-md pb-sm">
        <dl className="m-0 flex flex-col gap-md">
          <Row label="Environment">
            <ServerText text={request.environment} />
          </Row>
          <Row label="Secrets">
            <ul className="m-0 flex list-none flex-col gap-xs p-0">
              {request.secrets.map((s) => (
                <li key={s.variable} className="flex flex-wrap items-center gap-sm">
                  <Lock className="size-[var(--icon-sm)] shrink-0 text-icon-muted" strokeWidth={1.5} aria-hidden />
                  <ServerText text={s.binding.secretRef} className="font-medium" />
                  <span className="text-caption text-fg-muted">{s.binding.secretScope === "workspace" ? "Workspace secret" : "Global secret"}</span>
                  <span className="text-caption text-fg-muted">
                    as <code className="font-mono">{`{{${s.variable}}}`}</code>
                  </span>
                </li>
              ))}
            </ul>
          </Row>
          <Row label="Would be sent to">
            {request.hosts.length === 0 ? (
              <span className="text-fg-muted">An address that cannot be read from the URL yet.</span>
            ) : (
              <ul className="m-0 flex list-none flex-col gap-xs p-0">
                {request.hosts.map((host) => (
                  <li key={host}>
                    <ServerText text={host} mono />
                  </li>
                ))}
              </ul>
            )}
          </Row>
        </dl>
        {request.hostsKnown ? (
          <p className="m-0 text-caption text-fg-muted">
            The hosts are the ones the host will send to, after the folders above the request are applied. A redirect to another host is not counted.
          </p>
        ) : (
          <p role="alert" className="m-0 text-caption text-status-danger">
            Approve is off: where this secret would go could not be worked out. Check the URL and the folders above this request.
            {request.detail === "" ? null : (
              <>
                {" "}
                <ServerText text={request.detail} />
              </>
            )}
          </p>
        )}
      </div>
    </Dialog>
  );
}
