import type { ComponentProps, ReactNode } from "react";
import { cn, InputGroupButton } from "../../../../kit";

export interface ChipButtonProps extends Omit<ComponentProps<typeof InputGroupButton>, "children" | "size" | "variant"> {
  readonly icon?: ReactNode;
  readonly prefix?: string;
  readonly label: ReactNode;
  readonly suffix?: string;
  readonly trailing?: ReactNode;
  /** The warning tone of an auto-approving mode. */
  readonly warning?: boolean;
}

/**
 * The trigger of a composer chip: the recipe's input group button, drawn as a pill. A Base UI menu or
 * popover passes its trigger props (ref, aria-expanded, handlers) straight through.
 */
export function ChipButton({ icon, prefix, label, suffix, trailing, warning = false, className, ...props }: ChipButtonProps) {
  return (
    <InputGroupButton
      size="xs"
      variant="ghost"
      className={cn(
        "max-w-full min-h-[var(--control-xs)]! rounded-lg! border-transparent! bg-transparent! px-sm! text-small hover:bg-hover-wash! active:bg-pressed-wash!",
        className,
      )}
      {...props}
    >
      <span className="inline-flex min-w-0 items-center gap-xs">
        {icon ? <span className={cn("inline-flex shrink-0 items-center", warning ? "text-status-warning" : "text-icon-muted")}>{icon}</span> : null}
        {prefix ? <span className="shrink-0 text-fg-muted">{prefix}</span> : null}
        <span className={cn("truncate font-medium", warning ? "text-status-warning" : "text-fg")}>{label}</span>
        {suffix ? <span className="shrink-0 font-normal text-fg-muted">{suffix}</span> : null}
        {trailing ? <span className="inline-flex shrink-0 items-center text-icon-muted">{trailing}</span> : null}
      </span>
    </InputGroupButton>
  );
}
