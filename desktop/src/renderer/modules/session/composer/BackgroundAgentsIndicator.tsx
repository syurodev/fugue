import { Button, Spinner } from "../../../../kit";
import { backgroundAgentsLabel } from "../transcript/subagentModel";

/**
 * Subagents still working after the lead's turn ended (FUG-238): a small control above the input that says how many and
 * scrolls the transcript to the first one. Nothing while none run.
 */
export function BackgroundAgentsIndicator({ count, onShow }: { readonly count: number; readonly onShow: () => void }) {
  if (count <= 0) return null;
  const label = backgroundAgentsLabel(count);
  return (
    <div data-part="background-agents" className="flex min-w-0 items-center">
      <Button size="xs" variant="ghost" icon={<Spinner size="xs" />} onClick={onShow} aria-label={`${label}, show`}>
        {label}
      </Button>
    </div>
  );
}
