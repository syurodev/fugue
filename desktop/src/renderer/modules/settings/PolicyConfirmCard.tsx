// A workspace config change that needs the owner's word (workspace policy
// confirmation): the host keeps the accepted policy until the change is
// confirmed or rejected, and both answers carry the hash the card was shown.

import { useRef, useState } from "react";
import { Button, PanelCard } from "../../../kit";
import { classifyWorkspaceError, useHostData, type WorkspaceDetailVM } from "../../data";

export function PolicyConfirmCard({ detail, onStale }: { readonly detail: WorkspaceDetailVM; readonly onStale: () => void }) {
  const data = useHostData();
  const [busy, setBusy] = useState<"confirm" | "reject" | null>(null);
  const [error, setError] = useState<string | null>(null);
  const inFlight = useRef(false);

  const decide = async (decision: "confirm" | "reject") => {
    if (inFlight.current) return;
    inFlight.current = true;
    setBusy(decision);
    setError(null);
    try {
      if (decision === "confirm") await data.workspaces.confirmConfig(detail.id, detail.configHash);
      else await data.workspaces.rejectConfig(detail.id, detail.configHash);
    } catch (failure) {
      const classified = classifyWorkspaceError(failure);
      if (classified.kind === "config_changed") onStale();
      else setError(classified.message);
    } finally {
      inFlight.current = false;
      setBusy(null);
    }
  };

  return (
    <PanelCard
      title="Out-of-band policy change waiting"
      description="fugue.toml changed outside the app. The host keeps the accepted policy until you confirm or reject."
      className="border border-border-subtle"
    >
      <div className="flex flex-col gap-md" data-part="policy-confirm">
        {detail.policyDiff.length > 0 ? (
          <ul className="m-0 flex list-none flex-col gap-xs p-0 font-mono text-small">
            {detail.policyDiff.map((entry) => (
              <li key={entry.key} className="flex flex-wrap gap-x-md">
                <span className="text-fg">{entry.key}</span>
                <span className="text-fg-muted">{entry.oldValue}</span>
                <span aria-hidden>→</span>
                <span className="text-fg">{entry.newValue}</span>
              </li>
            ))}
          </ul>
        ) : null}
        {error ? (
          <p role="alert" className="m-0 text-small text-status-danger">
            {error}
          </p>
        ) : null}
        <div className="flex items-center gap-md">
          <Button size="sm" variant="primary" busy={busy === "confirm"} disabled={busy !== null} onClick={() => void decide("confirm")}>
            Confirm
          </Button>
          <Button size="sm" variant="secondary" busy={busy === "reject"} disabled={busy !== null} onClick={() => void decide("reject")}>
            Reject
          </Button>
        </div>
      </div>
    </PanelCard>
  );
}
