import { Sparkles } from "lucide-react";
import { Badge } from "../../kit";

/** Beside a field the agent filled, until the user edits that field (agent-ui §7). */
export function AgentMarker({ field, hidden = false, compact = false }: { readonly field: string; readonly hidden?: boolean; readonly compact?: boolean }) {
  return (
    <span data-part="agent-marker" data-field={field} data-hidden={hidden || undefined} className="ml-sm inline-flex align-middle">
      <Badge
        variant="status"
        status={hidden ? "warning" : "info"}
        icon={<Sparkles className="size-[var(--icon-xs)]" strokeWidth={1.5} aria-hidden />}
        title={hidden ? "Filled in by the agent. It held hidden characters, shown as <U+XXXX>." : "Filled in by the agent. Edit it to take it over."}
      >
        {compact ? <span className="sr-only">Agent draft</span> : hidden ? "Agent draft · hidden characters shown" : "Agent draft"}
      </Badge>
    </span>
  );
}
