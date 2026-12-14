import { type ReactNode, useLayoutEffect, useRef, useState } from "react";
import { Button, cn } from "../../../../../kit";
import { useOpenState } from "../../viewStore";

/**
 * A long text cut after 10 lines with a fade and a `Show more` link that opens it in place. A short text
 * shows no link. Whether it overflows is measured: the clamp is CSS, so the text itself stays whole for copy and search.
 */
export function ClampedBlock({ id, children, label = "Show more" }: { readonly id: string; readonly children: ReactNode; readonly label?: string }) {
  const ref = useRef<HTMLDivElement>(null);
  // Kept in the view store, so it survives the row leaving the virtual window.
  const [expanded, setExpanded] = useOpenState(`clamp:${id}`, false);
  const [overflowing, setOverflowing] = useState(false);

  useLayoutEffect(() => {
    const el = ref.current;
    if (!el || expanded) return;
    const measure = () => setOverflowing(el.scrollHeight > el.clientHeight + 1);
    measure();
    const observer = new ResizeObserver(measure);
    observer.observe(el);
    return () => observer.disconnect();
  }, [expanded]);

  const cut = overflowing && !expanded;
  return (
    <div data-part="clamped-block" data-clamped={cut ? "true" : "false"} className="flex min-w-0 flex-col items-start gap-xs">
      <div
        ref={ref}
        className={cn("w-full min-w-0", !expanded && "line-clamp-10", cut && "[mask-image:linear-gradient(to_bottom,currentColor_70%,transparent)]")}
      >
        {children}
      </div>
      {cut ? (
        <Button size="xs" variant="link" onClick={() => setExpanded(true)}>
          {label}
        </Button>
      ) : null}
    </div>
  );
}
