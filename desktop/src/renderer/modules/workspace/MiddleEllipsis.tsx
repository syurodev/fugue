import { cn } from "../../../kit";

/** Characters kept visible at the end; a path's last segment is the part that tells folders apart. */
const TAIL_CHARS = 16;

/** One line of text cut in the middle when it does not fit, the full text in the tooltip. */
export function MiddleEllipsis({ text, className }: { readonly text: string; readonly className?: string }) {
  const split = text.length > TAIL_CHARS * 2 ? text.length - TAIL_CHARS : text.length;
  return (
    <span className={cn("flex min-w-0 whitespace-nowrap", className)} title={text}>
      <span className="min-w-0 truncate">{text.slice(0, split)}</span>
      {split < text.length ? <span className="shrink-0">{text.slice(split)}</span> : null}
    </span>
  );
}
