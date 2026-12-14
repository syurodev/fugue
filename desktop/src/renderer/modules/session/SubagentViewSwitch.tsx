import { useCallback, useState } from "react";
import { ToggleGroup, ToggleGroupItem } from "../../../kit";

// The pressed one reads from the selected wash and full-strength text in both appearances (not the registry's muted fill),
// and keyboard focus draws the kit ring instead of the registry's soft one.
const ITEM_CLASS =
  "text-fg-muted aria-pressed:bg-selected-wash aria-pressed:text-fg hover:bg-hover-wash hover:text-fg focus-visible:border-input focus-visible:ring-0 kit-focus-ring";

export type SubagentView = "events" | "transcript";

const OPTIONS: ReadonlyArray<{ readonly value: SubagentView; readonly label: string }> = [
  { value: "events", label: "Events" },
  { value: "transcript", label: "Transcript" },
];

/** A run's chosen view, per run for as long as the caller lives; a run never chosen is on Events. */
export function useRunViews(): { readonly viewOf: (runId: string | undefined) => SubagentView; readonly setView: (runId: string, view: SubagentView) => void } {
  const [views, setViews] = useState<Readonly<Record<string, SubagentView>>>({});
  const viewOf = useCallback((runId: string | undefined): SubagentView => (runId ? views[runId] : undefined) ?? "events", [views]);
  const setView = useCallback((runId: string, view: SubagentView) => setViews((prev) => ({ ...prev, [runId]: view })), []);
  return { viewOf, setView };
}

/** The two views of a subagent's detail. One is always on: pressing the pressed one changes nothing. */
export function SubagentViewSwitch({ value, onChange }: { readonly value: SubagentView; readonly onChange: (view: SubagentView) => void }) {
  return (
    <ToggleGroup
      aria-label="Subagent view"
      data-part="subagent-view-switch"
      size="sm"
      variant="outline"
      spacing={0}
      value={[value]}
      onValueChange={(next) => {
        const picked = OPTIONS.find((o) => o.value === next[0]);
        if (picked) onChange(picked.value);
      }}
    >
      {OPTIONS.map((o) => (
        <ToggleGroupItem key={o.value} value={o.value} data-part={`subagent-view-${o.value}`} className={ITEM_CLASS}>
          {o.label}
        </ToggleGroupItem>
      ))}
    </ToggleGroup>
  );
}
