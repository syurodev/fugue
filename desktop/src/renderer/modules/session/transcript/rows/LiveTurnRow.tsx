import { Button, TraceDescription, TraceLine, TraceTitle } from "../../../../../kit";
import { useCancelSessionQueued } from "../../../../data";
import { useOptionalSessionContext } from "../SessionContext";

/** The head of the running turn before it has produced a row: "Queued…" or "Requesting…", with the thinking tokens so far. */
export function LiveTurnRow({ label, tokens, cancellable = false }: { readonly label: string; readonly tokens: string; readonly cancellable?: boolean }) {
  const ctx = useOptionalSessionContext();
  const cancelQueued = useCancelSessionQueued(ctx?.sessionId ?? "");
  return (
    <div data-part="live-turn" aria-live="polite" className="flex items-center justify-between gap-sm">
      <TraceLine status="running">
        <TraceTitle className="text-small">{label}</TraceTitle>
        {tokens ? <TraceDescription className="text-small">{tokens}</TraceDescription> : null}
      </TraceLine>
      {cancellable && ctx?.sessionId ? (
        <Button size="xs" variant="ghost" disabled={cancelQueued.isPending} onClick={() => cancelQueued.mutate()} aria-label="Cancel queued prompt">
          Cancel
        </Button>
      ) : null}
    </div>
  );
}
