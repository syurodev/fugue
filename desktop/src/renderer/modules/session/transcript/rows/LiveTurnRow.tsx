import { TraceDescription, TraceLine, TraceTitle } from "../../../../../kit";

/** The head of the running turn before it has produced a row: "Queued…" or "Requesting…", with the thinking tokens so far. */
export function LiveTurnRow({ label, tokens }: { readonly label: string; readonly tokens: string }) {
  return (
    <div data-part="live-turn" aria-live="polite">
      <TraceLine status="running">
        <TraceTitle className="text-small">{label}</TraceTitle>
        {tokens ? <TraceDescription className="text-small">{tokens}</TraceDescription> : null}
      </TraceLine>
    </div>
  );
}
