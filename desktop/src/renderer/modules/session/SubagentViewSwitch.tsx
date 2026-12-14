import { ToggleGroup, ToggleGroupItem } from "../../../kit";

export type SubagentView = "events" | "transcript";

const OPTIONS: ReadonlyArray<{ readonly value: SubagentView; readonly label: string }> = [
  { value: "events", label: "Events" },
  { value: "transcript", label: "Transcript" },
];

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
        <ToggleGroupItem key={o.value} value={o.value} data-part={`subagent-view-${o.value}`}>
          {o.label}
        </ToggleGroupItem>
      ))}
    </ToggleGroup>
  );
}
