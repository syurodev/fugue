import { TriangleAlert } from "lucide-react";
import { Badge, Tooltip } from "../../../kit";
import { multiAgentCommand } from "../../data";

/** Why the chip is there: the command opens several model runs, and Fugue cannot see agy's quota. */
const WHY = "This command runs several model calls in one session and can use a lot of your agy quota.";

/**
 * A static warning chip for an agy prompt that starts a multi-agent command (FUG-185), in the composer
 * before the send and on the sent message. Renders nothing for any other prompt or vendor. The wrapper is
 * focusable so the tooltip opens from the keyboard too.
 */
export function QuotaHeavyChip({ vendor, text, className }: { readonly vendor: string | undefined; readonly text: string; readonly className?: string }) {
  if (multiAgentCommand(vendor, text) === undefined) return null;
  return (
    <Tooltip content={WHY} side="top" className="max-w-72">
      {/* biome-ignore lint/a11y/noNoninteractiveTabindex: a keyboard user must reach the tooltip */}
      <span tabIndex={0} data-part="quota-heavy-chip" className={`kit-focus-ring inline-flex w-fit max-w-full rounded-full ${className ?? ""}`.trim()}>
        <Badge variant="status" status="warning" icon={<TriangleAlert className="size-[var(--icon-sm)]" strokeWidth={2} aria-hidden />}>
          Quota heavy
        </Badge>
      </span>
    </Tooltip>
  );
}
